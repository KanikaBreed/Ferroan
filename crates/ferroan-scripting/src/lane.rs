// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from this
//     software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//   (identical at OpenSim-NGC/OpenSim-Tranquillity @
//   7dbaf74dd6d4c520d31875b7e37a31fade29323a)
// The service lane follows DeferServiceCall/EnsureServiceThread/ServiceLoop/
// RunServiceCall/ProcessServiceDeadlines/EarliestServiceDeadline and the async
// lane follows PerformAsyncCall/EnsureAsyncWorker/DrainAsyncQueue, with the
// posted returns guarded by ProcessSyscallReturns. The C# sources are not
// copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The service-call lane (P4.21).
//!
//! A host call that can leave the process parks the script instead of running
//! inline on the script thread: the pin's shim defers such calls off the
//! interpreter (`SyscallShim.cs` `Defer` 1125-1150) and the scheduler's lane
//! runs them on dedicated threads, so a slow service stalls only the script
//! that asked (`PhloxExecutionScheduler.cs` 185-190). This module is the
//! scheduler side of that lane: the queues, the workers, the deadline and its
//! sweep, the failure value, the async lane's cap of six in flight, and the
//! sequence guard that keeps a late answer from landing in a later syscall.
//!
//! Two lanes, as the pin has them:
//!
//!   * The **service lane** (`Defer`) runs the calls that may reach a service
//!     (`iwGetAgentData`, `llReadKeyValue`). A call carries a deadline
//!     (`ServiceCallTimeoutMs` 35000, line 199) and a failure value; a worker
//!     runs it (`ServiceLoop`/`RunServiceCall` 1149-1196), at most
//!     `ServiceCallThreads` (4, line 200) live threads started on demand and
//!     exiting after `ServiceThreadIdleMs` (30000, line 201) idle. The
//!     scheduler thread sweeps the deadline (`ProcessServiceDeadlines`
//!     1199-1216): a call past its deadline resumes the script with the
//!     function's failure value, and the late answer is then dropped by the
//!     sequence number.
//!   * The **async lane** (`RunAsync`, `SyscallShim.cs` 1086-1106) runs the
//!     long syscalls (`llRequestUsername`). It has no deadline and no failure
//!     value: drain workers, at most `MAX_ASYNC_WORKERS` (6, line 209) in
//!     flight, dequeue in strict FIFO order and exit when the queue empties
//!     (`PerformAsyncCall`/`EnsureAsyncWorker`/`DrainAsyncQueue`
//!     3480-3523).
//!
//! Both post their answer onto one return queue (`m_SyscallReturns` 180, the
//! `SyscallReturn` record 183) that the scheduler thread drains with the pin's
//! guards (`ProcessSyscallReturns` 3033-3078): skip a return whose script is
//! gone, whose script is not parked in a syscall, or whose sequence number no
//! longer matches. The answer's delay parks the script on the sleep heap; a
//! zero delay puts it back on the run queue.
//!
//! The park itself is the C++ host function's (`executor.cpp`): it records the
//! request and suspends the handler with `lua_break`, and the resume re-enters
//! its continuation with the stored answer. The C boundary carries the request
//! wire and the answer; this module owns everything past it.
//!
//! # Threading
//!
//! The script thread is the pin's scheduler thread: it alone owns the
//! outstanding list, the parked map, the sweep and the guarded apply. The
//! workers are `std::thread`s, not tokio tasks: up to [`SERVICE_CALL_THREADS`]
//! `ferroan-service` threads and [`ASYNC_WORKERS`] `ferroan-async` drain
//! threads. They dequeue a call, run its body and post the return, then wake
//! the script loop, and at stop [`LaneCore::stop_and_join`] waits for them
//! inside one budget.
//!
//! D6 gives the region frame loop, Jolt and the SLua engine a thread of their
//! own and names no lane, so these follow the pin rather than D6: the service
//! lane's are the pin's own (`new Thread(ServiceLoop)` with `IsBackground`,
//! `PhloxExecutionScheduler.cs` 1131-1146), while its async lane reaches the
//! CLR thread pool (`Task.Run(DrainAsyncQueue)`, 3486-3502) and Rust has no
//! equivalent bounded pool to hand a closure to, so those are `std::thread`s
//! counted against the same cap of six.
//!
//! What the dedicated threads oblige is the rule a body lives by. A body is
//! registered code running on a lane thread, and it must not hand work to a
//! tokio worker and wait for it: that parks a lane thread on the pool the whole
//! region shares. A body that needs an async service takes a runtime `Handle`
//! and `block_on`s it on its own lane thread, which is the shape the pin's own
//! service calls have — blocking calls off the scheduler thread.
//!
//! [`LaneCore`] is the shared state behind an [`Arc`]; [`Lane`] is the
//! script-thread side and is never `Send`.
//!
//! # Bounds
//!
//! Every call a script parks becomes one entry here, and a script parks in one
//! call at a time (the C++ `lane_parked` flag refuses a second), so the queues
//! hold no more than the [`REGION_HELD`](crate::REGION_HELD) held region
//! sessions — the same bound the pin's per-interpreter registration implies,
//! reported through that limit rather than a new one. The request wire is the
//! script's own strings and keys, bounded by the engine's memory account before
//! [`crate::executor`] copies it, and [`parse_request`] checks every length
//! before it copies. The answer's bytes are the other direction's copy: the
//! pin carries a deferred result by reference and caps no piece of it, so
//! [`crate::executor::LANE_ANSWER_BYTES`] bounds each piece — the answer's
//! value, an event's key and an event's data — before the shim copies it, and
//! reports a refusal on `script.lane-answer-bytes`. That cap is per piece and
//! does not bound what a session's queued events retain together, so
//! [`crate::executor::LANE_EVENT_BYTES`] bounds the queue's running total and
//! reports a drop on `script.lane-event-bytes`; the total falls as the events
//! dispatch, so it is a bound on what is retained at once.

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::panic;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ferroan_diag::{Kind, SCRIPT_LANE_JOIN, drop_bound};
use uuid::Uuid;

/// Locks one of the lane's mutexes. The lane's state is always consistent —
/// the mutexes guard only the queues, the return list, the worker handles and
/// the counters, and no invariant is left half-updated by a panicking worker —
/// so a poison is recovered from rather than propagated, the same handling the
/// script thread gives its own mutexes.
fn lane_lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    }
}

/// Runs one call's body and turns a panic into the fault the pin's `catch`
/// produces: `RunServiceCall` 1183-1187 is `try { result = call.Body(); }
/// catch (Exception e) { fault = e; }`, and the worker posts that fault as the
/// call's answer (`:1195`).
///
/// A body that unwound instead would take its worker thread with it before
/// `service_worker`/`async_worker` give their slot back, so the live counters
/// stay elevated for the life of the process: four panicking service bodies or
/// six panicking async ones and `ensure_service_thread`/`ensure_async_worker`
/// could never spawn again, while the parked session waits for an answer no
/// worker will produce — and the async lane has no deadline to rescue it.
fn run_body(body: &LaneBody, args: &[LaneArg]) -> Result<LaneOutcome, LaneFault> {
    // `AssertUnwindSafe` is sound here and is not an unsafe block: the closure
    // borrows the body and the parsed arguments and mutates nothing either of
    // them owns, so a panic inside the body leaves no invariant half-updated
    // for this side to read. The fault carries the panic's own text when its
    // payload is a string, so the session's fault names what broke.
    let outcome = panic::catch_unwind(panic::AssertUnwindSafe(move || (body)(args)));
    match outcome {
        Ok(result) => result,
        Err(payload) => Err(LaneFault {
            message: panic_text(payload),
        }),
    }
}

/// A panic's text for the fault when its payload is a string, and the fallback
/// that names the lane when it is not.
fn panic_text(payload: Box<dyn Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "the lane body panicked".to_owned()
    }
}

/// Service lane threads, the pin's `ServiceCallThreads` code default
/// (`PhloxExecutionScheduler.cs` 200). The recording's `threads` line is this.
pub const SERVICE_CALL_THREADS: usize = 4;

/// Service lane deadline in milliseconds, the pin's `ServiceCallTimeoutMs`
/// code default (`PhloxExecutionScheduler.cs` 199). The recording's `timeout`
/// and `deadline-delta` lines are this.
pub const SERVICE_CALL_TIMEOUT_MS: u64 = 35_000;

/// A service worker exits after this many idle milliseconds, the pin's
/// `ServiceThreadIdleMs` (`PhloxExecutionScheduler.cs` 201).
pub const SERVICE_THREAD_IDLE_MS: u64 = 30_000;

/// Async lane workers in flight, the pin's `MAX_ASYNC_WORKERS`
/// (`PhloxExecutionScheduler.cs` 209). The recording's `workers` line is this.
pub const ASYNC_WORKERS: usize = 6;

/// How long [`LaneCore::stop_and_join`] waits for every lane worker together
/// before it abandons the ones still running, and reports them on
/// `script.lane-join`.
///
/// The pin never waits for its service-lane threads at all:
/// `PhloxExecutionScheduler.Stop()` is an empty body whose comment reads "The
/// service-lane threads need no stop - they are background threads that give
/// themselves back after ServiceThreadIdleMs with nothing to do"
/// (`PhloxExecutionScheduler.cs` 1382-1384). The one bounded join in the pin's
/// shutdown is the master scheduler's own thread, and it gives that join one
/// 5000 ms budget: `StopThread` returns `m_Thread.Join(5000)`
/// (`PhloxMasterScheduler.cs` 97) and `Stop` documents "False if the thread
/// was still running when the 5 s join gave up" (`:79`), its caller taking the
/// timeout as "give up and save anyway" (`PhloxEngine.cs` 764-768). This wait
/// takes the same 5000 ms, as one budget for the whole join rather than a
/// fresh wait per thread, so it is already stricter than a pin that waits for
/// nothing — and bounded, which is what keeps one service call stuck on I/O
/// from holding region shutdown for as long as it stays stuck.
pub(crate) const LANE_JOIN_WAIT: Duration = Duration::from_millis(5_000);

/// The deferral mode, the pin's `ServiceCallDeferralMode` (`PhloxEngine.cs` 63,
/// read from the `ServiceCallDeferral` config at 328-335). The code default is
/// [`LaneMode::Auto`]; the shipped ini leaves the line commented
/// (`RegionServerDefaults.ini` 2590), so the recording's `mode` line is `auto`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LaneMode {
    /// The advisor decides per call. The stub advisor defers every call; the
    /// real per-function cache and presence rules (`LSLSystemAPI.NeedsService`
    /// 91-177) arrive with the service wiring.
    #[default]
    Auto,
    /// Defer every service-lane call.
    Always,
    /// Never defer: run every service-lane call inline on the script thread.
    /// The pin keeps such calls fully inline (`PhloxExecutionScheduler.cs`
    /// 274); here the host function has already suspended, so the script
    /// yields once and resumes with the inline answer — a documented
    /// divergence, not observable in the recording.
    Never,
}

impl LaneMode {
    /// The recording's `mode` line spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            LaneMode::Auto => "auto",
            LaneMode::Always => "always",
            LaneMode::Never => "never",
        }
    }
}

/// One argument on the request wire the host function packed
/// (`executor.cpp` `LaneArgKind`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaneArg {
    /// An LSL string.
    String(Vec<u8>),
    /// An LSL key, as its text.
    Key(Vec<u8>),
    /// An LSL integer.
    Int(i64),
}

/// The value a lane call answers with, which the host function's continuation
/// pushes (`executor.cpp` `LaneValueKind`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaneAnswer {
    /// No value: the pin pushes nothing for a null result (`SyscallShim.cs`
    /// `Defer` 1136-1143), so a void function answers nothing.
    Void,
    /// An LSL string.
    String(Vec<u8>),
    /// An LSL key, as its text; pushed the way the engine's key values are, so
    /// the script's `query_id == gQuery` compares one representation.
    Key(Vec<u8>),
}

impl LaneAnswer {
    /// The wire kind byte the answer entry takes (`executor.cpp`
    /// `LaneValueKind`).
    pub(crate) fn kind(&self) -> u8 {
        match self {
            LaneAnswer::Void => 0,
            LaneAnswer::String(_) => 1,
            LaneAnswer::Key(_) => 2,
        }
    }

    /// The answer's bytes, empty for [`LaneAnswer::Void`].
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            LaneAnswer::Void => &[],
            LaneAnswer::String(b) | LaneAnswer::Key(b) => b,
        }
    }
}

/// The dataserver event a call's body posted (`LSLSystemAPI.llRequestUsername`
/// 4900-4930, `PostDataserverEvent`), delivered after the value's handler runs:
/// the query key, then the answer text (`builtins.txt` 1639).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneEvent {
    /// The query key the script compares against.
    pub key: Vec<u8>,
    /// The answer text.
    pub data: Vec<u8>,
}

/// What a lane call's body produced: the value to push, the sleep the answer
/// carries (the pin's return `Delay`, `ProcessSyscallReturns` 3068-3077), and
/// an optional dataserver event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneOutcome {
    /// The value the script receives.
    pub value: LaneAnswer,
    /// The sleep the answer carries, in milliseconds; `0` resumes at once.
    pub delay_ms: u32,
    /// The dataserver event the body posted, if any.
    pub event: Option<LaneEvent>,
}

/// A body's failure. The pin re-raises a deferred call's exception inside the
/// script's next tick (`SetPendingFault`); the recording does not exercise a
/// fault, so this module closes the session with the fault instead, a
/// documented divergence for the service wiring to revisit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneFault {
    /// The fault text.
    pub message: String,
}

/// A call's body: the seam the test stubs and the service wiring sit behind.
/// It runs on a lane worker (or, in [`LaneMode::Never`], on the script
/// thread), so it is `Send + Sync`; the arguments are the request wire parsed.
///
/// A body captures nothing the region owns. The lane hands it owned [`LaneArg`]
/// text and takes owned answers back, and that is the whole of what it can
/// reach: a worker the stop join abandons — still inside its body at the
/// 5,000 ms budget, reported on `script.lane-join` — keeps running and keeps
/// whatever its closure captured past region shutdown, where no type here can
/// reach it. So the rule belongs to the wiring that writes the body, and it is
/// stated here because this is the type that wiring has to satisfy. The pin's
/// service threads are background threads the same way
/// (`PhloxExecutionScheduler.cs` 1139-1144, `Stop()` an empty body at
/// 1382-1384), so an abandoned body is the reference's own treatment; what the
/// reference does not have is a bound, and what a body must not do is outlive
/// the region by holding it.
pub type LaneBody = Arc<dyn Fn(&[LaneArg]) -> Result<LaneOutcome, LaneFault> + Send + Sync>;

/// Which lane runs a call, as the pin's shim chooses per function: `Defer` for
/// the calls that may reach a service, `RunAsync` for the long syscalls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneKind {
    /// The service lane: deadline, failure value, sweep.
    Service,
    /// The async lane: no deadline, drain workers capped at [`ASYNC_WORKERS`].
    Async,
}

/// One function's registration: which lane runs it, the failure value the
/// sweep posts, and its body. Keyed by the LSL function name the host
/// function's closure carries.
#[derive(Clone)]
pub struct LaneRegistration {
    /// Which lane the pin's shim routes this function to.
    pub kind: LaneKind,
    /// The failure value the script resumes with when the deadline wins.
    /// The pin's `iwGetAgentData` defers with `""` (`SyscallShim.cs` 5846);
    /// its `llReadKeyValue` defers with `NULL_KEY`, the all-zero key
    /// (`SyscallShim.cs` 6916). The async lane has no deadline and never uses
    /// this. The Ferroan stand-in registers `""` so the reproduced `T1 []`
    /// line matches the recording.
    pub failure: LaneAnswer,
    /// The body the worker runs.
    pub body: LaneBody,
}

/// One call the lane holds, shared between the queue a worker dequeues and the
/// outstanding list the sweep reads (the pin's one `DeferredServiceCall`
/// object, `SyscallContext.cs` 85-105). The `done` flag is the pin's
/// `m_done`, flipped by `TryFinish` so the worker and the sweep do not both
/// deliver.
pub(crate) struct LaneCall {
    /// The item whose script parked in this call.
    item: Uuid,
    /// The call's syscall sequence number (`SyscallContext.NextSeq`).
    seq: u64,
    /// The lane clock millisecond this call's deadline is at (service only).
    deadline: u64,
    /// The pin's `TryFinish` gate: the sweep and the worker race to flip it.
    done: AtomicBool,
    /// The failure value the sweep posts (service only).
    failure: LaneAnswer,
    /// The body the worker runs.
    body: LaneBody,
    /// The parsed request arguments the body runs with.
    args: Vec<LaneArg>,
}

impl LaneCall {
    /// The pin's `DeferredServiceCall.IsFinished`.
    fn is_finished(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// The pin's `DeferredServiceCall.TryFinish` (`Interlocked.Exchange`):
    /// true for the one caller that flips `done` from false, so the worker and
    /// the sweep do not both deliver.
    fn try_finish(&self) -> bool {
        !self.done.swap(true, Ordering::AcqRel)
    }
}

/// A posted return (`m_SyscallReturns` 180, the `SyscallReturn` record 183):
/// the answer a worker or the sweep posted for one call, awaiting the guarded
/// apply.
#[derive(Clone, Debug)]
pub(crate) struct LaneReturn {
    /// The item whose script parked.
    pub(crate) item: Uuid,
    /// The call's sequence number; the apply's guard compares it.
    pub(crate) seq: u64,
    /// The value to push (void when the body faulted).
    pub(crate) value: LaneAnswer,
    /// The sleep the answer carries.
    pub(crate) delay_ms: u32,
    /// The dataserver event the body posted.
    pub(crate) event: Option<LaneEvent>,
    /// The body's fault, when it threw.
    pub(crate) fault: Option<LaneFault>,
}

/// The lane's readout, for the recording match and the diagnostics. The fields
/// the recording names are the ones it checks; the rest make a wrong
/// implementation visible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneStats {
    /// The deferral mode (`mode`).
    pub mode: LaneMode,
    /// `SERVICE_CALL_THREADS` (`threads`).
    pub service_call_threads: usize,
    /// `SERVICE_CALL_TIMEOUT_MS` (`timeout`).
    pub service_timeout_ms: u64,
    /// `ASYNC_WORKERS`, the async cap.
    pub async_workers_cap: usize,
    /// The service calls handed to the lane and not yet swept (`outstanding`).
    pub outstanding: usize,
    /// The earliest unfinished service deadline minus now, in lane-clock
    /// milliseconds (`deadline-delta`); `None` when nothing is outstanding.
    pub earliest_deadline_delta: Option<u64>,
    /// Live service worker threads (`service-threads`).
    pub service_threads: usize,
    /// Service workers blocked in the idle wait.
    pub service_idle: usize,
    /// Live async drain workers (`workers`, `workers after`).
    pub async_workers: usize,
    /// Calls waiting in the async queue (`queued`, `queued after`).
    pub async_queued: usize,
    /// Sessions parked in a lane call, service and async (`parked`, and the
    /// `runstate Syscall` observations).
    pub parked: usize,
    /// Returns the deadline sweep posted (`sweep returns`, read as a delta).
    pub sweep_posts: u64,
    /// Late answers the worker dropped because the sweep already answered
    /// (`late-handled`).
    pub late_answer_dropped: u64,
    /// Returns the apply's guard dropped: the script gone, not parked, or on a
    /// newer call.
    pub stale_returns_dropped: u64,
}

/// The lane's clock. The default is the script thread's monotonic clock, the
/// same basis as the region sessions' wake times, so the loop can fold the
/// earliest deadline into its wait. A test injects a cell it moves by hand, the
/// pin harness's frozen clock (`Clock.SetSourceForTesting`), so a deadline is
/// exact and the sweep is forced; an injected clock is not comparable with the
/// monotonic wake times, so the loop does not fold it and the test drives the
/// sweep with a command.
#[derive(Clone)]
pub(crate) enum LaneClock {
    /// The script thread's monotonic clock since an epoch.
    Monotonic {
        /// The epoch, shared with the region sessions' wake times.
        epoch: Instant,
    },
    /// A test cell the test moves by hand, the seam the deadline tests use
    /// (`Clock.SetSourceForTesting` freezes the pin's clock the same way).
    #[cfg(test)]
    Injected {
        /// The current lane time in milliseconds.
        cell: Arc<AtomicU64>,
    },
}

impl LaneClock {
    /// The current lane time in milliseconds.
    pub fn now(&self) -> u64 {
        match self {
            LaneClock::Monotonic { epoch } => {
                u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
            }
            #[cfg(test)]
            LaneClock::Injected { cell } => cell.load(Ordering::Acquire),
        }
    }

    /// Whether this clock shares the region sessions' monotonic basis, so the
    /// loop may fold the earliest deadline into its wait.
    pub fn is_monotonic(&self) -> bool {
        matches!(self, LaneClock::Monotonic { .. })
    }
}

/// The shared lane state, behind an [`Arc`]: the queues the workers dequeue,
/// the return queue, the worker counts, the sequence counter, the readout
/// counters and the wake that rouses the script loop. This is the pin's
/// scheduler-thread-agnostic half (`m_ServiceQueue`, `m_AsyncQueue`,
/// `m_SyscallReturns`, the thread counts and `SyscallContext.NextSeq`).
pub(crate) struct LaneCore {
    /// The service lane queue (`m_ServiceQueue` 192).
    service_queue: Mutex<VecDeque<Arc<LaneCall>>>,
    /// Rouses one idle service worker (`m_ServiceSignal` 193). The queue mutex
    /// serialises the push against the wait, so a wake is never lost: a worker
    /// checks the queue under the lock before it waits.
    service_signal: Condvar,
    /// Live service worker threads (`m_ServiceThreadCount` 194).
    service_workers: AtomicUsize,
    /// Service workers blocked in the idle wait (`m_ServiceThreadsIdle` 195).
    service_idle: AtomicUsize,
    /// The async lane queue (`m_AsyncQueue` 210).
    async_queue: Mutex<VecDeque<Arc<LaneCall>>>,
    /// Live async drain workers (`m_AsyncWorkers` 211).
    async_workers: AtomicUsize,
    /// The posted returns awaiting the guarded apply (`m_SyscallReturns` 180).
    returns: Mutex<VecDeque<LaneReturn>>,
    /// The next syscall sequence number (`SyscallContext.NextSeq`).
    seq: AtomicU64,
    /// Returns the deadline sweep posted (`sweep returns`).
    sweep_posts: AtomicU64,
    /// Late answers the worker dropped (`late-handled`).
    late_answer_dropped: AtomicU64,
    /// Returns the apply's guard dropped.
    stale_returns_dropped: AtomicU64,
    /// Set on stop: every worker that is not inside a body exits, and every
    /// worker waiting on the service signal is roused. A worker already inside
    /// a body does not re-check it, which is why the stop join is bounded.
    stopping: AtomicBool,
    /// The recorded workers, waited for on stop within [`LANE_JOIN_WAIT`].
    workers: Mutex<Vec<Worker>>,
    /// Rouses the script loop when a return is posted, the pin's
    /// `m_WorkArrived` (`PostSyscallReturn` 1116). A best-effort wake: the
    /// loop runs the lane step at the top of every pass, so a wake that the
    /// command queue refuses is picked up on the next pass anyway. It returns
    /// whether the command channel took the wake, which is what
    /// [`Self::rouse`] gives its pending flag back for.
    wake: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Whether a wake is already on its way to the script loop. The wake
    /// shares the command channel with the callers' reserved commands, so at
    /// most one is allowed to wait at a time: without this the posts of a
    /// busy lane crowd the reserved commands out and are refused on
    /// `script.command-queue` although no bound was reached. Cleared when the
    /// loop takes the wake ([`Self::clear_wake`]), which always happens before
    /// the next drain of the return queue, so a return posted while the flag
    /// stands is drained by that same pass and needs no wake of its own.
    wake_pending: AtomicBool,
}

impl LaneCore {
    /// A new lane core. `wake` rouses the script loop and reports whether the
    /// command channel took it; it is built by the script thread, which owns
    /// that channel.
    pub fn new(wake: Arc<dyn Fn() -> bool + Send + Sync>) -> Arc<LaneCore> {
        Arc::new(LaneCore {
            service_queue: Mutex::new(VecDeque::new()),
            service_signal: Condvar::new(),
            service_workers: AtomicUsize::new(0),
            service_idle: AtomicUsize::new(0),
            async_queue: Mutex::new(VecDeque::new()),
            async_workers: AtomicUsize::new(0),
            returns: Mutex::new(VecDeque::new()),
            seq: AtomicU64::new(1),
            sweep_posts: AtomicU64::new(0),
            late_answer_dropped: AtomicU64::new(0),
            stale_returns_dropped: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            workers: Mutex::new(Vec::new()),
            wake,
            wake_pending: AtomicBool::new(false),
        })
    }

    /// Rouses the script loop for a posted return, at most once while the last
    /// wake is still on its way. A burst of posts — one sweep answering every
    /// expired call, or a hundred workers answering at once — therefore puts
    /// at most one uncounted command in the channel, and the reserved commands
    /// behind it keep the slots `script.command-queue` publishes.
    fn rouse(&self) {
        if self.wake_pending.swap(true, Ordering::AcqRel) {
            // A wake is already on its way, and this post's return rides it:
            // the loop drains the whole return queue when it takes that wake.
            return;
        }
        if (self.wake)() {
            return;
        }
        // The channel refused the wake. With one wake allowed to wait and the
        // reserved commands capped at `JOB_SLOTS` that cannot happen, and were
        // it to, a flag left standing would mean no later post ever rouses the
        // loop again: give it back so the next post retries. The loop runs the
        // lane step at the top of every pass either way, so a refused wake
        // costs latency and not an answer.
        self.wake_pending.store(false, Ordering::Release);
    }

    /// Clears the pending wake. The script loop calls this when it takes the
    /// wake, immediately before the pass that drains the return queue, so a
    /// return posted while the flag stood is drained by that pass and the next
    /// post is free to rouse the loop again.
    pub fn clear_wake(&self) {
        self.wake_pending.store(false, Ordering::Release);
    }

    /// The next syscall sequence number (`SyscallContext.NextSeq`).
    pub fn next_seq(&self) -> u64 {
        // The counter starts at 1 and wraps only past u64::MAX, a count no
        // region reaches; the wrap is benign (a reused number still matches
        // its own parked call).
        self.seq.fetch_add(1, Ordering::AcqRel)
    }

    /// Dequeues one service call, waiting up to the idle timeout. `None` when
    /// the worker should exit: stopping, or idle past the timeout with an empty
    /// queue (`ServiceLoop` 1149-1174).
    fn dequeue_service(&self) -> Option<Arc<LaneCall>> {
        let mut queue = lane_lock(&self.service_queue);
        loop {
            if self.stopping.load(Ordering::Acquire) {
                return None;
            }
            if let Some(call) = queue.pop_front() {
                return Some(call);
            }
            // The queue is empty: wait for a call or the idle timeout, the
            // pin's `m_ServiceSignal.Wait(ServiceThreadIdleMs)`. The idle
            // count brackets the wait, as `ServiceLoop` does.
            self.service_idle.fetch_add(1, Ordering::AcqRel);
            let (waited, timeout) = match self
                .service_signal
                .wait_timeout(queue, Duration::from_millis(SERVICE_THREAD_IDLE_MS))
            {
                Ok(pair) => pair,
                // The queue mutex is never poisoned across the wait (the
                // lane recovers a poison everywhere else), so the guard is
                // taken from the poison as it is.
                Err(poisoned) => poisoned.into_inner(),
            };
            self.service_idle.fetch_sub(1, Ordering::AcqRel);
            queue = waited;
            if timeout.timed_out() && queue.is_empty() && !self.stopping.load(Ordering::Acquire) {
                // Idle long enough and nothing arrived: give the thread back.
                return None;
            }
        }
    }

    /// Dequeues one async call, `None` when the queue is empty (`DrainAsyncQueue`
    /// 3503-3523's `TryDequeue`).
    fn dequeue_async(&self) -> Option<Arc<LaneCall>> {
        lane_lock(&self.async_queue).pop_front()
    }

    /// Runs one service call on this worker (`RunServiceCall` 1176-1196): a
    /// call the deadline already answered is not run, a late answer is dropped,
    /// and the answer is posted once.
    fn run_service_call(&self, call: &LaneCall) {
        // The deadline already answered the script: do not perform the call
        // after the fact.
        if call.is_finished() {
            return;
        }
        let result = run_body(&call.body, &call.args);
        // The sweep may have answered the script while the body ran. The one
        // caller that flips `done` delivers; a late answer is dropped, as the
        // pin logs and returns.
        if !call.try_finish() {
            self.late_answer_dropped.fetch_add(1, Ordering::AcqRel);
            return;
        }
        self.post(match result {
            Ok(outcome) => LaneReturn {
                item: call.item,
                seq: call.seq,
                value: outcome.value,
                delay_ms: outcome.delay_ms,
                event: outcome.event,
                fault: None,
            },
            Err(fault) => LaneReturn {
                item: call.item,
                seq: call.seq,
                value: LaneAnswer::Void,
                delay_ms: 0,
                event: None,
                fault: Some(fault),
            },
        });
    }

    /// Runs one async call on this worker. The async lane has no deadline and
    /// no sweep, so the wrapper always posts exactly one return, as the pin's
    /// `RunAsync` `CompleteSyscall` does (`SyscallShim.cs` 1086-1106).
    fn run_async_call(&self, call: &LaneCall) {
        let result = run_body(&call.body, &call.args);
        self.post(match result {
            Ok(outcome) => LaneReturn {
                item: call.item,
                seq: call.seq,
                value: outcome.value,
                delay_ms: outcome.delay_ms,
                event: outcome.event,
                fault: None,
            },
            Err(fault) => LaneReturn {
                item: call.item,
                seq: call.seq,
                value: LaneAnswer::Void,
                delay_ms: 0,
                event: None,
                fault: Some(fault),
            },
        });
    }

    /// Puts a return on the queue the guarded apply drains
    /// (`m_SyscallReturns` 180).
    fn enqueue(&self, ret: LaneReturn) {
        lane_lock(&self.returns).push_back(ret);
    }

    /// Posts a return and rouses the script loop (`PostSyscallReturn`
    /// 1112-1116).
    fn post(&self, ret: LaneReturn) {
        self.enqueue(ret);
        self.rouse();
    }

    /// Takes the next posted return for the guarded apply, `None` when the
    /// queue is empty (`ProcessSyscallReturns` 3033-3078's drain).
    pub fn dequeue_return(&self) -> Option<LaneReturn> {
        lane_lock(&self.returns).pop_front()
    }

    /// Counts a return the apply's guard dropped.
    pub fn note_stale_return(&self) {
        self.stale_returns_dropped.fetch_add(1, Ordering::AcqRel);
    }

    /// Counts a return the deadline sweep posted.
    pub fn note_sweep_post(&self) {
        self.sweep_posts.fetch_add(1, Ordering::AcqRel);
    }

    /// Posts a return the deadline sweep produced: onto the return queue and
    /// counted for the `sweep returns` readout (`ProcessServiceDeadlines`
    /// 1212's `PostSyscallReturn`). It raises no wake. The sweep runs inside
    /// the script thread's own lane step, and that step's drain loop takes
    /// every return the sweep posted in the same pass, so a wake here would
    /// rouse a loop that is already past the point of asking: one more
    /// uncounted occupant of the channel the callers' reserved commands share,
    /// and one more reason for a region start to be refused on
    /// `script.command-queue` with no bound reached.
    pub(crate) fn post_sweep(&self, ret: LaneReturn) {
        self.enqueue(ret);
        self.note_sweep_post();
    }

    /// Stops every worker and waits for them to exit, at most
    /// [`LANE_JOIN_WAIT`] for all of them together. The script thread calls
    /// this on its way out, so an unbounded wait here is an unbounded region
    /// shutdown.
    ///
    /// A worker that is idle or between bodies sees `stopping` and exits at
    /// once, and the rouse below wakes the ones waiting on the service signal.
    /// A worker already inside a body does not re-check anything: the pin's own
    /// loop has no stop flag to re-check there (`RunServiceCall` 1176-1196
    /// guards only against the deadline, and `ServiceLoop` 1149-1174 exits only
    /// on its idle timeout), so a body stuck on I/O holds its thread until the
    /// body returns. The service deadline answers the script at 35 s and
    /// releases nothing: the worker and its slot of the [`SERVICE_CALL_THREADS`]
    /// cap stay held for as long as the body stays stuck.
    ///
    /// # Release path
    ///
    /// At the deadline every worker still running is reported on
    /// `script.lane-join` and abandoned deliberately. That is the pin's own
    /// treatment of these threads, taken one bound later: the pin never waits
    /// for them at all (`PhloxExecutionScheduler.Stop()` is an empty body,
    /// `PhloxExecutionScheduler.cs` 1382-1384), and the one bounded join in its
    /// shutdown gives up after 5000 ms and saves anyway
    /// (`PhloxMasterScheduler.cs` 79, 97; `PhloxEngine.cs` 764-768).
    ///
    /// The deadline is the only bound available here, not a choice to wait less
    /// than the work deserves. A body is an arbitrary [`LaneBody`] closure, so
    /// nothing outside it can interrupt it: a cancellation flag the body would
    /// have to poll does not reach a body blocked inside a service call's own
    /// I/O, and a thread cannot be stopped from outside. The pin's service
    /// threads are `IsBackground = true` and outlive `RemoveRegion` the same
    /// way (`PhloxExecutionScheduler.cs` 1139-1144), so an abandoned worker is
    /// what the reference does, with a bound the reference does not have. What
    /// a body must not do is outlive its region by touching region
    /// state: the lane hands it owned [`LaneArg`] text and takes owned answers
    /// back, so a body that captures the region instead is a fault the service
    /// wiring must not write.
    ///
    /// Abandoning is safe because nothing is freed under the thread: it keeps
    /// [`LaneCore`] alive behind its own `Arc`, and its handle is dropped, which
    /// detaches it. The body runs to completion, the return goes onto a queue
    /// nobody drains any more, and the wake finds a channel whose receiver is
    /// gone — both harmless. The number abandoned is bounded by the live worker
    /// cap, [`SERVICE_CALL_THREADS`] service threads plus [`ASYNC_WORKERS`]
    /// async workers, and each one exits by itself once its body returns.
    pub fn stop_and_join(&self) {
        // The store and the rouse take the queue lock the workers check
        // `stopping` under before they wait on the signal. A worker that has
        // just read the flag clear and has not yet started its wait would
        // otherwise miss the rouse below and sleep the whole 30 s idle
        // timeout: the join would then spend its budget, abandon a thread that
        // was one notification away from exiting, and report `script.lane-join`
        // for it. `notify_all` does not block, so holding the lock across it
        // cannot deadlock.
        {
            let _queue = lane_lock(&self.service_queue);
            self.stopping.store(true, Ordering::Release);
            // Rouse the idle service workers so they see the stop and exit.
            self.service_signal.notify_all();
        }
        let workers = std::mem::take(&mut *lane_lock(&self.workers));
        // One budget for the whole join, as the pin gives its own thread join
        // one 5000 ms rather than a fresh wait per thread.
        let started = Instant::now();
        let until = started + LANE_JOIN_WAIT;
        let mut abandoned = 0usize;
        for worker in &workers {
            match worker.exited.try_recv() {
                // Exited, or panicked on the way out: either way the thread is
                // gone and its handle needs no join.
                Ok(()) | Err(TryRecvError::Disconnected) => continue,
                Err(TryRecvError::Empty) => {}
            }
            // Once the budget is spent the workers behind the first overrun
            // cost no wait each: they are abandoned at once.
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() || worker.exited.recv_timeout(remaining).is_err() {
                abandoned += 1;
            }
        }
        // The `workers` vector leaves scope when this returns and every handle
        // in it is dropped there, including the ones whose worker never
        // signalled: dropping a `JoinHandle` detaches its thread rather than
        // leaking it, and that thread exits by itself once its body returns.
        if abandoned > 0 {
            // The bound is a wait, so the readout carries the wait that crossed
            // it and not the count of workers it abandoned: `configured=5000
            // observed=2` pairs a millisecond budget with a headcount and reads
            // as nowhere near the limit. The elapsed wait is the quantity that
            // reached the bound, in the bound's unit, as `regex.match-timeout`
            // reports its own.
            let waited = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            drop_bound(
                SCRIPT_LANE_JOIN,
                Kind::Hard,
                u64::try_from(LANE_JOIN_WAIT.as_millis()).unwrap_or(u64::MAX),
                waited,
                "lane stop",
            );
        }
    }

    /// Reads the counters for the [`LaneStats`] the script thread assembles.
    pub(crate) fn snapshot(&self) -> CoreCounters {
        CoreCounters {
            service_threads: self.service_workers.load(Ordering::Acquire),
            service_idle: self.service_idle.load(Ordering::Acquire),
            async_workers: self.async_workers.load(Ordering::Acquire),
            async_queued: lane_lock(&self.async_queue).len(),
            sweep_posts: self.sweep_posts.load(Ordering::Acquire),
            late_answer_dropped: self.late_answer_dropped.load(Ordering::Acquire),
            stale_returns_dropped: self.stale_returns_dropped.load(Ordering::Acquire),
        }
    }
}

/// Hands a service-lane call to the lane: queue it, start a worker if the cap
/// allows, and rouse an idle one (`DeferServiceCall` 1122-1129).
pub(crate) fn defer(core: &Arc<LaneCore>, call: Arc<LaneCall>) {
    lane_lock(&core.service_queue).push_back(call);
    ensure_service_thread(core);
    // The pin releases the signal after starting a thread; the rouse wakes an
    // idle worker to take the call.
    core.service_signal.notify_one();
}

/// Hands an async-lane call to the lane: queue it and start a drain worker if
/// the cap allows (`PerformAsyncCall` 3480-3484).
pub(crate) fn perform(core: &Arc<LaneCore>, call: Arc<LaneCall>) {
    lane_lock(&core.async_queue).push_back(call);
    ensure_async_worker(core);
}

/// The counters [`LaneCore::snapshot`] reads.
pub(crate) struct CoreCounters {
    service_threads: usize,
    service_idle: usize,
    async_workers: usize,
    async_queued: usize,
    sweep_posts: u64,
    late_answer_dropped: u64,
    stale_returns_dropped: u64,
}

/// One recorded lane worker: its thread's handle and the signal that thread
/// sends on the way out.
///
/// The stop join waits on the signal rather than on the handle because the
/// join is bounded ([`LANE_JOIN_WAIT`]) and a `JoinHandle` has no timed join.
/// A worker that never signals — a body stuck on I/O, which no stop flag
/// reaches — is abandoned deliberately: dropping the handle detaches the
/// thread, which then runs its body to completion and exits by itself, holding
/// [`LaneCore`] alive behind its own `Arc`.
struct Worker {
    /// The thread's handle. Dropped, not joined, when the wait runs out.
    handle: JoinHandle<()>,
    /// One message when the worker's thread returns, and disconnected when the
    /// thread panicked on the way — either way a thread that is gone.
    exited: Receiver<()>,
}

impl Worker {
    /// Whether the thread has finished. This never goes back to false, so once
    /// true the prune is certain to drop the entry.
    fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }
}

/// Starts one lane worker and records it for the stop join. `run` is the
/// worker's loop; the thread signals its exit when `run` returns. `Err` means
/// the thread could not start, and the caller gives its worker count back.
fn spawn_worker(
    core: &Arc<LaneCore>,
    name: &'static str,
    run: fn(Arc<LaneCore>),
) -> Result<(), ()> {
    let (exited_tx, exited_rx) = mpsc::channel();
    let spawned = Arc::clone(core);
    let handle = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            run(spawned);
            // Sent whatever the loop returned: the stop join waits on this and
            // not on the handle, so a worker that never reaches it is the one
            // that gets abandoned and reported.
            let _ = exited_tx.send(());
        });
    match handle {
        Ok(handle) => {
            record_worker(
                core,
                Worker {
                    handle,
                    exited: exited_rx,
                },
            );
            Ok(())
        }
        Err(_) => Err(()),
    }
}

/// Records a started worker for the stop join, pruning the entries whose
/// threads already exited: service threads exit on the idle timeout and
/// drained async workers exit when the queue empties, so without pruning the
/// vector would grow with every spawn. A finished thread needs no join. The
/// live workers are capped by the counters ([`SERVICE_CALL_THREADS`],
/// [`ASYNC_WORKERS`]), so the vector holds at most the cap plus the entry
/// being recorded — a bound, not a limit: no call is ever refused for it.
fn record_worker(core: &LaneCore, worker: Worker) {
    let mut workers = lane_lock(&core.workers);
    workers.retain(|worker| !worker.is_finished());
    workers.push(worker);
}

/// Starts a service worker unless one is idle or the cap is reached
/// (`EnsureServiceThread` 1131-1145): an idle worker is roused by the caller's
/// signal, otherwise a thread is started while under [`SERVICE_CALL_THREADS`],
/// one at a time so a burst cannot exceed the cap.
fn ensure_service_thread(core: &Arc<LaneCore>) {
    if core.service_idle.load(Ordering::Acquire) > 0 {
        // An idle worker is already waiting; the caller's rouse reaches it.
        return;
    }
    loop {
        let current = core.service_workers.load(Ordering::Acquire);
        if current >= SERVICE_CALL_THREADS {
            return;
        }
        if core
            .service_workers
            .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            if spawn_worker(core, "ferroan-service", service_worker).is_err() {
                // The thread did not start: give the count back so the next
                // defer can try again.
                core.service_workers.fetch_sub(1, Ordering::AcqRel);
            }
            // The pin starts one thread per call and returns; the CAS loop
            // re-checks only on a lost race.
            return;
        }
    }
}

/// Starts an async drain worker unless the cap is reached (`EnsureAsyncWorker`
/// 3486-3500): a CAS loop so a burst of posts can never exceed
/// [`ASYNC_WORKERS`], one worker per call while the queue is not empty.
fn ensure_async_worker(core: &Arc<LaneCore>) {
    while !lane_lock(&core.async_queue).is_empty() {
        let current = core.async_workers.load(Ordering::Acquire);
        if current >= ASYNC_WORKERS {
            return;
        }
        if core
            .async_workers
            .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            if spawn_worker(core, "ferroan-async", async_worker).is_err() {
                core.async_workers.fetch_sub(1, Ordering::AcqRel);
                return;
            }
            return;
        }
    }
}

/// One service worker's loop (`ServiceLoop` 1149-1174): dequeue and run until
/// stopping or idle past the timeout, then give the thread back and re-kick if
/// a call landed meanwhile.
fn service_worker(core: Arc<LaneCore>) {
    while let Some(call) = core.dequeue_service() {
        core.run_service_call(&call);
    }
    // The pin's `finally`: decrement the live count, and re-kick so a call
    // that landed between the empty check and the decrement is never stranded.
    core.service_workers.fetch_sub(1, Ordering::AcqRel);
    if !core.stopping.load(Ordering::Acquire) && !lane_lock(&core.service_queue).is_empty() {
        ensure_service_thread(&core);
    }
}

/// One async drain worker's loop (`DrainAsyncQueue` 3503-3523): dequeue in
/// strict FIFO order and run until the queue empties, then exit so an idle
/// region holds no thread, re-kicking if a call landed meanwhile.
fn async_worker(core: Arc<LaneCore>) {
    while let Some(call) = core.dequeue_async() {
        if core.stopping.load(Ordering::Acquire) {
            break;
        }
        core.run_async_call(&call);
    }
    // The pin's `finally`: decrement, and re-kick so an item that landed
    // between the failed dequeue and the decrement cannot strand.
    core.async_workers.fetch_sub(1, Ordering::AcqRel);
    if !core.stopping.load(Ordering::Acquire) && !lane_lock(&core.async_queue).is_empty() {
        ensure_async_worker(&core);
    }
}

/// The function name's bound, the same as `kLaneFunctionBytes` in
/// `executor.cpp`: LSL function names are short identifiers, and the record
/// holds the name the closure was registered under.
const MAX_LANE_FUNCTION_BYTES: usize = 128;

/// The request wire's argument kinds (`executor.cpp` `LaneArgKind`).
const WIRE_ARG_STRING: u8 = 0;
const WIRE_ARG_KEY: u8 = 1;
const WIRE_ARG_INT: u8 = 2;

/// Parses the request wire the host function packed
/// (`[u32 fn_len][fn bytes][u32 count][args...]`, each argument
/// `[u8 kind][u32 len][bytes]` or `[u8 kind][i64 value]`, little endian).
/// Every length is checked against the wire before it is copied, so a wire the
/// shim could not have produced is a clean fault, not an out-of-bounds read.
/// The wire is the script's own strings and keys, bounded by the engine's
/// memory account before the shim copied it.
pub(crate) fn parse_request(wire: &[u8]) -> Result<(String, Vec<LaneArg>), LaneFault> {
    let truncated = || LaneFault {
        message: "lane request is truncated".to_owned(),
    };
    let mut at = 0usize;
    let read_u32 = |at: &mut usize| -> Result<u32, LaneFault> {
        if wire.len().saturating_sub(*at) < 4 {
            return Err(truncated());
        }
        let value = u32::from_le_bytes([wire[*at], wire[*at + 1], wire[*at + 2], wire[*at + 3]]);
        *at += 4;
        Ok(value)
    };
    let fn_len = usize::try_from(read_u32(&mut at)?).map_err(|_| truncated())?;
    if fn_len > MAX_LANE_FUNCTION_BYTES {
        return Err(LaneFault {
            message: "lane function name is too long".to_owned(),
        });
    }
    if wire.len().saturating_sub(at) < fn_len {
        return Err(truncated());
    }
    let function = String::from_utf8_lossy(&wire[at..at + fn_len]).into_owned();
    at += fn_len;
    let count = read_u32(&mut at)?;
    let mut args = Vec::new();
    // Every argument consumes at least its kind byte plus a length or value,
    // so a count the wire cannot carry faults on the first short argument.
    for _ in 0..count {
        if wire.len().saturating_sub(at) < 1 {
            return Err(truncated());
        }
        let kind = wire[at];
        at += 1;
        match kind {
            WIRE_ARG_STRING | WIRE_ARG_KEY => {
                let len = usize::try_from(read_u32(&mut at)?).map_err(|_| truncated())?;
                if wire.len().saturating_sub(at) < len {
                    return Err(truncated());
                }
                let bytes = wire[at..at + len].to_vec();
                at += len;
                args.push(if kind == WIRE_ARG_STRING {
                    LaneArg::String(bytes)
                } else {
                    LaneArg::Key(bytes)
                });
            }
            WIRE_ARG_INT => {
                if wire.len().saturating_sub(at) < 8 {
                    return Err(truncated());
                }
                let value = i64::from_le_bytes([
                    wire[at],
                    wire[at + 1],
                    wire[at + 2],
                    wire[at + 3],
                    wire[at + 4],
                    wire[at + 5],
                    wire[at + 6],
                    wire[at + 7],
                ]);
                at += 8;
                args.push(LaneArg::Int(value));
            }
            _ => {
                return Err(LaneFault {
                    message: "lane request has an unknown argument kind".to_owned(),
                });
            }
        }
    }
    Ok((function, args))
}

/// What handing a parked call to the lane decided.
pub(crate) enum LanePark {
    /// The call went to the lane (deferred on the service lane, or performed on
    /// the async lane): the session stays parked until the lane's answer
    /// resumes it.
    Handed,
    /// The call ran inline on the script thread, as [`LaneMode::Never`] keeps
    /// every defer inline: store this outcome and resume the parked handler.
    Inline(Result<LaneOutcome, LaneFault>),
}

/// The script thread's side of the lane: the outstanding service calls the
/// sweep reads, the parked map the guarded apply checks, the registered bodies,
/// the mode and the clock. It is never `Send` — the script thread owns it, as
/// the pin owns `m_OutstandingServiceCalls` on its scheduler thread
/// (`PhloxExecutionScheduler.cs` 197-198).
pub(crate) struct Lane {
    /// The shared queues, workers, returns and counters.
    core: Arc<LaneCore>,
    /// Service calls handed to the lane and not yet swept
    /// (`m_OutstandingServiceCalls` 198).
    outstanding: Vec<Arc<LaneCall>>,
    /// The sessions parked in a lane call and their sequence numbers, the
    /// apply guard's counterpart to the pin's `RunState == Syscall` and
    /// `SyscallSeq` checks (`ProcessSyscallReturns` 3041-3050).
    parked: HashMap<Uuid, u64>,
    /// The registered bodies, keyed by the LSL function name.
    registration: HashMap<String, LaneRegistration>,
    /// The deferral mode.
    mode: LaneMode,
    /// The lane's clock.
    clock: LaneClock,
}

impl Lane {
    /// A new lane on the script thread.
    pub(crate) fn new(core: Arc<LaneCore>, mode: LaneMode, clock: LaneClock) -> Lane {
        Lane {
            core,
            outstanding: Vec::new(),
            parked: HashMap::new(),
            registration: HashMap::new(),
            mode,
            clock,
        }
    }

    /// Registers the body one LSL function runs (the test seam and the service
    /// wiring's seat).
    pub(crate) fn register(&mut self, function: String, registration: LaneRegistration) {
        self.registration.insert(function, registration);
    }

    /// The current lane time in milliseconds.
    pub(crate) fn now(&self) -> u64 {
        self.clock.now()
    }

    /// Whether the lane clock shares the region sessions' monotonic basis, so
    /// the loop may fold the earliest deadline into its wait.
    pub(crate) fn clock_is_monotonic(&self) -> bool {
        self.clock.is_monotonic()
    }

    /// Hands a parked call to the lane. The request's function name and parsed
    /// arguments come from the wire the host function recorded; the
    /// registration for that name decides the lane, the failure value and the
    /// body. A function with no registration faults the session: the bodies
    /// arrive with the service wiring, the seam the pin's shim bodies sit
    /// behind.
    pub(crate) fn defer(
        &mut self,
        item: Uuid,
        function: &str,
        args: Vec<LaneArg>,
    ) -> Result<LanePark, LaneFault> {
        let Some(registration) = self.registration.get(function).cloned() else {
            return Err(LaneFault {
                message: format!("no service body is registered for {function}"),
            });
        };
        // The async lane (`RunAsync`) is not gated by the mode: it always runs
        // on the drain workers.
        if registration.kind == LaneKind::Async {
            let seq = self.core.next_seq();
            let call = Arc::new(LaneCall {
                item,
                seq,
                // The async lane has no deadline; the field is unused.
                deadline: 0,
                done: AtomicBool::new(false),
                failure: LaneAnswer::Void,
                body: registration.body,
                args,
            });
            self.parked.insert(item, seq);
            perform(&self.core, call);
            return Ok(LanePark::Handed);
        }
        // The service lane (`Defer`): `Never` keeps every call inline, as the
        // pin's null `DeferServiceCall` does (`PhloxExecutionScheduler.cs`
        // 274); `Auto` and `Always` hand it to the lane, the stub advisor
        // deferring every call.
        if self.mode == LaneMode::Never {
            // The same guard a worker's body gets, and a stricter need for it:
            // this path runs the body on the script thread, so an unwind out of
            // it takes every held session with it rather than one worker's slot.
            return Ok(LanePark::Inline(run_body(&registration.body, &args)));
        }
        let seq = self.core.next_seq();
        let deadline = self.clock.now().saturating_add(SERVICE_CALL_TIMEOUT_MS);
        let call = Arc::new(LaneCall {
            item,
            seq,
            deadline,
            done: AtomicBool::new(false),
            failure: registration.failure,
            body: registration.body,
            args,
        });
        self.parked.insert(item, seq);
        // The pin adds to the outstanding list before queueing
        // (`DeferServiceCall` 1124-1127).
        self.outstanding.push(Arc::clone(&call));
        defer(&self.core, call);
        Ok(LanePark::Handed)
    }

    /// The deadline sweep (`ProcessServiceDeadlines` 1199-1216), run on the
    /// script thread: a finished call is dropped without a second delivery, a
    /// call past its deadline resumes the script with the failure value, and
    /// its late answer is then dropped by the sequence number.
    pub(crate) fn sweep(&mut self, now: u64) {
        if self.outstanding.is_empty() {
            return;
        }
        let mut index = self.outstanding.len();
        while index > 0 {
            index -= 1;
            let call = Arc::clone(&self.outstanding[index]);
            if call.is_finished() {
                // The worker already answered: drop it without delivering again.
                self.outstanding.remove(index);
                continue;
            }
            if now < call.deadline {
                continue;
            }
            if call.try_finish() {
                // The deadline won: the script resumes with the failure value.
                self.core.post_sweep(LaneReturn {
                    item: call.item,
                    seq: call.seq,
                    value: call.failure.clone(),
                    delay_ms: 0,
                    event: None,
                    fault: None,
                });
            }
            self.outstanding.remove(index);
        }
    }

    /// The earliest unfinished service deadline minus `now`, the pin's
    /// `EarliestServiceDeadline` (1218-1224) as a delta; `None` when nothing
    /// is outstanding.
    pub(crate) fn earliest_deadline_delta(&self, now: u64) -> Option<u64> {
        self.outstanding
            .iter()
            .filter(|call| !call.is_finished())
            .map(|call| call.deadline.saturating_sub(now))
            .min()
    }

    /// The guarded apply's sequence check (`ProcessSyscallReturns`
    /// 3041-3050): a return is applied when its script is still held and still
    /// parked in the call the return's sequence number names. A return whose
    /// script is gone, not parked, or parked in a newer call is dropped and
    /// counted. `true` passes the guard and clears the parked entry.
    pub(crate) fn guard_return(&mut self, ret: &LaneReturn, item_held: bool) -> bool {
        if !item_held {
            // The script is gone (derezzed or closed): the return has nowhere
            // to land.
            self.core.note_stale_return();
            return false;
        }
        match self.parked.get(&ret.item) {
            Some(&seq) if seq == ret.seq => {
                self.parked.remove(&ret.item);
                true
            }
            // Not parked, or parked in a newer call: a late answer for a call
            // the script has left.
            _ => {
                self.core.note_stale_return();
                false
            }
        }
    }

    /// Forgets a session the thread is closing (derezzed or faulted): its
    /// parked entry goes, and a service call it still holds is left to the
    /// sweep, whose return the guard then drops.
    pub(crate) fn forget(&mut self, item: Uuid) {
        self.parked.remove(&item);
        self.outstanding.retain(|call| call.item != item);
    }

    /// The lane's readout.
    pub(crate) fn stats(&self) -> LaneStats {
        let now = self.clock.now();
        let counters = self.core.snapshot();
        LaneStats {
            mode: self.mode,
            service_call_threads: SERVICE_CALL_THREADS,
            service_timeout_ms: SERVICE_CALL_TIMEOUT_MS,
            async_workers_cap: ASYNC_WORKERS,
            outstanding: self.outstanding.len(),
            earliest_deadline_delta: self.earliest_deadline_delta(now),
            service_threads: counters.service_threads,
            service_idle: counters.service_idle,
            async_workers: counters.async_workers,
            async_queued: counters.async_queued,
            parked: self.parked.len(),
            sweep_posts: counters.sweep_posts,
            late_answer_dropped: counters.late_answer_dropped,
            stale_returns_dropped: counters.stale_returns_dropped,
        }
    }

    /// The shared core, for the script thread's stop and stats paths.
    pub(crate) fn core(&self) -> &Arc<LaneCore> {
        &self.core
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `record_worker` prunes the handles whose threads already exited, so the
    /// stop-join vector stays bounded by the live worker cap: without the
    /// prune, every spawn after an idle service thread or a drained async
    /// worker exited would add one more finished handle, for the region's
    /// lifetime. A wrong implementation that never prunes leaves the finished
    /// handles in, and the bound below goes red.
    #[test]
    fn record_worker_prunes_finished_handles() {
        let core = LaneCore::new(Arc::new(|| true));
        for _ in 0..3 {
            spawn_worker(&core, "ferroan-test", |_| {}).unwrap();
        }
        // Wait for the three to exit; `is_finished` never goes back to false,
        // so once true the prune is certain to drop them.
        let until = Instant::now() + Duration::from_secs(5);
        while lane_lock(&core.workers)
            .iter()
            .any(|worker| !worker.is_finished())
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        spawn_worker(&core, "ferroan-test", |_| {}).unwrap();
        let workers = lane_lock(&core.workers);
        let live = workers
            .iter()
            .filter(|worker| !worker.is_finished())
            .count();
        assert!(
            workers.len() <= live + 1,
            "the vector holds {} handles with {} live: finished handles were never pruned",
            workers.len(),
            live
        );
    }

    /// `Never` mode runs the body on the script thread, so it needs the guard a
    /// worker's body gets and more: an unwind out of the script thread takes
    /// every held session with it, not one worker's slot. The fault carries the
    /// body's own text, as on the workers.
    #[test]
    fn a_panicking_body_in_never_mode_faults_instead_of_unwinding() {
        let core = LaneCore::new(Arc::new(|| true));
        let mut lane = Lane::new(
            Arc::clone(&core),
            LaneMode::Never,
            LaneClock::Injected {
                cell: Arc::new(AtomicU64::new(0)),
            },
        );
        lane.register(
            "llRequestUsername".to_owned(),
            LaneRegistration {
                kind: LaneKind::Service,
                failure: LaneAnswer::Void,
                body: Arc::new(|_args| panic!("the body is broken")),
            },
        );
        let park = lane
            .defer(Uuid::from_u128(1), "llRequestUsername", Vec::new())
            .expect("the inline call faults rather than unwinding");
        let fault = match park {
            LanePark::Inline(Err(fault)) => fault,
            LanePark::Inline(Ok(_)) => panic!("the inline call answered instead of faulting"),
            LanePark::Handed => {
                panic!("the inline call went to the lane instead of running inline")
            }
        };
        assert_eq!(fault.message, "the body is broken");
    }

    /// A return for the rouse tests. The value never reaches the guarded apply
    /// here; only the queue, the counter and the wake are under test.
    fn rouse_return() -> LaneReturn {
        LaneReturn {
            item: Uuid::from_u128(1),
            seq: 1,
            value: LaneAnswer::Void,
            delay_ms: 0,
            event: None,
            fault: None,
        }
    }

    /// A core whose wake counts the sends it is asked for and reports whether
    /// the channel took it.
    fn counting_core(rouses: &Arc<AtomicUsize>, taken: bool) -> Arc<LaneCore> {
        let counter = Arc::clone(rouses);
        LaneCore::new(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            taken
        }))
    }

    /// A burst of posted returns rouses the script loop once, not once per
    /// return. The wake shares the command channel with the callers' reserved
    /// commands and occupies no `script.command-queue` slot, so an uncounted
    /// wake per post is the crowd that makes a region start be refused on
    /// `script.command-queue` although the published bound was not reached: a
    /// hundred workers answering at once would fill the channel ahead of every
    /// caller. Clearing the flag when the loop takes the wake is what lets the
    /// next post rouse again, and the loop's own lane step drains the returns
    /// in the pass that follows, so a return posted while the flag stood needs
    /// no wake of its own.
    #[test]
    fn a_burst_of_posts_rouses_the_loop_once_until_it_takes_the_wake() {
        let rouses = Arc::new(AtomicUsize::new(0));
        let core = counting_core(&rouses, true);
        for _ in 0..200 {
            core.post(rouse_return());
        }
        assert_eq!(
            rouses.load(Ordering::SeqCst),
            1,
            "200 posted returns raised {} wakes",
            rouses.load(Ordering::SeqCst)
        );
        assert_eq!(
            lane_lock(&core.returns).len(),
            200,
            "coalescing the wake must not coalesce the returns"
        );
        assert!(core.wake_pending.load(Ordering::SeqCst));
        // The loop takes the wake, then runs the pass that drains the queue.
        core.clear_wake();
        core.post(rouse_return());
        assert_eq!(
            rouses.load(Ordering::SeqCst),
            2,
            "the lane stopped rousing after the loop took the wake"
        );
    }

    /// A wake the command channel refuses gives the pending flag back. The
    /// channel carries `JOB_SLOTS` reserved commands plus the one wake slot,
    /// so a refusal cannot happen while the coalescing holds; were it to, a
    /// flag left standing would mean no later post ever rouses the loop again,
    /// and the degraded behaviour has to be one wake per post rather than none.
    #[test]
    fn a_refused_wake_leaves_the_lane_rousing_again() {
        let rouses = Arc::new(AtomicUsize::new(0));
        let core = counting_core(&rouses, false);
        for _ in 0..3 {
            core.post(rouse_return());
        }
        assert_eq!(
            rouses.load(Ordering::SeqCst),
            3,
            "a refused wake must not silence the lane"
        );
        assert!(
            !core.wake_pending.load(Ordering::SeqCst),
            "the pending wake stood after the channel refused it"
        );
    }

    /// The deadline sweep posts without rousing. The sweep runs inside the
    /// script thread's own lane step and that step's drain loop takes every
    /// return it posted in the same pass, so a wake there rouses a loop that
    /// is already past the point of asking: one more uncounted occupant of the
    /// shared channel. This is the crowd the review's failure scenario is made
    /// of — a sweep answering every expired call at once posts one return per
    /// call, so 64 expiring deadlines would put 64 wakes ahead of the next
    /// caller's command.
    #[test]
    fn the_deadline_sweep_posts_without_rouses() {
        let rouses = Arc::new(AtomicUsize::new(0));
        let core = counting_core(&rouses, true);
        for _ in 0..70 {
            core.post_sweep(rouse_return());
        }
        assert_eq!(
            rouses.load(Ordering::SeqCst),
            0,
            "the sweep raised {} wakes on the script thread's own channel",
            rouses.load(Ordering::SeqCst)
        );
        assert_eq!(lane_lock(&core.returns).len(), 70);
        assert_eq!(
            core.sweep_posts.load(Ordering::SeqCst),
            70,
            "the sweep's returns must still count for the readout"
        );
        // A worker's own answer still rouses, and still coalesces.
        core.post(rouse_return());
        assert_eq!(rouses.load(Ordering::SeqCst), 1);
    }
}

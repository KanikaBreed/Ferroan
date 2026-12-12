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
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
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
//   Source/Phlox.ScriptEngine/PhloxMasterScheduler.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//   (both files identical at OpenSim-NGC/OpenSim-Tranquillity @
//   7dbaf74dd6d4c520d31875b7e37a31fade29323a)
// The wake rule follows CheckSleepingScripts, and the region-start sessions'
// loop follows DoWork, DoTimeslices and the master scheduler's WorkLoop. The
// C# sources are not copied.
// The script stats calls follow Scene.AddScriptExecutionTime,
// GetAndResetScriptExecutionTime and AddScriptEvents (Scene.cs), XMREngine's
// AddScriptEvents(1) (XMREngine.cs) and SceneGraph.AddActiveScripts
// (SceneGraph.cs) at the same revision, under the OpenSimulator BSD notice
// kept in src/stats.rs.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The script thread.
//!
//! D6 gives the SLua engine its own thread, the same shape as the region frame
//! thread: a named `std::thread` that starts, parks until it is told to stop,
//! and is joined by its owner. That thread opens [`crate::Executor`] and runs
//! its one chunk and the default script. The memory account runs on this
//! thread. It also owns the run queue and the sleep heap. A sleep leaves the run queue. When the injected clock reaches
//! that wake, `Wake::None` returns to the run queue. A timer, touch or
//! minimum-delay wake leaves the heap and stays ineligible until an event is
//! queued or a plain wake is due. One resume is one quanta window of a script
//! this thread keeps, and only once that script is not still asleep or waiting
//! after one of those other wakes. Another script can run while the first is
//! parked. A preempted script counts toward the run queue, and the next one
//! is refused before the engine opens it. A script that finishes or fails in
//! its first window leaves the run queue.
//! An eval or a memory call waits in its own one-deep mailbox and is copied
//! only after that slot accepts it. The default script and a schedule command wait on the
//! command queue, and each source is copied only after that queue accepts it.
//! `run_quanta` still runs one source to completion on this thread.
//!
//! The thread also keeps fresh region-start sessions for loaded prim items
//! ([`ScriptThread::region_start`]): the instance stays held by item id, as
//! the pin registers its interpreter by item id
//! (`PhloxExecutionScheduler.cs:372` `m_AllScripts`). The thread drives
//! those sessions itself, as the pin's master scheduler loop drives its
//! `DoWork` on its own thread (`PhloxMasterScheduler.cs` `WorkLoop`): it
//! wakes the sleepers whose time has come (`CheckSleepingScripts`), gives
//! every runnable session one drive, and goes round again while work is
//! pending; with none it waits for the next command or the earliest wake. A
//! start that sleeps parks on that loop's own sleep heap, and one that
//! leaves work after its slices goes back on its own run queue. The clock is
//! the thread's monotonic clock, apart from the injected clock
//! [`ScriptThread::tick`] serves. A parcel-paused session is never driven.
//! Every drive's says go to the session's [`RegionSink`] once, on this
//! thread. [`ScriptThread::region_state`] reads the record of the last
//! drive. The thread holds at most [`REGION_HELD`] sessions and refuses the
//! next with the `script.region-held` readout. A finished script stays held,
//! as the pin's interpreter stays registered while its script waits.
//!
//! The timers of P4.6 ride that loop: a session keeps one posted
//! queue, and a fired timer wake posts its `timer` event and makes the
//! session runnable, as `CheckSleepingScripts` posts; a drive delivers the
//! posted head at its delivery point and the `llSetTimerEvent` request the
//! drive recorded applies after it, as the pin's `SetTimer` runs inside the
//! script's call and `CheckAndResetTimer` re-arms at the delivery. The
//! clock is frozen for verification with [`ScriptThread::set_region_clock`],
//! the pin's testing clock source, and a frozen drain reports the
//! `script.region-pump-passes` or `script.region-pump-drives` cap when
//! sessions stay runnable — the passes bound the rounds, the drives bound
//! the script time they cost.
//!
//! The script stats account lives on this thread too (P4.17). Every default
//! script run is one dispatched event, `AddScriptEvents(1)` after YEngine's
//! `FINISHED` (`XMREngine.cs` 1839), and its elapsed time is measured here
//! around the native call. [`ScriptThread::end_frame`] folds that time as
//! `GetAndResetScriptExecutionTime` does once per frame (`Scene.cs`
//! 1999–2002) and stores the frame's sim FPS and dilation. A region with a
//! stats reporter uses [`ScriptThread::end_scene_frame`] instead, which
//! stores only the dilation: `llGetRegionFPS` reads the reporter's
//! `LastReportedSimFPS` (`LSL_Api.cs` 7869–7871), so only
//! [`ScriptThread::report_interval`] moves it. `ActiveScripts` is
//! the number of scripts this thread holds when the report is taken: rezzed
//! default scripts plus kept quanta sessions, as `SceneGraph.AddActiveScripts`
//! counts a script from rez to removal.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::sync::mpsc::{
    self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError,
};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use ferroan_diag::{
    Action, Hit, Kind, SCRIPT_CHAT_BYTES, SCRIPT_CHAT_NAME, SCRIPT_CHUNK_BYTES,
    SCRIPT_COMMAND_QUEUE, SCRIPT_PERMS_SESSIONS, SCRIPT_REGION_HELD, SCRIPT_REGION_PUMP_DRIVES,
    SCRIPT_REGION_PUMP_PASSES, SCRIPT_REGION_START_SLICES, SCRIPT_REZZED, SCRIPT_RUN_QUEUE,
    SCRIPT_SLEEP_HEAP, SCRIPT_SNAPSHOT_BYTES, SCRIPT_THREAD_MAILBOX, hit, refuse,
};
use uuid::Uuid;

use crate::events::{
    ListenPost, POST_MESSAGE_BYTES, POST_NAME_BYTES, PostRef, PostedQueue, SessionPost,
};
use crate::executor::{
    self, CHUNK_BYTES, ExecError, Executor, HeadOutcome, HostSay, HostScriptRun, MemoryFault,
    MemoryGrow, MemoryHost, MemoryPair, PermsRun, QuantaRun, QuantaSlice, REGION_START_SLICES,
    RanEvent, RegionSession, RegionStart, admit_memory_grow, admit_source_len, admit_state_len,
    memory_fault, memory_grow, memory_host, memory_pair, run_script, run_script_says,
    run_snapshot_script,
};
#[cfg(feature = "conformance")]
use crate::executor::{ConformanceCase, ConformanceRun, admit_conformance_name, run_conformance};
use crate::lane::{
    Lane, LaneClock, LaneCore, LaneFault, LaneMode, LanePark, LaneRegistration, LaneStats,
    parse_request,
};
use crate::ossl_gate::{GateFacts, OsslError, OsslGate};
use crate::routing::{Refusal, RezRouting, StartRouting, refuse_yengine_only_if};
use crate::scene::{SceneBridge, SceneOwner, drive_context};
use crate::snapshot::SNAPSHOT_BYTES;
use crate::stats::{RegionClock, ScriptAccount, ScriptWire};
use crate::throttles::EngineThrottles;

/// The name set on the script thread.
pub const THREAD_NAME: &str = "ferroan-script";

/// Pending wakes the script thread will hold.
///
/// Phlox's sleep heap has no cap. This bounds the heap to the 64 scripts it
/// serves, the same count as Phlox `MAX_EVENT_QUEUE_DEPTH`, counting distinct
/// scripts and not entries: a script the heap does not hold yet is refused
/// once [`SLEEP_HEAP`] are on it; each held script carries one wake per
/// kind: a plain sleep beside its timer, touch or minimum-delay wake (P4.6).
/// The non-plain wakes also reserve a waiting slot at admission, capped alike.
pub const SLEEP_HEAP: usize = 64;

/// Scripts waiting to run. Phlox does not cap this queue. Ferroan refuses
/// the 65th.
pub const RUN_QUEUE: usize = 64;

/// Default scripts the thread keeps counted after their `state_entry`.
///
/// Pin9 has no cap. Ferroan refuses the 65th, the same count as [`RUN_QUEUE`].
pub const REZZED: usize = 64;

/// Loaded prim scripts the thread keeps as fresh region-start sessions.
///
/// Pin9 registers every interpreter by item id with no cap
/// (`m_AllScripts`). Each held session is one native instance, so Ferroan
/// refuses the 65th before the engine opens it, the same count as
/// [`REZZED`]. A held script that finishes stays held, as the pin's
/// interpreter stays registered; a faulted one leaves. The count is no
/// larger than [`RUN_QUEUE`] or [`SLEEP_HEAP`], so the region sessions'
/// own run queue and sleep heap always have room for every held session.
pub const REGION_HELD: usize = 64;

const _: () = assert!(REGION_HELD <= RUN_QUEUE && REGION_HELD <= SLEEP_HEAP);

/// What one drive of a held region-start session hands its sink.
#[derive(Debug, Clone, PartialEq)]
pub enum RegionNote {
    /// The `llSay` messages the drive made, in order. Each say is handed
    /// over once. The pin's kill shout rides here too, as the say it is:
    /// one chat message on [`DEBUG_CHANNEL`], not on channel 0.
    Says(Vec<HostSay>),
    /// The events the drive ran to completion, in order (P4.6): the
    /// recording's event trace, the pin's completion list. The region's
    /// delivery ignores these; a verification harness collects them.
    Ran(Vec<RanEvent>),
    /// A drive the scheduler ran faulted or the engine refused it. The
    /// session closed with it and is no longer held.
    Fault(String),
    /// The script was killed by an unhandled error, as the pin's
    /// `TerminateWithError` kills it (`PhloxExecutionScheduler.cs`
    /// 3452-3476): the session closed with this note and the item is no
    /// longer held, the pin's shout has already gone over as a
    /// [`RegionNote::Says`] on [`DEBUG_CHANNEL`], and `message` is the
    /// engine's error message the pin carries in the shout, its
    /// `e.Message` (Q336).
    Killed {
        /// The engine's error message, the pin's `e.Message`.
        message: String,
    },
}

/// The chat channel the pin routes script error shouts on
/// (`SlConst.cs` 77, `ShoutError` `LSLSystemAPI.cs` 658-662). A viewer
/// routes it to the script-error window; the region's chat delivery
/// carries it once that delivery knows the channel.
pub const DEBUG_CHANNEL: i32 = 2147483647;

/// Where a held region-start session's notes go: every drive's says, and a
/// fault the scheduler met. It runs on the script thread, including inside
/// [`ScriptThread::region_start`] while the caller waits for the reply, so
/// it must not wait on the caller or on the region frame: hand the note to
/// a bounded queue and return.
pub type RegionSink = Box<dyn FnMut(RegionNote) + Send>;

/// One held script's saved thread, as [`ScriptThread::save_scripts`] writes
/// it for a restart.
///
/// `state` is the engine's `serializeState` payload for the script's thread:
/// the executor state only — sleep, memory limit, fault, the state registers
/// and the thread blob. Host state (listens, the timer, the queue, the
/// grants, the sensor repeat and the start parameter) is P4.27b and is not
/// in it. The asset the payload restores onto is the item's own compiled
/// bytecode, which the region reads again at the restart; the payload does
/// not carry it.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedScript {
    /// The item id the session is held by.
    pub item: Uuid,
    /// The engine's saved-thread payload, at most
    /// [`STATE_BYTES`](crate::STATE_BYTES) bytes.
    pub state: Vec<u8>,
}

/// Permission-grant sessions the thread keeps (P4.12).
///
/// Pin10 caps no per-thread session count; its scripts are region objects.
/// Each session keeps a native instance between its question and its answer,
/// so Ferroan refuses the 65th open, the same count as [`RUN_QUEUE`], and a
/// close frees the slot. The bound reports as `script.perms-sessions`.
pub const PERMS_SESSIONS: usize = 64;

/// `Stopwatch.Frequency` for the elapsed time measured on this thread. The
/// worker reads nanoseconds, and the script-stats fixture uses this frequency.
pub const TICK_FREQUENCY: i64 = 1_000_000_000;

/// Commands waiting for the script thread. The channel refuses the next
/// command once this many are already waiting. An eval uses [`MAILBOX`].
pub const COMMAND_QUEUE: usize = 64;

/// Evals the script thread holds at once. The worker may be inside another
/// command; this is only the waiting slot.
const MAILBOX: usize = 1;

/// One reserved eval plus the reserved commands.
const JOB_SLOTS: usize = MAILBOX + COMMAND_QUEUE;

/// The one slot the lane's wake holds besides [`JOB_SLOTS`]. The wake is not a
/// reserved command — it occupies no `script.command-queue` slot and is never
/// refused on one — so the channel carries one more place than the published
/// bound, and the bound itself stays what `reserve` admits. The lane rouses the
/// loop through at most one wake at a time (`LaneCore::rouse`), which is what
/// keeps that extra place enough.
const LANE_WAKE_SLOT: usize = 1;

/// Why a script was parked.
///
/// Phlox `WakeEvent`. Only [`Self::None`] returns to the run queue on its
/// own. A region session's timer wake posts the session's `timer` event
/// when the scheduler fires it and makes the session runnable (P4.6); on
/// the injected-clock lists a timer, touch or minimum-delay wake leaves the
/// heap and stays ineligible until an event is queued or a plain wake is
/// due, as those lists have no sessions to post.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// A plain sleep. The script returns to the run queue.
    None,
    /// A timer wake. The region sessions post the fired script's `timer`
    /// event when the scheduler fires the wake (P4.6).
    Timer,
    /// A touch repeat. This row does not post `touch`.
    Touch,
    /// The minimum event delay. Expiry does not run the script. An event
    /// queued afterwards, or a later plain wake, does.
    MinDelay,
}

/// One script still asleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sleeping {
    /// The id the caller parked.
    pub id: u64,
    /// The injected clock value that makes this wake due.
    pub ready_on: u64,
    /// Why it was parked.
    pub wake: Wake,
}

/// The run queue and the sleep heap after one tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    /// Scripts waiting to run, in arrival order.
    pub running: Vec<u64>,
    /// Scripts still asleep.
    pub sleeping: Vec<Sleeping>,
}

/// A held session's run state, as the pin's `RuntimeState.Status` spells it
/// for the states a held session reads between drives (P4.6's recording
/// reads `Waiting` and `Sleeping`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// The script is idle or queued: not in a handler and not parked in a
    /// sleep (`RuntimeState.Waiting`). An armed timer wake does not make a
    /// script sleep.
    Waiting,
    /// The script is parked in a sleep it asked for
    /// (`RuntimeState.Sleeping`).
    Sleeping,
}

impl RunState {
    /// The state's name as the pin spells it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Sleeping => "Sleeping",
        }
    }
}

/// What one held session's timer state reads at an observation point
/// (P4.6): the recording's engine read-backs — the applied interval, the
/// timer handle count, the armed-at reading, the scheduler's earliest
/// sleep-heap wake, the posted queue and the run state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    /// The scheduler clock's reading at the observation: the frozen clock
    /// when the thread's clock is frozen, else the thread's monotonic
    /// milliseconds since it started.
    pub now: u64,
    /// The applied timer interval in milliseconds (`RuntimeState.TimerInterval`),
    /// raw: a stopped timer holds 0 and a negative request holds its own
    /// value.
    pub interval_ms: i64,
    /// The timer handle count (`m_TimerHandles`): 0 or 1.
    pub handles: u64,
    /// The clock reading the timer was last armed at
    /// (`RuntimeState.TimerLastScheduledOn`), when this session armed one.
    pub armed_at: Option<u64>,
    /// The scheduler's earliest sleep-heap wake (the `DoWork` wake reading,
    /// `PhloxExecutionScheduler.cs` 1372), absolute, when the heap holds one.
    pub wake: Option<u64>,
    /// The posted queue's kinds, front first, as the recording's queue
    /// phrase spells them (`TIMER`, `LISTEN`).
    pub queue: Vec<&'static str>,
    /// The script's run state.
    pub runstate: RunState,
}

/// The report of one frozen-clock drain (P4.6's verification seam).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionPump {
    /// The scheduler passes the drain ran.
    pub passes: u64,
    /// The drives the drain ran: one per runnable session per pass, each
    /// worth up to [`REGION_START_SLICES`] × 2.5 ms. This is the work the
    /// passes cost, and [`REGION_PUMP_DRIVES`] the bound on it.
    pub drives: u64,
    /// The drain stopped at [`REGION_PUMP_PASSES`] or at
    /// [`REGION_PUMP_DRIVES`] with sessions still runnable; the readout of
    /// the cap that stopped it names it.
    pub capped: bool,
}

/// The script thread did not start, or it did not finish.
#[derive(Debug)]
pub enum ThreadError {
    /// `std::thread::Builder::spawn` failed.
    Spawn,
    /// The thread ended before it reported that it had started.
    Ready,
    /// The thread panicked. The panic stays on that thread.
    Join,
}

impl fmt::Display for ThreadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Spawn => "script thread did not start",
            Self::Ready => "script thread ended before it started",
            Self::Join => "script thread panicked",
        })
    }
}

impl Error for ThreadError {}

/// One posted listen event's body: the channel, the speaker's name bytes,
/// the sender key and the message bytes (`Command::PostListen`).
type ListenBody = (i32, Vec<u8>, [u8; 16], Vec<u8>);

enum Command {
    Eval {
        chunk: Receiver<Vec<u8>>,
        reply: Sender<Result<(i32, ThreadId), ExecError>>,
    },
    Script {
        source: Receiver<Vec<u8>>,
        lsl: bool,
        reply: Sender<Result<(HostSay, ThreadId), ExecError>>,
        /// Runs on this worker after the native say, before the reply.
        deliver: Box<dyn FnOnce(&HostSay) + Send>,
    },
    /// Like `Script`, but records every say the run made.
    ScriptSays {
        source: Receiver<Vec<u8>>,
        lsl: bool,
        reply: Sender<Result<HostScriptRun, ExecError>>,
    },
    /// One fresh region start of a loaded prim's LSL item, kept by `item`.
    /// `run` false is the parcel-paused start: compiled and queued, not run.
    /// `sink` takes every drive's says.
    RegionStart {
        item: Uuid,
        asset: Uuid,
        source: Receiver<Vec<u8>>,
        change: i32,
        run: bool,
        sink: RegionSink,
        /// The part, flags and engine layout the YEngine-only refusal names
        /// and reads when the compile refuses.
        routing: StartRouting,
        /// The host and item facts the OSSL gate reads for this session's
        /// gated calls (Q347). `None` drives with the nil host and no item.
        facts: Option<GateFacts>,
        /// Runs on this worker with the record, after the start ran or was
        /// refused. A completion, not a reply channel (Q432c): the region
        /// frame answers its own request loop while the start runs, so a
        /// `state_entry` that makes a scene call is answered instead of
        /// deadlocking the frame that waits for this command.
        done: Box<dyn FnOnce(Result<RegionStart, ScheduleError>) + Send>,
    },
    /// The record of the region-start session `item` keeps, if it is held.
    RegionState {
        item: Uuid,
        reply: Sender<Option<RegionStart>>,
    },
    /// Save every held script's thread. The command runs on this thread's
    /// command loop, which only runs between execute calls, so the save
    /// waits behind any drive in flight and reads a resting script.
    SaveAll {
        reply: Sender<Result<Vec<SavedScript>, ScheduleError>>,
    },
    /// Restore one saved script as a held session, driven by the scheduler
    /// from where its payload left it. `asset` is the script asset's UUID
    /// the pin's kill shout carries, as the region start's is (Q336). The
    /// body carries the source and the payload; the caller copies them only
    /// after the queue admits it.
    Restore {
        item: Uuid,
        asset: Uuid,
        body: Receiver<(Vec<u8>, Vec<u8>)>,
        sink: RegionSink,
        reply: Sender<Result<RegionStart, ScheduleError>>,
    },
    /// Run one LSL script with its snapshot globals written in. The source
    /// and the encoded globals arrive together, after the queue accepts them.
    Snapshot {
        body: Receiver<(Vec<u8>, Vec<u8>)>,
        reply: Sender<Result<(HostSay, ThreadId), ExecError>>,
    },
    /// Post one listen event to the held region-start session `item`
    /// (P4.6's stimulus seam: the region's chat delivery posts the events
    /// its listens match, once the wiring rows land). The body is the
    /// channel, the listener's name, the sender key and the message.
    PostListen {
        item: Uuid,
        body: Receiver<ListenBody>,
        reply: Sender<Result<(), ScheduleError>>,
    },
    /// The timer state of the held region-start session `item`, if it is
    /// held (P4.6's observation seam: the recording's engine read-backs).
    SessionState {
        item: Uuid,
        reply: Sender<Option<SessionState>>,
    },
    /// Freeze the region sessions' clock at `now`, or lift the freeze with
    /// `None`, and drain the scheduler at the reading (P4.6's verification
    /// seam, the pin's `Clock.SetSourceForTesting` with the harness's pump).
    /// The reply is the drain's report.
    SetRegionClock {
        now: Option<u64>,
        reply: Sender<Result<RegionPump, ScheduleError>>,
    },
    Grow {
        /// The grow request the boundary operation admits or refuses.
        requested: u64,
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryGrow, ExecError>>,
    },
    Host {
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryHost, ExecError>>,
    },
    Pair {
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryPair, ExecError>>,
    },
    Fault {
        source: Receiver<Vec<u8>>,
        reply: Sender<Result<MemoryFault, ExecError>>,
    },
    #[cfg(feature = "conformance")]
    Conformance {
        source: Receiver<Vec<u8>>,
        name: String,
        case: ConformanceCase,
        reply: Sender<Result<ConformanceRun, ExecError>>,
    },
    Stop,
    Enqueue {
        id: u64,
        reply: Sender<Result<(), ScheduleError>>,
    },
    Sleep {
        id: u64,
        ready_on: u64,
        wake: Wake,
        reply: Sender<Result<(), ScheduleError>>,
    },
    Tick {
        now: u64,
        reply: Sender<Result<Schedule, ScheduleError>>,
    },
    Quanta {
        source: Receiver<Vec<u8>>,
        clock_step: f64,
        quanta: f64,
        reply: Sender<Result<QuantaRun, ScheduleError>>,
    },
    Begin {
        id: u64,
        source: Receiver<Vec<u8>>,
        clock_step: f64,
        quanta: f64,
        reply: Sender<Result<QuantaSlice, ScheduleError>>,
    },
    Resume {
        id: u64,
        reply: Sender<Result<QuantaSlice, ScheduleError>>,
    },
    /// Open one permission-grant session (P4.12): run the source's
    /// `state_entry`, keep the script, and return the run's first
    /// observations. The task and owner keys are checked before the command
    /// is sent; the source is copied only after the queue accepts the request.
    PermsOpen {
        id: u64,
        source: Receiver<Vec<u8>>,
        task: String,
        owner: String,
        reply: Sender<Result<PermsRun, ScheduleError>>,
    },
    /// The host's answer to a session's pending question, and the run's
    /// observations after it.
    PermsAnswer {
        id: u64,
        granter: String,
        answer: i32,
        reply: Sender<Result<PermsRun, ScheduleError>>,
    },
    /// Close one session. The reply is whether it was open.
    PermsClose {
        id: u64,
        reply: Sender<bool>,
    },
    /// Run the default script's `state_entry` and keep `id` counted.
    Rez {
        id: u64,
        source: Receiver<Vec<u8>>,
        lsl: bool,
        /// The object, flags and engine layout the YEngine-only refusal names
        /// and reads when the compile refuses.
        routing: RezRouting,
        deliver: Box<dyn FnOnce(&HostSay) + Send>,
        done: Box<dyn FnOnce(Result<HostSay, RezError>) + Send>,
    },
    /// Stop counting `id`. `done` runs on this worker with whether it was
    /// counted, as [`Command::RegionStart`]'s does: the frame answers its
    /// own request loop while the command waits for a drive to end, and a
    /// drive that makes a scene call must be answerable (Q432c).
    Derez {
        id: u64,
        done: Box<dyn FnOnce(bool) + Send>,
    },
    /// One region frame: fold the measured time and store the frame's
    /// dilation, and its sim FPS when it carries one. The frame does not
    /// wait for it.
    EndFrame {
        sim_fps: Option<f32>,
        time_dilation: f32,
    },
    /// The three script stats. Time and events go back to zero. `publish`
    /// runs on this thread with the report.
    Report {
        per_frame_factor: f32,
        update_time_factor: f32,
        /// `lastReportedSimFPS` of the interval this report closes.
        sim_fps: Option<f32>,
        publish: Box<dyn FnOnce(ScriptWire) + Send>,
    },
    /// The OSSL gate's master switch for the scripts this thread runs from
    /// now on (Q418): `None` on, `Some` the gate's denial text. The reply is
    /// whether the shim took it. Since Q348 the command also carries the
    /// gate itself: the bound `os*` bodies (`osFormatString`, P4.F1.13b) run
    /// the whole [`OsslGate::check_call`], master switch and per-function
    /// test, against it.
    Ossl {
        denial: Option<String>,
        gate: Option<Arc<OsslGate>>,
        reply: Sender<bool>,
    },
    /// The engine's two anti-abuse switches for the scripts this thread runs
    /// from now on (Q348): `[InWorldz.Phlox] FormatStringThrottle` and
    /// `ChatThrottle`. The reply is whether the thread took them; nothing in
    /// the command can fail.
    Throttles {
        throttles: EngineThrottles,
        reply: Sender<bool>,
    },
    /// The pair `llGetRegionFPS` and `llGetRegionTimeDilation` return.
    /// `done` runs on this worker with it, as [`Command::RegionStart`]'s
    /// does (Q432c).
    Clock {
        done: Box<dyn FnOnce(RegionClock) + Send>,
    },
    /// The scene-call bridge the region frame installed at startup (Q432c):
    /// every drive of a session with an owner runs under it, and the reply
    /// is whether the shim took it. The gate's own shape
    /// ([`Command::Ossl`]), for the same reason: it must be in place before
    /// the first script runs, and commands run in order.
    SceneBridge {
        bridge: Arc<dyn SceneBridge>,
        reply: Sender<bool>,
    },
    /// Register the body an LSL function's lane call runs (P4.21).
    LaneRegister {
        function: String,
        registration: LaneRegistration,
        reply: Sender<()>,
    },
    /// Step the lane — the deadline sweep and the guarded apply — and report
    /// its readout. The test seam for the deadline, as the pin's harness
    /// steps its frozen clock by hand (`Clock.SetSourceForTesting`).
    LaneStep {
        reply: Sender<LaneStats>,
    },
    /// The lane's readout, without stepping it.
    LaneStats {
        reply: Sender<LaneStats>,
    },
    /// A posted lane return roused the loop (`PostSyscallReturn` 1116's
    /// `m_WorkArrived`). Best effort: the loop runs the lane step at the top
    /// of every pass, so a wake the command queue refuses is picked up on the
    /// next pass anyway.
    LaneWake,
    #[cfg(test)]
    Hold {
        entered: Sender<()>,
        release: Receiver<()>,
    },
}

/// The script thread refused a schedule or quanta request.
#[derive(Debug, PartialEq)]
pub enum ScheduleError {
    /// The thread has already stopped.
    Closed,
    /// The sleep heap is at [`SLEEP_HEAP`].
    Heap,
    /// The run queue is at [`RUN_QUEUE`].
    Run,
    /// The thread already holds [`REGION_HELD`] loaded prim scripts.
    Held,
    /// The thread already holds [`PERMS_SESSIONS`] permission-grant sessions.
    Perms,
    /// The command channel already holds [`COMMAND_QUEUE`] requests.
    Backlog,
    /// The script is still on the sleep heap, or it is waiting after a timer,
    /// touch or minimum-delay wake. [`ScriptThread::tick`] has not made a
    /// plain wake due, and no event has been queued.
    Parked,
    /// The chunk is longer than the executor's byte cap.
    Chunk,
    /// The restored asset or the saved state is longer than its byte cap.
    Saved,
    /// The restored payload's memory limit is above the engine default
    /// ([`executor::DEFAULT_MEMORY_LIMIT`]): the engine applies the
    /// payload's own limit, and the session is refused rather than hand one
    /// script a heap past the default.
    MemoryLimit,
    /// The clock step or the quanta is not a finite value the shim can run.
    Clock,
    /// The slice was still preempted when the resume cap stopped it.
    Resume,
    /// The engine rejected the slice. The text is the shim's message.
    Engine(String),
    /// A loaded prim's script only YEngine can compile: it is not started,
    /// and the report named the part, the item and the reason once under
    /// [`crate::routing::YENGINE_ONLY_ROUTE`] (D125).
    Refused(Refusal),
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("script thread has stopped"),
            Self::Heap => write!(f, "script sleep heap is at {SLEEP_HEAP}"),
            Self::Run => write!(f, "script run queue is at {RUN_QUEUE}"),
            Self::Held => write!(
                f,
                "script thread already holds {REGION_HELD} loaded scripts"
            ),
            Self::Perms => write!(
                f,
                "script thread holds {PERMS_SESSIONS} permission sessions"
            ),
            Self::Backlog => write!(f, "script command queue is at {COMMAND_QUEUE}"),
            Self::Parked => f.write_str("script is not due"),
            Self::Chunk => f.write_str("script chunk is too long"),
            Self::Saved => f.write_str("saved script state or asset is past its byte cap"),
            Self::MemoryLimit => {
                f.write_str("the saved state carries a memory limit above the engine default")
            }
            Self::Clock => f.write_str("script clock is not finite"),
            Self::Resume => f.write_str("quanta resume did not finish"),
            Self::Engine(message) => f.write_str(message),
            Self::Refused(refusal) => f.write_str(&refusal.message),
        }
    }
}

impl Error for ScheduleError {}

/// A rezzed default script was not run or not kept.
#[derive(Debug)]
pub enum RezError {
    /// `id` is already counted. Nothing ran.
    Rezzed,
    /// [`REZZED`] scripts are already counted. Nothing ran.
    Full,
    /// The engine refused the source, or the thread stopped.
    Exec(ExecError),
    /// A script only YEngine can compile: the script is not started, and the
    /// report named the object, the item and the reason once under
    /// [`crate::routing::YENGINE_ONLY_ROUTE`] (D125).
    Refused(Refusal),
}

impl fmt::Display for RezError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rezzed => f.write_str("script is already rezzed"),
            Self::Full => write!(f, "script thread already holds {REZZED} rezzed scripts"),
            Self::Exec(error) => error.fmt(f),
            Self::Refused(refusal) => f.write_str(&refusal.message),
        }
    }
}

impl Error for RezError {}

/// A stats command did not reach the script thread.
#[derive(Debug, PartialEq, Eq)]
pub enum StatsError {
    /// [`COMMAND_QUEUE`] commands were already waiting.
    Backlog,
    /// The thread has stopped.
    Closed,
}

impl fmt::Display for StatsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Backlog => "script command queue is full",
            Self::Closed => "script thread has stopped",
        })
    }
}

impl Error for StatsError {}

struct Entry {
    id: u64,
    ready_on: u64,
    wake: Wake,
    pending_event: bool,
}

struct Host {
    running: Vec<u64>,
    sleeping: Vec<Entry>,
    /// Non-plain wakes reserve a waiting slot at admission. Expiry can
    /// therefore always remove a due entry from the sleep heap.
    waiting: Vec<u64>,
}

impl Host {
    fn enqueue(&mut self, id: u64) -> Result<(), ScheduleError> {
        // The pin's ProcessEventQueue delivers to a Waiting script at once
        // and holds the event on a script whose sleep or minimum-delay
        // window parks it, to run when that wake expires
        // (PhloxExecutionScheduler.cs 1846-1866). A timer or touch wake
        // does not park the script: its run state is Waiting beside the
        // armed handle, so a queued event runs at once and an armed timer
        // never delays a listen event (P4.6).
        let holds = self.sleeping.iter().any(|entry| {
            entry.id == id && (entry.wake == Wake::None || entry.wake == Wake::MinDelay)
        });
        if !holds {
            if self.running.contains(&id) {
                return Ok(());
            }
            if self.running.len() >= RUN_QUEUE {
                refuse(
                    SCRIPT_RUN_QUEUE,
                    Kind::Hard,
                    count(RUN_QUEUE),
                    count(self.running.len()).saturating_add(1),
                    "script run",
                );
                return Err(ScheduleError::Run);
            }
            // A queued event is what makes an expired timer, touch or minimum
            // delay runnable. Pin9 delivers the next event only when one is queued.
            self.waiting.retain(|waiting| *waiting != id);
            self.running.push(id);
            return Ok(());
        }
        // A holding wake: the pending mark rides the wake that expires —
        // the plain sleep first, so a timer fire left pending cannot make
        // the script runnable while the sleep is still due (P4.6).
        let marked = self
            .sleeping
            .iter()
            .position(|entry| entry.id == id && entry.wake == Wake::None)
            .or_else(|| {
                self.sleeping
                    .iter()
                    .position(|entry| entry.id == id && entry.wake == Wake::MinDelay)
            });
        if let Some(at) = marked {
            self.sleeping[at].pending_event = true;
            // A fired timer's waiting entry is stale here: the event rides
            // the sleep entry now and the script is Sleeping, not Waiting.
            // Clearing it keeps the id out of other scripts' heap
            // reservations while the sleep holds it (P4.6).
            self.waiting.retain(|waiting| *waiting != id);
        }
        Ok(())
    }

    fn sleep(&mut self, id: u64, ready_on: u64, wake: Wake) -> Result<(), ScheduleError> {
        if wake != Wake::None {
            // Count other reservations, since replacing a wake reuses its
            // slot. A script holds at most one entry per kind (P4.6), so a
            // plain sleep and an armed timer can sit on the heap together.
            let replacing = self
                .sleeping
                .iter()
                .any(|entry| entry.id == id && entry.wake == wake);
            let reserved = self.waiting.iter().filter(|&&other| other != id).count()
                + self
                    .sleeping
                    .iter()
                    .filter(|entry| {
                        entry.wake != Wake::None
                            && !(entry.id == id && entry.wake == wake && replacing)
                    })
                    .count();
            if reserved >= SLEEP_HEAP {
                refuse(
                    SCRIPT_SLEEP_HEAP,
                    Kind::Hard,
                    count(SLEEP_HEAP),
                    count(reserved + 1),
                    "script sleep",
                );
                return Err(ScheduleError::Heap);
            }
        }
        if let Some(entry) = self
            .sleeping
            .iter_mut()
            .find(|entry| entry.id == id && entry.wake == wake)
        {
            entry.ready_on = ready_on;
            self.running.retain(|running| *running != id);
            self.waiting.retain(|waiting| *waiting != id);
            return Ok(());
        }
        // A second wake kind for a script already on the heap joins its own
        // entries; a new script's wake grows the heap. The cap counts
        // distinct scripts, as the docs/LIMITS.md row says, not entries: a
        // held session's plain sleep beside its armed timer is two entries
        // for one script, and must not refuse a new script inside the
        // region-held bound (P4.6).
        let held = held_scripts(&self.sleeping);
        if held >= SLEEP_HEAP && !self.sleeping.iter().any(|entry| entry.id == id) {
            refuse(
                SCRIPT_SLEEP_HEAP,
                Kind::Hard,
                count(SLEEP_HEAP),
                count(held).saturating_add(1),
                "script sleep",
            );
            return Err(ScheduleError::Heap);
        }
        self.running.retain(|running| *running != id);
        self.waiting.retain(|waiting| *waiting != id);
        self.sleeping.push(Entry {
            id,
            ready_on,
            wake,
            pending_event: false,
        });
        Ok(())
    }

    /// Wake every sleep whose ready time is at or before `now`, and report
    /// the timer wakes that fired: their ids, in the order the heap gave
    /// them up. A fired entry is consumed whatever the run queue did with
    /// the script — the handle is gone with it, as
    /// `CheckSleepingScripts` removes it when the wake falls due
    /// (`PhloxExecutionScheduler.cs` 1577) — except the entry the run
    /// queue's cap pushed back, which fires again next tick.
    fn tick(&mut self, now: u64) -> (Schedule, Vec<u64>, Option<ScheduleError>) {
        let mut fired = Vec::new();
        while let Some(index) = earliest(&self.sleeping) {
            if now < self.sleeping[index].ready_on {
                break;
            }
            let entry = self.sleeping.remove(index);
            if entry.wake == Wake::Timer {
                fired.push(entry.id);
            }
            if entry.wake != Wake::None && !entry.pending_event {
                self.waiting.push(entry.id);
                continue;
            }
            self.waiting.retain(|waiting| *waiting != entry.id);
            if self.running.contains(&entry.id) {
                continue;
            }
            if self.running.len() >= RUN_QUEUE {
                let was_timer = entry.wake == Wake::Timer;
                self.sleeping.push(entry);
                if was_timer {
                    // The entry went back on the heap; its fire is not
                    // consumed either.
                    fired.pop();
                }
                refuse(
                    SCRIPT_RUN_QUEUE,
                    Kind::Hard,
                    count(RUN_QUEUE),
                    count(self.running.len()).saturating_add(1),
                    "script run",
                );
                return (self.snapshot(), fired, Some(ScheduleError::Run));
            }
            self.running.push(entry.id);
        }
        (self.snapshot(), fired, None)
    }

    fn asleep(&self, id: u64) -> bool {
        self.sleeping.iter().any(|entry| entry.id == id)
    }

    /// Whether a plain sleep parks the script: the pin's
    /// `RuntimeState.Sleeping` is the sleep the script asked for, not the
    /// heap's other wakes — a script with an armed timer and no sleep reads
    /// `Waiting` (P4.6's recording ends that way with a wake armed).
    fn plain_sleep(&self, id: u64) -> bool {
        self.sleeping
            .iter()
            .any(|entry| entry.id == id && entry.wake == Wake::None)
    }

    /// The earliest wake on the sleep heap.
    fn next_wake(&self) -> Option<u64> {
        self.sleeping.iter().map(|entry| entry.ready_on).min()
    }

    fn waiting(&self, id: u64) -> bool {
        self.waiting.contains(&id)
    }

    /// Take a script's timer wake off the heap, if one is armed
    /// (`SetTimer`'s handle removal, `PhloxExecutionScheduler.cs`
    /// 1243-1247). True when one was removed.
    fn remove_timer(&mut self, id: u64) -> bool {
        let before = self.sleeping.len();
        self.sleeping
            .retain(|entry| !(entry.id == id && entry.wake == Wake::Timer));
        self.sleeping.len() != before
    }

    /// Drop a finished or failed script from the scheduler lists.
    fn forget(&mut self, id: u64) {
        self.running.retain(|running| *running != id);
        self.sleeping.retain(|entry| entry.id != id);
        self.waiting.retain(|waiting| *waiting != id);
    }

    /// Drop a *settled* script from the scheduler lists: a start that
    /// finished leaves the run queue, the waiting list and any plain sleep,
    /// but keeps its non-plain wakes — an armed timer fires and posts, and
    /// the pin's heap keeps the entry for a script whose start is done
    /// (`PhloxExecutionScheduler.cs` `TrackTimer`, 3437-3450). A failed
    /// script leaves everything ([`Self::forget`]), as the pin's kill takes
    /// the interpreter with it.
    fn settle(&mut self, id: u64) {
        self.running.retain(|running| *running != id);
        self.waiting.retain(|waiting| *waiting != id);
        self.sleeping
            .retain(|entry| entry.id != id || entry.wake != Wake::None);
    }

    fn snapshot(&self) -> Schedule {
        let mut sleeping: Vec<Sleeping> = self
            .sleeping
            .iter()
            .map(|entry| Sleeping {
                id: entry.id,
                ready_on: entry.ready_on,
                wake: entry.wake,
            })
            .collect();
        sleeping.sort_by_key(|entry| (entry.ready_on, entry.id));
        Schedule {
            running: self.running.clone(),
            sleeping,
        }
    }
}

/// One loaded prim script the thread keeps from a fresh region start.
/// `held_id` is its key on the region sessions' run queue and sleep heap;
/// `paused` is the parcel's pause, kept for the session's whole lifetime;
/// `state` is the record the last drive reported; `posted` is the session's
/// queued events (P4.6), whose front each drive is handed to deliver;
/// `timer` is the session's timer state.
struct RegionHeld {
    session: RegionSession,
    held_id: u64,
    paused: bool,
    /// The script asset's UUID, the one the pin's kill shout carries
    /// (`ScriptAsset.AssetId`, `PhloxExecutionScheduler.cs` 3475).
    asset: Uuid,
    /// The part the session's script belongs to, the owner its scene calls
    /// name (Q432c). `None` on a restored session: the restore does not
    /// carry the routing a fresh start does (Q294), and P4.27c wires it; a
    /// restored script's scene calls are refused until then.
    owner: Option<SceneOwner>,
    sink: RegionSink,
    state: RegionStart,
    /// The host and item facts the OSSL gate reads for this session's gated
    /// calls (Q347), set around every drive. `None` is a restored thread,
    /// whose payload carries no facts: it drives with the nil host and no
    /// item, which refuses the owner and creator grants those reads would
    /// have answered.
    facts: Option<GateFacts>,
    posted: PostedQueue,
    timer: TimerState,
}

/// One held session's timer state (P4.6), as the pin carries it: the
/// applied interval in milliseconds (`RuntimeState.TimerInterval`,
/// `RuntimeState.cs`), whether the timer handle is armed
/// (`m_TimerHandles`, `PhloxExecutionScheduler.cs`), and the clock reading
/// the last arm was made at (`RuntimeState.TimerLastScheduledOn`,
/// `PhloxExecutionScheduler.cs` 3448).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TimerState {
    interval_ms: i64,
    armed: bool,
    armed_at: Option<u64>,
}

/// The engine's timer floor in seconds: Phlox `DefaultMinTimerInterval`
/// (`PhloxEngine.cs` 147), the code default the shipped region runs — the
/// `[InWorldz.Phlox] MinTimerInterval` key is commented in
/// `RegionServerDefaults.ini` 2535, so the property reads the default
/// (`PhloxEngine.cs` 162, 276). The clamp is the API entry's
/// (`LSLSystemAPI.cs` 2802-2812): a positive request below the floor
/// becomes the floor; zero and negative are left exactly as they are and
/// stop the timer.
pub const MIN_TIMER_INTERVAL_SECONDS: f32 = 0.1;

/// The applied interval in milliseconds: the API entry's floor clamp first
/// (`LSLSystemAPI.cs` 2802-2812, the comparison in the pin's own f32),
/// then `SetTimer`'s `(int)(sec * 1000)` store
/// (`PhloxExecutionScheduler.cs` 1236), the multiply in f32 as the pin
/// multiplies. The pin stores int32 milliseconds and its unchecked cast
/// takes .NET's indefinite value past that range; Ferroan stores i64 and
/// the f32-to-i64 cast saturates instead (docs/found/Q240.md).
fn timer_interval_ms(raw_seconds: f64) -> i64 {
    let mut sec = raw_seconds as f32;
    if sec > 0.0 && MIN_TIMER_INTERVAL_SECONDS > 0.0 && sec < MIN_TIMER_INTERVAL_SECONDS {
        sec = MIN_TIMER_INTERVAL_SECONDS;
    }
    (sec * 1000.0f32) as i64
}

/// The passes one frozen-clock drain runs before it stops and reports
/// (`script.region-pump-passes`). The pin's master loop has no cap; the
/// drain stops so a session that never finishes cannot spin the script
/// thread inside one command, and the readout says so.
///
/// A pass is not a unit of work: it drives every runnable session once, so
/// this bound alone leaves the drain's wall time at passes × the sessions
/// it faces. [`REGION_PUMP_DRIVES`] is the work half of the bound.
pub const REGION_PUMP_PASSES: u64 = 256;

/// The drives one frozen-clock drain runs before it stops and reports
/// (`script.region-pump-drives`). One drive is one scheduler pass's work for
/// one session, worth up to [`REGION_START_SLICES`] × 2.5 ms
/// (`script.region-start-slices`), so this is the drain's wall-time bound:
/// the pass count alone scales with the runnable sessions, and at
/// [`REGION_HELD`] busy ones 256 passes are 16,384 drives — about five
/// minutes of the script thread inside a single `set_region_clock` command,
/// with `region_start`, `post_listen`, `derez` and `stop` queued behind it.
///
/// The value keeps the pass bound reachable for the drain the boundary test
/// builds: one session runs one drive per pass, so the 256-pass stop spends
/// 256 drives, and twice that leaves the pass cap firing first there while
/// capping a many-session drain at about ten seconds of script time. The
/// pin has no counterpart to either bound — its master loop goes round again
/// at once (`PhloxMasterScheduler.cs` `WorkLoop`) — and its own harness
/// pumps one `DoWork` per iteration from outside, under a wall-time cap
/// (`SchedulerHarness.PumpUntilIdle`); the drain runs inside one command, so
/// it needs the bound the loop does not.
pub const REGION_PUMP_DRIVES: u64 = 512;

/// The `script.region-pump-passes` readout: a frozen drain used every pass
/// it had and sessions are still runnable. The observed value is the pass
/// the drain would have needed next.
fn report_pump_cap(passes: u64) {
    hit(&Hit {
        id: SCRIPT_REGION_PUMP_PASSES,
        kind: Kind::Hard,
        configured: REGION_PUMP_PASSES,
        observed: passes.saturating_add(1),
        action: Action::Delay,
        route: "script region pump",
        agent_id: None,
    });
}

/// The `script.region-pump-drives` readout: a frozen drain used every drive
/// it had and sessions are still runnable. The observed value is the drive
/// the drain would have run next.
fn report_pump_drives(drives: u64) {
    hit(&Hit {
        id: SCRIPT_REGION_PUMP_DRIVES,
        kind: Kind::Hard,
        configured: REGION_PUMP_DRIVES,
        observed: drives.saturating_add(1),
        action: Action::Delay,
        route: "script region pump",
        agent_id: None,
    });
}

/// The scheduler clock's reading now: the frozen clock when
/// [`ScriptThread::set_region_clock`] froze one, else the thread's
/// monotonic milliseconds since its epoch.
fn current_clock(clock_override: Option<u64>, epoch: Instant) -> u64 {
    clock_override.unwrap_or_else(|| region_clock(epoch))
}

/// Hand a drive's ran events to the session's sink, once. A drive with no
/// completed event hands nothing.
fn hand_ran(sink: &mut RegionSink, state: &RegionStart) {
    if !state.ran.is_empty() {
        sink(RegionNote::Ran(state.ran.clone()));
    }
}

/// Arm the session's timer wake at `now`, as `TrackTimer` does
/// (`PhloxExecutionScheduler.cs` 3437-3450): the sleep-heap entry, the
/// handle, the armed-at reading, and the removal of any queued timer
/// event. An interval at or below zero does not arm, as `TrackTimer` is
/// only reached with one. A refused arm leaves the timer unarmed and is
/// reported by the heap's own bound.
fn arm_timer(
    timer: &mut TimerState,
    host: &mut Host,
    held_id: u64,
    posted: &mut PostedQueue,
    now: u64,
) {
    if timer.interval_ms <= 0 {
        return;
    }
    let interval = u64::try_from(timer.interval_ms).unwrap_or(u64::MAX);
    let ready_on = now.saturating_add(interval);
    if host.sleep(held_id, ready_on, Wake::Timer).is_err() {
        return;
    }
    timer.armed = true;
    timer.armed_at = Some(now);
    posted.remove_timer();
}

/// Apply what a drive left for the timer (P4.6), in the pin's order.
///
/// `head_timer_delivered` says the drive delivered the session's queued
/// timer event: `CheckAndResetTimer` runs at that delivery and re-arms at
/// the delivery's clock reading
/// (`PhloxExecutionScheduler.cs` 3188-3198) — `DoEvent` only sets up the
/// stack frame (`RuntimeState.cs` 454-470), so the arm happens when the
/// handler starts, not when it finishes. The `llSetTimerEvent` request the
/// drive recorded applies after, as `SetTimer` runs inside the script's
/// call (`PhloxExecutionScheduler.cs` 1231-1256): the interval is stored
/// as the applied clamp, the handle and any queued timer event are removed,
/// and only an interval above zero arms. The last request of a drive is
/// the one that applies, as each `SetTimer` is a full reset of the timer
/// state.
fn apply_timer_request(
    timer: &mut TimerState,
    host: &mut Host,
    held_id: u64,
    posted: &mut PostedQueue,
    request: Option<f64>,
    head_timer_delivered: bool,
    now: u64,
) {
    // CheckAndResetTimer at the delivery: a timer handler that started
    // re-arms when the interval is above zero and no handle is armed.
    if head_timer_delivered && timer.interval_ms > 0 && !timer.armed {
        arm_timer(timer, host, held_id, posted, now);
    }
    if let Some(raw) = request {
        timer.interval_ms = timer_interval_ms(raw);
        host.remove_timer(held_id);
        posted.remove_timer();
        timer.armed = false;
        if timer.interval_ms > 0 {
            arm_timer(timer, host, held_id, posted, now);
        }
    }
}

/// The clock ticks one engine sleep of seconds makes, whole milliseconds up.
fn sleep_ms(sleep: f32) -> u64 {
    let millis = f64::from(sleep) * 1000.0;
    if !millis.is_finite() || millis <= 0.0 {
        return 0;
    }
    // The float-to-int cast saturates, so an absurdly large sleep saturates
    // at `i128::MAX` and `try_from` falls back to `u64::MAX`.
    u64::try_from(millis.ceil() as i128).unwrap_or(u64::MAX)
}

/// Milliseconds on the script thread's own monotonic clock since `epoch`.
fn region_clock(epoch: Instant) -> u64 {
    u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Hand a drive's says to the session's sink, once. A drive with none says
/// nothing.
fn hand_says(sink: &mut RegionSink, state: &RegionStart) {
    if !state.says.is_empty() {
        sink(RegionNote::Says(state.says.clone()));
    }
}

/// Put a held session where its last drive left it: on the sleep heap for
/// a sleep, back on the run queue for work its slices did not finish or a
/// posted event still waiting (P4.6), or off both lists once its start
/// finished with nothing posted — a settled session keeps its armed timer
/// wake, as the pin's heap keeps it (`Host::settle`). A paused session is
/// never put on either. The region sessions' lists hold at most
/// [`REGION_HELD`] distinct ids and the sleep heap's cap counts scripts, so
/// a session that is not itself on the heap leaves at most
/// [`REGION_HELD`] − 1 others: the cap cannot refuse a region session's
/// plain sleep. A refusal is still reported by the list itself, and the
/// session then waits on the run queue. A drive that left work without
/// sleeping stopped at [`REGION_START_SLICES`]; that delay is reported once
/// per drive as `script.region-start-slices`.
fn schedule_held(
    host: &mut Host,
    held_id: u64,
    paused: bool,
    state: &RegionStart,
    now: u64,
    posted_pending: bool,
) {
    if paused {
        host.forget(held_id);
    } else if state.lane_parked {
        // A service lane host call parked the script (P4.21): the lane owns
        // the session until the scheduler answers the call, so it is off
        // the run queue and the sleep heap's plain sleeps. The lane's own
        // wake brings it back (the answer reschedules it). An armed timer
        // wake stays, as the pin's heap keeps it while a script is parked
        // on a call: its event posts to the session's queue and waits there
        // until the answer resumes the drive, and the fired wake does not
        // make a lane-held session runnable.
        host.settle(held_id);
    } else if state.sleep > 0.0 {
        let ready = now.saturating_add(sleep_ms(state.sleep));
        if host.sleep(held_id, ready, Wake::None).is_err() {
            let _ = host.enqueue(held_id);
        }
    } else if state.finished && !posted_pending {
        host.settle(held_id);
    } else {
        if !state.finished {
            report_slice_cap();
        }
        let _ = host.enqueue(held_id);
    }
}

/// The `script.region-start-slices` readout: a drive used every slice it
/// had and the rest of the start waits for the next pass. The observed
/// value is the slice the drive would have needed next.
fn report_slice_cap() {
    let configured = u64::from(REGION_START_SLICES);
    hit(&Hit {
        id: SCRIPT_REGION_START_SLICES,
        kind: Kind::Hard,
        configured,
        observed: configured.saturating_add(1),
        action: Action::Delay,
        route: "script region start",
        agent_id: None,
    });
}

/// The pin's kill shout: `TerminateWithError` speaks
/// `Script {asset} encountered a problem and was stopped: {message}`
/// (`PhloxExecutionScheduler.cs` 3475), and `ShoutError` prefixes
/// `Script error: ` and sends it on [`DEBUG_CHANNEL`]
/// (`LSLSystemAPI.cs` 658-662). The pin cuts a shout as it cuts chat
/// (`CapChatBytes`, 1024 bytes, `LSLSystemAPI.cs` 1563); the kill text is
/// the engine's fixed message beside one key and stays far under the cap,
/// so the shout is not cut (Q336).
fn kill_shout(asset: Uuid, message: &str) -> HostSay {
    HostSay {
        channel: DEBUG_CHANNEL,
        message: format!(
            "Script error: Script {asset} encountered a problem and was stopped: {message}"
        )
        .into_bytes(),
    }
}

/// One drive of the held session `held_id`, the scheduler's timeslice. A
/// paused session is not driven. The drive is handed the front of the
/// session's posted queue and reports what it did with it (P4.6): the
/// queue moves on the reported outcome, and the `llSetTimerEvent` request
/// the drive recorded applies after it. The drive's says and ran events go
/// to the sink once, and the session goes where the drive left it. A
/// sleep's deadline is taken from the thread's clock when this drive
/// returns, not from the pass's start: the pin sets `NextWakeup` from
/// `Clock.Now` at the sleep itself (`LSLSystemAPI.cs` 248,
/// `PhloxExecutionScheduler.cs` 3076), and the drive returns after the
/// sleep call, so the wake is never earlier than the script asked for
/// however long the drives before it ran. A drive that faults or that the
/// engine refuses hands the says it made before the fault to the sink,
/// then the reason, closes the session and leaves the map, as a faulted
/// start leaves nothing held. A drive whose fault is the pin's
/// `TerminateWithError` kill hands the pin's shout over as the say it is,
/// then [`RegionNote::Killed`], in the pin's order (Q336).
#[allow(clippy::too_many_arguments)]
fn drive_held(
    lane: &mut Lane,
    started: &mut HashMap<Uuid, RegionHeld>,
    host: &mut Host,
    account: &ScriptAccount,
    bridge: Option<&Arc<dyn SceneBridge>>,
    held_id: u64,
    epoch: Instant,
    clock_override: Option<u64>,
) {
    let Some(item) = started
        .iter()
        .find(|(_, held)| held.held_id == held_id)
        .map(|(item, _)| *item)
    else {
        host.forget(held_id);
        return;
    };
    let Some(held) = started.get_mut(&item) else {
        return;
    };
    if held.paused {
        host.forget(held_id);
        return;
    }
    let clock = RegionClock {
        sim_fps: account.region_fps(),
        time_dilation: account.region_time_dilation(),
    };
    // The posted head: the front of the session's queue, which the drive
    // delivers at its delivery point and reports the outcome of.
    let head_timer = matches!(held.posted.front(), Some(PostRef::Timer));
    // The drive runs under the session's scene-call context (Q432c): a
    // scene call the drive's script makes is answered by the bridge the
    // region frame installed, for the part the session belongs to. A
    // restored session has no owner yet and runs without one.
    let continued = {
        let _context = drive_context(bridge, held.owner);
        executor::region_continue(&mut held.session, clock, held.facts, held.posted.front())
    };
    match continued {
        Ok(mut state) => {
            state.paused = false;
            // The queue moves with the outcome the drive reported: a
            // delivered or dropped event leaves it, and a timer request
            // recorded during the drive took the queued timer with it, as
            // SetTimer's RemovePendingTimerEvent does.
            match state.head_outcome {
                HeadOutcome::Delivered | HeadOutcome::Dropped => {
                    held.posted.pop();
                }
                HeadOutcome::Replaced => {
                    held.posted.remove_timer();
                }
                HeadOutcome::Stays => {}
            }
            // The says went out while the handlers ran and the ran list
            // fills as events complete, so the says hand over first.
            hand_says(&mut held.sink, &state);
            hand_ran(&mut held.sink, &state);
            let now = current_clock(clock_override, epoch);
            let mut lane_fault: Option<String> = None;
            let mut handed = false;
            if state.lane_parked {
                // The drive stopped in a lane host call (P4.21): hand the
                // request it packed to the lane before the session goes
                // anywhere. A call the lane cannot take faults the session,
                // as a faulted drive leaves nothing held.
                match hand_parked_call(lane, &mut held.session, item) {
                    Ok(LanePark::Handed) => handed = true,
                    Ok(LanePark::Inline(Ok(outcome))) => {
                        // `LaneMode::Never` ran the body inline: store the
                        // answer so the next drive resumes the handler. The
                        // pin's inline path returns the result at once and
                        // carries no sleep.
                        let event = outcome
                            .event
                            .as_ref()
                            .map(|e| (e.key.as_slice(), e.data.as_slice()));
                        match executor::lane_answer(
                            &mut held.session,
                            outcome.value.kind(),
                            outcome.value.bytes(),
                            event,
                        ) {
                            Ok(()) => state.lane_parked = false,
                            Err(error) => lane_fault = Some(error.to_string()),
                        }
                    }
                    Ok(LanePark::Inline(Err(fault))) | Err(fault) => {
                        lane_fault = Some(fault.message);
                    }
                }
            }
            if let Some(message) = lane_fault {
                host.forget(held_id);
                if let Some(mut gone) = started.remove(&item) {
                    (gone.sink)(RegionNote::Fault(message));
                }
                lane.forget(item);
                return;
            }
            // The timer request applies after the drive, as the pin's
            // SetTimer runs on the scheduler's state, and a parked
            // session's request arms too: its event waits in the posted
            // queue until the answer resumes the session (P4.21), and the
            // fired wake does not make a lane-held session runnable.
            apply_timer_request(
                &mut held.timer,
                host,
                held_id,
                &mut held.posted,
                state.timer_request,
                head_timer && state.head_outcome == HeadOutcome::Delivered,
                now,
            );
            if handed {
                // The lane owns the session until the answer resumes it:
                // off the run queue and the plain sleeps, as
                // `schedule_held`'s park branch keeps it, and the armed
                // timer wake stays with it — the pin's heap keeps a parked
                // script's timer, and its event waits in the posted queue
                // until the answer resumes the drive (P4.21). The answer's
                // apply puts the session back.
                host.settle(held_id);
                held.state = state;
                return;
            }
            schedule_held(host, held_id, false, &state, now, !held.posted.is_empty());
            held.state = state;
        }
        Err(fault) => {
            host.forget(held_id);
            if let Some(mut gone) = started.remove(&item) {
                if !fault.says.is_empty() {
                    (gone.sink)(RegionNote::Says(fault.says));
                }
                if fault.killed {
                    // The pin's order: the script's own says ran first,
                    // then TerminateWithError's shout on DEBUG_CHANNEL,
                    // and the script is stopped with the engine's message
                    // (Q336).
                    let message = fault.error.to_string();
                    (gone.sink)(RegionNote::Says(vec![kill_shout(gone.asset, &message)]));
                    (gone.sink)(RegionNote::Killed { message });
                } else {
                    (gone.sink)(RegionNote::Fault(fault.error.to_string()));
                }
            }
            lane.forget(item);
        }
    }
}

/// The region sessions' share of the pin's `DoWork`: wake the sleepers due
/// at `now` (`CheckSleepingScripts`), post the fired timer wakes' events
/// and make their sessions runnable (P4.6), then give every session that
/// was runnable one drive, in run-queue order (`DoTimeslices`). A session
/// its drive left runnable joins the back of the queue for the next pass.
/// The wake check reads the clock once at the pass's start, as
/// `CheckSleepingScripts` does; each drive reads it again for its own
/// sleep's deadline and its timer's arm.
///
/// Returns the drives the pass ran, which is how much work the pass was:
/// the thread's own loop ignores it, and the frozen drain charges it against
/// [`REGION_PUMP_DRIVES`].
fn region_work(
    lane: &mut Lane,
    started: &mut HashMap<Uuid, RegionHeld>,
    host: &mut Host,
    account: &ScriptAccount,
    bridge: Option<&Arc<dyn SceneBridge>>,
    epoch: Instant,
    clock_override: Option<u64>,
) -> usize {
    // The lists hold at most `REGION_HELD`, so a full run queue is not
    // reachable; a refusal is reported by the list and retried next pass.
    let (_, fired, _) = host.tick(current_clock(clock_override, epoch));
    // A fired timer wake posts its TIMER event and makes the session
    // runnable, as CheckSleepingScripts posts when the script is enabled
    // (PhloxExecutionScheduler.cs 1577-1596); the handle is consumed with
    // the wake, so the fire does not re-arm — the delivery re-arms, when
    // the event runs.
    for fired_id in fired {
        if let Some(held) = started.values_mut().find(|held| held.held_id == fired_id) {
            held.timer.armed = false;
            let _ = held.posted.push(SessionPost::Timer);
            // A session the lane holds is parked until the answer resumes
            // it (P4.21): the event waits in its posted queue and the run
            // queue does not wake it, as the pin's parked script keeps its
            // queued events until the script runs again.
            if !held.state.lane_parked {
                let _ = host.enqueue(fired_id);
            }
        }
    }
    let runnable = std::mem::take(&mut host.running);
    let drives = runnable.len();
    for held_id in runnable {
        drive_held(
            lane,
            started,
            host,
            account,
            bridge,
            held_id,
            epoch,
            clock_override,
        );
    }
    drives
}

/// Hand the request a parked lane call packed to the lane (P4.21): take the
/// wire the host function recorded, parse it, and defer it under the
/// registration for its function name. The session is left to the caller:
/// [`LanePark::Handed`] leaves it to the lane, [`LanePark::Inline`] is the
/// caller's to store, and the fault is the caller's to close the session
/// with.
fn hand_parked_call(
    lane: &mut Lane,
    session: &mut RegionSession,
    item: Uuid,
) -> Result<LanePark, LaneFault> {
    let wire = executor::lane_take_request(session).map_err(|error| LaneFault {
        message: error.to_string(),
    })?;
    let (function, args) = parse_request(&wire)?;
    lane.defer(item, &function, args)
}

/// The lane step at the top of every pass (P4.21): the deadline sweep
/// (`ProcessServiceDeadlines` 1199-1217), then every posted return applied
/// under the guard (`ProcessSyscallReturns` 3033-3078). An answer resumes its
/// parked session — back on the run queue, or on the sleep heap for the sleep
/// the answer carries; a body's fault, or an answer the engine refuses,
/// closes the session with the fault, as a faulted drive leaves nothing held.
fn lane_step(
    lane: &mut Lane,
    started: &mut HashMap<Uuid, RegionHeld>,
    host: &mut Host,
    epoch: Instant,
    clock_override: Option<u64>,
) {
    lane.sweep(lane.now());
    while let Some(ret) = lane.core().dequeue_return() {
        let held_now = started.contains_key(&ret.item);
        if !lane.guard_return(&ret, held_now) {
            // The script is gone, or no longer parked in this call: a late
            // answer, dropped and counted.
            continue;
        }
        let item = ret.item;
        let mut fault = ret.fault.clone();
        if fault.is_none()
            && let Some(held) = started.get_mut(&item)
        {
            let event = ret
                .event
                .as_ref()
                .map(|e| (e.key.as_slice(), e.data.as_slice()));
            match executor::lane_answer(
                &mut held.session,
                ret.value.kind(),
                ret.value.bytes(),
                event,
            ) {
                Ok(()) => held.state.lane_parked = false,
                Err(error) => {
                    fault = Some(LaneFault {
                        message: error.to_string(),
                    })
                }
            }
        }
        let Some(held_id) = started.get(&item).map(|held| held.held_id) else {
            // Unreachable: the guard just checked the session is held.
            continue;
        };
        match fault {
            Some(fault) => {
                host.forget(held_id);
                if let Some(mut gone) = started.remove(&item) {
                    (gone.sink)(RegionNote::Fault(fault.message));
                }
                lane.forget(item);
            }
            None => {
                let now = current_clock(clock_override, epoch);
                if ret.delay_ms == 0 {
                    let _ = host.enqueue(held_id);
                } else {
                    // The pin sets `NextWakeup` from `Clock.Now` at the
                    // sleep itself (`ProcessSyscallReturns` 3068-3077).
                    let ready = now.saturating_add(u64::from(ret.delay_ms));
                    if host.sleep(held_id, ready, Wake::None).is_err() {
                        let _ = host.enqueue(held_id);
                    }
                }
            }
        }
    }
}

fn earliest(sleeping: &[Entry]) -> Option<usize> {
    sleeping
        .iter()
        .enumerate()
        .min_by_key(|(_, entry)| (entry.ready_on, entry.id))
        .map(|(index, _)| index)
}

/// The distinct script ids on the sleep heap. The cap counts scripts, not
/// entries: a script holds at most one entry per wake kind
/// ([`Host::sleep`]), so several entries can share one id.
fn held_scripts(sleeping: &[Entry]) -> usize {
    sleeping
        .iter()
        .map(|entry| entry.id)
        .collect::<HashSet<_>>()
        .len()
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn from_exec(error: ExecError) -> ScheduleError {
    match error {
        ExecError::Chunk => ScheduleError::Chunk,
        ExecError::Saved => ScheduleError::Saved,
        ExecError::MemoryLimit => ScheduleError::MemoryLimit,
        ExecError::Clock => ScheduleError::Clock,
        ExecError::Resume => ScheduleError::Resume,
        ExecError::Backlog => ScheduleError::Backlog,
        other => ScheduleError::Engine(other.to_string()),
    }
}

/// One script thread.
///
/// [`Self::start`] returns after the thread is parked. [`Self::eval`] runs the
/// one chunk on that thread. [`Self::run_script`] runs the default script
/// there too. The memory calls, sleep, wake and the quanta slice run on this
/// thread. [`Self::stop`] joins it. Drop joins it too. There is one thread,
/// and it is the only thread this value starts.
struct Waiting {
    mailbox: usize,
    command: usize,
}

struct Ready {
    name: String,
    ran: Arc<Mutex<ThreadId>>,
}

/// Which reserved slot a command took.
#[derive(Clone, Copy)]
enum Slot {
    Mailbox,
    Command,
}

pub struct ScriptThread {
    name: String,
    id: ThreadId,
    tx: SyncSender<Command>,
    waiting: Arc<Mutex<Waiting>>,
    ran: Arc<Mutex<ThreadId>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl ScriptThread {
    /// Start the script thread and wait until it is parked.
    pub fn start() -> Result<Self, ThreadError> {
        Self::start_with(None)
    }

    /// Start the thread with the service lane's clock moved by the caller's
    /// cell (P4.21): the test seam for the deadline sweep, as the pin's
    /// oracle harness freezes `Clock` and steps it by hand
    /// (`Clock.SetSourceForTesting`). The lane's mode stays the code default
    /// `auto`.
    #[cfg(test)]
    pub(crate) fn start_with_lane_clock(clock: LaneClock) -> Result<Self, ThreadError> {
        Self::start_with(Some(clock))
    }

    fn start_with(lane_clock: Option<LaneClock>) -> Result<Self, ThreadError> {
        let (tx, rx) = mpsc::sync_channel(JOB_SLOTS + LANE_WAKE_SLOT);
        // The lane's wake: a posted return rouses the script loop, the pin's
        // `m_WorkArrived` (`PostSyscallReturn` 1116). Best effort — the
        // command queue may be full, and the loop runs the lane step at the
        // top of every pass, so a refused wake is picked up on the next one.
        // It reports whether the channel took it, which is what
        // `LaneCore::rouse` gives its pending flag back for.
        let wake_tx = tx.clone();
        let core = LaneCore::new(Arc::new(move || {
            wake_tx.try_send(Command::LaneWake).is_ok()
        }));
        let (ready_tx, ready_rx) = mpsc::channel();
        let waiting = Arc::new(Mutex::new(Waiting {
            mailbox: 0,
            command: 0,
        }));
        let worker_waiting = Arc::clone(&waiting);
        let thread = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || script_main(ready_tx, rx, worker_waiting, core, lane_clock))
            .map_err(|_| ThreadError::Spawn)?;
        let ready = match ready_rx.recv() {
            Ok(ready) => ready,
            Err(_) => {
                let _ = thread.join();
                return Err(ThreadError::Ready);
            }
        };
        let id = thread.thread().id();
        Ok(Self {
            name: ready.name,
            id,
            tx,
            waiting,
            ran: ready.ran,
            thread: Mutex::new(Some(thread)),
        })
    }

    /// The id of the script thread.
    pub fn id(&self) -> ThreadId {
        self.id
    }

    /// Run one chunk on the script thread and return its integer.
    ///
    /// The length is checked before the chunk is copied onto that thread.
    /// The copy waits until the mailbox accepts the request.
    /// A second call uses the same environment and is refused.
    ///
    /// The eval path has no run window: the chunk runs to completion on the
    /// script thread, so a chunk that never yields never returns. Region
    /// script text does not come through here. It runs through
    /// [`Self::run_script`], which bounds each state entry to eight
    /// one-second slices and then refuses with Ferroan's own message
    /// `state_entry did not finish` — that cap is Ferroan's; the pinned
    /// harness's resume loop is open-ended — and through
    /// [`Self::run_quanta`], which bounds the resumes. The only
    /// caller outside the crate is `tools/script-link`, which links the
    /// fixed chunk `return 40 + 2`.
    pub fn eval(&self, chunk: &[u8]) -> Result<i32, ExecError> {
        self.drive(chunk).map(|(value, _)| value)
    }

    /// Run one chunk and report the thread that executed it.
    ///
    /// This is [`Self::eval`] with the running thread reported; the
    /// no-run-window note there applies.
    pub fn eval_thread(&self, chunk: &[u8]) -> Result<(i32, ThreadId), ExecError> {
        self.drive(chunk)
    }

    /// Run one default script on this thread and report the thread that said.
    ///
    /// The length is checked before the source is copied onto that thread.
    /// The copy waits until the command queue accepts the request.
    /// The host callback runs on the same thread as the native call.
    /// [`Self::run_script_with`] is that callback. This call delivers nothing.
    pub fn run_script(&self, source: &[u8], lsl: bool) -> Result<(HostSay, ThreadId), ExecError> {
        self.run_script_with(source, lsl, |_say| {})
    }

    /// Run one default script and invoke `deliver` on this thread before returning.
    ///
    /// `deliver` sees the say the native call recorded. One script keeps one
    /// delivery in flight: the worker does not start another script until
    /// `deliver` returns. The source is copied only after the command queue
    /// accepts the request.
    pub fn run_script_with<F>(
        &self,
        source: &[u8],
        lsl: bool,
        deliver: F,
    ) -> Result<(HostSay, ThreadId), ExecError>
    where
        F: FnOnce(&HostSay) + Send + 'static,
    {
        let len = u64::try_from(source.len()).unwrap_or(u64::MAX);
        if len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                len,
                "script.chunk",
            );
            return Err(ExecError::Chunk);
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.admit_exec(Command::Script {
            source: body_rx,
            lsl,
            reply: reply_tx,
            deliver: Box::new(deliver),
        })?;
        body_tx.send(source.to_vec()).map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
    }

    /// Run one LSL script on this thread with its snapshot globals written in.
    ///
    /// The staged main initializes the globals, the shim writes each entry of
    /// `blob` into the global it names, then `state_entry` runs and the say it
    /// recorded comes back. `blob` is what [`crate::snapshot_globals`] encoded.
    /// Both lengths are checked before the buffers are copied onto that
    /// thread, and the copies wait until the command queue accepts the request.
    pub fn run_snapshot_script(
        &self,
        source: &[u8],
        blob: &[u8],
    ) -> Result<(HostSay, ThreadId), ExecError> {
        let source_len = u64::try_from(source.len()).unwrap_or(u64::MAX);
        if source_len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                source_len,
                "script.chunk",
            );
            return Err(ExecError::Chunk);
        }
        let blob_len = u64::try_from(blob.len()).unwrap_or(u64::MAX);
        if blob_len > SNAPSHOT_BYTES {
            refuse(
                SCRIPT_SNAPSHOT_BYTES,
                Kind::Hard,
                SNAPSHOT_BYTES,
                blob_len,
                "script.snapshot",
            );
            return Err(ExecError::Snapshot);
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.admit_exec(Command::Snapshot {
            body: body_rx,
            reply: reply_tx,
        })?;
        body_tx
            .send((source.to_vec(), blob.to_vec()))
            .map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
    }

    /// Run one default script on this thread and record every `ll.Say` line.
    ///
    /// Like [`Self::run_script`], but a say loop is not cut off at the first
    /// line: the run keeps every say up to [`crate::executor::SAY_LIST_COUNT`]
    /// lines and [`crate::executor::SAY_LIST_BYTES`] message bytes, and a
    /// script that faults keeps the says it made before the fault with the
    /// fault text. The length is checked before the source is copied onto
    /// that thread. The copy waits until the command queue accepts the
    /// request. This call delivers nothing to the host.
    pub fn run_script_says(&self, source: &[u8], lsl: bool) -> Result<HostScriptRun, ExecError> {
        let len = u64::try_from(source.len()).unwrap_or(u64::MAX);
        if len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                len,
                "script.chunk",
            );
            return Err(ExecError::Chunk);
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.admit_exec(Command::ScriptSays {
            source: body_rx,
            lsl,
            reply: reply_tx,
        })?;
        body_tx.send(source.to_vec()).map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
    }

    fn drive(&self, chunk: &[u8]) -> Result<(i32, ThreadId), ExecError> {
        let len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                len,
                "script.chunk",
            );
            return Err(ExecError::Chunk);
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.admit_exec(Command::Eval {
            chunk: body_rx,
            reply: reply_tx,
        })?;
        body_tx
            .send(owned_source(chunk))
            .map_err(|_| ExecError::Open)?;
        reply_rx.recv().map_err(|_| ExecError::Open)?
    }

    /// Reserve one slot. The caller copies the source only after this
    /// returns `Ok`. An eval and a memory call take the mailbox. The default
    /// script takes a command slot.
    fn admit_exec(&self, command: Command) -> Result<(), ExecError> {
        let slot = if is_mailbox(&command) {
            Slot::Mailbox
        } else {
            Slot::Command
        };
        self.send_reserved(command, slot)
    }

    fn submit(&self, command: Command) -> Result<(), ScheduleError> {
        let slot = match command {
            #[cfg(test)]
            Command::Hold { .. } => Slot::Mailbox,
            _ => Slot::Command,
        };
        match self.send_reserved(command, slot) {
            Ok(()) => Ok(()),
            Err(ExecError::Backlog) => Err(ScheduleError::Backlog),
            Err(_) => Err(ScheduleError::Closed),
        }
    }

    /// Hold the worker inside one command so another caller can fill the mailbox.
    #[cfg(test)]
    fn park_until(&self, entered: Sender<()>, release: Receiver<()>) -> Result<(), ScheduleError> {
        self.submit(Command::Hold { entered, release })
    }

    fn send_reserved(&self, command: Command, slot: Slot) -> Result<(), ExecError> {
        let mailbox = matches!(slot, Slot::Mailbox);
        self.reserve(slot)?;
        match self.tx.try_send(command) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                release_slot(&self.waiting, mailbox);
                self.refuse_slot(slot);
                if mailbox {
                    Err(ExecError::Mailbox)
                } else {
                    Err(ExecError::Backlog)
                }
            }
            Err(TrySendError::Disconnected(_)) => {
                release_slot(&self.waiting, mailbox);
                Err(ExecError::Open)
            }
        }
    }

    fn reserve(&self, slot: Slot) -> Result<(), ExecError> {
        let mut waiting = match self.waiting.lock() {
            Ok(guard) => guard,
            Err(poison) => poison.into_inner(),
        };
        match slot {
            Slot::Mailbox => {
                if waiting.mailbox >= MAILBOX {
                    drop(waiting);
                    self.refuse_slot(slot);
                    return Err(ExecError::Mailbox);
                }
                waiting.mailbox += 1;
            }
            Slot::Command => {
                if waiting.command >= COMMAND_QUEUE {
                    drop(waiting);
                    self.refuse_slot(slot);
                    return Err(ExecError::Backlog);
                }
                waiting.command += 1;
            }
        }
        Ok(())
    }

    fn refuse_slot(&self, slot: Slot) {
        match slot {
            Slot::Mailbox => refuse(SCRIPT_THREAD_MAILBOX, Kind::Hard, 1, 2, "script.thread"),
            Slot::Command => {
                let cap = u64::try_from(COMMAND_QUEUE).unwrap_or(u64::MAX);
                refuse(
                    SCRIPT_COMMAND_QUEUE,
                    Kind::Hard,
                    cap,
                    cap.saturating_add(1),
                    "script.command",
                );
            }
        }
    }

    /// The name the running thread reported.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The thread that ran the last memory call.
    pub fn ran_on(&self) -> ThreadId {
        match self.ran.lock() {
            Ok(id) => *id,
            Err(poison) => *poison.into_inner(),
        }
    }

    /// Run the resize source on this thread for a grow request of `requested`
    /// bytes.
    ///
    /// The request is refused here, before a slot is taken and before the
    /// source is copied, when it is past [`MEMORY_LIMIT_BYTES`][crate::MEMORY_LIMIT_BYTES].
    /// The request then rides on to the boundary operation, which refuses it
    /// again before the native memory call, so the native call only ever runs
    /// for an admitted request.
    ///
    /// The source is a fixture measurement input from `fixtures/script-memory`,
    /// not external text; see [`Self::submit_source`] for why a source cannot
    /// stall the thread.
    pub fn memory_grow(&self, requested: u64, source: &[u8]) -> Result<MemoryGrow, ExecError> {
        admit_memory_grow(requested)?;
        self.submit_source(source, move |source, reply| Command::Grow {
            requested,
            source,
            reply,
        })
    }

    /// Run the host-function source on this thread. The source is a fixture
    /// measurement input, not external text; see [`Self::submit_source`].
    pub fn memory_host(&self, source: &[u8]) -> Result<MemoryHost, ExecError> {
        self.submit_source(source, |source, reply| Command::Host { source, reply })
    }

    /// Run the two-script source on this thread. The source is a fixture
    /// measurement input, not external text; see [`Self::submit_source`].
    pub fn memory_pair(&self, source: &[u8]) -> Result<MemoryPair, ExecError> {
        self.submit_source(source, |source, reply| Command::Pair { source, reply })
    }

    /// Run an uncaught allocation on this thread. The source is a fixture
    /// measurement input, not external text; see [`Self::submit_source`].
    pub fn memory_fault(&self, source: &[u8]) -> Result<MemoryFault, ExecError> {
        self.submit_source(source, |source, reply| Command::Fault { source, reply })
    }

    /// Run one conformance script on this thread (P4.28a1). The shim runs it
    /// on the Executor host and records the script's last returned value, as
    /// the pinned suite checks the last value on the stack. `name` is the
    /// case's script file name, which the shim loads the chunk under
    /// (P4.28a4); `case` carries the pinned case whose registrations the run
    /// adds (P4.28a4). An overlong name is refused on
    /// `script.conformance-name` before the queued command copies it, as the
    /// source is refused before `submit_source` copies it (P4.28a4
    /// re-review); the worker refuses it again before the native call. This
    /// is the test-only part of the shim: it exists only under the crate's
    /// `conformance` feature, and the default library does not carry it.
    #[cfg(feature = "conformance")]
    pub fn run_conformance(
        &self,
        source: &[u8],
        name: &str,
        case: ConformanceCase,
    ) -> Result<ConformanceRun, ExecError> {
        admit_conformance_name(name)?;
        self.submit_source(source, |source, reply| Command::Conformance {
            source,
            name: name.to_owned(),
            case,
            reply,
        })
    }

    /// Take the mailbox slot, then copy. An overlong source is refused first
    /// and does not take the slot. A full mailbox is refused before the copy.
    ///
    /// The memory image's interrupt clock charges the allocation alone, so a
    /// source that spins without allocating runs to completion before its
    /// reply is sent. The fixture sources finish on their own, and no caller
    /// outside the crate submits a source here.
    fn submit_source<T>(
        &self,
        source: &[u8],
        build: impl FnOnce(Receiver<Vec<u8>>, Sender<Result<T, ExecError>>) -> Command,
    ) -> Result<T, ExecError> {
        let len = u64::try_from(source.len()).unwrap_or(u64::MAX);
        if len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                len,
                "script.chunk",
            );
            return Err(ExecError::Chunk);
        }
        let (body_tx, body_rx) = mpsc::sync_channel(1);
        let (reply_tx, reply_rx) = mpsc::channel();
        self.admit_exec(build(body_rx, reply_tx))?;
        body_tx
            .send(owned_source(source))
            .map_err(|_| ExecError::Open)?;
        wait_reply(reply_rx)
    }

    /// The thread has been joined, or it has already finished.
    pub fn finished(&self) -> bool {
        let guard = match self.thread.lock() {
            Ok(guard) => guard,
            Err(poison) => poison.into_inner(),
        };
        match &*guard {
            None => true,
            Some(thread) => thread.is_finished(),
        }
    }

    /// Put `id` on the run queue unless it is already running or asleep.
    pub fn enqueue(&self, id: u64) -> Result<(), ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::Enqueue { id, reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Take `id` off the run queue and park it until `ready_on`.
    ///
    /// A script that is already asleep keeps its place and takes the new wake.
    /// That replacement does not grow the heap.
    pub fn sleep(&self, id: u64, ready_on: u64, wake: Wake) -> Result<(), ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::Sleep {
            id,
            ready_on,
            wake,
            reply,
        })?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Wake every sleep whose ready time is at or before `now`.
    ///
    /// `now` is the injected clock. A due [`Wake::None`] returns to the run
    /// queue. A due timer, touch or minimum-delay wake leaves the heap and
    /// stays ineligible until [`Self::enqueue`] or a later plain wake.
    /// A sleep that is not due yet stays, including when an earlier sleep was
    /// already due.
    pub fn tick(&self, now: u64) -> Result<Schedule, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::Tick { now, reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Run one Luau source for one quanta slice on this thread.
    pub fn run_quanta(
        &self,
        source: &[u8],
        clock_step: f64,
        quanta: f64,
    ) -> Result<QuantaRun, ScheduleError> {
        checked_source(source, clock_step, quanta)?;
        let (reply, rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.submit(Command::Quanta {
            source: body_rx,
            clock_step,
            quanta,
            reply,
        })?;
        body_tx
            .send(owned_source(source))
            .map_err(|_| ScheduleError::Closed)?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Load `id` and run its first window. The script stays on this thread.
    ///
    /// A preempted script counts toward [`RUN_QUEUE`]. The next one is refused
    /// before the engine opens it. A script that finishes in this window does
    /// not take a slot.
    pub fn begin_script(
        &self,
        id: u64,
        source: &[u8],
        clock_step: f64,
        quanta: f64,
    ) -> Result<QuantaSlice, ScheduleError> {
        checked_source(source, clock_step, quanta)?;
        let (reply, rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.submit(Command::Begin {
            id,
            source: body_rx,
            clock_step,
            quanta,
            reply,
        })?;
        body_tx
            .send(owned_source(source))
            .map_err(|_| ScheduleError::Closed)?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// One more window of a script [`Self::begin_script`] kept.
    ///
    /// A script still on the sleep heap is not due. A script waiting after an
    /// expired timer, touch or minimum-delay wake is not due either.
    /// [`Self::tick`] moves a due [`Wake::None`] onto the run queue first.
    /// A finished or failed script leaves the session and the scheduler lists,
    /// including a script that finishes or fails in its first window.
    pub fn resume_script(&self, id: u64) -> Result<QuantaSlice, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::Resume { id, reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Open one permission-grant session (P4.12): compile `source`, run its
    /// `state_entry`, and keep the script for the answer.
    ///
    /// `task` is the prim UUID the pin's question carries and `owner` the
    /// prim's owner key `llGetOwner` returns; both are host-supplied, checked
    /// for length and shape before the command is sent. The source is copied
    /// only after the command queue accepts the request. The run's first
    /// observations come back with the open. A session counts toward
    /// [`PERMS_SESSIONS`], and [`Self::answer_permissions`] answers its
    /// pending question.
    pub fn open_permissions(
        &self,
        id: u64,
        source: &[u8],
        task: &str,
        owner: &str,
    ) -> Result<PermsRun, ScheduleError> {
        let len = u64::try_from(source.len()).unwrap_or(u64::MAX);
        if len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                len,
                "script.chunk",
            );
            return Err(ScheduleError::Chunk);
        }
        executor::check_perms_key(task).map_err(from_exec)?;
        executor::check_perms_key(owner).map_err(from_exec)?;
        let (reply, rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.submit(Command::PermsOpen {
            id,
            source: body_rx,
            task: task.to_owned(),
            owner: owner.to_owned(),
            reply,
        })?;
        body_tx
            .send(owned_source(source))
            .map_err(|_| ScheduleError::Closed)?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// The host's answer to one session's pending question: the granter key
    /// the answering client carries, and the mask the viewer allowed. The
    /// grant is the answer masked to what was asked, the granter is noted,
    /// and `run_time_permissions` runs with the granted mask. The run's
    /// observations come back with the answer. Fails when no question is
    /// pending, as the pin's answer path drops an answer for a question no
    /// longer waiting.
    pub fn answer_permissions(
        &self,
        id: u64,
        granter: &str,
        answer: i32,
    ) -> Result<PermsRun, ScheduleError> {
        executor::check_perms_key(granter).map_err(from_exec)?;
        let (reply, rx) = mpsc::channel();
        self.submit(Command::PermsAnswer {
            id,
            granter: granter.to_owned(),
            answer,
            reply,
        })?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Close one session and free its slot. The reply is whether it was open.
    /// A session the thread keeps when it stops is closed there.
    pub fn close_permissions(&self, id: u64) -> Result<bool, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::PermsClose { id, reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)
    }

    /// Rez one default script: run its `state_entry` on this thread, then
    /// keep `id` counted in `ActiveScripts` until [`Self::derez`].
    ///
    /// The call returns once the command queue has accepted the request and
    /// the source is copied. It does not wait for the script. `deliver` sees
    /// the say on this thread, and `done` receives the result there after it.
    /// The run is one event, and its elapsed time is measured on this thread.
    /// A source the engine refuses adds no event and `id` is not kept.
    ///
    /// `routing` carries the object that owns the item, the item's flags and
    /// the region's engine layout. When the compile refuses a script the
    /// region routes to YEngine, this answers [`RezError::Refused`] instead of
    /// [`RezError::Exec`]: the report named the object, the item and the
    /// reason once under [`crate::routing::YENGINE_ONLY_ROUTE`], and the
    /// script is not started (D125). Every other failure, including a compile
    /// refusal on another route and a runtime failure on any route, is an
    /// ordinary error.
    pub fn rez_script<D, F>(
        &self,
        id: u64,
        source: &[u8],
        lsl: bool,
        routing: RezRouting,
        deliver: D,
        done: F,
    ) -> Result<(), ExecError>
    where
        D: FnOnce(&HostSay) + Send + 'static,
        F: FnOnce(Result<HostSay, RezError>) + Send + 'static,
    {
        admit_source_len(source.len())?;
        let (body_tx, body_rx) = mpsc::channel();
        self.admit_exec(Command::Rez {
            id,
            source: body_rx,
            lsl,
            routing,
            deliver: Box::new(deliver),
            done: Box::new(done),
        })?;
        body_tx
            .send(owned_source(source))
            .map_err(|_| ExecError::Open)
    }

    /// One fresh region start of a loaded prim's LSL item on this thread.
    ///
    /// `change` is the `changed()` argument (`CHANGED_REGION_START` for a
    /// region start). `run` false is the parcel-paused start: the source is
    /// compiled, the queued events are reported, and nothing runs, then or
    /// later; the session keeps the pause for its whole lifetime. A running
    /// start is driven once here; a sleep it leaves parks it on the thread's
    /// own sleep heap, and work its slices did not finish goes on the
    /// thread's own run queue, both driven by the thread's scheduler loop
    /// without a further call. `sink` takes every drive's says once,
    /// starting with this one's, and a fault a later drive meets; it runs on
    /// the script thread, so it must not wait on the caller.
    ///
    /// `asset` is the script asset's UUID, `TaskInventoryItem.AssetID`. The
    /// engine does not read it; a kill speaks it in the pin's shout, which
    /// carries `ScriptAsset.AssetId` (`PhloxExecutionScheduler.cs` 3475,
    /// Q336).
    ///
    /// The started instance is kept by `item` until the thread stops or the
    /// script faults, as the pin keeps the interpreter in `m_AllScripts`;
    /// `ActiveScripts` does not count it. The length is checked before the
    /// source is copied onto that thread, and the copy waits until the
    /// command queue accepts the request. The thread already holding `item`,
    /// or holding [`REGION_HELD`] sessions, is refused before the engine
    /// opens the source.
    ///
    /// `routing` carries the part that stores the item, the item's flags and
    /// the region's engine layout. When the compile refuses a script the
    /// region routes to YEngine, the answer is [`ScheduleError::Refused`]:
    /// the report named the part, the item and the reason once under
    /// [`crate::routing::YENGINE_ONLY_ROUTE`], and the script is not started
    /// or held (D125). Every other failure, including a compile refusal on
    /// another route, is an ordinary error.
    #[allow(clippy::too_many_arguments)]
    pub fn region_start(
        &self,
        item: Uuid,
        asset: Uuid,
        source: &[u8],
        change: i32,
        run: bool,
        sink: RegionSink,
        routing: StartRouting,
    ) -> Result<RegionStart, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.region_start_async(
            item,
            asset,
            source,
            change,
            run,
            sink,
            routing,
            None,
            Box::new(move |result| {
                let _ = reply.send(result);
            }),
        )?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// [`Self::region_start`] with the OSSL gate facts (Q347).
    ///
    /// `facts` are the host and item the pin's gate reads for this session's
    /// gated `os*` calls (`OsslGate.cs` 121): the prim's owner, its position
    /// and the item's identity. The thread holds them for the session and
    /// sets them around every drive; `None` — a caller that holds no facts —
    /// drives with the nil host and no item, which refuses the owner and
    /// creator grants those reads would have answered and leaves the threat
    /// test and the `Allow_` lines standing. The region frame builds them
    /// from the part and the item as it rezzes.
    #[allow(clippy::too_many_arguments)]
    pub fn region_start_with(
        &self,
        item: Uuid,
        asset: Uuid,
        source: &[u8],
        change: i32,
        run: bool,
        sink: RegionSink,
        routing: StartRouting,
        facts: Option<GateFacts>,
    ) -> Result<RegionStart, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.region_start_async(
            item,
            asset,
            source,
            change,
            run,
            sink,
            routing,
            facts,
            Box::new(move |result| {
                let _ = reply.send(result);
            }),
        )?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// [`Self::region_start`] without waiting: `done` receives the record on
    /// this thread when the start ran or was refused (Q432c). The region
    /// frame answers its own request loop while a start runs, so a
    /// `state_entry` that makes a scene call is answered instead of the
    /// frame waiting here for the reply it would need to answer with. A
    /// refusal of the admission itself (an oversize source, a full held set,
    /// a full command queue, a stopped thread) comes back as the `Err` of
    /// this call and `done` does not run; once the command is queued,
    /// `done` runs whichever way the start goes.
    #[allow(clippy::too_many_arguments)]
    pub fn region_start_async(
        &self,
        item: Uuid,
        asset: Uuid,
        source: &[u8],
        change: i32,
        run: bool,
        sink: RegionSink,
        routing: StartRouting,
        facts: Option<GateFacts>,
        done: Box<dyn FnOnce(Result<RegionStart, ScheduleError>) + Send>,
    ) -> Result<(), ScheduleError> {
        let len = u64::try_from(source.len()).unwrap_or(u64::MAX);
        if len > CHUNK_BYTES {
            refuse(
                SCRIPT_CHUNK_BYTES,
                Kind::Hard,
                CHUNK_BYTES,
                len,
                "script.chunk",
            );
            return Err(ScheduleError::Chunk);
        }
        let (body_tx, body_rx) = mpsc::channel();
        self.submit(Command::RegionStart {
            item,
            asset,
            source: body_rx,
            change,
            run,
            sink,
            routing,
            facts,
            done,
        })?;
        // The send fails only once the receiver — which rides inside the
        // queued command — has been dropped, so the command and its `done`
        // are gone and no worker ever answers it; a stopped thread dropping
        // the queue is the common way that happens. Return the error rather
        // than swallowing it, so the frame answers its own hold with the
        // refusal instead of leaving the reply to be dropped.
        if body_tx.send(owned_source(source)).is_err() {
            return Err(ScheduleError::Closed);
        }
        Ok(())
    }

    /// The record of the last drive of the region-start session `item`
    /// keeps, or `None` when the item is not held. The lifetime readout: a
    /// started script stays held after its start finishes, as the pin's
    /// interpreter stays registered by item id, and a paused one reads
    /// `paused`.
    pub fn region_state(&self, item: Uuid) -> Result<Option<RegionStart>, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::RegionState { item, reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)
    }

    /// Register the body an LSL function's lane call runs (P4.21). The body
    /// is the seam the service wiring sits behind: a lane call to a function
    /// with no registered body faults the script's session. The registration
    /// is applied on the script thread, so no later command can park in the
    /// function before it.
    pub fn lane_register(
        &self,
        function: &str,
        registration: LaneRegistration,
    ) -> Result<(), StatsError> {
        let (reply, rx) = mpsc::channel();
        self.submit_stats(Command::LaneRegister {
            function: function.to_owned(),
            registration,
            reply,
        })?;
        rx.recv().map_err(|_| StatsError::Closed)
    }

    /// Step the lane and report its readout (P4.21): the deadline sweep runs
    /// and every posted return is applied before the stats are taken. The
    /// test seam for the deadline, as the pin's oracle harness steps its
    /// frozen clock by hand (`Clock.SetSourceForTesting`).
    pub fn lane_step(&self) -> Result<LaneStats, StatsError> {
        let (reply, rx) = mpsc::channel();
        self.submit_stats(Command::LaneStep { reply })?;
        rx.recv().map_err(|_| StatsError::Closed)
    }

    /// The lane's readout, without stepping it (P4.21).
    pub fn lane_stats(&self) -> Result<LaneStats, StatsError> {
        let (reply, rx) = mpsc::channel();
        self.submit_stats(Command::LaneStats { reply })?;
        rx.recv().map_err(|_| StatsError::Closed)
    }

    /// Post one listen event to the held region-start session `item`
    /// (P4.6's stimulus seam): the region's chat delivery posts the events
    /// its listens match, once the wiring rows land, and the recording's
    /// drives are posted this way. The name and the message are the pin's
    /// chat caps — the 255-byte name destination and the 1,024-byte
    /// `CapChatBytes` message — and a longer one is refused before the copy
    /// and reported under `script.chat-name` / `script.chat-bytes`. The
    /// event joins the session's posted queue under the queue's own
    /// admission, and the session is runnable for its next drive. An item
    /// the thread does not hold is refused.
    pub fn post_listen(
        &self,
        item: Uuid,
        channel: i32,
        name: &[u8],
        key: [u8; 16],
        message: &[u8],
    ) -> Result<(), ScheduleError> {
        let name_len = u64::try_from(name.len()).unwrap_or(u64::MAX);
        if name_len > count(POST_NAME_BYTES) {
            refuse(
                SCRIPT_CHAT_NAME,
                Kind::Hard,
                count(POST_NAME_BYTES),
                name_len,
                "listen-post",
            );
            return Err(ScheduleError::Engine(
                "listen name exceeds the cap".to_owned(),
            ));
        }
        let message_len = u64::try_from(message.len()).unwrap_or(u64::MAX);
        if message_len > count(POST_MESSAGE_BYTES) {
            refuse(
                SCRIPT_CHAT_BYTES,
                Kind::Hard,
                count(POST_MESSAGE_BYTES),
                message_len,
                "listen-post",
            );
            return Err(ScheduleError::Engine(
                "listen message exceeds the cap".to_owned(),
            ));
        }
        let (reply, rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.submit(Command::PostListen {
            item,
            body: body_rx,
            reply,
        })?;
        // The copy runs only after the command queue admitted it.
        body_tx
            .send((channel, name.to_vec(), key, message.to_vec()))
            .map_err(|_| ScheduleError::Closed)?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Save every held script's thread, the region stop's save half.
    ///
    /// The command runs on the script thread's command loop, and that loop
    /// only runs between execute calls: a script still inside an execute
    /// call waits until that call returns, because the save request sits in
    /// the queue behind the drive in flight. The pin's shutdown waits for
    /// its scheduler thread the same way before the final save
    /// (`PhloxEngine.cs` `OnShutdown` → `SaveStateAtStop`); this is the
    /// structural half of that wait, on the thread that owns the engine.
    ///
    /// Every held session's thread is written through the engine's
    /// `serializeState`: sleep, memory limit, fault, the state registers and
    /// the thread blob. Host state is P4.27b and is not in the payload.
    /// Items come back sorted by id. Any script whose save the engine
    /// refuses fails the whole save with its text: a partial save at region
    /// stop is worse than none, and the caller can retry.
    pub fn save_scripts(&self) -> Result<Vec<SavedScript>, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::SaveAll { reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Restore one saved script as a held session the scheduler drives.
    ///
    /// `source` is the item's own LSL text, compiled the way the fresh start
    /// compiles it, and `state` the payload [`Self::save_scripts`] saved for
    /// it. `asset` is the script asset's UUID, `TaskInventoryItem.AssetID`;
    /// the engine does not read it, but the pin's kill shout speaks
    /// `ScriptAsset.AssetId` (`PhloxExecutionScheduler.cs` 3475), and a
    /// restored script killed mid-handler shouts it the same way (Q336). The
    /// engine's `restoreState` rebuilds the instance from the
    /// payload: the registers come back as they were, a handler in flight
    /// resumes where it stopped, a pending state change is still pending,
    /// and a script asleep inside a handler parks on the sleep heap and
    /// resumes inside that handler when its wake passes. The session takes
    /// the item's place in the held set, so it counts against
    /// [`REGION_HELD`] and a held item is refused. Both lengths are checked
    /// before the bytes are copied, on `script.chunk-bytes` or
    /// `script.state-bytes`. The compile is the fresh start's own, but the
    /// routing a fresh start carries (Q294, D125) does not ride the restore:
    /// a compile refusal here is an ordinary error rather than the
    /// YEngine-only refusal, and the routing inputs are region-lifecycle data
    /// P4.27c wires.
    pub fn restore_script(
        &self,
        item: Uuid,
        asset: Uuid,
        source: &[u8],
        state: &[u8],
        sink: RegionSink,
    ) -> Result<RegionStart, ScheduleError> {
        admit_source_len(source.len()).map_err(from_exec)?;
        admit_state_len(state.len()).map_err(from_exec)?;
        let (reply, rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.submit(Command::Restore {
            item,
            asset,
            body: body_rx,
            sink,
            reply,
        })?;
        body_tx
            .send((source.to_vec(), state.to_vec()))
            .map_err(|_| ScheduleError::Closed)?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// The timer state of the held region-start session `item`, or `None`
    /// when the item is not held (P4.6's observation seam: the recording's
    /// engine read-backs — the interval, the handle count, the armed-at
    /// reading, the earliest sleep-heap wake, the posted queue and the run
    /// state).
    pub fn session_state(&self, item: Uuid) -> Result<Option<SessionState>, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::SessionState { item, reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)
    }

    /// Freeze the region sessions' clock at `now`, or lift the freeze with
    /// `None`, and drain the scheduler at the reading (P4.6's verification
    /// seam, the pin's `Clock.SetSourceForTesting` with the harness's pump).
    /// The drain runs the scheduler's passes until nothing is runnable or a
    /// cap stops it — [`REGION_PUMP_PASSES`] rounds, or [`REGION_PUMP_DRIVES`]
    /// drives, whichever comes first — and reports the passes, the drives and
    /// whether a cap stopped it; a capped drain leaves the runnable sessions
    /// for the thread's own passes, which keep driving them.
    ///
    /// The drain runs inside this one command, so both caps are what bound
    /// how long the script thread is held: a pass drives every runnable
    /// session, and the drive cap is the wall-time half of the bound.
    pub fn set_region_clock(&self, now: Option<u64>) -> Result<RegionPump, ScheduleError> {
        let (reply, rx) = mpsc::channel();
        self.submit(Command::SetRegionClock { now, reply })?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
    }

    /// Stop counting `id`. False when it was not counted.
    pub fn derez(&self, id: u64) -> Result<bool, StatsError> {
        let (reply, rx) = mpsc::channel();
        self.derez_async(
            id,
            Box::new(move |removed| {
                let _ = reply.send(removed);
            }),
        )?;
        rx.recv().map_err(|_| StatsError::Closed)
    }

    /// [`Self::derez`] without waiting: `done` receives whether the id was
    /// counted, on this thread when the command ran (Q432c). The frame
    /// answers its own request loop while the command waits for a drive to
    /// end, so a drive that makes a scene call is answered instead of the
    /// frame waiting here. A refusal of the admission itself comes back as
    /// the `Err` of this call and `done` does not run.
    pub fn derez_async(
        &self,
        id: u64,
        done: Box<dyn FnOnce(bool) + Send>,
    ) -> Result<(), StatsError> {
        self.submit_stats(Command::Derez { id, done })
    }

    /// Puts `gate`'s master switch in front of every `os*` name the scripts
    /// on this thread call from now on (Q418, D167). While
    /// `AllowOSFunctions` is false ([`OsslGate::check`] refuses), a call of
    /// an `os*` name that no row has bound yet kills the script with the
    /// gate's exact text, the pin's `TerminateWithError` stop, through the
    /// same path as any other kill. While it is true, that call answers as
    /// Phlox answers a function it does not implement. Since Q348 the
    /// command carries the gate itself as well: the bound `os*` bodies run
    /// the whole [`OsslGate::check_call`], master switch and per-function
    /// test, against it. A thread that never gets a gate runs with the
    /// switch on, as the pin's `OsslGate(null)` does. Commands run in order,
    /// so a script started after this returns sees it. The region frame
    /// (`ferroan-scene`) calls this with the gate read from the region ini
    /// as soon as it starts the thread.
    pub fn set_ossl_gate(&self, gate: Arc<OsslGate>) -> Result<(), ScheduleError> {
        let denial = match gate.check() {
            Ok(()) => None,
            Err(OsslError::Denied { message }) => Some(message),
            Err(other) => return Err(ScheduleError::Engine(other.to_string())),
        };
        let (reply, rx) = mpsc::channel();
        match self.send_reserved(
            Command::Ossl {
                denial,
                gate: Some(Arc::clone(&gate)),
                reply,
            },
            Slot::Command,
        ) {
            Ok(()) => {}
            Err(ExecError::Backlog) => return Err(ScheduleError::Backlog),
            Err(_) => return Err(ScheduleError::Closed),
        }
        match rx.recv() {
            Ok(true) => Ok(()),
            Ok(false) => Err(ScheduleError::Engine(
                "the OSSL gate's denial text is longer than the shim takes".to_owned(),
            )),
            Err(_) => Err(ScheduleError::Closed),
        }
    }

    /// Puts the engine's two anti-abuse switches in front of the scripts on
    /// this thread from now on (Q348): the `iwFormatString` throttle and the
    /// chat pause, as the pin's `PhloxEngine.Initialise` reads them
    /// (`PhloxEngine.cs` 304, 310). A thread that never gets them runs both
    /// on, the pin's defaults (`PhloxEngine.cs` 185, 203-204). Commands run
    /// in order, so a script started after this returns sees them. The
    /// region frame calls this beside [`Self::set_ossl_gate`].
    pub fn set_engine_throttles(&self, throttles: EngineThrottles) -> Result<(), ScheduleError> {
        let (reply, rx) = mpsc::channel();
        match self.send_reserved(Command::Throttles { throttles, reply }, Slot::Command) {
            Ok(()) => {}
            Err(ExecError::Backlog) => return Err(ScheduleError::Backlog),
            Err(_) => return Err(ScheduleError::Closed),
        }
        match rx.recv() {
            Ok(true) => Ok(()),
            Ok(false) => Err(ScheduleError::Engine(
                "the engine throttles did not reach the script thread".to_owned(),
            )),
            Err(_) => Err(ScheduleError::Closed),
        }
    }

    /// One region frame. The time measured since the previous frame is
    /// converted to whole milliseconds once, and `clock` becomes the pair
    /// the script accessors read. This returns once the command is queued.
    /// Commands run in order, so a later read sees this frame.
    pub fn end_frame(&self, clock: RegionClock) -> Result<(), StatsError> {
        self.submit_stats(Command::EndFrame {
            sim_fps: Some(clock.sim_fps),
            time_dilation: clock.time_dilation,
        })
    }

    /// One frame of a region whose reporter owns the sim FPS: fold the
    /// measured time and store `time_dilation` (`Scene.TimeDilation`). The
    /// FPS `llGetRegionFPS` reads stays the last [`Self::report_interval`]'s,
    /// so a frame that read an older report cannot put it back.
    pub fn end_scene_frame(&self, time_dilation: f32) -> Result<(), StatsError> {
        self.submit_stats(Command::EndFrame {
            sim_fps: None,
            time_dilation,
        })
    }

    /// `ActiveScripts`, `ScriptMS` and `ScriptEps`, read on this thread.
    /// Script time and the event count go back to zero.
    pub fn report(
        &self,
        per_frame_factor: f32,
        update_time_factor: f32,
    ) -> Result<ScriptWire, StatsError> {
        let (reply, rx) = mpsc::channel();
        self.report_with(per_frame_factor, update_time_factor, move |wire| {
            let _ = reply.send(wire);
        })?;
        rx.recv().map_err(|_| StatsError::Closed)
    }

    /// [`Self::report`] without waiting: `publish` receives the three stats
    /// on this thread. The region frame hands them to its viewers this way.
    pub fn report_with<F>(
        &self,
        per_frame_factor: f32,
        update_time_factor: f32,
        publish: F,
    ) -> Result<(), StatsError>
    where
        F: FnOnce(ScriptWire) + Send + 'static,
    {
        self.submit_stats(Command::Report {
            per_frame_factor,
            update_time_factor,
            sim_fps: None,
            publish: Box::new(publish),
        })
    }

    /// [`Self::report_with`] for the reporter's own timer. `sim_fps` is the
    /// interval's `lastReportedSimFPS`, and `llGetRegionFPS` returns it from
    /// this report on, even when no frame has ended since.
    pub fn report_interval<F>(
        &self,
        per_frame_factor: f32,
        update_time_factor: f32,
        sim_fps: f32,
        publish: F,
    ) -> Result<(), StatsError>
    where
        F: FnOnce(ScriptWire) + Send + 'static,
    {
        self.submit_stats(Command::Report {
            per_frame_factor,
            update_time_factor,
            sim_fps: Some(sim_fps),
            publish: Box::new(publish),
        })
    }

    /// `llGetRegionFPS`: the sim FPS of the last [`Self::end_frame`] or
    /// [`Self::report_interval`], whichever ran later.
    pub fn region_fps(&self) -> Result<f32, StatsError> {
        self.region_clock().map(|clock| clock.sim_fps)
    }

    /// `llGetRegionTimeDilation`: the dilation of the last [`Self::end_frame`].
    pub fn region_time_dilation(&self) -> Result<f32, StatsError> {
        self.region_clock().map(|clock| clock.time_dilation)
    }

    fn region_clock(&self) -> Result<RegionClock, StatsError> {
        let (reply, rx) = mpsc::channel();
        self.region_clock_async(Box::new(move |clock| {
            let _ = reply.send(clock);
        }))?;
        rx.recv().map_err(|_| StatsError::Closed)
    }

    /// [`Self::region_clock`] without waiting: `done` receives the pair on
    /// this thread when the command ran (Q432c), as [`Self::derez_async`]'s
    /// does. The frame's script-clock answer runs this way, so a drive that
    /// makes a scene call is answered while the frame reads the clock.
    pub fn region_clock_async(
        &self,
        done: Box<dyn FnOnce(RegionClock) + Send>,
    ) -> Result<(), StatsError> {
        self.submit_stats(Command::Clock { done })
    }

    /// Installs the scene-call bridge the region frame answers through
    /// (Q432c), the gate's own shape: commands run in order, so every script
    /// started after this returns runs its drives under the bridge, and the
    /// frame's own start installs it before the first request. A thread that
    /// never gets one refuses every scene call with its own text, as a
    /// thread with no gate runs with the switch on.
    pub fn set_scene_bridge(&self, bridge: Arc<dyn SceneBridge>) -> Result<(), ScheduleError> {
        let (reply, rx) = mpsc::channel();
        match self.send_reserved(Command::SceneBridge { bridge, reply }, Slot::Command) {
            Ok(()) => {}
            Err(ExecError::Backlog) => return Err(ScheduleError::Backlog),
            Err(_) => return Err(ScheduleError::Closed),
        }
        rx.recv().map_err(|_| ScheduleError::Closed)?;
        Ok(())
    }

    fn submit_stats(&self, command: Command) -> Result<(), StatsError> {
        match self.send_reserved(command, Slot::Command) {
            Ok(()) => Ok(()),
            Err(ExecError::Backlog) => Err(StatsError::Backlog),
            Err(_) => Err(StatsError::Closed),
        }
    }

    /// Unblock the thread and join it. A second call does nothing.
    pub fn stop(&mut self) -> Result<(), ThreadError> {
        let occupied = {
            let guard = match self.thread.lock() {
                Ok(guard) => guard,
                Err(poison) => poison.into_inner(),
            };
            guard.is_some()
        };
        if occupied {
            let _ = self.tx.send(Command::Stop);
        }
        let handle = match self.thread.get_mut() {
            Ok(slot) => slot.take(),
            Err(poison) => poison.into_inner().take(),
        };
        if let Some(thread) = handle {
            thread.join().map_err(|_| ThreadError::Join)?;
        }
        Ok(())
    }
}

/// One dispatched default-script event. The elapsed time is read on this
/// thread around the native call. A source the engine refuses ran no
/// handler, so it adds neither time nor an event. `llGetRegionFPS` and
/// `llGetRegionTimeDilation` inside the run read the pair the last
/// [`ScriptThread::end_frame`] stored.
fn timed_run(account: &mut ScriptAccount, source: &[u8], lsl: bool) -> Result<HostSay, ExecError> {
    let clock = RegionClock {
        sim_fps: account.region_fps(),
        time_dilation: account.region_time_dilation(),
    };
    let started = Instant::now();
    let say = run_script(source, lsl, clock)?;
    let ticks = i64::try_from(started.elapsed().as_nanos()).unwrap_or(i64::MAX);
    account.note_event(ticks);
    Ok(say)
}

/// One dispatched recorded run. Only a run that finished counts for time
/// and one event. A run that faulted partway and a source the engine
/// refuses count neither, the same as [`timed_run`] counts a refused
/// source.
fn timed_run_says(
    account: &mut ScriptAccount,
    source: &[u8],
    lsl: bool,
) -> Result<HostScriptRun, ExecError> {
    let clock = RegionClock {
        sim_fps: account.region_fps(),
        time_dilation: account.region_time_dilation(),
    };
    let started = Instant::now();
    let run = run_script_says(source, lsl, clock)?;
    if run.fault.is_none() {
        let ticks = i64::try_from(started.elapsed().as_nanos()).unwrap_or(i64::MAX);
        account.note_event(ticks);
    }
    Ok(run)
}

fn stopped() -> ExecError {
    ExecError::Engine("script thread stopped".to_owned())
}

fn wait_reply<T>(reply: Receiver<Result<T, ExecError>>) -> Result<T, ExecError> {
    match reply.recv() {
        Ok(value) => value,
        Err(_) => Err(stopped()),
    }
}

fn note(ran: &Mutex<ThreadId>) {
    let id = std::thread::current().id();
    match ran.lock() {
        Ok(mut slot) => *slot = id,
        Err(poison) => *poison.into_inner() = id,
    }
}

fn eval_chunk(vm: &mut Option<Executor>, chunk: &[u8]) -> Result<i32, ExecError> {
    if vm.is_none() {
        *vm = Some(Executor::open()?);
    }
    match vm.as_mut() {
        Some(opened) => opened.eval(chunk),
        None => Err(ExecError::Open),
    }
}

/// Copy `source` onto the script thread. Callers invoke this only after the
/// mailbox or the command queue has accepted the request.
fn owned_source(source: &[u8]) -> Vec<u8> {
    #[cfg(test)]
    {
        COUNT_SOURCE.with(|slot| {
            if let Some(copies) = slot.borrow().as_ref() {
                let _ = copies.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }
    source.to_vec()
}

// Each test counts the copies its own caller threads make, so two tests that
// run at once do not see each other's copies.
#[cfg(test)]
type Copies = Arc<std::sync::atomic::AtomicUsize>;

#[cfg(test)]
thread_local! {
    static COUNT_SOURCE: std::cell::RefCell<Option<Copies>> = const { std::cell::RefCell::new(None) };
}

fn checked_source(source: &[u8], clock_step: f64, quanta: f64) -> Result<(), ScheduleError> {
    if !clock_step.is_finite() || !quanta.is_finite() || clock_step < 0.0 || quanta <= 0.0 {
        return Err(ScheduleError::Clock);
    }
    let len = u64::try_from(source.len()).unwrap_or(u64::MAX);
    if len > CHUNK_BYTES {
        refuse(
            SCRIPT_CHUNK_BYTES,
            Kind::Hard,
            CHUNK_BYTES,
            len,
            "script.chunk",
        );
        return Err(ScheduleError::Chunk);
    }
    Ok(())
}

fn is_mailbox(command: &Command) -> bool {
    match command {
        Command::Eval { .. }
        | Command::Grow { .. }
        | Command::Host { .. }
        | Command::Pair { .. }
        | Command::Fault { .. } => true,
        #[cfg(feature = "conformance")]
        Command::Conformance { .. } => true,
        #[cfg(test)]
        Command::Hold { .. } => true,
        _ => false,
    }
}

fn release_slot(waiting: &Mutex<Waiting>, mailbox: bool) {
    let mut waiting = match waiting.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    };
    if mailbox {
        waiting.mailbox = waiting.mailbox.saturating_sub(1);
    } else {
        waiting.command = waiting.command.saturating_sub(1);
    }
}

fn script_main(
    ready_tx: Sender<Ready>,
    rx: Receiver<Command>,
    waiting: Arc<Mutex<Waiting>>,
    core: Arc<LaneCore>,
    lane_clock: Option<LaneClock>,
) {
    let name = std::thread::current()
        .name()
        .unwrap_or(THREAD_NAME)
        .to_owned();
    let ran = Arc::new(Mutex::new(std::thread::current().id()));
    let _ = ready_tx.send(Ready {
        name,
        ran: Arc::clone(&ran),
    });
    let mut vm = None;
    let mut host = Host {
        running: Vec::new(),
        sleeping: Vec::new(),
        waiting: Vec::new(),
    };
    let mut sessions = HashMap::new();
    let mut perms_sessions: HashMap<u64, executor::PermsSession> = HashMap::new();
    let mut rezzed: HashSet<u64> = HashSet::new();
    let mut started: HashMap<Uuid, RegionHeld> = HashMap::new();
    let mut next_held = 1u64;
    // The scene-call bridge the region frame installed at startup (Q432c):
    // the drives of a session with an owner run under it, and a thread
    // without one refuses every scene call with its own text.
    let mut scene_bridge: Option<Arc<dyn SceneBridge>> = None;
    // The region sessions' own run queue and sleep heap, apart from the
    // injected-clock lists the schedule commands drive, on the thread's own
    // monotonic clock.
    let mut region_host = Host {
        running: Vec::new(),
        sleeping: Vec::new(),
        waiting: Vec::new(),
    };
    let epoch = Instant::now();
    // The service-call lane's script-thread side (P4.21): the outstanding
    // service calls, the parked map, the registrations, the mode and the
    // clock. The mode is the code default `auto`, the pin's configuration
    // default (`PhloxEngine.cs` 328-335).
    let mut lane = Lane::new(
        core,
        LaneMode::Auto,
        lane_clock.unwrap_or(LaneClock::Monotonic { epoch }),
    );
    let mut account = ScriptAccount::new();
    // P4.6's verification seam: the frozen clock
    // [`ScriptThread::set_region_clock`] set, or `None` for the thread's
    // own monotonic clock.
    let mut clock_override: Option<u64> = None;
    loop {
        // The pin's master scheduler loop (`PhloxMasterScheduler.cs`
        // `WorkLoop`): the lane step first — the deadline sweep and the
        // guarded apply, as `WorkLoop` runs
        // `ProcessServiceDeadlines`/`ProcessSyscallReturns` before its work
        // pass — then the due work, then round again at once while a session
        // is runnable, otherwise wait for a command or the earliest wake. A
        // command is taken between passes, so a busy script does not shut
        // the thread's callers out.
        lane_step(
            &mut lane,
            &mut started,
            &mut region_host,
            epoch,
            clock_override,
        );
        region_work(
            &mut lane,
            &mut started,
            &mut region_host,
            &account,
            scene_bridge.as_ref(),
            epoch,
            clock_override,
        );
        // The pin waits at most the earliest of the next sleep wake and the
        // earliest service deadline (`PhloxMasterScheduler.cs` 1377,
        // `EarliestServiceDeadline` 1219-1226). The fold holds only while
        // the lane clock shares the sessions' clock basis; the
        // test-injected clock is moved by hand and stepped with `LaneStep`.
        let deadline_wake = if lane.clock_is_monotonic() {
            let now = current_clock(clock_override, epoch);
            lane.earliest_deadline_delta(now)
                .map(|delta| now.saturating_add(delta))
        } else {
            None
        };
        let wake = match (region_host.next_wake(), deadline_wake) {
            (Some(sleep), Some(deadline)) => Some(sleep.min(deadline)),
            (Some(sleep), None) => Some(sleep),
            (None, Some(deadline)) => Some(deadline),
            (None, None) => None,
        };
        let next = if !region_host.running.is_empty() {
            match rx.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => break,
            }
        } else if let Some(wake) = wake {
            let wait = Duration::from_millis(wake.saturating_sub(region_clock(epoch)));
            match rx.recv_timeout(wait) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        };
        let Some(command) = next else {
            continue;
        };
        if !matches!(command, Command::Stop | Command::LaneWake) {
            release_slot(&waiting, is_mailbox(&command));
        }
        match command {
            Command::Stop => break,
            Command::Eval { chunk, reply } => {
                let id = std::thread::current().id();
                let result = match chunk.recv() {
                    Ok(chunk) => eval_chunk(&mut vm, &chunk).map(|value| (value, id)),
                    Err(_) => Err(ExecError::Open),
                };
                let _ = reply.send(result);
            }
            Command::Script {
                source,
                lsl,
                reply,
                deliver,
            } => {
                let id = std::thread::current().id();
                let result = match source.recv() {
                    Ok(source) => match timed_run(&mut account, &source, lsl) {
                        Ok(say) => {
                            deliver(&say);
                            Ok((say, id))
                        }
                        Err(error) => Err(error),
                    },
                    Err(_) => Err(ExecError::Open),
                };
                let _ = reply.send(result);
            }
            Command::ScriptSays { source, lsl, reply } => {
                let result = match source.recv() {
                    Ok(source) => timed_run_says(&mut account, &source, lsl),
                    Err(_) => Err(ExecError::Open),
                };
                let _ = reply.send(result);
            }
            Command::RegionStart {
                item,
                asset,
                source,
                change,
                run,
                mut sink,
                routing,
                facts,
                done,
            } => {
                let result = match source.recv() {
                    Ok(source) => {
                        if started.contains_key(&item) {
                            Err(ScheduleError::Engine(
                                "the item is already held on the script thread".to_owned(),
                            ))
                        } else if started.len() >= REGION_HELD {
                            refuse(
                                SCRIPT_REGION_HELD,
                                Kind::Hard,
                                count(REGION_HELD),
                                count(started.len()).saturating_add(1),
                                "script region",
                            );
                            Err(ScheduleError::Held)
                        } else {
                            let clock = RegionClock {
                                sim_fps: account.region_fps(),
                                time_dilation: account.region_time_dilation(),
                            };
                            // The first drive runs under the start's scene-call
                            // context (Q432c): a `state_entry` that makes a scene
                            // call is answered by the bridge for the part the
                            // item belongs to, and the session keeps the owner
                            // for its later drives.
                            let owner = SceneOwner::Part(routing.object);
                            let opened = {
                                let _context = drive_context(scene_bridge.as_ref(), Some(owner));
                                executor::region_open(&source, change, run, clock, facts)
                            };
                            match opened {
                                Ok((mut session, mut state)) => {
                                    let held_id = next_held;
                                    next_held = next_held.wrapping_add(1);
                                    state.paused = !run;
                                    hand_says(&mut sink, &state);
                                    hand_ran(&mut sink, &state);
                                    let mut lane_fault: Option<String> = None;
                                    if state.lane_parked {
                                        // The first drive stopped in a lane
                                        // host call (P4.21): hand the request
                                        // it packed to the lane before the
                                        // session is kept. A call the lane
                                        // cannot take faults the session, as
                                        // a faulted drive leaves nothing
                                        // held.
                                        match hand_parked_call(&mut lane, &mut session, item) {
                                            Ok(LanePark::Handed) => {}
                                            Ok(LanePark::Inline(Ok(outcome))) => {
                                                // `LaneMode::Never` ran the
                                                // body inline: store the
                                                // answer so the next drive
                                                // resumes the handler.
                                                let event = outcome
                                                    .event
                                                    .as_ref()
                                                    .map(|e| (e.key.as_slice(), e.data.as_slice()));
                                                match executor::lane_answer(
                                                    &mut session,
                                                    outcome.value.kind(),
                                                    outcome.value.bytes(),
                                                    event,
                                                ) {
                                                    Ok(()) => state.lane_parked = false,
                                                    Err(error) => {
                                                        lane_fault = Some(error.to_string())
                                                    }
                                                }
                                            }
                                            Ok(LanePark::Inline(Err(fault))) | Err(fault) => {
                                                lane_fault = Some(fault.message);
                                            }
                                        }
                                    }
                                    if let Some(message) = lane_fault {
                                        sink(RegionNote::Fault(message.clone()));
                                        Err(ScheduleError::Engine(message))
                                    } else {
                                        // A fresh session's posted queue is
                                        // empty: nothing waits to deliver, and
                                        // its timer state is the default.
                                        let mut posted = PostedQueue::new();
                                        let mut timer = TimerState::default();
                                        let now = current_clock(clock_override, epoch);
                                        // The first drive's request applies here,
                                        // as the pin's SetTimer runs inside the
                                        // call during state_entry
                                        // (PhloxExecutionScheduler.cs
                                        // 1231-1256, reached from
                                        // LSLSystemAPI's llSetTimerEvent
                                        // 2802-2819): the next drive's
                                        // begin_drive clears the recorded request
                                        // in the shim, so a start that arms its
                                        // timer in state_entry never gets a
                                        // second chance. The fresh posted queue
                                        // holds no timer event to remove, and no
                                        // head was delivered.
                                        // A parked start's request arms too: its event
                                        // waits in the posted queue until the answer
                                        // resumes the session (P4.21), and the fired
                                        // wake does not make a lane-held session
                                        // runnable.
                                        apply_timer_request(
                                            &mut timer,
                                            &mut region_host,
                                            held_id,
                                            &mut posted,
                                            state.timer_request,
                                            false,
                                            now,
                                        );
                                        schedule_held(
                                            &mut region_host,
                                            held_id,
                                            !run,
                                            &state,
                                            now,
                                            false,
                                        );
                                        started.insert(
                                            item,
                                            RegionHeld {
                                                session,
                                                held_id,
                                                paused: !run,
                                                asset,
                                                owner: Some(owner),
                                                sink,
                                                state: state.clone(),
                                                facts,
                                                posted,
                                                timer,
                                            },
                                        );
                                        Ok(state)
                                    }
                                }
                                Err(fault) => {
                                    // The says the first drive made before
                                    // the fault are handed on once, then
                                    // the fault is the start's answer. A
                                    // kill hands the pin's shout over as
                                    // the say it is and then
                                    // RegionNote::Killed, in the pin's
                                    // order (Q336).
                                    if !fault.says.is_empty() {
                                        sink(RegionNote::Says(fault.says));
                                    }
                                    if fault.killed {
                                        let message = fault.error.to_string();
                                        sink(RegionNote::Says(vec![kill_shout(asset, &message)]));
                                        sink(RegionNote::Killed { message });
                                    }
                                    match fault.error {
                                        // The compile phase refused the
                                        // source. When the region routes
                                        // this item to YEngine, that is the
                                        // refusal: the report named the
                                        // part, the item and the reason
                                        // once, and nothing is held (D125).
                                        // On another route it is an
                                        // ordinary error.
                                        ExecError::Compile(reason) => {
                                            match refuse_yengine_only_if(
                                                &source,
                                                routing.flags,
                                                &routing.layout,
                                                routing.object,
                                                item,
                                                Some(&reason),
                                            ) {
                                                Some(refusal) => {
                                                    Err(ScheduleError::Refused(refusal))
                                                }
                                                None => Err(from_exec(ExecError::Compile(reason))),
                                            }
                                        }
                                        error => Err(from_exec(error)),
                                    }
                                }
                            }
                        }
                    }
                    Err(_) => Err(ScheduleError::Closed),
                };
                note(&ran);
                done(result);
            }
            Command::RegionState { item, reply } => {
                let _ = reply.send(started.get(&item).map(|held| held.state.clone()));
            }
            Command::SaveAll { reply } => {
                note(&ran);
                // The command loop only runs between execute calls, so every
                // held script is resting here: a drive in flight returned
                // before this command was taken up.
                let mut items: Vec<Uuid> = started.keys().copied().collect();
                items.sort();
                let mut saved = Vec::with_capacity(items.len());
                let mut buf = Vec::new();
                let mut failure = None;
                for item in items {
                    let Some(held) = started.get_mut(&item) else {
                        continue;
                    };
                    buf.clear();
                    match executor::region_save(&held.session, &mut buf) {
                        Ok(()) => saved.push(SavedScript {
                            item,
                            state: buf.clone(),
                        }),
                        Err(error) => {
                            failure = Some(from_exec(error));
                            break;
                        }
                    }
                }
                let _ = reply.send(match failure {
                    Some(error) => Err(error),
                    None => Ok(saved),
                });
            }
            Command::Restore {
                item,
                asset,
                body,
                sink,
                reply,
            } => {
                let result = match body.recv() {
                    Ok((source, state)) => {
                        if started.contains_key(&item) {
                            Err(ScheduleError::Engine(
                                "the item is already held on the script thread".to_owned(),
                            ))
                        } else if started.len() >= REGION_HELD {
                            refuse(
                                SCRIPT_REGION_HELD,
                                Kind::Hard,
                                count(REGION_HELD),
                                count(started.len()).saturating_add(1),
                                "script region",
                            );
                            Err(ScheduleError::Held)
                        } else {
                            let clock = RegionClock {
                                sim_fps: account.region_fps(),
                                time_dilation: account.region_time_dilation(),
                            };
                            match executor::region_restore(&source, &state, clock) {
                                Ok((session, state)) => {
                                    let held_id = next_held;
                                    next_held = next_held.wrapping_add(1);
                                    // The scheduler drives the restored
                                    // session from where its payload left
                                    // it: a sleep parks on the heap, work
                                    // left goes on the run queue, and a
                                    // finished script stays held. Nothing is
                                    // posted yet: the payload carries no host
                                    // state, so the queue the session opens
                                    // with is empty and no head is pending.
                                    schedule_held(
                                        &mut region_host,
                                        held_id,
                                        false,
                                        &state,
                                        region_clock(epoch),
                                        false,
                                    );
                                    started.insert(
                                        item,
                                        RegionHeld {
                                            session,
                                            held_id,
                                            paused: false,
                                            asset,
                                            // A restored session carries no
                                            // owner until P4.27c wires the
                                            // routing a fresh start does
                                            // (Q294): its scene calls are
                                            // refused until then (Q432c).
                                            owner: None,
                                            sink,
                                            state: state.clone(),
                                            // A restored thread carries no
                                            // facts: its payload holds the
                                            // engine state, not the prim's
                                            // identity (Q347).
                                            facts: None,
                                            posted: PostedQueue::new(),
                                            timer: TimerState::default(),
                                        },
                                    );
                                    Ok(state)
                                }
                                Err(fault) => {
                                    // A refused restore hands nothing on:
                                    // the session never opened, and no drive
                                    // ran, so there are no says. The engine's
                                    // refusal text is the answer.
                                    Err(from_exec(fault.error))
                                }
                            }
                        }
                    }
                    Err(_) => Err(ScheduleError::Closed),
                };
                note(&ran);
                let _ = reply.send(result);
            }
            Command::Snapshot { body, reply } => {
                let id = std::thread::current().id();
                let result = match body.recv() {
                    Ok((source, blob)) => {
                        let clock = RegionClock {
                            sim_fps: account.region_fps(),
                            time_dilation: account.region_time_dilation(),
                        };
                        run_snapshot_script(&source, &blob, clock).map(|say| (say, id))
                    }
                    Err(_) => Err(ExecError::Open),
                };
                let _ = reply.send(result);
            }
            Command::PostListen { item, body, reply } => {
                let result = match body.recv() {
                    Ok((channel, name, key, message)) => match started.get_mut(&item) {
                        None => Err(ScheduleError::Engine(
                            "the item is not held on the script thread".to_owned(),
                        )),
                        Some(held) => {
                            // The pin's admission runs in the queue's own
                            // rules (the depth, the retain and the overflow
                            // kinds); a dropped event is reported by the
                            // queue's bound readout.
                            let queued = held.posted.push(SessionPost::Listen(ListenPost {
                                channel,
                                name,
                                key,
                                message,
                            }));
                            if queued && !held.state.lane_parked {
                                // A queued event is what makes the session
                                // runnable, as the pin's QueueEvent marks
                                // the script and the scheduler's next
                                // DoTimeslices drives it. A session the lane
                                // holds is parked until the answer resumes it
                                // (P4.21), so the event waits in its posted
                                // queue and the run queue does not wake it:
                                // the pin starts an event only for a script in
                                // `RuntimeState.Status.Waiting` and queues
                                // every other state's, including one inside a
                                // syscall
                                // (`PhloxExecutionScheduler.cs` 1846-1868).
                                // Waking a parked session instead gives the
                                // next drive a lane call the lane already took,
                                // which the take refuses and the drive then
                                // faults the session with, losing the pending
                                // answer and this event together. The fired
                                // timer's admission makes the same check
                                // (`region_work`).
                                let _ = region_host.enqueue(held.held_id);
                            }
                            Ok(())
                        }
                    },
                    Err(_) => Err(ScheduleError::Closed),
                };
                let _ = reply.send(result);
            }
            Command::SessionState { item, reply } => {
                let state = started.get(&item).map(|held| SessionState {
                    now: current_clock(clock_override, epoch),
                    interval_ms: held.timer.interval_ms,
                    handles: u64::from(held.timer.armed),
                    armed_at: held.timer.armed_at,
                    wake: region_host.next_wake(),
                    queue: held.posted.kind_names().collect(),
                    runstate: if region_host.plain_sleep(held.held_id) {
                        RunState::Sleeping
                    } else {
                        RunState::Waiting
                    },
                });
                let _ = reply.send(state);
            }
            Command::SetRegionClock { now, reply } => {
                clock_override = now;
                // The drain: run the scheduler's passes at the reading
                // until nothing is runnable or a cap stops it, as the
                // recording's harness pumps the master loop until its
                // condition holds. Two caps, because a pass is not a unit
                // of work: the passes bound the rounds, and the drives
                // bound the script time those rounds cost however many
                // sessions each one drives. Without the second, 256 passes
                // against REGION_HELD busy sessions are 16,384 drives —
                // minutes of the script thread inside this one command,
                // with every other command queued behind it.
                let mut passes = 0u64;
                let mut drives = 0u64;
                let mut capped = false;
                loop {
                    drives += region_work(
                        &mut lane,
                        &mut started,
                        &mut region_host,
                        &account,
                        scene_bridge.as_ref(),
                        epoch,
                        clock_override,
                    ) as u64;
                    passes += 1;
                    if region_host.running.is_empty() {
                        break;
                    }
                    if passes >= REGION_PUMP_PASSES {
                        capped = true;
                        report_pump_cap(passes);
                        break;
                    }
                    if drives >= REGION_PUMP_DRIVES {
                        capped = true;
                        report_pump_drives(drives);
                        break;
                    }
                }
                note(&ran);
                let _ = reply.send(Ok(RegionPump {
                    passes,
                    drives,
                    capped,
                }));
            }
            Command::Rez {
                id,
                source,
                lsl,
                routing,
                deliver,
                done,
            } => {
                let body = source.recv();
                if rezzed.contains(&id) {
                    done(Err(RezError::Rezzed));
                    continue;
                }
                if rezzed.len() >= REZZED {
                    refuse(
                        SCRIPT_REZZED,
                        Kind::Hard,
                        count(REZZED),
                        count(rezzed.len()).saturating_add(1),
                        "script rez",
                    );
                    done(Err(RezError::Full));
                    continue;
                }
                let Ok(source) = body else {
                    done(Err(RezError::Exec(ExecError::Open)));
                    continue;
                };
                note(&ran);
                // The rezzed script's `state_entry` runs under the scene-call
                // context of its part (Q432c): `RezRouting.object` is the
                // part's local id, the `LocalId` the pin's `TriggerRezScript`
                // posts (`SceneObjectPartInventory.cs` 557-558).
                let ran_result = {
                    let _context = drive_context(
                        scene_bridge.as_ref(),
                        Some(SceneOwner::Local(routing.object)),
                    );
                    timed_run(&mut account, &source, lsl)
                };
                match ran_result {
                    Ok(say) => {
                        rezzed.insert(id);
                        deliver(&say);
                        done(Ok(say));
                    }
                    // The compile phase refused the source. When the region
                    // routes this script to YEngine, that is the refusal
                    // rather than an ordinary error: the report named the
                    // object, the item and the reason once, and the script is
                    // not started (D125). On another route the same failure
                    // is an ordinary error.
                    Err(ExecError::Compile(reason)) => {
                        match refuse_yengine_only_if(
                            &source,
                            routing.flags,
                            &routing.layout,
                            routing.object,
                            id,
                            Some(&reason),
                        ) {
                            Some(refusal) => done(Err(RezError::Refused(refusal))),
                            None => done(Err(RezError::Exec(ExecError::Compile(reason)))),
                        }
                    }
                    Err(error) => done(Err(RezError::Exec(error))),
                }
            }
            Command::Derez { id, done } => {
                note(&ran);
                done(rezzed.remove(&id));
            }
            Command::EndFrame {
                sim_fps,
                time_dilation,
            } => {
                note(&ran);
                account.end_frame(TICK_FREQUENCY);
                let sim_fps = sim_fps.unwrap_or_else(|| account.region_fps());
                account.set_region_clock(sim_fps, time_dilation);
            }
            Command::Report {
                per_frame_factor,
                update_time_factor,
                sim_fps,
                publish,
            } => {
                note(&ran);
                if let Some(sim_fps) = sim_fps {
                    let dilation = account.region_time_dilation();
                    account.set_region_clock(sim_fps, dilation);
                }
                let held = rezzed.len().saturating_add(sessions.len());
                account.set_running(i32::try_from(held).unwrap_or(i32::MAX));
                publish(account.report(per_frame_factor, update_time_factor));
            }
            Command::Ossl {
                denial,
                gate,
                reply,
            } => {
                note(&ran);
                executor::set_ossl_gate_state(gate);
                let _ = reply.send(executor::set_ossl_denial(denial.as_deref()));
            }
            Command::Throttles { throttles, reply } => {
                note(&ran);
                executor::set_engine_throttles(
                    throttles.format_string_throttle,
                    throttles.chat_throttle,
                );
                let _ = reply.send(true);
            }
            Command::SceneBridge { bridge, reply } => {
                note(&ran);
                scene_bridge = Some(bridge);
                let _ = reply.send(true);
            }
            Command::Clock { done } => {
                note(&ran);
                let clock = RegionClock {
                    sim_fps: account.region_fps(),
                    time_dilation: account.region_time_dilation(),
                };
                done(clock);
            }
            Command::LaneRegister {
                function,
                registration,
                reply,
            } => {
                lane.register(function, registration);
                let _ = reply.send(());
            }
            Command::LaneStep { reply } => {
                lane_step(
                    &mut lane,
                    &mut started,
                    &mut region_host,
                    epoch,
                    clock_override,
                );
                let _ = reply.send(lane.stats());
            }
            Command::LaneStats { reply } => {
                let _ = reply.send(lane.stats());
            }
            // The wake carries nothing: the pass that follows runs the lane
            // step, which takes every return posted so far. Clearing the flag
            // here, before that drain, is what lets the next post rouse the
            // loop again — a return posted while the flag stood is already on
            // the queue this pass drains, so it needs no wake of its own.
            Command::LaneWake => lane.core().clear_wake(),
            Command::Grow {
                requested,
                source,
                reply,
            } => {
                let value = match source.recv() {
                    Ok(source) => memory_grow(requested, &source),
                    Err(_) => Err(ExecError::Open),
                };
                note(&ran);
                let _ = reply.send(value);
            }
            Command::Host { source, reply } => {
                let value = match source.recv() {
                    Ok(source) => memory_host(&source),
                    Err(_) => Err(ExecError::Open),
                };
                note(&ran);
                let _ = reply.send(value);
            }
            Command::Pair { source, reply } => {
                let value = match source.recv() {
                    Ok(source) => memory_pair(&source),
                    Err(_) => Err(ExecError::Open),
                };
                note(&ran);
                let _ = reply.send(value);
            }
            Command::Fault { source, reply } => {
                let value = match source.recv() {
                    Ok(source) => memory_fault(&source),
                    Err(_) => Err(ExecError::Open),
                };
                note(&ran);
                let _ = reply.send(value);
            }
            #[cfg(feature = "conformance")]
            Command::Conformance {
                source,
                name,
                case,
                reply,
            } => {
                let value = match source.recv() {
                    Ok(source) => run_conformance(&source, &name, case),
                    Err(_) => Err(ExecError::Open),
                };
                note(&ran);
                let _ = reply.send(value);
            }
            Command::Enqueue { id, reply } => {
                let _ = reply.send(host.enqueue(id));
            }
            Command::Sleep {
                id,
                ready_on,
                wake,
                reply,
            } => {
                let _ = reply.send(host.sleep(id, ready_on, wake));
            }
            Command::Tick { now, reply } => {
                let (schedule, _fired, error) = host.tick(now);
                let _ = reply.send(match error {
                    Some(error) => Err(error),
                    None => Ok(schedule),
                });
            }
            Command::Quanta {
                source,
                clock_step,
                quanta,
                reply,
            } => {
                let result = match source.recv() {
                    Ok(source) => {
                        executor::run_quanta(&source, clock_step, quanta).map_err(from_exec)
                    }
                    Err(_) => Err(ScheduleError::Closed),
                };
                let _ = reply.send(result);
            }
            Command::Begin {
                id,
                source,
                clock_step,
                quanta,
                reply,
            } => {
                // Take the body first so a refused open still accepts the
                // copy the caller made after the command queue admitted it.
                let body = source.recv();
                if sessions.contains_key(&id) {
                    let _ = reply.send(Err(ScheduleError::Engine(
                        "script is already open".to_owned(),
                    )));
                    continue;
                }
                if sessions.len() >= RUN_QUEUE {
                    refuse(
                        SCRIPT_RUN_QUEUE,
                        Kind::Hard,
                        count(RUN_QUEUE),
                        count(sessions.len()).saturating_add(1),
                        "script run",
                    );
                    let _ = reply.send(Err(ScheduleError::Run));
                    continue;
                }
                let source = match body {
                    Ok(source) => source,
                    Err(_) => {
                        let _ = reply.send(Err(ScheduleError::Closed));
                        continue;
                    }
                };
                match executor::open_session(&source, clock_step, quanta) {
                    Ok((session, slice)) => {
                        if slice.status != 0 {
                            sessions.insert(id, session);
                        } else {
                            host.forget(id);
                        }
                        let _ = reply.send(Ok(slice));
                    }
                    Err(error) => {
                        host.forget(id);
                        let _ = reply.send(Err(from_exec(error)));
                    }
                }
            }
            Command::Resume { id, reply } => {
                if host.asleep(id) || host.waiting(id) {
                    let _ = reply.send(Err(ScheduleError::Parked));
                    continue;
                }
                let open = sessions.contains_key(&id);
                let step = match sessions.get_mut(&id) {
                    Some(session) => session.resume().map_err(from_exec),
                    None => Err(ScheduleError::Engine("script is not open".to_owned())),
                };
                let finished = step.as_ref().ok().is_some_and(|slice| slice.status == 0);
                if open && (finished || step.is_err()) {
                    sessions.remove(&id);
                    host.forget(id);
                }
                let _ = reply.send(step);
            }
            Command::PermsOpen {
                id,
                source,
                task,
                owner,
                reply,
            } => {
                // Take the body first so a refused open still accepts the
                // copy the caller made after the command queue admitted it.
                let body = source.recv();
                note(&ran);
                if perms_sessions.contains_key(&id) {
                    let _ = reply.send(Err(ScheduleError::Engine(
                        "script is already open".to_owned(),
                    )));
                    continue;
                }
                if perms_sessions.len() >= PERMS_SESSIONS {
                    refuse(
                        SCRIPT_PERMS_SESSIONS,
                        Kind::Hard,
                        count(PERMS_SESSIONS),
                        count(perms_sessions.len()).saturating_add(1),
                        "script perms",
                    );
                    let _ = reply.send(Err(ScheduleError::Perms));
                    continue;
                }
                let source = match body {
                    Ok(source) => source,
                    Err(_) => {
                        let _ = reply.send(Err(ScheduleError::Closed));
                        continue;
                    }
                };
                let clock = RegionClock {
                    sim_fps: account.region_fps(),
                    time_dilation: account.region_time_dilation(),
                };
                match executor::PermsSession::open(&source, &task, &owner, clock) {
                    Ok((session, run)) => {
                        perms_sessions.insert(id, session);
                        let _ = reply.send(Ok(run));
                    }
                    Err(error) => {
                        let _ = reply.send(Err(from_exec(error)));
                    }
                }
            }
            Command::PermsAnswer {
                id,
                granter,
                answer,
                reply,
            } => {
                note(&ran);
                let step = match perms_sessions.get_mut(&id) {
                    Some(session) => session.answer(&granter, answer).map_err(from_exec),
                    None => Err(ScheduleError::Engine("script is not open".to_owned())),
                };
                let _ = reply.send(step);
            }
            Command::PermsClose { id, reply } => {
                note(&ran);
                let existed = perms_sessions.remove(&id).is_some();
                let _ = reply.send(existed);
            }
            #[cfg(test)]
            Command::Hold { entered, release } => {
                let _ = entered.send(());
                let _ = release.recv();
            }
        }
    }
    // Stop the lane's workers and join them, as the pin's scheduler
    // teardown waits for its service threads. A worker blocked in a body
    // is the caller's to release first: the join waits for it.
    lane.core().stop_and_join();
}

impl Drop for ScriptThread {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parked_script_keeps_its_prints_while_another_runs() {
        let mut thread = ScriptThread::start().unwrap();
        assert_ne!(thread.id(), std::thread::current().id());
        let first = b"print(\"one\")\nlocal total = 0\nfor i = 1, 80 do\n    total += i\nend\nprint(\"two\")\n";
        let mut slice = thread.begin_script(1, first, 0.001, 0.005).unwrap();
        let mut steps = 0;
        while !slice.printed.contains("one") && slice.status == 1 && steps < 16 {
            slice = thread.resume_script(1).unwrap();
            steps += 1;
        }
        assert!(slice.printed.contains("one"), "{}", slice.printed);
        assert!(!slice.printed.contains("two"), "{}", slice.printed);
        assert_eq!(slice.status, 1);

        let mut other = thread
            .begin_script(2, b"print(\"bee\")\n", 0.001, 0.005)
            .unwrap();
        steps = 0;
        while other.status == 1 && steps < 8 {
            other = thread.resume_script(2).unwrap();
            steps += 1;
        }
        assert_eq!(other.status, 0);
        assert!(other.printed.contains("bee"));

        let mut again = thread.resume_script(1).unwrap();
        steps = 0;
        while again.status == 1 && steps < 32 {
            again = thread.resume_script(1).unwrap();
            steps += 1;
        }
        assert_eq!(again.status, 0, "{}", again.printed);
        assert_eq!(again.printed.matches("one").count(), 1);
        assert!(again.printed.contains("two"), "{}", again.printed);
        thread.stop().unwrap();
    }

    /// The Q342 review's FIX: a scheduled script calls the nine base64 and
    /// URL functions the same way a default script does. Before the fix the
    /// names were nil in the scheduled environment and the first call
    /// faulted; the deprecated XOR binding also needed a sleep-recording
    /// context valid there, so its 300 ms write lands in the session's own
    /// record instead of past it. The values are the Phlox recording's
    /// (fixtures/script-oracle/base64.txt) and the functions.rs unit tests.
    #[test]
    fn a_scheduled_script_calls_the_base64_and_url_functions() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"\
print(ll.StringToBase64(\"abc\"))
print(ll.Base64ToString(\"YWJjZGVm\"))
print(ll.IntegerToBase64(1))
print(tostring(ll.Base64ToInteger(\"AB==\")))
print(ll.XorBase64Strings(\"YWJj\", \"YWJk\"))
print(ll.XorBase64StringsCorrect(\"YWJj\", \"YWJk\"))
print(ll.XorBase64(\"YWJj\", \"YWJk\"))
print(ll.EscapeURL(\"a b\"))
print(ll.UnescapeURL(\"%FF%41\"))
";
        let mut slice = thread.begin_script(1, source, 0.001, 0.005).unwrap();
        let mut steps = 0;
        while slice.status == 1 && steps < 16 {
            slice = thread.resume_script(1).unwrap();
            steps += 1;
        }
        assert_eq!(slice.status, 0, "{}", slice.printed);
        assert_eq!(
            slice.printed,
            "YWJj\nabcdef\nAAAAAQ==\n1048576\nAAAH\nAAAH\nAAAH\na%20b\n%FFA"
        );
        thread.stop().unwrap();
    }

    #[test]
    fn an_oversize_quanta_is_refused_before_it_is_queued() {
        let thread = ScriptThread::start().unwrap();
        let source = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = thread.run_quanta(&source, 0.001, 0.005).unwrap_err();
        assert!(matches!(error, ScheduleError::Chunk));
    }

    /// The scheduled-script environment installs the P4.F1.7 bindings too
    /// (the review's fault: a scheduled call to `iw.SubStringIndex`
    /// faulted because the quanta environment omitted the registration the
    /// default script's run carries). Both scheduled entries reach them —
    /// the one-shot run and the kept session — and so does the region
    /// start, the production path for a loaded prim's scripts (the second
    /// review's fault: `populate_start` omitted the registration, and a
    /// region start calling the bindings faulted with "runtime error").
    #[test]
    fn a_scheduled_script_calls_the_string_bindings() {
        // The capture takes strings only, so every result is tostring'ed:
        // a missing binding would fault the concat or tostring on nil.
        let source = b"print(tostring(iw.SubStringIndex(\"a\", \"a\", 0, 1)))\n\
                       print(tostring(ll.ToUpper(\"ab\")))\n\
                       print(tostring(iw.ReverseString(\"ab\")))\n\
                       print(tostring(iw.Char2Int(\"A\", 0)))\n\
                       print(tostring(iw.Int2Char(65)))\n";
        let want = "0\nAB\nba\n65\nA";
        let mut thread = ScriptThread::start().unwrap();
        // An `Ok` return is the run finished (the engine resumes a
        // preempted first window to completion); the prints are the proof
        // the bindings ran.
        let run = thread.run_quanta(source, 0.001, 0.005).unwrap();
        assert_eq!(run.printed, want, "the one-shot scheduled run");
        let mut slice = thread.begin_script(1, source, 0.001, 0.005).unwrap();
        let mut steps = 0;
        while slice.status == 1 && steps < 8 {
            slice = thread.resume_script(1).unwrap();
            steps += 1;
        }
        assert_eq!(slice.status, 0, "{}", slice.printed);
        assert_eq!(slice.printed, want, "the kept scheduled session");
        // The region-start environment carries the same bindings, and the
        // values are the pin's: `llStringLength` counts UTF-16 code units
        // (`LSLSystemAPI.cs` 15568, `str?.Length`), so the astral character
        // is 2 — the engine's own table counts code points — and
        // `iwReverseString` reverses the units (15788-15792). The probe the
        // review ran through `region_start` faulted with "runtime error"
        // before the registration; a wrong body would say 1 or fault.
        // The third say is a lone high surrogate, and the outbox carries
        // the pin's bytes for it: `iwInt2Char(55296)` leaves the engine as
        // the three-byte lone-surrogate encoding, and the say record
        // converts it to the one U+FFFD .NET's UTF-8 encoder writes — the
        // byte the strings recording's `i2c.surro` say pins. Without the
        // conversion the consumer's lossy read would expand the encoding
        // into three U+FFFDs, and the scene chat would carry them where
        // the pin carries one.
        const REGION_START_STRINGS: &[u8] = b"default {\
            state_entry() {\
                llSay(0, (string)llStringLength(\"\xF0\x9F\x98\x80\"));\
                llSay(0, iwReverseString(\"ab\"));\
                llSay(0, iwInt2Char(55296));\
            }\
        }";
        let start = thread
            .region_start(
                item(341),
                asset(341),
                REGION_START_STRINGS,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.finished, "the region start ran to its end");
        assert_eq!(
            start.says,
            vec![
                HostSay {
                    channel: 0,
                    message: b"2".to_vec(),
                },
                HostSay {
                    channel: 0,
                    message: b"ba".to_vec(),
                },
                HostSay {
                    channel: 0,
                    message: b"\xEF\xBF\xBD".to_vec(),
                },
            ],
            "the region-start script called the string bindings"
        );
        thread.stop().unwrap();
    }

    /// The region-start environment carries the nine base64 and URL
    /// bindings too (`populate_start` reaches `register_pure`, whose
    /// generated entries carry the nine), so a script that
    /// starts with a region calls them the way a default script does —
    /// the review's carry-up note. The deprecated XOR binding's sleep
    /// write belongs to a run's record: the region-start context is a
    /// StartRecord, which keeps no sleep, so the write checks the
    /// context's kind tag and records nothing there; the binding still
    /// answers with the pin's values, both recorded in
    /// `fixtures/script-oracle/base64.txt` (`sleep.two`'s `AAAH` and
    /// `esc.words`' `a%20b`), and the run reaches its end.
    #[test]
    fn a_region_start_script_calls_the_xor_base64_binding() {
        const REGION_START_XOR: &[u8] = b"default {\
            state_entry() {\
                llSay(0, llXorBase64Strings(\"YWJj\", \"YWJk\"));\
                llSay(0, llEscapeURL(\"a b\"));\
            }\
        }";
        let mut thread = ScriptThread::start().unwrap();
        let start = thread
            .region_start(
                item(342),
                asset(342),
                REGION_START_XOR,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.finished, "the region start ran to its end");
        assert_eq!(
            start.says,
            vec![
                HostSay {
                    channel: 0,
                    message: b"AAAH".to_vec(),
                },
                HostSay {
                    channel: 0,
                    message: b"a%20b".to_vec(),
                },
            ],
            "the region-start script called the base64 and URL bindings"
        );
        thread.stop().unwrap();
    }

    // The region-start sources are test literals. The expected event shape is
    // the fixture `fixtures/region-start/start.txt`, checked below.
    const REGION_START_BOTH: &[u8] = b"default {\
        state_entry() { llSay(0, \"entered\"); }\
        changed(integer change) { llSay(1, (string)change); }\
    }";
    const REGION_START_ENTRY_ONLY: &[u8] = b"default { state_entry() { llSay(0, \"entered\"); } }";
    const REGION_START_WITH_REZ: &[u8] = b"default {\
        state_entry() { llSay(0, \"entered\"); }\
        on_rez(integer param) { llSay(2, \"rez\"); }\
        changed(integer change) { llSay(1, (string)change); }\
    }";

    /// One region-start test item id. The pin registers the interpreter by
    /// item id, so every test that holds a session uses its own id.
    fn item(id: u128) -> Uuid {
        Uuid::from_u128(id)
    }

    /// One region-start test asset id, apart from every test item id. The
    /// engine does not read it; a kill test names the asset its recording
    /// shouts (Q336).
    fn asset(id: u128) -> Uuid {
        Uuid::from_u128(0x9000_0000_0000_0000_0000_0000_0000_0000 + id)
    }

    /// The longest a test waits for the scheduler loop to hand over a note.
    const NOTE_WAIT: Duration = Duration::from_secs(20);

    /// The routing a region-start test hands the script thread: no stored
    /// choice, on a region with the shipped ini's layout (Phlox the default,
    /// both engines loaded, no saved state). Its sources carry no
    /// `//YEngine:` header, so a compile failure stays an ordinary error.
    fn test_routing() -> StartRouting {
        StartRouting {
            object: Uuid::nil(),
            flags: 0,
            layout: crate::routing::EngineLayout::from_region("InWorldz.Phlox", true, true),
        }
    }

    /// A sink that drops every note.
    fn none() -> RegionSink {
        Box::new(|_| {})
    }

    /// A sink that hands every note to the test.
    fn channel_sink() -> (RegionSink, Receiver<RegionNote>) {
        let (tx, rx) = mpsc::channel();
        let sink: RegionSink = Box::new(move |note| {
            let _ = tx.send(note);
        });
        (sink, rx)
    }

    fn say(channel: i32, message: &[u8]) -> HostSay {
        HostSay {
            channel,
            message: message.to_vec(),
        }
    }

    /// The first `count` says the sink was handed, in order. A ran-event
    /// trace (P4.6) may ride in between: these tests carry the says.
    fn collect_says(notes: &Receiver<RegionNote>, count: usize) -> Vec<HostSay> {
        let mut says = Vec::new();
        while says.len() < count {
            match notes.recv_timeout(NOTE_WAIT) {
                Ok(RegionNote::Says(more)) => says.extend(more),
                Ok(RegionNote::Ran(_)) => {}
                Ok(RegionNote::Fault(fault)) => panic!("the session faulted: {fault}"),
                Ok(RegionNote::Killed { message }) => panic!("the script was killed: {message}"),
                Err(error) => panic!("only {} says arrived: {error}", says.len()),
            }
        }
        says
    }

    /// Nothing more reaches the sink but a ran-event trace (P4.6): every
    /// say was handed over once.
    fn assert_quiet(notes: &Receiver<RegionNote>) {
        loop {
            match notes.recv_timeout(Duration::from_millis(100)) {
                Ok(RegionNote::Ran(_)) => {}
                Ok(note) => panic!("an extra note reached the sink: {note:?}"),
                Err(_) => break,
            }
        }
    }

    /// The count `ferroan-diag` carries for one limit id and action, 0 when it
    /// has not been hit. The tests read the counter and not a log line because
    /// they share one process and run in parallel, so a count proves more than
    /// a line's presence does.
    fn limit_hits(id: &str, action: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(prefix.as_str()))
            .and_then(|count| count.trim().parse::<u64>().ok())
            .unwrap_or(0)
    }

    /// The largest `observed` `ferroan-diag` has logged for one limit id, 0 when
    /// it has not been hit. Unlike [`limit_hits`], which reads a counter and is
    /// therefore immune to the shared process, this reads a ring line, and it is
    /// for the one id whose claim is the readout's *unit* rather than its
    /// occurrence. The maximum keeps a parallel run's line from deciding it:
    /// every line this id produces carries the same unit.
    fn limit_observed(id: &str) -> u64 {
        let marker = format!("limit {id} ");
        ferroan_diag::render()
            .lines()
            .filter(|line| line.contains(marker.as_str()))
            .filter_map(|line| line.split("observed=").nth(1))
            .filter_map(|rest| rest.split(' ').next())
            .filter_map(|text| text.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
    }

    /// The held record once the scheduler loop has finished the start.
    fn wait_finished(thread: &ScriptThread, id: Uuid) -> RegionStart {
        let until = Instant::now() + NOTE_WAIT;
        loop {
            let state = thread
                .region_state(id)
                .unwrap()
                .expect("the session is held");
            if state.finished {
                return state;
            }
            assert!(Instant::now() < until, "the start never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_region_start_runs_state_entry_then_changed() {
        let mut thread = ScriptThread::start().unwrap();
        let start = thread
            .region_start(
                item(1),
                asset(1),
                REGION_START_BOTH,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.queued_state_entry);
        assert!(start.queued_changed);
        assert!(start.ran_state_entry);
        assert!(start.ran_changed);
        assert!(!start.says_truncated);
        assert!(start.finished);
        assert_eq!(start.sleep, 0.0);
        assert_eq!(
            start.says,
            vec![
                HostSay {
                    channel: 0,
                    message: b"entered".to_vec(),
                },
                HostSay {
                    channel: 1,
                    message: b"1024".to_vec(),
                },
            ]
        );
        thread.stop().unwrap();
    }

    #[test]
    fn a_region_start_posts_changed_only_when_the_state_has_it() {
        let mut thread = ScriptThread::start().unwrap();
        let start = thread
            .region_start(
                item(2),
                asset(2),
                REGION_START_ENTRY_ONLY,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.queued_state_entry);
        assert!(!start.queued_changed);
        assert!(start.ran_state_entry);
        assert!(!start.ran_changed);
        assert_eq!(start.says.len(), 1);
        assert_eq!(start.says[0].channel, 0);
        assert_eq!(start.says[0].message, b"entered");
        thread.stop().unwrap();
    }

    /// A service lane host call parks the script (P4.21): the call records its
    /// request and suspends the handler, so the drive stops with the session
    /// lane-owned and the says before the call are the drive's whole output.
    /// The body holds the call until the test releases it, so the parked state
    /// is observed rather than raced. This is the park half of the lane; the
    /// answer half (the lane runs the call and the resume pushes the value) is
    /// exercised by the recording match below.
    #[test]
    fn a_lane_call_parks_the_script() {
        use crate::lane::{LaneAnswer, LaneKind, LaneOutcome};
        use std::sync::atomic::Ordering;
        let mut thread = ScriptThread::start().unwrap();
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let released = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // A failed assert below unwinds while the body still spins, and
        // `ScriptThread`'s drop joins the lane workers, so the guard releases
        // the body first: declared after `thread`, it drops before it. A
        // regression then fails red instead of hanging the join — the match
        // harness's `GateGuard` (events.rs) is the same pattern.
        struct ReleaseOnDrop(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for ReleaseOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release_guard = ReleaseOnDrop(Arc::clone(&released));
        let body_entered = Arc::clone(&entered);
        let body_released = Arc::clone(&released);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_args| {
                        body_entered.store(true, Ordering::SeqCst);
                        while !body_released.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(b"First User".to_vec()),
                            delay_ms: 0,
                            event: None,
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                llSay(0, \"ask\");\
                llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                llSay(0, \"never\");\
            }\
        }";
        let start = thread
            .region_start(
                item(100),
                asset(100),
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.lane_parked, "the lane call did not park the script");
        assert!(!start.finished, "a parked script has not finished");
        assert_eq!(
            start.says,
            vec![HostSay {
                channel: 0,
                message: b"ask".to_vec(),
            }],
            "the says before the park are the drive's whole output"
        );
        // The worker holds the call until the test releases it.
        let until = Instant::now() + NOTE_WAIT;
        while !entered.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < until,
                "the service worker did not take the call"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        // The session is held but off both lists while the lane owns it.
        assert!(thread.region_state(item(100)).unwrap().is_some());
        released.store(true, Ordering::SeqCst);
        thread.stop().unwrap();
    }

    /// A service call whose body never returns must not hold region shutdown
    /// (P4.21). The stop join waits [`LANE_JOIN_WAIT`] for the workers
    /// together, reports the ones still inside a body on `script.lane-join` and
    /// abandons them, which detaches the thread instead of leaking it. The pin
    /// waits for nothing at all — `PhloxExecutionScheduler.Stop()` is an empty
    /// body whose comment says the lanes "need no stop"
    /// (`PhloxExecutionScheduler.cs` 1382-1384) — and gives its own thread join
    /// one 5000 ms (`PhloxMasterScheduler.cs` 97). This drives the real
    /// shutdown path: `ScriptThread::stop`, whose join is the script thread's
    /// last act.
    #[test]
    fn a_lane_worker_stuck_in_a_body_does_not_hold_the_stop() {
        use crate::lane::{LANE_JOIN_WAIT, LaneAnswer, LaneKind, LaneOutcome};
        use std::sync::atomic::Ordering;
        let mut thread = ScriptThread::start().unwrap();
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let released = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // The body holds the call until the test releases it, so a worker is
        // still inside it when the stop begins. The guard releases it on an
        // unwind too, declared after `thread` so it drops first.
        struct ReleaseOnDrop(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for ReleaseOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release_guard = ReleaseOnDrop(Arc::clone(&released));
        let body_entered = Arc::clone(&entered);
        let body_released = Arc::clone(&released);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_args| {
                        body_entered.store(true, Ordering::SeqCst);
                        while !body_released.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(Vec::new()),
                            delay_ms: 0,
                            event: None,
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
            }\
        }";
        thread
            .region_start(
                item(104),
                asset(104),
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        // Wait until a worker is inside the body, so the stop below waits for
        // a live thread rather than finding an idle lane.
        let until = Instant::now() + NOTE_WAIT;
        while !entered.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < until,
                "the service worker did not take the call"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        // The bound this test waits for is the one docs/LIMITS.md publishes for
        // script.lane-join. Pinning the literal is what stops the constant and
        // the row drifting apart, which an assertion written against the
        // constant itself could not do.
        assert_eq!(LANE_JOIN_WAIT, Duration::from_millis(5_000));
        let before = limit_hits("script.lane-join", "drop");
        let started = Instant::now();
        thread.stop().unwrap();
        let elapsed = started.elapsed();
        released.store(true, Ordering::SeqCst);
        // The slack is scheduling jitter only — the wait is deadline-based, so
        // it returns at the bound — and is small enough that a budget doubled
        // or tripled here fails rather than staying green.
        assert!(
            elapsed < LANE_JOIN_WAIT + Duration::from_secs(2),
            "the stop waited {elapsed:?} for a worker stuck in a body; the published bound for script.lane-join is 5,000 ms"
        );
        assert!(
            limit_hits("script.lane-join", "drop") > before,
            "the abandoned worker must report on script.lane-join"
        );
        // The bound is a wait, so the readout must carry the wait that crossed
        // it and not the headcount it abandoned: `configured=5000 observed=1`
        // pairs a millisecond budget with a count and reads as nowhere near the
        // limit. `regex.match-timeout`'s row publishes the same convention.
        let budget =
            u64::try_from(LANE_JOIN_WAIT.as_millis()).expect("the budget is a count of ms");
        let observed = limit_observed("script.lane-join");
        assert!(
            observed >= budget,
            "the join reported observed={observed} against a {budget} ms budget: the readout must carry the wait that crossed the bound, not the count of workers it abandoned"
        );
    }

    /// A body that panics must not strand the lane (P4.21). The pin catches the
    /// exception and posts it as the call's fault (`RunServiceCall` 1183-1187,
    /// 1195); a body that unwound instead would take its worker with it before
    /// the worker gives its slot back, so four panicking service bodies would
    /// leave `service_workers` at the cap of four and every later call would
    /// queue with no worker to take it. Five calls, one past that cap, are the
    /// probe: all five must fault their session, and the fifth is the one that
    /// proves the slot came back.
    #[test]
    fn a_panicking_lane_body_faults_the_session_and_releases_its_worker() {
        use crate::lane::{LaneAnswer, LaneFault, LaneKind, LaneOutcome, LaneRegistration};
        let mut thread = ScriptThread::start().unwrap();
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(|_args| -> Result<LaneOutcome, LaneFault> {
                        panic!("the lane body is broken")
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
            }\
        }";
        let faults = Arc::new(Mutex::new(Vec::<String>::new()));
        let collect = {
            let faults = Arc::clone(&faults);
            move || -> RegionSink {
                let faults = Arc::clone(&faults);
                Box::new(move |note: RegionNote| {
                    if let RegionNote::Fault(message) = note
                        && let Ok(mut guard) = faults.lock()
                    {
                        guard.push(message);
                    }
                })
            }
        };
        for index in 0..5u128 {
            thread
                .region_start(
                    item(200 + index),
                    asset(200 + index),
                    source,
                    executor::CHANGED_REGION_START,
                    true,
                    collect(),
                    test_routing(),
                )
                .unwrap();
        }
        let until = Instant::now() + NOTE_WAIT;
        let seen = loop {
            let count = match faults.lock() {
                Ok(guard) => guard.len(),
                Err(poison) => poison.into_inner().len(),
            };
            if count >= 5 {
                break count;
            }
            assert!(
                Instant::now() < until,
                "only {count} of the five panicking bodies faulted their session; a \
                 body that unwound strands its worker's slot and the fifth call \
                 waits for a worker the cap will not start"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(seen, 5, "every panicking body must fault its session");
        let messages = match faults.lock() {
            Ok(guard) => guard.clone(),
            Err(poison) => poison.into_inner().clone(),
        };
        assert!(
            messages
                .iter()
                .all(|message| message.contains("the lane body is broken")),
            "every fault must carry the panic's text: {messages:?}"
        );
        thread.stop().unwrap();
    }

    /// Drives one lane call whose body answers with `value` and posts an event
    /// whose key and data are `event`, and returns the fault the answer closes
    /// the session with. The body answers at once, so the test waits on the
    /// scheduler's apply rather than on a gate.
    fn lane_answer_fault(value: Vec<u8>, event: Option<(Vec<u8>, Vec<u8>)>, item: Uuid) -> String {
        use crate::lane::{LaneAnswer, LaneEvent, LaneKind, LaneOutcome, LaneRegistration};
        let mut thread = ScriptThread::start().unwrap();
        let body_value = value;
        let body_event = event;
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_| {
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(body_value.clone()),
                            delay_ms: 0,
                            event: body_event.as_ref().map(|(key, data)| LaneEvent {
                                key: key.clone(),
                                data: data.clone(),
                            }),
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                llSay(0, \"never\");\
            }\
        }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item,
                asset(item.as_u128()),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        // A refused answer faults the session instead of resuming the handler,
        // so the `llSay` after the call never runs and the script is not left
        // parked on an answer that will not land.
        let until = Instant::now() + NOTE_WAIT;
        loop {
            assert!(
                Instant::now() < until,
                "a refused lane answer must fault the session"
            );
            match notes.recv_timeout(Duration::from_millis(20)) {
                Ok(RegionNote::Fault(message)) => {
                    thread.stop().unwrap();
                    return message;
                }
                Ok(RegionNote::Says(says)) => {
                    panic!("a refused lane answer must not resume the handler: {says:?}");
                }
                // The ran trace is not this test's subject, as the region's
                // own delivery ignores it (P4.6).
                Ok(RegionNote::Ran(_)) => {}
                Ok(RegionNote::Killed { message }) => {
                    panic!("the session was killed instead of faulting: {message}");
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the session closed without a fault note");
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// A lane answer whose value is above [`executor::LANE_ANSWER_BYTES`] is
    /// refused before the shim copies it, reported on `script.lane-answer-bytes`
    /// and turned into a session fault (P4.21). The pin caps no piece of a
    /// deferred answer and carries the result by reference, so there is no pin
    /// bound to inherit; Ferroan copies the pieces into the session record and
    /// the queued events, and this is the bound on that copy. One byte over is
    /// the mutation this catches: without the check the answer is stored, the
    /// handler resumes and says "never".
    #[test]
    fn an_oversized_lane_answer_is_refused_before_it_is_copied() {
        // The published literal, not the constant under test: only it catches
        // the Rust constant and the C++ macro moving together, which is the
        // drift `script.lane-answer-bytes` would then report a `configured`
        // value for that neither side enforces nor docs/LIMITS.md publishes.
        assert_eq!(executor::LANE_ANSWER_BYTES, 131_072);
        let before = limit_hits("script.lane-answer-bytes", "refuse");
        let over = 131_072 + 1;
        let message = lane_answer_fault(vec![b'x'; over], None, item(105));
        assert!(
            message.contains("the lane answer value exceeds the byte cap"),
            "the fault must name the refused piece, got {message:?}"
        );
        assert!(
            limit_hits("script.lane-answer-bytes", "refuse") > before,
            "the refused answer must report on script.lane-answer-bytes"
        );
    }

    /// The same bound on the query key of the dataserver event an answer
    /// carries: one byte over is refused before the event is queued.
    #[test]
    fn an_oversized_lane_event_key_is_refused_before_it_is_copied() {
        // The published literal, not the constant under test: only it catches
        // the Rust constant and the C++ macro moving together, which is the
        // drift `script.lane-answer-bytes` would then report a `configured`
        // value for that neither side enforces nor docs/LIMITS.md publishes.
        assert_eq!(executor::LANE_ANSWER_BYTES, 131_072);
        let before = limit_hits("script.lane-answer-bytes", "refuse");
        let over = 131_072 + 1;
        let message = lane_answer_fault(
            b"answer".to_vec(),
            Some((vec![b'k'; over], b"data".to_vec())),
            item(106),
        );
        assert!(
            message.contains("the lane event key exceeds the byte cap"),
            "the fault must name the refused piece, got {message:?}"
        );
        assert!(
            limit_hits("script.lane-answer-bytes", "refuse") > before,
            "the refused event must report on script.lane-answer-bytes"
        );
    }

    /// The same bound on the answer text of the dataserver event, with the
    /// value and the key both inside the cap so the event piece is the one the
    /// shim refuses.
    #[test]
    fn an_oversized_lane_event_data_is_refused_before_it_is_copied() {
        // The published literal, not the constant under test: only it catches
        // the Rust constant and the C++ macro moving together, which is the
        // drift `script.lane-answer-bytes` would then report a `configured`
        // value for that neither side enforces nor docs/LIMITS.md publishes.
        assert_eq!(executor::LANE_ANSWER_BYTES, 131_072);
        let before = limit_hits("script.lane-answer-bytes", "refuse");
        let over = 131_072 + 1;
        let message = lane_answer_fault(
            b"answer".to_vec(),
            Some((b"key".to_vec(), vec![b'd'; over])),
            item(107),
        );
        assert!(
            message.contains("the lane event data exceeds the byte cap"),
            "the fault must name the refused piece, got {message:?}"
        );
        assert!(
            limit_hits("script.lane-answer-bytes", "refuse") > before,
            "the refused event must report on script.lane-answer-bytes"
        );
    }

    /// The bound's other side: a piece at exactly [`executor::LANE_ANSWER_BYTES`]
    /// is not refused, so the cap is `>` and not `>=`. The answer then reaches
    /// the engine, which is where it stops: 131072 bytes is the script's whole
    /// memory budget, so the engine refuses the value with its own "not enough
    /// memory". That refusal is the engine's bound and not this one — what the
    /// two texts together prove is that the shim stored the answer instead of
    /// refusing it, which is the difference `>` and `>=` make.
    ///
    /// The test reads the fault text and not the counter, because the counter
    /// is process-global and the three refusal probes share this limit id: in a
    /// parallel run another probe's hit lands between this test's two reads, so
    /// an exact count is not observable from one test. That is why the refusal
    /// probes assert a delta and this one asserts the text, which only its own
    /// answer can produce.
    #[test]
    fn a_lane_answer_at_the_byte_cap_is_not_refused() {
        use crate::lane::{LaneAnswer, LaneKind, LaneOutcome};
        // The published literal, not the constant under test, for the reason
        // the three refusal probes above give.
        assert_eq!(executor::LANE_ANSWER_BYTES, 131_072);
        let mut thread = ScriptThread::start().unwrap();
        let value = vec![b'x'; 131_072];
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_| {
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(value.clone()),
                            delay_ms: 0,
                            event: None,
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                llSay(0, \"never\");\
            }\
        }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item(108),
                asset(108),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        let until = Instant::now() + NOTE_WAIT;
        let mut answered = false;
        while Instant::now() < until {
            match notes.recv_timeout(Duration::from_millis(20)) {
                Ok(RegionNote::Fault(message)) => {
                    assert!(
                        !message.contains("exceeds the byte cap"),
                        "a piece at the cap must not be refused by the bound, got {message:?}"
                    );
                    assert!(
                        message.contains("not enough memory"),
                        "the shim must have stored the answer for the engine to \
                         refuse it, got {message:?}"
                    );
                    answered = true;
                    break;
                }
                Ok(RegionNote::Says(says)) => {
                    panic!("the engine must refuse a value at its whole memory budget: {says:?}");
                }
                // The ran trace is not this test's subject, as the region's
                // own delivery ignores it (P4.6).
                Ok(RegionNote::Ran(_)) => {}
                Ok(RegionNote::Killed { message }) => {
                    panic!("the script was killed instead of the engine refusing: {message}");
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the session closed without a note");
                }
            }
        }
        assert!(
            answered,
            "the session must answer within the wait, got {answered}"
        );
        thread.stop().unwrap();
    }

    /// A lane call's answer resumes the parked handler: the continuation
    /// pushes the value, the handler runs on, and the says after the call
    /// reach the sink (P4.21). This is the resume half of the lane without
    /// the deadline or the gate; the recording match exercises both.
    #[test]
    fn a_lane_answer_resumes_the_parked_script() {
        use crate::lane::{LaneAnswer, LaneKind, LaneOutcome};
        let mut thread = ScriptThread::start().unwrap();
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(|_args| {
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(b"First User".to_vec()),
                            delay_ms: 0,
                            event: None,
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                llSay(0, \"ask\");\
                string n = llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                llSay(0, \"got [\" + n + \"]\");\
                llSay(0, \"done\");\
            }\
        }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item(101),
                asset(101),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        let says = collect_says(&notes, 3);
        assert_eq!(
            says,
            vec![say(0, b"ask"), say(0, b"got [First User]"), say(0, b"done"),],
            "the answer did not resume the handler with the value"
        );
        thread.stop().unwrap();
    }

    /// A listen posted while the lane owns the session waits in the posted
    /// queue instead of waking the run queue (P4.21 over P4.6). The pin's
    /// admission starts an event only for a script in
    /// `RuntimeState.Status.Waiting`; every other state, including one
    /// inside a syscall, takes the final `else` and is queued with
    /// `QueueEvent` (`PhloxExecutionScheduler.cs` 1846-1868), and the event
    /// runs when the script resumes. Waking a parked session instead gives
    /// `drive_held` a lane call the lane already took, which the take
    /// refuses and the drive then faults the session with, losing the
    /// pending answer and the queued listen together.
    #[test]
    fn a_listen_posted_to_a_lane_parked_session_waits_for_the_answer() {
        use crate::lane::{LaneAnswer, LaneKind, LaneOutcome};
        use std::sync::atomic::Ordering;
        let mut thread = ScriptThread::start().unwrap();
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let released = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // The body holds the call until the test releases it, so the park
        // is observed rather than raced. The guard releases it on an unwind
        // too, declared after `thread` so it drops first: a regression then
        // fails red instead of hanging the join, as
        // `a_lane_call_parks_the_script` does.
        struct ReleaseOnDrop(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for ReleaseOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release_guard = ReleaseOnDrop(Arc::clone(&released));
        let body_entered = Arc::clone(&entered);
        let body_released = Arc::clone(&released);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_args| {
                        body_entered.store(true, Ordering::SeqCst);
                        while !body_released.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(b"First User".to_vec()),
                            delay_ms: 0,
                            event: None,
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                llSay(0, \"ask\");\
                string n = llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                llSay(0, \"got [\" + n + \"]\");\
            }\
            listen(integer channel, string name, key id, string message) {\
                llSay(0, \"heard \" + message);\
            }\
        }";
        let (sink, notes) = channel_sink();
        let start = thread
            .region_start(
                item(103),
                asset(103),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        assert!(start.lane_parked, "the lane call did not park the script");
        let until = Instant::now() + NOTE_WAIT;
        while !entered.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < until,
                "the service worker did not take the call"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        // The post lands while the lane owns the session: the event joins
        // the queue and the session stays parked and held.
        thread
            .post_listen(item(103), 7, b"tester", [0x74; 16], b"hello")
            .unwrap();
        let state = thread
            .session_state(item(103))
            .unwrap()
            .expect("the parked session must survive the post");
        assert_eq!(
            state.queue,
            vec!["LISTEN"],
            "the posted listen must wait in the queue while the lane owns the session"
        );
        // Releasing the body resumes the handler; the queued listen runs
        // after it, as the pin runs a queued event on the next drive.
        released.store(true, Ordering::SeqCst);
        let says = collect_says(&notes, 3);
        assert_eq!(
            says,
            vec![
                say(0, b"ask"),
                say(0, b"got [First User]"),
                say(0, b"heard hello"),
            ],
            "the queued listen must run after the resumed handler"
        );
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// One handler makes two lane calls, each answer carrying a dataserver
    /// event (P4.21): both events arrive, in answer order. The pin queues
    /// every event the body posts to the script's own event queue; one slot
    /// on the session record would lose the first event when the handler
    /// parks on the second call before the first dispatches — the mutation
    /// that keeps only the newest event fails this test (only the `dsB` say
    /// arrives).
    #[test]
    fn two_lane_calls_keep_both_dataserver_events() {
        use crate::lane::{LaneAnswer, LaneEvent, LaneKind, LaneOutcome};
        use std::sync::atomic::Ordering;
        // The two recorded keys' raw 16 bytes: a270 and b270.
        let key_a: Vec<u8> = vec![
            0x5a, 0x5a, 0x5a, 0x5a, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xa2, 0x70,
        ];
        let key_b: Vec<u8> = vec![
            0x5a, 0x5a, 0x5a, 0x5a, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xb2, 0x70,
        ];
        let mut thread = ScriptThread::start().unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let body_calls = Arc::clone(&calls);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_args| {
                        // The calls park one at a time, so the counter is
                        // the call's own index: the first answers with the
                        // a270 key and the second with the b270 key, and
                        // each posts that key's dataserver event.
                        let (value, event) = if body_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                            (
                                LaneAnswer::Key(key_a.clone()),
                                LaneEvent {
                                    key: key_a.clone(),
                                    data: b"one".to_vec(),
                                },
                            )
                        } else {
                            (
                                LaneAnswer::Key(key_b.clone()),
                                LaneEvent {
                                    key: key_b.clone(),
                                    data: b"two".to_vec(),
                                },
                            )
                        };
                        Ok(LaneOutcome {
                            value,
                            delay_ms: 0,
                            event: Some(event),
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"key gA = NULL_KEY;\
            key gB = NULL_KEY;\
            default {\
            state_entry() {\
                llSay(0, \"ask\");\
                gA = llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                gB = llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000b270\");\
                llSay(0, \"done\");\
            }\
            dataserver(key query_id, string data) {\
                if (query_id == gA) llSay(0, \"dsA [\" + data + \"]\");\
                if (query_id == gB) llSay(0, \"dsB [\" + data + \"]\");\
            }\
        }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item(102),
                asset(102),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        let says = collect_says(&notes, 4);
        assert_eq!(
            says,
            vec![
                say(0, b"ask"),
                say(0, b"done"),
                say(0, b"dsA [one]"),
                say(0, b"dsB [two]"),
            ],
            "both dataserver events must arrive, in answer order"
        );
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// The lane event cap at its boundary: a handler that makes
    /// [`executor::LANE_EVENTS`] + 1 lane calls, each answer carrying a
    /// dataserver event, keeps the first 64 events in answer order and
    /// drops the 65th when its answer arrives — the pin's event queue drops
    /// an incoming ordinary event when full — and the drop reports on
    /// `script.lane-events` as a drop, the answer itself landing.
    #[test]
    fn the_lane_event_cap_drops_the_sixty_fifth_event() {
        use crate::lane::{LaneAnswer, LaneEvent, LaneKind, LaneOutcome};
        use std::sync::atomic::Ordering;
        let mut thread = ScriptThread::start().unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let body_calls = Arc::clone(&calls);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::Void,
                    body: Arc::new(move |_args| {
                        // The calls park one at a time, so the counter is
                        // the call's own index; each answer carries that
                        // index as the event's data.
                        let index = body_calls.fetch_add(1, Ordering::SeqCst);
                        Ok(LaneOutcome {
                            value: LaneAnswer::Void,
                            delay_ms: 0,
                            event: Some(LaneEvent {
                                key: vec![
                                    0x5a, 0x5a, 0x5a, 0x5a, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00,
                                    0x00, 0x00, 0x00, 0x00, 0xa2, 0x70,
                                ],
                                data: index.to_string().into_bytes(),
                            }),
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"default {\
            state_entry() {\
                integer i;\
                for (i = 0; i < 65; i++) {\
                    llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                }\
                llSay(0, \"done\");\
            }\
            dataserver(key query_id, string data) {\
                llSay(0, \"ds \" + data);\
            }\
        }";
        let (sink, notes) = channel_sink();
        // The counter is process-global and every test in the binary shares it,
        // so the drop is read as a delta and not as an exact count: an exact 1
        // fails the moment a second test exercises the same bound.
        let drops_before = limit_hits("script.lane-events", "drop");
        thread
            .region_start(
                item(103),
                asset(103),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        // The published cap, not the constant under test: the same shape as the
        // stop probe pinning LANE_JOIN_WAIT to the 5,000 ms docs/LIMITS.md
        // publishes. A test that reads its own expectation from the constant
        // stays green at any cap the Rust constant and the C++ macro are moved
        // to together, and the shim's queue is the C++ macro, so only the
        // literal catches that drift end to end.
        assert_eq!(executor::LANE_EVENTS, 64);
        let mut expected = vec![say(0, b"done")];
        for index in 0..64 {
            expected.push(say(0, format!("ds {index}").as_bytes()));
        }
        let says = collect_says(&notes, expected.len());
        assert_eq!(
            says, expected,
            "the cap must keep the first 64 events, in answer order"
        );
        // The 65th event was dropped at its answer, never dispatched.
        assert_quiet(&notes);
        assert!(
            limit_hits("script.lane-events", "drop") > drops_before,
            "the dropped event must report on script.lane-events"
        );
        thread.stop().unwrap();
    }

    /// The lane event queue's retained bytes at their boundary (P4.21). The
    /// per-piece cap does not bound what the queue holds together: 64 queued
    /// events with two pieces each at [`executor::LANE_ANSWER_BYTES`] are
    /// 16 MiB for one session and about 1 GiB across the [`REGION_HELD`] held
    /// sessions. So the shim keeps a running total of every queued event's key
    /// and data lengths and drops the event that would carry it above
    /// [`executor::LANE_EVENT_BYTES`], reporting on `script.lane-event-bytes`
    /// with the total that event would have made.
    ///
    /// The bound is the pin's own worst case for its 64-event queue and not one
    /// script's memory, so the sizes here straddle it. Each event is a 16-byte
    /// key and 65,536 bytes of data, 65,552 together: 15 of them are 983,280
    /// and inside the 1,048,576 total, the 16th would carry it to 1,048,832 —
    /// 256 bytes over — and is dropped, and the 17th would make the same total
    /// again and is dropped with it. The count cap of 64 is nowhere near, so
    /// what bites is the byte bound and not the count bound. The mutation that
    /// drops the aggregate check delivers all seventeen and fails at
    /// `assert_quiet`, which sees the sixteenth and seventeenth says arrive
    /// after the sixteen this expects; the mutation that puts the old 131,072
    /// total back fails the next test at its 32nd say, and the one that removes
    /// the give-back fails the one after that, whose 17th say never arrives.
    #[test]
    fn the_lane_event_byte_cap_drops_the_event_that_crosses_it() {
        use crate::lane::{LaneAnswer, LaneEvent, LaneKind, LaneOutcome};
        // The query key's raw 16 bytes, as the pin's dataserver query id is
        // posted beside the answer (`LSLSystemAPI.cs` 19545).
        let key: Vec<u8> = vec![
            0x5a, 0x5a, 0x5a, 0x5a, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xa2, 0x70,
        ];
        // 65,536 bytes of data. The engine holds that much — a piece at the
        // whole 131,072 budget faults the session with `not enough memory`, as
        // the per-piece cap's own boundary test records — so one event is 65,552
        // and 15 of them are inside the total while the 16th is not.
        let data = vec![b'x'; 65_536];
        let mut thread = ScriptThread::start().unwrap();
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::Void,
                    body: Arc::new(move |_args| {
                        Ok(LaneOutcome {
                            value: LaneAnswer::Void,
                            delay_ms: 0,
                            event: Some(LaneEvent {
                                key: key.clone(),
                                data: data.clone(),
                            }),
                        })
                    }),
                },
            )
            .unwrap();
        // The handler says a counter and not the answer, so the says stay
        // inside the drive's 65,536 message-byte outbox (`script.start-says`)
        // while still naming every event that dispatched, in order.
        let source = b"integer gSeen;\
            default {\
            state_entry() {\
                integer i;\
                for (i = 0; i < 17; i++) {\
                    llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                }\
                llSay(0, \"done\");\
            }\
            dataserver(key query_id, string data) {\
                gSeen++;\
                llSay(0, \"ds \" + (string)gSeen);\
            }\
        }";
        let (sink, notes) = channel_sink();
        let drops_before = limit_hits("script.lane-event-bytes", "drop");
        thread
            .region_start(
                item(109),
                asset(109),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        // The published cap, not the constant under test, as the count cap's
        // probe does: only the literal catches the Rust constant and the C++
        // macro being moved together.
        assert_eq!(executor::LANE_EVENT_BYTES, 1_048_576);
        let mut expected = vec![say(0, b"done")];
        for index in 1..=15 {
            expected.push(say(0, format!("ds {index}").as_bytes()));
        }
        let says = collect_says(&notes, expected.len());
        assert_eq!(
            says, expected,
            "only the events inside the retained-byte total may dispatch"
        );
        // The 16th and 17th events were dropped at their answers, never
        // dispatched. The answers themselves landed, as the pin's full queue
        // leaves the call answered.
        assert_quiet(&notes);
        assert!(
            limit_hits("script.lane-event-bytes", "drop") > drops_before,
            "the dropped event must report on script.lane-event-bytes"
        );
        // The readout carries the aggregate that crossed the bound and not the
        // bound: 983280 bytes retained plus the 65552 the dropped event would
        // have added. A readout of `configured + 1`, as the count cap's is,
        // would say nowhere near the limit.
        assert_eq!(
            limit_observed("script.lane-event-bytes"),
            1_048_832,
            "the readout must carry the retained total the event would have made"
        );
        thread.stop().unwrap();
    }

    /// Every dataserver answer the pin delivers from one script's own key-value
    /// calls dispatches, at the pin's own maximum answer size (P4.21). The pin
    /// bounds its event queue by count alone — `MAX_EVENT_QUEUE_SIZE` 64,
    /// `Source/InWorldz.Phlox/VM/RuntimeState.cs` 23, 477-484 — and sizes a
    /// script's whole saved state for that queue beside its memory budget
    /// (`MaxCarriedStateBytes` `(MAX_EVENT_QUEUE_SIZE + 1) * MAX_MEMORY`,
    /// `Source/Phlox.ScriptEngine/PhloxEngine.cs` 1648-1653), so a total of one
    /// script's 131,072 bytes is below what the pin's queue holds and drops
    /// answers the pin delivers.
    ///
    /// The script makes [`executor::LANE_EVENTS`] calls, each answered with the
    /// pin's own key-value answer shape: `"1,"` on a value at the
    /// `MAX_EXPERIENCE_VALUE_BYTES` 4,095 maximum (`Source/Phlox.ScriptEngine/LSLSystemAPI.cs`
    /// 20571, 20596), so 4,097 bytes beside the 16-byte query key and 263,232
    /// for the whole queue. The handler says a counter and not the answer,
    /// because the drive's outbox stops at 65,536 message bytes
    /// (`script.start-says`) and 64 says of a 4,100-byte answer would truncate
    /// it and lose the very events this counts.
    ///
    /// 64 says arriving is the proof that nothing was dropped, because a dropped
    /// event never dispatches and so never says; the drop counter is not
    /// asserted here, being process-global and shared with the boundary test
    /// above, which reports on the same id. The sizes are proved by mutation,
    /// not by the test: putting the old 131,072 total back fails this at the
    /// 32nd event — 31 answer 127,503 bytes and the 32nd would make 131,616 —
    /// and an answer smaller than the pin's maximum would not. Order is the
    /// queue's own FIFO, and `the_lane_event_cap_drops_the_sixty_fifth_event`
    /// proves it with answers whose data names them.
    #[test]
    fn the_lane_event_byte_cap_keeps_every_answer_the_pin_delivers() {
        use crate::lane::{LaneAnswer, LaneEvent, LaneKind, LaneOutcome};
        // The query key's raw 16 bytes.
        let key: Vec<u8> = vec![
            0x5a, 0x5a, 0x5a, 0x5a, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xa2, 0x70,
        ];
        let mut thread = ScriptThread::start().unwrap();
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::Void,
                    body: Arc::new(move |_args| {
                        // The pin's answer: "1," on the stored value
                        // (`LSLSystemAPI.cs` 20596), the value at the 4,095-byte
                        // maximum the store allows (:20571).
                        let mut data = Vec::with_capacity(2 + 4_095);
                        data.extend_from_slice(b"1,");
                        data.extend(std::iter::repeat_n(b'x', 4_095));
                        Ok(LaneOutcome {
                            value: LaneAnswer::Void,
                            delay_ms: 0,
                            event: Some(LaneEvent {
                                key: key.clone(),
                                data,
                            }),
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"integer gSeen;\
            default {\
            state_entry() {\
                integer i;\
                for (i = 0; i < 64; i++) {\
                    llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                }\
                llSay(0, \"done\");\
            }\
            dataserver(key query_id, string data) {\
                gSeen++;\
                llSay(0, \"ds \" + (string)gSeen);\
            }\
        }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item(113),
                asset(113),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        // The published cap, not the constant under test, as the other two
        // byte-bound tests do: only the literal catches the Rust constant and
        // the C++ macro being moved together.
        assert_eq!(executor::LANE_EVENT_BYTES, 1_048_576);
        let mut expected = vec![say(0, b"done")];
        for index in 1..=64 {
            expected.push(say(0, format!("ds {index}").as_bytes()));
        }
        let says = collect_says(&notes, expected.len());
        assert_eq!(
            says, expected,
            "every one of the pin's 64 answers must dispatch, in answer order"
        );
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// The retained-byte total goes back down when an event dispatches, so the
    /// bound is on what the queue holds at once and not on what the session
    /// ever saw (P4.21). Without that, one session that filled its total would
    /// keep every later event dropped for the rest of its life, which is not
    /// the pin's queue and not a bound anyone would publish.
    ///
    /// The script fills the total to just under the bound with 15 events of
    /// 65,552 bytes (983,280 of the 1,048,576), and the first one's dataserver
    /// handler makes a sixteenth lane call whose answer posts another 65,552-byte
    /// event while the other 14 are still queued. That sixteenth fits only
    /// because the first was given back when its handler parked on the call: the
    /// 14 still queued are 917,728 and the new event makes 983,280, inside the
    /// bound, while with the first event's bytes still standing the total would
    /// be 1,048,832 and the event dropped, so the seventeenth say never arrives.
    #[test]
    fn a_dispatched_lane_event_gives_its_bytes_back() {
        use crate::lane::{LaneAnswer, LaneEvent, LaneKind, LaneOutcome};
        // The two keys' raw 16 bytes: a270 and b270.
        let key_a: Vec<u8> = vec![
            0x5a, 0x5a, 0x5a, 0x5a, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xa2, 0x70,
        ];
        let key_b: Vec<u8> = vec![
            0x5a, 0x5a, 0x5a, 0x5a, 0x00, 0x00, 0x40, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xb2, 0x70,
        ];
        let data = vec![b'x'; 65_536];
        let mut thread = ScriptThread::start().unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let body_calls = Arc::clone(&calls);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::Void,
                    body: Arc::new(move |_args| {
                        // The calls park one at a time, so the counter is the
                        // call's own index: the 15 the start makes are 0..14 and
                        // the handler's own call is 15.
                        let key =
                            if body_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 15 {
                                key_a.clone()
                            } else {
                                key_b.clone()
                            };
                        Ok(LaneOutcome {
                            value: LaneAnswer::Void,
                            delay_ms: 0,
                            event: Some(LaneEvent {
                                key,
                                data: data.clone(),
                            }),
                        })
                    }),
                },
            )
            .unwrap();
        let source = b"integer gSeen;\
            default {\
            state_entry() {\
                integer i;\
                for (i = 0; i < 15; i++) {\
                    llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                }\
                llSay(0, \"done\");\
            }\
            dataserver(key query_id, string data) {\
                gSeen++;\
                llSay(0, \"ds \" + (string)gSeen);\
                if (gSeen == 1) { llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000b270\"); }\
            }\
        }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item(110),
                asset(110),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        let mut expected = vec![say(0, b"done")];
        for index in 1..=16 {
            expected.push(say(0, format!("ds {index}").as_bytes()));
        }
        let says = collect_says(&notes, expected.len());
        assert_eq!(
            says, expected,
            "the event posted after the first dispatched must fit the freed bytes"
        );
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// The shipped default path (P4.21): `script_main` builds the lane with no
    /// registrations, and `populate_start` installs `llReadKeyValue` and
    /// `llRequestUsername` for every region script, so a production script
    /// calling either one before the service wiring lands parks and then
    /// faults with the lane's own message. Every other lane test registers a
    /// body first, so nothing drove that path. The session closes and no say
    /// reaches the sink: the handler is not resumed, it is closed with, so the
    /// `llSay` after the call never runs.
    #[test]
    fn a_lane_call_with_no_registered_body_faults_the_session() {
        for (id, function, key) in [
            (
                111u128,
                "llReadKeyValue",
                "5a5a5a5a-0000-4000-8000-00000000a270",
            ),
            (
                112,
                "llRequestUsername",
                "5a5a5a5a-0000-4000-8000-00000000a270",
            ),
        ] {
            let mut thread = ScriptThread::start().unwrap();
            let source = format!(
                "default {{ state_entry() {{ {function}(\"{key}\"); llSay(0, \"never\"); }} }}"
            );
            let (sink, notes) = channel_sink();
            let error = thread
                .region_start(
                    item(id),
                    asset(id),
                    source.as_bytes(),
                    executor::CHANGED_REGION_START,
                    true,
                    sink,
                    test_routing(),
                )
                .expect_err("a call with no registered body must fault the session");
            match &error {
                ScheduleError::Engine(message) => assert!(
                    message.contains(&format!("no service body is registered for {function}")),
                    "the fault must be the lane's own, got {message:?}"
                ),
                other => panic!("the session must close with the lane's fault, got {other:?}"),
            }
            // The one note the sink got is that fault: no say reached it, so
            // the handler was closed with and not resumed.
            match notes.recv_timeout(NOTE_WAIT) {
                Ok(RegionNote::Fault(message)) => assert!(
                    message.contains(&format!("no service body is registered for {function}")),
                    "the sink's note must be the lane's own fault, got {message:?}"
                ),
                Ok(other) => panic!("no say may reach the sink, got {other:?}"),
                Err(error) => panic!("the session must close with a fault note: {error}"),
            }
            assert_quiet(&notes);
            // The session is gone, not held with a call nothing will answer.
            assert!(
                thread.region_state(item(id)).unwrap().is_none(),
                "a faulted lane call must leave nothing held"
            );
            thread.stop().unwrap();
        }
    }

    /// A deadline sweep must not crowd the command channel (P4.21). The lane's
    /// wake travels the channel the callers' reserved
    /// commands do and occupies no `script.command-queue` slot, so a sweep that
    /// answers every expired call at once used to put one uncounted wake ahead
    /// of the next callers, and a region start behind them was refused on
    /// `script.command-queue` with no bound reached.
    ///
    /// The arithmetic the test turns on is [`REGION_HELD`] against the places
    /// the channel holds: a script parks in one call at a time, so 64 held
    /// sessions are 64 outstanding calls and one sweep answers all of them. The
    /// channel is [`JOB_SLOTS`] places plus its one wake slot, 66, and an
    /// uncoalesced sweep queues one wake per answered call — 64 of them — so 64
    /// wakes plus the three reserved commands below are 67 and the last command
    /// is refused. That is the state this test must not be able to pass in, and
    /// it is why there are three senders and not two: with two, 64 wakes plus 2
    /// commands fill the 66 places exactly and the test stays green with the
    /// coalescing and the sweep's rouse both reverted.
    ///
    /// It drives the real path. 64 sessions park in a service call whose body
    /// holds it, the injected clock passes the deadline, and a sweep answers
    /// every one of them — the thread's own loop pass may run it before the
    /// test's step command is taken, which is the shape that used to hang. Each
    /// resumed script says one message and the sink is a one-place channel the
    /// test does not read yet, so the script thread stops inside the drive with
    /// the wakes still queued — the state the first caller meets. The step and
    /// three reserved commands go in at once under one budget, and all four
    /// must come back.
    #[test]
    fn a_deadline_sweep_does_not_crowd_out_a_reserved_command() {
        use crate::lane::{LaneAnswer, LaneClock, LaneKind, LaneOutcome, LaneRegistration};
        use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

        // The held-session bound is the most calls one sweep can answer, and it
        // is exactly one short of the channel's capacity: the sweep's wakes
        // fill every place but one. The assert is the canary for that, so a
        // moved bound fails here rather than quietly voiding the test.
        assert_eq!(
            REGION_HELD,
            JOB_SLOTS - 1,
            "the held-session bound is what one sweep can answer at once, and \
             it is one short of the channel's places"
        );
        let held = REGION_HELD;
        let cell = Arc::new(AtomicU64::new(0));
        let mut thread = ScriptThread::start_with_lane_clock(LaneClock::Injected {
            cell: Arc::clone(&cell),
        })
        .expect("the script thread starts");
        // Every body holds its call, so all 64 are outstanding and unfinished
        // when the sweep runs. A failed assert below unwinds while the bodies
        // still spin, and `ScriptThread`'s drop joins the lane workers, so the
        // guard releases them first: declared after `thread`, it drops before
        // it, as the park test's guard does.
        let released = Arc::new(AtomicBool::new(false));
        struct ReleaseOnDrop(Arc<AtomicBool>);
        impl Drop for ReleaseOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let _release_guard = ReleaseOnDrop(Arc::clone(&released));
        let gate = Arc::clone(&released);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_args| {
                        while !gate.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(Vec::new()),
                            delay_ms: 0,
                            event: None,
                        })
                    }),
                },
            )
            .expect("the body registers");
        // A one-place sink. A drive with nothing to say hands over nothing, so
        // the 64 starts that park before their `llSay` reach no sink; the 64
        // resumes do, and the second one stops the script thread inside the
        // drive with the wakes still queued.
        let (note_tx, note_rx) = mpsc::sync_channel::<RegionNote>(1);
        // Held in a slot so the drain below can take the receiver out and drop
        // it: dropping the only receiver is what disconnects the channel and lets
        // a script thread parked in the one-place send return from it, which is
        // the only way out of the deadlock the drain's budget reports.
        let mut note_rx = Some(note_rx);
        let source = b"default {\
            state_entry() {\
                llReadKeyValue(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                llSay(0, \"back\");\
            }\
        }";
        for index in 0..held {
            let note_tx = note_tx.clone();
            let sink: RegionSink = Box::new(move |note| {
                let _ = note_tx.send(note);
            });
            let id = 400 + u128::try_from(index).expect("the test index fits a u128");
            thread
                .region_start(
                    item(id),
                    asset(id),
                    source,
                    executor::CHANGED_REGION_START,
                    true,
                    sink,
                    test_routing(),
                )
                .expect("the parked start opens");
        }
        // The deadline the lane publishes and the recording matches: 35 s
        // (`ServiceCallTimeoutMs` 199), as a literal so a constant moved on both
        // sides at once does not move the test with it.
        cell.store(35_000, Ordering::SeqCst);
        // The step and the three stats commands go in under one budget, and
        // the step is not unconditional. The thread's loop pass reads the
        // injected clock every pass - the pin's `WorkLoop` steps the deadlines
        // every pass (`PhloxMasterScheduler.cs` `WorkLoop`). A thread already
        // parked in its wait is woken by the step command itself, and the
        // command arm sweeps before it drives, which is safe; the hang needs
        // the thread caught mid-pass: preempted after the 64th start's reply
        // and before its next loop-top clock read, a store landing in that gap
        // lets the loop-top sweep run first - the resumes drive, the thread
        // stops inside a resume drive's note send, and every queued command
        // waits behind that send. A wait outside the budget then never reports:
        // the receiver is never dropped, the thread never returns, and CI times
        // out instead of failing - the hang every run carried after the sweep
        // test landed, and the loaded-runner shape of the thirteen-minute stall
        // the round's own record first charged to the machine. The drain is
        // what carries the resumes through; the budget reports instead of
        // hanging if a command does not come back, and drops the receiver first
        // so the scope cannot hang on the very deadlock it is reporting.
        let (drained, wanted, accepted, step, answered_count) = std::thread::scope(|scope| {
            let mut senders = Vec::new();
            // A shared reference, so each `move` closure below takes its own copy
            // of the borrow rather than moving the thread into the first one.
            let held = &thread;
            let answered = Arc::new(AtomicUsize::new(0));
            let (step_tx, step_rx) = mpsc::channel();
            let step_answered = Arc::clone(&answered);
            let step_thread = scope.spawn(move || {
                let result = held.lane_step();
                step_answered.fetch_add(1, Ordering::SeqCst);
                let _ = step_tx.send(result);
            });
            for _ in 0..3 {
                let answered = Arc::clone(&answered);
                senders.push(scope.spawn(move || {
                    let ok = held.lane_stats().is_ok();
                    answered.fetch_add(1, Ordering::SeqCst);
                    ok
                }));
            }
            // The step plus the three reserved commands: four waits the budget
            // carries. A command comes back with its answer only once the
            // script thread has finished the drive and reached its command
            // queue - a refused submit returns at once - so a command still
            // running is the signal that notes are still to come.
            let wanted = senders.len() + 1;
            std::thread::sleep(Duration::from_millis(200));
            let rx = note_rx.take().expect("the scope holds the note receiver");
            // Let the drive finish, so an accepted command can be answered. This
            // is the drain the test has always used - receive until the channel
            // goes quiet - and in the normal case it is the whole of the wait:
            // the commands are through by then and the loop below does not run.
            let mut drained = 0usize;
            while rx.recv_timeout(Duration::from_millis(50)).is_ok() {
                drained += 1;
            }
            // The quiet gap is also the hole, so carry on while any command is
            // still waiting, under a budget that reports instead of hanging.
            let budget = Duration::from_secs(30);
            let start = Instant::now();
            while start.elapsed() < budget && answered.load(Ordering::SeqCst) != wanted {
                if rx.recv_timeout(Duration::from_millis(20)).is_ok() {
                    drained += 1;
                }
            }
            let stalled = answered.load(Ordering::SeqCst) != wanted;
            if stalled {
                // Dropping the only receiver disconnects the channel and the
                // sink already ignores a failed send, so a parked thread returns
                // from it and reaches the queued commands rather than holding
                // the scope open on the deadlock this is reporting.
                drop(rx);
            }
            step_thread.join().expect("the step thread panicked");
            let accepted = senders
                .into_iter()
                .map(|sender| sender.join().expect("the sender thread panicked"))
                .collect::<Vec<bool>>();
            let step = step_rx
                .recv()
                .expect("the step thread handed its result over");
            let answered_count = answered.load(Ordering::SeqCst);
            (drained, wanted, accepted, step, answered_count)
        });
        if answered_count != wanted {
            panic!(
                "only {} of the {} reserved commands were answered after {} drained \
                 notes and the 30 s budget: the script thread never reached its \
                 command queue",
                answered_count, wanted, drained
            );
        }
        let swept = step.expect("the lane steps");
        assert_eq!(swept.service_timeout_ms, 35_000);
        assert_eq!(
            swept.sweep_posts,
            u64::try_from(held).expect("the held count fits a u64"),
            "the sweep did not answer every expired call"
        );
        assert_eq!(swept.outstanding, 0, "the sweep left calls outstanding");
        assert_eq!(
            accepted,
            vec![true, true, true],
            "a reserved command was refused behind the sweep's wakes"
        );
        released.store(true, Ordering::SeqCst);
        thread.stop().expect("the thread stops");
    }

    #[test]
    fn a_region_start_never_runs_on_rez() {
        let mut thread = ScriptThread::start().unwrap();
        let start = thread
            .region_start(
                item(3),
                asset(3),
                REGION_START_WITH_REZ,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.ran_state_entry);
        assert!(start.ran_changed);
        assert_eq!(start.says.len(), 2);
        assert!(start.says.iter().all(|say| say.message != b"rez"));
        thread.stop().unwrap();
    }

    #[test]
    fn a_paused_region_start_runs_nothing_and_keeps_its_events() {
        let mut thread = ScriptThread::start().unwrap();
        let start = thread
            .region_start(
                item(4),
                asset(4),
                REGION_START_BOTH,
                executor::CHANGED_REGION_START,
                false,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.queued_state_entry);
        assert!(start.queued_changed);
        assert!(!start.ran_state_entry);
        assert!(!start.ran_changed);
        assert!(start.says.is_empty());
        // The paused instance stays held with its queued events, so a
        // later start has the session to resume.
        assert!(thread.region_state(item(4)).unwrap().is_some());
        thread.stop().unwrap();
    }

    /// A region start whose compile refuses a script the region routes to
    /// YEngine is the refusal (D125, Q294): the header route and the saved
    /// choice in the item's flags each answer `ScheduleError::Refused` naming
    /// the part, the item and the reason on one line, and nothing is held.
    /// The same refusal on a Phlox route, and a run failure after the
    /// compile on a YEngine route, stay ordinary errors.
    #[test]
    fn a_yengine_routed_compile_refusal_is_refused_on_the_region_start() {
        let mut thread = ScriptThread::start().unwrap();
        let part = Uuid::from_u128(0x2940);
        let routing = |flags: u32| StartRouting {
            object: part,
            flags,
            layout: crate::routing::EngineLayout::from_region("InWorldz.Phlox", true, true),
        };
        let headed = b"//YEngine:\nyoption arrays\ninteger x = 1;\ndefault { state_entry() { } }\n";
        let plain = b"yoption arrays\ninteger x = 1;\ndefault { state_entry() { } }\n";
        // `ScriptEngineChoices` code 1, YEngine, saved in bits 25 to 27.
        for (id, source, flags) in [(40u128, &headed[..], 0u32), (41, &plain[..], 1 << 25)] {
            let error = thread
                .region_start(
                    item(id),
                    asset(id),
                    source,
                    executor::CHANGED_REGION_START,
                    true,
                    none(),
                    routing(flags),
                )
                .unwrap_err();
            let ScheduleError::Refused(refusal) = error else {
                panic!("item {id}: expected the refusal, got {error:?}");
            };
            assert_eq!(refusal.route, crate::routing::YENGINE_ONLY_ROUTE);
            assert!(
                refusal.message.contains(&format!("object={part}")),
                "{}",
                refusal.message
            );
            assert!(
                refusal.message.contains(&format!("item={}", item(id))),
                "{}",
                refusal.message
            );
            assert!(refusal.message.contains("reason="), "{}", refusal.message);
            assert!(
                !refusal.message.chars().any(char::is_control),
                "{}",
                refusal.message
            );
            assert!(thread.region_state(item(id)).unwrap().is_none());
        }
        // No header and no saved choice: the Phlox default takes it.
        let phlox = thread
            .region_start(
                item(42),
                asset(42),
                plain,
                executor::CHANGED_REGION_START,
                true,
                none(),
                routing(0),
            )
            .unwrap_err();
        assert!(matches!(phlox, ScheduleError::Engine(_)), "{phlox:?}");
        // A YEngine route whose source compiles and then faults in its first
        // drive: a run failure, not a compile refusal.
        let fault = thread
            .region_start(
                item(43),
                asset(43),
                b"//YEngine:\nrecurse() { recurse(); } default { state_entry() { recurse(); } }",
                executor::CHANGED_REGION_START,
                true,
                none(),
                routing(0),
            )
            .unwrap_err();
        assert!(matches!(fault, ScheduleError::Engine(_)), "{fault:?}");
        thread.stop().unwrap();
    }

    #[test]
    fn a_region_start_refuses_a_source_the_engine_refuses() {
        let mut thread = ScriptThread::start().unwrap();
        let error = thread
            .region_start(
                item(5),
                asset(5),
                b"this is not LSL",
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap_err();
        assert!(matches!(error, ScheduleError::Engine(_)), "{error}");
        // The refused start left nothing held: the session closed with the
        // refusal.
        assert!(thread.region_state(item(5)).unwrap().is_none());
        let paused = thread
            .region_start(
                item(6),
                asset(6),
                b"this is not LSL",
                executor::CHANGED_REGION_START,
                false,
                none(),
                test_routing(),
            )
            .unwrap_err();
        assert!(matches!(paused, ScheduleError::Engine(_)), "{paused}");
        assert!(thread.region_state(item(6)).unwrap().is_none());
        thread.stop().unwrap();
    }

    #[test]
    fn an_oversize_region_start_is_refused_before_it_is_queued() {
        let mut thread = ScriptThread::start().unwrap();
        let source = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = thread
            .region_start(
                item(7),
                asset(7),
                &source,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap_err();
        assert!(matches!(error, ScheduleError::Chunk));
        thread.stop().unwrap();
    }

    /// The listen-post caps refuse before the copy: the name and the message
    /// are the chat caps the limits table records (`script.chat-name`,
    /// `script.chat-bytes`), reported on the `listen-post` route, and an
    /// over-long one is refused before the command is queued. The engine
    /// boundary refuses the same caps.
    #[test]
    fn an_oversize_listen_post_is_refused_before_it_is_queued() {
        let mut thread = ScriptThread::start().unwrap();
        let long_name = vec![b'a'; POST_NAME_BYTES + 1];
        let error = thread
            .post_listen(item(240), 7, &long_name, [0x74; 16], b"hi")
            .unwrap_err();
        assert!(
            matches!(&error, ScheduleError::Engine(text)
                if text.contains("name exceeds the cap")),
            "the over-long name was not refused by the name cap: {error}"
        );
        let long_message = vec![b'b'; POST_MESSAGE_BYTES + 1];
        let error = thread
            .post_listen(item(240), 7, b"tester", [0x74; 16], &long_message)
            .unwrap_err();
        assert!(
            matches!(&error, ScheduleError::Engine(text)
                if text.contains("message exceeds the cap")),
            "the over-long message was not refused by the message cap: {error}"
        );
        thread.stop().unwrap();
    }

    /// A posted event the current state has no handler for is dropped, not
    /// run, and the queue moves on the outcome (P4.6): the pin's delivery
    /// drops an event `FindEventHandler` finds no handler for
    /// (`PhloxExecutionScheduler.cs` 1811). The recording's script carries
    /// both handlers, so this is the outcome the recording cannot reach —
    /// the session keeps its place, the queue empties, nothing is said and
    /// no event ran (P4.6's self-review).
    #[test]
    fn a_posted_event_without_a_handler_is_dropped() {
        let mut thread = ScriptThread::start().unwrap();
        // The state has no listen handler: nothing answers the posted event.
        let source = b"default { state_entry() { llSay(0, \"entered\"); } }";
        let (sink, notes) = channel_sink();
        let start = thread
            .region_start(
                item(244),
                asset(244),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        assert!(start.finished);
        assert_eq!(collect_says(&notes, 1), vec![say(0, b"entered")]);
        // The start's own trace may ride in between; the channel holds
        // nothing else once the start settles.
        while let Ok(note) = notes.try_recv() {
            assert!(
                matches!(note, RegionNote::Ran(_)),
                "the start handed over {note:?}"
            );
        }
        // The posted event joins the queue and makes the session runnable;
        // the scheduler drives it before the next command, so the read-back
        // below is the post-drop state.
        thread
            .post_listen(item(244), 7, b"tester", [0x74; 16], b"hello")
            .unwrap();
        let state = thread
            .session_state(item(244))
            .unwrap()
            .expect("the session is held");
        assert!(
            state.queue.is_empty(),
            "the dropped event stayed in the posted queue"
        );
        assert_eq!(state.runstate, RunState::Waiting);
        if let Ok(note) = notes.try_recv() {
            panic!("the dropped event handed a note over: {note:?}");
        }
        thread.stop().unwrap();
    }

    /// The started instance stays held by item id after its start
    /// finishes, as the pin keeps the interpreter in `m_AllScripts`
    /// (PhloxExecutionScheduler.cs:372). A second fresh start of the same
    /// item is refused: the pin registers one interpreter per item id.
    #[test]
    fn a_region_start_keeps_the_instance_by_item_id() {
        let mut thread = ScriptThread::start().unwrap();
        thread
            .region_start(
                item(8),
                asset(8),
                REGION_START_ENTRY_ONLY,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        let kept = thread.region_state(item(8)).unwrap();
        assert!(kept.is_some(), "the started script stays held");
        assert!(kept.unwrap().finished);
        let again = thread.region_start(
            item(8),
            asset(8),
            REGION_START_ENTRY_ONLY,
            executor::CHANGED_REGION_START,
            true,
            none(),
            test_routing(),
        );
        assert!(matches!(again, Err(ScheduleError::Engine(_))), "{again:?}");
        // The held session survived the refused second start.
        assert!(thread.region_state(item(8)).unwrap().is_some());
        thread.stop().unwrap();
    }

    /// A state change in `state_entry` drops the posted `changed` and runs
    /// the new state's `state_entry`, as the pin's `OnStateChange` does
    /// (PhloxExecutionScheduler.cs:3082-3113: drop the pending events,
    /// post the new state's entry). The engine's `nextState()` resets the
    /// pending events to the new state's `state_entry` alone
    /// (slua Script.cpp nextState).
    #[test]
    fn a_state_change_drops_the_posted_changed_and_runs_the_new_state() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { llSay(0, \"first\"); state second; }\
            changed(integer change) { llSay(1, (string)change); }\
        }\
        state second {\
            state_entry() { llSay(0, \"second-entry\"); }\
            changed(integer change) { llSay(1, (string)change); }\
        }";
        let start = thread
            .region_start(
                item(9),
                asset(9),
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.ran_state_entry);
        assert!(
            !start.ran_changed,
            "the state change dropped the posted changed"
        );
        assert_eq!(
            start.says,
            vec![
                HostSay {
                    channel: 0,
                    message: b"first".to_vec(),
                },
                HostSay {
                    channel: 0,
                    message: b"second-entry".to_vec(),
                },
            ],
            "the new state's entry ran and the changed never did"
        );
        assert!(start.finished);
        thread.stop().unwrap();
    }

    /// A sleep the start leaves parks the session on the thread's own sleep
    /// heap instead of resuming it, as the pin schedules sleeping scripts
    /// (PhloxExecutionScheduler.cs:1564 CheckSleepingScripts). The thread's
    /// scheduler loop drives the parked session to its end with no further
    /// call, and every say reaches the sink once.
    #[test]
    fn a_sleep_parks_the_start_and_the_scheduler_drives_it() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { llSay(0, \"a\"); llSleep(0.01); llSay(0, \"b\"); }\
        }";
        let (sink, notes) = channel_sink();
        let start = thread
            .region_start(
                item(10),
                asset(10),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        assert_eq!(start.says, vec![say(0, b"a")]);
        assert!(!start.finished, "the sleep parks the start");
        assert!(
            start.sleep > 0.009 && start.sleep <= 0.011,
            "{}",
            start.sleep
        );
        assert_eq!(collect_says(&notes, 2), vec![say(0, b"a"), say(0, b"b")]);
        let driven = wait_finished(&thread, item(10));
        assert_eq!(driven.sleep, 0.0);
        assert_eq!(driven.says, vec![say(0, b"b")], "the resumed drive's says");
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// A `changed` handler that sleeps runs once: the resume finishes the
    /// handler the posted `changed` started and consumes that post, so the
    /// pin's order (`entry`, `a`, `b`) is the whole of it.
    #[test]
    fn a_sleeping_changed_handler_runs_once() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { llSay(0, \"entry\"); }\
            changed(integer change) { llSay(0, \"a\"); llSleep(0.01); llSay(0, \"b\"); }\
        }";
        let (sink, notes) = channel_sink();
        let start = thread
            .region_start(
                item(13),
                asset(13),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        assert!(start.ran_state_entry);
        assert!(!start.ran_changed, "the changed handler is asleep");
        assert_eq!(
            collect_says(&notes, 3),
            vec![say(0, b"entry"), say(0, b"a"), say(0, b"b")]
        );
        let driven = wait_finished(&thread, item(13));
        assert!(driven.ran_changed);
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// A start whose first drive ends at the slice cap, with no sleep, goes
    /// on the thread's own run queue and the scheduler loop drives it to its
    /// end with no further call.
    #[test]
    fn a_long_start_is_driven_to_its_end_by_the_scheduler() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { integer i; integer n; for (i = 0; i < 10000000; i++) { n += i; } llSay(0, \"done\"); }\
            changed(integer change) { llSay(1, (string)change); }\
        }";
        let (sink, notes) = channel_sink();
        let start = thread
            .region_start(
                item(14),
                asset(14),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        // The slice cap stopped the first drive. A loaded host can also make
        // a window overrun three times its quanta, and the engine then adds
        // a punishment sleep (slua Script.cpp tryYield); either way the
        // start is not finished and the scheduler loop must finish it.
        assert!(!start.finished, "the first drive did not finish the start");
        assert!(start.says.is_empty());
        assert_eq!(
            collect_says(&notes, 2),
            vec![say(0, b"done"), say(1, b"1024")]
        );
        let driven = wait_finished(&thread, item(14));
        assert!(driven.ran_state_entry);
        assert!(driven.ran_changed);
        assert_quiet(&notes);
        // A drive that stopped at the slice cap left the delay readout.
        assert!(
            ferroan_diag::metrics().contains("script.region-start-slices"),
            "the slice cap left no readout"
        );
        thread.stop().unwrap();
    }

    /// The frozen reading the capped-drain test holds. Nonzero, as the
    /// recording's harness freezes at its own t0.
    const PUMP_T0: u64 = 5_000;

    /// A start that never runs to its end keeps the frozen drain runnable, so
    /// the drain stops at [`REGION_PUMP_PASSES`] and reports the cap instead of
    /// spinning the script thread inside one command; the session stays held
    /// and unfinished, and the thread's own passes go on driving it.
    ///
    /// The script's start never finishes: every state's `state_entry` asks for
    /// another state, so a state change is still pending when each drive's
    /// slices run out and the session goes back on the run queue. An endless
    /// loop holds the session the same way, but it burns the whole 8 × 2.5 ms
    /// slice budget on each of the 256 passes — about five seconds of the
    /// script thread per run — and a window that overruns three times its
    /// quanta earns the engine's punishment sleep (slua `Script.cpp`
    /// `tryYield`), which parks the session and ends the drain short of the
    /// bound.
    #[test]
    fn a_frozen_drain_stops_at_the_pass_cap() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { state ping; }\
        }\
        state ping {\
            state_entry() { state pong; }\
        }\
        state pong {\
            state_entry() { state ping; }\
        }";
        let (sink, notes) = channel_sink();
        thread.set_region_clock(Some(PUMP_T0)).unwrap();
        let start = thread
            .region_start(
                item(241),
                asset(241),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        assert!(
            !start.finished,
            "the first drive finished a start that never ends"
        );
        let report = thread.set_region_clock(Some(PUMP_T0)).unwrap();
        assert!(
            report.capped,
            "the drain stopped after {} passes with the session still runnable",
            report.passes
        );
        assert_eq!(
            report.passes, REGION_PUMP_PASSES,
            "the drain did not stop at the bound"
        );
        // The bound's readout: a capped drain always leaves one.
        assert!(
            ferroan_diag::metrics().contains("script.region-pump-passes"),
            "the capped drain left no readout"
        );
        // Nothing was lost by stopping: the session is still held — a fault
        // or a kill would have taken it out of the map — and its start is
        // still unfinished, so the thread's own passes carry on with it.
        let state = thread
            .region_state(item(241))
            .unwrap()
            .expect("the session is held");
        assert!(!state.finished, "the capped drain finished the start");
        thread.stop().unwrap();
        assert_quiet(&notes);
    }

    /// A pass is not a unit of work: it drives every runnable session once,
    /// so the pass bound alone scales with the sessions the drain faces — at
    /// [`REGION_HELD`] busy ones, 256 passes are 16,384 drives, minutes of
    /// the script thread inside one `set_region_clock` command with
    /// `region_start`, `post_listen`, `derez` and `stop` queued behind it.
    /// [`REGION_PUMP_DRIVES`] is the work half of the bound, and this pins
    /// its boundary: four never-ending sessions reach it at about a quarter of
    /// the pass cap, so the drain that stopped is the one bounded by work and
    /// the readout names it.
    ///
    /// Every session staying runnable is what made the pass count exact, and
    /// the count is no longer asserted. Each drive of each leaves its start
    /// unfinished, so each goes back on the run queue and a pass runs four
    /// drives; but a session the engine parked (a window that overran three
    /// times its quanta, slua `Script.cpp` `tryYield`) leaves the run queue
    /// partway and makes the passes uneven, which has been observed once — 137
    /// passes against 128 expected, 4 × 101 + 3 × 36 = 512 drives, one session
    /// short for 36 of them. The script's windows are open for microseconds, as
    /// in the pass-cap test above, so this is rare rather than impossible, and
    /// rare is enough to turn a required check into a load-sensitive one. What
    /// the assertion below holds to is the half the engine cannot take away: no
    /// pass drives more sessions than there are. The exact count is recorded
    /// here rather than asserted, and the two bounds that stopped the drain are
    /// the ones asserted.
    #[test]
    fn a_frozen_drain_stops_at_the_drive_cap() {
        const SESSIONS: u128 = 4;
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { state ping; }\
        }\
        state ping {\
            state_entry() { state pong; }\
        }\
        state pong {\
            state_entry() { state ping; }\
        }";
        let (tx, notes) = mpsc::channel::<RegionNote>();
        thread.set_region_clock(Some(PUMP_T0)).unwrap();
        for id in 0..SESSIONS {
            let sender = tx.clone();
            let sink: RegionSink = Box::new(move |note| {
                let _ = sender.send(note);
            });
            let start = thread
                .region_start(
                    item(250 + id),
                    asset(250 + id),
                    source,
                    executor::CHANGED_REGION_START,
                    true,
                    sink,
                    test_routing(),
                )
                .unwrap();
            assert!(
                !start.finished,
                "the first drive finished a start that never ends"
            );
        }
        let report = thread.set_region_clock(Some(PUMP_T0)).unwrap();
        assert!(
            report.capped,
            "the drain ran {} passes and {} drives with sessions still runnable",
            report.passes, report.drives
        );
        assert_eq!(
            report.drives, REGION_PUMP_DRIVES,
            "the drain did not stop at the work bound"
        );
        // Bounded, not pinned: a pass drives every *runnable* session once, so
        // no pass can drive more than `SESSIONS` of them and `drives` cannot
        // exceed `passes * SESSIONS`. The equality this replaces also assumed
        // the converse — that every pass drives all four — and the engine can
        // take that away by parking a session, which is why the doc above names
        // the observed 137. The average the two bounds beside it leave is still
        // four drives per pass while the sessions stay runnable, and no fewer
        // than two across the whole cap, since 512 drives inside a 256-pass cap
        // cannot be fewer.
        let budget = report.passes.saturating_mul(SESSIONS as u64);
        assert!(
            report.drives <= budget,
            "the drain ran {} passes for {} drives, over the budget of {} at {} \
             sessions per pass",
            report.passes,
            report.drives,
            budget,
            SESSIONS
        );
        assert!(
            report.passes < REGION_PUMP_PASSES,
            "the pass bound stopped this drain, not the work bound"
        );
        // The bound's readout: a capped drain always leaves one.
        assert!(
            ferroan_diag::metrics().contains("script.region-pump-drives"),
            "the capped drain left no readout"
        );
        // Nothing was lost by stopping: every session is still held, and a
        // fault or a kill would have taken it out of the map.
        for id in 0..SESSIONS {
            let state = thread
                .region_state(item(250 + id))
                .unwrap()
                .expect("the session is held");
            assert!(!state.finished, "the capped drain finished a start");
        }
        thread.stop().unwrap();
        assert_quiet(&notes);
    }

    /// The most common timer script: `state_entry` arms the timer, and the
    /// pin arms it inside the call — `llSetTimerEvent` reaches `SetTimer`
    /// on every invocation (`LSLSystemAPI.cs` 2802-2819,
    /// `PhloxExecutionScheduler.cs` 1231-1256). The region start applies
    /// the first drive's request itself: the next drive's `begin_drive`
    /// clears the recorded request in the shim, so a start that lost it
    /// would never tick (P4.6's review fix).
    #[test]
    fn a_timer_armed_in_state_entry_fires() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { llSetTimerEvent(1.0); }\
            timer() { llSay(0, \"tick\"); }\
        }";
        let (sink, notes) = channel_sink();
        let t0 = 5_000u64;
        thread.set_region_clock(Some(t0)).unwrap();
        let start = thread
            .region_start(
                item(242),
                asset(242),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        assert!(start.ran_state_entry);
        assert_eq!(start.timer_request, Some(1.0));
        assert!(start.finished);
        // The start armed the timer at its own clock reading: the applied
        // interval, the handle, the armed-at reading and the heap's wake.
        let state = thread
            .session_state(item(242))
            .unwrap()
            .expect("the session is held");
        assert_eq!(state.interval_ms, 1000);
        assert_eq!(state.handles, 1);
        assert_eq!(state.armed_at, Some(t0));
        assert_eq!(state.wake, Some(t0 + 1000));
        // The fire: the frozen clock past the wake delivers the timer
        // event, the handler says, and the delivery re-arms at its reading.
        thread.set_region_clock(Some(t0 + 1000)).unwrap();
        assert_eq!(collect_says(&notes, 1), vec![say(0, b"tick")]);
        let state = thread
            .session_state(item(242))
            .unwrap()
            .expect("the session is held");
        assert_eq!(state.handles, 1);
        assert_eq!(state.armed_at, Some(t0 + 1000));
        assert_eq!(state.wake, Some(t0 + 2000));
        // The re-armed timer ticks again at its next wake: the fire
        // consumed the handle and the wake, and the delivery re-armed at
        // its own reading.
        thread.set_region_clock(Some(t0 + 2000)).unwrap();
        assert_eq!(collect_says(&notes, 1), vec![say(0, b"tick")]);
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// A parcel-paused session stays paused for its lifetime: the scheduler
    /// never drives it, so nothing it queued runs and nothing reaches the
    /// sink, as the pin keeps the parcel flag on the script and removes it
    /// from the run queue (`PhloxExecutionScheduler.cs` 2782).
    #[test]
    fn a_paused_start_is_never_driven() {
        let mut thread = ScriptThread::start().unwrap();
        let (sink, notes) = channel_sink();
        let start = thread
            .region_start(
                item(15),
                asset(15),
                REGION_START_BOTH,
                executor::CHANGED_REGION_START,
                false,
                sink,
                test_routing(),
            )
            .unwrap();
        assert!(start.paused);
        // Another session that runs and sleeps keeps the scheduler loop
        // going past the paused one.
        let busy = b"default { state_entry() { llSleep(0.02); llSay(0, \"busy\"); } }";
        let (busy_sink, busy_notes) = channel_sink();
        thread
            .region_start(
                item(16),
                asset(16),
                busy,
                executor::CHANGED_REGION_START,
                true,
                busy_sink,
                test_routing(),
            )
            .unwrap();
        assert_eq!(collect_says(&busy_notes, 1), vec![say(0, b"busy")]);
        std::thread::sleep(Duration::from_millis(50));
        assert_quiet(&notes);
        let kept = thread.region_state(item(15)).unwrap().unwrap();
        assert!(kept.paused);
        assert!(!kept.ran_state_entry);
        assert!(!kept.ran_changed);
        assert!(kept.says.is_empty());
        thread.stop().unwrap();
    }

    /// A drive the scheduler runs that faults closes the session and hands
    /// the reason to the sink once.
    #[test]
    fn a_fault_after_a_sleep_reaches_the_sink_and_closes_the_session() {
        let mut thread = ScriptThread::start().unwrap();
        let source =
            b"recurse() { recurse(); } default { state_entry() { llSleep(0.01); recurse(); } }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item(17),
                asset(17),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        let note = notes.recv_timeout(NOTE_WAIT).unwrap();
        assert!(matches!(note, RegionNote::Fault(_)), "{note:?}");
        assert!(thread.region_state(item(17)).unwrap().is_none());
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// A resumed drive that says and then faults hands the say on first,
    /// once, then the fault: the pin's `llSay` publishes the message inside
    /// the call (`LSLSystemAPI.cs` 1542), so the later fault does not take
    /// it back.
    #[test]
    fn a_fault_after_a_resumed_say_delivers_the_say_then_the_fault() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"recurse() { recurse(); } default { state_entry() { llSleep(0.01); llSay(0, \"before\"); recurse(); } }";
        let (sink, notes) = channel_sink();
        thread
            .region_start(
                item(18),
                asset(18),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap();
        match notes.recv_timeout(NOTE_WAIT).unwrap() {
            RegionNote::Says(says) => assert_eq!(says, vec![say(0, b"before")]),
            other => panic!("the say did not come first: {other:?}"),
        }
        let note = notes.recv_timeout(NOTE_WAIT).unwrap();
        assert!(matches!(note, RegionNote::Fault(_)), "{note:?}");
        assert!(thread.region_state(item(18)).unwrap().is_none());
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// A start whose first drive says and then faults hands the say to the
    /// sink once before the start answers with the fault.
    #[test]
    fn a_fault_after_a_say_in_the_start_delivers_the_say_first() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"recurse() { recurse(); } default { state_entry() { llSay(0, \"before\"); recurse(); } }";
        let (sink, notes) = channel_sink();
        let error = thread
            .region_start(
                item(19),
                asset(19),
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .unwrap_err();
        assert!(matches!(error, ScheduleError::Engine(_)), "{error}");
        match notes.recv_timeout(NOTE_WAIT).unwrap() {
            RegionNote::Says(says) => assert_eq!(says, vec![say(0, b"before")]),
            other => panic!("the say did not reach the sink: {other:?}"),
        }
        assert!(thread.region_state(item(19)).unwrap().is_none());
        assert_quiet(&notes);
        thread.stop().unwrap();
    }

    /// A sleep's deadline is taken when the drive that slept returns, not
    /// at the start of the scheduler pass: the pin sets `NextWakeup` from
    /// `Clock.Now` at the sleep (`LSLSystemAPI.cs` 248,
    /// `PhloxExecutionScheduler.cs` 3076). In this pass the session ahead
    /// takes 300 ms (its sink is slow) before the second session runs and
    /// asks for a 200 ms sleep; the wake still lies the whole sleep after
    /// that drive, not on the next pass.
    #[test]
    fn a_sleep_deadline_starts_when_its_drive_returns() {
        let account = ScriptAccount::new();
        let clock = RegionClock {
            sim_fps: account.region_fps(),
            time_dilation: account.region_time_dilation(),
        };
        let open = |source: &[u8]| {
            let (session, state) =
                executor::region_open(source, executor::CHANGED_REGION_START, true, clock, None)
                    .unwrap();
            assert!(state.sleep > 0.0, "the first drive did not sleep");
            (session, state)
        };
        let (slow_session, slow_state) =
            open(b"default { state_entry() { llSleep(0.01); llSay(0, \"slow\"); } }");
        let (session, state) = open(
            b"default { state_entry() { llSleep(0.01); llSay(0, \"a\"); llSleep(0.2); llSay(0, \"b\"); } }",
        );
        let slow_sink: RegionSink = Box::new(|note| {
            if matches!(note, RegionNote::Says(_)) {
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        let (sink, notes) = channel_sink();
        let mut started = HashMap::new();
        started.insert(
            item(40),
            RegionHeld {
                session: slow_session,
                held_id: 1,
                paused: false,
                asset: asset(40),
                owner: None,
                sink: slow_sink,
                state: slow_state,
                facts: None,
                posted: PostedQueue::new(),
                timer: TimerState::default(),
            },
        );
        started.insert(
            item(41),
            RegionHeld {
                session,
                held_id: 2,
                paused: false,
                asset: asset(41),
                owner: None,
                sink,
                state,
                facts: None,
                posted: PostedQueue::new(),
                timer: TimerState::default(),
            },
        );
        // Both sleeps were served: both sessions are runnable, the slow one
        // first.
        let mut host = Host {
            running: vec![1, 2],
            sleeping: Vec::new(),
            waiting: Vec::new(),
        };
        let epoch = Instant::now();
        // No call is deferred on this lane, so no worker is started and the
        // test has nothing to join.
        let mut lane = Lane::new(
            LaneCore::new(Arc::new(|| true)),
            LaneMode::Auto,
            LaneClock::Monotonic { epoch },
        );
        let pass_start = region_clock(epoch);
        region_work(
            &mut lane,
            &mut started,
            &mut host,
            &account,
            None,
            epoch,
            None,
        );
        let pass_end = region_clock(epoch);
        assert_eq!(collect_says(&notes, 1), vec![say(0, b"a")]);
        let ready = host.next_wake().expect("the second session slept");
        assert!(
            ready >= pass_start + 300 + 200,
            "the wake at {ready} ms does not leave the sleep after the drive (pass {pass_start}..{pass_end} ms)"
        );
        assert!(
            ready <= pass_end + 201,
            "the wake at {ready} ms is later than the pass end {pass_end} ms plus the sleep"
        );
    }

    /// A fired timer's waiting entry is stale once a sleep holds the
    /// script (P4.6's review nit): the tick pushed the id when the timer
    /// wake expired, the fired event now rides the plain sleep's pending
    /// mark, and the holding branch of `enqueue` clears the id so it stops
    /// counting in other scripts' heap reservations while the sleep holds
    /// it. An expired minimum-delay wake with no event queued stays: its
    /// reservation is what keeps it ineligible.
    #[test]
    fn a_fired_timer_beside_a_sleep_leaves_no_stale_waiting_entry() {
        let mut host = Host {
            running: Vec::new(),
            sleeping: vec![
                Entry {
                    id: 1,
                    ready_on: 100,
                    wake: Wake::None,
                    pending_event: false,
                },
                Entry {
                    id: 1,
                    ready_on: 50,
                    wake: Wake::Timer,
                    pending_event: false,
                },
                Entry {
                    id: 2,
                    ready_on: 10,
                    wake: Wake::MinDelay,
                    pending_event: false,
                },
            ],
            waiting: Vec::new(),
        };
        // The pass at 50: script 1's timer wake and script 2's minimum
        // delay both expire; both ids go on the waiting list, as a fired
        // non-plain wake does.
        let (_, fired, error) = host.tick(50);
        assert_eq!(fired, vec![1]);
        assert!(error.is_none());
        assert!(host.waiting(1));
        assert!(host.waiting(2));
        // Script 1's fired event is posted: its plain sleep holds the
        // script, the pending mark rides the sleep, and the stale waiting
        // entry goes.
        host.enqueue(1).unwrap();
        assert!(!host.waiting(1), "the stale waiting entry stayed");
        assert!(
            host.waiting(2),
            "the expired minimum delay lost its reservation"
        );
        assert!(
            host.sleeping
                .iter()
                .any(|entry| entry.id == 1 && entry.wake == Wake::None && entry.pending_event)
        );
        assert!(host.running.is_empty());
    }

    /// A start that faults at runtime leaves nothing held: the session
    /// closes with the fault, as the pin's engine drops a faulted script.
    #[test]
    fn a_faulting_start_leaves_nothing_held() {
        let mut thread = ScriptThread::start().unwrap();
        // Unbounded recursion overflows the engine's stack and faults. The
        // source compiles: the fault is the run's, not the compiler's.
        let source = b"recurse() { recurse(); } default { state_entry() { recurse(); } }";
        let error = thread
            .region_start(
                item(11),
                asset(11),
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap_err();
        assert!(matches!(error, ScheduleError::Engine(_)), "{error}");
        assert!(thread.region_state(item(11)).unwrap().is_none());
        thread.stop().unwrap();
    }

    /// The held cap refuses the 65th session before the engine opens it,
    /// with the `script.region-held` readout. A finished script stays
    /// held, so the cap counts the pin's registered interpreters.
    #[test]
    fn the_region_held_cap_refuses_the_sixty_fifth_script() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default { state_entry() { } }";
        for id in 0..REGION_HELD as u128 {
            thread
                .region_start(
                    item(1_000 + id),
                    asset(1_000 + id),
                    source,
                    executor::CHANGED_REGION_START,
                    false,
                    none(),
                    test_routing(),
                )
                .unwrap_or_else(|error| panic!("start {id} refused: {error}"));
        }
        let error = thread
            .region_start(
                item(2_000),
                asset(2_000),
                source,
                executor::CHANGED_REGION_START,
                false,
                none(),
                test_routing(),
            )
            .unwrap_err();
        assert!(matches!(error, ScheduleError::Held), "{error}");
        thread.stop().unwrap();
    }

    /// One drive's say outbox stops at the 64-say cap: the 65th say of the
    /// drive is dropped, `says_truncated` tells the caller the outbox is
    /// not the whole set, and the run itself is not refused.
    #[test]
    fn the_start_record_stops_at_the_say_cap() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { integer i; for (i = 0; i < 65; i++) { llSay(0, \"x\"); } }\
        }";
        let start = thread
            .region_start(
                item(12),
                asset(12),
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap();
        assert!(start.says_truncated);
        // The literal pins the 64 docs/LIMITS.md states for
        // `script.start-says`, not whatever the constant says.
        assert_eq!(start.says.len(), 64);
        assert!(start.ran_state_entry);
        assert!(start.finished);
        thread.stop().unwrap();
    }

    #[test]
    fn the_region_start_matches_the_pin_extract() {
        let text = include_str!("../../../fixtures/region-start/start.txt");
        let digest = include_str!("../../../fixtures/region-start/start.sha256");
        assert_eq!(sha256(text.as_bytes()), digest.trim());
        // The numbers the start path uses, read from the fixture.
        let bit = fixture_value(text, "arrival-change CHANGED_REGION_START = ");
        assert_eq!(bit, i64::from(executor::CHANGED_REGION_START));
        assert_eq!(executor::CHANGED_REGION_START, 0x400);
        assert_eq!(fixture_value(text, "lsl-item-type "), 10);
        // The gates the start path follows, as the pin states them.
        for rule in [
            "rule if (invItem != null && !invItem.ScriptRunning)",
            "rule if (req.PostOnRez)",
            "rule (int)SupportedEventList.Events.CHANGED) != null",
            "rule EvaluateParcelRule(req.ItemID);",
            "rule sog.CreateScriptInstances(0, false, DefaultScriptEngine, 0);",
            "rule RegionStart = 0,",
        ] {
            assert!(text.contains(rule), "{rule}");
        }
        assert!(text.contains("events state_entry changed"));
        assert!(text.contains("on-rez posted only if req.PostOnRez"));
        assert!(text.contains("changed-posted only when the state has changed()"));
        assert!(text.contains("parcel-pause PauseForParcel: Pause, never stop or reset"));
    }

    fn fixture_value(text: &str, prefix: &str) -> i64 {
        let line = text
            .lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("missing {prefix}"));
        let tail = &line[prefix.len()..];
        let digits = tail.trim_end();
        digits
            .parse()
            .unwrap_or_else(|_| panic!("bad value in {line}"))
    }

    #[test]
    fn a_full_command_queue_is_refused() {
        let thread = ScriptThread::start().unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        thread
            .submit(Command::Hold {
                entered: entered_tx,
                release: release_rx,
            })
            .unwrap();
        entered_rx.recv().unwrap();
        for id in 0..COMMAND_QUEUE as u64 {
            let (reply, _rx) = mpsc::channel();
            thread.submit(Command::Enqueue { id, reply }).unwrap();
        }
        let rejected = thread.enqueue(u64::try_from(COMMAND_QUEUE).unwrap());
        let _ = release_tx.send(());
        assert!(matches!(rejected, Err(ScheduleError::Backlog)));
    }

    #[test]
    fn a_full_command_queue_refuses_the_script_before_the_copy() {
        let mut thread = ScriptThread::start().unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        thread
            .submit(Command::Hold {
                entered: entered_tx,
                release: release_rx,
            })
            .unwrap();
        entered_rx.recv().unwrap();
        for id in 0..COMMAND_QUEUE as u64 {
            let (reply, _rx) = mpsc::channel();
            thread.submit(Command::Enqueue { id, reply }).unwrap();
        }
        let script = thread.run_script(b"print('x')", false);
        let huge = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let oversize = thread.eval(&huge);
        let copies = Copies::default();
        COUNT_SOURCE.with(|slot| *slot.borrow_mut() = Some(Arc::clone(&copies)));
        let quanta = thread.run_quanta(b"return 1", 0.001, 0.005);
        let began = thread.begin_script(1, b"return 1", 0.001, 0.005);
        COUNT_SOURCE.with(|slot| *slot.borrow_mut() = None);
        assert_eq!(copies.load(std::sync::atomic::Ordering::Relaxed), 0);
        let _ = release_tx.send(());
        let accepted = thread.eval(b"return 7");
        assert!(matches!(script, Err(ExecError::Backlog)));
        assert!(matches!(quanta, Err(ScheduleError::Backlog)));
        assert!(matches!(began, Err(ScheduleError::Backlog)));
        assert!(matches!(oversize, Err(ExecError::Chunk)));
        assert_eq!(
            accepted.expect("eval uses the mailbox, not the command queue"),
            7
        );
        thread.stop().unwrap();
    }

    #[test]
    fn a_full_mailbox_refuses_before_the_copy() {
        let copies = Copies::default();
        let worker = std::sync::Arc::new(ScriptThread::start().unwrap());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        worker.park_until(entered_tx, release_rx).unwrap();
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();

        let (done_tx, done_rx) = mpsc::channel();
        let mut joins = Vec::new();
        for index in 0..4 {
            let worker = std::sync::Arc::clone(&worker);
            let done_tx = done_tx.clone();
            let copies = Arc::clone(&copies);
            joins.push(std::thread::spawn(move || {
                COUNT_SOURCE.with(|slot| *slot.borrow_mut() = Some(copies));
                let source = b"return 1";
                let result = if index == 0 {
                    worker.eval(source).map(|_| ())
                } else if index == 1 {
                    worker.memory_host(source).map(|_| ())
                } else if index == 2 {
                    worker.memory_pair(source).map(|_| ())
                } else {
                    worker.memory_fault(source).map(|_| ())
                };
                let _ = done_tx.send(matches!(result, Err(ExecError::Mailbox)));
            }));
        }
        drop(done_tx);

        let mut refused = 0;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while refused < 3 {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            match done_rx.recv_timeout(left) {
                Ok(true) => refused += 1,
                Ok(false) => panic!("a caller finished while the worker was parked"),
                Err(_) => break,
            }
        }
        assert_eq!(refused, 3);
        let copies_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while copies.load(std::sync::atomic::Ordering::Relaxed) < 1 {
            if std::time::Instant::now() >= copies_deadline {
                break;
            }
            std::thread::yield_now();
        }
        assert_eq!(copies.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_err()
        );

        let huge = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        assert!(matches!(worker.eval(&huge), Err(ExecError::Chunk)));
        // Admitted request; the overlong source is what the boundary refuses.
        assert!(matches!(
            worker.memory_grow(crate::MEMORY_LIMIT_BYTES, &huge),
            Err(ExecError::Chunk)
        ));

        drop(release_tx);
        assert!(
            !done_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
        );
        for join in joins {
            join.join().unwrap();
        }
    }

    /// The conformance name bound fires at the ownership boundary (P4.28a4
    /// re-review): an overlong name is refused on the calling thread, before
    /// the queued command exists and before any source copy. The test
    /// observes the ordering, not just the message: the worker is held inside
    /// `Hold`, and the refused call runs on a caller thread that counts the
    /// source copies its call makes, the way the mailbox refusal test counts
    /// them. A boundary refusal comes back inside the timeout with no copies;
    /// a call that slipped past the boundary reaches the queue behind the
    /// held worker and cannot come back before the hold ends, so the test
    /// releases the hold, joins the caller and fails — removing the boundary
    /// call from `ScriptThread::run_conformance` turns this test red without
    /// hanging it.
    #[cfg(feature = "conformance")]
    #[test]
    fn an_overlong_conformance_name_is_refused_before_the_command_is_built() {
        let worker = std::sync::Arc::new(ScriptThread::start().unwrap());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        worker.park_until(entered_tx, release_rx).unwrap();
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();

        let copies = Copies::default();
        let (done_tx, done_rx) = mpsc::channel();
        let caller = {
            let worker = std::sync::Arc::clone(&worker);
            let copies = std::sync::Arc::clone(&copies);
            let done_tx = done_tx.clone();
            std::thread::spawn(move || {
                let counted = std::sync::Arc::clone(&copies);
                COUNT_SOURCE.with(|slot| *slot.borrow_mut() = Some(copies));
                // 257 bytes: one past the 256-byte cap.
                let long_name = "n".repeat(257);
                let result =
                    worker.run_conformance(b"return \"OK\"\n", &long_name, ConformanceCase::Value);
                let count = counted.load(std::sync::atomic::Ordering::Relaxed);
                let _ = done_tx.send((result, count));
            })
        };

        let (result, count) = match done_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(pair) => pair,
            Err(_) => {
                // The call did not come back while the worker was held: it
                // reached the queue, which is the violation. Release the hold
                // so the caller can finish, join it, and fail with what the
                // queued call copied.
                drop(release_tx);
                let _ = caller.join();
                let detail = match done_rx.try_recv() {
                    Ok((_, count)) => format!("the queued call copied {count} source slice(s)"),
                    Err(_) => "the queued call never answered".to_owned(),
                };
                panic!("the overlong name reached the script thread's queue: {detail}");
            }
        };
        caller.join().unwrap();
        match result {
            Err(ExecError::Engine(message)) => assert!(
                message.contains("name is too long"),
                "the refusal is the name bound: {message}"
            ),
            Ok(_) => panic!("the overlong name must not run"),
            Err(other) => panic!("the refusal must be the name bound, not the queue: {other:?}"),
        }
        assert_eq!(
            count, 0,
            "a caller refused at the boundary copies no source"
        );

        // The refusal took no slot and broke nothing: releasing the hold
        // leaves the thread running a conformance call afterwards. The retry
        // absorbs the moment between the hold's release and the worker's
        // next command.
        drop(release_tx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let run = loop {
            match worker.run_conformance(b"return \"OK\"\n", "after.lua", ConformanceCase::Value) {
                Ok(run) => break run,
                Err(ExecError::Mailbox) if std::time::Instant::now() < deadline => {
                    std::thread::yield_now();
                }
                Err(other) => panic!("the thread runs after the refusal: {other:?}"),
            }
        };
        assert_eq!(run.value(), b"OK");
    }

    #[test]
    fn a_second_chunk_is_still_the_engine_refusal() {
        let worker = ScriptThread::start().unwrap();
        assert_eq!(worker.eval(b"return 40 + 2").unwrap(), 42);
        match worker.eval(b"return 1") {
            Err(ExecError::Engine(message)) => {
                assert!(
                    message.contains("already ran"),
                    "unexpected engine text {message}"
                );
            }
            other => panic!("expected the engine refusal, got {other:?}"),
        }
    }

    /// Q255 first-pass review fix: the boundary operation enforces the
    /// request itself. The public entry refuses an oversize request before a
    /// slot or a copy, so this test puts the request on the command path
    /// directly — the way [`Command::Grow`] carries it — and requires the
    /// boundary operation to refuse it on the script thread, before the
    /// native call. The `ExecError::Memory` variant is produced only by
    /// `admit_memory_grow`, so if the boundary operation dropped its
    /// admission check the pin's probe would run and reply `Ok`, failing
    /// this test. The grow source is the pin's resize probe from
    /// `fixtures/script-memory`, written by `tools/memory-oracle` at the pin;
    /// the refusal itself is the boundary this row adds, with no C#
    /// counterpart.
    #[test]
    fn the_boundary_operation_refuses_an_oversize_request_that_skipped_the_entry() {
        let mut thread = ScriptThread::start().unwrap();
        let grow_src = include_bytes!("../../../fixtures/script-memory/grow.lua");
        // Bypass `ScriptThread::memory_grow`'s entry refusal and send the
        // oversize request the way the command path carries it.
        let error = thread
            .submit_source(grow_src, |source, reply| Command::Grow {
                requested: u64::MAX,
                source,
                reply,
            })
            .unwrap_err();
        assert!(matches!(error, ExecError::Memory), "{error}");
        // The refusal happened on the script thread, at the boundary.
        assert_eq!(thread.ran_on(), thread.id());
        thread.stop().unwrap();
    }

    #[test]
    fn the_memory_account_runs_beside_a_parked_script() {
        let mut thread = ScriptThread::start().unwrap();
        let first = b"print(tostring(ll.GetMemoryLimit()))\nlocal total = 0\nfor i = 1, 80 do\n    total += i\nend\nprint(\"two\")\n";
        let opened = thread.begin_script(1, first, 0.001, 0.005).unwrap();
        assert_eq!(opened.status, 1, "{}", opened.printed);
        thread.sleep(1, 10, Wake::None).unwrap();

        let host = include_bytes!("../../../fixtures/script-memory/host.lua");
        let account = thread.memory_host(host).unwrap();
        assert_eq!(account.limit, 131_072);
        assert_eq!(thread.ran_on(), thread.id());
        assert!(matches!(
            thread.resume_script(1),
            Err(ScheduleError::Parked)
        ));

        let due = thread.tick(10).unwrap();
        assert_eq!(due.running, vec![1]);
        let mut again = thread.resume_script(1).unwrap();
        let mut steps = 0;
        while again.status == 1 && steps < 32 {
            again = thread.resume_script(1).unwrap();
            steps += 1;
        }
        assert_eq!(again.status, 0, "{}", again.printed);
        assert_eq!(
            again.printed.matches("131072").count(),
            1,
            "{}",
            again.printed
        );
        assert!(again.printed.contains("two"), "{}", again.printed);
        thread.stop().unwrap();
    }

    #[test]
    fn a_sleeping_script_resumes_only_when_the_wake_is_due() {
        let mut thread = ScriptThread::start().unwrap();
        let first = b"print(\"one\")\nlocal total = 0\nfor i = 1, 80 do\n    total += i\nend\nprint(\"two\")\n";
        let opened = thread.begin_script(1, first, 0.001, 0.005).unwrap();
        assert_eq!(opened.status, 1, "{}", opened.printed);
        thread.sleep(1, 10, Wake::None).unwrap();
        let early = thread.tick(9).unwrap();
        assert!(early.running.is_empty());
        assert_eq!(early.sleeping.len(), 1);
        assert_eq!(early.sleeping[0].id, 1);
        assert!(matches!(
            thread.resume_script(1),
            Err(ScheduleError::Parked)
        ));

        let mut other = thread
            .begin_script(2, b"print(\"bee\")\n", 0.001, 0.005)
            .unwrap();
        let mut steps = 0;
        while other.status == 1 && steps < 8 {
            other = thread.resume_script(2).unwrap();
            steps += 1;
        }
        assert_eq!(other.status, 0);
        assert!(other.printed.contains("bee"));
        let still = thread.tick(9).unwrap();
        assert!(still.running.is_empty());
        assert_eq!(still.sleeping.len(), 1);

        let due = thread.tick(10).unwrap();
        assert_eq!(due.running, vec![1]);
        assert!(due.sleeping.is_empty());
        let mut again = thread.resume_script(1).unwrap();
        steps = 0;
        while again.status == 1 && steps < 32 {
            again = thread.resume_script(1).unwrap();
            steps += 1;
        }
        assert_eq!(again.status, 0, "{}", again.printed);
        assert!(again.printed.contains("one"), "{}", again.printed);
        assert!(again.printed.contains("two"), "{}", again.printed);
        let gone = thread.tick(11).unwrap();
        assert!(gone.running.is_empty());
        assert!(gone.sleeping.is_empty());
        assert!(matches!(
            thread.resume_script(1),
            Err(ScheduleError::Engine(_))
        ));
        thread.stop().unwrap();
    }

    #[test]
    fn an_expired_minimum_delay_stays_parked_until_an_event_or_a_plain_wake() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"print(\"one\")\nlocal total = 0\nfor i = 1, 80 do\n    total += i\nend\nprint(\"two\")\n";
        let opened = thread.begin_script(3, source, 0.001, 0.005).unwrap();
        assert_eq!(opened.status, 1, "{}", opened.printed);
        thread.sleep(3, 10, Wake::MinDelay).unwrap();
        let due = thread.tick(10).unwrap();
        assert!(due.running.is_empty());
        assert!(due.sleeping.is_empty());
        assert!(matches!(
            thread.resume_script(3),
            Err(ScheduleError::Parked)
        ));

        thread.sleep(4, 1, Wake::Timer).unwrap();
        thread.sleep(5, 1, Wake::Touch).unwrap();
        let dropped = thread.tick(1).unwrap();
        assert!(dropped.running.is_empty());
        assert!(dropped.sleeping.is_empty());
        assert!(matches!(
            thread.resume_script(4),
            Err(ScheduleError::Parked)
        ));
        assert!(matches!(
            thread.resume_script(5),
            Err(ScheduleError::Parked)
        ));

        thread.enqueue(3).unwrap();
        let queued = thread.tick(2).unwrap();
        assert_eq!(queued.running, vec![3]);
        assert!(matches!(
            thread.resume_script(5),
            Err(ScheduleError::Parked)
        ));
        let resumed = thread.resume_script(3).unwrap();
        assert_eq!(resumed.status, 1, "{}", resumed.printed);

        thread.sleep(4, 20, Wake::None).unwrap();
        let early = thread.tick(19).unwrap();
        assert!(!early.running.contains(&4));
        assert!(early.sleeping.iter().any(|entry| entry.id == 4));
        assert!(matches!(
            thread.resume_script(4),
            Err(ScheduleError::Parked)
        ));
        let plain = thread.tick(20).unwrap();
        assert!(plain.running.contains(&4));
        assert!(plain.sleeping.iter().all(|entry| entry.id != 4));
        assert!(matches!(
            thread.resume_script(5),
            Err(ScheduleError::Parked)
        ));
        thread.stop().unwrap();
    }

    #[test]
    fn an_event_queued_during_minimum_delay_runs_at_expiry() {
        let thread = ScriptThread::start().unwrap();
        let source = b"local t = 0 for i = 1, 800 do t += i end";
        assert_eq!(
            thread.begin_script(3, source, 0.001, 0.005).unwrap().status,
            1
        );
        thread.sleep(3, 10, Wake::MinDelay).unwrap();
        thread.enqueue(3).unwrap();
        assert!(thread.tick(9).unwrap().running.is_empty());
        assert!(matches!(
            thread.resume_script(3),
            Err(ScheduleError::Parked)
        ));
        assert_eq!(thread.tick(10).unwrap().running, vec![3]);
        thread.resume_script(3).unwrap();
    }

    #[test]
    fn expired_minimum_delays_leave_room_for_a_plain_wake() {
        let thread = ScriptThread::start().unwrap();
        for id in 0..SLEEP_HEAP as u64 {
            thread.sleep(id, 1, Wake::MinDelay).unwrap();
        }
        assert!(thread.tick(1).unwrap().sleeping.is_empty());
        let id = SLEEP_HEAP as u64;
        assert!(matches!(
            thread.sleep(id, 2, Wake::MinDelay),
            Err(ScheduleError::Heap)
        ));
        let source = b"local t = 0 for i = 1, 800 do t += i end";
        assert_eq!(
            thread
                .begin_script(id, source, 0.001, 0.005)
                .unwrap()
                .status,
            1
        );
        thread.sleep(id, 3, Wake::None).unwrap();
        assert_eq!(thread.tick(3).unwrap().running, vec![id]);
        thread.resume_script(id).unwrap();
    }

    /// The sleep heap's cap counts scripts, not entries (P4.6's review
    /// fix, the boundary half): 32 scripts carrying both kinds fill the
    /// 64-entry heap, the 33rd script's wakes still join, 64 distinct
    /// scripts refuse the 65th, and a script the heap holds keeps one wake
    /// per kind at the boundary.
    #[test]
    fn the_sleep_heap_cap_counts_scripts_not_entries() {
        let mut thread = ScriptThread::start().unwrap();
        // 32 scripts × two kinds: 64 entries on a 64-entry heap.
        for id in 0..32u64 {
            thread.sleep(id, 1, Wake::Timer).unwrap();
            thread.sleep(id, 2, Wake::None).unwrap();
        }
        // The 33rd script's timer arm and plain sleep join: 32 distinct
        // scripts are on the heap, under the cap the row in
        // docs/LIMITS.md describes.
        thread.sleep(32, 3, Wake::Timer).unwrap();
        thread.sleep(32, 4, Wake::None).unwrap();
        // Fill to 64 distinct scripts.
        for id in 33..64u64 {
            thread.sleep(id, 5, Wake::None).unwrap();
        }
        // The cap's boundary: the 65th distinct script is refused, on both
        // kinds — the readout's count is the scripts, not the entries.
        assert!(matches!(
            thread.sleep(64, 6, Wake::None),
            Err(ScheduleError::Heap)
        ));
        assert!(matches!(
            thread.sleep(64, 6, Wake::Timer),
            Err(ScheduleError::Heap)
        ));
        // A script the heap holds keeps one wake per kind at the boundary:
        // its touch wake joins.
        thread.sleep(32, 7, Wake::Touch).unwrap();
        thread.stop().unwrap();
    }

    /// The review's scenario end to end (P4.6): 32 held sessions each
    /// sleeping with an armed timer hold 64 entries for 32 scripts, and a
    /// 33rd session's timer arm and its `llSleep` both join — inside the
    /// region-held bound. Before the fix the entry count refused both
    /// silently: the arm left the timer unarmed and the sleep fell back to
    /// the run queue, skipped.
    #[test]
    fn the_sleep_heap_refuses_no_session_inside_the_region_bound() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default {\
            state_entry() { llSetTimerEvent(1.0); llSleep(5.0); }\
        }";
        let t0 = 5_000u64;
        thread.set_region_clock(Some(t0)).unwrap();
        for k in 0..32u128 {
            thread
                .region_start(
                    item(300 + k),
                    asset(300 + k),
                    source,
                    executor::CHANGED_REGION_START,
                    true,
                    none(),
                    test_routing(),
                )
                .unwrap_or_else(|error| panic!("session {k} refused: {error}"));
        }
        // The 33rd session: its first drive armed the timer (the region
        // start applies it) and its sleep holds the session.
        thread
            .region_start(
                item(332),
                asset(332),
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
                test_routing(),
            )
            .unwrap_or_else(|error| panic!("session 32 refused: {error}"));
        let state = thread
            .session_state(item(332))
            .unwrap()
            .expect("the session is held");
        assert_eq!(state.interval_ms, 1000);
        assert_eq!(
            state.handles, 1,
            "the 33rd session's timer arm was refused inside the region bound"
        );
        assert_eq!(state.armed_at, Some(t0));
        assert_eq!(
            state.runstate,
            RunState::Sleeping,
            "the 33rd session's sleep was refused inside the region bound"
        );
        assert_eq!(
            state.wake,
            Some(t0 + 1000),
            "the heap's earliest wake is not the armed timers'"
        );
        thread.stop().unwrap();
    }

    #[test]
    fn a_finished_or_failed_first_slice_leaves_the_run_queue() {
        let mut thread = ScriptThread::start().unwrap();
        thread.enqueue(9).unwrap();
        let done = thread
            .begin_script(9, b"print(\"nine\")\n", 0.001, 1.0)
            .unwrap();
        assert_eq!(done.status, 0, "{}", done.printed);
        let finished = thread.tick(0).unwrap();
        assert!(!finished.running.contains(&9));
        assert!(finished.sleeping.is_empty());

        thread.enqueue(10).unwrap();
        let failed = thread.begin_script(10, b"function(\n", 0.001, 1.0);
        assert!(matches!(failed, Err(ScheduleError::Engine(_))));
        let broken = thread.tick(0).unwrap();
        assert!(
            !broken.running.contains(&10),
            "parse error stayed runnable: {:?}",
            broken.running
        );

        let source = b"print(\"one\")\nlocal total = 0\nfor i = 1, 80 do\n    total += i\nend\nprint(\"two\")\n";
        thread.enqueue(1).unwrap();
        let opened = thread.begin_script(1, source, 0.001, 0.005).unwrap();
        assert_eq!(opened.status, 1, "{}", opened.printed);
        let duplicate = thread.begin_script(1, b"print(\"no\")\n", 0.001, 1.0);
        assert!(matches!(duplicate, Err(ScheduleError::Engine(_))));
        let kept = thread.tick(0).unwrap();
        assert!(kept.running.contains(&1));
        let again = thread.resume_script(1).unwrap();
        assert_eq!(again.status, 1, "{}", again.printed);
        assert!(!again.printed.contains("no"), "{}", again.printed);
        thread.stop().unwrap();
    }

    #[test]
    fn a_retained_script_stops_at_the_run_queue() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"print(\"one\")\nlocal total = 0\nfor i = 1, 80 do\n    total += i\nend\nprint(\"two\")\n";
        for id in 1..=RUN_QUEUE as u64 {
            let slice = thread.begin_script(id, source, 0.001, 0.005).unwrap();
            assert_eq!(slice.status, 1, "id {id} {}", slice.printed);
        }
        assert!(matches!(
            thread.begin_script((RUN_QUEUE as u64) + 1, source, 0.001, 0.005),
            Err(ScheduleError::Run)
        ));
        let mut done = thread.resume_script(1).unwrap();
        let mut steps = 0;
        while done.status == 1 && steps < 32 {
            done = thread.resume_script(1).unwrap();
            steps += 1;
        }
        assert_eq!(done.status, 0, "{}", done.printed);
        let admitted = thread
            .begin_script((RUN_QUEUE as u64) + 1, source, 0.001, 0.005)
            .unwrap();
        assert_eq!(admitted.status, 1, "{}", admitted.printed);
        thread.stop().unwrap();
    }

    #[test]
    fn park_and_wake_match_the_pin_fixture() {
        let header = include_str!("../../../fixtures/park-wake/header.txt");
        let source = include_bytes!("../../../fixtures/park-wake/source.lua");
        let replay = include_str!("../../../fixtures/park-wake/replay.txt");
        let digest = include_str!("../../../fixtures/park-wake/digest.sha256");
        let mut body = Vec::new();
        body.extend_from_slice(header.as_bytes());
        body.extend_from_slice(source);
        body.extend_from_slice(replay.as_bytes());
        assert_eq!(sha256(&body), digest.trim());

        let parsed = parse_header(header);
        assert_eq!(parsed.heap, SLEEP_HEAP);
        assert_eq!(parsed.run, RUN_QUEUE);
        assert_eq!(parsed.resumes, crate::executor::QUANTA_RESUMES);
        assert_eq!(parsed.due, "ready_on<=now");
        assert_eq!(
            parsed.policy,
            vec![
                ("none", "returns"),
                ("timer", "drops"),
                ("touch", "drops"),
                ("mindelay", "drops"),
            ]
        );

        let mut thread = ScriptThread::start().unwrap();
        play(&thread, replay);
        let run = thread
            .run_quanta(source, parsed.clock_step, parsed.quanta)
            .unwrap();
        assert_eq!(run.first_status, parsed.first_status);
        assert_eq!(run.yield_due, parsed.yield_due);
        assert_eq!(run.handler_active, parsed.handler_active);
        assert!(run.preemptions >= parsed.min_preemptions);
        assert_eq!(run.sleep, parsed.sleep);
        assert_eq!(run.printed, parsed.printed);
        thread.stop().unwrap();

        let mut heap = ScriptThread::start().unwrap();
        for id in 1..=parsed.heap as u64 {
            heap.sleep(id, id, Wake::None).unwrap();
        }
        assert!(matches!(
            heap.sleep(parsed.heap as u64 + 1, 1, Wake::None),
            Err(ScheduleError::Heap)
        ));
        heap.stop().unwrap();

        let mut queued = ScriptThread::start().unwrap();
        for id in 1..=parsed.run as u64 {
            queued.enqueue(id).unwrap();
        }
        assert!(matches!(
            queued.enqueue(parsed.run as u64 + 1),
            Err(ScheduleError::Run)
        ));
        queued.stop().unwrap();

        let mut clock = ScriptThread::start().unwrap();
        assert!(matches!(
            clock.run_quanta(source, f64::NAN, parsed.quanta),
            Err(ScheduleError::Clock)
        ));
        assert!(matches!(
            clock.run_quanta(source, parsed.clock_step, f64::INFINITY),
            Err(ScheduleError::Clock)
        ));
        clock.stop().unwrap();
    }

    struct Header {
        heap: usize,
        run: usize,
        resumes: u32,
        clock_step: f64,
        quanta: f64,
        first_status: i32,
        yield_due: bool,
        handler_active: bool,
        min_preemptions: i32,
        sleep: f32,
        printed: String,
        due: String,
        policy: Vec<(&'static str, &'static str)>,
    }

    fn parse_header(text: &str) -> Header {
        let mut heap = None;
        let mut run = None;
        let mut resumes = None;
        let mut clock_step = None;
        let mut quanta = None;
        let mut first = None;
        let mut yield_due = None;
        let mut handler_active = None;
        let mut min_preemptions = None;
        let mut sleep = None;
        let mut printed = None;
        let mut due = None;
        let mut statuses = Vec::new();
        let mut policy = Vec::new();
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("heap") => heap = parts.next().and_then(|s| s.parse().ok()),
                Some("run") => run = parts.next().and_then(|s| s.parse().ok()),
                Some("resumes") => resumes = parts.next().and_then(|s| s.parse().ok()),
                Some("clock_step") => clock_step = parts.next().and_then(|s| s.parse().ok()),
                Some("quanta") => quanta = parts.next().and_then(|s| s.parse().ok()),
                Some("first") => first = parts.next().map(str::to_owned),
                Some("yield_due") => yield_due = parts.next().map(|s| s == "1"),
                Some("handler_active") => handler_active = parts.next().map(|s| s == "1"),
                Some("min_preemptions") => {
                    min_preemptions = parts.next().and_then(|s| s.parse().ok())
                }
                Some("sleep") => sleep = parts.next().and_then(|s| s.parse().ok()),
                Some("printed") => printed = parts.next().map(str::to_owned),
                Some("due") => due = parts.next().map(str::to_owned),
                Some("status") => {
                    let name = parts.next().map(str::to_owned);
                    let code = parts.next().and_then(|s| s.parse().ok());
                    if let (Some(name), Some(code)) = (name, code) {
                        statuses.push((name, code));
                    }
                }
                Some("policy") => {
                    let wake = parts.next().map(str::to_owned);
                    let action = parts.next().map(str::to_owned);
                    if let (Some(wake), Some(action)) = (wake, action) {
                        policy.push((wake, action));
                    }
                }
                _ => {}
            }
        }
        let first = first.expect("first");
        let first_status = statuses
            .into_iter()
            .find_map(|(name, code)| (name == first).then_some(code))
            .expect("status");
        let policy_static = policy
            .iter()
            .map(|(wake, action)| {
                let wake = match wake.as_str() {
                    "none" => "none",
                    "timer" => "timer",
                    "touch" => "touch",
                    "mindelay" => "mindelay",
                    other => panic!("wake {other}"),
                };
                let action = match action.as_str() {
                    "returns" => "returns",
                    "drops" => "drops",
                    other => panic!("action {other}"),
                };
                (wake, action)
            })
            .collect();
        Header {
            heap: heap.expect("heap"),
            run: run.expect("run"),
            resumes: resumes.expect("resumes"),
            clock_step: clock_step.expect("clock_step"),
            quanta: quanta.expect("quanta"),
            first_status,
            yield_due: yield_due.expect("yield_due"),
            handler_active: handler_active.expect("handler_active"),
            min_preemptions: min_preemptions.expect("min_preemptions"),
            sleep: sleep.expect("sleep"),
            printed: printed.expect("printed"),
            due: due.expect("due"),
            policy: policy_static,
        }
    }

    fn play(thread: &ScriptThread, replay: &str) {
        let mut lines = replay.lines();
        while let Some(line) = lines.next() {
            let mut parts = line.split_whitespace();
            let command = parts.next().unwrap_or("").to_owned();
            match command.as_str() {
                "enqueue" => {
                    let id: u64 = parts.next().unwrap().parse().unwrap();
                    let result = thread.enqueue(id);
                    assert_eq!(lines.next(), Some(verdict(&result)));
                }
                "sleep" => {
                    let id: u64 = parts.next().unwrap().parse().unwrap();
                    let ready: u64 = parts.next().unwrap().parse().unwrap();
                    let wake = wake(parts.next().unwrap());
                    let result = thread.sleep(id, ready, wake);
                    assert_eq!(lines.next(), Some(verdict(&result)));
                }
                "tick" => {
                    let now: u64 = parts.next().unwrap().parse().unwrap();
                    let schedule = thread.tick(now).unwrap();
                    let running = running_line(&schedule.running);
                    let sleeping = sleeping_line(&schedule.sleeping);
                    assert_eq!(lines.next(), Some(running.as_str()));
                    assert_eq!(lines.next(), Some(sleeping.as_str()));
                }
                "" => {}
                _ => panic!("command {line}"),
            }
        }
    }

    fn verdict(result: &Result<(), ScheduleError>) -> &'static str {
        match result {
            Ok(()) => "ok",
            Err(ScheduleError::Heap | ScheduleError::Run) => "full",
            Err(other) => panic!("schedule {other}"),
        }
    }

    fn wake(name: &str) -> Wake {
        match name {
            "none" => Wake::None,
            "timer" => Wake::Timer,
            "touch" => Wake::Touch,
            "mindelay" => Wake::MinDelay,
            other => panic!("wake {other}"),
        }
    }

    fn running_line(ids: &[u64]) -> String {
        let mut line = String::from("running");
        for id in ids {
            line.push(' ');
            line.push_str(&id.to_string());
        }
        line
    }

    fn sleeping_line(entries: &[Sleeping]) -> String {
        let mut line = String::from("sleeping");
        for entry in entries {
            line.push(' ');
            line.push_str(&entry.id.to_string());
            line.push(' ');
            line.push_str(&entry.ready_on.to_string());
            line.push(' ');
            line.push_str(wake_name(entry.wake));
        }
        line
    }

    fn wake_name(wake: Wake) -> &'static str {
        match wake {
            Wake::None => "none",
            Wake::Timer => "timer",
            Wake::Touch => "touch",
            Wake::MinDelay => "mindelay",
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

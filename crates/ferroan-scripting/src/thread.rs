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
// SPDX-License-Identifier: GPL-3.0-or-later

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
    Action, Hit, Kind, SCRIPT_CHUNK_BYTES, SCRIPT_COMMAND_QUEUE, SCRIPT_REGION_HELD,
    SCRIPT_REGION_START_SLICES, SCRIPT_REZZED, SCRIPT_RUN_QUEUE, SCRIPT_SLEEP_HEAP,
    SCRIPT_THREAD_MAILBOX, hit, refuse,
};
use uuid::Uuid;

use crate::executor::{
    self, CHUNK_BYTES, ExecError, Executor, HostSay, MemoryFault, MemoryGrow, MemoryHost,
    MemoryPair, QuantaRun, QuantaSlice, REGION_START_SLICES, RegionSession, RegionStart,
    admit_source_len, memory_fault, memory_grow, memory_host, memory_pair, run_script,
};
use crate::lane::{
    Lane, LaneClock, LaneCore, LaneFault, LaneMode, LanePark, LaneRegistration, LaneStats,
    parse_request,
};
use crate::stats::{RegionClock, ScriptAccount, ScriptWire};

/// The name set on the script thread.
pub const THREAD_NAME: &str = "ferroan-script";

/// Pending wakes the script thread will hold.
///
/// Phlox's sleep heap has no cap. This is one wake for each of 64 scripts,
/// the same count as Phlox `MAX_EVENT_QUEUE_DEPTH`.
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
    /// over once.
    Says(Vec<HostSay>),
    /// A drive the scheduler ran faulted or the engine refused it. The
    /// session closed with it and is no longer held.
    Fault(String),
}

/// Where a held region-start session's notes go: every drive's says, and a
/// fault the scheduler met. It runs on the script thread, including inside
/// [`ScriptThread::region_start`] while the caller waits for the reply, so
/// it must not wait on the caller or on the region frame: hand the note to
/// a bounded queue and return.
pub type RegionSink = Box<dyn FnMut(RegionNote) + Send>;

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
/// Phlox `WakeEvent`. Only [`Self::None`] returns to the run queue. Timer,
/// touch and the minimum-delay wake leave the heap and are delivered by
/// later rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// A plain sleep. The script returns to the run queue.
    None,
    /// A timer wake. This row does not post `timer`.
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
    /// One fresh region start of a loaded prim's LSL item, kept by `item`.
    /// `run` false is the parcel-paused start: compiled and queued, not run.
    /// `sink` takes every drive's says.
    RegionStart {
        item: Uuid,
        source: Receiver<Vec<u8>>,
        change: i32,
        run: bool,
        sink: RegionSink,
        reply: Sender<Result<RegionStart, ScheduleError>>,
    },
    /// The record of the region-start session `item` keeps, if it is held.
    RegionState {
        item: Uuid,
        reply: Sender<Option<RegionStart>>,
    },
    Grow {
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
    /// Run the default script's `state_entry` and keep `id` counted.
    Rez {
        id: u64,
        source: Receiver<Vec<u8>>,
        lsl: bool,
        deliver: Box<dyn FnOnce(&HostSay) + Send>,
        done: Box<dyn FnOnce(Result<HostSay, RezError>) + Send>,
    },
    /// Stop counting `id`. The reply is whether it was counted.
    Derez {
        id: u64,
        reply: Sender<(bool, ThreadId)>,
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
    /// The pair `llGetRegionFPS` and `llGetRegionTimeDilation` return.
    Clock {
        reply: Sender<(RegionClock, ThreadId)>,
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
    /// The command channel already holds [`COMMAND_QUEUE`] requests.
    Backlog,
    /// The script is still on the sleep heap, or it is waiting after a timer,
    /// touch or minimum-delay wake. [`ScriptThread::tick`] has not made a
    /// plain wake due, and no event has been queued.
    Parked,
    /// The chunk is longer than the executor's byte cap.
    Chunk,
    /// The clock step or the quanta is not a finite value the shim can run.
    Clock,
    /// The slice was still preempted when the resume cap stopped it.
    Resume,
    /// The engine rejected the slice. The text is the shim's message.
    Engine(String),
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
            Self::Backlog => write!(f, "script command queue is at {COMMAND_QUEUE}"),
            Self::Parked => f.write_str("script is not due"),
            Self::Chunk => f.write_str("script chunk is too long"),
            Self::Clock => f.write_str("script clock is not finite"),
            Self::Resume => f.write_str("quanta resume did not finish"),
            Self::Engine(message) => f.write_str(message),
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
}

impl fmt::Display for RezError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rezzed => f.write_str("script is already rezzed"),
            Self::Full => write!(f, "script thread already holds {REZZED} rezzed scripts"),
            Self::Exec(error) => error.fmt(f),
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
        if let Some(entry) = self.sleeping.iter_mut().find(|entry| entry.id == id) {
            entry.pending_event = true;
            return Ok(());
        }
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
        Ok(())
    }

    fn sleep(&mut self, id: u64, ready_on: u64, wake: Wake) -> Result<(), ScheduleError> {
        if wake != Wake::None {
            // Count other reservations, since replacing a wake reuses its slot.
            let reserved = self.waiting.iter().filter(|&&other| other != id).count()
                + self
                    .sleeping
                    .iter()
                    .filter(|e| e.id != id && e.wake != Wake::None)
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
        if let Some(entry) = self.sleeping.iter_mut().find(|entry| entry.id == id) {
            entry.ready_on = ready_on;
            entry.wake = wake;
            self.running.retain(|running| *running != id);
            self.waiting.retain(|waiting| *waiting != id);
            return Ok(());
        }
        if self.sleeping.len() >= SLEEP_HEAP {
            refuse(
                SCRIPT_SLEEP_HEAP,
                Kind::Hard,
                count(SLEEP_HEAP),
                count(self.sleeping.len()).saturating_add(1),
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

    fn tick(&mut self, now: u64) -> Result<Schedule, ScheduleError> {
        while let Some(index) = earliest(&self.sleeping) {
            if now < self.sleeping[index].ready_on {
                break;
            }
            let entry = self.sleeping.remove(index);
            if entry.wake != Wake::None && !entry.pending_event {
                self.waiting.push(entry.id);
                continue;
            }
            self.waiting.retain(|waiting| *waiting != entry.id);
            if self.running.contains(&entry.id) {
                continue;
            }
            if self.running.len() >= RUN_QUEUE {
                self.sleeping.push(entry);
                refuse(
                    SCRIPT_RUN_QUEUE,
                    Kind::Hard,
                    count(RUN_QUEUE),
                    count(self.running.len()).saturating_add(1),
                    "script run",
                );
                return Err(ScheduleError::Run);
            }
            self.running.push(entry.id);
        }
        Ok(self.snapshot())
    }

    fn asleep(&self, id: u64) -> bool {
        self.sleeping.iter().any(|entry| entry.id == id)
    }

    /// The earliest wake on the sleep heap.
    fn next_wake(&self) -> Option<u64> {
        self.sleeping.iter().map(|entry| entry.ready_on).min()
    }

    fn waiting(&self, id: u64) -> bool {
        self.waiting.contains(&id)
    }

    /// Drop a finished or failed script from the scheduler lists.
    fn forget(&mut self, id: u64) {
        self.running.retain(|running| *running != id);
        self.sleeping.retain(|entry| entry.id != id);
        self.waiting.retain(|waiting| *waiting != id);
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
/// `state` is the record the last drive reported.
struct RegionHeld {
    session: RegionSession,
    held_id: u64,
    paused: bool,
    sink: RegionSink,
    state: RegionStart,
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
/// a sleep, back on the run queue for work its slices did not finish, or
/// off both lists once its start finished. A paused session is never put on
/// either. The region sessions' lists hold at most [`REGION_HELD`] entries,
/// which fits both caps, so a refusal here is not reachable; it is reported
/// by the list itself, and the session then waits on the run queue. A drive
/// that left work without sleeping stopped at [`REGION_START_SLICES`]; that
/// delay is reported once per drive as `script.region-start-slices`.
fn schedule_held(host: &mut Host, held_id: u64, paused: bool, state: &RegionStart, now: u64) {
    if paused {
        host.forget(held_id);
    } else if state.lane_parked {
        // A service lane host call parked the script (P4.21): the lane owns
        // the session until the scheduler answers the call, so it is off
        // both the run queue and the sleep heap. The lane's own wake brings
        // it back (the answer reschedules it).
        host.forget(held_id);
    } else if state.sleep > 0.0 {
        let ready = now.saturating_add(sleep_ms(state.sleep));
        if host.sleep(held_id, ready, Wake::None).is_err() {
            let _ = host.enqueue(held_id);
        }
    } else if state.finished {
        host.forget(held_id);
    } else {
        report_slice_cap();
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

/// One drive of the held session `held_id`, the scheduler's timeslice. A
/// paused session is not driven. The drive's says go to the sink once, and
/// the session goes where the drive left it. A sleep's deadline is taken
/// from the thread's clock when this drive returns, not from the pass's
/// start: the pin sets `NextWakeup` from `Clock.Now` at the sleep itself
/// (`LSLSystemAPI.cs` 248, `PhloxExecutionScheduler.cs` 3076), and the
/// drive returns after the sleep call, so the wake is never earlier than
/// the script asked for however long the drives before it ran. A drive
/// that faults or that the engine refuses hands the says it made before
/// the fault to the sink, then the reason, closes the session and leaves
/// the map, as a faulted start leaves nothing held.
fn drive_held(
    lane: &mut Lane,
    started: &mut HashMap<Uuid, RegionHeld>,
    host: &mut Host,
    account: &ScriptAccount,
    held_id: u64,
    epoch: Instant,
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
    match executor::region_continue(&mut held.session, clock) {
        Ok(mut state) => {
            state.paused = false;
            hand_says(&mut held.sink, &state);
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
            if handed {
                // The lane owns the session until the answer resumes it:
                // off both lists, as `schedule_held`'s park branch keeps
                // it. The answer's apply puts it back.
                host.forget(held_id);
                held.state = state;
                return;
            }
            schedule_held(host, held_id, false, &state, region_clock(epoch));
            held.state = state;
        }
        Err(fault) => {
            host.forget(held_id);
            if let Some(mut gone) = started.remove(&item) {
                if !fault.says.is_empty() {
                    (gone.sink)(RegionNote::Says(fault.says));
                }
                (gone.sink)(RegionNote::Fault(fault.error.to_string()));
            }
            lane.forget(item);
        }
    }
}

/// The region sessions' share of the pin's `DoWork`: wake the sleepers due
/// at `now` (`CheckSleepingScripts`), then give every session that was
/// runnable one drive, in run-queue order (`DoTimeslices`). A session its
/// drive left runnable joins the back of the queue for the next pass. The
/// wake check reads the clock once at the pass's start, as
/// `CheckSleepingScripts` does; each drive reads it again for its own
/// sleep's deadline.
fn region_work(
    lane: &mut Lane,
    started: &mut HashMap<Uuid, RegionHeld>,
    host: &mut Host,
    account: &ScriptAccount,
    epoch: Instant,
) {
    // The lists hold at most `REGION_HELD`, so a full run queue is not
    // reachable; a refusal is reported by the list and retried next pass.
    let _ = host.tick(region_clock(epoch));
    let runnable = std::mem::take(&mut host.running);
    for held_id in runnable {
        drive_held(lane, started, host, account, held_id, epoch);
    }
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
                let now = region_clock(epoch);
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

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn from_exec(error: ExecError) -> ScheduleError {
    match error {
        ExecError::Chunk => ScheduleError::Chunk,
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

    /// Run the resize source on this thread. The source is a fixture
    /// measurement input from `fixtures/script-memory`, not external text;
    /// see [`Self::submit_source`] for why a source cannot stall the thread.
    pub fn memory_grow(&self, source: &[u8]) -> Result<MemoryGrow, ExecError> {
        self.submit_source(source, |source, reply| Command::Grow { source, reply })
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

    /// Rez one default script: run its `state_entry` on this thread, then
    /// keep `id` counted in `ActiveScripts` until [`Self::derez`].
    ///
    /// The call returns once the command queue has accepted the request and
    /// the source is copied. It does not wait for the script. `deliver` sees
    /// the say on this thread, and `done` receives the result there after it.
    /// The run is one event, and its elapsed time is measured on this thread.
    /// A source the engine refuses adds no event and `id` is not kept.
    pub fn rez_script<D, F>(
        &self,
        id: u64,
        source: &[u8],
        lsl: bool,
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
    /// The started instance is kept by `item` until the thread stops or the
    /// script faults, as the pin keeps the interpreter in `m_AllScripts`;
    /// `ActiveScripts` does not count it. The length is checked before the
    /// source is copied onto that thread, and the copy waits until the
    /// command queue accepts the request. The thread already holding `item`,
    /// or holding [`REGION_HELD`] sessions, is refused before the engine
    /// opens the source.
    pub fn region_start(
        &self,
        item: Uuid,
        source: &[u8],
        change: i32,
        run: bool,
        sink: RegionSink,
    ) -> Result<RegionStart, ScheduleError> {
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
        let (reply, rx) = mpsc::channel();
        let (body_tx, body_rx) = mpsc::channel();
        self.submit(Command::RegionStart {
            item,
            source: body_rx,
            change,
            run,
            sink,
            reply,
        })?;
        body_tx
            .send(owned_source(source))
            .map_err(|_| ScheduleError::Closed)?;
        rx.recv().map_err(|_| ScheduleError::Closed)?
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

    /// Stop counting `id`. False when it was not counted.
    pub fn derez(&self, id: u64) -> Result<bool, StatsError> {
        let (reply, rx) = mpsc::channel();
        self.submit_stats(Command::Derez { id, reply })?;
        let (removed, _) = rx.recv().map_err(|_| StatsError::Closed)?;
        Ok(removed)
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
        self.submit_stats(Command::Clock { reply })?;
        let (clock, _) = rx.recv().map_err(|_| StatsError::Closed)?;
        Ok(clock)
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
    let mut rezzed: HashSet<u64> = HashSet::new();
    let mut started: HashMap<Uuid, RegionHeld> = HashMap::new();
    let mut next_held = 1u64;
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
    loop {
        // The pin's master scheduler loop (`PhloxMasterScheduler.cs`
        // `WorkLoop`): the lane step first — the deadline sweep and the
        // guarded apply, as `WorkLoop` runs
        // `ProcessServiceDeadlines`/`ProcessSyscallReturns` before its work
        // pass — then the due work, then round again at once while a session
        // is runnable, otherwise wait for a command or the earliest wake. A
        // command is taken between passes, so a busy script does not shut
        // the thread's callers out.
        lane_step(&mut lane, &mut started, &mut region_host, epoch);
        region_work(&mut lane, &mut started, &mut region_host, &account, epoch);
        // The pin waits at most the earliest of the next sleep wake and the
        // earliest service deadline (`PhloxMasterScheduler.cs` 1377,
        // `EarliestServiceDeadline` 1219-1226). The fold holds only while
        // the lane clock shares the sessions' monotonic basis; the
        // test-injected clock is moved by hand and stepped with `LaneStep`.
        let deadline_wake = if lane.clock_is_monotonic() {
            let now = region_clock(epoch);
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
            Command::RegionStart {
                item,
                source,
                change,
                run,
                mut sink,
                reply,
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
                            match executor::region_open(&source, change, run, clock) {
                                Ok((mut session, mut state)) => {
                                    let held_id = next_held;
                                    next_held = next_held.wrapping_add(1);
                                    state.paused = !run;
                                    hand_says(&mut sink, &state);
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
                                        schedule_held(
                                            &mut region_host,
                                            held_id,
                                            !run,
                                            &state,
                                            region_clock(epoch),
                                        );
                                        started.insert(
                                            item,
                                            RegionHeld {
                                                session,
                                                held_id,
                                                paused: !run,
                                                sink,
                                                state: state.clone(),
                                            },
                                        );
                                        Ok(state)
                                    }
                                }
                                Err(fault) => {
                                    // The says the first drive made before
                                    // the fault are handed on once, then
                                    // the fault is the start's answer.
                                    if !fault.says.is_empty() {
                                        sink(RegionNote::Says(fault.says));
                                    }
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
            Command::RegionState { item, reply } => {
                let _ = reply.send(started.get(&item).map(|held| held.state.clone()));
            }
            Command::Rez {
                id,
                source,
                lsl,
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
                match timed_run(&mut account, &source, lsl) {
                    Ok(say) => {
                        rezzed.insert(id);
                        deliver(&say);
                        done(Ok(say));
                    }
                    Err(error) => done(Err(RezError::Exec(error))),
                }
            }
            Command::Derez { id, reply } => {
                note(&ran);
                let _ = reply.send((rezzed.remove(&id), std::thread::current().id()));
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
            Command::Clock { reply } => {
                note(&ran);
                let clock = RegionClock {
                    sim_fps: account.region_fps(),
                    time_dilation: account.region_time_dilation(),
                };
                let _ = reply.send((clock, std::thread::current().id()));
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
                lane_step(&mut lane, &mut started, &mut region_host, epoch);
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
            Command::Grow { source, reply } => {
                let value = match source.recv() {
                    Ok(source) => memory_grow(&source),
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
                let _ = reply.send(host.tick(now));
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

    #[test]
    fn an_oversize_quanta_is_refused_before_it_is_queued() {
        let thread = ScriptThread::start().unwrap();
        let source = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = thread.run_quanta(&source, 0.001, 0.005).unwrap_err();
        assert!(matches!(error, ScheduleError::Chunk));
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

    /// The longest a test waits for the scheduler loop to hand over a note.
    const NOTE_WAIT: Duration = Duration::from_secs(20);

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

    /// The first `count` says the sink was handed, in order.
    fn collect_says(notes: &Receiver<RegionNote>, count: usize) -> Vec<HostSay> {
        let mut says = Vec::new();
        while says.len() < count {
            match notes.recv_timeout(NOTE_WAIT) {
                Ok(RegionNote::Says(more)) => says.extend(more),
                Ok(RegionNote::Fault(fault)) => panic!("the session faulted: {fault}"),
                Err(error) => panic!("only {} says arrived: {error}", says.len()),
            }
        }
        says
    }

    /// Nothing more reaches the sink: every say was handed over once.
    fn assert_quiet(notes: &Receiver<RegionNote>) {
        if let Ok(note) = notes.recv_timeout(Duration::from_millis(100)) {
            panic!("an extra note reached the sink: {note:?}");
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
                REGION_START_BOTH,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
                REGION_START_ENTRY_ONLY,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
                    source,
                    executor::CHANGED_REGION_START,
                    true,
                    collect(),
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
            .region_start(item, source, executor::CHANGED_REGION_START, true, sink)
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
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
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
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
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
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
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
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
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
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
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
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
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
                source,
                executor::CHANGED_REGION_START,
                true,
                sink,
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
                    source.as_bytes(),
                    executor::CHANGED_REGION_START,
                    true,
                    sink,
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
    /// holds it, the injected clock passes the deadline, and one lane step
    /// answers every one of them. Each resumed script says one message and the
    /// sink is a one-place channel the test does not read yet, so the script
    /// thread stops inside the drive with the wakes still queued — the state the
    /// first caller meets. Three reserved commands then go in at once and all
    /// three must be accepted.
    #[test]
    fn a_deadline_sweep_does_not_crowd_out_a_reserved_command() {
        use crate::lane::{LaneAnswer, LaneClock, LaneKind, LaneOutcome, LaneRegistration};
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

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
                .region_start(item(id), source, executor::CHANGED_REGION_START, true, sink)
                .expect("the parked start opens");
        }
        // The deadline the lane publishes and the recording matches: 35 s
        // (`ServiceCallTimeoutMs` 199), as a literal so a constant moved on both
        // sides at once does not move the test with it.
        cell.store(35_000, Ordering::SeqCst);
        let swept = thread.lane_step().expect("the lane steps");
        assert_eq!(swept.service_timeout_ms, 35_000);
        assert_eq!(
            swept.sweep_posts,
            u64::try_from(held).expect("the held count fits a u64"),
            "the sweep did not answer every expired call"
        );
        assert_eq!(swept.outstanding, 0, "the sweep left calls outstanding");

        // Three reserved commands go in while the script thread is stopped inside
        // the drive. The wait is not a race window: the thread cannot leave the
        // blocked note send until the test receives, so all three senders reach
        // `try_send` against the wakes the sweep queued, and three is one more
        // than the channel has room for beside 64 uncoalesced wakes.
        let accepted = std::thread::scope(|scope| {
            let mut senders = Vec::new();
            for _ in 0..3 {
                senders.push(scope.spawn(|| thread.lane_stats().is_ok()));
            }
            std::thread::sleep(Duration::from_millis(200));
            // Let the drive finish, so an accepted command can be answered.
            while note_rx.recv_timeout(Duration::from_millis(50)).is_ok() {}
            senders
                .into_iter()
                .map(|sender| sender.join().expect("the sender thread panicked"))
                .collect::<Vec<bool>>()
        });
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
                REGION_START_WITH_REZ,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
                REGION_START_BOTH,
                executor::CHANGED_REGION_START,
                false,
                none(),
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

    #[test]
    fn a_region_start_refuses_a_source_the_engine_refuses() {
        let mut thread = ScriptThread::start().unwrap();
        let error = thread
            .region_start(
                item(5),
                b"this is not LSL",
                executor::CHANGED_REGION_START,
                true,
                none(),
            )
            .unwrap_err();
        assert!(matches!(error, ScheduleError::Engine(_)), "{error}");
        // The refused start left nothing held: the session closed with the
        // refusal.
        assert!(thread.region_state(item(5)).unwrap().is_none());
        let paused = thread
            .region_start(
                item(6),
                b"this is not LSL",
                executor::CHANGED_REGION_START,
                false,
                none(),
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
                &source,
                executor::CHANGED_REGION_START,
                true,
                none(),
            )
            .unwrap_err();
        assert!(matches!(error, ScheduleError::Chunk));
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
                REGION_START_ENTRY_ONLY,
                executor::CHANGED_REGION_START,
                true,
                none(),
            )
            .unwrap();
        let kept = thread.region_state(item(8)).unwrap();
        assert!(kept.is_some(), "the started script stays held");
        assert!(kept.unwrap().finished);
        let again = thread.region_start(
            item(8),
            REGION_START_ENTRY_ONLY,
            executor::CHANGED_REGION_START,
            true,
            none(),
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
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
            .region_start(item(10), source, executor::CHANGED_REGION_START, true, sink)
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
            .region_start(item(13), source, executor::CHANGED_REGION_START, true, sink)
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
            .region_start(item(14), source, executor::CHANGED_REGION_START, true, sink)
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
                REGION_START_BOTH,
                executor::CHANGED_REGION_START,
                false,
                sink,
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
                busy,
                executor::CHANGED_REGION_START,
                true,
                busy_sink,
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
            .region_start(item(17), source, executor::CHANGED_REGION_START, true, sink)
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
            .region_start(item(18), source, executor::CHANGED_REGION_START, true, sink)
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
            .region_start(item(19), source, executor::CHANGED_REGION_START, true, sink)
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
                executor::region_open(source, executor::CHANGED_REGION_START, true, clock).unwrap();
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
                sink: slow_sink,
                state: slow_state,
            },
        );
        started.insert(
            item(41),
            RegionHeld {
                session,
                held_id: 2,
                paused: false,
                sink,
                state,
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
        region_work(&mut lane, &mut started, &mut host, &account, epoch);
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
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
                    source,
                    executor::CHANGED_REGION_START,
                    false,
                    none(),
                )
                .unwrap_or_else(|error| panic!("start {id} refused: {error}"));
        }
        let error = thread
            .region_start(
                item(2_000),
                source,
                executor::CHANGED_REGION_START,
                false,
                none(),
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
                source,
                executor::CHANGED_REGION_START,
                true,
                none(),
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
        assert!(matches!(worker.memory_grow(&huge), Err(ExecError::Chunk)));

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

// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.ScriptEngine.YEngine/MMRScriptTokenize.cs
//   Source/OpenSim.Region.ScriptEngine.YEngine/MMRScriptObjCode.cs
//   Source/OpenSim.Region.ScriptEngine.YEngine/MMRScriptCodeGen.cs
//   Source/OpenSim.Region.ScriptEngine.YEngine/MMRScriptCompValu.cs
//   Source/OpenSim.Region.ScriptEngine.YEngine/MMRScriptReduce.cs
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstAbstract.cs
//     SendArrays, RecvArrays, SendObjValue, RecvObjValue and String2SysType
//   Source/OpenSim.Region.ScriptEngine.Shared/LSL_Types.cs
//     list.Size
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRHeapTracker.cs
//     HeapTrackerObject.Size
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! YEngine token stream, source hash, object-file header, global slots and
//! the MigrateOut value codec.
//!
//! [`assign_global_slots`] gives an ordinary global the slot `globalVarNames`
//! records. [`read_migrate_arrays`] reads the eleven arrays `SendArrays`
//! writes, and [`MigrateArrays::get`] returns the value at one of those slots.
//! [`MigrateReader`] keeps one reference table across an earlier value and the
//! arrays. [`MigrateWriter`] writes those arrays back: `SendObjValue` and
//! `SendArrays` over the same two tables, without stack frames. [`ScriptThread`] starts one script thread and joins it. That
//! thread opens [`Executor`] and runs its one chunk. A full mailbox refuses
//! that chunk before it is copied. [`ScriptThread::run_script`]
//! runs the default script on that thread, and
//! [`ScriptThread::run_script_says`] runs it while recording every `ll.Say`
//! line it makes, and [`ScriptThread::region_start`] opens one fresh region
//! start of a loaded prim's LSL item there too and keeps that instance by
//! item id, as the pin keeps its interpreter. The thread drives those
//! sessions itself, as the pin's master scheduler loop does: a sleep parks
//! the session on the thread's own sleep heap, unfinished work goes back on
//! its own run queue, a parcel-paused session is never driven, every drive's
//! says go to the session's [`RegionSink`] once, and
//! [`ScriptThread::region_state`] reads the last drive's record. A fired
//! timer wake posts the session's `timer` event (P4.6),
//! [`ScriptThread::post_listen`] posts a listen event to a held session,
//! [`ScriptThread::session_state`] reads the timer state back, and
//! [`ScriptThread::set_region_clock`] freezes the clock for verification. A
//! command is refused once 64 are already waiting, and the source is copied
//! only after the queue accepts it. An evaluation, the default script and a
//! region start use that same refusal. A preempted
//! script counts toward the run queue, and a resume waits until that script
//! is not still asleep. A sleep leaves the run queue and returns when the
//! injected wake passes.
//! [`ScriptThread::run_quanta`] runs one slice on that thread.
//! With the crate's `conformance` feature on, `ScriptThread::run_conformance`
//! runs one conformance script on that thread through the shim's test-only
//! host and records the script's last returned value (P4.28a1, P4.28a2,
//! P4.28a5); the `ConformanceCase` argument carries the pinned case whose
//! registrations the run adds (P4.28a4, P4.28a5), and
//! `set_conformance_coroutine_finally` sets the process-wide
//! coroutine-finally flag the pinned suite's second require configuration
//! runs under (P4.28a3). The record is private:
//! `ConformanceRun::passes` is the verdict, the comparison the pinned suite
//! makes, which reads the value up to its first NUL byte, and
//! `ConformanceRun::value` hands out the whole record for a probe. The
//! default library carries neither the command nor the native entries, and
//! neither does that type.
//! [`EventQueue`] holds 64 events, drops the next ordinary one, and takes the
//! oldest first.
//! Refusals stand at the native boundary (Q255). A memory grow request past
//! [`MEMORY_LIMIT_BYTES`] is carried through to the boundary operation:
//! [`ScriptThread::memory_grow`] refuses it at the entry, before the source is
//! copied, and the wrapper refuses it again before the memory call. A clock
//! pair that holds a NaN or an infinity is refused by [`ScriptThread::run_script`]
//! before the native call. A queue post past a cap is dropped by [`EventQueue`].
//! The `script-fuzz` binary reads one input from stdin within the [`CHUNK_BYTES`]
//! bound, refuses an oversize input before dispatch, drives these refusals, and
//! restricts its own eval case to bounded straight-line arithmetic; `cargo xtask
//! check` compiles it.
//! The memory account runs on that thread. Ordinary evaluation installs the
//! memory functions, and the mailbox copies a source only after its one slot
//! is free. The script stats account runs there too:
//! [`ScriptThread::rez_script`] times the default script's `state_entry` and
//! keeps it counted, and [`ScriptThread::report`] writes `ActiveScripts`,
//! `ScriptMS` and `ScriptEps`.
//! [`OsslGate`] reads the `[OSSL]` keys the way the pin's `OsslGate.cs`
//! does: the master switch, the threat maximum, and the `Allow_` and
//! `Creators_` lines. A denied call carries the pin's exact text; the `os*`
//! bodies that throw it are later rows, and this row's [`NoWorld`] grants no
//! role token.
//! Unsafe is allowed only in the executor module.

#![deny(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod codec;
mod error;
mod events;
#[allow(unsafe_code)]
mod executor;
mod functions;
mod json;
mod lane;
mod link_message;
mod mindelay;
mod number;
mod object;
mod ossl_gate;
mod permissions;
mod routing;
mod scene;
mod sensors;
mod slots;
mod snapshot;
mod stats;
mod thread;
mod throttles;
mod timers;
mod tokenize;
mod write;

// The `script.replace-chars` refusal counter is process-global, and two
// tests drive a refusal past that cap: the entry test in `functions` and
// the engine-path test in `executor`. Each holds this lock across the
// read-call-read of the counter, so the delta either asserts is its own
// and neither can be moved by the other's refusal. A poisoned hold is
// taken as it stands: the test that panicked under it has already failed,
// and the next one still gets its own delta.
#[cfg(test)]
static REPLACE_REFUSAL_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
fn hold_replace_refusal_lock() -> std::sync::MutexGuard<'static, ()> {
    REPLACE_REFUSAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub use codec::{MigrateArrays, MigrateReader, Value, Values, migrate_text, read_migrate_arrays};
pub use executor::{
    ASSET_BYTES, CHANGED_REGION_START, CHUNK_BYTES, DEFAULT_MEMORY_LIMIT, ExecError, Executor,
    HeadOutcome, HostSay, HostScriptRun, MEMORY_LIMIT_BYTES, MemoryFault, MemoryGrow, MemoryHost,
    MemoryPair, PERMS_EVENTS, PERMS_KEY_BYTES, PERMS_SAYS, PERMS_SLICES, PermsRun, QUANTA_RESUMES,
    QuantaRun, RanEvent, RegionStart, SAY_LIST_BYTES, SAY_LIST_COUNT, START_SAY_BYTES, START_SAYS,
    STATE_BYTES, admit_asset_len, admit_memory_grow, admit_source_len, admit_state_len,
};
#[cfg(feature = "conformance")]
pub use executor::{ConformanceCase, ConformanceRun, set_conformance_coroutine_finally};
/// The golden-fixture harness over the engine's `restoreState`: test-only,
/// behind the crate's `golden-fixtures` feature, so an ordinary library
/// consumer has no off-thread entry to the engine (D6 keeps it on the
/// script thread). [`ScriptThread`] reaches the saved-thread entries through
/// its own command loop.
#[cfg(feature = "golden-fixtures")]
pub use executor::{
    EVENT_MOVING_START, RUN_FAULT, RUN_NOT_RUN, RUN_OK, RUN_PREEMPTED, RUN_REFUSED,
    RUN_STATE_CHANGE, SavedRegisters, SavedRun, SavedThread,
};

pub use error::Failure;
pub use events::{
    EVENT_QUEUE_DEPTH, EVENT_RETAIN, EventQueue, ListenPost, OTHER_ANSWER_LIMIT,
    POST_MESSAGE_BYTES, POST_NAME_BYTES, PostRef, Posted, PostedQueue, SessionPost,
};
pub use functions::{
    IW_FORMAT_OVER_LIMIT_SHOUT, IwFormatOutcome, IwInt, IwList, IwListError, IwParseError,
    LslValue, iw_format_string_with, iw_list_includes_elements, iw_list_remove_duplicates,
    iw_list_remove_elements, iw_match_list, iw_parse_string2_list, iw_reverse_list,
    os_format_string,
};
pub use json::{
    Element, JSON_ARRAY, JSON_DEPTH, JSON_FALSE, JSON_INVALID, JSON_NULL, JSON_NUMBER, JSON_OBJECT,
    JSON_STRING, JSON_TRUE, JsonThrow, Specifier, json_2_list, json_get_value, json_value_type,
};
pub use lane::{
    ASYNC_WORKERS, LaneAnswer, LaneArg, LaneBody, LaneEvent, LaneFault, LaneKind, LaneMode,
    LaneOutcome, LaneRegistration, LaneStats, SERVICE_CALL_THREADS, SERVICE_CALL_TIMEOUT_MS,
    SERVICE_THREAD_IDLE_MS,
};
pub use object::{Global, HEADER_STRING, Header, OBJECT_BYTES, VERSION, read_header};
pub use ossl_gate::{
    CallContext, ItemFacts, LandFacts, NoWorld, OSSL_FUNCTION_BYTES, OSSL_FUNCTIONS,
    OSSL_LIST_ENTRIES, OsslConfigError, OsslError, OsslGate, OsslWorld, ThreatLevel,
};
pub use routing::{
    Engine, EngineLayout, REFUSAL_REASON_BYTES, Refusal, RezRouting, StartRouting,
    YENGINE_ONLY_ROUTE, choice_from_flags, header_engine, refuse_yengine_only,
    refuse_yengine_only_if, resolve_engine, yengine_only,
};
pub use scene::{
    ListValue, SceneAnswer, SceneArgs, SceneBridge, SceneCall, SceneOwner, SceneValue,
};
/// The scene-call function ids (Q432c), generated from the binding markers
/// by build.rs from the one scan the pure ids and the shim's enums come
/// from. The region frame's scene-call handler matches on these, and the
/// generated dispatch in the executor module reads them through the same
/// module, so the frame and the shim cannot drift from the markers.
pub mod scene_ids {
    include!(concat!(env!("OUT_DIR"), "/ferroan_scene_ids.rs"));
}
pub use slots::{GlobalArray, assign_global_slots};
pub use snapshot::{SNAPSHOT_BYTES, snapshot_globals};
pub use stats::{
    FrameTicks, PHYSICS_STEP_MS, REGION_OBJECT_CAPACITY, RegionClock, RegionInputs, RegionReport,
    STATS_ID_ACTIVE_SCRIPTS, STATS_ID_SCRIPT_EPS, STATS_ID_SCRIPT_MS, ScriptInputs, ScriptWire,
    VIEWER_SLOT_ACTIVE_PRIM, VIEWER_SLOT_ACTIVE_SCRIPTS, VIEWER_SLOT_AGENT_UPDATES,
    VIEWER_SLOT_AGENTS, VIEWER_SLOT_CHILD_AGENTS, VIEWER_SLOT_PHYSICS_FPS,
    VIEWER_SLOT_PHYSICS_STEP_MS, VIEWER_SLOT_SCRIPT_EPS, VIEWER_SLOT_SCRIPT_MS,
    VIEWER_SLOT_SIM_FPS, VIEWER_SLOT_TIME_DILATION, VIEWER_SLOT_TOTAL_PRIM,
    VIEWER_SLOT_UNACKED_BYTES, VIEWER_STAT_IDS, script_sim_stats_packet, script_stat_blocks,
    script_stats, sim_stats_message,
};
pub use thread::{
    DEBUG_CHANNEL, MIN_TIMER_INTERVAL_SECONDS, PERMS_SESSIONS, REGION_HELD, REGION_PUMP_DRIVES,
    REGION_PUMP_PASSES, REZZED, RUN_QUEUE, RegionNote, RegionPump, RegionSink, RezError, RunState,
    SLEEP_HEAP, SavedScript, Schedule, ScheduleError, ScriptThread, SessionState, Sleeping,
    StatsError, THREAD_NAME, TICK_FREQUENCY, ThreadError, Wake,
};
pub use throttles::{EngineThrottleError, EngineThrottles};
pub use tokenize::{
    MAX_NAME_LEN, MAX_STRING_LEN, SOURCE_CHARS, Stream, Token, source_hash, tokenize,
};
pub use write::{ArrayData, Encode, ListData, MigrateWriter, write_migrate_arrays};

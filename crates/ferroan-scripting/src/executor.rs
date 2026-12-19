// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The C interface over `Executor`.
//!
//! One value owns one environment. [`Executor::eval`] runs one Luau chunk and
//! returns the integer that chunk returns. A second chunk is refused. The
//! script thread opens that value and is the only thread that calls `eval`.
//! [`run_script`] runs one default script on that thread and records `ll.Say`.
//! That open installs the memory functions, so `ll.GetMemoryLimit` is 131072.
//! The default-script run installs them beside `ll.Say`, and the three JSON
//! getters of P4.F2.6 beside those. The shim calls the `ferroan_json_*`
//! entries below for the getters: they marshal the Lua values, run the `json`
//! module's functions, and free the blocks the entries write.
//! [`region_open`] opens one fresh region start of a loaded prim's LSL item
//! and keeps the instance: `state_entry`, then `changed(CHANGED_REGION_START)`
//! only when the state has `changed()`, with each drive's says. A
//! state change commits and runs the new state's entry, and a sleep parks the
//! script until [`region_continue`] drives it again.
//! Used and free memory are read from an instantiated script. The memory
//! account runs on that thread: one source, its own environment,
//! then free.
//! [`run_quanta`] runs one Luau slice on that thread. The thread parks a
//! sleep and wakes it.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::ffi::CStr;
use std::fmt;
use std::marker::PhantomData;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use uuid::Uuid;

use crate::ossl_gate::{GateFacts, NoWorld, OsslGate, ThreatLevel};

use crate::scene::{
    EncodedElement, ListValue, RawElement, SceneAnswer, SceneArgs, SceneBridge, SceneCall,
    SceneExpect, SceneOwner, SceneValue, SessionId,
};
use ferroan_diag::{
    Action, Hit, Kind, SCRIPT_ASSET_BYTES, SCRIPT_CHAT_BYTES, SCRIPT_CHUNK_BYTES,
    SCRIPT_CLOCK_FINITE, SCRIPT_FORMAT_BYTES, SCRIPT_JSON_BYTES, SCRIPT_LANE_ANSWER_BYTES,
    SCRIPT_LANE_EVENT_BYTES, SCRIPT_LANE_EVENTS, SCRIPT_LISTEN_PER_SCRIPT, SCRIPT_MEMORY_GROW,
    SCRIPT_PERLIN_OCTAVES, SCRIPT_PERMS_EVENTS, SCRIPT_PERMS_KEY, SCRIPT_PERMS_SAYS,
    SCRIPT_PERMS_SLICES, SCRIPT_QUANTA_RESUMES, SCRIPT_REGEX_KILL_BYTES, SCRIPT_RESTORED_MEMORY,
    SCRIPT_SAY_LIST, SCRIPT_SCENE_KEY_BYTES, SCRIPT_SNAPSHOT_BYTES, SCRIPT_SNAPSHOT_DEPTH,
    SCRIPT_SNAPSHOT_PARSE_BYTES, SCRIPT_START_SAYS, SCRIPT_STAT_DIGITS, SCRIPT_STATE_BYTES,
    SCRIPT_URL_ANSWER, SCRIPT_URL_EVENTS, drop_bound, hit, refuse,
};
#[cfg(feature = "conformance")]
use ferroan_diag::{
    SCRIPT_CONFORMANCE_MEMORY_BYTES, SCRIPT_CONFORMANCE_NAME, SCRIPT_CONFORMANCE_RECURSION_DEPTH,
    SCRIPT_CONFORMANCE_RESULT, SCRIPT_CONFORMANCE_RUN_MILLISECONDS,
};

/// Bytes one chunk may contain.
///
/// The executor takes a sized buffer and does not cap it. This is the bound
/// on that buffer. `FERROAN_EXECUTOR_CHUNK_BYTES` in `ferroan_executor.h` is
/// the same number.
pub const CHUNK_BYTES: u64 = 1_048_576;

/// The shim's `err` buffer: the capacity every shim call writes its
/// diagnostic into, the trailing NUL included.
/// `crate::routing::REFUSAL_REASON_BYTES` ties to this number, so the
/// refusal bound and the buffer it restates cannot drift.
pub(crate) const ERR_BYTES: usize = 512;

/// Bytes one snapshot parse may charge its element and entry counts against.
///
/// The shim's parsed values cost far more than the blob bytes that name them,
/// so the shim charges every count against this budget before it allocates
/// and reports the crossing charge on `script.snapshot-parse-bytes`.
/// `SNAPSHOT_PARSE_BUDGET` in `src/executor.cpp` is the same number.
pub(crate) const SNAPSHOT_PARSE_BUDGET: usize = 64 * 1024 * 1024;

/// List levels the shim's snapshot parser accepts.
///
/// The shim refuses a value nested past this depth and hands back the depth
/// the blob nested to, reported on `script.snapshot-depth`.
/// `SNAPSHOT_DEPTH` in `src/executor.cpp` is the same number, and the
/// encoder's own nesting refusal is the same count: the shim accepts exactly
/// what the encoder can emit.
pub(crate) const SNAPSHOT_DEPTH: usize = 64;

/// Refuse a source longer than [`CHUNK_BYTES`] and report it on
/// `script.chunk-bytes`. A caller checks this before it copies the source.
pub fn admit_source_len(len: usize) -> Result<(), ExecError> {
    let len = u64::try_from(len).unwrap_or(u64::MAX);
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
    Ok(())
}

/// Bytes one saved thread payload may carry, saved out and restored in.
///
/// The engine's `serializeState` writes the payload and `restoreState` reads
/// one, and neither caps the size: the engine materialises a save in an
/// uncapped `std::string` and reads a restore buffer at the length it is
/// handed. This is the bound on both directions, so a payload Ferroan saves
/// is one Ferroan reads back. The shim enforces it on both sides — the
/// restore entries refuse their input lengths, and the two save entries
/// refuse a serialised payload past the cap before they write the length or
/// copy — and the caller here refuses again on the lengths it is handed.
/// `FERROAN_EXECUTOR_STATE_BYTES` in `ferroan_executor.h` is the same
/// number.
pub const STATE_BYTES: u64 = 8_388_608;

/// Bytes one restored asset (compiled bytecode) may carry.
///
/// The asset the restore path builds the image from is bounded here before
/// the engine reads its header. `FERROAN_EXECUTOR_ASSET_BYTES` in
/// `ferroan_executor.h` is the same number.
pub const ASSET_BYTES: u64 = 8_388_608;

/// The engine's default memory limit: the most one restored script may hold.
///
/// `kDefaultMemoryLimit` at the pinned slua (`Executor/include/Luau/Executor.h`
/// 24, 131,072 bytes). The engine's `restoreState` applies the payload's own
/// limit with `setMemoryLimitUnsafe` and refuses only 0 and above
/// `INT32_MAX` (`Executor/src/Script.cpp` 845–847, 887), so a stored or
/// crossing payload — outside input — can carry a heap of up to 2 GiB.
/// Ferroan's runtime never allows more than the default: `ll.SetMemoryLimit`
/// accepts only it, and the engine's `setMemoryLimit` cannot raise a limit
/// at or below it (`Script.cpp` 1163–1174). Both restore entries refuse a
/// restored session above this bound before the handle is handed over, and
/// report it on `script.restored-memory` with the payload's own limit.
pub const DEFAULT_MEMORY_LIMIT: i64 = 131_072;

/// Refuse a saved payload or a restored asset past its cap and report it on
/// `script.state-bytes` or `script.asset-bytes`. A caller checks this before
/// it copies the bytes; the shim checks the same caps again before the
/// engine reads them.
fn admit_saved_len(len: usize, state: bool) -> Result<(), ExecError> {
    let len = u64::try_from(len).unwrap_or(u64::MAX);
    let (cap, id, route) = if state {
        (STATE_BYTES, SCRIPT_STATE_BYTES, "script.saved-state")
    } else {
        (ASSET_BYTES, SCRIPT_ASSET_BYTES, "script.restore-asset")
    };
    if len > cap {
        refuse(id, Kind::Hard, cap, len, route);
        return Err(ExecError::Saved);
    }
    Ok(())
}

/// Refuse a source or a saved payload past its cap, the state half of
/// [`admit_saved_len`].
pub fn admit_state_len(len: usize) -> Result<(), ExecError> {
    admit_saved_len(len, true)
}

/// Refuse a restored asset past its cap, the asset half of
/// [`admit_saved_len`].
pub fn admit_asset_len(len: usize) -> Result<(), ExecError> {
    admit_saved_len(len, false)
}

/// Says one drive of a region-start session hands out, and the message bytes
/// between them.
///
/// Each drive's says leave the shim once, in the drive's outbox, and the
/// next drive starts with it empty. The outbox stops at either cap and
/// reports itself truncated; the script's events still ran. The pin caps one
/// chat message at 1,024 bytes (`LSLSystemAPI.cs` `CapChatBytes`), so the
/// byte cap is 128 full messages at that cap, and both bounds are Ferroan's
/// own. The pin's per-script memory budget is the same number
/// (`MemoryInfo.MAX_MEMORY` 0x20000, `Source/InWorldz.Phlox/VM/MemoryInfo.cs`
/// 26) without being where this one comes from: that budget is the script's
/// heap, and this outbox is the shim's own packed buffer. The say count
/// doubled from 64 at Q476: the pin's own recorded animation script says 95
/// times inside one region-start drive, which the pin delivers whole and the
/// 64-say outbox would have cut, and the bound is Ferroan's own - the pin
/// caps no say count at a region start. `FERROAN_EXECUTOR_START_SAYS` and
/// `FERROAN_EXECUTOR_START_SAY_BYTES` in `ferroan_executor.h` are the same
/// numbers.
pub const START_SAYS: usize = 128;
pub const START_SAY_BYTES: usize = 131_072;

/// Slices one drive of a held region-start session runs, each a window of
/// interpreter work on the engine's work clock, before the rest of the
/// start goes back to the run queue. The pin's scheduler gives each script
/// `SCRIPT_TIMESLICE` (8) interpreter ticks a pass
/// (`PhloxExecutionScheduler.cs` 66-69, `DoTimeslices`), and since Q630a
/// the SLua engine's windows are bounded the same way — by safepoint reads
/// of a clock that advances per read (`kRegionStartWorkQuanta` in
/// `executor.cpp`) — instead of by charged wall time, so a drive's answer
/// no longer depends on how slow the host is. A drive that stops here is
/// reported as the `script.region-start-slices` delay. The same count is
/// `FERROAN_EXECUTOR_REGION_START_SLICES` in `ferroan_executor.h`.
pub const REGION_START_SLICES: u32 = 8;

/// Dataserver events one session's lane event queue holds. The pin queues
/// every dataserver event its script posts to the script's own event queue,
/// and that queue holds 64, dropping an incoming ordinary event when full
/// (`EventQueue`; the lane's events arrive through `PostDataserverEvent`).
/// An event arriving past this cap is dropped and reported on
/// `script.lane-events`. The same count is `FERROAN_EXECUTOR_LANE_EVENTS`
/// in `ferroan_executor.h`.
pub const LANE_EVENTS: usize = 64;

/// Bytes one piece of a lane answer may hold: the answer's value, a
/// dataserver event's query key and its answer text.
///
/// The pin caps no piece of a deferred call's answer and carries it by
/// reference: `SyscallContext.Result` is a plain `object`
/// (`SyscallContext.cs` 53), `PostSyscallReturn` enqueues that reference
/// (`PhloxExecutionScheduler.cs` 1112-1116) and `ProcessSyscallReturns`
/// pushes it onto the operand stack (`:3065-3066`), and
/// `PostDataserverEvent` → `PostDataserverToPrim` → `PostScriptEvent`
/// (`LSLSystemAPI.cs` 19538-19546, `PhloxEngine.cs` 2159-2161) passes the
/// query key and the answer text through unchanged. So there is no pin cap to
/// inherit. Ferroan copies each piece into the session record and into the
/// queued events, which makes that copy Ferroan's own retained state and gives
/// it Ferroan's own bound: the shim refuses a piece above this number before it
/// copies it, and [`lane_answer`] reports the refusal and faults the session.
///
/// The number is the pin's budget for one script, so an answer the script's
/// own memory could not hold is not one to keep: `MemoryInfo.MAX_MEMORY`
/// 0x20000 (`Source/InWorldz.Phlox/VM/MemoryInfo.cs` 26), the 131072
/// `llGetMemoryLimit` returns (`LSLSystemAPI.cs` 3142). The longest text the
/// pin's own service calls choose to answer with sits under it —
/// `iwMakeNotecard`'s `MAX_LENGTH` 65536 (`LSLSystemAPI.cs` 5706) and
/// `llKeysKeyValue`'s `MAX_KEYS_REPLY_CHARS` 4096 (`:20651`).
///
/// `FERROAN_EXECUTOR_LANE_ANSWER_BYTES` in `ferroan_executor.h` is the same
/// number, and [`lane_answer`] reports a refusal there on
/// `script.lane-answer-bytes`.
pub const LANE_ANSWER_BYTES: u64 = 131_072;

/// Bytes one session's queued lane events may retain in total: every queued
/// dataserver event's query key and answer text added together.
///
/// [`LANE_ANSWER_BYTES`] bounds one piece, and the queue holds
/// [`LANE_EVENTS`] of them with two pieces each, so the per-piece cap alone
/// leaves one session retaining 16 MiB of queued events and the
/// [`REGION_HELD`](crate::REGION_HELD) held sessions about 1 GiB between them.
/// The aggregate therefore carries a number of its own, and [`lane_answer`]
/// reports on `script.lane-event-bytes` when an event would carry the queue
/// past it.
///
/// That number is the pin's own worst case for its queue, not one script's
/// memory budget. The pin bounds the queue by count alone —
/// `MAX_EVENT_QUEUE_SIZE` 64, `Source/InWorldz.Phlox/VM/RuntimeState.cs` 23,
/// 477-484 — and sizes it for a script's whole budget beside it
/// (`MaxCarriedStateBytes` `(MAX_EVENT_QUEUE_SIZE + 1) * MAX_MEMORY`,
/// `Source/Phlox.ScriptEngine/PhloxEngine.cs` 1648-1653), so a queue the
/// script's 131,072-byte memory could not hold is one the pin keeps. The
/// longest answer text the pin's own dataserver calls post is 4,097 bytes,
/// `"1,"` on a `MAX_EXPERIENCE_VALUE_BYTES` 4,095 value
/// (`Source/Phlox.ScriptEngine/LSLSystemAPI.cs` 20571, 20596), or
/// `MAX_KEYS_REPLY_CHARS` 4,096 (`:20651`), against a 36-character query key
/// (`:19545`): [`LANE_EVENTS`] queued events are 264,512 bytes at that worst
/// case, and 263,232 of the key-value answers alone. One script's 131,072 is
/// below both, so it drops the 32nd event of that queue and every later one
/// the pin delivers. 1 MiB is the pin's worst case rounded up to a power of
/// two with room for a piece at the per-piece cap: four times what the pin's
/// own queue can hold, and a sixteenth of what the per-piece cap alone allows.
///
/// The action is a drop, not the per-piece cap's refusal: the pin drops an
/// incoming ordinary event when its event queue is full while the answer itself
/// lands (`PostDataserverEvent` → `PostScriptEvent`, `LSLSystemAPI.cs`
/// 19538-19547), so the refused event is the one lost and the parked call is
/// still answered. The shim gives the bytes back as events dispatch, so the
/// bound is on what is retained at once and not on what the session ever saw.
///
/// `FERROAN_EXECUTOR_LANE_EVENT_BYTES` in `ferroan_executor.h` is the same
/// number.
pub const LANE_EVENT_BYTES: u64 = 1_048_576;

/// The refusal [`ferroan_executor_lane_answer`] returns when a piece is above
/// [`LANE_ANSWER_BYTES`], distinct from the 1 the contract failures use so the
/// caller can tell a bound from a malformed answer and report the bound.
const LANE_ANSWER_OVER_CAP: c_int = 2;

/// The `changed()` bit a fresh region start posts. Phlox `ArrivalChange`
/// returns `CHANGED_REGION_START` (`0x400`) for `StateSource.RegionStart`,
/// and the post happens only when the state has `changed()`. The fixture
/// `fixtures/region-start/start.txt` records both at the pin.
pub const CHANGED_REGION_START: i32 = 0x400;

/// One event a drive ran to completion, in the order the drive ran them
/// (P4.6): the recording's event trace. A resumed handler keeps the event it
/// started, so its completion lands on the drive that finished it, as the
/// pin's completion callback does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RanEvent {
    /// `state_entry` ran to completion.
    StateEntry,
    /// `state_exit` ran to completion.
    StateExit,
    /// `changed` ran to completion.
    Changed,
    /// The `timer` of a fired timer wake ran to completion.
    Timer,
    /// A posted listen event ran to completion.
    Listen,
    /// A posted `remote_data` event ran to completion (Q443): the module's
    /// drained inbound request or send answer, or the open's own channel.
    RemoteData,
    /// A `touch_start` ran to completion: Q272's posted event, or the
    /// minimum event delay's held stimulus (P4.10), whose post entry
    /// delivers it with the detected count the pin posts and the same code.
    TouchStart,
    /// A posted `touch` ran to completion (Q272).
    Touch,
    /// A posted `touch_end` ran to completion (Q272).
    TouchEnd,
    /// A posted `collision_start` ran to completion (Q272).
    CollisionStart,
    /// A posted `collision` ran to completion (Q272).
    Collision,
    /// A posted `collision_end` ran to completion (Q272).
    CollisionEnd,
    /// A posted `land_collision_start` ran to completion (Q272).
    LandCollisionStart,
    /// A posted `land_collision` ran to completion (Q272).
    LandCollision,
    /// A posted `land_collision_end` ran to completion (Q272).
    LandCollisionEnd,
    /// A posted `dataserver` event ran to completion (Q375): the fetch
    /// answer the region's notecard fan-out posted, the asker's own copy or
    /// another script's marked one alike.
    Dataserver,
    /// A posted `control` event ran to completion (Q475): the viewer's
    /// control input the frame posted to the scripts holding the controls.
    Control,
    /// A posted `email` event ran to completion (Q273a): the mail one script
    /// took off the prim's queue, posted to every script of that prim.
    Email,
    /// The rez's `on_rez` ran to completion (Q450b): the post the load
    /// raised with it (`PhloxExecutionScheduler.cs` 542-549 at Pin10), in
    /// the pin's order between `state_entry` and the arrival changed. A
    /// dropped post — no handler, or a state change took it — leaves no ran
    /// entry, as the pin's trace never runs a dropped event.
    OnRez,
    /// A posted `link_message` event ran to completion (Q243): one of the
    /// targeted prim's scripts took the message the region posted to it.
    LinkMessage,
    /// A posted `object_rez` event ran to completion (Q450c): a script of the
    /// prim a rez named took the rezzed root's key the region posted to it
    /// (`PostObjectRez`, `LSLSystemAPI.cs` 6418-6423 at Pin10). A dropped post
    /// — the state has no `object_rez` handler — leaves no ran entry, as the
    /// pin's trace never runs a dropped event.
    ObjectRez,
}

/// The ran-event codes of the two stimuli the region posts (P4.10), equal to
/// `FERROAN_RAN_TOUCH_START` and `FERROAN_RAN_CHANGED` in
/// `ferroan_executor.h`: the post entry's `kind` and the drive report's
/// handler starts name their events with the ran-event vocabulary, so the
/// Rust side never reads the engine's own event numbers.
pub const RAN_TOUCH_START: i32 = 7;
pub const RAN_CHANGED: i32 = 3;

impl RanEvent {
    /// The object event this ran event is, when it is one of the nine the
    /// touch and collision posts carry (Q272): the script thread matches a
    /// delivered head against the drive's ran list with it, to log what the
    /// posted event became.
    pub fn object_event(self) -> Option<crate::events::ObjectEvent> {
        Some(match self {
            Self::TouchStart => crate::events::ObjectEvent::TouchStart,
            Self::Touch => crate::events::ObjectEvent::Touch,
            Self::TouchEnd => crate::events::ObjectEvent::TouchEnd,
            Self::CollisionStart => crate::events::ObjectEvent::CollisionStart,
            Self::Collision => crate::events::ObjectEvent::Collision,
            Self::CollisionEnd => crate::events::ObjectEvent::CollisionEnd,
            Self::LandCollisionStart => crate::events::ObjectEvent::LandCollisionStart,
            Self::LandCollision => crate::events::ObjectEvent::LandCollision,
            Self::LandCollisionEnd => crate::events::ObjectEvent::LandCollisionEnd,
            Self::StateEntry
            | Self::StateExit
            | Self::Changed
            | Self::Timer
            | Self::Listen
            | Self::RemoteData
            | Self::Dataserver
            | Self::Control
            | Self::Email
            | Self::OnRez
            | Self::LinkMessage
            | Self::ObjectRez => return None,
        })
    }

    /// The event a wire code names. `None` for a code the shim never writes
    /// (the drive's own completion list only carries these twenty-one). The
    /// codes are `ferroan_executor.h`'s ran-event codes.
    fn from_code(code: i32) -> Option<Self> {
        match code {
            1 => Some(Self::StateEntry),
            2 => Some(Self::StateExit),
            3 => Some(Self::Changed),
            4 => Some(Self::Timer),
            5 => Some(Self::Listen),
            6 => Some(Self::RemoteData),
            7 => Some(Self::TouchStart),
            8 => Some(Self::Touch),
            9 => Some(Self::TouchEnd),
            10 => Some(Self::CollisionStart),
            11 => Some(Self::Collision),
            12 => Some(Self::CollisionEnd),
            13 => Some(Self::LandCollisionStart),
            14 => Some(Self::LandCollision),
            15 => Some(Self::LandCollisionEnd),
            16 => Some(Self::Dataserver),
            17 => Some(Self::Email),
            18 => Some(Self::OnRez),
            19 => Some(Self::LinkMessage),
            20 => Some(Self::Control),
            21 => Some(Self::ObjectRez),
            _ => None,
        }
    }

    /// The completion a wire code in a drive's ran list names (Q245): a
    /// positive code is the event that ran to completion, the negative of a
    /// code is the same event the pin dropped without running it. `None` for
    /// a code outside the vocabulary — the boundary's own bound being crossed
    /// — which the caller skips rather than guesses.
    fn from_completion(code: i32) -> Option<(Self, bool)> {
        if code < 0 {
            Self::from_code(code.checked_neg()?).map(|event| (event, false))
        } else {
            Self::from_code(code).map(|event| (event, true))
        }
    }
}

impl fmt::Display for RanEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::StateEntry => "STATE_ENTRY",
            Self::StateExit => "STATE_EXIT",
            Self::Changed => "CHANGED",
            Self::Timer => "TIMER",
            Self::Listen => "LISTEN",
            Self::RemoteData => "REMOTE_DATA",
            Self::TouchStart => "TOUCH_START",
            Self::Touch => "TOUCH",
            Self::TouchEnd => "TOUCH_END",
            Self::CollisionStart => "COLLISION_START",
            Self::Collision => "COLLISION",
            Self::CollisionEnd => "COLLISION_END",
            Self::LandCollisionStart => "LAND_COLLISION_START",
            Self::LandCollision => "LAND_COLLISION",
            Self::LandCollisionEnd => "LAND_COLLISION_END",
            Self::Dataserver => "DATASERVER",
            Self::Control => "CONTROL",
            Self::Email => "EMAIL",
            Self::OnRez => "ON_REZ",
            Self::LinkMessage => "LINK_MESSAGE",
            Self::ObjectRez => "OBJECT_REZ",
        })
    }
}

/// What a drive did with the posted event it was handed (the front of the
/// session's posted queue, P4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeadOutcome {
    /// The drive did not reach the posted event: it stays queued for a later
    /// drive.
    #[default]
    Stays,
    /// The drive delivered it to its handler, which started.
    Delivered,
    /// The current state has no handler for it, and the event is dropped, as
    /// the pin's delivery drops an event `FindEventHandler` finds no handler
    /// for (`PhloxExecutionScheduler.cs` 1811).
    Dropped,
    /// A timer request recorded during the drive removed the queued timer
    /// event before it could run (`SetTimer`'s `RemovePendingTimerEvent`,
    /// `PhloxExecutionScheduler.cs` 1248).
    Replaced,
}

/// One fresh region start of a loaded prim's LSL item, and the session that
/// keeps it.
///
/// The queued events are what the start posts: `state_entry` always,
/// `changed` only when the start brings an arrival change and the state has
/// `changed()`, and `on_rez` only when the load posted one (a rez's; a
/// region start's never does — Q450b). The ran events are the
/// subset that ran to completion; a parcel-paused start ran nothing. The
/// says are the `llSay` messages of the drive that wrote this record, in
/// order, and `says_truncated` is [`START_SAYS`] or [`START_SAY_BYTES`]
/// stopped that drive's outbox; the script thread hands every drive's says
/// to the session's sink once. `sleep` is the seconds the engine holds the
/// script for when a sleep parked it, and `finished` says the start sequence
/// ran to its end. A start that is not finished, not asleep and not paused
/// left work the script thread's scheduler drives.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionStart {
    /// The start posts `state_entry`. Always true for a fresh start.
    pub queued_state_entry: bool,
    /// The start posts `changed`: the start brings an arrival change (a
    /// non-zero `change`) and the state has `changed()`. A region start's
    /// change is `CHANGED_REGION_START`; a rez's is 0 (`ArrivalChange`'s
    /// default for a rez's state source), so a rez posts no changed even
    /// when the state has the handler.
    pub queued_changed: bool,
    /// The load posted `on_rez` (Q450b): the request's `PostOnRez`, which
    /// the pin posts whether or not the state has the handler
    /// (`PhloxExecutionScheduler.cs` 542-549 at Pin10). A region start
    /// never posts one.
    pub queued_on_rez: bool,
    /// `state_entry` ran to completion.
    pub ran_state_entry: bool,
    /// `changed` ran to completion — the arrival change the start posted
    /// (`CHANGED_REGION_START` for a region start; a rez posts none).
    pub ran_changed: bool,
    /// `on_rez` ran to completion (Q450b). False with `queued_on_rez` true
    /// is the pin's drop: the post went out and no handler took it
    /// (ProcessEventQueue's FindEventHandler null), or a state change took
    /// the pending post with it.
    pub ran_on_rez: bool,
    /// This drive's `llSay` messages, in order.
    pub says: Vec<HostSay>,
    /// This drive's say outbox stopped at a cap.
    pub says_truncated: bool,
    /// The seconds the engine holds the script for: a sleep the start left
    /// parks it until the scheduler serves the wake. `0.0` is not parked.
    pub sleep: f32,
    /// The start sequence ran to its end: no pending event, no handler in
    /// flight and no sleep.
    pub finished: bool,
    /// The parcel does not allow the script: the start ran nothing and the
    /// scheduler never drives it while this holds, as the pin keeps the
    /// parcel flag on the paused script (`PhloxExecutionScheduler.cs`
    /// `PauseForParcel`, and `ProcessEnableDisable` removing it from the run
    /// queue at 2782).
    pub paused: bool,
    /// This drive's event completions, in the pin's order (P4.6, Q245): the
    /// recording's event trace. Each entry is the event and whether its
    /// handler ran to completion or the pin dropped the event without
    /// running it — a state change's posted `state_exit` when the departing
    /// state has no handler, and its posted `state_entry` when the new
    /// state has none (`FindEventHandler`'s null, the `Completed` firing).
    /// `ran_state_entry` and `ran_changed` stay the session-cumulative
    /// start-sequence readouts; this list is the drive's own.
    pub ran: Vec<(RanEvent, bool)>,
    /// The drive ran an `llResetScript` (Q245, P4.11): the shim ran the
    /// engine half of the pin's `ResetNow` inside the drive — the handler
    /// was destroyed with its event, its completion never fired, and the
    /// script reloaded to its default state with a fresh `state_entry`
    /// pending — and the scheduler runs `ResetNow`'s other half (the queue
    /// clear with its drops, the reset throttle, the sleep heap) on this
    /// report.
    pub reset: bool,
    /// The drive committed a state change into a state that has `timer()`
    /// (Q245): the pin's `FindEventHandler` re-arms the carried timer at
    /// that state's `state_entry` delivery (`CheckAndResetTimer`), and the
    /// thread arms it from this flag with the interval the timer row keeps.
    pub timer_carried: bool,
    /// The session's active listen registrations after the drive (Q245):
    /// `llListen` registrations, zeroed by the state change's release and
    /// by the reset's (`OnStateChange` and `OnScriptReset`), and re-armed
    /// by the new state's own registrations. The recording's `listens
    /// armed` and `listens after` read this.
    pub listens: u32,
    /// What this drive did with the posted event it was handed (P4.6).
    pub head_outcome: HeadOutcome,
    /// The `llSetTimerEvent` request this drive recorded (P4.6): the raw LSL
    /// seconds of its last request. The thread applies it after the drive, as
    /// the pin's `SetTimer` runs on the scheduler's state
    /// (`PhloxExecutionScheduler.cs` 1231-1256) — the region start applies
    /// the first drive's request itself, because the next drive's
    /// `begin_drive` clears the recorded request in the shim; `None` when
    /// the drive made no request.
    pub timer_request: Option<f64>,
    /// A service lane host call parked the script (P4.21): the lane owns the
    /// session until the scheduler answers the call. The drive neither resumed
    /// the parked handler nor ran the session's remaining events, and the
    /// session is off the run queue and the sleep heap while this holds.
    pub lane_parked: bool,
}

/// One drive's minimum event delay observations (P4.10), beside the
/// [`RegionStart`] record the drive wrote.
///
/// The pin's scheduler holds the floor (`RuntimeState.MinEventDelayMs`,
/// set by `SetMinEventDelay` from `llMinEventDelay`) and arms it at every
/// handler start but the wake delivery's (TB258). The shim holds the floor
/// the session's script last set and reports it with the drive's handler
/// starts, so the scheduler can arm exactly as the pin does.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RegionDrive {
    /// The floor the session's script last set with `llMinEventDelay`, in
    /// milliseconds. Zero is no floor.
    pub min_delay_ms: u64,
    /// This drive's handler starts, as `(event code, floor ms at the start)`
    /// pairs in start order. The scheduler arms the floor at each start
    /// whose floor is above zero, the pin's `ArmMinDelay`
    /// (`PhloxExecutionScheduler.cs` 3162-3167 at Pin10 `7dbaf74dd6`),
    /// except the one a minimum-delay wake delivered (TB258). The codes are
    /// the ran-event codes; an event outside that vocabulary reads as 0,
    /// which still arms — the floor is the pin's, not the code's.
    pub starts: Vec<(i32, u64)>,
    /// A handler this drive ran committed a state change, which clears the
    /// scheduler's held queue as the pin's `StateChangePrep` clears
    /// `EventQueue` (`RuntimeState.cs` 520-537 at Pin10 `7dbaf74dd6`).
    pub state_changed: bool,
}

/// Bytes one script's memory account may grow to.
///
/// Phlox `MemoryInfo.MAX_MEMORY` is `0x20000` and Linden's
/// `kDefaultMemoryLimit` is `1024 * 128` (`Executor.h` 23–24); both are this
/// many bytes, and `fixtures/script-memory/header.txt` records the same limit
/// at the pin. The VM's own limit still stops growth inside a running
/// script; this is the bound on a grow request handed to the memory entries.
pub const MEMORY_LIMIT_BYTES: u64 = 131_072;

/// Refuse a memory grow request past [`MEMORY_LIMIT_BYTES`] and report it on
/// `script.memory-grow`. A caller checks this before the native memory call
/// and before any grow request is queued. The refused request allocates
/// nothing and starts nothing.
pub fn admit_memory_grow(bytes: u64) -> Result<(), ExecError> {
    if bytes > MEMORY_LIMIT_BYTES {
        refuse(
            SCRIPT_MEMORY_GROW,
            Kind::Hard,
            MEMORY_LIMIT_BYTES,
            bytes,
            "script.memory",
        );
        return Err(ExecError::Memory);
    }
    Ok(())
}

/// Resumes of one quanta slice. The pin's loop has no cap. This stops a
/// stuck script from spinning the script thread.
pub const QUANTA_RESUMES: u32 = 32;

/// The native limit reporter: the shim calls it on the thread that runs the
/// script when a bound inside the shim refuses. Today that is the statistics
/// digit budget, reported on `script.stat-digits`; the route names the LSL
/// function the bound guards.
unsafe extern "C" fn native_limit_report(configured: u64, observed: u64) {
    // SAFETY:
    // Ownership: the two integers are values the shim computed; this function
    // borrows and keeps nothing.
    // Lifetime: no reference crosses the boundary in either direction.
    // Threading: the shim calls this on the thread that runs the script.
    // `ferroan_diag::refuse` takes its own mutex and writes through tracing,
    // and it never calls back into the shim, so there is no re-entry.
    // Bounds: both values are plain integers; `refuse` dereferences nothing
    // they name.
    refuse(
        SCRIPT_STAT_DIGITS,
        Kind::Hard,
        configured,
        observed,
        "llListStatistics",
    );
}

/// Install the limit reporter before the first shim call that can run a
/// script. The shim stores the pointer in an atomic, so this is idempotent
/// and every wrapper may call it.
fn install_limit_report() {
    // SAFETY:
    // Ownership: the shim stores the code pointer and calls it later; it owns
    // nothing and never frees the pointer.
    // Lifetime: `native_limit_report` is a code pointer, valid for the
    // process.
    // Threading: the shim loads the pointer on the thread that runs the
    // script; the atomic store makes the handoff defined even if a store and
    // a load ever overlap.
    // Bounds: the call takes no buffer.
    unsafe { ferroan_executor_set_limit_report(Some(native_limit_report)) };
}

/// Say lines one recorded run keeps. Phlox has no cap on how many lines one
/// script says. This stops a say loop from filling the script thread's
/// memory, and reports through `script.say-list`.
pub const SAY_LIST_COUNT: u64 = 256;

/// Total message bytes one recorded run keeps. Each line adds its message
/// plus 8 bytes of record, so [`SAY_LIST_COUNT`] records fit
/// `SAY_LIST_BYTES + SAY_LIST_COUNT * 8`. Reports through
/// `script.say-list`.
pub const SAY_LIST_BYTES: u64 = CHUNK_BYTES;

/// One resume of a script the worker is keeping.
#[derive(Debug, PartialEq)]
pub struct QuantaSlice {
    /// `Ok` is 0 and `Preempted` is 1.
    pub status: i32,
    /// The resume left the yield flag set.
    pub yield_due: bool,
    /// The handler was still active after the resume.
    pub handler_active: bool,
    /// Sleep the engine left after this resume.
    pub sleep: f32,
    /// Lines `print` has recorded so far, joined with newlines.
    pub printed: String,
}

/// One live quanta script. The script thread is the only owner.
pub(crate) struct QuantaSession {
    raw: *mut FerroanQuanta,
    _nosend: PhantomData<*const ()>,
}

/// One quanta run, after the slice has finished.
#[derive(Debug, PartialEq)]
pub struct QuantaRun {
    /// Status of the first resume. `Ok` is 0 and `Preempted` is 1.
    pub first_status: i32,
    /// The first resume left the yield flag set.
    pub yield_due: bool,
    /// The handler was still active after the first resume.
    pub handler_active: bool,
    /// Preempted resumes after the first one, before the slice finished.
    pub preemptions: i32,
    /// Sleep the engine left after the slice finished.
    pub sleep: f32,
    /// Lines `print` recorded, joined with newlines.
    pub printed: String,
}

/// One `ll.Say` from a default script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSay {
    /// The channel the script passed.
    pub channel: i32,
    /// The message bytes, with no terminator added.
    pub message: Vec<u8>,
}

/// Run one LSL or Luau source through the shim.
///
/// `lsl` selects the LSL compiler. The shim reads the asset with the library
/// header codec, runs `state_entry` or the top-level chunk, and returns the
/// say it recorded. The script thread is the caller. This call does not keep
/// the environment. `clock` is what `llGetRegionFPS` and
/// `llGetRegionTimeDilation` return inside the run.
///
/// A source the compiler refuses comes back as [`ExecError::Compile`] with
/// the compiler's diagnostic; a run that opened and failed comes back as
/// [`ExecError::Engine`]. The script-start path turns a YEngine-routed
/// compile refusal into the refusal ([`crate::routing`], D125); every other
/// failure is an ordinary error.
pub(crate) fn run_script(
    source: &[u8],
    lsl: bool,
    clock: crate::stats::RegionClock,
) -> Result<HostSay, ExecError> {
    install_limit_report();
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
    // The clock pair is two floats the native call reads. The pin returns the
    // stored `LastReportedSimFPS` and `Scene.TimeDilation` as they are
    // (`LSLSystemAPI.cs` 1852–1853) and does not reject a non-finite float.
    // Ferroan refuses a pair whose either float is a NaN or an infinity here,
    // on `script.clock-finite`, before the native call. A finite pair,
    // including 0 and a negative value, reaches the engine as it is.
    let non_finite =
        usize::from(!clock.sim_fps.is_finite()) + usize::from(!clock.time_dilation.is_finite());
    if non_finite > 0 {
        refuse(
            SCRIPT_CLOCK_FINITE,
            Kind::Hard,
            2,
            u64::try_from(non_finite).unwrap_or(u64::MAX),
            "script.clock",
        );
        return Err(ExecError::Clock);
    }
    let mut channel = 0i32;
    let mut message = vec![0u8; 4096];
    let mut message_len = 0usize;
    let mut err = [0u8; ERR_BYTES];
    // SAFETY:
    // Ownership: the call creates its own environment and frees it before
    // returning. It does not take the one-chunk `Executor`. `source` is
    // borrowed for the call. `message` and `err` are ours.
    // Lifetime: the shim does not keep `source`, `message`, `channel`,
    // `message_len` or `err`.
    // Threading: the script thread is the caller. The environment stays on
    // this thread. A second call does not share it. The say callback runs
    // on this same thread, and the shim rejects a callback from another.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`, which is
    // `FERROAN_EXECUTOR_CHUNK_BYTES`. `message.len()` and `err.len()` are
    // the capacities the shim writes.
    let code = unsafe {
        ferroan_executor_run_script(
            source.as_ptr(),
            source.len(),
            c_int::from(lsl),
            clock.sim_fps,
            clock.time_dilation,
            &mut channel,
            message.as_mut_ptr(),
            message.len(),
            &mut message_len,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 3 {
        // The compile phase refused the source; the run phase is every other
        // non-zero code. The script-start path turns a YEngine-routed compile
        // refusal into the refusal (thread.rs); any other failure is ordinary.
        return Err(ExecError::Compile(message_from(&err)));
    }
    if code != 0 {
        return Err(ExecError::Engine(message_from(&err)));
    }
    if message_len > message.len() {
        return Err(ExecError::Engine(
            "say record exceeds the buffer".to_owned(),
        ));
    }
    message.truncate(message_len);
    Ok(HostSay { channel, message })
}

/// Run one LSL source through the shim with the snapshot globals written in.
///
/// The staged main initializes the globals, then the shim writes each entry of
/// `blob` into the global it names, then `state_entry` runs and the say it
/// recorded comes back. `blob` is what [`crate::snapshot_globals`] encoded.
/// The script thread is the caller. This call does not keep the environment.
pub(crate) fn run_snapshot_script(
    source: &[u8],
    blob: &[u8],
    clock: crate::stats::RegionClock,
) -> Result<HostSay, ExecError> {
    install_limit_report();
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
    let blob_len = u64::try_from(blob.len()).unwrap_or(u64::MAX);
    if blob_len > crate::snapshot::SNAPSHOT_BYTES {
        refuse(
            SCRIPT_SNAPSHOT_BYTES,
            Kind::Hard,
            crate::snapshot::SNAPSHOT_BYTES,
            blob_len,
            "script.snapshot",
        );
        return Err(ExecError::Snapshot);
    }
    let mut channel = 0i32;
    let mut message = vec![0u8; 4096];
    let mut message_len = 0usize;
    let mut parse_observed = 0usize;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the call creates its own environment and frees it before
    // returning. It does not take the one-chunk `Executor`. `source` and
    // `blob` are borrowed for the call. `message`, `parse_observed` and
    // `err` are ours.
    // Lifetime: the shim does not keep `source`, `blob`, `message`,
    // `channel`, `message_len`, `parse_observed` or `err`.
    // Threading: the script thread is the caller. The environment stays on
    // this thread. A second call does not share it. The say callback runs
    // on this same thread, and the shim rejects a callback from another.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`, which is
    // `FERROAN_EXECUTOR_CHUNK_BYTES`, and `blob.len()` is at most
    // `SNAPSHOT_BYTES`, which is `FERROAN_EXECUTOR_SNAPSHOT_BYTES`.
    // `message.len()`, `parse_observed`'s slot and `err.len()` are the
    // capacities the shim writes.
    let code = unsafe {
        ferroan_executor_run_snapshot_script(
            source.as_ptr(),
            source.len(),
            clock.sim_fps,
            clock.time_dilation,
            blob.as_ptr(),
            blob.len(),
            &mut channel,
            message.as_mut_ptr(),
            message.len(),
            &mut message_len,
            &mut parse_observed,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 3 {
        // The shim's element budget refused the parse; the charge it would
        // have taken is the readout's observed value.
        let budget = u64::try_from(SNAPSHOT_PARSE_BUDGET).unwrap_or(u64::MAX);
        let observed = u64::try_from(parse_observed).unwrap_or(u64::MAX);
        refuse(
            SCRIPT_SNAPSHOT_PARSE_BYTES,
            Kind::Hard,
            budget,
            observed,
            "script.snapshot",
        );
        return Err(ExecError::SnapshotParse);
    }
    if code == 4 {
        // The shim's depth bound refused the parse; the depth the blob
        // nested to is the readout's observed value.
        let bound = u64::try_from(SNAPSHOT_DEPTH).unwrap_or(u64::MAX);
        let observed = u64::try_from(parse_observed).unwrap_or(u64::MAX);
        refuse(
            SCRIPT_SNAPSHOT_DEPTH,
            Kind::Hard,
            bound,
            observed,
            "script.snapshot",
        );
        return Err(ExecError::SnapshotDepth);
    }
    if code != 0 {
        return Err(ExecError::Engine(message_from(&err)));
    }
    if message_len > message.len() {
        return Err(ExecError::Engine(
            "say record exceeds the buffer".to_owned(),
        ));
    }
    message.truncate(message_len);
    Ok(HostSay { channel, message })
}

// ── The URL host bridge (P4.F3.9, Q373) ───────────────────────────────────

/// The `http_request` posts the engine's URL queue holds for one session:
/// the pin's per-script event depth (`RuntimeState.cs` `QueueEvent`, the 64
/// the flood recording shows). `kUrlEvents` in `executor.cpp` is the same
/// number; a post past it is dropped and reported as `script.url-events`.
pub(crate) const URL_EVENTS: u64 = 64;

/// The region's URL module as the engine's four URL calls reach it
/// (`llGetFreeURLs`, `llRequestURL`, `llRequestSecureURL`, `llReleaseURL` —
/// `LSLSystemAPI.cs` 15393-15422, the inline shims of `SyscallShim.cs`
/// 4397-4428). The pin's calls are inline: every entry runs on the script
/// thread inside one call, and the module's `http_request` post rides the
/// engine's event queue, not the service lane (P4.21 is not a dependency).
/// A missing module is a missing bridge — the calls answer the pin's
/// no-module returns without reaching the host.
pub trait UrlHost: Send + Sync {
    /// `llRequestURL` / `llRequestSecureURL` (`UrlModule.cs` 223-284 and
    /// 286-352): the module draws the key, registers it or denies, and the
    /// answer carries the key the call returns and the two arguments the
    /// module's post carries beside it. Err is an internal bound the pin
    /// has no path for; the refusal reports its own readout.
    fn request(&self, secure: bool) -> Result<UrlRequestAnswer, String>;
    /// `llGetFreeURLs` (`UrlModule.cs` 453-456): the total minus the map
    /// count.
    fn free_urls(&self) -> i32;
    /// `llReleaseURL` (`UrlModule.cs` 354-377): the URL's bytes, borrowed
    /// for the call. A bound refusal is the module's own no-op with its
    /// readout, not an error.
    fn release(&self, url: &str);
}

/// One request's answer: the key the call returns, and the status word and
/// event body the module's `http_request` post carries (`UrlModule.cs`
/// 227-230).
pub struct UrlRequestAnswer {
    /// The key the call returns and the post's first argument.
    pub code: String,
    /// `URL_REQUEST_GRANTED` or `URL_REQUEST_DENIED`.
    pub status: String,
    /// The URL with the legacy ending slash, or the denial reason.
    pub body: String,
}

/// The bridge's three entry signatures, the `FerroanUrlBridge` fields of
/// `ferroan_executor.h`: the engine calls each inside one URL call, on the
/// script thread, with the buffers it declared for that call.
type UrlRequestEntry = unsafe extern "C" fn(
    user: *mut c_void,
    secure: c_int,
    code: *mut c_char,
    code_cap: usize,
    status: *mut c_char,
    status_cap: usize,
    body: *mut c_char,
    body_cap: usize,
    body_len: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int;

type UrlFreeUrlsEntry = unsafe extern "C" fn(
    user: *mut c_void,
    free_count: *mut i32,
    err: *mut c_char,
    err_cap: usize,
) -> c_int;

type UrlReleaseEntry = unsafe extern "C" fn(
    user: *mut c_void,
    url: *const c_char,
    url_len: usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int;

/// The C struct of `ferroan_executor.h`, mirrored. The engine's record
/// copies it at the open; `user` is the [`UrlBridgeBox`] pointer below.
#[repr(C)]
struct FerroanUrlBridge {
    user: *mut c_void,
    request: Option<UrlRequestEntry>,
    free_urls: Option<UrlFreeUrlsEntry>,
    release: Option<UrlReleaseEntry>,
}

/// The boxed host the bridge's `user` points at. The box lives from the
/// open until the session's handle closes; only the script thread calls
/// through it.
struct UrlBridgeBox {
    host: Arc<dyn UrlHost>,
}

/// Writes the NUL-terminated text into the engine's buffer. False, with the
/// reason in err, when the text does not fit: an answer is refused, never
/// cut, and the refusal reports the bound as `script.url-answer`.
fn write_url_text(
    dst: *mut c_char,
    cap: usize,
    text: &str,
    err: *mut c_char,
    err_cap: usize,
) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() + 1 > cap {
        refuse(
            SCRIPT_URL_ANSWER,
            Kind::Hard,
            cap as u64,
            (bytes.len() + 1) as u64,
            "script.url",
        );
        write_err(
            err,
            err_cap,
            &format!("the url answer does not fit its {cap}-byte buffer"),
        );
        return false;
    }
    // SAFETY: `dst` is the engine's buffer of `cap` bytes for this call,
    // and `bytes.len() + 1` is at most `cap`, checked above.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, dst, bytes.len());
        *dst.add(bytes.len()) = 0;
    }
    true
}

/// The bridge's request entry: the module's answer into the engine's
/// buffers. The engine posts the queued `http_request` from these three.
unsafe extern "C" fn url_request_tramp(
    user: *mut c_void,
    secure: c_int,
    code: *mut c_char,
    code_cap: usize,
    status: *mut c_char,
    status_cap: usize,
    body: *mut c_char,
    body_cap: usize,
    body_len: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    // SAFETY:
    // Ownership: `user` is the `UrlBridgeBox` pointer `region_open` boxed
    // for this session. The box is freed only after the engine's handle
    // closes (`RegionSession::drop`), and the engine calls this entry only
    // while the session is open.
    // Lifetime: the borrow below lives for the call; the answer's strings
    // are copied into the engine's buffers before it ends.
    // Threading: the script thread is the caller and owns the box; the host
    // is `Send + Sync`, and the engine never calls it off its thread.
    // Bounds: every buffer is the cap the C side declared, and
    // `write_url_text` checks each length before the copy.
    let bridge = unsafe { &*(user as *const UrlBridgeBox) };
    let answer = match bridge.host.request(secure != 0) {
        Ok(answer) => answer,
        Err(why) => {
            write_err(err, err_cap, &why);
            return 1;
        }
    };
    if !write_url_text(code, code_cap, &answer.code, err, err_cap) {
        return 1;
    }
    if !write_url_text(status, status_cap, &answer.status, err, err_cap) {
        return 1;
    }
    if !write_url_text(body, body_cap, &answer.body, err, err_cap) {
        return 1;
    }
    if body_len.is_null() {
        write_err(err, err_cap, "missing body length");
        return 1;
    }
    // SAFETY: `body_len` is the call's writable out parameter, as the
    // engine's contract states.
    unsafe { *body_len = answer.body.len() };
    0
}

/// The bridge's free-count entry (`llGetFreeURLs`).
unsafe extern "C" fn url_free_tramp(
    user: *mut c_void,
    free_count: *mut i32,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    // SAFETY: as `url_request_tramp`'s for the box, its lifetime and the
    // thread.
    let bridge = unsafe { &*(user as *const UrlBridgeBox) };
    if free_count.is_null() {
        write_err(err, err_cap, "missing free count");
        return 1;
    }
    // SAFETY: `free_count` is the call's writable out parameter, as the
    // engine's contract states — the C side passes the address of its own
    // stack integer — and the count is the host's own integer; no buffer
    // is written.
    unsafe { *free_count = bridge.host.free_urls() };
    0
}

/// The bridge's release entry (`llReleaseURL`).
unsafe extern "C" fn url_release_tramp(
    user: *mut c_void,
    url: *const c_char,
    url_len: usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    // SAFETY: as `url_request_tramp`'s for the box, its lifetime and the
    // thread.
    let bridge = unsafe { &*(user as *const UrlBridgeBox) };
    if url.is_null() && url_len != 0 {
        write_err(err, err_cap, "missing release url");
        return 1;
    }
    // A zero-length argument is the empty slice: the block below never
    // sees a null pointer, whatever a caller passed. What the slice holds
    // is the module's lookup's business below, not a refusal here.
    let bytes: &[u8] = if url_len == 0 {
        &[]
    } else {
        // SAFETY:
        // Ownership: `url` is the Lua string's own buffer the C side read
        // with `lua_tolstring`; the engine owns it for the call and this
        // block borrows it, freeing nothing.
        // Lifetime: the borrow ends before the call returns, and the
        // string stays on the Lua stack for the whole call.
        // Threading: the bridge entry runs on the script thread, which
        // owns the Lua state and the string.
        // Bounds: `url_len` is the length `lua_tolstring` reported and the
        // C side checked at most `FERROAN_EXECUTOR_CHUNK_BYTES` and not
        // null before the call; the check above is the second guard
        // against null, and the zero-length case never reaches this
        // block. The module bounds its own copy before it keeps anything.
        unsafe { std::slice::from_raw_parts(url as *const u8, url_len) }
    };
    // The engine hands a lone unpaired UTF-16 unit on as its three-byte
    // encoding (ED [A0-BF] [80-BF]), which is not strict UTF-8; the
    // engine's own strict-UTF-8 records treat each such encoding as
    // U+FFFD rather than a fault (`strict_utf8_text` in `executor.cpp`).
    // The pin's `ReleaseURL` holds the argument as an ordinary .NET string
    // and returns on a lookup miss (`UrlModule.cs` 354-377) — the url
    // recording's second release of the same URL is that miss, a no-op.
    // So the argument crosses the bridge lossily, replacement characters
    // where the strict validation fails, and the module's lookup misses
    // exactly as the pin's miss does: a release argument never faults the
    // script. The null guard above stays as defensive depth; the C side
    // never reaches it with a null pointer.
    let text = String::from_utf8_lossy(bytes);
    bridge.host.release(&text);
    0
}

/// Reports the `http_request` posts a drive dropped at the queue's depth,
/// once per drive that dropped any: the pin drops them at the same depth
/// (`RuntimeState.cs` `QueueEvent`), and the readout names the bound.
fn report_url_dropped(dropped: u64) {
    if dropped > 0 {
        drop_bound(
            SCRIPT_URL_EVENTS,
            Kind::Hard,
            URL_EVENTS,
            URL_EVENTS.saturating_add(1),
            "script.url",
        );
    }
}

/// One kept region-start session on the script thread.
///
/// The shim keeps the instance the fresh start made, as Phlox keeps the
/// interpreter in `m_AllScripts` by item id (`PhloxExecutionScheduler.cs`
/// 372). Drop frees it, and this value is not `Send`: the script thread
/// opens, drives and frees the handle.
pub(crate) struct RegionSession {
    raw: *mut FerroanRegion,
    /// The boxed URL host the engine's record calls through, or null for
    /// the missing module (P4.F3.9). The record holds a copy of the bridge
    /// struct; the box outlives the handle's close, so no call can reach
    /// the host after it.
    bridge: *mut UrlBridgeBox,
    _nosend: PhantomData<*const ()>,
}

impl Drop for RegionSession {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY:
            // Ownership: `raw` is the handle `region_open` returned and this
            // value still owns. This is the one free, and the pointer is
            // cleared so a second drop does not free it.
            // Lifetime: no borrow of the session outlives this call, and
            // the engine's record — which holds the bridge struct pointing
            // at `bridge` — dies with the handle, so the box below is freed
            // only after every call through it has ended.
            // Threading: drop runs on the thread that owns the value; the type
            // is not `Send`, so the instance is not freed from another thread.
            // Bounds: the call takes that one pointer and no buffer.
            unsafe { ferroan_executor_region_close(self.raw) }
            self.raw = ptr::null_mut();
        }
        if !self.bridge.is_null() {
            // SAFETY:
            // Ownership: the box `region_open` allocated for this session
            // and nothing else holds; this is the one free, and the pointer
            // is cleared so a second drop does not free it.
            // Lifetime: the engine's handle is closed above, so no call
            // reaches the host again.
            // Threading: drop runs on the thread that owns the value; the
            // type is not `Send`.
            // Bounds: the free takes that one pointer and no buffer.
            unsafe { drop(Box::from_raw(self.bridge)) }
            self.bridge = ptr::null_mut();
        }
    }
}

/// The handler mask the session's script declares (Q272): one bit per LSL
/// event, `1 << (index - 1)` for the event registry's indices, zero for a
/// script that declares nothing. The mask comes from the engine's
/// `Script::getEventHandlers` (`Script.h` 150 at `a02d459aa0cb`), which the
/// compiler sets from the handler declarations it saw.
pub(crate) fn session_event_handlers(session: &RegionSession) -> u64 {
    // SAFETY:
    // Ownership: `session.raw` is the handle `region_open` returned and this
    // value still owns; the call neither frees it nor keeps it. The returned
    // mask is a value the engine computed from the script it owns.
    // Lifetime: no borrow of the session outlives the call, and the mask
    // borrows nothing.
    // Threading: the script thread is the caller and owns the session; the
    // type is not `Send`, so no other thread calls through this handle while
    // a drive runs.
    // Bounds: the call takes that one pointer and returns one `u64`; no
    // buffer crosses the boundary.
    unsafe { ferroan_executor_region_event_handlers(session.raw) }
}

/// Whether the session has a handler in flight (Q494): the engine's own
/// `Script::isHandlerActive`, which the drive's delivery point tests at the
/// top of every slice — a drive that finds a handler active resumes it
/// instead of delivering the posted head. The scheduler reads it between
/// drives so the detect-array publication keys off the drive it is about to
/// run: a resume drive delivers no head, and the pin's `RunningEvent`
/// (`RuntimeState.cs` 468, set when a handler starts and left standing
/// across the sleep's park and resume) still carries the parked event's
/// records, so the publication must leave the parked event's array standing.
pub(crate) fn session_handler_active(session: &RegionSession) -> bool {
    // SAFETY:
    // Ownership: `session.raw` is the handle `region_open` returned and this
    // value still owns; the call neither frees it nor keeps it. The answer
    // is one int the engine computed from the session it owns.
    // Lifetime: no borrow of the session outlives the call, and the answer
    // borrows nothing.
    // Threading: the script thread is the caller and owns the session; the
    // type is not `Send`, so no other thread calls through this handle while
    // a drive runs.
    // Bounds: the call takes that one pointer and returns one int; no buffer
    // crosses the boundary.
    unsafe { ferroan_executor_region_handler_active(session.raw) != 0 }
}

/// Whether the session's script declares a `touch` handler, the pin's
/// `HandlesTouch` (`PhloxExecutionScheduler.cs` 1630-1631, which asks the
/// engine's `FindEvent(TOUCH)` for the same handler set). The touch event is
/// index 4 in the engine's registry (`LSLBuiltins.h` `LUAU_LSL_EVENTS` at
/// `a02d459aa0cb`), so its bit is `1 << 3` — the same bit the C++ side of
/// this crate tests when it delivers a touch event (Q272).
pub(crate) fn session_handles_touch(session: &RegionSession) -> bool {
    const TOUCH_BIT: u64 = 1 << (crate::events::ObjectEvent::Touch.index() as u64 - 1);
    session_event_handlers(session) & TOUCH_BIT != 0
}

/// The script text the pin's asset boundary produces.
///
/// `SceneObjectPartInventory.CreateScriptInstance` hands the engine
/// `Utils.BytesToString(asset.Data)` (`SceneObjectPartInventory.cs` 553),
/// and libopenmetaverse's `Utils.BytesToString`
/// (`OpenMetaverse.Types/UtilsConversions.cs` 1894-1903 at `a3596616`)
/// removes one trailing NUL and decodes UTF-8 with replacement: every
/// maximal invalid subsequence becomes U+FFFD, the replacement
/// .NET's `Encoding.UTF8.GetString` makes. The engine compiles that text,
/// not the raw asset bytes, so a quoted message carrying byte `FF` reaches
/// the script as U+FFFD.
pub(crate) fn asset_text(source: &[u8]) -> Vec<u8> {
    let stripped = match source.last() {
        Some(0) => &source[..source.len() - 1],
        _ => source,
    };
    String::from_utf8_lossy(stripped).into_owned().into_bytes()
}

/// The cap a stopped outbox reached and the observed quantity in that cap's
/// unit: the say count for the [`START_SAYS`] bound, the message bytes for
/// the [`START_SAY_BYTES`] bound. `None` when no cap flag came with the
/// drive. A byte-only overflow on the first message reports the bytes, not
/// the say count.
fn truncation_report(trunc_says: i32, trunc_bytes: i32, observed: usize) -> Option<(u64, u64)> {
    let observed = u64::try_from(observed).unwrap_or(u64::MAX);
    if trunc_says != 0 {
        Some((u64::try_from(START_SAYS).unwrap_or(u64::MAX), observed))
    } else if trunc_bytes != 0 {
        Some((u64::try_from(START_SAY_BYTES).unwrap_or(u64::MAX), observed))
    } else {
        None
    }
}

/// Reports a say record that stopped at a cap, in the unit that reached it.
/// The bound is `script.start-says` for both caps.
fn report_truncation(trunc_says: i32, trunc_bytes: i32, observed: usize) {
    if let Some((limit, observed)) = truncation_report(trunc_says, trunc_bytes, observed) {
        drop_bound(
            SCRIPT_START_SAYS,
            Kind::Hard,
            limit,
            observed,
            "script start",
        );
    }
}

/// The says buffer one drive packs its outbox into: an 8-byte header per say
/// and the message bytes between them.
const SAYS_BUFFER: usize = START_SAYS * 8 + START_SAY_BYTES;

fn says_buffer() -> Vec<u8> {
    vec![0u8; SAYS_BUFFER]
}

/// Read the packed record and build the [`RegionStart`] half of the reply.
/// The arguments are the shim's own out scalars, one per FFI out pointer;
/// grouping them would move the mapping, not remove it.
#[allow(clippy::too_many_arguments)]
fn read_start(
    says: &[u8],
    says_len: usize,
    truncated: i32,
    trunc_says: i32,
    trunc_bytes: i32,
    trunc_observed: usize,
    queued_state_entry: i32,
    queued_changed: i32,
    queued_on_rez: i32,
    ran_state_entry: i32,
    ran_changed: i32,
    ran_on_rez: i32,
    sleep: f32,
    finished: i32,
    timer_requested: i32,
    timer_seconds: f64,
    ran_codes: &[i32],
    head_outcome: i32,
    lane_parked: i32,
    reset: i32,
    timer_carried: i32,
    listens: i32,
) -> Result<RegionStart, ExecError> {
    report_truncation(trunc_says, trunc_bytes, trunc_observed);
    let mut ran = Vec::with_capacity(ran_codes.len());
    for &code in ran_codes {
        // The shim writes only the codes it has, negative for a
        // dropped completion (Q245); a code outside them is the boundary's
        // own bound being crossed, and the event is skipped rather than
        // guessed.
        if let Some(completion) = RanEvent::from_completion(code) {
            ran.push(completion);
        }
    }
    Ok(RegionStart {
        queued_state_entry: queued_state_entry != 0,
        queued_changed: queued_changed != 0,
        queued_on_rez: queued_on_rez != 0,
        ran_state_entry: ran_state_entry != 0,
        ran_changed: ran_changed != 0,
        ran_on_rez: ran_on_rez != 0,
        says: read_says(&says[..says_len.min(says.len())])?,
        says_truncated: truncated != 0,
        sleep,
        finished: finished != 0,
        paused: false,
        ran,
        head_outcome: match head_outcome {
            1 => HeadOutcome::Delivered,
            2 => HeadOutcome::Dropped,
            3 => HeadOutcome::Replaced,
            _ => HeadOutcome::Stays,
        },
        timer_request: (timer_requested != 0).then_some(timer_seconds),
        lane_parked: lane_parked != 0,
        reset: reset != 0,
        timer_carried: timer_carried != 0,
        // The shim's count never goes negative: llListen only adds, and the
        // releases zero it. A negative reading is the boundary's bound being
        // crossed and reads as none.
        listens: u32::try_from(listens).unwrap_or(0),
    })
}

/// Build the [`RegionDrive`] half of a drive's reply from the shim's out
/// scalars and arrays. The shim bounds the list to
/// [`REGION_START_SLICES`] entries (one handler start per slice) and the
/// floor to the non-negative int range; the clamps here bound the copy
/// against a count that crossed either promise, so a malformed report reads
/// as fewer entries, never as an out-of-range slice.
fn read_drive(
    min_delay_ms: i32,
    start_count: i32,
    start_events: &[i32],
    start_floors: &[i32],
    state_changed: i32,
) -> RegionDrive {
    let start_cap = (REGION_START_SLICES as usize)
        .min(start_events.len())
        .min(start_floors.len())
        .min(usize::try_from(start_count.max(0)).unwrap_or(0));
    let starts: Vec<(i32, u64)> = (0..start_cap)
        .map(|i| (start_events[i], u64::try_from(start_floors[i]).unwrap_or(0)))
        .collect();
    RegionDrive {
        min_delay_ms: u64::try_from(min_delay_ms).unwrap_or(0),
        starts,
        state_changed: state_changed != 0,
    }
}

/// A region-start drive that faulted, or that the engine refused, with the
/// says the drive made before it, in order. The pin's `llSay` publishes each
/// message inside the call (`LSLSystemAPI.cs` 1542), so a later fault does
/// not take back what the script already said: the caller hands these on
/// once, then reports `error`. A refusal before anything ran has none.
#[derive(Debug)]
pub(crate) struct RegionFault {
    /// The drive's `llSay` messages before the fault, in order.
    pub(crate) says: Vec<HostSay>,
    /// The fault or refusal.
    pub(crate) error: ExecError,
    /// The script was killed by an unhandled error, as the pin's
    /// `TerminateWithError` kills it (Q336): `error` carries the engine's
    /// message, the pin's `e.Message`.
    pub(crate) killed: bool,
}

impl From<ExecError> for RegionFault {
    fn from(error: ExecError) -> Self {
        RegionFault {
            says: Vec::new(),
            error,
            killed: false,
        }
    }
}

/// The says a faulted drive copied out beside its fault. A record that
/// does not unpack is dropped: the fault is still reported.
fn faulted_says(
    says: &[u8],
    says_len: usize,
    trunc_says: i32,
    trunc_bytes: i32,
    trunc_observed: usize,
) -> Vec<HostSay> {
    report_truncation(trunc_says, trunc_bytes, trunc_observed);
    read_says(&says[..says_len.min(says.len())]).unwrap_or_default()
}

/// The longest OSSL gate denial the shim takes, in bytes. Keep this equal to
/// `FERROAN_EXECUTOR_OSSL_DENIAL_BYTES` in `src/ferroan_executor.h`. The
/// gate's master-switch text is a fixed sentence and an optional `(OWNER)`
/// prefix, far under it.
pub(crate) const OSSL_DENIAL_BYTES: usize = 1024;

/// The OSSL gate's master switch for every script the calling thread runs
/// from now on (Q418). `None` turns it on. `Some(text)` turns it off: a call
/// of an `os*` name no row has bound kills the script with `text`, as the
/// pin's tick catch stops a script on the gate's `VMException`. Returns
/// false, and changes nothing, when `text` is longer than
/// [`OSSL_DENIAL_BYTES`].
pub(crate) fn set_ossl_denial(denial: Option<&str>) -> bool {
    let bytes = denial.map(str::as_bytes).unwrap_or(&[]);
    if bytes.len() > OSSL_DENIAL_BYTES {
        return false;
    }
    // SAFETY: ownership: `bytes` is borrowed for the call and the shim copies
    // it into its own thread-local string before returning; it keeps no
    // pointer. Lifetime: the slice outlives the call. Threading: the value
    // is thread-local in the shim, so it only affects scripts this thread
    // runs, and the call does not touch any engine state. Bounds: the length
    // is the slice's own and is at most OSSL_DENIAL_BYTES, the cap the shim
    // checks again; an empty slice passes a dangling but unread pointer with
    // length 0.
    let code = unsafe { ferroan_executor_set_ossl_denial(bytes.as_ptr().cast(), bytes.len()) };
    code == 0
}

/// The longest count of named OSSL verdicts the shim takes, in entries, and
/// the longest a verdict's name is, in bytes. Keep these equal to
/// `FERROAN_EXECUTOR_OSSL_NAMED_MAX` and `FERROAN_EXECUTOR_OSSL_NAME_BYTES` in
/// `src/ferroan_executor.h`. A row gates on a key of its own only where the
/// pin's body passes one, which is one name in this row's eleven; eight leaves
/// room for a family to grow. A name is an LSL function name, far under 64
/// bytes. Neither cap bounds outside input, so neither carries a limit id in
/// `docs/LIMITS.md`: the table is built here from `NAMED_GATE_KEYS` in
/// `thread.rs`, a compile-time constant, and the denial text is the gate's own,
/// capped the way `OSSL_DENIAL_BYTES` caps the master switch's.
pub(crate) const OSSL_NAMED_MAX: usize = 8;
pub(crate) const OSSL_NAMED_NAME_BYTES: usize = 64;

/// One named OSSL verdict across the boundary: the name the patched compiler
/// imports a call of from, and the gate's denial text for it. Mirrors
/// `FerroanOsslNamedVerdict` in `ferroan_executor.h`.
#[repr(C)]
struct FerroanOsslNamedVerdict {
    name: *const c_char,
    name_len: usize,
    denial: *const c_char,
    denial_len: usize,
}

/// Installs the named OSSL verdicts for every script the calling thread runs
/// from now on (Q345), replacing whatever was there. Each entry is a name the
/// shim asks about and the gate's denial text for it; a name the gate allows
/// is left out, and an empty denial is one the shim reads as allowed. A body
/// the pin gates on a key of its own — `osMax`, which the pin gates on
/// `osGetRezzingObject` (`LSLSystemAPI.cs` 12406-12410, TB288) — asks for its
/// name and kills the script with the text when the table carries one, as the
/// pin's gate throws a `VMException` the tick catch stops the script on
/// (`OsslGate.cs` 121-128).
///
/// Returns false, and changes nothing, when `verdicts` is longer than
/// [`OSSL_NAMED_MAX`], a name is longer than [`OSSL_NAMED_NAME_BYTES`], a
/// denial is longer than [`OSSL_DENIAL_BYTES`], or two entries carry one name.
pub(crate) fn set_ossl_named_verdicts(verdicts: &[(&str, &str)]) -> bool {
    if verdicts.len() > OSSL_NAMED_MAX {
        return false;
    }
    let mut block: Vec<FerroanOsslNamedVerdict> = Vec::with_capacity(verdicts.len());
    let mut seen: Vec<&str> = Vec::with_capacity(verdicts.len());
    for (name, denial) in verdicts {
        let name_bytes = name.as_bytes();
        let denial_bytes = denial.as_bytes();
        if name_bytes.len() > OSSL_NAMED_NAME_BYTES || denial_bytes.len() > OSSL_DENIAL_BYTES {
            return false;
        }
        // Two entries for one name would leave the shim answering whichever
        // came first, which is a bug here rather than a verdict.
        if seen.contains(name) {
            return false;
        }
        seen.push(name);
        block.push(FerroanOsslNamedVerdict {
            name: name_bytes.as_ptr().cast(),
            name_len: name_bytes.len(),
            denial: denial_bytes.as_ptr().cast(),
            denial_len: denial_bytes.len(),
        });
    }
    let count = match i32::try_from(block.len()) {
        Ok(count) => count,
        // Unreachable: `verdicts` is at most OSSL_NAMED_MAX entries.
        Err(_) => return false,
    };
    // SAFETY: ownership: `block` is owned here and outlives the call, and the
    // shim copies every entry into its own thread-local table before
    // returning; it keeps no pointer into this block or into `verdicts`.
    // Lifetime: the two byte slices each borrow a `&str` the caller's slice
    // outlives the call with. Threading: the table is thread-local in the
    // shim, so it only affects scripts this thread runs, and the call touches
    // no engine state. Bounds: `count` is `block.len()`, at most
    // OSSL_NAMED_MAX, and every length above was checked against its own cap
    // before the pointer was taken; an empty name or denial passes a dangling
    // but unread pointer with length 0, which the shim checks again.
    let code = unsafe { ferroan_executor_set_ossl_named_verdicts(block.as_ptr(), count) };
    code == 0
}

// ── The engine state the Q348 format-string bindings read (P4.F1.13b) ─────
//
// The OSSL gate and the two engine throttles are per-region facts the script
// thread's command loop delivers, as the gate's master-switch denial travels
// to the shim beside it. The bindings run on the script thread inside a
// drive, so thread-locals are the same thread that reads them; a thread that
// never receives either runs the pin's defaults: no gate (the switch on, as
// `OsslGate(null)` is) and both throttles on (`PhloxEngine.cs` 185, 203-204).

// The gate's per-function checks read the session's host and item facts
// too (Q347), which the script thread sets around each drive.

thread_local! {
    /// The region's OSSL gate, stored when the script thread's `Ossl`
    /// command carries it (Q347). [`set_ossl_denial`] beside it carries the
    /// master switch's text to the shim's placeholders; the per-function
    /// checks read this. A thread that never got a gate runs with the switch
    /// on, as the pin's `OsslGate(null)` does.
    static OSSL_GATE: RefCell<Option<Arc<OsslGate>>> = const { RefCell::new(None) };
    /// The held session's host and item facts, set around each drive. The
    /// nil default stands for a script whose facts the thread does not hold
    /// (a restored thread, a default-script run).
    static OSSL_FACTS: RefCell<GateFacts> = RefCell::new(GateFacts::default());
    /// `[InWorldz.Phlox] FormatStringThrottle` (`PhloxEngine.cs` 310).
    static FORMAT_THROTTLE: Cell<bool> = const { Cell::new(true) };
    /// `[InWorldz.Phlox] ChatThrottle` (`PhloxEngine.cs` 304), read by the
    /// over-limit shout's and the codec shout's `ChatSleep`
    /// ([`chat_throttle`]).
    static CHAT_THROTTLE: Cell<bool> = const { Cell::new(true) };
    /// The `iwFormatString` walk's clock on this thread: `None` runs the real
    /// monotonic one ([`crate::functions::engine_now_ms`]), the binding's
    /// production source. A test installs an advancing or a frozen clock — the
    /// way the recording injects the pin's engine clock — so the binding's
    /// throttle wiring is provable without wall time; no production path
    /// installs one.
    static FORMAT_CLOCK: RefCell<Option<Arc<dyn Fn() -> u64>>> = const { RefCell::new(None) };
}

/// Put the region's gate in front of the bound `os*` bodies on this thread
/// (Q348). `None` runs without a gate, the pin's `OsslGate(null)` stance.
/// The command loop calls this where it calls [`set_ossl_denial`], so the
/// master switch and the per-function test arrive together; the body's gate
/// test is the whole [`OsslGate::check_call`], master switch included.
pub(crate) fn set_ossl_gate_state(gate: Option<Arc<OsslGate>>) {
    OSSL_GATE.with(|slot| {
        *slot.borrow_mut() = gate;
    });
}

/// Sets the held session's facts for the drives that follow, until the next
/// call (Q347). `None` restores the nil default. The script thread calls this
/// around each drive, which runs on that thread.
pub(crate) fn set_drive_facts(facts: Option<GateFacts>) {
    OSSL_FACTS.with(|slot| *slot.borrow_mut() = facts.unwrap_or_default());
}

/// One `os*` body's gate line — the pin's `OsslCheck`, the master switch
/// first and then the per-function test (`OsslGate.cs` 115-128, 133-247).
/// `Err` carries the exact text the pin throws, and the caller turns it into
/// the script stop. The world is [`NoWorld`]: the estate, parcel and god
/// tokens need Phase 5 data, and a call allowed only for one of them is
/// refused with the pin's text, as the gate's own row records.
fn ossl_check(level: ThreatLevel, function: &str) -> Result<(), String> {
    let gate = OSSL_GATE.with(|slot| slot.borrow().clone());
    let Some(gate) = gate else {
        return Ok(());
    };
    let facts = OSSL_FACTS.with(|slot| *slot.borrow());
    gate.check_call(level, function, &facts.call_context(), &NoWorld)
        .map_err(|error| error.to_string())
}

/// The region's two engine throttles for the `iwFormatString` body on this
/// thread (Q348). The command loop calls this from
/// [`crate::ScriptThread::set_engine_throttles`].
pub(crate) fn set_engine_throttles(format_string_throttle: bool, chat_throttle: bool) {
    FORMAT_THROTTLE.with(|value| value.set(format_string_throttle));
    CHAT_THROTTLE.with(|value| value.set(chat_throttle));
}

fn engine_throttles() -> (bool, bool) {
    let format_string_throttle = FORMAT_THROTTLE.with(|value| value.get());
    let chat_throttle = CHAT_THROTTLE.with(|value| value.get());
    (format_string_throttle, chat_throttle)
}

/// The region's `[InWorldz.Phlox] ChatThrottle` on this thread (Q349).
///
/// The pin's `ChatSleep` tests this switch before it calls `ScriptSleep(15)`
/// (`LSLSystemAPI.cs` 258-261 at Pin10 `7dbaf74dd6`), and `ChatSleep` is what
/// `ScriptShoutError` (269-272) reaches after its shout — so every shout that
/// pauses reads the cell here: the format walk's over-limit shout
/// (`functions/formatstrings.rs` 321-336) and the codec's (`halcyon.rs`'s
/// `EngineHost`). A thread that never got them runs both on, the pin's defaults
/// (`PhloxEngine.cs` 185 and 203-204).
pub(crate) fn chat_throttle() -> bool {
    CHAT_THROTTLE.with(|value| value.get())
}

/// Install (or clear, with `None`) the `iwFormatString` walk's clock on this
/// thread (Q348). Test-only: production runs the real monotonic clock, and
/// the recording's observables compare through the port's own injected-clock
/// entry, so nothing in a shipped path installs one.
#[cfg(test)]
pub(crate) fn set_format_clock(clock: Option<Arc<dyn Fn() -> u64>>) {
    FORMAT_CLOCK.with(|slot| {
        *slot.borrow_mut() = clock;
    });
}

/// Open one fresh region start of a loaded prim's LSL item through the shim
/// and keep it.
///
/// `change` is the `changed()` argument (`CHANGED_REGION_START` for a region
/// start). `post_on_rez` and `start_parameter` are the rez's two load facts
/// (Q450b): a non-zero `post_on_rez` posts `on_rez` with the load — after
/// `state_entry` and before the arrival changed, the pin's post order
/// (`PhloxExecutionScheduler.cs` 536-549 at Pin10) — carrying
/// `start_parameter`, which the instance keeps for `llGetStartParameter`
/// (Q508's read; the pin does not persist it, SVC-2251). The agent-inventory
/// rez door passes `0` and true (`InventoryAccessModule.cs` 1114); a region
/// start passes false and 0. `run` false is the parcel-paused start: the
/// source is compiled and the queued events reported, and nothing runs.
/// `url` is the region's URL module for the session's four URL calls
/// (P4.F3.9, Q373); `None` is the missing module, and the calls answer the
/// pin's no-module returns (`LSLSystemAPI.cs` 15393-15422). The script thread
/// is the caller. The source is bounded by [`CHUNK_BYTES`] before the call and
/// goes through the reference asset text conversion ([`asset_text`]) before it
/// is compiled. A first drive that faults reports the says it made before the
/// fault with it ([`RegionFault`]), and a kill reports itself as one.
///
/// `facts` are the session's OSSL gate facts (Q347), in place for the drives
/// inside this call and cleared once they are: a later drive that is not this
/// session's must not read a stale session's host. The reply carries the
/// start drive's minimum event delay observations beside the record
/// ([`RegionDrive`], P4.10).
#[allow(clippy::too_many_arguments)]
pub(crate) fn region_open(
    source: &[u8],
    change: i32,
    post_on_rez: bool,
    start_parameter: i32,
    run: bool,
    clock: crate::stats::RegionClock,
    facts: Option<GateFacts>,
    url: Option<Arc<dyn UrlHost>>,
) -> Result<(RegionSession, RegionStart, RegionDrive), RegionFault> {
    set_drive_facts(facts);
    let result = region_open_inner(
        source,
        change,
        post_on_rez,
        start_parameter,
        run,
        clock,
        url,
    );
    set_drive_facts(None);
    result
}

fn region_open_inner(
    source: &[u8],
    change: i32,
    post_on_rez: bool,
    start_parameter: i32,
    run: bool,
    clock: crate::stats::RegionClock,
    url: Option<Arc<dyn UrlHost>>,
) -> Result<(RegionSession, RegionStart, RegionDrive), RegionFault> {
    install_limit_report();
    admit_source_len(source.len())?;
    let text = asset_text(source);
    let mut says = says_buffer();
    let mut says_len = 0usize;
    let mut truncated = 0i32;
    let mut trunc_says = 0i32;
    let mut trunc_bytes = 0i32;
    let mut trunc_observed = 0usize;
    let mut queued_state_entry = 0i32;
    let mut queued_changed = 0i32;
    let mut queued_on_rez = 0i32;
    let mut ran_state_entry = 0i32;
    let mut ran_changed = 0i32;
    let mut ran_on_rez = 0i32;
    let mut sleep = 0f32;
    let mut finished = 0i32;
    let mut killed = 0i32;
    let mut min_delay_ms = 0i32;
    let mut start_events = [0i32; REGION_START_SLICES as usize];
    let mut start_floors = [0i32; REGION_START_SLICES as usize];
    // The arrays' length crosses the boundary as the shim's fill capacity,
    // the way `ran_count`'s does.
    let mut start_count = start_events.len() as i32;
    let mut state_changed = 0i32;
    let mut timer_requested = 0i32;
    let mut timer_seconds = 0f64;
    let mut ran_codes = [0i32; REGION_START_SLICES as usize];
    // The array's length crosses the boundary as the shim's fill capacity,
    // the way says_cap and err_cap do.
    let mut ran_count = ran_codes.len() as i32;
    let mut compile_refused = 0i32;
    let mut lane_parked = 0i32;
    // The reset and state-change observations (Q245).
    let mut reset = 0i32;
    let mut timer_carried = 0i32;
    let mut listens = 0i32;
    let mut url_dropped = 0u64;
    let mut err = [0u8; ERR_BYTES];
    // The bridge's box: the engine's record copies the struct, and the box
    // rides the session until its handle closes (P4.F3.9). A null bridge
    // struct is the missing module, and the call takes a null pointer.
    let box_ptr = url.map(|host| Box::into_raw(Box::new(UrlBridgeBox { host })));
    let mut bridge = FerroanUrlBridge {
        user: ptr::null_mut(),
        request: Some(url_request_tramp),
        free_urls: Some(url_free_tramp),
        release: Some(url_release_tramp),
    };
    if let Some(boxed) = box_ptr {
        bridge.user = boxed.cast();
    }
    let bridge_arg = if box_ptr.is_some() {
        &bridge as *const FerroanUrlBridge
    } else {
        ptr::null()
    };
    // SAFETY:
    // Ownership: the call returns the one handle of this session. This
    // value frees it through `ferroan_executor_region_close` in `Drop`, and
    // nothing else frees it. The bridge box belongs to the returned
    // `RegionSession`, which frees it after the handle closes; a refused
    // open frees it here. `text` is borrowed for the call: the shim
    // compiles and copies what it reads. `says` and `err` are ours, and the
    // shim copies the record into `says`.
    // Lifetime: the shim keeps `says`, `err` and the integer outs for the
    // call only, and the record keeps a copy of the bridge struct; the
    // struct's `user` points at the box, which outlives the handle. The
    // record's host context points into the session itself, never into
    // anything the caller owns.
    // Threading: the script thread is the caller; the handle is opened,
    // driven and closed on this thread, and `RegionSession` is not `Send`.
    // A say callback and the bridge entries run on this same thread, and
    // the shim flags a say from another.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`, checked above, and
    // `text` is no longer than `source`. `says.len()` is `SAYS_BUFFER`,
    // the outbox cap the shim packs into. `err.len()` is the capacity the
    // shim writes. `ran_codes` is the ran-event array,
    // and its length crosses the boundary as the fill capacity
    // (`ran_count`), the way `says_cap` and `err_cap` do. The two event
    // arrays are `REGION_START_SLICES` entries each, and their lengths
    // cross the boundary as the fill capacity (`start_count`), the way
    // `ran_count`'s does; the shim bounds its list to that and to the
    // constant (one handler start per slice); `read_drive` clamps the
    // copied count again.
    let raw = unsafe {
        ferroan_executor_region_open(
            text.as_ptr(),
            text.len(),
            change,
            start_parameter,
            c_int::from(post_on_rez),
            c_int::from(run),
            clock.sim_fps,
            clock.time_dilation,
            says.as_mut_ptr(),
            says.len(),
            &mut says_len,
            &mut truncated,
            &mut trunc_says,
            &mut trunc_bytes,
            &mut trunc_observed,
            &mut queued_state_entry,
            &mut queued_changed,
            &mut queued_on_rez,
            &mut ran_state_entry,
            &mut ran_changed,
            &mut ran_on_rez,
            &mut sleep,
            &mut finished,
            &mut killed,
            &mut min_delay_ms,
            &mut start_count,
            start_events.as_mut_ptr(),
            start_floors.as_mut_ptr(),
            &mut state_changed,
            &mut timer_requested,
            &mut timer_seconds,
            &mut ran_count,
            ran_codes.as_mut_ptr(),
            &mut compile_refused,
            &mut lane_parked,
            &mut reset,
            &mut timer_carried,
            &mut listens,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
            bridge_arg,
            &mut url_dropped,
        )
    };
    report_url_dropped(url_dropped);
    if raw.is_null() {
        if let Some(boxed) = box_ptr {
            // SAFETY: the box this call allocated and nothing else holds;
            // the open was refused, so no session owns it.
            unsafe { drop(Box::from_raw(boxed)) };
        }
        // The compile phase refused the source: nothing ran, so there are no
        // says. The script thread turns a YEngine-routed compile refusal
        // into the refusal (thread.rs); any other failure is ordinary.
        let error = if compile_refused != 0 {
            ExecError::Compile(message_from(&err))
        } else {
            ExecError::Engine(message_from(&err))
        };
        return Err(RegionFault {
            says: faulted_says(&says, says_len, trunc_says, trunc_bytes, trunc_observed),
            error,
            killed: killed != 0,
        });
    }
    let ran_count = ran_count.max(0).min(ran_codes.len() as i32) as usize;
    let start = read_start(
        &says,
        says_len,
        truncated,
        trunc_says,
        trunc_bytes,
        trunc_observed,
        queued_state_entry,
        queued_changed,
        queued_on_rez,
        ran_state_entry,
        ran_changed,
        ran_on_rez,
        sleep,
        finished,
        timer_requested,
        timer_seconds,
        &ran_codes[..ran_count],
        0,
        lane_parked,
        reset,
        timer_carried,
        listens,
    );
    let drive = read_drive(
        min_delay_ms,
        start_count,
        &start_events,
        &start_floors,
        state_changed,
    );
    match start {
        Ok(start) => Ok((
            RegionSession {
                raw,
                bridge: box_ptr.unwrap_or_else(ptr::null_mut),
                _nosend: PhantomData,
            },
            start,
            drive,
        )),
        Err(error) => {
            // The session owns both frees now: closing the handle ends the
            // engine's calls through the bridge, and the box goes with it.
            drop(RegionSession {
                raw,
                bridge: box_ptr.unwrap_or_else(ptr::null_mut),
                _nosend: PhantomData,
            });
            Err(error.into())
        }
    }
}

/// One region start that carries an imported state (Q247): the record the
/// drive produced, the drive's minimum event delay observations, the engine's
/// state register after the import and the drive, and whether the engine
/// took the import.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DocumentRestore {
    /// The record [`region_open`] would have produced for the same source:
    /// says, ran events, sleep and finished readouts. `queued_state_entry`
    /// is always false — the import posts none — and `queued_changed` is
    /// the document's Running flag conjoined with the imported state
    /// handling `changed()`.
    pub start: RegionStart,
    /// The drive's minimum event delay observations (P4.10), as
    /// [`region_open`]'s third reply element is: the floor the imported
    /// state's `llMinEventDelay` left, the deadline its handler starts
    /// armed and the trace's lines.
    pub drive: RegionDrive,
    /// The engine's `mCurrentState` after the import and the drive: the
    /// index the recording's `state` line resolves through the name table.
    pub current_state: i32,
    /// `importState` took the index. The refusal is the host-bug net — the
    /// index comes from the same name table the plan resolved — and it
    /// faults the script, so a false here never reaches a held session.
    pub imported: bool,
}

/// One region start of an LSL script with its imported state document
/// applied (P4.13a, Q247).
///
/// `blob` is the encoded globals [`crate::plan_document`] placed, `state`
/// the index its plan resolved, `running` the document's flag and
/// `granter`/`perms_mask` the grant the document's `<Permissions>` case
/// left the reader holding (P4.13d, Q250) — the granter its canonical text,
/// which the shim bounds at [`PERMS_KEY_BYTES`] as contract hygiene; everything
/// else is [`region_open`]'s. The blob parse's budget and depth crossings
/// report through their snapshot limit ids, as the snapshot path's do, and
/// the script thread answers them with the fresh default start the pin's
/// reader answers a failed read with.
///
/// # Errors
///
/// Returns [`RegionFault`] for every way the open or the drive fails, with
/// the says the drive made before the fault and the kill flag as
/// [`region_open`] does; [`ExecError::SnapshotParse`] and
/// [`ExecError::SnapshotDepth`] mark the blob's bound crossings.
#[allow(clippy::too_many_arguments)]
pub(crate) fn region_open_document(
    source: &[u8],
    blob: &[u8],
    state: i32,
    running: bool,
    granter: &str,
    perms_mask: i32,
    change: i32,
    run: bool,
    clock: crate::stats::RegionClock,
    facts: Option<GateFacts>,
    url: Option<Arc<dyn UrlHost>>,
) -> Result<(RegionSession, DocumentRestore), RegionFault> {
    set_drive_facts(facts);
    let result = region_open_document_inner(
        source, blob, state, running, granter, perms_mask, change, run, clock, url,
    );
    set_drive_facts(None);
    result
}

#[allow(clippy::too_many_arguments)]
fn region_open_document_inner(
    source: &[u8],
    blob: &[u8],
    state: i32,
    running: bool,
    granter: &str,
    perms_mask: i32,
    change: i32,
    run: bool,
    clock: crate::stats::RegionClock,
    url: Option<Arc<dyn UrlHost>>,
) -> Result<(RegionSession, DocumentRestore), RegionFault> {
    install_limit_report();
    admit_source_len(source.len())?;
    let blob_len = u64::try_from(blob.len()).unwrap_or(u64::MAX);
    if blob_len > crate::snapshot::SNAPSHOT_BYTES {
        refuse(
            SCRIPT_SNAPSHOT_BYTES,
            Kind::Hard,
            crate::snapshot::SNAPSHOT_BYTES,
            blob_len,
            "script.snapshot",
        );
        return Err(ExecError::Snapshot.into());
    }
    let text = asset_text(source);
    let mut says = says_buffer();
    let mut says_len = 0usize;
    let mut truncated = 0i32;
    let mut trunc_says = 0i32;
    let mut trunc_bytes = 0i32;
    let mut trunc_observed = 0usize;
    let mut queued_state_entry = 0i32;
    let mut queued_changed = 0i32;
    let mut ran_state_entry = 0i32;
    let mut ran_changed = 0i32;
    let mut sleep = 0f32;
    let mut finished = 0i32;
    let mut killed = 0i32;
    let mut min_delay_ms = 0i32;
    let mut start_events = [0i32; REGION_START_SLICES as usize];
    let mut start_floors = [0i32; REGION_START_SLICES as usize];
    // The arrays' length crosses the boundary as the shim's fill capacity,
    // the way `ran_count`'s does.
    let mut start_count = start_events.len() as i32;
    let mut state_changed = 0i32;
    let mut timer_requested = 0i32;
    let mut timer_seconds = 0f64;
    let mut ran_codes = [0i32; REGION_START_SLICES as usize];
    // The array's length crosses the boundary as the shim's fill capacity,
    // the way says_cap and err_cap do.
    let mut ran_count = ran_codes.len() as i32;
    let mut compile_refused = 0i32;
    let mut lane_parked = 0i32;
    // The reset and state-change observations (Q245).
    let mut reset = 0i32;
    let mut timer_carried = 0i32;
    let mut listens = 0i32;
    let mut current_state = 0i32;
    let mut imported = 0i32;
    let mut parse_fault = 0i32;
    let mut parse_observed = 0usize;
    let mut url_dropped = 0u64;
    let mut err = [0u8; ERR_BYTES];
    // The bridge's box: the engine's record copies the struct, and the box
    // rides the session until its handle closes, as in region_open.
    let box_ptr = url.map(|host| Box::into_raw(Box::new(UrlBridgeBox { host })));
    let mut bridge = FerroanUrlBridge {
        user: ptr::null_mut(),
        request: Some(url_request_tramp),
        free_urls: Some(url_free_tramp),
        release: Some(url_release_tramp),
    };
    if let Some(boxed) = box_ptr {
        bridge.user = boxed.cast();
    }
    let bridge_arg = if box_ptr.is_some() {
        &bridge as *const FerroanUrlBridge
    } else {
        ptr::null()
    };
    // SAFETY:
    // Ownership: the call returns the one handle of this session. This
    // value frees it through `ferroan_executor_region_close` in `Drop`, and
    // nothing else frees it. The bridge box belongs to the returned
    // `RegionSession`, which frees it after the handle closes; a refused
    // open frees it here. `source`, `blob`, `granter`, `says` and `err` are
    // borrowed for the call: the shim compiles and copies what it reads.
    // Lifetime: the shim keeps `says`, `err`, `current_state`, `imported`,
    // `parse_fault`, `parse_observed` and the integer outs for the call
    // only, and the record keeps copies of the bridge struct and the grant
    // text; the struct's `user` points at the box, which outlives the
    // handle. The record's host context points into the session itself,
    // never into anything the caller owns.
    // Threading: the script thread is the caller; the handle is opened,
    // driven and closed on this thread, and `RegionSession` is not `Send`.
    // A say callback and the bridge entries run on this same thread, and
    // the shim flags a say from another.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`, checked above, and
    // `text` is no longer than `source`. `blob.len()` is at most
    // `SNAPSHOT_BYTES`, checked above. `granter` is the plan's canonical key
    // text and its length the shim bounds at `PERMS_KEY_BYTES`, refusing the
    // open past it. `says.len()` is `SAYS_BUFFER`, the
    // outbox cap the shim packs into. `err.len()` is the capacity the shim
    // writes. `ran_codes` is the ran-event array, and its length crosses
    // the boundary as the fill capacity (`ran_count`), the way `says_cap`
    // and `err_cap` do. The two event arrays are `REGION_START_SLICES`
    // entries each, and their lengths cross the boundary as the fill
    // capacity (`start_count`), the way `ran_count`'s does; the shim bounds
    // its list to that and to the constant (one handler start per slice);
    // `read_drive` clamps the copied count again.
    let raw = unsafe {
        ferroan_executor_region_open_document(
            text.as_ptr(),
            text.len(),
            blob.as_ptr(),
            blob.len(),
            c_int::from(state),
            c_int::from(running),
            granter.as_ptr().cast::<c_char>(),
            granter.len(),
            perms_mask,
            change,
            c_int::from(run),
            clock.sim_fps,
            clock.time_dilation,
            says.as_mut_ptr(),
            says.len(),
            &mut says_len,
            &mut truncated,
            &mut trunc_says,
            &mut trunc_bytes,
            &mut trunc_observed,
            &mut queued_state_entry,
            &mut queued_changed,
            &mut ran_state_entry,
            &mut ran_changed,
            &mut sleep,
            &mut finished,
            &mut killed,
            &mut min_delay_ms,
            &mut start_count,
            start_events.as_mut_ptr(),
            start_floors.as_mut_ptr(),
            &mut state_changed,
            &mut timer_requested,
            &mut timer_seconds,
            &mut ran_count,
            ran_codes.as_mut_ptr(),
            &mut compile_refused,
            &mut lane_parked,
            &mut reset,
            &mut timer_carried,
            &mut listens,
            &mut current_state,
            &mut imported,
            &mut parse_fault,
            &mut parse_observed,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
            bridge_arg,
            &mut url_dropped,
        )
    };
    report_url_dropped(url_dropped);
    if raw.is_null() {
        if let Some(boxed) = box_ptr {
            // SAFETY: the box this call allocated and nothing else holds;
            // the open was refused, so no session owns it.
            unsafe { drop(Box::from_raw(boxed)) };
        }
        // The blob parse's crossings report through their snapshot limit
        // ids, as the snapshot path's do, and the script thread answers
        // them with the fresh default start. The compile refusal is the
        // compile phase, flagged so the thread turns a YEngine-routed one
        // into the refusal; anything else is ordinary.
        if parse_fault == 2 {
            let budget = u64::try_from(SNAPSHOT_PARSE_BUDGET).unwrap_or(u64::MAX);
            let observed = u64::try_from(parse_observed).unwrap_or(u64::MAX);
            refuse(
                SCRIPT_SNAPSHOT_PARSE_BYTES,
                Kind::Hard,
                budget,
                observed,
                "script.snapshot",
            );
            return Err(ExecError::SnapshotParse.into());
        }
        if parse_fault == 3 {
            let bound = u64::try_from(SNAPSHOT_DEPTH).unwrap_or(u64::MAX);
            let observed = u64::try_from(parse_observed).unwrap_or(u64::MAX);
            refuse(
                SCRIPT_SNAPSHOT_DEPTH,
                Kind::Hard,
                bound,
                observed,
                "script.snapshot",
            );
            return Err(ExecError::SnapshotDepth.into());
        }
        let error = if compile_refused != 0 {
            ExecError::Compile(message_from(&err))
        } else {
            ExecError::Engine(message_from(&err))
        };
        return Err(RegionFault {
            says: faulted_says(&says, says_len, trunc_says, trunc_bytes, trunc_observed),
            error,
            killed: killed != 0,
        });
    }
    let ran_count = ran_count.max(0).min(ran_codes.len() as i32) as usize;
    let start = read_start(
        &says,
        says_len,
        truncated,
        trunc_says,
        trunc_bytes,
        trunc_observed,
        queued_state_entry,
        queued_changed,
        // The document door's request carries no PostOnRez fact and its
        // out set has no on_rez scalars, so the record reports no on_rez
        // post, as a region start never posts one.
        0,
        ran_state_entry,
        ran_changed,
        0,
        sleep,
        finished,
        timer_requested,
        timer_seconds,
        &ran_codes[..ran_count],
        0,
        lane_parked,
        reset,
        timer_carried,
        listens,
    );
    let drive = read_drive(
        min_delay_ms,
        start_count,
        &start_events,
        &start_floors,
        state_changed,
    );
    match start {
        Ok(start) => Ok((
            RegionSession {
                raw,
                bridge: box_ptr.unwrap_or_else(ptr::null_mut),
                _nosend: PhantomData,
            },
            DocumentRestore {
                start,
                drive,
                current_state,
                imported: imported != 0,
            },
        )),
        Err(error) => {
            // The session owns both frees now: closing the handle ends the
            // engine's calls through the bridge, and the box goes with it.
            drop(RegionSession {
                raw,
                bridge: box_ptr.unwrap_or_else(ptr::null_mut),
                _nosend: PhantomData,
            });
            Err(error.into())
        }
    }
}

/// Drive one kept region-start session once and report its record.
///
/// The scheduler served the sleep: the shim clears it before the window,
/// resumes any handler in flight, commits a pending state change and runs
/// the pending state bits and the posted changed. `head` is the front of the
/// session's posted queue (P4.6): the shim delivers it when the session
/// reaches its delivery point and reports the outcome in the record. A drive
/// that stops with `sleep` above zero parked the script again; `finished`
/// says the sequence ran to its end. The script thread owns the session. A
/// drive that faults reports the says it made before the fault with it
/// ([`RegionFault`]), and a kill reports itself as one.
///
/// `facts` are the session's OSSL gate facts (Q347), in place for the drive
/// and cleared once it is, as [`region_open`] holds them. The reply carries
/// the drive's minimum event delay observations beside the record
/// ([`RegionDrive`], P4.10).
pub(crate) fn region_continue(
    session: &mut RegionSession,
    clock: crate::stats::RegionClock,
    facts: Option<GateFacts>,
    head: Option<crate::events::PostRef<'_>>,
) -> Result<(RegionStart, RegionDrive), RegionFault> {
    set_drive_facts(facts);
    let result = region_continue_inner(session, clock, head);
    set_drive_facts(None);
    result
}

fn region_continue_inner(
    session: &mut RegionSession,
    clock: crate::stats::RegionClock,
    head: Option<crate::events::PostRef<'_>>,
) -> Result<(RegionStart, RegionDrive), RegionFault> {
    let mut says = says_buffer();
    let mut says_len = 0usize;
    let mut truncated = 0i32;
    let mut trunc_says = 0i32;
    let mut trunc_bytes = 0i32;
    let mut trunc_observed = 0usize;
    let mut queued_state_entry = 0i32;
    let mut queued_changed = 0i32;
    let mut queued_on_rez = 0i32;
    let mut ran_state_entry = 0i32;
    let mut ran_changed = 0i32;
    let mut ran_on_rez = 0i32;
    let mut sleep = 0f32;
    let mut finished = 0i32;
    let mut min_delay_ms = 0i32;
    let mut start_events = [0i32; REGION_START_SLICES as usize];
    let mut start_floors = [0i32; REGION_START_SLICES as usize];
    // The arrays' length crosses the boundary as the shim's fill capacity,
    // the way `ran_count`'s does.
    let mut start_count = start_events.len() as i32;
    let mut state_changed = 0i32;
    let mut head_outcome = 0i32;
    let mut timer_requested = 0i32;
    let mut timer_seconds = 0f64;
    let mut ran_codes = [0i32; REGION_START_SLICES as usize];
    // The array's length crosses the boundary as the shim's fill capacity,
    // the way says_cap and err_cap do.
    let mut ran_count = ran_codes.len() as i32;
    let mut lane_parked = 0i32;
    // The reset and state-change observations (Q245).
    let mut reset = 0i32;
    let mut timer_carried = 0i32;
    let mut listens = 0i32;
    let mut url_dropped = 0u64;
    let mut err = [0u8; 512];
    // The posted head: the front of the session's queue, handed to the drive
    // to deliver. The listen, remote_data and dataserver payloads stay in
    // the queue for the call's duration; the shim reads them only while the
    // engine sets up the handler's arguments.
    let (
        head_kind,
        head_channel,
        head_name,
        head_name_len,
        head_key,
        head_message,
        head_message_len,
        head_rd_type,
        head_rd_channel,
        head_rd_channel_len,
        head_rd_message,
        head_rd_message_len,
        head_rd_idata,
        head_rd_sdata,
        head_rd_sdata_len,
        head_event,
        head_count,
        head_pos_x,
        head_pos_y,
        head_pos_z,
        head_ds_key,
        head_ds_data,
        head_ds_data_len,
        head_lm_sender,
        head_lm_num,
        head_lm_text,
        head_lm_text_len,
        head_lm_key,
        head_change,
        head_ctrl_agent,
        head_ctrl_held,
        head_ctrl_change,
    );
    match head {
        Some(crate::events::PostRef::Listen(listen)) => {
            head_kind = 2;
            head_channel = listen.channel;
            head_name = listen.name.as_ptr();
            head_name_len = listen.name.len();
            head_key = listen.key.as_ptr();
            head_message = listen.message.as_ptr();
            head_message_len = listen.message.len();
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
        }
        Some(crate::events::PostRef::Timer) => {
            head_kind = 1;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
        }
        Some(crate::events::PostRef::RemoteData(remote)) => {
            head_kind = 3;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = remote.kind;
            head_rd_channel = remote.channel.as_ptr();
            head_rd_channel_len = remote.channel.len();
            head_rd_message = remote.message_id.as_ptr();
            head_rd_message_len = remote.message_id.len();
            head_rd_idata = remote.idata;
            head_rd_sdata = remote.sdata.as_ptr();
            head_rd_sdata_len = remote.sdata.len();
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
        }
        // The touch and collision events carry the engine event index, the
        // integer argument (`num_detected`, the detect record count) and the
        // vector argument (the land collision position) (Q272).
        Some(crate::events::PostRef::Object(object)) => {
            head_kind = 4;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = object.event.index();
            head_count = object.count();
            head_pos_x = object.pos[0];
            head_pos_y = object.pos[1];
            head_pos_z = object.pos[2];
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
        }
        Some(crate::events::PostRef::Dataserver(ds)) => {
            head_kind = 5;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_ds_key = ds.key.as_ptr();
            head_ds_data = ds.data.as_ptr();
            head_ds_data_len = ds.data.len();
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
        }
        // A link-message head (Q243) carries the sender's link number, the
        // message number, the text and the key. Its kind is 7: the rows were
        // cut apart and each claimed the next free kind, and main's is the
        // published one each time — Q375's dataserver event holds 5 and
        // Q273a's email event holds 6 — so this row takes the next free kind,
        // 7 (FERROAN_HEAD_LINK_MESSAGE in `ferroan_executor.h`).
        Some(crate::events::PostRef::LinkMessage(link)) => {
            head_kind = 7;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_lm_sender = link.sender_link;
            head_lm_num = link.num;
            head_lm_text = link.text.as_ptr();
            head_lm_text_len = link.text.len();
            head_lm_key = link.key.as_ptr();
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
        }
        Some(crate::events::PostRef::Changed(change)) => {
            // The part's changed mask (Q507): one integer, no payload. Code
            // 8 — `FERROAN_HEAD_CHANGED` in `ferroan_executor.h`, moved off 6
            // by the merge onto Q273a, whose email kind took it, and off 7 by
            // the merge onto Q243, whose link message took it.
            head_kind = 8;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_change = *change;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
        }
        Some(crate::events::PostRef::Control(control)) => {
            // The agent's key and the two flag words (Q475): the key rides
            // as the queue's 16 bytes, the shape the shim pushes whole. Code
            // 9 — `FERROAN_HEAD_CONTROL`, one past the changed kind's.
            head_kind = 9;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_change = 0;
            head_ctrl_agent = control.agent.as_ptr();
            head_ctrl_held = control.held;
            head_ctrl_change = control.changed;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
        }
        // An email head (Q273a) carries none of the listen, remote_data,
        // object or dataserver payload: its five values ride the packed
        // buffer below, which the boundary checks for its own kind
        // (FERROAN_HEAD_EMAIL in `ferroan_executor.h`, kind 6 — Q375's
        // dataserver event holds 5, Q272's object event holds 4, and Q243's
        // link message holds 7).
        Some(crate::events::PostRef::Email(_)) => {
            head_kind = 6;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            // This row's two kinds' own fields (Q507, Q475) and Q243's link
            // message's: an email head carries none of them, and the call
            // below reads all nine whatever the kind, so they take the
            // defaults the other arms give them.
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
        }
        // An object_rez head (Q450c) carries the tuple's defaults and nothing
        // else of them: its one value, the rezzed root's key, is the 16 bytes
        // the queue's payload holds and crosses as the binding below borrows,
        // the way the email head's packed mail does. The boundary refuses a
        // null key for this kind and ignores it for every other.
        Some(crate::events::PostRef::ObjectRez(_)) => {
            head_kind = 10;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
        }
        None => {
            head_kind = 0;
            head_channel = 0;
            head_name = core::ptr::null();
            head_name_len = 0;
            head_key = core::ptr::null();
            head_message = core::ptr::null();
            head_message_len = 0;
            head_rd_type = 0;
            head_rd_channel = core::ptr::null();
            head_rd_channel_len = 0;
            head_rd_message = core::ptr::null();
            head_rd_message_len = 0;
            head_rd_idata = 0;
            head_rd_sdata = core::ptr::null();
            head_rd_sdata_len = 0;
            head_event = 0;
            head_count = 0;
            head_pos_x = 0.0;
            head_pos_y = 0.0;
            head_pos_z = 0.0;
            head_ds_key = core::ptr::null();
            head_ds_data = core::ptr::null();
            head_ds_data_len = 0;
            head_lm_sender = 0;
            head_lm_num = 0;
            head_lm_text = core::ptr::null();
            head_lm_text_len = 0;
            head_lm_key = core::ptr::null();
            head_change = 0;
            head_ctrl_agent = core::ptr::null();
            head_ctrl_held = 0;
            head_ctrl_change = 0;
        }
    }
    // The posted `object_rez`'s key (Q450c): the rezzed root's 16 bytes,
    // borrowed out of the queue's payload for the call's duration, the way the
    // control head's agent is and for the same reason — the engine interns
    // them as a key and reads them whole while it sets up the handler's
    // argument. Every other kind passes null, and the boundary refuses a null
    // for this kind alone (`FERROAN_HEAD_OBJECT_REZ` in
    // `ferroan_executor.h`), so the null below is the kind's own statement and
    // not a default a later kind could inherit by accident.
    let head_oz_key: *const u8 = match head {
        Some(crate::events::PostRef::ObjectRez(root)) => root.as_ptr(),
        _ => core::ptr::null(),
    };
    // The `email` head's packed mail (Q273a). The four texts are not one
    // contiguous run in the queue's payload, so this is the one head whose
    // payload is packed rather than borrowed: four
    // `[u32 little-endian length][bytes]` runs in the event's own order, then
    // one `i32 little-endian` `numLeft`, the shape `push_email_args` in
    // executor.cpp walks. The pack cannot overflow: the four texts together are
    // bounded at `EMAIL_POST_BYTES` before the event is posted
    // (`admit_email_post`), and the overhead is four lengths and one integer,
    // which is the cap the shim checks the buffer at
    // (`FERROAN_EXECUTOR_EMAIL_POST_BYTES + 20`). A non-email head passes a
    // null buffer and no length, as the boundary refuses one for its kind.
    let mut email_wire: Vec<u8> = Vec::new();
    let (head_email, head_email_len);
    if let Some(crate::events::PostRef::Email(mail)) = head {
        for text in [
            &mail.time[..],
            &mail.sender[..],
            &mail.subject[..],
            &mail.message[..],
        ] {
            email_wire.extend_from_slice(&(text.len() as u32).to_le_bytes());
            email_wire.extend_from_slice(text);
        }
        email_wire.extend_from_slice(&mail.num_left.to_le_bytes());
        head_email = email_wire.as_ptr();
        head_email_len = email_wire.len();
    } else {
        head_email = core::ptr::null();
        head_email_len = 0;
    }
    // SAFETY:
    // Ownership: `raw` is the handle `region_open` returned and this value
    // still owns; the call does not free it. `says` and `err` are ours, and
    // the shim copies the record into `says`. The head's payload bytes are
    // borrowed from the session's posted queue, which outlives the call.
    // Lifetime: the shim keeps `says`, `err` and the integer outs for the
    // call only, does not keep `source` (there is none here), and does not
    // keep the head's payload: the engine reads it while it sets up the
    // handler's arguments, inside this call. The bridge box `RegionSession`
    // owns outlives every call through it.
    // Threading: the script thread is the caller and owns this value; it is
    // not `Send`. A say callback and the bridge entries run on this same
    // thread, and the shim flags a say from another.
    // Bounds: `says.len()` is `SAYS_BUFFER`, the
    // record cap the shim packs into. `err.len()` is the capacity the shim
    // writes. The head's lengths are at the caps the shim refuses a longer
    // event at (`POST_NAME_BYTES`, `POST_MESSAGE_BYTES` for a listen,
    // `POST_KEY_BYTES` and `POST_DATA_BYTES` for a remote_data, Q443,
    // `POST_DATASERVER_BYTES` for a dataserver, Q375,
    // `POST_LINK_TEXT_BYTES` for a link message's text, Q243), checked when
    // the event was posted, and at `EMAIL_POST_BYTES` plus its twenty bytes
    // of headers for an email, Q273a, checked when the event was posted and
    // again at the boundary. An object head's `head_count` is the detect
    // record count (bounded by `POST_DETECT_RECORDS` when posted, Q272) and
    // `head_event` is one the shim checks against the engine's
    // touch-to-land-collision range; the three `head_pos_*` floats are the
    // post's vector argument and hold finite values the post checked. A
    // control head's agent is the queue's fixed 16 bytes
    // (`ControlPost::agent`), non-null by shape, and a changed head's mask
    // is one integer; neither crosses as a length the shim must bound. An
    // `object_rez` head's `head_oz_key` (Q450c) is the queue's fixed 16 bytes
    // too — `SessionPost::ObjectRez`'s payload, borrowed by `root.as_ptr()`
    // from the `PostRef` the session's queue handed this drive, so it is
    // non-null exactly for that kind and null for every other, which the
    // boundary refuses for its own. Like the control agent it crosses as
    // neither a length nor an owned buffer: the payload is owned by the
    // session and outlives the call, and the shim reads it only while the
    // engine sets up the handler's argument, inside this call.
    // `ran_codes` is the ran-event array, and its length crosses the
    // boundary as the fill capacity (`ran_count`), the way `says_cap` and
    // `err_cap` do. The two event arrays are `REGION_START_SLICES` entries
    // each, and their lengths cross the boundary as the fill capacity
    // (`start_count`), the way `ran_count`'s does; the shim bounds its list
    // to that and to the constant; `read_drive` clamps the copied count
    // again.
    let code = unsafe {
        ferroan_executor_region_continue(
            session.raw,
            clock.sim_fps,
            clock.time_dilation,
            head_kind,
            head_channel,
            head_name,
            head_name_len,
            head_key,
            head_message,
            head_message_len,
            head_rd_type,
            head_rd_channel,
            head_rd_channel_len,
            head_rd_message,
            head_rd_message_len,
            head_rd_idata,
            head_rd_sdata,
            head_rd_sdata_len,
            head_event,
            head_count,
            head_pos_x,
            head_pos_y,
            head_pos_z,
            head_ds_key,
            head_ds_data,
            head_ds_data_len,
            head_change,
            head_ctrl_agent,
            head_ctrl_held,
            head_ctrl_change,
            head_email,
            head_email_len,
            head_lm_sender,
            head_lm_num,
            head_lm_text,
            head_lm_text_len,
            head_lm_key,
            head_oz_key,
            says.as_mut_ptr(),
            says.len(),
            &mut says_len,
            &mut truncated,
            &mut trunc_says,
            &mut trunc_bytes,
            &mut trunc_observed,
            &mut queued_state_entry,
            &mut queued_changed,
            &mut queued_on_rez,
            &mut ran_state_entry,
            &mut ran_changed,
            &mut ran_on_rez,
            &mut sleep,
            &mut finished,
            &mut min_delay_ms,
            &mut start_count,
            start_events.as_mut_ptr(),
            start_floors.as_mut_ptr(),
            &mut state_changed,
            &mut head_outcome,
            &mut timer_requested,
            &mut timer_seconds,
            &mut ran_count,
            ran_codes.as_mut_ptr(),
            &mut lane_parked,
            &mut reset,
            &mut timer_carried,
            &mut listens,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
            &mut url_dropped,
        )
    };
    report_url_dropped(url_dropped);
    if code == 2 {
        return Err(ExecError::Engine("say record exceeds the buffer".to_owned()).into());
    }
    if code != 0 {
        return Err(RegionFault {
            says: faulted_says(&says, says_len, trunc_says, trunc_bytes, trunc_observed),
            error: ExecError::Engine(message_from(&err)),
            // The shim's kill code: the script was stopped by an unhandled
            // error, and `err` carries the engine's message (Q336).
            killed: code == 3,
        });
    }
    let ran_count = ran_count.max(0).min(ran_codes.len() as i32) as usize;
    let start = read_start(
        &says,
        says_len,
        truncated,
        trunc_says,
        trunc_bytes,
        trunc_observed,
        queued_state_entry,
        queued_changed,
        queued_on_rez,
        ran_state_entry,
        ran_changed,
        ran_on_rez,
        sleep,
        finished,
        timer_requested,
        timer_seconds,
        &ran_codes[..ran_count],
        head_outcome,
        lane_parked,
        reset,
        timer_carried,
        listens,
    )?;
    let drive = read_drive(
        min_delay_ms,
        start_count,
        &start_events,
        &start_floors,
        state_changed,
    );
    Ok((start, drive))
}

/// Deliver one posted event of a kept region-start session (P4.10): the
/// scheduler hands the session the event the pin's scheduler would have
/// delivered, and this drive runs its handler. `kind` is [`RAN_TOUCH_START`]
/// (the argument is the detected count the pin posts, 1) or [`RAN_CHANGED`]
/// (the argument is the changed mask); the shim refuses any other kind. The
/// scheduler resolved the handler before it posted (`region_handles`, the
/// pin's FindEventHandler drop, which the scheduler owns), so the drive runs
/// it. A state change inside the handler takes the posted event with it, as
/// the pin's `OnStateChange` clears the queue. The script thread owns the
/// session; the reply carries the drive's record and minimum event delay
/// observations. `facts` are the session's OSSL gate facts (Q347), in place
/// for this drive and cleared once it is, as [`region_continue`] holds
/// them. A drive that faults reports the says it made before the fault with
/// it ([`RegionFault`]), and a kill reports itself as one.
pub(crate) fn region_post(
    session: &mut RegionSession,
    kind: i32,
    arg: i32,
    clock: crate::stats::RegionClock,
    facts: Option<GateFacts>,
) -> Result<(RegionStart, RegionDrive), RegionFault> {
    set_drive_facts(facts);
    let result = region_post_inner(session, kind, arg, clock);
    set_drive_facts(None);
    result
}

fn region_post_inner(
    session: &mut RegionSession,
    kind: i32,
    arg: i32,
    clock: crate::stats::RegionClock,
) -> Result<(RegionStart, RegionDrive), RegionFault> {
    let mut says = says_buffer();
    let mut says_len = 0usize;
    let mut truncated = 0i32;
    let mut trunc_says = 0i32;
    let mut trunc_bytes = 0i32;
    let mut trunc_observed = 0usize;
    let mut queued_state_entry = 0i32;
    let mut queued_changed = 0i32;
    let mut queued_on_rez = 0i32;
    let mut ran_state_entry = 0i32;
    let mut ran_changed = 0i32;
    let mut ran_on_rez = 0i32;
    let mut sleep = 0f32;
    let mut finished = 0i32;
    let mut min_delay_ms = 0i32;
    let mut start_events = [0i32; REGION_START_SLICES as usize];
    let mut start_floors = [0i32; REGION_START_SLICES as usize];
    // The arrays' length crosses the boundary as the shim's fill capacity,
    // the way `ran_count`'s does.
    let mut start_count = start_events.len() as i32;
    let mut state_changed = 0i32;
    let mut timer_requested = 0i32;
    let mut timer_seconds = 0f64;
    let mut ran_codes = [0i32; REGION_START_SLICES as usize];
    // The array's length crosses the boundary as the shim's fill capacity,
    // the way says_cap and err_cap do.
    let mut ran_count = ran_codes.len() as i32;
    let mut lane_parked = 0i32;
    // The reset and state-change observations (Q245).
    let mut reset = 0i32;
    let mut timer_carried = 0i32;
    let mut listens = 0i32;
    let mut url_dropped = 0u64;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: `raw` is the handle `region_open` returned and this value
    // still owns; the call does not free it. `says` and `err` are ours, and
    // the shim copies the record into `says`. `kind` and `arg` are passed
    // by value: the shim copies the argument into the session's own fields.
    // Lifetime: the shim keeps `says`, `err` and the integer outs for the
    // call only, and does not keep the record: the host context points into
    // the session itself, never into anything the caller owns.
    // Threading: the script thread is the caller and owns this value; it is
    // not `Send`. A say callback runs on this same thread, and the shim
    // flags a say from another.
    // Bounds: `says.len()` is `SAYS_BUFFER`, the
    // record cap the shim packs into. `err.len()` is the capacity the shim
    // writes. The two event arrays are `REGION_START_SLICES` entries each,
    // and their lengths cross the boundary as the fill capacity
    // (`start_count`), the way `ran_count`'s does; the shim bounds its list
    // to that and to the constant; `read_drive` clamps the copied count
    // again.
    let code = unsafe {
        ferroan_executor_region_post(
            session.raw,
            kind,
            arg,
            clock.sim_fps,
            clock.time_dilation,
            says.as_mut_ptr(),
            says.len(),
            &mut says_len,
            &mut truncated,
            &mut trunc_says,
            &mut trunc_bytes,
            &mut trunc_observed,
            &mut queued_state_entry,
            &mut queued_changed,
            &mut queued_on_rez,
            &mut ran_state_entry,
            &mut ran_changed,
            &mut ran_on_rez,
            &mut sleep,
            &mut finished,
            &mut min_delay_ms,
            &mut start_count,
            start_events.as_mut_ptr(),
            start_floors.as_mut_ptr(),
            &mut state_changed,
            &mut timer_requested,
            &mut timer_seconds,
            &mut ran_count,
            ran_codes.as_mut_ptr(),
            &mut lane_parked,
            &mut reset,
            &mut timer_carried,
            &mut listens,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
            &mut url_dropped,
        )
    };
    report_url_dropped(url_dropped);
    if code == 2 {
        return Err(ExecError::Engine("say record exceeds the buffer".to_owned()).into());
    }
    if code != 0 {
        return Err(RegionFault {
            says: faulted_says(&says, says_len, trunc_says, trunc_bytes, trunc_observed),
            error: ExecError::Engine(message_from(&err)),
            // The shim's kill code: the script was stopped by an unhandled
            // error, and `err` carries the engine's message (Q336).
            killed: code == 3,
        });
    }
    let ran_count = ran_count.max(0).min(ran_codes.len() as i32) as usize;
    let start = read_start(
        &says,
        says_len,
        truncated,
        trunc_says,
        trunc_bytes,
        trunc_observed,
        queued_state_entry,
        queued_changed,
        queued_on_rez,
        ran_state_entry,
        ran_changed,
        ran_on_rez,
        sleep,
        finished,
        timer_requested,
        timer_seconds,
        &ran_codes[..ran_count],
        0,
        lane_parked,
        reset,
        timer_carried,
        listens,
    )?;
    let drive = read_drive(
        min_delay_ms,
        start_count,
        &start_events,
        &start_floors,
        state_changed,
    );
    Ok((start, drive))
}

/// Whether the session's current state handles `kind` (P4.10): the pin's
/// delivery loop looks the handler up before it queues or holds an event,
/// and an event with no handler is dropped, not queued
/// (`PhloxExecutionScheduler.cs` `PostEvent`'s `FindEventHandler` at Pin10
/// `7dbaf74dd6`). The script thread owns the session.
pub(crate) fn region_handles(session: &RegionSession, kind: i32) -> Result<bool, ExecError> {
    // SAFETY:
    // Ownership: `raw` is the handle `region_open` returned and this value
    // still owns; the call neither frees it nor keeps it. The query takes
    // the pointer and one integer by value.
    // Lifetime: nothing the call writes outlives it; it returns one int.
    // Threading: the script thread is the caller and owns this value; it is
    // not `Send`, and the shim reads the session's handler mask on this
    // thread only.
    // Bounds: the call reads no buffer and allocates nothing.
    let answer = unsafe { ferroan_executor_region_handles(session.raw, kind) };
    match answer {
        1 => Ok(true),
        0 => Ok(false),
        _ => Err(ExecError::Engine(
            "the shim refused the posted-event handler query".to_owned(),
        )),
    }
}

/// Test-only injection seam (Q630a): write `seconds` as the session's
/// engine sleep without the host-glue mark, the shape the engine's
/// slowness punishment has at the engine's `getSleep()`. Under the drive's
/// work clock nothing natural writes an unmarked sleep
/// (`docs/found/Q630a.md`), so this is the only surface that can feed the
/// drive's discrimination a sleep it must drop: the committed test sets it
/// between drives, and the next drive that does not clear the sleep first
/// (the posted-event entry) meets it at the top of its first slice and must
/// drop it there, never reporting or serving it as the script's own park.
/// Production never calls this; the script thread is the caller and the
/// command loop runs only between execute calls, which the shim's own
/// executing guard backs. A refusal (a null handle, a duration that is not
/// finite and positive, a session that holds no script, or a session inside
/// an execute call) changes nothing.
pub(crate) fn region_inject_unmarked_sleep(
    session: &RegionSession,
    seconds: f32,
) -> Result<(), ExecError> {
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: `raw` is the handle `region_open` returned and this value
    // still owns; the call neither frees it nor keeps it. `seconds` crosses
    // by value and `err` is ours and lives past the call.
    // Lifetime: the shim writes the sleep into the session's script and the
    // refusal text for the call only; nothing it writes outlives the call.
    // Threading: the script thread is the caller and owns this value; it is
    // not `Send`, and no drive runs while this command is taken up, so the
    // write lands between drives.
    // Bounds: the call reads no buffer; `err.len()` is the capacity the
    // shim writes, and the duration is one float the shim bounds to finite
    // and positive before it writes it.
    let code = unsafe {
        ferroan_executor_region_inject_unmarked_sleep(
            session.raw,
            seconds,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 0 {
        Ok(())
    } else {
        Err(ExecError::Engine(message_from(&err)))
    }
}

/// Serialize one kept region-start session's thread into `buf`.
///
/// The engine's `serializeState` writes the executor state only: sleep,
/// memory limit, fault, the state registers and the thread blob. The script
/// must not be inside an execute call; the script thread calls this between
/// its drives, and the shim refuses while one of its own drives is in
/// flight. The payload is bounded by [`STATE_BYTES`] before it is kept: a
/// longer one is refused on `script.state-bytes`, so a payload Ferroan saves
/// is one Ferroan reads back. `buf` grows to the payload and holds it.
pub(crate) fn region_save(session: &RegionSession, buf: &mut Vec<u8>) -> Result<(), ExecError> {
    let mut err = [0u8; 512];
    let mut len = 0usize;
    let mut big_len = 0usize;
    loop {
        let out = if buf.is_empty() {
            ptr::null_mut()
        } else {
            buf.as_mut_ptr()
        };
        // SAFETY:
        // Ownership: `session.raw` is the handle the session owns; the call
        // neither frees it nor keeps it. `buf`, `len`, `big_len` and `err`
        // are ours and live past the call.
        // Lifetime: the shim copies the payload into `buf` and writes the
        // lengths and `err` for the call only.
        // Threading: the script thread owns the session and is the caller;
        // `RegionSession` is not `Send`.
        // Bounds: `buf.len()` is the capacity the shim may write, and the
        // shim never writes past it. A zero-length buffer passes a null
        // pointer, which the shim refuses to write.
        let code = unsafe {
            ferroan_executor_region_save(
                session.raw,
                out,
                buf.len(),
                &mut len,
                &mut big_len,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        match code {
            0 => return Ok(()),
            2 => {
                // The payload does not fit `buf`. The engine always writes a
                // header, so an empty payload cannot come back; the guard
                // keeps a zero length from looping on the empty buffer. A
                // payload past the cap never reaches this arm: the shim
                // refuses it first, with code 3. The check stays as the
                // caller's own application of the bound, so this side does
                // not depend on the shim's discipline.
                if len == 0 {
                    return Ok(());
                }
                let wide = u64::try_from(len).unwrap_or(u64::MAX);
                if wide > STATE_BYTES {
                    refuse(
                        SCRIPT_STATE_BYTES,
                        Kind::Hard,
                        STATE_BYTES,
                        wide,
                        "script.saved-state",
                    );
                    return Err(ExecError::Saved);
                }
                buf.resize(len, 0);
            }
            3 => {
                // The shim refused the payload it serialised at the C entry
                // point, before it wrote the usable length or copied; the
                // observed length it hands back is the readout's value.
                let observed = u64::try_from(big_len).unwrap_or(u64::MAX);
                refuse(
                    SCRIPT_STATE_BYTES,
                    Kind::Hard,
                    STATE_BYTES,
                    observed,
                    "script.saved-state",
                );
                return Err(ExecError::Saved);
            }
            _ => return Err(ExecError::Engine(message_from(&err))),
        }
    }
}

/// Restore one saved thread onto a fresh instance of the source's image.
///
/// The engine's `restoreState` rebuilds the instance from the payload the
/// session saved: the registers come back as they were, a handler in flight
/// resumes where it stopped, a pending state change is still pending, and a
/// sleep the payload carries parks the session until the host serves it.
/// The item's own LSL source is compiled the way the fresh start compiles
/// it, and the payload is bounded by [`STATE_BYTES`]; both are checked before
/// the call and the shim checks them again before the engine reads them. The
/// compile carries no routing: a refusal here is an ordinary error, the
/// YEngine-only refusal being the start and rez paths' (Q294, D125). A
/// payload whose memory limit is above [`DEFAULT_MEMORY_LIMIT`] is refused
/// on `script.restored-memory`: the engine applies the payload's own limit,
/// and Ferroan's runtime never allows more than the default. The
/// session drives through [`region_continue`] like a fresh start's, and the
/// record reports the restored sleep and whether any work is left.
pub(crate) fn region_restore(
    source: &[u8],
    state: &[u8],
    clock: crate::stats::RegionClock,
) -> Result<(RegionSession, RegionStart), RegionFault> {
    install_limit_report();
    admit_source_len(source.len())?;
    admit_state_len(state.len())?;
    let mut sleep = 0f32;
    let mut finished = 0i32;
    let mut restored_limit = 0i64;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the call returns the one handle of this session; this value
    // frees it through `ferroan_executor_region_close` in `Drop`, and nothing
    // else frees it. `source` and `state` are borrowed for the call: the shim
    // compiles the source, builds the image and restores the payload from
    // them, and keeps neither.
    // Lifetime: the shim keeps `err` and the out scalars for the call
    // only. The record's host context points into the session itself.
    // Threading: the script thread is the caller; the handle is opened,
    // driven and closed on this thread, and `RegionSession` is not `Send`.
    // Bounds: both lengths are at most their caps, checked above, and the
    // shim checks them again before the engine reads them. `err.len()` is
    // the capacity the shim writes.
    let raw = unsafe {
        ferroan_executor_region_restore(
            source.as_ptr(),
            source.len(),
            state.as_ptr(),
            state.len(),
            clock.sim_fps,
            clock.time_dilation,
            &mut sleep,
            &mut finished,
            &mut restored_limit,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if raw.is_null() {
        // The shim writes the restored limit whenever the payload parsed,
        // including the refusal below, so the readout reports the payload's
        // own value rather than the cap.
        if restored_limit > DEFAULT_MEMORY_LIMIT {
            let observed = u64::try_from(restored_limit).unwrap_or(u64::MAX);
            refuse(
                SCRIPT_RESTORED_MEMORY,
                Kind::Hard,
                DEFAULT_MEMORY_LIMIT as u64,
                observed,
                "script.restore",
            );
            return Err(RegionFault {
                says: Vec::new(),
                error: ExecError::MemoryLimit,
                // A refused restore never ran, so it cannot be a kill (Q336).
                killed: false,
            });
        }
        return Err(RegionFault {
            says: Vec::new(),
            error: ExecError::Engine(message_from(&err)),
            // A refused restore never ran, so it cannot be a kill (Q336).
            killed: false,
        });
    }
    // A restored session posts nothing and has run nothing: the queued and
    // ran flags stay false — including the rez's `on_rez` pair (Q450b),
    // whose post the load request carries and the payload does not — and
    // the says are empty until a drive makes them. The posted queue and the
    // timer are host state, which the payload does not carry (P4.27b), so a
    // restore opens with neither: no event has run, no posted event was
    // delivered and no request was recorded.
    let start = RegionStart {
        queued_state_entry: false,
        queued_changed: false,
        queued_on_rez: false,
        ran_state_entry: false,
        ran_changed: false,
        ran_on_rez: false,
        says: Vec::new(),
        says_truncated: false,
        sleep,
        finished: finished != 0,
        paused: false,
        ran: Vec::new(),
        // The restored session has run nothing: no reset, no carried timer
        // and no listen registrations, which the payload does not carry
        // (P4.27b, Q245).
        reset: false,
        timer_carried: false,
        listens: 0,
        head_outcome: HeadOutcome::Stays,
        timer_request: None,
        // The lane's parked handler is host state the payload does not carry
        // either (P4.21): a restored session is not parked in a service call.
        lane_parked: false,
    };
    Ok((
        RegionSession {
            raw,
            // A restored session carries no URL bridge: the restore path
            // carries no host wiring, as it carries no routing (the
            // `restore_script` note), so a URL call there answers the
            // pin's missing-module returns until the restore wiring carries
            // the region's module.
            bridge: ptr::null_mut(),
            _nosend: PhantomData,
        },
        start,
    ))
}

#[cfg(feature = "golden-fixtures")]
/// The handler run answered: the handler ran to completion.
pub const RUN_OK: i32 = 0;
#[cfg(feature = "golden-fixtures")]
/// The handler was preempted or yielded mid-execution; resume it later.
pub const RUN_PREEMPTED: i32 = 1;
#[cfg(feature = "golden-fixtures")]
/// LSL only: the handler requested a state change and finished.
pub const RUN_STATE_CHANGE: i32 = 2;
#[cfg(feature = "golden-fixtures")]
/// The handler errored; the fault fields were updated.
pub const RUN_FAULT: i32 = 3;
#[cfg(feature = "golden-fixtures")]
/// The script has no handler for this event.
pub const RUN_NOT_RUN: i32 = 4;
#[cfg(feature = "golden-fixtures")]
/// A handler is already in flight; the dispatch was refused.
pub const RUN_REFUSED: i32 = 5;

#[cfg(feature = "golden-fixtures")]
/// `moving_start`, the event's index in the engine's registry.
///
/// The registry counts from 1 in file order
/// (`LSLBuiltins.h` `LUAU_LSL_EVENTS` at the pinned `slua`); `moving_start`
/// is the 29th event there. The shim refuses an index its registry does not
/// know before the engine sees it.
pub const EVENT_MOVING_START: i32 = 29;

#[cfg(feature = "golden-fixtures")]
/// The registers a restored script carries, read once at the open.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedRegisters {
    /// The handler in flight, a bit mask; 0 between handlers.
    pub current_handler: i64,
    /// The last non-zero handler in flight, for attribution after the fact.
    pub sticky_handler: i64,
    /// The events awaiting dispatch.
    pub current_events: i64,
    /// The current LSL state; 0 for an SLua script.
    pub current_state: i32,
    /// A handler thread holds a resumable in-progress handler.
    pub handler_active: bool,
    /// The sleep the payload carries, in seconds; 0 is not parked.
    pub sleep: f32,
}

#[cfg(feature = "golden-fixtures")]
/// One dispatch or resume of a restored script.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedRun {
    /// The run's [`HandlerRunStatus`](crate::executor#handler-run-status),
    /// one of [`RUN_OK`], [`RUN_PREEMPTED`], [`RUN_STATE_CHANGE`],
    /// [`RUN_FAULT`], [`RUN_NOT_RUN`] or [`RUN_REFUSED`].
    pub status: i32,
    /// A handler thread holds a resumable in-progress handler after the run.
    pub handler_active: bool,
    /// The sleep the run left, in seconds.
    pub sleep: f32,
    /// Every `print` the script has made since the open, one line each.
    pub printed: Vec<u8>,
}

#[cfg(feature = "golden-fixtures")]
impl SavedRun {
    /// The status as a name, for a test's message.
    pub fn status_name(&self) -> &'static str {
        match self.status {
            RUN_OK => "Ok",
            RUN_PREEMPTED => "Preempted",
            RUN_STATE_CHANGE => "StateChange",
            RUN_FAULT => "Fault",
            RUN_NOT_RUN => "NotRun",
            RUN_REFUSED => "Refused",
            _ => "Unknown",
        }
    }
}

#[cfg(feature = "golden-fixtures")]
/// One restored script kept outside the region sessions.
///
/// [`Self::open`] builds the image from the asset bytes, instantiates the
/// script and restores the saved payload onto it — the engine's
/// `restoreState`, the same call the region restore path uses. This is the
/// harness the golden-fixture evidence runs: a payload the pinned engine
/// saved is restored here, its registers are read, the scenario's verify
/// dispatches and resumes, and [`Self::save`] serializes the thread again.
/// The value is not `Send`: the opening thread owns the handle.
pub struct SavedThread {
    raw: *mut FerroanSaved,
    _nosend: PhantomData<*const ()>,
}

#[cfg(feature = "golden-fixtures")]
impl SavedThread {
    /// Restore one saved thread onto a fresh instance of the asset's image.
    ///
    /// Both buffers are bounded before the call ([`ASSET_BYTES`],
    /// [`STATE_BYTES`]) and reported on `script.asset-bytes` or
    /// `script.state-bytes`. The engine refuses a payload it does not read:
    /// truncated, another version, another flavor, a handler register that
    /// disagrees with its thread, or a state the asset lacks. A payload
    /// whose memory limit is above [`DEFAULT_MEMORY_LIMIT`] is refused on
    /// `script.restored-memory`, as the region restore entry refuses it. The
    /// reply is the restored registers.
    pub fn open(asset: &[u8], state: &[u8]) -> Result<(Self, SavedRegisters), ExecError> {
        install_limit_report();
        admit_asset_len(asset.len())?;
        admit_state_len(state.len())?;
        let mut current_handler = 0i64;
        let mut sticky_handler = 0i64;
        let mut current_events = 0i64;
        let mut current_state = 0i32;
        let mut handler_active = 0i32;
        let mut sleep = 0f32;
        let mut restored_limit = 0i64;
        let mut err = [0u8; 512];
        // SAFETY:
        // Ownership: the call returns the one handle of this value; `Drop`
        // frees it and nothing else does. `asset` and `state` are borrowed
        // for the call: the shim builds the image and restores the payload
        // from them and keeps neither.
        // Lifetime: the shim keeps `err` and the out scalars for the call
        // only. The print record's host context points into the session.
        // Threading: the caller owns the value and is not `Send`; the shim
        // keeps no cross-thread reference to it.
        // Bounds: both lengths are at most their caps, checked above, and
        // the shim checks them again before the engine reads them.
        // `err.len()` is the capacity the shim writes.
        let raw = unsafe {
            ferroan_executor_saved_open(
                asset.as_ptr(),
                asset.len(),
                state.as_ptr(),
                state.len(),
                &mut current_handler,
                &mut sticky_handler,
                &mut current_events,
                &mut current_state,
                &mut handler_active,
                &mut sleep,
                &mut restored_limit,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if raw.is_null() {
            // The shim writes the restored limit whenever the payload
            // parsed, including the refusal below, so the readout reports
            // the payload's own value rather than the cap.
            if restored_limit > DEFAULT_MEMORY_LIMIT {
                let observed = u64::try_from(restored_limit).unwrap_or(u64::MAX);
                refuse(
                    SCRIPT_RESTORED_MEMORY,
                    Kind::Hard,
                    DEFAULT_MEMORY_LIMIT as u64,
                    observed,
                    "script.restore",
                );
                return Err(ExecError::MemoryLimit);
            }
            return Err(ExecError::Engine(message_from(&err)));
        }
        Ok((
            Self {
                raw,
                _nosend: PhantomData,
            },
            SavedRegisters {
                current_handler,
                sticky_handler,
                current_events,
                current_state,
                handler_active: handler_active != 0,
                sleep,
            },
        ))
    }

    /// Dispatch one event and run it in one bounded window.
    ///
    /// `event` is a registry index (see [`EVENT_MOVING_START`]); the shim
    /// refuses an index its registry does not know. A script with a handler
    /// in flight is refused with [`RUN_REFUSED`], as the engine refuses a
    /// dispatch over a resumable handler. A faulted script reports
    /// [`RUN_FAULT`].
    pub fn dispatch(&mut self, event: i32) -> Result<SavedRun, ExecError> {
        self.run(false, event)
    }

    /// Resume the handler in flight (or the staged main) in one bounded
    /// window.
    pub fn resume(&mut self) -> Result<SavedRun, ExecError> {
        self.run(true, 0)
    }

    fn run(&mut self, resume: bool, event: i32) -> Result<SavedRun, ExecError> {
        let mut status = 0i32;
        let mut handler_active = 0i32;
        let mut sleep = 0f32;
        // The print record the shim fills caps at 4 KiB; the buffer is
        // larger so the run's own record is never the reason for a refusal.
        let mut printed = vec![0u8; 8192];
        let mut printed_len = 0usize;
        let mut err = [0u8; 512];
        // SAFETY:
        // Ownership: `self.raw` is the handle this value owns; the call
        // neither frees it nor keeps it. `printed` and `err` are ours and
        // live past the call; the shim copies the record into `printed`.
        // Lifetime: the shim keeps `err`, `status`, `handler_active`,
        // `sleep` and `printed_len` for the call only.
        // Threading: the opening thread owns this value; it is not `Send`,
        // and the print callback runs on this same thread.
        // Bounds: `printed.len()` is 8192, above the record's own 4 KiB cap;
        // `err.len()` is the capacity the shim writes.
        let code = unsafe {
            if resume {
                ferroan_executor_saved_resume(
                    self.raw,
                    &mut status,
                    &mut handler_active,
                    &mut sleep,
                    printed.as_mut_ptr(),
                    printed.len(),
                    &mut printed_len,
                    err.as_mut_ptr().cast::<c_char>(),
                    err.len(),
                )
            } else {
                ferroan_executor_saved_dispatch(
                    self.raw,
                    event,
                    &mut status,
                    &mut handler_active,
                    &mut sleep,
                    printed.as_mut_ptr(),
                    printed.len(),
                    &mut printed_len,
                    err.as_mut_ptr().cast::<c_char>(),
                    err.len(),
                )
            }
        };
        if code != 0 && code != 2 {
            return Err(ExecError::Engine(message_from(&err)));
        }
        if printed_len > printed.len() {
            return Err(ExecError::Engine(
                "print record exceeds the buffer".to_owned(),
            ));
        }
        printed.truncate(printed_len);
        if code == 2 {
            // The run answered, but its record does not fit the buffer; the
            // length above is the full record, so this cannot happen with
            // the 8 KiB buffer. Report it rather than hand back a cut record.
            return Err(ExecError::Engine(
                "print record exceeds the buffer".to_owned(),
            ));
        }
        Ok(SavedRun {
            status,
            handler_active: handler_active != 0,
            sleep,
            printed,
        })
    }

    /// Serialize the restored script's thread again, bounded by
    /// [`STATE_BYTES`].
    pub fn save(&mut self, buf: &mut Vec<u8>) -> Result<(), ExecError> {
        let mut err = [0u8; 512];
        let mut len = 0usize;
        let mut big_len = 0usize;
        loop {
            let out = if buf.is_empty() {
                ptr::null_mut()
            } else {
                buf.as_mut_ptr()
            };
            // SAFETY:
            // Ownership: `self.raw` is the handle this value owns; the call
            // neither frees it nor keeps it. `buf`, `len`, `big_len` and
            // `err` are ours and live past the call.
            // Lifetime: the shim copies the payload into `buf` and writes
            // the lengths and `err` for the call only.
            // Threading: the opening thread owns this value; it is not
            // `Send`.
            // Bounds: `buf.len()` is the capacity the shim may write, and
            // the shim never writes past it. A zero-length buffer passes a
            // null pointer, which the shim refuses to write.
            let code = unsafe {
                ferroan_executor_saved_save(
                    self.raw,
                    out,
                    buf.len(),
                    &mut len,
                    &mut big_len,
                    err.as_mut_ptr().cast::<c_char>(),
                    err.len(),
                )
            };
            match code {
                0 => return Ok(()),
                2 => {
                    // As in the region save: the shim refuses a payload past
                    // the cap before this length is written, and the check
                    // stays as the caller's own application of the bound.
                    if len == 0 {
                        return Ok(());
                    }
                    let wide = u64::try_from(len).unwrap_or(u64::MAX);
                    if wide > STATE_BYTES {
                        refuse(
                            SCRIPT_STATE_BYTES,
                            Kind::Hard,
                            STATE_BYTES,
                            wide,
                            "script.saved-state",
                        );
                        return Err(ExecError::Saved);
                    }
                    buf.resize(len, 0);
                }
                3 => {
                    // As in the region save: the shim's cap refusal carries
                    // the observed length, and the readout reports it.
                    let observed = u64::try_from(big_len).unwrap_or(u64::MAX);
                    refuse(
                        SCRIPT_STATE_BYTES,
                        Kind::Hard,
                        STATE_BYTES,
                        observed,
                        "script.saved-state",
                    );
                    return Err(ExecError::Saved);
                }
                _ => return Err(ExecError::Engine(message_from(&err))),
            }
        }
    }
}

#[cfg(feature = "golden-fixtures")]
impl fmt::Debug for SavedThread {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The handle is an opaque native pointer; the registers are the
        // state worth reading, and `open` reports them beside the handle.
        formatter.write_str("SavedThread { .. }")
    }
}

#[cfg(feature = "golden-fixtures")]
impl Drop for SavedThread {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // SAFETY:
        // Ownership: `raw` is the handle `open` returned and this value
        // still owns. This is the one free, and the pointer is cleared so a
        // second drop does not free it.
        // Lifetime: no borrow of the session outlives this call.
        // Threading: drop runs on the thread that owns the value; the type
        // is not `Send`, so the instance is not freed from another thread.
        // Bounds: the call takes that one pointer and no buffer.
        unsafe { ferroan_executor_saved_close(self.raw) }
        self.raw = ptr::null_mut();
    }
}

/// The service lane's defer request the parked host function recorded, for
/// the lane to take once after the drive that parked the session (P4.21).
///
/// The wire the shim packs is `[u32 fn_len][fn bytes][u32 count][args...]`,
/// each argument either `[u8 kind][u32 len][bytes]` or `[u8 kind][i64
/// value]`, little endian; the lane parses it (see `crate::lane`). The take
/// is two-phase because the request's size is not known ahead: the first call
/// with a null buffer reports the size, the second copies the request into a
/// buffer of exactly that size and clears it. The copy is the script's own
/// strings and keys, bounded by the engine's memory account before the wire
/// carried them (the same basis the say record copies on), and every length
/// is checked before it is copied.
///
/// Returns the wire bytes, or an error when the session is not parked with a
/// request or the call is off the script thread.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lane_take_request(session: &mut RegionSession) -> Result<Vec<u8>, ExecError> {
    let mut needed = 0usize;
    let mut out_len = 0usize;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: `session.raw` is the handle `region_open` returned and this
    // value still owns; the call does not free it. `err` is ours and the shim
    // writes the message into it. The null buffer is only a size query: the
    // shim reads no request bytes into it.
    // Lifetime: the shim keeps `err` and the two out scalars for the call
    // only.
    // Threading: the script thread is the caller and owns this value; the
    // shim flags a take from another thread.
    // Bounds: the buffer is null here, so the shim writes no bytes; it only
    // reports the size in `needed`.
    let code = unsafe {
        ferroan_executor_lane_take_request(
            session.raw,
            ptr::null_mut(),
            0,
            &mut out_len,
            &mut needed,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code != 1 {
        // Code 0 would mean the request was copied into a null buffer, which
        // the shim's two-phase contract forbids; code 2 is the refusal.
        return Err(ExecError::Engine(message_from(&err)));
    }
    let mut buf = vec![0u8; needed];
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: as above; `buf` is ours, sized to `needed` from the size
    // query, and the shim copies the request into it.
    // Lifetime: the shim keeps `err` and the out scalars for the call only.
    // Threading: the script thread is the caller; the shim flags a take from
    // another thread.
    // Bounds: `buf.len()` is `needed`, the exact size the shim reported, so
    // the copy fits; `err.len()` is the capacity the shim writes.
    let code = unsafe {
        ferroan_executor_lane_take_request(
            session.raw,
            buf.as_mut_ptr(),
            buf.len(),
            &mut out_len,
            &mut needed,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code != 0 {
        return Err(ExecError::Engine(message_from(&err)));
    }
    buf.truncate(out_len.min(buf.len()));
    Ok(buf)
}

/// Stores the answer the lane ran for the parked call (P4.21), after the
/// scheduler's sequence guard passed and before it puts the session back on
/// the run queue or the sleep heap; the next drive resumes the host function
/// with it.
///
/// `value_kind` is 0 (no value), 1 (string) or 2 (key); `value` is the
/// answer's bytes. `event` is the dataserver event the call's body posted
/// (query key, answer text): it joins the session's event queue in answer
/// order and dispatches when the handler goes inactive, up to [`LANE_EVENTS`];
/// an event arriving past the cap is dropped and reported on
/// `script.lane-events`. An answer without an event leaves the pending events
/// in place.
///
/// Two bounds guard what the queue retains, and they report on different ids
/// because they bite differently. The shim checks every piece against
/// [`LANE_ANSWER_BYTES`] before it copies one and refuses the answer with
/// [`LANE_ANSWER_OVER_CAP`]; this reports the refusal on
/// `script.lane-answer-bytes` and returns the error, which the caller turns
/// into a session fault, so a refused answer never leaves a script parked. The
/// per-piece cap does not bound the aggregate — 64 queued events with two
/// pieces each are 16 MiB for one session — so the shim also keeps the queue's
/// retained total and refuses to grow it past [`LANE_EVENT_BYTES`]; that drop
/// reports on `script.lane-event-bytes` carrying the total the event would
/// have made, and, as the pin's full event queue drops, the answer itself
/// still lands. The pin caps no piece of an answer and carries it by
/// reference, so both bounds are Ferroan's own on the copy it makes where the
/// pin makes none.
///
/// Returns an error when the session is not parked or a piece does not fit
/// the contract.
pub(crate) fn lane_answer(
    session: &mut RegionSession,
    value_kind: u8,
    value: &[u8],
    event: Option<(&[u8], &[u8])>,
) -> Result<(), ExecError> {
    let mut err = [0u8; 512];
    let mut events_dropped = 0i32;
    let mut event_bytes_dropped = 0i32;
    let mut event_bytes_seen = 0usize;
    let (has_event, event_key, event_key_len, event_data, event_data_len) = match event {
        Some((key, data)) => (1, key.as_ptr(), key.len(), data.as_ptr(), data.len()),
        None => (0, ptr::null(), 0, ptr::null(), 0),
    };
    // SAFETY:
    // Ownership: `session.raw` is the handle `region_open` returned and this
    // value still owns; the call does not free it. `value`, `event_key` and
    // `event_data` are borrowed for the call: the shim copies what it reads
    // into the session's own record. `err`, `events_dropped`,
    // `event_bytes_dropped` and `event_bytes_seen` are ours and outlive the
    // call; the shim writes the counters before it stores the event and the
    // total as zero when there is none, so a caught allocation failure can
    // leave them written against an answer that was not stored. Nothing
    // downstream reads them on that path: the caller returns on any non-zero
    // code first. The three lane flags are written only after the last
    // allocation, which is what keeps the session parked on it.
    // Lifetime: the shim keeps every argument for the call only.
    // Threading: the script thread is the caller and owns this value; the
    // shim flags an answer from another thread.
    // Bounds: the shim checks `value_len`, `event_key_len` and
    // `event_data_len` against `LANE_ANSWER_BYTES` before it copies any of
    // them and refuses the answer when one is above, so a declared length it
    // never validated cannot reach the record; the queued events it keeps are
    // capped by `LANE_EVENTS` in count and by `LANE_EVENT_BYTES` in retained
    // bytes, and each cap reports its own drop.
    let code = unsafe {
        ferroan_executor_lane_answer(
            session.raw,
            value_kind,
            value.as_ptr(),
            value.len(),
            has_event,
            event_key,
            event_key_len,
            event_data,
            event_data_len,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
            &mut events_dropped,
            &mut event_bytes_dropped,
            &mut event_bytes_seen,
        )
    };
    if code == LANE_ANSWER_OVER_CAP {
        // The shim refused a piece above the cap before it copied any, and
        // its text names which piece. The readout carries the cap and the
        // largest piece this answer brought, which is over the cap.
        let mut observed = value.len();
        if let Some((key, data)) = event {
            observed = observed.max(key.len()).max(data.len());
        }
        let observed = u64::try_from(observed).unwrap_or(u64::MAX);
        refuse(
            SCRIPT_LANE_ANSWER_BYTES,
            Kind::Hard,
            LANE_ANSWER_BYTES,
            observed,
            "lane answer",
        );
        return Err(ExecError::Engine(message_from(&err)));
    }
    if code != 0 {
        return Err(ExecError::Engine(message_from(&err)));
    }
    if events_dropped != 0 {
        // The pin's event queue drops an incoming ordinary event when full:
        // a drop, not a refusal of the caller's work — the answer itself
        // lands. The readout carries the depth the dropped event would have
        // made, as `script.event-retain` does.
        drop_bound(
            SCRIPT_LANE_EVENTS,
            Kind::Hard,
            LANE_EVENTS as u64,
            LANE_EVENTS as u64 + 1,
            "lane event",
        );
    }
    if event_bytes_dropped != 0 {
        // The queue's count was inside its cap and the retained bytes were
        // not: this is the aggregate bound, not the per-piece one, and the
        // quantity that reached it is the total the shim says the dropped
        // event would have made. As with the count cap the answer lands and
        // only the event is lost, which is what the pin does when its queue is
        // full.
        let observed = u64::try_from(event_bytes_seen).unwrap_or(u64::MAX);
        drop_bound(
            SCRIPT_LANE_EVENT_BYTES,
            Kind::Hard,
            LANE_EVENT_BYTES,
            observed,
            "lane event bytes",
        );
    }
    Ok(())
}

/// Unpack the shim's say record: `[int32 channel][uint32 length][bytes]`,
/// little endian, one record per say.
fn read_says(packed: &[u8]) -> Result<Vec<HostSay>, ExecError> {
    let mut says = Vec::new();
    let mut at = 0usize;
    while at < packed.len() {
        if packed.len() - at < 8 {
            return Err(ExecError::Engine("say record is truncated".to_owned()));
        }
        let channel =
            i32::from_le_bytes([packed[at], packed[at + 1], packed[at + 2], packed[at + 3]]);
        let length = u32::from_le_bytes([
            packed[at + 4],
            packed[at + 5],
            packed[at + 6],
            packed[at + 7],
        ]);
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        if packed.len() - at - 8 < length {
            return Err(ExecError::Engine("say record is truncated".to_owned()));
        }
        let message = packed[at + 8..at + 8 + length].to_vec();
        says.push(HostSay { channel, message });
        at += 8 + length;
    }
    Ok(says)
}

/// One recorded run with every say, in order.
#[derive(Debug, PartialEq)]
pub struct HostScriptRun {
    /// Every `ll.Say` line the script produced, in order.
    pub says: Vec<HostSay>,
    /// The fault text when the script stopped before finishing, and `None`
    /// when it ran to the end. Says recorded before the fault are kept.
    pub fault: Option<String>,
    /// The milliseconds of the last `ScriptSleep` a pure function wrote
    /// during the run (P4.F1.8: `llXorBase64Strings` writes 300 before its
    /// body), and 0 when no function wrote one. The pin's `ScriptSleep`
    /// replaces an earlier wake instead of adding to it, so this is the last
    /// write; wiring it to the run queue is P4.23's table.
    pub sleep_ms: i32,
}

/// Run one LSL or Luau source through the shim and record every say.
///
/// The same shape as [`run_script`], but a say loop is not cut off at the
/// first line: the run keeps every `ll.Say` up to [`SAY_LIST_COUNT`] lines
/// and [`SAY_LIST_BYTES`] message bytes, and a script that faults keeps the
/// says it made before the fault with the fault text. The script thread is
/// the caller. This call does not keep the environment. `clock` is what
/// `llGetRegionFPS` and `llGetRegionTimeDilation` return inside the run.
pub(crate) fn run_script_says(
    source: &[u8],
    lsl: bool,
    clock: crate::stats::RegionClock,
) -> Result<HostScriptRun, ExecError> {
    install_limit_report();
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
    // Each record adds 8 bytes of channel and length on top of its message,
    // and each message is at most the total-bytes cap.
    let out_cap = SAY_LIST_BYTES.saturating_add(SAY_LIST_COUNT.saturating_mul(8)) as usize;
    let mut out = vec![0u8; out_cap];
    let mut out_len = 0usize;
    let mut says = 0usize;
    let mut say_over = 0u64;
    let mut sleep_ms = 0i32;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the call creates its own environment and frees it before
    // returning. It does not take the one-chunk `Executor`. `source` is
    // borrowed for the call. `out` and `err` are ours.
    // Lifetime: the shim does not keep `source`, `out`, `out_len`, `says`,
    // `say_over`, `sleep_ms` or `err`.
    // Threading: the script thread is the caller. The environment stays on
    // this thread. A second call does not share it. The say callback runs
    // on this same thread, and the shim rejects a callback from another.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`, which is
    // `FERROAN_EXECUTOR_CHUNK_BYTES`. The caps are [`SAY_LIST_COUNT`] and
    // [`SAY_LIST_BYTES`], and `out.len()` covers every record at those
    // caps. `say_over` is one `u64` the shim writes under codes 3 and 4.
    // `err.len()` is the capacity the shim writes.
    let code = unsafe {
        ferroan_executor_run_script_says(
            source.as_ptr(),
            source.len(),
            c_int::from(lsl),
            clock.sim_fps,
            clock.time_dilation,
            SAY_LIST_COUNT as usize,
            SAY_LIST_BYTES as usize,
            out.as_mut_ptr(),
            out.len(),
            &mut out_len,
            &mut says,
            &mut say_over,
            &mut sleep_ms,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 3 || code == 4 {
        // Code 3 is the line cap and code 4 the byte cap. The shim reports
        // the value that crossed: one more than the cap for lines, the
        // message-byte total including the refused say for bytes.
        let configured = if code == 3 {
            SAY_LIST_COUNT
        } else {
            SAY_LIST_BYTES
        };
        refuse(
            SCRIPT_SAY_LIST,
            Kind::Hard,
            configured,
            say_over,
            "script.say",
        );
        return Err(ExecError::SayList {
            configured,
            observed: say_over,
        });
    }
    if code != 0 {
        // Code 1 is the script or a say failing. The recorded says before
        // it are what the compare needs, so they come back as the fault.
        let fault = message_from(&err);
        if out_len > out.len() || says > SAY_LIST_COUNT as usize {
            return Err(ExecError::Engine(
                "say record exceeds the buffer".to_owned(),
            ));
        }
        let says = parse_say_records(&out[..out_len], says)?;
        return Ok(HostScriptRun {
            says,
            fault: Some(fault),
            sleep_ms,
        });
    }
    if out_len > out.len() || says > SAY_LIST_COUNT as usize {
        return Err(ExecError::Engine(
            "say record exceeds the buffer".to_owned(),
        ));
    }
    let says = parse_say_records(&out[..out_len], says)?;
    Ok(HostScriptRun {
        says,
        fault: None,
        sleep_ms,
    })
}

/// Reads `count` little-endian records out of one buffer: an int32 channel,
/// a uint32 byte length, then the message bytes. Every length is checked
/// against what is left, and nothing past the last record is read.
fn parse_say_records(buf: &[u8], count: usize) -> Result<Vec<HostSay>, ExecError> {
    let mut says = Vec::with_capacity(count);
    let mut rest = buf;
    for _ in 0..count {
        let (channel, tail) = read_le_i32(rest)?;
        let (length, tail) = read_le_u32(tail)?;
        let (message, tail2) = tail
            .split_at_checked(length as usize)
            .ok_or(ExecError::Engine("say record is truncated".to_owned()))?;
        says.push(HostSay {
            channel,
            message: message.to_vec(),
        });
        rest = tail2;
    }
    if !rest.is_empty() {
        return Err(ExecError::Engine(
            "say record has trailing bytes".to_owned(),
        ));
    }
    Ok(says)
}

fn read_le_i32(rest: &[u8]) -> Result<(i32, &[u8]), ExecError> {
    let (head, tail) = rest
        .split_at_checked(4)
        .ok_or(ExecError::Engine("say record is truncated".to_owned()))?;
    let value = <[u8; 4]>::try_from(head)
        .map_err(|_| ExecError::Engine("say record is truncated".to_owned()))?;
    Ok((i32::from_le_bytes(value), tail))
}

fn read_le_u32(rest: &[u8]) -> Result<(u32, &[u8]), ExecError> {
    let (head, tail) = rest
        .split_at_checked(4)
        .ok_or(ExecError::Engine("say record is truncated".to_owned()))?;
    let value = <[u8; 4]>::try_from(head)
        .map_err(|_| ExecError::Engine("say record is truncated".to_owned()))?;
    Ok((u32::from_le_bytes(value), tail))
}

/// The engine did not open, or the chunk did not return an integer.
#[derive(Debug)]
pub enum ExecError {
    /// `ferroan_executor_open` returned null.
    Open,
    /// The chunk is longer than [`CHUNK_BYTES`].
    Chunk,
    /// The saved thread payload or the restored asset is longer than
    /// [`STATE_BYTES`] or [`ASSET_BYTES`].
    Saved,
    /// The restored payload's memory limit is above [`DEFAULT_MEMORY_LIMIT`]:
    /// the engine applied it from the payload, and Ferroan refuses the
    /// session rather than hand one script a heap past the default.
    MemoryLimit,
    /// The script thread already holds its one command.
    Mailbox,
    /// The engine rejected the chunk. The text is the shim's message.
    Engine(String),
    /// The compiler refused the source. The text is the shim's compiler
    /// diagnostic, bounded by its 512-byte `err` buffer. This is the compile
    /// phase, told from the run phase: [`Self::Engine`] carries a run that
    /// opened and failed, or a message the shim wrote outside both.
    Compile(String),
    /// `clock_step` or `quanta` is not a finite value this call can run.
    Clock,
    /// The slice was still preempted at [`QUANTA_RESUMES`].
    Resume,
    /// The script thread already has [`crate::thread::COMMAND_QUEUE`] commands waiting.
    Backlog,
    /// A recorded run said past a say-list cap: the cap that tripped
    /// ([`SAY_LIST_COUNT`] lines or [`SAY_LIST_BYTES`] message bytes) and
    /// the value that crossed it.
    SayList { configured: u64, observed: u64 },
    /// A memory grow request is past [`MEMORY_LIMIT_BYTES`].
    Memory,
    /// The globals blob is longer than [`crate::snapshot::SNAPSHOT_BYTES`].
    Snapshot,
    /// The shim's element budget refused the parsed globals: their counts
    /// would carry the parse past [`SNAPSHOT_PARSE_BUDGET`], reported on
    /// `script.snapshot-parse-bytes`.
    SnapshotParse,
    /// The shim's depth bound refused the parsed globals: the blob nested
    /// past [`SNAPSHOT_DEPTH`] list levels, reported on
    /// `script.snapshot-depth`.
    SnapshotDepth,
}

impl fmt::Display for ExecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => formatter.write_str("script engine did not open"),
            Self::Chunk => write!(formatter, "script chunk is longer than {CHUNK_BYTES} bytes"),
            Self::Saved => formatter.write_str("saved script state or asset is past its byte cap"),
            Self::MemoryLimit => write!(
                formatter,
                "the saved state carries a memory limit above {DEFAULT_MEMORY_LIMIT}"
            ),
            Self::Mailbox => formatter.write_str("script thread mailbox is at 1"),
            Self::Engine(message) => formatter.write_str(message),
            Self::Compile(message) => formatter.write_str(message),
            Self::Clock => formatter.write_str("script clock is not finite"),
            Self::Resume => formatter.write_str("quanta resume did not finish"),
            Self::Backlog => write!(
                formatter,
                "script command queue is at {}",
                crate::thread::COMMAND_QUEUE
            ),
            Self::SayList {
                configured,
                observed,
            } => write!(
                formatter,
                "a recorded run said past the script.say-list cap of {configured} (observed {observed})"
            ),
            Self::Memory => write!(
                formatter,
                "memory grow is past the {MEMORY_LIMIT_BYTES}-byte limit"
            ),
            Self::Snapshot => write!(
                formatter,
                "snapshot globals are longer than {} bytes",
                crate::snapshot::SNAPSHOT_BYTES
            ),
            Self::SnapshotParse => write!(
                formatter,
                "snapshot globals exceed the element budget of {} bytes",
                SNAPSHOT_PARSE_BUDGET
            ),
            Self::SnapshotDepth => write!(
                formatter,
                "snapshot globals nest deeper than {} list levels",
                SNAPSHOT_DEPTH
            ),
        }
    }
}

impl Error for ExecError {}

/// The resize near the limit, and the VM's own used count and limit.
#[derive(Debug)]
pub struct MemoryGrow {
    /// 0 when the resize that would cross the limit fails.
    pub grew: i32,
    /// 1 when the table's contents stay reachable through that failure.
    pub kept: i32,
    /// `Script::getUsedMemory` after the source finishes.
    pub used: i32,
    /// `Script::getMemoryLimit` after the source finishes.
    pub limit: i32,
}

/// The host functions the source called, then the VM limit and used count.
#[derive(Debug)]
pub struct MemoryHost {
    /// What `ll.GetMemoryLimit` returned.
    pub limit: i32,
    /// What `ll.SetMemoryLimit` of the default limit returned.
    pub same: i32,
    /// What `ll.SetMemoryLimit` of any other value returned.
    pub other: i32,
    /// Linden's free count, the limit minus the used count.
    pub free: i32,
    /// What `ll.GetUsedMemory` returned.
    pub used: i32,
    /// The VM limit after the source. Another value does not change it.
    pub vm_limit: i32,
    /// The counter `GetUsedMemory` read, the same integer the script stored.
    pub vm_used: i32,
    /// The counter `GetFreeMemory` subtracted from the limit.
    pub at_free_used: i32,
}

/// An allocation that crossed the limit and stopped the script.
#[derive(Debug)]
pub struct MemoryFault {
    /// The engine's fault text.
    pub fault: String,
    /// The `seen` global. It stays at the value set before the allocation.
    pub seen: i32,
}

/// Two scripts from one image.
#[derive(Debug)]
pub struct MemoryPair {
    /// Used memory of each script before either event.
    pub first_base: i32,
    pub second_base: i32,
    /// Used memory after `moving_start` on the first and `moving_end` on the second.
    pub first_after: i32,
    pub second_after: i32,
    /// Each script's own `gcinfo` reading.
    pub first_reading: i32,
    pub second_reading: i32,
}

/// Run the resize source for a grow request of `requested` bytes. The clock
/// does not advance, and this does not call `lua_gc`.
///
/// The request is the bound this operation enforces: [`admit_memory_grow`]
/// refuses a request past [`MEMORY_LIMIT_BYTES`] here, before the source is
/// length-checked and before the native memory call, so the refused request
/// reaches neither the shim nor the engine. The resize source itself is the
/// pin's fixed probe; the request is what the caller asked the memory account
/// to grow, and it gates whether the probe runs at all.
///
/// The script thread is the caller. A public entry point does not call this.
pub(crate) fn memory_grow(requested: u64, source: &[u8]) -> Result<MemoryGrow, ExecError> {
    install_limit_report();
    admit_memory_grow(requested)?;
    bound_source(source)?;
    let mut grew = 0;
    let mut kept = 0;
    let mut used = 0;
    let mut limit = 0;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the shim opens an environment, runs this source, and frees
    // that environment before it returns. The caller does not receive a pointer.
    // Lifetime: `source` is borrowed for the call and the shim copies what it
    // compiles. `err` and the integer outs live until the call returns, and
    // the shim does not keep them.
    // Threading: the script thread is the caller. The shim's clock does not
    // start a watchdog, and this call does not start another thread.
    // Bounds: `requested` is at most `MEMORY_LIMIT_BYTES` (checked above, so
    // the native call only runs for an admitted request). `source.len()` is at
    // most `CHUNK_BYTES`. `err.len()` is the capacity the shim writes,
    // including the trailing NUL.
    let code = unsafe {
        ferroan_executor_memory_grow(
            source.as_ptr(),
            source.len(),
            &mut grew,
            &mut kept,
            &mut used,
            &mut limit,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 0 {
        Ok(MemoryGrow {
            grew,
            kept,
            used,
            limit,
        })
    } else {
        Err(ExecError::Engine(message_from(&err)))
    }
}

/// Run the host-function source.
///
/// The script thread is the caller. A public entry point does not call this.
pub(crate) fn memory_host(source: &[u8]) -> Result<MemoryHost, ExecError> {
    install_limit_report();
    bound_source(source)?;
    let mut limit = 0;
    let mut same = 0;
    let mut other = 0;
    let mut free_mem = 0;
    let mut used = 0;
    let mut vm_limit = 0;
    let mut vm_used = 0;
    let mut at_free_used = 0;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the shim opens an environment, runs this source, and frees
    // that environment before it returns. The caller does not receive a pointer.
    // Lifetime: `source` is borrowed for the call and the shim copies what it
    // compiles. `err` and the integer outs live until the call returns, and
    // the shim does not keep them.
    // Threading: the script thread is the caller. The shim's clock does not
    // start a watchdog, and this call does not start another thread.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`. `err.len()` is the
    // capacity the shim writes, including the trailing NUL.
    let code = unsafe {
        ferroan_executor_memory_host(
            source.as_ptr(),
            source.len(),
            &mut limit,
            &mut same,
            &mut other,
            &mut free_mem,
            &mut used,
            &mut vm_limit,
            &mut vm_used,
            &mut at_free_used,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 0 {
        Ok(MemoryHost {
            limit,
            same,
            other,
            free: free_mem,
            used,
            vm_limit,
            vm_used,
            at_free_used,
        })
    } else {
        Err(ExecError::Engine(message_from(&err)))
    }
}

/// Run a source that must stop when an allocation crosses the limit.
///
/// The script thread is the caller. A public entry point does not call this.
pub(crate) fn memory_fault(source: &[u8]) -> Result<MemoryFault, ExecError> {
    install_limit_report();
    bound_source(source)?;
    let mut seen = 0;
    let mut fault = [0u8; 512];
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the shim opens an environment, runs this source, and frees
    // that environment before it returns. The caller does not receive a pointer.
    // Lifetime: `source` is borrowed for the call and the shim copies what it
    // compiles. `err`, `fault` and `seen` live until the call returns, and the
    // shim does not keep them.
    // Threading: the script thread is the caller. The shim's clock does not
    // start a watchdog, and this call does not start another thread.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`. `err.len()` and
    // `fault.len()` are the capacities the shim writes, including the trailing NUL.
    let code = unsafe {
        ferroan_executor_memory_fault(
            source.as_ptr(),
            source.len(),
            &mut seen,
            fault.as_mut_ptr().cast::<c_char>(),
            fault.len(),
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 0 {
        Ok(MemoryFault {
            fault: message_from(&fault),
            seen,
        })
    } else {
        Err(ExecError::Engine(message_from(&err)))
    }
}

/// Run two scripts from one image. `moving_start` grows the first.
///
/// The script thread is the caller. A public entry point does not call this.
pub(crate) fn memory_pair(source: &[u8]) -> Result<MemoryPair, ExecError> {
    install_limit_report();
    bound_source(source)?;
    let mut first_base = 0;
    let mut second_base = 0;
    let mut first_after = 0;
    let mut second_after = 0;
    let mut first_reading = 0;
    let mut second_reading = 0;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the shim opens one environment, instantiates two scripts,
    // and frees them before it returns. The caller does not receive a pointer.
    // Lifetime: `source` is borrowed for the call and the shim copies what it
    // compiles. `err` and the integer outs live until the call returns, and
    // the shim does not keep them.
    // Threading: the script thread is the caller. The shim's clock does not
    // start a watchdog, and this call does not start another thread.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`. `err.len()` is the
    // capacity the shim writes, including the trailing NUL.
    let code = unsafe {
        ferroan_executor_memory_pair(
            source.as_ptr(),
            source.len(),
            &mut first_base,
            &mut second_base,
            &mut first_after,
            &mut second_after,
            &mut first_reading,
            &mut second_reading,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 0 {
        Ok(MemoryPair {
            first_base,
            second_base,
            first_after,
            second_after,
            first_reading,
            second_reading,
        })
    } else {
        Err(ExecError::Engine(message_from(&err)))
    }
}

fn bound_source(source: &[u8]) -> Result<(), ExecError> {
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
    Ok(())
}

/// One environment from `Executor::createEnvironment`.
///
/// Drop frees it. It cannot move to another thread.
pub struct Executor {
    raw: *mut FerroanExecutor,
    _thread: PhantomData<*const ()>,
}

impl Executor {
    /// Open one environment. The script thread is the caller.
    pub(crate) fn open() -> Result<Self, ExecError> {
        install_limit_report();
        // SAFETY:
        // Ownership: the pointer is the one `ferroan_executor_open` allocated.
        // This value frees it in `Drop`, and nowhere else stores it.
        // Lifetime: a null return owns nothing. A non-null return stays inside
        // this value until drop.
        // Threading: the environment is exclusive to this thread. `Executor`
        // is not `Send` or `Sync`, so another thread cannot call it.
        // Bounds: the call takes no buffer.
        let raw = unsafe { ferroan_executor_open() };
        if raw.is_null() {
            Err(ExecError::Open)
        } else {
            Ok(Self {
                raw,
                _thread: PhantomData,
            })
        }
    }

    /// Run the one chunk and return its integer.
    ///
    /// This path has no run window: the chunk runs to completion on the
    /// calling thread, so a chunk that never yields never returns here. It
    /// is the eval path behind [`crate::ScriptThread::eval`], and the only
    /// caller outside the crate is `tools/script-link`, which links the
    /// fixed chunk `return 40 + 2`. Region script text does not come
    /// through here: it runs through [`crate::ScriptThread::run_script`],
    /// which bounds each state entry to eight one-second slices and then
    /// refuses with Ferroan's own message `state_entry did not finish` —
    /// that cap is Ferroan's, not the pinned engine's; the resume loop in
    /// `CLI/src/Harness.cpp` is open-ended — and through
    /// [`crate::ScriptThread::run_quanta`], which bounds the resumes.
    pub fn eval(&mut self, chunk: &[u8]) -> Result<i32, ExecError> {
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
        let mut result = 0i32;
        let mut err = [0u8; 512];
        // SAFETY:
        // Ownership: `raw` is the environment `open` returned and this value
        // still owns. The call does not free it. `chunk` is borrowed for the
        // call and the shim copies what it compiles.
        // Lifetime: `err` and `result` live until the call returns. The shim
        // does not keep either pointer.
        // Threading: this is the thread that opened the environment, and
        // `&mut self` keeps a second call on this thread from overlapping.
        // Bounds: `chunk.len()` is at most `CHUNK_BYTES`, which is
        // `FERROAN_EXECUTOR_CHUNK_BYTES`. `err.len()` is the capacity the
        // shim writes, including the trailing NUL.
        let code = unsafe {
            ferroan_executor_eval(
                self.raw,
                chunk.as_ptr(),
                chunk.len(),
                &mut result,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if code == 0 {
            Ok(result)
        } else {
            Err(ExecError::Engine(message_from(&err)))
        }
    }
}

impl Drop for Executor {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // SAFETY:
        // Ownership: `raw` is the pointer `open` returned. This is the one
        // free. The pointer is cleared so a second drop does not free it.
        // Lifetime: no borrow of the environment outlives this call.
        // Threading: drop runs on the thread that owns the value. The type
        // is not `Send`, so the environment is not freed from another thread.
        // Bounds: the call takes that one pointer and no buffer.
        unsafe { ferroan_executor_close(self.raw) }
        self.raw = ptr::null_mut();
    }
}

/// Run one Luau source for one quanta slice.
///
/// The script thread is the caller. The shim installs the Resident policy and
/// a clock that advances by `clock_step` on every read. The first resume is
/// reported on its own. Later resumes zero the sleep first. A non-finite
/// clock or quanta, or a quanta that is not positive, never reaches the
/// engine. The source is bounded by [`CHUNK_BYTES`].
pub(crate) fn run_quanta(
    source: &[u8],
    clock_step: f64,
    quanta: f64,
) -> Result<QuantaRun, ExecError> {
    install_limit_report();
    if !clock_step.is_finite() || !quanta.is_finite() || clock_step < 0.0 || quanta <= 0.0 {
        return Err(ExecError::Clock);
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
        return Err(ExecError::Chunk);
    }
    let mut first_status = 0i32;
    let mut yield_due = 0i32;
    let mut handler_active = 0i32;
    let mut preemptions = 0i32;
    let mut resumes = 0i32;
    let mut sleep = 0f32;
    let mut printed = vec![0u8; 4096];
    let mut printed_len = 0usize;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the call creates its own environment and frees it before
    // returning. `source` is borrowed for the call. `printed` and `err` are
    // ours. The process-global clock lives only for this call.
    // Lifetime: the shim does not keep `source`, `printed` or `err`.
    // Threading: the script thread is the caller. The shim holds a lock so a
    // second call does not step the same clock. Resident checks the clock on
    // this thread and does not start a watchdog.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`. `max_resumes` is
    // `QUANTA_RESUMES`. `printed.len()` and `err.len()` are the capacities
    // the shim writes.
    let code = unsafe {
        ferroan_executor_run_quanta(
            source.as_ptr(),
            source.len(),
            clock_step,
            quanta,
            c_int::try_from(QUANTA_RESUMES).unwrap_or(c_int::MAX),
            &mut first_status,
            &mut yield_due,
            &mut handler_active,
            &mut preemptions,
            &mut resumes,
            &mut sleep,
            printed.as_mut_ptr(),
            printed.len(),
            &mut printed_len,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 2 {
        let observed = u64::try_from(resumes).unwrap_or(u64::MAX).saturating_add(1);
        refuse(
            SCRIPT_QUANTA_RESUMES,
            Kind::Hard,
            u64::from(QUANTA_RESUMES),
            observed,
            "script quanta",
        );
        return Err(ExecError::Resume);
    }
    if code != 0 {
        return Err(ExecError::Engine(message_from(&err)));
    }
    if printed_len > printed.len() {
        return Err(ExecError::Engine(
            "print record exceeds the buffer".to_owned(),
        ));
    }
    printed.truncate(printed_len);
    let printed = String::from_utf8(printed)
        .map_err(|_| ExecError::Engine("print record is not utf-8".to_owned()))?;
    Ok(QuantaRun {
        first_status,
        yield_due: yield_due != 0,
        handler_active: handler_active != 0,
        preemptions,
        sleep,
        printed,
    })
}

/// Bytes one conformance result may hold. The shim enforces this before it
/// copies the script's returned value, and reports the full length so the
/// caller can refuse it through `script.conformance-result`.
#[cfg(feature = "conformance")]
const CONFORMANCE_RESULT_BYTES: usize = 4096;

/// Bytes one conformance script name may hold (P4.28a4). The bare VM names
/// each chunk after the case's script file with no cap; the shim builds
/// "=" + the name into a stack buffer of this size for `luau_load`, so Rust
/// refuses a longer name before the call, on `script.conformance-name`.
/// `FERROAN_CONFORMANCE_NAME_BYTES` in `ferroan_executor.h` is the same
/// number.
#[cfg(feature = "conformance")]
const CONFORMANCE_NAME_BYTES: usize = 256;

/// Refuse an overlong conformance script name on `script.conformance-name`,
/// before the name is copied anywhere (P4.28a4 re-review). The script
/// thread's queued command copies the caller's name into the command before
/// the worker's own check runs, so the bound fires at the ownership boundary
/// too: [`ScriptThread::run_conformance`](crate::ScriptThread::run_conformance)
/// refuses a longer name before it builds the command, and this stays as the
/// worker-side bound before the native call.
#[cfg(feature = "conformance")]
pub(crate) fn admit_conformance_name(name: &str) -> Result<(), ExecError> {
    let name_len = u64::try_from(name.len()).unwrap_or(u64::MAX);
    if name_len > CONFORMANCE_NAME_BYTES as u64 {
        refuse(
            SCRIPT_CONFORMANCE_NAME,
            Kind::Hard,
            CONFORMANCE_NAME_BYTES as u64,
            name_len,
            "script.conformance",
        );
        return Err(ExecError::Engine(
            "the conformance script name is too long".to_owned(),
        ));
    }
    Ok(())
}

/// Wall milliseconds the conformance resume loop may take (P4.28a4 review
/// fix). The bare VM's loop has no interrupt and no bound; the windowed host
/// this entry replaced ran each slice under a one-second window and cut a
/// script that never completed after eight windows. The direct resume runs
/// outside the engine's handler scope, where its interrupt callback returns
/// early, so the shim installs its own deadline interrupt callback around the
/// loop and cuts the run at the next safepoint past this bound, on
/// `script.conformance-run-milliseconds`. `kConformanceRunSeconds` (8.0) in
/// the shim is the same bound.
#[cfg(feature = "conformance")]
const CONFORMANCE_RUN_MILLIS: u64 = 8_000;

/// Bytes of script heap a conformance run may retain (P4.28a4 re-review).
/// The bare VM ran the conformance scripts with no limit, so the host
/// configures the script's limit at instantiation; the engine's allocation
/// callback enforces it only inside the engine's own execution scopes, which
/// the direct resume does not enter, so the shim installs its own allocation
/// callback around the resume loop and re-implements the engine's accounting
/// against the public used-memory API. A growth past this bound is refused at
/// the allocating instruction, on `script.conformance-memory-bytes`, and the
/// guard also measures the initial charge — the same walk and charged
/// bytecode — when it arms: a run whose loaded chunk already sits above the
/// bound is refused before the first resume on the same id, with the initial
/// total as the observed value (P4.28a4 third re-review). The two P4.28a5 OoM
/// cases are the exception: the shim instantiates each at the limit its own
/// pinned setup charged (200 and 48,000 bytes), neither this bound's initial
/// charge nor its readout applies to them, and the refusal lands on the
/// allocating growth as the engine's memory error — the case's recorded
/// result.
/// `kConformanceMemoryLimit` (512 KiB) in the shim is the same bound.
#[cfg(feature = "conformance")]
const CONFORMANCE_MEMORY_BYTES: usize = 512 * 1024;

/// The recursive yieldable helper's depth bound (P4.28a4 third re-review
/// self-review; the nested-chain budget is the fix-check review's). The
/// helper recurses once per unit of its count argument — a direct C++ call
/// the deadline hook cannot cut in its frame chain — and a script passing a
/// large count, or one nesting full chains through a callback at a chain's
/// bottom, would drive the script thread's stack to a fault, a process abort
/// rather than a reported limit. The shim refuses a count past this bound
/// before the first descent, and refuses the level that would push the run's
/// live helper frames past one full in-limit chain (this bound plus the
/// count's `n = 0` sentinel, 1,025 frames), on
/// `script.conformance-recursion-depth`, with the refused count — or, on a
/// nesting hit, the live-frame count that crossed the budget — as the
/// observed value. `kConformanceRecursionDepthLimit` (1,024) in the shim is
/// the same bound; the corpus's deepest recursion is 10.
#[cfg(feature = "conformance")]
const CONFORMANCE_RECURSION_DEPTH: u64 = 1024;

/// The value `tests/SLConformance.test.cpp` at the pin requires every case
/// to return (344).
#[cfg(feature = "conformance")]
const CONFORMANCE_EXPECTED: &[u8] = b"OK";

/// One conformance script's run (P4.28a1).
///
/// The record is private on purpose. The pinned verdict is not a compare of
/// the whole record: the suite reads the last value as a C string, so the
/// only verdict this type offers is [`ConformanceRun::passes`] (and
/// [`ConformanceRun::matches`] for a probe's own expected text), both of
/// which read the value the way line 344 reads it. [`ConformanceRun::value`]
/// hands out the whole record for a probe that needs the bytes themselves.
#[cfg(feature = "conformance")]
#[derive(Debug, PartialEq, Eq)]
pub struct ConformanceRun {
    /// The bytes the chunk's last returned value held, every one of them.
    /// Empty when the chunk returned nothing or its last value was no string
    /// or number; the bare VM's `REQUIRE(lua_gettop(L))` and
    /// `REQUIRE(lua_isstring(L, -1))` (342-343) fail those cases, and so does
    /// [`ConformanceRun::passes`], because an empty value never reads as
    /// `OK`. The value keeps bytes past an embedded NUL, and
    /// `script.conformance-result` bounds this full length.
    result: Vec<u8>,
}

#[cfg(feature = "conformance")]
impl ConformanceRun {
    /// The whole recorded value, bytes past an embedded NUL included. This
    /// is the record, not the verdict: a case passes on
    /// [`ConformanceRun::passes`].
    pub fn value(&self) -> &[u8] {
        &self.result
    }

    /// The pinned verdict: whether the recorded value passes
    /// `CHECK_EQ(std::string(lua_tostring(L, -1)), std::string("OK"))`
    /// (`tests/SLConformance.test.cpp` 344). A script that faulted or did not
    /// finish never reaches a `ConformanceRun`, as the bare VM's
    /// `checkStatus` fails it first.
    pub fn passes(&self) -> bool {
        self.matches(CONFORMANCE_EXPECTED)
    }

    /// Whether the recorded value reads as `expected` under the pinned
    /// comparison.
    ///
    /// `tests/SLConformance.test.cpp` at the pin compares
    /// `std::string(lua_tostring(L, -1))` with `std::string("OK")` (344).
    /// That `std::string` constructor takes the `const char*` the VM hands
    /// back — `lua_tolstring` returns the value's own buffer, `svalue(o)`
    /// (`VM/src/lapi.cpp` 548-565) — so it reads the value up to its first
    /// NUL byte. A last value carrying an embedded NUL therefore compares as
    /// the bytes before it, and the bytes after it take no part in the
    /// verdict: `"OK" .. string.char(0) .. "NO"` reads as `"OK"` and passes,
    /// while `"NO" .. string.char(0) .. "OK"` reads as `"NO"` and fails.
    ///
    /// This is the comparison, not the record. The record keeps every byte
    /// and the cap still bounds the full length, so a value whose prefix is
    /// short and whose whole length is past the cap is still refused.
    pub fn matches(&self, expected: &[u8]) -> bool {
        let end = self
            .result
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(self.result.len());
        self.result[..end] == *expected
    }
}

/// Set the process-wide `FFlag::LuauCoroutineFinally` for the conformance
/// host (P4.28a3). The pinned suite runs `dangerouslyexecuterequiredmodule.lua`
/// under both values of the flag (`tests/SLConformance.test.cpp` 1038-1045):
/// the flag selects the finish path the yield rejection takes
/// (`VM/src/lcorolib.cpp` 666-669) and the coroutine table's shape at VM
/// open. The flag is a process-wide VM global that the engine never sets
/// itself, so the second configuration runs in its own test process, which
/// sets the flag before the script thread starts and runs that one
/// configuration alone.
#[cfg(feature = "conformance")]
pub fn set_conformance_coroutine_finally(set: bool) {
    // SAFETY:
    // Ownership: the entry takes nothing; it assigns the engine library's
    // own flag variable.
    // Lifetime: nothing is retained past the call.
    // Threading: the flag is process-wide. The dedicated test process calls
    // this before it starts its script thread, so the thread's creation
    // orders the write before the VM reads the flag at open, and no other
    // thread in that process reads it.
    // Bounds: the input is one bool; there is no size to bound.
    unsafe {
        ferroan_executor_conformance_coroutine_finally(i32::from(set));
    }
}

/// Which pinned suite case a conformance run carries (P4.28a1, P4.28a4,
/// P4.28a5).
///
/// Each variant names a `TEST_CASE` in `tests/SLConformance.test.cpp` at the
/// `slua` pin. The value covers the P4.28a1 to P4.28a3 cases and memory
/// hygiene, which need no registration beyond the test-only part's defaults;
/// the other eight carry the registrations their pinned setups make, through
/// the test-only part of the shim, and the two OoM cases among them run at
/// the memory limit their pinned setup charged (P4.28a5) instead of the
/// host's corpus limit.
#[cfg(feature = "conformance")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConformanceCase {
    /// The values, UUID, integer, base64, require and Ares cases.
    Value,
    /// LLEvents (1076).
    LLEvents,
    /// LLTimers (1097).
    LLTimers,
    /// Lyieldable (1740).
    Lyieldable,
    /// llprim (1155).
    Llprim,
    /// llparticle (1836).
    Llparticle,
    /// Memory hygiene (1823): its pinned setup registers nothing.
    MemoryHygiene,
    /// Table Clone OoM (1209): the environment plus `change_memcat` (1215),
    /// run at the pinned 200-byte limit (1213). The refused clone is caught
    /// by the script's own `pcall`, so the case passes with `OK`.
    TableCloneOom,
    /// Weak Table OoM (1245): the environment plus `change_memcat` (1253),
    /// run at the pinned 48,000-byte limit (1251). The second fill is
    /// refused with nothing to catch it, so the case faults with the
    /// engine's memory label.
    WeakTableOom,
    /// ruleset_builder_collection (1870): the environment, the interned and
    /// fixed descriptor names (1886), `ruleset_apply` (1892-1897) and
    /// `ruleset_serialize_rel` (1900-1905).
    RulesetBuilderCollection,
}

#[cfg(feature = "conformance")]
impl ConformanceCase {
    /// The `FERROAN_CONFORMANCE_CASE_*` value in `ferroan_executor.h`.
    fn as_i32(self) -> c_int {
        match self {
            Self::Value => 0,
            Self::LLEvents => 1,
            Self::LLTimers => 2,
            Self::Lyieldable => 3,
            Self::Llprim => 4,
            Self::Llparticle => 5,
            Self::MemoryHygiene => 6,
            Self::TableCloneOom => 7,
            Self::WeakTableOom => 8,
            Self::RulesetBuilderCollection => 9,
        }
    }
}

/// Run one conformance script on the Executor host through the shim.
///
/// The script thread is the caller. The shim compiles the source with
/// `luau_compile_asset`, builds the image and instantiates the script, with
/// the test-only helpers of the conformance paragraph registered and the
/// `case`'s own registrations added. `name` is the case's script file name;
/// the shim compiles the source a second time as raw bytecode, loads it
/// under the bare VM's name for the case ("=" + the file name, which the
/// lltimers case reads back through debug.info), stages it in place of the
/// image main and resumes that chunk directly — the bare VM's own loop
/// (`tests/SLConformance.test.cpp` 331-338), with no wrapper frame between
/// the resume and the chunk. The script's last returned value is the
/// result, read off the completed thread's stack as the pinned suite checks
/// the last value there. A run that did not complete is an `ExecError::Engine`
/// carrying the error text the bare VM's status check would report; the
/// source is bounded by [`CHUNK_BYTES`], `name` by [`CONFORMANCE_NAME_BYTES`]
/// on `script.conformance-name`, a returned value longer than
/// [`CONFORMANCE_RESULT_BYTES`] is refused on `script.conformance-result`
/// before the shim copies it, a run whose resume loop passes
/// [`CONFORMANCE_RUN_MILLIS`] of wall time is cut at the next safepoint and
/// refused on `script.conformance-run-milliseconds`, a run past
/// [`CONFORMANCE_MEMORY_BYTES`] of retained script heap — its initial charge
/// before the first resume, or a growth during the run — is refused on
/// `script.conformance-memory-bytes` (the two P4.28a5 OoM cases are the
/// exception: each runs at the limit its pinned setup charged, 200 and
/// 48,000 bytes, and its refusal lands on the script as the engine's memory
/// error — the case's recorded result, not a readout on that id), and the
/// recursive yieldable helper's
/// descent is refused on `script.conformance-recursion-depth` when a chain's
/// count passes [`CONFORMANCE_RECURSION_DEPTH`] before its first descent, or
/// when nested chains would push the run's live helper frames past one full
/// in-limit chain.
#[cfg(feature = "conformance")]
pub(crate) fn run_conformance(
    source: &[u8],
    name: &str,
    case: ConformanceCase,
) -> Result<ConformanceRun, ExecError> {
    install_limit_report();
    bound_source(source)?;
    admit_conformance_name(name)?;
    let mut result = vec![0u8; CONFORMANCE_RESULT_BYTES];
    let mut result_len = 0usize;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the call creates its own environment, image and script and
    // frees them before returning. `source` and `name` are borrowed for the
    // call. `result` and `err` are ours.
    // Lifetime: the shim does not keep `source`, `name`, `result` or `err`.
    // The conformance record it writes lives in its frame for this call.
    // Threading: the script thread is the caller and the resume runs on it.
    // The shim installs a deadline interrupt callback and an allocation
    // callback around the resume loop and puts the VM's own callbacks back
    // before returning; the callback table is per-VM, this call's VM belongs
    // to it alone, and the bounds' state — the deadline clock, the memory
    // accounting, the recursion hit and the run's live-frame counter — is
    // thread-local like the case's clock and ABI state, so no other thread
    // reaches it and no watchdog thread starts. The engine's own allocation
    // callback enforces the script's memory limit only inside the engine's
    // execution scopes, which the direct resume does not enter; the shim's
    // callback re-implements that accounting against the public used-memory
    // API and is what bounds the run's retained heap, beside the wall-time
    // bound.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`, which is
    // `FERROAN_EXECUTOR_CHUNK_BYTES`. `name.len()` is at most
    // `CONFORMANCE_NAME_BYTES`; this function refuses a longer name on
    // `script.conformance-name` before the call, and the shim bounds it at
    // FERROAN_CONFORMANCE_NAME_BYTES, refuses NUL bytes and empty names
    // without reading past them. `result.len()` and `err.len()`
    // are the capacities the shim writes, including the trailing NUL in
    // `err`. The shim writes at most `result.len()` bytes into `result`; on
    // the cap refusal it writes nothing and reports the full length in
    // `result_len`, on the time-bound refusal it writes nothing into
    // `result` and reports the elapsed milliseconds in `result_len`, and on
    // the memory-bound refusal it writes nothing into `result` and reports
    // the bytes that crossed the bound in `result_len`. `case`
    // is one of the FERROAN_CONFORMANCE_CASE_* values the shim accepts; it
    // validates the range and
    // refuses anything else without reading the source.
    let code = unsafe {
        ferroan_executor_conformance(
            source.as_ptr(),
            source.len(),
            name.as_ptr().cast::<c_char>(),
            name.len(),
            case.as_i32(),
            result.as_mut_ptr(),
            result.len(),
            &mut result_len,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if code == 2 {
        let configured = u64::try_from(CONFORMANCE_RESULT_BYTES).unwrap_or(u64::MAX);
        let observed = u64::try_from(result_len).unwrap_or(u64::MAX);
        refuse(
            SCRIPT_CONFORMANCE_RESULT,
            Kind::Hard,
            configured,
            observed,
            "script.conformance",
        );
        return Err(ExecError::Engine(
            "conformance result exceeds the record cap".to_owned(),
        ));
    }
    if code == 3 {
        // The shim's deadline hook cut the run: the elapsed milliseconds are
        // the observed value that crossed the bound. This runs before the
        // result_len sanity check below, which the elapsed time (8,000+) does
        // not satisfy against the 4,096-byte result buffer.
        let observed = u64::try_from(result_len).unwrap_or(u64::MAX);
        refuse(
            SCRIPT_CONFORMANCE_RUN_MILLISECONDS,
            Kind::Hard,
            CONFORMANCE_RUN_MILLIS,
            observed,
            "script.conformance",
        );
        return Err(ExecError::Engine(
            "conformance script exceeded its time bound".to_owned(),
        ));
    }
    if code == 4 {
        // The shim's allocation callback refused a growth past the script's
        // memory bound: the bytes that crossed the bound are the observed
        // value. This runs before the result_len sanity check below, which
        // the observed size (524,288+) does not satisfy against the
        // 4,096-byte result buffer.
        let observed = u64::try_from(result_len).unwrap_or(u64::MAX);
        refuse(
            SCRIPT_CONFORMANCE_MEMORY_BYTES,
            Kind::Hard,
            CONFORMANCE_MEMORY_BYTES as u64,
            observed,
            "script.conformance",
        );
        return Err(ExecError::Engine(
            "conformance script exceeded its memory bound".to_owned(),
        ));
    }
    if code == 5 {
        // The shim's recursive yieldable helper refused a descent past the
        // depth bound: the refused count is the observed value, or on a
        // nesting hit the live-frame count that crossed the run's budget.
        // This runs before the result_len sanity check below, which the
        // observed count need not satisfy against the 4,096-byte result
        // buffer.
        let observed = u64::try_from(result_len).unwrap_or(u64::MAX);
        refuse(
            SCRIPT_CONFORMANCE_RECURSION_DEPTH,
            Kind::Hard,
            CONFORMANCE_RECURSION_DEPTH,
            observed,
            "script.conformance",
        );
        return Err(ExecError::Engine(
            "yieldable recursion exceeds the depth bound".to_owned(),
        ));
    }
    if result_len > result.len() {
        return Err(ExecError::Engine(
            "result record exceeds the buffer".to_owned(),
        ));
    }
    if code != 0 {
        return Err(ExecError::Engine(message_from(&err)));
    }
    result.truncate(result_len);
    Ok(ConformanceRun { result })
}

fn message_from(buf: &[u8]) -> String {
    let bytes = CStr::from_bytes_until_nul(buf)
        .map(|text| text.to_bytes())
        .unwrap_or(b"script chunk failed");
    String::from_utf8_lossy(bytes).into_owned()
}

#[repr(C)]
struct FerroanExecutor {
    _private: [u8; 0],
}

// SAFETY: these functions are the C API in `ferroan_executor.h`.
// Ownership, lifetime, threading and bounds are stated at each call.
unsafe extern "C" {
    fn ferroan_executor_open() -> *mut FerroanExecutor;
    fn ferroan_executor_close(vm: *mut FerroanExecutor);
    fn ferroan_executor_set_limit_report(report: Option<unsafe extern "C" fn(u64, u64)>);
    fn ferroan_executor_eval(
        vm: *mut FerroanExecutor,
        chunk: *const u8,
        len: usize,
        result: *mut i32,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_run_script(
        source: *const u8,
        len: usize,
        is_lsl: c_int,
        sim_fps: f32,
        time_dilation: f32,
        channel: *mut i32,
        message: *mut u8,
        message_cap: usize,
        message_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_region_open(
        source: *const u8,
        len: usize,
        change: i32,
        start_parameter: i32,
        post_on_rez: c_int,
        run: c_int,
        sim_fps: f32,
        time_dilation: f32,
        says: *mut u8,
        says_cap: usize,
        says_len: *mut usize,
        truncated: *mut i32,
        trunc_says: *mut i32,
        trunc_bytes: *mut i32,
        trunc_observed: *mut usize,
        queued_state_entry: *mut i32,
        queued_changed: *mut i32,
        queued_on_rez: *mut i32,
        ran_state_entry: *mut i32,
        ran_changed: *mut i32,
        ran_on_rez: *mut i32,
        sleep: *mut f32,
        finished: *mut i32,
        killed: *mut i32,
        min_delay_ms: *mut i32,
        start_count: *mut i32,
        start_events: *mut i32,
        start_floors: *mut i32,
        state_changed: *mut i32,
        timer_requested: *mut i32,
        timer_seconds: *mut f64,
        ran_count: *mut i32,
        ran_kinds: *mut i32,
        compile_refused: *mut i32,
        lane_parked: *mut i32,
        reset: *mut i32,
        timer_carried: *mut i32,
        listens: *mut i32,
        err: *mut c_char,
        err_cap: usize,
        bridge: *const FerroanUrlBridge,
        url_dropped: *mut u64,
    ) -> *mut FerroanRegion;
    fn ferroan_executor_region_open_document(
        source: *const u8,
        len: usize,
        blob: *const u8,
        blob_len: usize,
        state: c_int,
        running: c_int,
        granter: *const c_char,
        granter_len: usize,
        perms_mask: i32,
        change: i32,
        run: c_int,
        sim_fps: f32,
        time_dilation: f32,
        says: *mut u8,
        says_cap: usize,
        says_len: *mut usize,
        truncated: *mut i32,
        trunc_says: *mut i32,
        trunc_bytes: *mut i32,
        trunc_observed: *mut usize,
        queued_state_entry: *mut i32,
        queued_changed: *mut i32,
        ran_state_entry: *mut i32,
        ran_changed: *mut i32,
        sleep: *mut f32,
        finished: *mut i32,
        killed: *mut i32,
        min_delay_ms: *mut i32,
        start_count: *mut i32,
        start_events: *mut i32,
        start_floors: *mut i32,
        state_changed: *mut i32,
        timer_requested: *mut i32,
        timer_seconds: *mut f64,
        ran_count: *mut i32,
        ran_kinds: *mut i32,
        compile_refused: *mut i32,
        lane_parked: *mut i32,
        reset: *mut i32,
        timer_carried: *mut i32,
        listens: *mut i32,
        current_state: *mut i32,
        imported: *mut i32,
        parse_fault: *mut i32,
        parse_observed: *mut usize,
        err: *mut c_char,
        err_cap: usize,
        bridge: *const FerroanUrlBridge,
        url_dropped: *mut u64,
    ) -> *mut FerroanRegion;
    fn ferroan_executor_region_continue(
        region: *mut FerroanRegion,
        sim_fps: f32,
        time_dilation: f32,
        head_kind: c_int,
        head_channel: i32,
        head_name: *const u8,
        head_name_len: usize,
        head_key: *const u8,
        head_message: *const u8,
        head_message_len: usize,
        head_rd_type: i32,
        head_rd_channel: *const u8,
        head_rd_channel_len: usize,
        head_rd_message: *const u8,
        head_rd_message_len: usize,
        head_rd_idata: i32,
        head_rd_sdata: *const u8,
        head_rd_sdata_len: usize,
        head_event: c_int,
        head_count: i32,
        head_pos_x: f32,
        head_pos_y: f32,
        head_pos_z: f32,
        head_ds_key: *const u8,
        head_ds_data: *const u8,
        head_ds_data_len: usize,
        head_change: i32,
        head_ctrl_agent: *const u8,
        head_ctrl_held: i32,
        head_ctrl_change: i32,
        head_email: *const u8,
        head_email_len: usize,
        head_lm_sender: i32,
        head_lm_num: i32,
        head_lm_text: *const u8,
        head_lm_text_len: usize,
        head_lm_key: *const u8,
        head_oz_key: *const u8,
        says: *mut u8,
        says_cap: usize,
        says_len: *mut usize,
        truncated: *mut i32,
        trunc_says: *mut i32,
        trunc_bytes: *mut i32,
        trunc_observed: *mut usize,
        queued_state_entry: *mut i32,
        queued_changed: *mut i32,
        queued_on_rez: *mut i32,
        ran_state_entry: *mut i32,
        ran_changed: *mut i32,
        ran_on_rez: *mut i32,
        sleep: *mut f32,
        finished: *mut i32,
        min_delay_ms: *mut i32,
        start_count: *mut i32,
        start_events: *mut i32,
        start_floors: *mut i32,
        state_changed: *mut i32,
        head_outcome: *mut i32,
        timer_requested: *mut i32,
        timer_seconds: *mut f64,
        ran_count: *mut i32,
        ran_kinds: *mut i32,
        lane_parked: *mut i32,
        reset: *mut i32,
        timer_carried: *mut i32,
        listens: *mut i32,
        err: *mut c_char,
        err_cap: usize,
        url_dropped: *mut u64,
    ) -> c_int;
    fn ferroan_executor_region_post(
        region: *mut FerroanRegion,
        kind: i32,
        arg: i32,
        sim_fps: f32,
        time_dilation: f32,
        says: *mut u8,
        says_cap: usize,
        says_len: *mut usize,
        truncated: *mut i32,
        trunc_says: *mut i32,
        trunc_bytes: *mut i32,
        trunc_observed: *mut usize,
        queued_state_entry: *mut i32,
        queued_changed: *mut i32,
        queued_on_rez: *mut i32,
        ran_state_entry: *mut i32,
        ran_changed: *mut i32,
        ran_on_rez: *mut i32,
        sleep: *mut f32,
        finished: *mut i32,
        min_delay_ms: *mut i32,
        start_count: *mut i32,
        start_events: *mut i32,
        start_floors: *mut i32,
        state_changed: *mut i32,
        timer_requested: *mut i32,
        timer_seconds: *mut f64,
        ran_count: *mut i32,
        ran_kinds: *mut i32,
        lane_parked: *mut i32,
        reset: *mut i32,
        timer_carried: *mut i32,
        listens: *mut i32,
        err: *mut c_char,
        err_cap: usize,
        url_dropped: *mut u64,
    ) -> c_int;
    fn ferroan_executor_region_handles(region: *mut FerroanRegion, kind: i32) -> c_int;
    fn ferroan_executor_region_close(region: *mut FerroanRegion);

    fn ferroan_executor_region_event_handlers(region: *const FerroanRegion) -> u64;
    fn ferroan_executor_region_handler_active(region: *const FerroanRegion) -> c_int;
    fn ferroan_executor_region_inject_unmarked_sleep(
        region: *mut FerroanRegion,
        seconds: f32,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_region_save(
        region: *mut FerroanRegion,
        out: *mut u8,
        cap: usize,
        out_len: *mut usize,
        big_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_region_restore(
        source: *const u8,
        len: usize,
        state: *const u8,
        state_len: usize,
        sim_fps: f32,
        time_dilation: f32,
        sleep: *mut f32,
        finished: *mut i32,
        memory_limit: *mut i64,
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut FerroanRegion;
    #[cfg(feature = "golden-fixtures")]
    fn ferroan_executor_saved_open(
        asset: *const u8,
        asset_len: usize,
        state: *const u8,
        state_len: usize,
        current_handler: *mut i64,
        sticky_handler: *mut i64,
        current_events: *mut i64,
        current_state: *mut i32,
        handler_active: *mut i32,
        sleep: *mut f32,
        memory_limit: *mut i64,
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut FerroanSaved;
    #[cfg(feature = "golden-fixtures")]
    fn ferroan_executor_saved_dispatch(
        saved: *mut FerroanSaved,
        event: c_int,
        status: *mut i32,
        handler_active: *mut i32,
        sleep: *mut f32,
        printed: *mut u8,
        printed_cap: usize,
        printed_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    #[cfg(feature = "golden-fixtures")]
    fn ferroan_executor_saved_resume(
        saved: *mut FerroanSaved,
        status: *mut i32,
        handler_active: *mut i32,
        sleep: *mut f32,
        printed: *mut u8,
        printed_cap: usize,
        printed_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    #[cfg(feature = "golden-fixtures")]
    fn ferroan_executor_saved_save(
        saved: *mut FerroanSaved,
        out: *mut u8,
        cap: usize,
        out_len: *mut usize,
        big_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    #[cfg(feature = "golden-fixtures")]
    fn ferroan_executor_saved_close(saved: *mut FerroanSaved);
    fn ferroan_executor_run_snapshot_script(
        source: *const u8,
        len: usize,
        sim_fps: f32,
        time_dilation: f32,
        blob: *const u8,
        blob_len: usize,
        channel: *mut i32,
        message: *mut u8,
        message_cap: usize,
        message_len: *mut usize,
        parse_observed: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_run_script_says(
        source: *const u8,
        len: usize,
        is_lsl: c_int,
        sim_fps: f32,
        time_dilation: f32,
        say_count_cap: usize,
        say_bytes_cap: usize,
        out: *mut u8,
        out_cap: usize,
        out_len: *mut usize,
        says: *mut usize,
        say_over: *mut u64,
        sleep_ms: *mut i32,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_set_ossl_denial(text: *const c_char, len: usize) -> c_int;
    fn ferroan_executor_set_ossl_named_verdicts(
        entries: *const FerroanOsslNamedVerdict,
        count: c_int,
    ) -> c_int;
    fn ferroan_executor_lane_take_request(
        region: *mut FerroanRegion,
        buf: *mut u8,
        cap: usize,
        out_len: *mut usize,
        out_needed: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_lane_answer(
        region: *mut FerroanRegion,
        value_kind: u8,
        value: *const u8,
        value_len: usize,
        has_event: c_int,
        event_key: *const u8,
        event_key_len: usize,
        event_data: *const u8,
        event_data_len: usize,
        err: *mut c_char,
        err_cap: usize,
        events_dropped: *mut c_int,
        event_bytes_dropped: *mut c_int,
        event_bytes_seen: *mut usize,
    ) -> c_int;
    fn ferroan_executor_run_quanta(
        source: *const u8,
        len: usize,
        clock_step: f64,
        quanta: f64,
        max_resumes: c_int,
        first_status: *mut i32,
        yield_due: *mut i32,
        handler_active: *mut i32,
        preemptions: *mut i32,
        resumes: *mut i32,
        sleep_after: *mut f32,
        printed: *mut u8,
        printed_cap: usize,
        printed_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_quanta_open(
        source: *const u8,
        len: usize,
        clock_step: f64,
        quanta: f64,
        status: *mut i32,
        yield_due: *mut i32,
        handler_active: *mut i32,
        sleep_after: *mut f32,
        printed: *mut u8,
        printed_cap: usize,
        printed_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut FerroanQuanta;
    fn ferroan_executor_quanta_resume(
        script: *mut FerroanQuanta,
        status: *mut i32,
        yield_due: *mut i32,
        handler_active: *mut i32,
        sleep_after: *mut f32,
        printed: *mut u8,
        printed_cap: usize,
        printed_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_quanta_close(script: *mut FerroanQuanta);
    fn ferroan_executor_perms_open(
        source: *const u8,
        len: usize,
        task_id: *const c_char,
        task_len: usize,
        owner_id: *const c_char,
        owner_len: usize,
        sim_fps: f32,
        time_dilation: f32,
        err: *mut c_char,
        err_cap: usize,
        slices_hit: *mut u8,
    ) -> *mut FerroanPerms;
    fn ferroan_executor_perms_answer(
        session: *mut FerroanPerms,
        granter: *const c_char,
        granter_len: usize,
        answer: i32,
        err: *mut c_char,
        err_cap: usize,
        slices_hit: *mut u8,
    ) -> c_int;
    fn ferroan_executor_perms_readout(
        session: *mut FerroanPerms,
        out: *mut u8,
        out_cap: usize,
        out_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_perms_close(session: *mut FerroanPerms);
    fn ferroan_executor_memory_grow(
        source: *const u8,
        len: usize,
        grew: *mut c_int,
        kept: *mut c_int,
        used: *mut c_int,
        limit: *mut c_int,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_memory_host(
        source: *const u8,
        len: usize,
        limit: *mut c_int,
        same: *mut c_int,
        other: *mut c_int,
        free_mem: *mut c_int,
        used: *mut c_int,
        vm_limit: *mut c_int,
        vm_used: *mut c_int,
        at_free_used: *mut c_int,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_memory_fault(
        source: *const u8,
        len: usize,
        seen: *mut c_int,
        fault: *mut c_char,
        fault_cap: usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_memory_pair(
        source: *const u8,
        len: usize,
        first_base: *mut c_int,
        second_base: *mut c_int,
        first_after: *mut c_int,
        second_after: *mut c_int,
        first_reading: *mut c_int,
        second_reading: *mut c_int,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
}

// SAFETY: these functions are the C API in `ferroan_executor.h`. They exist
// only under the crate's `conformance` feature; the default build declares
// neither them nor the native implementations. Ownership, lifetime, threading
// and bounds are stated at the calls in `run_conformance` and
// `set_conformance_coroutine_finally`.
#[cfg(feature = "conformance")]
unsafe extern "C" {
    fn ferroan_executor_conformance(
        source: *const u8,
        len: usize,
        name: *const c_char,
        name_len: usize,
        conformance_case: c_int,
        result: *mut u8,
        result_cap: usize,
        result_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_conformance_coroutine_finally(set: c_int);
}

// ---------------------------------------------------------------------------
// The pure script functions' C entry (P4.F1.7, Q341). The bodies are the
// safe functions in `functions/strings.rs`; the shim (`executor.cpp`) marshals the
// Lua values, calls [`ferroan_pure_call`], and pushes the result. This is
// the D123 boundary: the foreign-pointer operations stay in the executor
// module, and every function in `functions/strings.rs` stays safe Rust.
// ---------------------------------------------------------------------------

/// The argument block, mirroring `FerroanPureArgs` in `executor.cpp`. Up to
/// four string arguments, four integers, two floats, one vector and two
/// lists, in call order within each kind. The ids know the layout, and
/// `checked` refuses a call whose counts do not match the id's own, so a
/// slot past the count is never read. Q344 raised the string count from
/// three to four for `llVerifyRSA`, which takes `(data, signature,
/// publicKeyPem, algorithm)`. A list argument is the flat preorder the
/// scene walk builds, charged against the same budgets
/// ([`crate::scene::SCENE_LIST_BYTES`], [`crate::scene::SCENE_LIST_DEPTH`]),
/// and its elements ride the trampoline's arena for the call (Q432d's
/// widened grammar: Q522's draw calls and Q523's pen, font and transform
/// calls take the three kinds).
#[repr(C)]
pub(crate) struct FerroanPureArgs {
    pub(crate) str_ptr: [*const u8; 4],
    pub(crate) str_len: [usize; 4],
    pub(crate) str_count: c_int,
    pub(crate) ints: [c_int; 4],
    pub(crate) int_count: c_int,
    pub(crate) floats: [f32; 2],
    pub(crate) float_count: c_int,
    pub(crate) vectors: [[f32; 3]; 1],
    pub(crate) vector_count: c_int,
    pub(crate) lists: [*const FerroanSceneElement; 2],
    /// The flat slots each list argument's array holds.
    pub(crate) list_slots: [usize; 2],
    /// The top-level child count each list argument carries.
    pub(crate) list_tops: [usize; 2],
    pub(crate) list_count: c_int,
}

// The function ids the shim passes, generated from the markers in
// src/bindings/ by build.rs (Q432b). They match the FERROAN_PURE_*
// enumerators in the generated ferroan_bindings.inc, from the one scan, so
// the two mirrors cannot drift.
include!(concat!(env!("OUT_DIR"), "/ferroan_pure_ids.rs"));

/// The status codes [`ferroan_pure_call`] returns.
pub(crate) const PURE_OK_INT: c_int = 0;
pub(crate) const PURE_OK_STR: c_int = 1;
/// The script dies: the shim raises a Lua error with the text in `err`.
pub(crate) const PURE_THROW: c_int = 2;
/// An internal error: the shim raises a Lua error with the text in `err`.
pub(crate) const PURE_INTERNAL: c_int = 3;
/// The pin's `ShoutError` speaks the `Script error: ` text in `err` on
/// DEBUG_CHANNEL and the call answers the empty string; the script goes on.
pub(crate) const PURE_SHOUT: c_int = 4;
/// The pin's `TerminateWithError` stops the script; `err` carries the .NET
/// message the kill shout names, and the shim marks the fault as a kill.
pub(crate) const PURE_KILL: c_int = 5;

/// What one call produced.
pub(crate) enum Outcome {
    Int(i32),
    Str(Vec<u8>),
    /// The pin throws here. The text [`ferroan_pure_call`] writes to `err`
    /// rides in the variant, so a binding body in `functions` builds its
    /// own throw text and this module stays the only writer of the
    /// caller's buffers.
    Throw(Cow<'static, str>),
    /// The pin shouts and answers empty, the script going on; the
    /// `Script error: ` text [`ferroan_pure_call`] writes to `err` rides
    /// in the variant, as in [`Self::Throw`] (Q353).
    Shout(Cow<'static, str>),
    /// The pin's `TerminateWithError` stops the script; the .NET message
    /// [`ferroan_pure_call`] writes to `err` rides in the variant, as in
    /// [`Self::Throw`] (Q353).
    Kill(Cow<'static, str>),
}

/// The string blocks [`ferroan_pure_call`] has handed the shim and the shim
/// has not freed yet. The shim frees every block it is handed — after the
/// push copied its bytes and on the VM's refusal of the push both (the
/// guard in `pure_invoke`) — so the count returns to its baseline after
/// every call, and a refused push that leaks its block is what a test sees.
/// The two ends run on the script thread; the run's reply channel is what
/// orders a test's reading after its own runs.
static PURE_BLOCKS_IN_FLIGHT: AtomicU64 = AtomicU64::new(0);

/// Test-only: the blocks handed to the shim and not yet freed. Other
/// tests' script threads can be mid-call when this is read, so the leak
/// test compares the count over many refused pushes, where one leaked
/// block per push outweighs any transient in-flight block.
#[cfg(test)]
fn pure_blocks_in_flight() -> u64 {
    PURE_BLOCKS_IN_FLIGHT.load(Ordering::SeqCst)
}

/// The milliseconds the last `iwStringCodec` call wrote, or -1 for none, and
/// clear the channel for the next call.
///
/// The pure path's status codes carry a result, a shout and a kill and no
/// sleep, and no binding adds one, so Q349's codec sleep travels the way
/// `llXorBase64Strings`'s 300 ms travels — onto the run's record — with the
/// number itself coming from Rust instead of being a constant the trampoline
/// knows. The codec computes it from the input's length and from whether it
/// shouted, and the trampoline in `bindings/string_codec.cpp` is the only reader.
///
/// # Safety
///
/// The shim calls this on the script thread inside a run, and the script thread
/// is the only writer and the only reader of the thread local behind it. It
/// returns a plain integer: no pointer crosses the boundary and nothing is kept.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_codec_sleep_take() -> c_int {
    crate::halcyon::codec_sleep_take()
}

/// Clear the sleep channel, so a call the generated arm refuses on its argument
/// count — one that never reaches the Rust body — cannot leave the previous
/// call's number for the next one to read.
///
/// # Safety
///
/// As [`ferroan_codec_sleep_take`]: the script thread only, no pointer crosses
/// the boundary, nothing is kept.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_codec_sleep_clear() {
    crate::halcyon::codec_sleep_clear();
}

/// Reports a Ferroan bound the shim refused from inside a running script, so
/// the crossing leaves a readout the way every other bound does (Q345). The
/// shim hands the id as text because the catalog is Rust's; an id this build
/// does not know is dropped rather than reported under another row's name.
///
/// # Safety
///
/// `id` and `route` are NUL-terminated strings this crate's own shim passes:
/// the only caller is the declaration in `executor.cpp`, and every call site
/// hands one of its own string literals. Each is read once, up to its
/// terminator, and nothing is kept past the call. `configured` and `observed`
/// are plain integers. The call happens on the script thread inside a run;
/// `ferroan_diag` keeps its own counters, so no state here is shared with the
/// shim beyond the two strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_limit_refuse(
    id: *const c_char,
    configured: u64,
    observed: u64,
    route: *const c_char,
) {
    if id.is_null() || route.is_null() {
        return;
    }
    // SAFETY: the shim passes one of its own NUL-terminated string literals
    // for each, and both live for the duration of the call — the same
    // contract `ferroan_pure_call`'s declaration in `executor.cpp` carries.
    // Neither is kept past the call.
    let (id, route) = unsafe { (CStr::from_ptr(id), CStr::from_ptr(route)) };
    // The catalog is Rust's, so the shim's id is matched against it rather
    // than trusted: an unknown id is dropped, and a crossing is never reported
    // under another row's name.
    let catalog_id: &'static str = match id.to_str() {
        Ok("script.perlin-octaves") => SCRIPT_PERLIN_OCTAVES,
        // The llListen counting seam's refusal past the per-script cap
        // (executor.cpp's LISTEN_PER_SCRIPT_CAP), under the same id the
        // ListenManager's own refusals report (listens.rs).
        Ok("script.listen-per-script") => SCRIPT_LISTEN_PER_SCRIPT,
        _ => return,
    };
    // The route is the readout's own text. A route the shim could not hand as
    // UTF-8 is reported under the generic one rather than dropping the crossing.
    let route = route.to_str().unwrap_or("script");
    refuse(catalog_id, Kind::Hard, configured, observed, route);
}

// SAFETY: the shim's C side of the same observation for the hash family
// (P4.F1.9's review fix): `ferroan_hash_scopes_in_flight` in `executor.cpp`
// counts the std::string scopes the hash entries hold, and a scope a VM
// refusal's longjmp skips leaves the count above its baseline.
#[cfg(test)]
unsafe extern "C" {
    fn ferroan_hash_scopes_in_flight() -> u64;
}

/// Test-only: the hash family's string scopes alive right now. Other
/// tests' script threads can be mid-entry when this is read, so the leak
/// test compares the count over many refused pushes, where one skipped
/// guard per push outweighs any transient scope.
///
/// # Safety
/// The declaration matches the shim's `extern "C"` definition in
/// `executor.cpp`, which the build always compiles; the call reads one
/// process-global atomic the shim updates on its script thread and touches
/// nothing else.
#[cfg(test)]
fn hash_scopes_in_flight() -> u64 {
    // SAFETY: as documented above — one atomic read against a matching
    // `extern "C"` definition, no pointer crosses the boundary.
    unsafe { ferroan_hash_scopes_in_flight() }
}

/// One pure function call. `func` is a [`PURE_*`] id; the argument block
/// and the out pointers follow the contract in `executor.cpp`.
///
/// # Safety
///
/// `func` is a known id, `args` points at a filled `FerroanPureArgs`
/// whose string pointers and lengths the shim has bounds-checked and whose
/// integer and float slots the id's declared counts fill, and
/// `int_result`, `out`, `out_len`, `out_cap`, `err` and `err_cap` are
/// valid for writing per the contract. The shim calls this on the script
/// thread; the functions hold no shared state, so the call is reentrant
/// and thread-safe regardless. A string-status answer hands the shim a
/// block it frees with [`ferroan_pure_free_string`]: the shim copies the
/// answer into a Lua string inside a protected call and frees the block
/// once the copy owns it, or on a refused push frees the block and
/// re-raises the VM's own error (`pure_invoke` in `executor.cpp`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_pure_call(
    func: c_int,
    args: *const FerroanPureArgs,
    int_result: *mut c_int,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if args.is_null() {
        write_err(err, err_cap, "pure call without arguments");
        return PURE_INTERNAL;
    }
    // SAFETY: the caller guarantees `args` points at a filled block that
    // outlives the call, the string slots it declares hold the bytes the
    // shim read off the Lua stack, and the integer and float slots hold the
    // counts and values the id reads.
    let args = unsafe { &*args };
    let checked = |want_strs: c_int,
                   want_ints: c_int,
                   want_floats: c_int,
                   want_vectors: c_int,
                   want_lists: c_int|
     -> Result<(), c_int> {
        if args.str_count == want_strs
            && args.int_count == want_ints
            && args.float_count == want_floats
            && args.vector_count == want_vectors
            && args.list_count == want_lists
        {
            Ok(())
        } else {
            write_err(err, err_cap, "pure call argument count");
            Err(PURE_INTERNAL)
        }
    };
    let str_at = |i: usize| -> &'static [u8] {
        // SAFETY: `checked` ran first and guarantees the slot is present;
        // the shim filled every present slot with a pointer and a length
        // that bounds the bytes, and the block outlives the call.
        unsafe { std::slice::from_raw_parts(args.str_ptr[i], args.str_len[i]) }
    };
    let int_at = |i: usize| -> c_int {
        // `ints` is a plain array inside the block the caller owns for
        // the call, and `checked` ran first.
        args.ints[i]
    };
    let float_at = |i: usize| -> f32 {
        // As `int_at`: a plain array, and `checked` ran first.
        args.floats[i]
    };
    let vector_at = |i: usize| -> [f32; 3] {
        // As `int_at`: a plain array, and `checked` ran first.
        args.vectors[i]
    };
    // The list slot's decode (Q432d): the same walk-shaped block the scene
    // arm's slots carry, into the owned tree a pure body reads. A malformed
    // slot — the shape the charged walk cannot produce — refuses with the
    // internal status, as the count check does.
    let list_at = |i: usize| -> Result<Vec<ListValue>, c_int> {
        match decode_list_slot(args.lists[i], args.list_slots[i], args.list_tops[i]) {
            Ok(list) => Ok(list),
            Err(text) => {
                write_err(err, err_cap, &text);
                Err(PURE_INTERNAL)
            }
        }
    };
    // The dispatch, generated from the same marker scan as the ids above
    // (Q432b): one arm per binding id, in id order, calling the safe Rust
    // body the marker names with the argument block's slots in the
    // marker's `args` order. A binding row edits nothing here.
    let outcome: Result<Outcome, c_int> =
        include!(concat!(env!("OUT_DIR"), "/ferroan_pure_dispatch.rs"));
    match outcome {
        Ok(Outcome::Int(value)) => {
            if int_result.is_null() {
                write_err(err, err_cap, "pure call without an integer result");
                return PURE_INTERNAL;
            }
            // SAFETY: the caller passes a writable `int_result` for an
            // integer-status return.
            unsafe { *int_result = value };
            PURE_OK_INT
        }
        Ok(Outcome::Str(value)) => {
            if out.is_null() || out_len.is_null() || out_cap.is_null() {
                write_err(err, err_cap, "pure call without a string result");
                return PURE_INTERNAL;
            }
            let mut value = std::mem::ManuallyDrop::new(value);
            // SAFETY: the caller passes writable `out`, `out_len` and
            // `out_cap` for a string-status return, and frees the block
            // with `ferroan_pure_free_string` using the length and
            // capacity this writes.
            unsafe {
                *out = value.as_mut_ptr();
                *out_len = value.len();
                *out_cap = value.capacity();
            }
            PURE_BLOCKS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
            PURE_OK_STR
        }
        Ok(Outcome::Throw(text)) => {
            write_err(err, err_cap, &text);
            PURE_THROW
        }
        Ok(Outcome::Shout(text)) => {
            write_err(err, err_cap, &text);
            PURE_SHOUT
        }
        Ok(Outcome::Kill(text)) => {
            write_err(err, err_cap, &text);
            PURE_KILL
        }
        Err(status) => status,
    }
}

/// Frees a string block [`ferroan_pure_call`] wrote. The shim calls it
/// with the pointer, length and capacity the call returned.
///
/// # Safety
///
/// `ptr`, `len` and `cap` are exactly the values the last
/// [`ferroan_pure_call`] wrote for a string-status return, and `ptr` is
/// freed at most once. A null pointer does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_pure_free_string(ptr: *mut u8, len: usize, cap: usize) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: the caller guarantees the pointer, length and capacity came
    // from one `Vec<u8>` this module pushed, and that no other call frees
    // it.
    unsafe {
        drop(Vec::from_raw_parts(ptr, len, cap));
    }
    PURE_BLOCKS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
}

/// The length the copy into an `err` buffer of `err_cap` bytes keeps: the
/// message's own length when it fits the buffer's text bytes, and otherwise the
/// last UTF-8 character boundary at or below `err_cap - 1`, so the buffer never
/// ends on a split sequence and the bytes the shim hands back are text. A
/// `&str`'s own length is always a boundary, so the walk moves only a message
/// that was already too long. The convention is `routing.rs`'s refusal cut, which
/// walks the same way at the same buffer's size - `REFUSAL_REASON_BYTES` ties to
/// `ERR_BYTES` - and `ferroan-scene`'s `floor_char_boundary` cuts at its own
/// limits.
fn err_cut(msg: &str, err_cap: usize) -> usize {
    // The subtraction is the helper's own and saturating: both writers today
    // early-return at a zero cap before they reach here, so the value is exactly
    // `err_cap - 1` for every live caller, and a future writer that forgets that
    // guard gets 0 back instead of a wrapped `usize::MAX` handing the copy the
    // whole message past a zero-byte buffer.
    let mut end = msg.len().min(err_cap.saturating_sub(1));
    while end > 0 && !msg.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn write_err(err: *mut c_char, err_cap: usize, msg: &str) {
    if err.is_null() || err_cap == 0 {
        return;
    }
    // The copy stops at a character boundary, by `err_cut`, so a message past
    // the buffer ends on a whole code point. The flow that can reach here past
    // the buffer is the regex kill text, which quotes a script-controlled
    // pattern whole (`script.regex-kill-bytes`).
    // SAFETY: the caller passes a writable `err` of `err_cap` bytes, as
    // the contract states.
    unsafe {
        let n = err_cut(msg, err_cap);
        std::ptr::copy_nonoverlapping(msg.as_ptr() as *const c_char, err, n);
        *err.add(n) = 0;
    }
}

/// A bridge text argument as `&str` (Q354). Every grammar the entries read is
/// ASCII — the `CastToInt` and `CastToFloat` arms, the tuple split and the
/// UUID hex — and a byte at or above 0x80 matches no arm of any of them, so
/// a lossy read of a non-UTF-8 Lua string answers exactly what the raw bytes
/// answer: U+FFFD stops each scan where the invalid byte stopped it, and no
/// arm's output depends on the bytes past it. The LSL strings an LSL script
/// builds are UTF-8 already; the read is the defense for a SLua one that is
/// not. The equivalence is measured on both sides, not argued alone: on a
/// battery of invalid and multibyte byte strings the arms answer identically
/// on the lossy read and on the bytes stopped at the first byte at or above
/// 0x80, and the full-match grammars answer none for every non-UTF-8 shape
/// (`the_lossy_reading_answers_what_the_raw_bytes_answer` holds the
/// differential); the pin's own bodies, run verbatim on .NET 10, answer the
/// port the same on the lossy, the stopped and the per-byte readings of the
/// battery — docs/found/Q354.md records the reading, the boundary the
/// per-byte reading crosses included.
fn bridge_text(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}

// ── The P4.F2.1 list accessors' value conversions (Q354) ───────────────────
//
// The eight named entries `executor.cpp`'s list-accessor handlers call. Each
// is the D123 boundary for one conversion the pin runs on a list element:
// the handler reads the element off the VM's table, and an entry answers the
// pin's `Encoding` and `LSLList` bodies over it through the ports of
// `functions/net.rs` and `functions/omv.rs`, so one implementation answers
// every caller. They are named entries and not ids in `ferroan_pure_call`'s
// generated dispatch because the pure grammar has no slot for what these
// answer — a float's bits, a parsed tuple's components, a string a handler
// pushes in its LSL value's own shape — and the Q432b rule's marker layout
// governs bindings the generator can express. A missing symbol is a link
// error, so the two mirrors cannot drift the way an id table can.
//
// The statuses are the pure call's own (`PURE_OK_INT`, `PURE_OK_STR`,
// `PURE_THROW`, `PURE_INTERNAL`), a string answer is a block
// `ferroan_pure_free_string` frees like the pure call's, and the text a
// throw carries is the pin's exception wording the shim raises.

/// The string block the three text entries answer: the bytes as one `Vec<u8>`
/// the shim frees with [`ferroan_pure_free_string`], the length and capacity
/// this writes, and the in-flight count the free returns.
///
/// # Safety
/// `out`, `out_len` and `out_cap` are valid for writing per the contract in
/// `executor.cpp`, and the shim calls this on the script thread.
unsafe fn list_text_block(
    text: String,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if out.is_null() || out_len.is_null() || out_cap.is_null() {
        write_err(err, err_cap, "list access without a string result");
        return PURE_INTERNAL;
    }
    let mut value = std::mem::ManuallyDrop::new(text.into_bytes());
    // SAFETY: the caller passes writable `out`, `out_len` and `out_cap` for
    // a string-status return, and frees the block with
    // `ferroan_pure_free_string` using the length and capacity this writes.
    unsafe {
        *out = value.as_mut_ptr();
        *out_len = value.len();
        *out_cap = value.capacity();
    }
    PURE_BLOCKS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
    PURE_OK_STR
}

/// The element text one handler hands an entry: the shim's borrowed bytes
/// (the VM's own string, or the handler's dashed-key buffer), which outlive
/// the call, read as the slice they came from.
///
/// # Safety
/// `text` points at `text_len` bytes the handler read off the VM's table or
/// wrote into its own frame buffer, and both outlive the call.
unsafe fn list_text_arg<'a>(text: *const u8, text_len: usize) -> &'a [u8] {
    // SAFETY: the caller guarantees the pointer, length and liveness above;
    // the length bounds the read exactly.
    unsafe { std::slice::from_raw_parts(text, text_len) }
}

/// `Encoding.CastToInt` (`Encoding.cs` 45-83) over one element's text — the
/// string-shaped element's answer of `llList2Integer`. [`PURE_OK_INT`] with
/// the integer in `int_result`, or [`PURE_THROW`] with the pin's uncaught
/// `FormatException` text in `err` — the same wording `IwParseError::
/// CastToIntFormat` carries for the parse path; the shim raises it, and the
/// script stops the way the pin's tick catch stops it
/// (`PhloxExecutionScheduler.cs` 1441-1452).
///
/// # Safety
/// `text` points at `text_len` bytes per [`list_text_arg`]'s contract, and
/// `int_result`, `err` and `err_cap` are valid for writing per the contract
/// in `executor.cpp`. The shim calls this on the script thread; the function
/// holds no shared state, so the call is reentrant and thread-safe
/// regardless.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_cast_to_int(
    text: *const u8,
    text_len: usize,
    int_result: *mut c_int,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::cast_to_int;
    if text.is_null() || int_result.is_null() {
        write_err(err, err_cap, "list access without a text argument");
        return PURE_INTERNAL;
    }
    // SAFETY: `text` points at `text_len` bytes per this function's contract,
    // live across the call; the slice the helper borrows is in bounds.
    let bytes = unsafe { list_text_arg(text, text_len) };
    match cast_to_int(&bridge_text(bytes)) {
        Ok(value) => {
            // SAFETY: the caller passes a writable `int_result` for an
            // integer-status return.
            unsafe { *int_result = value };
            PURE_OK_INT
        }
        Err(parsed) => {
            write_err(
                err,
                err_cap,
                &format!("The input string '{parsed}' was not in a correct format."),
            );
            PURE_THROW
        }
    }
}

/// `Encoding.CastToFloat` (`Encoding.cs` 85-118) over one element's text —
/// the string-shaped element's answer of `llList2Float`. The answer is the
/// `f32`'s IEEE-754 bits in `int_result`: the protocol carries an integer,
/// and the handler memcpy's the bits into the float its LSL function pushes.
/// The function is total — the grammar's words and over-large mantissas
/// answer 0.0 and the infinity — so the status is always [`PURE_OK_INT`].
///
/// # Safety
/// As [`ferroan_list_cast_to_int`]'s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_cast_to_float(
    text: *const u8,
    text_len: usize,
    int_result: *mut c_int,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::cast_to_float;
    if text.is_null() || int_result.is_null() {
        write_err(err, err_cap, "list access without a text argument");
        return PURE_INTERNAL;
    }
    // SAFETY: `text` points at `text_len` bytes per this function's contract,
    // live across the call; the slice the helper borrows is in bounds.
    let bytes = unsafe { list_text_arg(text, text_len) };
    // SAFETY: the caller passes a writable `int_result` for an
    // integer-status return.
    unsafe { *int_result = cast_to_float(&bridge_text(bytes)).to_bits() as i32 };
    PURE_OK_INT
}

/// The pin's `UUID.TryParse(sv, out _)` test (`LSLSystemAPI.cs` 16128) over
/// one element's text — `llGetListEntryType`'s string-shaped element, which
/// the handler maps to TYPE_KEY (1) or TYPE_STRING (0) here. Total, and the
/// status is always [`PURE_OK_INT`].
///
/// # Safety
/// As [`ferroan_list_cast_to_int`]'s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_is_uuid_text(
    text: *const u8,
    text_len: usize,
    int_result: *mut c_int,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::uuid_try_parse;
    if text.is_null() || int_result.is_null() {
        write_err(err, err_cap, "list access without a text argument");
        return PURE_INTERNAL;
    }
    // SAFETY: `text` points at `text_len` bytes per this function's contract,
    // live across the call; the slice the helper borrows is in bounds.
    let bytes = unsafe { list_text_arg(text, text_len) };
    // SAFETY: the caller passes a writable `int_result` for an
    // integer-status return.
    unsafe { *int_result = i32::from(uuid_try_parse(&bridge_text(bytes)).is_some()) };
    PURE_OK_INT
}

/// `Encoding.Fixed`'s float form (`Encoding.cs` 128-138, 162-165) — one
/// float element's six-digit text of `llList2String`: the value widened to
/// double first, six fractional digits under the invariant culture, the sign
/// dropped from a value that rounds to all zeros. The answer is a string
/// block [`ferroan_pure_free_string`] frees.
///
/// # Safety
/// `out`, `out_len` and `out_cap` are valid for writing per the contract in
/// `executor.cpp`, and the shim calls this on the script thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_fixed_six(
    value: f32,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::fixed_six;
    // SAFETY: the caller passes writable `out`, `out_len` and `out_cap` for a
    // string-status return and frees the block with
    // `ferroan_pure_free_string` (this function's contract); the value is the
    // shim's own float and the error buffer is writable per the contract.
    unsafe { list_text_block(fixed_six(value), out, out_len, out_cap, err, err_cap) }
}

/// `Encoding.Vector3ToStringWith6FractionalDigits` (`Encoding.cs` 151-155)
/// — one vector element's `<x, y, z>` text of `llList2String`, each
/// component by the same fixed-six rule.
///
/// # Safety
/// As [`ferroan_list_fixed_six`]'s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_vector_text(
    x: f32,
    y: f32,
    z: f32,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::vector_fixed_six;
    // SAFETY: the caller passes writable `out`, `out_len` and `out_cap` for a
    // string-status return and frees the block with
    // `ferroan_pure_free_string` (this function's contract); the components
    // are the shim's own floats and the error buffer is writable per the
    // contract.
    unsafe {
        list_text_block(
            vector_fixed_six([x, y, z]),
            out,
            out_len,
            out_cap,
            err,
            err_cap,
        )
    }
}

/// `Encoding.QuaternionToStringWith6FractionalDigits` (`Encoding.cs`
/// 157-161) — one rotation element's `<x, y, z, w>` text of `llList2String`.
///
/// # Safety
/// As [`ferroan_list_fixed_six`]'s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_quaternion_text(
    x: f32,
    y: f32,
    z: f32,
    w: f32,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::quaternion_fixed_six;
    // SAFETY: the caller passes writable `out`, `out_len` and `out_cap` for a
    // string-status return and frees the block with
    // `ferroan_pure_free_string` (this function's contract); the components
    // are the shim's own floats and the error buffer is writable per the
    // contract.
    unsafe {
        list_text_block(
            quaternion_fixed_six([x, y, z, w]),
            out,
            out_len,
            out_cap,
            err,
            err_cap,
        )
    }
}

/// `Encoding.TryParseLslVector` (`Encoding.cs` 172-206) — a string element
/// of `llList2Vector`: the flag in `parsed` (1 the text parses, 0 the
/// handler answers `Vector3.Zero` the way `GetVector3Item`
/// (`LSLList.cs` 345-366) does) and the three components as the platform's
/// own floats. Total, and the status is always [`PURE_OK_INT`].
///
/// # Safety
/// `text` points at `text_len` bytes per [`list_text_arg`]'s contract,
/// `parsed` is a writable flag and `components` three writable `f32` slots,
/// all per the contract in `executor.cpp`; the shim calls this on the script
/// thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_parse_vector(
    text: *const u8,
    text_len: usize,
    parsed: *mut c_int,
    components: *mut f32,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::try_parse_lsl_vector;
    if text.is_null() || parsed.is_null() || components.is_null() {
        write_err(err, err_cap, "list access without a text argument");
        return PURE_INTERNAL;
    }
    // SAFETY: `text` points at `text_len` bytes per this function's contract,
    // live across the call; the slice the helper borrows is in bounds.
    let bytes = unsafe { list_text_arg(text, text_len) };
    // SAFETY: the caller passes a writable flag and three writable `f32`
    // slots; the write stays inside them.
    unsafe {
        std::slice::from_raw_parts_mut(components, 3).fill(0.0);
        *parsed = 0;
        if let Some(v) = try_parse_lsl_vector(&bridge_text(bytes)) {
            *parsed = 1;
            for (k, component) in v.iter().enumerate() {
                *components.add(k) = *component;
            }
        }
    }
    PURE_OK_INT
}

/// `Encoding.TryParseLslRotation` (`Encoding.cs` 184-206) — a string
/// element of `llList2Rot`: the same flag and the four components, the
/// failure answer `Quaternion.Identity` the handler pushes
/// (`LSLList.cs` 368-389). Total, and the status is always [`PURE_OK_INT`].
///
/// # Safety
/// As [`ferroan_list_parse_vector`]'s, with four writable `f32` slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_parse_rotation(
    text: *const u8,
    text_len: usize,
    parsed: *mut c_int,
    components: *mut f32,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::try_parse_lsl_rotation;
    if text.is_null() || parsed.is_null() || components.is_null() {
        write_err(err, err_cap, "list access without a text argument");
        return PURE_INTERNAL;
    }
    // SAFETY: `text` points at `text_len` bytes per this function's contract,
    // live across the call; the slice the helper borrows is in bounds.
    let bytes = unsafe { list_text_arg(text, text_len) };
    // SAFETY: the caller passes a writable flag and four writable `f32`
    // slots; the write stays inside them.
    unsafe {
        std::slice::from_raw_parts_mut(components, 4).fill(0.0);
        *parsed = 0;
        if let Some(q) = try_parse_lsl_rotation(&bridge_text(bytes)) {
            *parsed = 1;
            for (k, component) in q.iter().enumerate() {
                *components.add(k) = *component;
            }
        }
    }
    PURE_OK_INT
}

// ── The four regex calls of P4.F1.13 (Q347) ───────────────────────────────
//
// The bodies are Rust, in `src/functions/regex.rs`, and this entry is the
// D123 boundary that marshals the Lua values, the gate line the `os*` bodies
// open with, and the block shapes the shim pushes. The ids, the status codes
// and the shout kinds match the constants in `executor.cpp`.

/// The element tags a [`FerroanRegexList`] carries.
const REGEX_LIST_STR: c_int = 0;
const REGEX_LIST_INT: c_int = 1;

/// One `osMatchString` list element, mirroring `FerroanRegexElement` in
/// `executor.cpp`. A string element's bytes live in the block
/// [`FerroanRegexList`] carries, as the JSON list's do.
#[repr(C)]
pub struct FerroanRegexElement {
    /// [`REGEX_LIST_STR`] or [`REGEX_LIST_INT`].
    pub tag: c_int,
    /// The integer element's value.
    pub int_value: c_int,
    /// The string element's bytes, into the block's strings arena.
    pub str: *const u8,
    /// The string element's byte count; zero never dereferences the pointer.
    pub str_len: usize,
}

/// The list block [`ferroan_regex_call`] returns for `osMatchString`,
/// mirroring `FerroanJsonList`'s shape: the elements pointing into one
/// strings arena, both vectors' counts and capacities carried so the shim
/// can free the whole block with [`ferroan_regex_list_free`] after it
/// pushed the table.
#[repr(C)]
pub struct FerroanRegexList {
    /// The element array.
    pub elements: *const FerroanRegexElement,
    /// The element count.
    pub element_count: usize,
    /// The element array's capacity.
    pub element_cap: usize,
    /// The strings arena.
    pub strings: *const u8,
    /// The arena's byte count.
    pub strings_len: usize,
    /// The arena's capacity.
    pub strings_cap: usize,
}

/// The function ids [`ferroan_regex_call`] takes. They match the
/// `FERROAN_REGEX_*` defines in `executor.cpp`.
pub(crate) const REGEX_OS_MATCH_STRING: c_int = 0;
pub(crate) const REGEX_OS_REGEX_IS_MATCH: c_int = 1;
pub(crate) const REGEX_OS_REPLACE_STRING: c_int = 2;
pub(crate) const REGEX_IW_MATCH_STRING: c_int = 3;

/// The status codes [`ferroan_regex_call`] returns.
pub(crate) const REGEX_OK_INT: c_int = 0;
pub(crate) const REGEX_OK_STR: c_int = 1;
pub(crate) const REGEX_OK_LIST: c_int = 2;
/// The script dies: the shim marks the fault with `err`'s text and raises a
/// Lua error, the path the pin's uncaught exception and the gate's denial
/// take (Q336, Q418). `err` carries the text.
pub(crate) const REGEX_KILL: c_int = 3;
/// An internal error: the shim raises a Lua error with the text in `err`.
pub(crate) const REGEX_INTERNAL: c_int = 4;

/// The shout kinds, matching the shim's constants: none, the timeout
/// ("regex timed out") and the invalid pattern ("Possible invalid regular
/// expression detected."). The shim prefixes `Script error: ` and speaks it
/// on the debug channel before the result.
pub(crate) const REGEX_SHOUT_NONE: c_int = 0;
pub(crate) const REGEX_SHOUT_TIMEOUT: c_int = 1;
pub(crate) const REGEX_SHOUT_INVALID: c_int = 2;

/// One regex call: `func` is a [`REGEX_*`] id, the argument block is a
/// [`FerroanPureArgs`] (the ids know which slots the call uses), and the out
/// pointers follow the contract in `executor.cpp`.
///
/// # Safety
///
/// `func` is a known id, `args` points at a filled `FerroanPureArgs` whose
/// string pointers and lengths the shim has bounds-checked, and `int_result`,
/// `out`, `out_len`, `out_cap`, `list`, `shout`, `err` and `err_cap` are
/// valid for writing per the contract. The shim calls this on the script
/// thread; the gate and the facts it reads are thread-locals of that thread,
/// so the call sees the session it drives.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_regex_call(
    func: c_int,
    args: *const FerroanPureArgs,
    int_result: *mut c_int,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    list: *mut *mut FerroanRegexList,
    shout: *mut c_int,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    use crate::functions::{
        ROUTE, RegexListEntry, RegexOutcome, Shout, iw_match_string, os_match_string,
        os_regex_is_match, os_replace_string,
    };

    if args.is_null() {
        write_err(err, err_cap, "regex call without arguments");
        return REGEX_INTERNAL;
    }
    // SAFETY: the caller guarantees `args` points at a filled block that
    // outlives the call, and the string slots it declares hold the bytes
    // the shim read off the Lua stack.
    let args = unsafe { &*args };
    let checked = |want_strs: c_int, want_ints: c_int| -> Result<(), c_int> {
        if args.str_count == want_strs && args.int_count == want_ints {
            Ok(())
        } else {
            write_err(err, err_cap, "regex call argument count");
            Err(REGEX_INTERNAL)
        }
    };
    let str_at = |i: usize| -> &'static [u8] {
        // SAFETY: `checked` ran first and guarantees the slot is present;
        // the shim filled every present slot with a pointer and a length
        // that bounds the bytes, and the block outlives the call.
        unsafe { std::slice::from_raw_parts(args.str_ptr[i], args.str_len[i]) }
    };
    let int_at = |i: usize| -> c_int {
        // `ints` is a plain array inside the block the caller owns for
        // the call, and `checked` ran first.
        args.ints[i]
    };

    // The pin's `OsslCheck` line each `os*` body opens with (12382, 12420,
    // 13110); `iwMatchString` (15636) carries none. A denial is the script
    // stop, and `err` carries the text the pin throws.
    let gate = match func {
        REGEX_OS_MATCH_STRING => Some((ThreatLevel::VeryLow, "osMatchString")),
        REGEX_OS_REGEX_IS_MATCH => Some((ThreatLevel::Low, "osRegexIsMatch")),
        REGEX_OS_REPLACE_STRING => Some((ThreatLevel::VeryLow, "osReplaceString")),
        _ => None,
    };
    if let Some((level, name)) = gate
        && let Err(denial) = ossl_check(level, name)
    {
        write_err(err, err_cap, &denial);
        return REGEX_KILL;
    }

    let call = match func {
        REGEX_OS_MATCH_STRING => {
            checked(2, 1).map(|()| os_match_string(str_at(0), str_at(1), int_at(0)))
        }
        REGEX_OS_REGEX_IS_MATCH => checked(2, 0).map(|()| os_regex_is_match(str_at(0), str_at(1))),
        REGEX_OS_REPLACE_STRING => checked(3, 2)
            .map(|()| os_replace_string(str_at(0), str_at(1), str_at(2), int_at(0), int_at(1))),
        REGEX_IW_MATCH_STRING => {
            checked(2, 1).map(|()| iw_match_string(str_at(0), str_at(1), int_at(0)))
        }
        _ => {
            write_err(err, err_cap, "regex call without a function id");
            return REGEX_INTERNAL;
        }
    };
    let call = match call {
        Ok(call) => call,
        Err(status) => return status,
    };

    // The shout the pin raises inside the call, before the value exists;
    // the shim speaks it first and pushes the result after.
    let kind = match call.shout {
        None => REGEX_SHOUT_NONE,
        Some(Shout::Timeout) => REGEX_SHOUT_TIMEOUT,
        Some(Shout::Invalid) => REGEX_SHOUT_INVALID,
    };
    if shout.is_null() {
        if kind != REGEX_SHOUT_NONE {
            write_err(err, err_cap, "regex call without a shout slot");
            return REGEX_INTERNAL;
        }
    } else {
        // SAFETY: the caller passes a writable `shout` for every status.
        unsafe { *shout = kind };
    }

    match call.outcome {
        RegexOutcome::Int(value) => {
            if int_result.is_null() {
                write_err(err, err_cap, "regex call without an integer result");
                return REGEX_INTERNAL;
            }
            // SAFETY: the caller passes a writable `int_result` for an
            // integer-status return.
            unsafe { *int_result = value };
            REGEX_OK_INT
        }
        RegexOutcome::Str(value) => {
            if out.is_null() || out_len.is_null() || out_cap.is_null() {
                write_err(err, err_cap, "regex call without a string result");
                return REGEX_INTERNAL;
            }
            let mut value = std::mem::ManuallyDrop::new(value);
            // SAFETY: the caller passes writable `out`, `out_len` and
            // `out_cap` for a string-status return, and frees the block
            // with `ferroan_pure_free_string` — the same `Vec<u8>` layout
            // this pushes — using the length and capacity this writes.
            unsafe {
                *out = value.as_mut_ptr();
                *out_len = value.len();
                *out_cap = value.capacity();
            }
            PURE_BLOCKS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
            REGEX_OK_STR
        }
        RegexOutcome::List(entries) => {
            if list.is_null() {
                write_err(err, err_cap, "regex call without a list slot");
                return REGEX_INTERNAL;
            }
            // The strings one concatenation, then the elements pointing
            // into it, as `ferroan_json_2_list` builds its block.
            let mut strings: Vec<u8> = Vec::new();
            let mut spans: Vec<(usize, usize)> = Vec::with_capacity(entries.len());
            for entry in &entries {
                match entry {
                    RegexListEntry::Str(text) => {
                        spans.push((strings.len(), text.len()));
                        strings.extend_from_slice(text);
                    }
                    RegexListEntry::Int(_) => spans.push((0, 0)),
                }
            }
            let base = strings.as_ptr();
            let mut elements: Vec<FerroanRegexElement> = Vec::with_capacity(entries.len());
            for (entry, (offset, len)) in entries.iter().zip(spans) {
                elements.push(match entry {
                    RegexListEntry::Int(value) => FerroanRegexElement {
                        tag: REGEX_LIST_INT,
                        int_value: *value,
                        str: ptr::null(),
                        str_len: 0,
                    },
                    RegexListEntry::Str(_) => FerroanRegexElement {
                        tag: REGEX_LIST_STR,
                        int_value: 0,
                        // The pointer names `offset` bytes of the strings
                        // arena below, which outlives the element block's
                        // life. An empty element never dereferences it,
                        // and the shim pushes `""` for it.
                        str: base.wrapping_add(offset),
                        str_len: len,
                    },
                });
            }
            let strings = std::mem::ManuallyDrop::new(strings);
            let elements = std::mem::ManuallyDrop::new(elements);
            let block = FerroanRegexList {
                elements: elements.as_ptr(),
                element_count: elements.len(),
                element_cap: elements.capacity(),
                strings: strings.as_ptr(),
                strings_len: strings.len(),
                strings_cap: strings.capacity(),
            };
            // SAFETY: the caller receives the one block and frees it with
            // `ferroan_regex_list_free` using the counts and capacities
            // this writes.
            unsafe { *list = Box::into_raw(Box::new(block)) };
            REGEX_OK_LIST
        }
        RegexOutcome::Die(text) => {
            // The engine's kill text is its whole wording, and the `Invalid`
            // message quotes the pattern inside it, so a script-controlled
            // pattern can carry the text past this buffer's cap: the input
            // bound admits patterns to 524,288 bytes and the pin's
            // `TerminateWithError` carries its message uncapped, so the cut
            // is the divergence (docs/found/Q347.md). The buffer is the
            // shim's fixed `ERR_BYTES`, the figure the refusal bound ties to,
            // and a cut reports as a truncate with the observed length, so
            // the divergence leaves a readout instead of vanishing into the
            // truncation (docs/LIMITS.md, `script.regex-kill-bytes`). The
            // other texts this boundary writes are fixed and short; this is
            // the one unbounded, script-controlled flow through the buffer.
            if !err.is_null() && err_cap > 0 && text.len() >= err_cap {
                hit(&Hit {
                    id: SCRIPT_REGEX_KILL_BYTES,
                    kind: Kind::Hard,
                    configured: u64::try_from(ERR_BYTES).unwrap_or(u64::MAX),
                    observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
                    action: Action::Truncate,
                    route: ROUTE,
                    agent_id: None,
                });
            }
            write_err(err, err_cap, &text);
            REGEX_KILL
        }
    }
}

/// Frees the block [`ferroan_regex_call`] wrote.
///
/// # Safety
///
/// `list` is exactly the pointer the last call wrote, and it is freed at most
/// once. A null pointer does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_regex_list_free(list: *mut FerroanRegexList) {
    if list.is_null() {
        return;
    }
    // SAFETY: the caller guarantees the pointer, the counts and the
    // capacities came from one `ferroan_regex_call` return, that the shim
    // finished reading the elements, and that no other call frees the
    // block. The element and string vectors are the ones this module
    // pushed; their pointers are plain data with no drop glue.
    unsafe {
        let list = *Box::from_raw(list);
        drop(Vec::from_raw_parts(
            list.elements as *mut FerroanRegexElement,
            list.element_count,
            list.element_cap,
        ));
        drop(Vec::from_raw_parts(
            list.strings as *mut u8,
            list.strings_len,
            list.strings_cap,
        ));
    }
}

// ---------------------------------------------------------------------------
// The scene-call bindings of Q432c. The frame thread answers them (D39: it
// owns the scene state): the shim's trampoline marshals the arguments into
// the block below, `ferroan_scene_call` decodes it and hands the call to the
// bridge the region frame installed on the script thread, and the answer
// comes back as a value the shim pushes. This is the D123 boundary for the
// scene path, as the pure section above is for the pure one: the
// foreign-pointer operations stay in this module, and the values, the codec,
// the charging and the thread's host context are `crate::scene`'s safe Rust.
// ---------------------------------------------------------------------------

/// The argument block, mirroring `FerroanSceneArgs` in `executor.cpp`. The
/// caps are the marker grammar's: at most four text slots (`s` and `k`
/// between them, a key crossing as its text), five integers, three floats,
/// two vectors, two rotations and two lists, in call order within each kind. A
/// list argument is the flat preorder the engine's own type numbers mark;
/// the pointers it carries are the shim's for the duration of the call.
#[repr(C)]
pub(crate) struct FerroanSceneArgs {
    pub text_ptr: [*const u8; 4],
    pub text_len: [usize; 4],
    pub text_count: c_int,
    pub ints: [c_int; 5],
    pub int_count: c_int,
    pub floats: [f32; 3],
    pub float_count: c_int,
    pub vectors: [[f32; 3]; 2],
    pub vector_count: c_int,
    pub rotations: [[f32; 4]; 2],
    pub rotation_count: c_int,
    pub lists: [*const FerroanSceneElement; 2],
    /// The flat slots each list argument's array holds.
    pub list_slots: [usize; 2],
    /// The top-level child count each list argument carries.
    pub list_tops: [usize; 2],
    pub list_count: c_int,
}

/// One element of a scene list, mirroring `FerroanSceneElement` in
/// `executor.cpp`. `kind` is the engine's own `LSLIType` number
/// ([`SCENE_KIND_*`] below); a list element's children are the
/// `child_span` slots that follow it in preorder, `child_count` of them.
#[repr(C)]
pub(crate) struct FerroanSceneElement {
    pub kind: c_int,
    pub int_value: c_int,
    pub float_value: f32,
    pub components: [f32; 4],
    pub text_ptr: *const u8,
    pub text_len: usize,
    pub child_count: usize,
    pub child_span: usize,
}

/// The list block a scene answer carries, mirroring `FerroanSceneList` in
/// `executor.cpp`. The shim reads the elements, pushes them and frees the
/// whole block with [`ferroan_scene_free_result`].
#[repr(C)]
pub(crate) struct FerroanSceneList {
    pub elements: *const FerroanSceneElement,
    pub element_count: usize,
    pub element_cap: usize,
    pub strings: *const u8,
    pub strings_len: usize,
    pub strings_cap: usize,
    pub top_count: usize,
}

/// The result slot [`ferroan_scene_call`] writes, mirroring
/// `FerroanSceneResult` in `executor.cpp`. The shim zero-fills it; the
/// status the call returns says which fields carry the answer. The pause
/// fields (Q375) ride every value status: `sleep_ms` the milliseconds the
/// pin's `ScriptSleep` leaves on the script — 0 leaves it alone — and the
/// `shout` block the pin's `ShoutError` runs inside the call, already cut
/// and prefixed as the pin cuts and prefixes it; the shim frees it with
/// [`ferroan_scene_free_result`] after it spoke it, the way the text block.
#[repr(C)]
pub(crate) struct FerroanSceneResult {
    pub integer: c_int,
    pub number: f32,
    pub vector: [f32; 3],
    pub quaternion: [f32; 4],
    pub text_ptr: *mut u8,
    pub text_len: usize,
    pub text_cap: usize,
    pub list: *mut FerroanSceneList,
    pub sleep_ms: c_int,
    pub shout_ptr: *mut u8,
    pub shout_len: usize,
    pub shout_cap: usize,
}

/// The status codes [`ferroan_scene_call`] returns. A text, key or list
/// status carries a heap block the shim frees with
/// [`ferroan_scene_free_result`] after its push copied the bytes. A throw or
/// an internal error carries its text in `err`.
pub(crate) const SCENE_VOID: c_int = 0;
pub(crate) const SCENE_INT: c_int = 1;
pub(crate) const SCENE_FLOAT: c_int = 2;
pub(crate) const SCENE_VECTOR: c_int = 3;
pub(crate) const SCENE_ROTATION: c_int = 4;
pub(crate) const SCENE_TEXT: c_int = 5;
pub(crate) const SCENE_KEY: c_int = 6;
pub(crate) const SCENE_LIST: c_int = 7;
/// The script dies: the shim raises a Lua error with the text in `err`.
pub(crate) const SCENE_THROW: c_int = 8;
/// An internal error: the shim raises a Lua error with the text in `err`.
pub(crate) const SCENE_INTERNAL: c_int = 9;
/// The pin's throw: the script dies with the text in `err` as a kill — the
/// gate's master-switch denial the OSSL scene arms raise. Unlike [`SCENE_THROW`],
/// the shim marks the fault (`FaultKind::Unknown`) and this thread's kill
/// marker before it raises, as the format kill does, so the engine keeps the
/// text and the drive stops the script with it (Q530).
pub(crate) const SCENE_KILL: c_int = 10;

/// The list element kinds: the engine's own `LSLIType` numbers (llsl.h), so
/// a list element crosses as the type the engine gave it.
pub(crate) const SCENE_KIND_NULL: c_int = 0;
pub(crate) const SCENE_KIND_INTEGER: c_int = 1;
pub(crate) const SCENE_KIND_FLOATINGPOINT: c_int = 2;
pub(crate) const SCENE_KIND_STRING: c_int = 3;
pub(crate) const SCENE_KIND_KEY: c_int = 4;
pub(crate) const SCENE_KIND_VECTOR: c_int = 5;
pub(crate) const SCENE_KIND_QUATERNION: c_int = 6;
pub(crate) const SCENE_KIND_LIST: c_int = 7;

// The heap blocks this thread's [`ferroan_scene_call`] has handed the shim
// and the shim has not freed yet, counted on the calling thread: both ends
// of a block run on the script thread — the entry writes the block where it
// answers, and the shim frees it after its push copied its bytes, on the
// push's success and on the VM's refusal of the push both (the guard in
// `scene_invoke`) — so the count is the thread's own and returns to its
// baseline after every call made on it, and a refused push that leaks its
// block is what a test sees. Per-thread and not process-global because
// cargo test runs this crate's tests on parallel threads: a global count
// lets one test's in-flight block trip another test's baseline reading,
// and the bridge's one-call-in-flight rule gives each script thread at
// most one block anyway.
thread_local! {
    static SCENE_BLOCKS_IN_FLIGHT: Cell<u64> = const { Cell::new(0) };
}

/// The pause a [`SceneAnswer::ValueDelayed`] answer carried (Q375): the
/// sleep's milliseconds and the shout's bytes. The generated arm is a
/// pass-through expression with no room to answer twice, so the slot the
/// [`scene_arm`] sets carries the pause to [`ferroan_scene_call`], which
/// reads it back into the result slot right after the dispatch — the
/// thread's own, as [`SCENE_BLOCKS_IN_FLIGHT`] is, and safe on the same
/// rule: one call is in flight per thread ([`SceneBridge`] refuses a
/// second concurrent caller), and the drive-facts pattern
/// ([`set_drive_facts`]) covers the same shape.
struct ScenePause {
    sleep_ms: u32,
    shout: Option<Vec<u8>>,
}

thread_local! {
    static SCENE_PAUSE: RefCell<Option<ScenePause>> = const { RefCell::new(None) };
}

/// Test-only: the blocks this thread handed to the shim and not yet freed,
/// as [`pure_blocks_in_flight`] is for the pure path. The count is the
/// reading thread's own, so a test running in parallel with another's scene
/// call does not see the other's in-flight blocks; a leak test still
/// compares the count over many calls, where one leaked block per call
/// outweighs any transient in-flight block on the thread.
#[cfg(test)]
pub(crate) fn scene_blocks_in_flight() -> u64 {
    SCENE_BLOCKS_IN_FLIGHT.with(|count| count.get())
}

// SAFETY: this is the shim's own counter entry (`executor.cpp`, the scene
// list-arena registry D181's closing guard names): it reads the calling
// thread's registry size and touches nothing else. The registry lives and is
// drained on the script thread, and the tests read it on the thread the run
// made the calls on. Gated with its only caller, as a declaration nothing
// reads outside tests would warn.
#[cfg(test)]
unsafe extern "C" {
    fn ferroan_scene_arenas_in_flight() -> usize;
}

/// Test-only: the scene list arenas this thread's registry holds — the calls'
/// in-flight arenas plus any the engine's own raises left for a later entry's
/// clear. A refused or raised call that built an arena must read the count back
/// to its baseline, as [`scene_blocks_in_flight`] does for the result blocks.
#[cfg(test)]
pub(crate) fn scene_arenas_in_flight() -> usize {
    // SAFETY: the entry reads this thread's registry and keeps no pointer.
    unsafe { ferroan_scene_arenas_in_flight() }
}

/// One scene-call function call. `func` is a `crate::scene_ids::SCENE_*`
/// id; the argument block, the result slot and the error text follow the
/// contract in `executor.cpp`. `used_memory` is the calling script's VM
/// memory figure the shim sampled at the call (Q772), which the thread's
/// accounting runtime publishes for the session before the answer crosses.
///
/// # Safety
///
/// `func` is a known id, `args` points at a filled `FerroanSceneArgs` whose
/// pointers and lengths the shim's readers bounds-checked and whose pointees
/// live for the call, and `result`, `err` and `err_cap` are valid for
/// writing per the contract. The shim calls this on the script thread; the
/// bridge may block for the frame's answer, and no state this module holds
/// is shared across calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_scene_call(
    func: c_int,
    args: *const FerroanSceneArgs,
    used_memory: c_int,
    result: *mut FerroanSceneResult,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if args.is_null() {
        write_err(err, err_cap, "scene call without arguments");
        return SCENE_INTERNAL;
    }
    // SAFETY: the caller guarantees `args` points at a filled block that
    // outlives the call, and the slots it declares hold what the shim's
    // readers produced. The shim calls this on the script thread and blocks
    // in it, so no other thread writes the block while this reads it.
    let args = unsafe { &*args };
    // The pause slot belongs to the call in flight: a previous call on this
    // thread left nothing in it, and the arm below sets it only for a
    // `ValueDelayed` answer this call reads back below.
    SCENE_PAUSE.with(|slot| *slot.borrow_mut() = None);
    // The thread's host context: the bridge the region frame installed and
    // the part the driven session belongs to. A script the region did not
    // start on a part — an eval, a quanta session, a restored script until
    // P4.27c wires its routing — runs without one, and its scene calls are
    // refused here with the text below rather than answered from nowhere.
    let answer = crate::scene::with_scene_context(|owner, session, item, bridge| {
        // The live VM memory sample rides ahead of the answer (Q772): the
        // pin's `ScriptTotal` reads `MemInfo.MemoryUsed` at the call it
        // answers, so the session's published figure is this call's
        // reading. An id with no published mark — a rezzed or unowned
        // session — takes the sample as nothing to update.
        crate::scene::note_call_memory(session, used_memory);
        // The dispatch, generated from the same marker scan as the ids
        // (Q432c): one arm per scene binding id, in id order. An arm checks
        // the block's counts against the marker's `args`, decodes it, hands
        // the call to the bridge and admits the answer only in the kind the
        // marker's `result` names. A binding row edits nothing here.
        let answer: Result<SceneValue, c_int> =
            include!(concat!(env!("OUT_DIR"), "/ferroan_scene_dispatch.rs"));
        answer
    });
    let Some(answer) = answer else {
        write_err(
            err,
            err_cap,
            "scene call without a host: the script is not a region script",
        );
        return SCENE_INTERNAL;
    };
    match answer {
        Ok(value) => {
            let status = encode_scene_result(value, result, err, err_cap);
            // A value status carries the answer's pause when the bridge's
            // answer set one (Q375): the sleep's milliseconds and the shout's
            // block into the slot the shim reads next. A refusal — the key
            // cap, the malformed argument — fails the call loudly and leaves
            // the pause behind: the pin's call did not return a key to pause
            // for either.
            if (SCENE_VOID..=SCENE_LIST).contains(&status) {
                write_scene_pause(result);
            }
            status
        }
        Err(status) => status,
    }
}

/// One generated arm's work: the count check against the marker's `args`,
/// the decode, the bridge call and the kind admission. `counts` is the
/// marker's (text, integer, float, vector, rotation, list) argument counts,
/// and `expect` the kind its `result` names.
#[allow(clippy::too_many_arguments)]
fn scene_arm(
    args: &FerroanSceneArgs,
    owner: SceneOwner,
    session: SessionId,
    item: Option<Uuid>,
    bridge: &Arc<dyn SceneBridge>,
    func: c_int,
    counts: (c_int, c_int, c_int, c_int, c_int, c_int),
    expect: SceneExpect,
    err: *mut c_char,
    err_cap: usize,
) -> Result<SceneValue, c_int> {
    if args.text_count != counts.0
        || args.int_count != counts.1
        || args.float_count != counts.2
        || args.vector_count != counts.3
        || args.rotation_count != counts.4
        || args.list_count != counts.5
    {
        write_err(err, err_cap, "scene call argument count");
        return Err(SCENE_INTERNAL);
    }
    let decoded = match decode_scene_args(args) {
        Ok(decoded) => decoded,
        Err(text) => {
            write_err(err, err_cap, &text);
            return Err(SCENE_INTERNAL);
        }
    };
    // The session rides the call (Q510): the entry above read it from the
    // drive's installed context, and the frame answers the run-time calls
    // from the mark the session's identity keys.
    match bridge.call(SceneCall {
        func,
        owner,
        session,
        // The item the drive's context carries (the pin's `m_itemID`), read
        // once by the context entry and passed down; Q443's remote-data
        // bodies key their channels by it, and the animation handlers read
        // `None` as the pin's null item.
        item,
        args: decoded,
    }) {
        SceneAnswer::Value(value) if value.expect() == expect => Ok(value),
        SceneAnswer::Value(_) => {
            write_err(
                err,
                err_cap,
                "scene call answered a value the binding does not name",
            );
            Err(SCENE_INTERNAL)
        }
        // Q375's notecard answers: the value rides as its own kind does, and
        // the pause the pin's body runs inside the call — its `ScriptSleep`
        // and its `ShoutError` — goes to the thread's slot, which
        // [`ferroan_scene_call`] reads back into the result slot right after
        // the dispatch. A value the binding does not name is the refusal
        // below's, pause and all: nothing of it reaches the script.
        SceneAnswer::ValueDelayed {
            value,
            sleep_ms,
            shout,
        } if value.expect() == expect => {
            SCENE_PAUSE.with(|slot| {
                *slot.borrow_mut() = Some(ScenePause {
                    sleep_ms,
                    shout: shout.map(String::into_bytes),
                });
            });
            Ok(value)
        }
        SceneAnswer::ValueDelayed { .. } => {
            write_err(
                err,
                err_cap,
                "scene call answered a value the binding does not name",
            );
            Err(SCENE_INTERNAL)
        }
        SceneAnswer::Failed(text) => {
            write_err(err, err_cap, &text);
            Err(SCENE_THROW)
        }
    }
}

/// Decodes the argument block into the owned [`SceneArgs`] the bridge
/// carries. The counts were checked against the marker before this ran, and
/// the pointers and lengths are the shim's readers' own bounds — the text
/// slots the chunk cap, the key slots the key cap, the list slots the
/// charging — so a slot that contradicts them is the malformed shape a
/// charged walk cannot produce: this refuses it rather than read past it.
fn decode_scene_args(args: &FerroanSceneArgs) -> Result<SceneArgs, String> {
    let malformed = || "scene call argument slot is malformed".to_string();
    let text_count = usize::try_from(args.text_count).map_err(|_| malformed())?;
    let int_count = usize::try_from(args.int_count).map_err(|_| malformed())?;
    let float_count = usize::try_from(args.float_count).map_err(|_| malformed())?;
    let vector_count = usize::try_from(args.vector_count).map_err(|_| malformed())?;
    let rotation_count = usize::try_from(args.rotation_count).map_err(|_| malformed())?;
    let list_count = usize::try_from(args.list_count).map_err(|_| malformed())?;
    let mut texts = Vec::with_capacity(text_count);
    for i in 0..text_count {
        let ptr = args.text_ptr.get(i).copied().ok_or_else(malformed)?;
        let len = *args.text_len.get(i).ok_or_else(malformed)?;
        texts.push(scene_text_bytes(ptr, len)?);
    }
    let ints = args.ints.get(..int_count).ok_or_else(malformed)?.to_vec();
    let floats = args
        .floats
        .get(..float_count)
        .ok_or_else(malformed)?
        .to_vec();
    let vectors = args
        .vectors
        .get(..vector_count)
        .ok_or_else(malformed)?
        .to_vec();
    let rotations = args
        .rotations
        .get(..rotation_count)
        .ok_or_else(malformed)?
        .to_vec();
    let mut lists = Vec::with_capacity(list_count);
    for i in 0..list_count {
        let slots = *args.list_slots.get(i).ok_or_else(malformed)?;
        let tops = *args.list_tops.get(i).ok_or_else(malformed)?;
        let elements = match args.lists.get(i).copied() {
            Some(elements) => elements,
            None => return Err("scene list argument is malformed".to_string()),
        };
        lists.push(decode_list_slot(elements, slots, tops)?);
    }
    Ok(SceneArgs {
        texts,
        ints,
        floats,
        vectors,
        rotations,
        lists,
    })
}

/// One list argument's slot: the flat preorder the shim's walk built into
/// the owned tree the bridge — and, since Q432d, the pure bodies — carry.
/// The scene arm's slots and the pure arm's share it: both paths ride the
/// same walk under the same charging, so a slot that contradicts its counts
/// is the malformed shape a charged walk cannot produce here too, and this
/// refuses it rather than read past it. The refusal texts name the walk
/// ("scene list argument") because the walk is the scene's on both paths.
///
/// # Safety
///
/// `elements` names `slots` [`FerroanSceneElement`]s the shim's walk built
/// under the charging, and they outlive the call: the trampoline's arena
/// holds them until the invoke returns, and the call runs on the script
/// thread alone while it is in flight, so no other thread reads or frees
/// them during the read.
fn decode_list_slot(
    elements: *const FerroanSceneElement,
    slots: usize,
    tops: usize,
) -> Result<Vec<ListValue>, String> {
    if slots == 0 && tops == 0 {
        // An empty list: the shim's arena holds no element, and its
        // data pointer is null with the slots to say so.
        return Ok(Vec::new());
    }
    if elements.is_null() {
        // A null pointer with slots to show is the malformed shape a
        // charged walk cannot produce; the empty list above took the
        // null-without-slots case.
        return Err("scene list argument is malformed".to_string());
    }
    // SAFETY: as documented above — the pointer names `slots` elements the
    // walk built under the charging, and they outlive the call.
    let elements = unsafe { std::slice::from_raw_parts(elements, slots) };
    let raw = raw_elements(elements)?;
    crate::scene::decode_list(&raw, tops)
}

/// One text slot: the bytes the shim's reader produced, owned. A null
/// pointer with a zero length is the empty text; any other null is the
/// malformed shape a bounded reader cannot produce.
fn scene_text_bytes(ptr: *const u8, len: usize) -> Result<Vec<u8>, String> {
    if ptr.is_null() {
        if len == 0 {
            return Ok(Vec::new());
        }
        return Err("scene text argument is malformed".to_string());
    }
    // SAFETY: the caller guarantees the pointer names `len` bytes the shim
    // read off the Lua stack — bounded by its reader's own caps — and that
    // they outlive the call. The call runs on the script thread alone while
    // it is blocked in it, so no other thread reads or frees them.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec())
}

/// The C array into the flat view the codec walks. A kind outside the
/// engine's `LSLIType` numbers is the shape a charged walk cannot produce,
/// and a text or key element's bytes are the shim's, bounded by the
/// charging.
fn raw_elements(elements: &[FerroanSceneElement]) -> Result<Vec<RawElement<'_>>, String> {
    let mut out = Vec::with_capacity(elements.len());
    for element in elements {
        out.push(match element.kind {
            SCENE_KIND_NULL => RawElement::Null,
            SCENE_KIND_INTEGER => RawElement::Int(element.int_value),
            SCENE_KIND_FLOATINGPOINT => RawElement::Float(element.float_value),
            SCENE_KIND_STRING | SCENE_KIND_KEY => {
                let text: &[u8] = if element.text_ptr.is_null() {
                    if element.text_len != 0 {
                        return Err("scene list element is malformed".to_string());
                    }
                    &[]
                } else {
                    // SAFETY: the pointer names `text_len` bytes the shim's
                    // walk read off the Lua stack, bounded by the charging,
                    // and they outlive the call. The call runs on the script
                    // thread alone while it is blocked in it, so no other
                    // thread reads or frees them.
                    unsafe { std::slice::from_raw_parts(element.text_ptr, element.text_len) }
                };
                if element.kind == SCENE_KIND_STRING {
                    RawElement::Text(text)
                } else {
                    RawElement::Key(text)
                }
            }
            SCENE_KIND_VECTOR => RawElement::Vector([
                element.components[0],
                element.components[1],
                element.components[2],
            ]),
            SCENE_KIND_QUATERNION => RawElement::Rotation(element.components),
            SCENE_KIND_LIST => RawElement::List {
                child_count: element.child_count,
                child_span: element.child_span,
            },
            _ => {
                return Err(
                    "scene list element carries a kind the engine does not have".to_string(),
                )
            }
        });
    }
    Ok(out)
}

/// Writes the answer into the result slot: the scalar statuses inline, the
/// text and key statuses as a heap block and the list status as the block
/// [`crate::scene::encode_list`] built. The blocks are counted, as the pure
/// path's string blocks are: the shim frees every block it is handed, and
/// the count returns to its baseline after every call.
fn encode_scene_result(
    value: SceneValue,
    result: *mut FerroanSceneResult,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if result.is_null() {
        write_err(err, err_cap, "scene call without a result slot");
        return SCENE_INTERNAL;
    }
    match value {
        SceneValue::Void => SCENE_VOID,
        SceneValue::Int(integer) => {
            // SAFETY: the caller passes a writable result slot for an
            // integer-status return. The call runs on the script thread
            // alone, so no other thread reads or frees the slot while this
            // writes it.
            unsafe {
                (*result).integer = integer;
            }
            SCENE_INT
        }
        SceneValue::Float(number) => {
            // SAFETY: the caller passes a writable result slot for a
            // float-status return. The call runs on the script thread alone,
            // so no other thread reads or frees the slot while this writes
            // it.
            unsafe {
                (*result).number = number;
            }
            SCENE_FLOAT
        }
        SceneValue::Vector(vector) => {
            // SAFETY: the caller passes a writable result slot for a
            // vector-status return. The call runs on the script thread
            // alone, so no other thread reads or frees the slot while this
            // writes it.
            unsafe {
                (*result).vector = vector;
            }
            SCENE_VECTOR
        }
        SceneValue::Rotation(quaternion) => {
            // SAFETY: the caller passes a writable result slot for a
            // rotation-status return. The call runs on the script thread
            // alone, so no other thread reads or frees the slot while this
            // writes it.
            unsafe {
                (*result).quaternion = quaternion;
            }
            SCENE_ROTATION
        }
        SceneValue::Text(bytes) => write_scene_text(bytes, result, SCENE_TEXT),
        SceneValue::Key(bytes) => {
            // The key cap (docs/LIMITS.md, `script.scene-key-bytes`) bounds
            // the answer the same way the shim's key reader bounds an
            // argument: the pin's keys are UUID text, and a longer answer
            // is this side's bug, reported rather than pushed.
            let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            if len > crate::scene::SCENE_KEY_BYTES {
                refuse(
                    SCRIPT_SCENE_KEY_BYTES,
                    Kind::Hard,
                    crate::scene::SCENE_KEY_BYTES,
                    len,
                    "script.scene",
                );
                write_err(err, err_cap, "scene call answered a key past its byte cap");
                return SCENE_INTERNAL;
            }
            write_scene_text(bytes, result, SCENE_KEY)
        }
        SceneValue::List(items) => write_scene_list(items, result, err, err_cap),
    }
}

/// Fills the result slot with the pause the call's answer carried (Q375):
/// the sleep's milliseconds and, when the answer had one, the shout's heap
/// block — written the way [`write_scene_text`] writes a text answer's, and
/// freed by the shim with [`ferroan_scene_free_result`] after it spoke the
/// shout. The slot the thread's arm set is taken here, so a second read of
/// it finds nothing. The result slot is the one [`encode_scene_result`]
/// just wrote a value status into: it checked the null itself, and a null
/// slot answered [`SCENE_INTERNAL`], outside the range this runs for.
fn write_scene_pause(result: *mut FerroanSceneResult) {
    let Some(pause) = SCENE_PAUSE.with(|slot| slot.borrow_mut().take()) else {
        return;
    };
    let sleep_ms = i32::try_from(pause.sleep_ms).unwrap_or(i32::MAX);
    // SAFETY: the caller passes the writable result slot of the call that is
    // in flight, and the shim reads the slot and frees the shout block with
    // `ferroan_scene_free_result` on this same thread. The call runs on the
    // script thread alone, so no other thread reads or frees the slot while
    // this writes it.
    unsafe {
        (*result).sleep_ms = sleep_ms;
        if let Some(shout) = pause.shout {
            let mut block = std::mem::ManuallyDrop::new(shout);
            // The free rebuilds a Vec from the recorded pointer, so an empty
            // shout reserves a byte the way an empty text answer does; the
            // pin's shout texts are never empty, and the reservation keeps
            // the empty case from crossing a dangling pointer either way.
            if block.is_empty() {
                block.reserve(1);
            }
            (*result).shout_ptr = block.as_mut_ptr();
            (*result).shout_len = block.len();
            (*result).shout_cap = block.capacity();
            SCENE_BLOCKS_IN_FLIGHT.with(|count| count.set(count.get() + 1));
        }
    }
}

/// Writes a text or key answer as the heap block the shim frees with
/// [`ferroan_scene_free_result`] after its push copied the bytes.
fn write_scene_text(bytes: Vec<u8>, result: *mut FerroanSceneResult, status: c_int) -> c_int {
    let mut block = std::mem::ManuallyDrop::new(bytes);
    if block.is_empty() {
        // The empty answer still owns a real allocation: the shim hands the
        // block's pointer and length to the engine's push untouched, and
        // the free rebuilds a Vec from the recorded pointer, so an empty
        // Vec's dangling pointer must not cross either boundary. One
        // reserved byte is the whole difference; the length stays 0, and
        // the pin's empty-text answers (the send pre-check's refusal,
        // 15522) ride it.
        block.reserve(1);
    }
    // SAFETY: the caller passes a writable result slot for a text-status
    // return, and frees the block with `ferroan_scene_free_result` using
    // the pointer, length and capacity written here. The call runs on the
    // script thread alone, so no other thread reads or frees the slot while
    // this writes it.
    unsafe {
        (*result).text_ptr = block.as_mut_ptr();
        (*result).text_len = block.len();
        (*result).text_cap = block.capacity();
    }
    SCENE_BLOCKS_IN_FLIGHT.with(|count| count.set(count.get() + 1));
    status
}

/// Writes a list answer as the block [`crate::scene::encode_list`] built:
/// the flat preorder elements and the strings they point into, boxed the way
/// [`ferroan_json_2_list`] boxes its list. A list past the charging is
/// refused there, with the refusal reported, and answered with the
/// refusal's text.
fn write_scene_list(
    items: Vec<ListValue>,
    result: *mut FerroanSceneResult,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    let encoded = match crate::scene::encode_list(&items) {
        Ok(encoded) => encoded,
        Err(text) => {
            write_err(err, err_cap, &text);
            return SCENE_INTERNAL;
        }
    };
    // The strings one concatenation, then the elements pointing into it, as
    // the JSON list's does.
    let strings = std::mem::ManuallyDrop::new(encoded.strings);
    let base = strings.as_ptr();
    let mut elements: Vec<FerroanSceneElement> = Vec::with_capacity(encoded.elements.len());
    for element in &encoded.elements {
        let mut slot = FerroanSceneElement {
            kind: SCENE_KIND_NULL,
            int_value: 0,
            float_value: 0.0,
            components: [0.0; 4],
            text_ptr: ptr::null(),
            text_len: 0,
            child_count: 0,
            child_span: 0,
        };
        match element {
            EncodedElement::Null => {}
            EncodedElement::Int(value) => {
                slot.kind = SCENE_KIND_INTEGER;
                slot.int_value = *value;
            }
            EncodedElement::Float(value) => {
                slot.kind = SCENE_KIND_FLOATINGPOINT;
                slot.float_value = *value;
            }
            EncodedElement::Text { offset, len } => {
                slot.kind = SCENE_KIND_STRING;
                // The pointer names `len` bytes of the strings block
                // below, which outlives the element block's life; an empty
                // element never dereferences it, as the JSON list's does.
                slot.text_ptr = base.wrapping_add(*offset);
                slot.text_len = *len;
            }
            EncodedElement::Key { offset, len } => {
                slot.kind = SCENE_KIND_KEY;
                slot.text_ptr = base.wrapping_add(*offset);
                slot.text_len = *len;
            }
            EncodedElement::Vector(components) => {
                slot.kind = SCENE_KIND_VECTOR;
                slot.components[..3].copy_from_slice(components);
            }
            EncodedElement::Rotation(components) => {
                slot.kind = SCENE_KIND_QUATERNION;
                slot.components = *components;
            }
            EncodedElement::List {
                child_count,
                child_span,
            } => {
                slot.kind = SCENE_KIND_LIST;
                slot.child_count = *child_count;
                slot.child_span = *child_span;
            }
        }
        elements.push(slot);
    }
    let top_count = encoded.top_count;
    let elements = std::mem::ManuallyDrop::new(elements);
    let list = FerroanSceneList {
        elements: elements.as_ptr(),
        element_count: elements.len(),
        element_cap: elements.capacity(),
        strings: base,
        strings_len: strings.len(),
        strings_cap: strings.capacity(),
        top_count,
    };
    // SAFETY: the caller receives the one block and frees it with
    // `ferroan_scene_free_result` using the counts and capacities this
    // writes. The call runs on the script thread alone, so no other thread
    // reads or frees the slot while this writes it.
    unsafe {
        (*result).list = Box::into_raw(Box::new(list));
    }
    SCENE_BLOCKS_IN_FLIGHT.with(|count| count.set(count.get() + 1));
    SCENE_LIST
}

/// Frees the blocks [`ferroan_scene_call`] wrote: a text block for a text or
/// key answer, the boxed list for a list answer. The shim calls it after its
/// push copied the bytes, on the push's success and on the VM's refusal of
/// the push both. A null slot frees nothing.
///
/// # Safety
///
/// `result` is exactly the slot the last [`ferroan_scene_call`] wrote, its
/// blocks are freed at most once, and the shim finished reading them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_scene_free_result(result: *mut FerroanSceneResult) {
    if result.is_null() {
        return;
    }
    // SAFETY: the caller guarantees the slot came from one
    // `ferroan_scene_call` return, that no other call frees its blocks and
    // that the shim finished reading them. The vectors and the boxed list
    // are the ones this module pushed; their pointers are plain data with no
    // drop glue. The free runs on the script thread that made the call, so
    // no other thread reads or frees the slot during it.
    unsafe {
        let slot = &mut *result;
        if !slot.text_ptr.is_null() {
            drop(Vec::from_raw_parts(
                slot.text_ptr,
                slot.text_len,
                slot.text_cap,
            ));
            slot.text_ptr = ptr::null_mut();
            slot.text_len = 0;
            slot.text_cap = 0;
            SCENE_BLOCKS_IN_FLIGHT.with(|count| count.set(count.get() - 1));
        }
        if !slot.shout_ptr.is_null() {
            drop(Vec::from_raw_parts(
                slot.shout_ptr,
                slot.shout_len,
                slot.shout_cap,
            ));
            slot.shout_ptr = ptr::null_mut();
            slot.shout_len = 0;
            slot.shout_cap = 0;
            SCENE_BLOCKS_IN_FLIGHT.with(|count| count.set(count.get() - 1));
        }
        if !slot.list.is_null() {
            let list = Box::from_raw(slot.list);
            drop(Vec::from_raw_parts(
                list.elements as *mut FerroanSceneElement,
                list.element_count,
                list.element_cap,
            ));
            drop(Vec::from_raw_parts(
                list.strings as *mut u8,
                list.strings_len,
                list.strings_cap,
            ));
            slot.list = ptr::null_mut();
            SCENE_BLOCKS_IN_FLIGHT.with(|count| count.set(count.get() - 1));
        }
    }
}

/// The scene list charging the shim's walk runs before it copies
/// ([`crate::scene::charge_ok`]): 1 when the charges are inside the budget,
/// 0 for a refusal the function reported on the id that tripped.
///
/// # Safety
///
/// `entries` and `text` are the shim's running charges and `depth` the
/// nesting it is entering; none is kept past the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_scene_charge(entries: u64, text: u64, depth: u64) -> c_int {
    i32::from(crate::scene::charge_ok(entries, text, depth))
}

/// Reports a key argument or key answer past
/// [`crate::scene::SCENE_KEY_BYTES`] (docs/LIMITS.md,
/// `script.scene-key-bytes`): the shim's key reader's refusal, reported
/// where it fires, as the JSON marshalling reports its own.
///
/// # Safety
///
/// `observed` is the length that crossed the cap; it is not kept past the
/// call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_scene_key_refuse(observed: u64) {
    refuse(
        SCRIPT_SCENE_KEY_BYTES,
        Kind::Hard,
        crate::scene::SCENE_KEY_BYTES,
        observed,
        "script.scene",
    );
}

#[repr(C)]
struct FerroanQuanta {
    _private: [u8; 0],
}

#[repr(C)]
struct FerroanRegion {
    _private: [u8; 0],
}

// ---------------------------------------------------------------------------
// The JSON functions of P4.F2.6 (Q360) and P4.F2.7 (Q361). The logic is Rust,
// in the `json` module; the shim in executor.cpp marshals the Lua values and
// calls the entries below. The ids, the kind and tag codes and the status
// codes match the `FERROAN_JSON_*` constants in that file, and the structs
// mirror the C structs there field for field.
//
// The getters stop a script on text the runtime cannot transcode; the setters
// never throw — the pin's bare catch (LSLSystemAPI.cs 17904, 18166) answers
// the same text with `JSON_INVALID` — and they bound every text argument at
// [`crate::json::JSON_BUDGET`] before the boundary copies it, the same budget
// the document parse uses (docs/LIMITS.md, `script.json-bytes`).
//
// The entries below also charge the specifier and value lists themselves:
// every element is charged its block and the text it carries against the same
// budget ([`crate::json::JSON_ENTRY_BYTES`], [`json_entries_charge`]), and a
// list past it is refused before the boundary copies it — a getter stops the
// script, the setters answer `JSON_INVALID`. The shim's marshalling runs the
// same arithmetic through [`ferroan_json_entries_ok`] before it resizes, so
// the refusal leaves its readout at the layer that would allocate too.
// ---------------------------------------------------------------------------

/// The function ids, matching `FERROAN_JSON_GET_*` in executor.cpp.
const JSON_GET_VALUE: c_int = 0;
const JSON_GET_VALUE_TYPE: c_int = 1;

/// The specifier kinds the shim reports, matching `FERROAN_JSON_SPEC_*`.
/// Kind 2 (`FERROAN_JSON_SPEC_OTHER`, every element the shim cannot name — a
/// list, a null, an error) is the `_` arm of both mappings, so no Rust
/// constant names it.
const JSON_SPEC_INT: c_int = 0;
const JSON_SPEC_STR: c_int = 1;
const JSON_SPEC_FLOAT: c_int = 3;
const JSON_SPEC_VECTOR: c_int = 4;
const JSON_SPEC_QUATERNION: c_int = 5;

/// The statuses the entries below return, matching `FERROAN_JSON_OK_*`.
const JSON_OK_STR: c_int = 0;
const JSON_OK_LIST: c_int = 1;
const JSON_THROW: c_int = 2;
const JSON_INTERNAL: c_int = 3;

/// The element tags, matching `FERROAN_JSON_ELEMENT_*`.
const JSON_ELEMENT_INT: c_int = 0;
const JSON_ELEMENT_FLOAT: c_int = 1;
const JSON_ELEMENT_STR: c_int = 2;

/// One specifier element, mirroring `FerroanJsonSpecifier` in executor.cpp.
/// `int_value` carries a `JSON_SPEC_INT` element, `float_bits` the f32 bits
/// of a `JSON_SPEC_FLOAT` element, `components` a `JSON_SPEC_VECTOR`
/// element's three components or a `JSON_SPEC_QUATERNION` element's four, and
/// a `JSON_SPEC_STR` element's `str_ptr` and `str_len` name the bytes the shim
/// read off the Lua stack or the engine's cast rendered for a key; they are
/// valid for the call.
#[repr(C)]
pub struct FerroanJsonSpecifier {
    pub kind: c_int,
    pub int_value: c_int,
    pub float_bits: u32,
    pub components: [f32; 4],
    pub str_ptr: *const u8,
    pub str_len: usize,
}

/// One element of the list [`ferroan_json_2_list`] returns, mirroring
/// `FerroanJsonElement` in executor.cpp. A string element's bytes live in the
/// block [`FerroanJsonList`] carries.
#[repr(C)]
pub struct FerroanJsonElement {
    pub tag: c_int,
    pub int_value: c_int,
    pub float_bits: u32,
    pub str_ptr: *const u8,
    pub str_len: usize,
}

/// The list block [`ferroan_json_2_list`] returns, mirroring `FerroanJsonList`
/// in executor.cpp. The shim reads the elements, pushes them, and frees the
/// whole block with [`ferroan_json_list_free`].
#[repr(C)]
pub struct FerroanJsonList {
    pub elements: *const FerroanJsonElement,
    pub element_count: usize,
    pub element_cap: usize,
    pub strings: *const u8,
    pub strings_len: usize,
    pub strings_cap: usize,
}

/// The value kinds an `llList2Json` element carries, matching
/// `FERROAN_JSON_LIST_*` in executor.cpp.
const JSON_LIST_INT: c_int = 0;
const JSON_LIST_FLOAT: c_int = 1;
const JSON_LIST_STR: c_int = 2;
const JSON_LIST_RENDERED: c_int = 3;
const JSON_LIST_VECTOR: c_int = 4;
const JSON_LIST_QUATERNION: c_int = 5;
const JSON_LIST_NULL: c_int = 6;

/// One `llList2Json` value element, mirroring `FerroanJsonListValue` in
/// executor.cpp. `int_value` carries a `JSON_LIST_INT` element,
/// `float_value` a `JSON_LIST_FLOAT` element, `components` a
/// `JSON_LIST_VECTOR` element (its first three) or a
/// `JSON_LIST_QUATERNION` element (all four), and a `JSON_LIST_STR` or
/// `JSON_LIST_RENDERED` element's `str_ptr` and `str_len` name the bytes the
/// shim read off the Lua stack or the engine's cast rendered for a key, a
/// list or an error; they are valid for the call.
#[repr(C)]
pub struct FerroanJsonListValue {
    pub tag: c_int,
    pub int_value: c_int,
    pub float_value: f32,
    pub components: [f32; 4],
    pub str_ptr: *const u8,
    pub str_len: usize,
}

fn write_json_err(err: *mut c_char, err_cap: usize, msg: &str) {
    if err.is_null() || err_cap == 0 {
        return;
    }
    // The copy stops at a character boundary, by `err_cut`, for the same reason
    // `write_err` does. This boundary's four non-literal call sites are neither
    // script text nor variable in length: two render a `TranscodeError`, a unit
    // struct with one fixed message, and two render a `JsonThrow`, whose two
    // forms differ only in a four-digit hex field. The widest is 82 bytes
    // against this buffer's 511 text bytes, so the cut is unreachable here and
    // no limit id is owed for it. A test below measures the four renderings
    // against the buffer's cap, and the match inside it has no wildcard arm, so
    // a new variant fails the build there until an arm names it; what no test
    // can do is invent an instance, since Rust does not enumerate variants at
    // runtime, and the readout that would cover a future variable-length
    // message is a limit id owed only if this cut ever becomes reachable.
    // SAFETY: the caller passes a writable `err` of `err_cap` bytes, as the
    // declaration in executor.cpp states.
    unsafe {
        let n = err_cut(msg, err_cap);
        std::ptr::copy_nonoverlapping(msg.as_ptr() as *const c_char, err, n);
        *err.add(n) = 0;
    }
}

/// The bytes a call was handed as one slice. A null pointer with a zero
/// length is the empty text; any other null is refused by the caller's check.
fn json_bytes<'a>(json: *const u8, json_len: usize) -> &'a [u8] {
    if json.is_null() {
        &[]
    } else {
        // SAFETY: the caller guarantees the pointer names `json_len` bytes
        // the shim read off the Lua stack, valid for the call.
        unsafe { std::slice::from_raw_parts(json, json_len) }
    }
}

/// One getter call: [`JSON_GET_VALUE`] or [`JSON_GET_VALUE_TYPE`], running
/// [`crate::json::json_get_value`] or [`crate::json::json_value_type`]. The
/// result string is a heap block the shim frees with [`ferroan_json_free_string`]
/// after its push copied the bytes. A throw carries the runtime's message in
/// `err`; the shim raises it and the script stops.
///
/// # Safety
///
/// `json` names `json_len` bytes the shim read off the Lua stack, and a null
/// pointer is only allowed with a zero length. `specs` names `spec_count`
/// specifier blocks the shim built for the call, each filled per the struct's
/// contract; a `JSON_SPEC_STR` block's bytes are valid for the call. `out`,
/// `out_len` and `out_cap` are writable, and `err` names `err_cap` writable
/// bytes. None of the pointers are kept past the call except the block
/// written to `out`, which the shim frees exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_get(
    func: c_int,
    json: *const u8,
    json_len: usize,
    specs: *const FerroanJsonSpecifier,
    spec_count: c_int,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if func != JSON_GET_VALUE && func != JSON_GET_VALUE_TYPE {
        write_json_err(err, err_cap, "json call without a function id");
        return JSON_INTERNAL;
    }
    if out.is_null() || out_len.is_null() || out_cap.is_null() {
        write_json_err(err, err_cap, "json call without a result slot");
        return JSON_INTERNAL;
    }
    if spec_count < 0 {
        write_json_err(err, err_cap, "json call with a negative specifier count");
        return JSON_INTERNAL;
    }
    let count = usize::try_from(spec_count).unwrap_or(usize::MAX);
    if specs.is_null() && count != 0 {
        write_json_err(err, err_cap, "json call without specifier blocks");
        return JSON_INTERNAL;
    }
    // The entries charge bounds the list before the boundary copies it
    // (docs/LIMITS.md, `script.json-bytes`): every element is charged its
    // block and the text it carries, and a list past the budget stops the
    // script with the refusal's text, as a document past the budget fails
    // its parse.
    let entries = u64::try_from(count).unwrap_or(u64::MAX);
    let mut text_charge: u64 = 0;
    if json_entries_charge(entries, text_charge).is_none() {
        write_json_err(err, err_cap, "the specifier list is past the budget");
        return JSON_THROW;
    }
    let json = json_bytes(json, json_len);
    // The document is bounded before the transcode copies it, as the
    // setter's is: the copy repairs the engine's surrogate bytes and
    // allocates the whole document, and a refusal here answers the same
    // JSON_INVALID the parse-level bound answers, with the readout ahead
    // of the copy (docs/LIMITS.md, `script.json-bytes`).
    if json_bound_len(json).is_none() {
        return write_json_invalid(out, out_len, out_cap);
    }
    // FIX 4: the boundary decodes the raw UTF-16 the engine's string
    // conversions can hold before the getters see the text. An unpaired unit
    // stops the script with the runtime's exact message.
    let text = match crate::json::transcode(json) {
        Ok(text) => text,
        Err(error) => {
            write_json_err(err, err_cap, &error.to_string());
            return JSON_THROW;
        }
    };
    // The specifier keys are transcoded the same way. A key that will not
    // transcode matches nothing — the pin compares a raw key's units and a
    // malformed member name never equals it — so it becomes `Other`. (The one
    // corner this refuses is a raw key equal to a raw member name, which
    // Phlox reaches only through `llChar`, which this host does not have.)
    let mut keys: Vec<Option<String>> = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: `specs` names `spec_count` blocks and `index` is below it.
        let spec = unsafe { &*specs.add(index) };
        if spec.kind == JSON_SPEC_STR {
            let bytes = json_bytes(spec.str_ptr, spec.str_len);
            text_charge =
                text_charge.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            if json_entries_charge(entries, text_charge).is_none() {
                write_json_err(err, err_cap, "the specifier list is past the budget");
                return JSON_THROW;
            }
            keys.push(
                crate::json::transcode(bytes)
                    .ok()
                    .map(|text| text.into_owned()),
            );
        } else {
            keys.push(None);
        }
    }
    let mut specifiers: Vec<crate::json::Specifier<'_>> = Vec::with_capacity(count);
    for (index, key) in keys.iter().enumerate() {
        // SAFETY: the same `spec_count` blocks, read again.
        let spec = unsafe { &*specs.add(index) };
        match spec.kind {
            JSON_SPEC_INT => specifiers.push(crate::json::Specifier::Index(spec.int_value)),
            JSON_SPEC_STR => match key {
                Some(key) => specifiers.push(crate::json::Specifier::Key(key)),
                None => specifiers.push(crate::json::Specifier::Other),
            },
            // A float, a vector, a rotation, and every element the shim
            // cannot name — a list, a null, an error: the pin's `seg is int`
            // and `seg is string` arms both miss, and the find fails
            // (17808-17818). A key never lands here: the pin's lists hold
            // keys as strings (16127-16129), so the shim renders the key's
            // cast text as `JSON_SPEC_STR` above, and the pin's string arm
            // reads it as that text. The setter reads a float's, a vector's
            // and a rotation's own kind; the getter keeps Q360's `Other`.
            _ => specifiers.push(crate::json::Specifier::Other),
        }
    }
    let outcome = if func == JSON_GET_VALUE {
        crate::json::json_get_value(&text, &specifiers)
    } else {
        crate::json::json_value_type(&text, &specifiers)
    };
    match outcome {
        Ok(value) => {
            let mut block = std::mem::ManuallyDrop::new(value.into_bytes());
            // SAFETY: the caller passes writable `out`, `out_len` and
            // `out_cap` for a string-status return, and frees the block with
            // `ferroan_json_free_string` using the length and capacity this
            // writes.
            unsafe {
                *out = block.as_mut_ptr();
                *out_len = block.len();
                *out_cap = block.capacity();
            }
            JSON_OK_STR
        }
        Err(throw) => {
            write_json_err(err, err_cap, &throw.to_string());
            JSON_THROW
        }
    }
}

/// `llJson2List`: running [`crate::json::json_2_list`]. The elements are a
/// heap block the shim reads, pushes and frees with [`ferroan_json_list_free`].
/// A throw carries the runtime's message in `err`.
///
/// # Safety
///
/// `json` names `json_len` bytes the shim read off the Lua stack, and a null
/// pointer is only allowed with a zero length. `out` is writable, and `err`
/// names `err_cap` writable bytes. The block written to `out` is kept until
/// the shim frees it exactly once with [`ferroan_json_list_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_2_list(
    json: *const u8,
    json_len: usize,
    out: *mut *mut FerroanJsonList,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if out.is_null() {
        write_json_err(err, err_cap, "json call without a result slot");
        return JSON_INTERNAL;
    }
    let json = json_bytes(json, json_len);
    // The document is bounded at the parse, not before this copy, and
    // deliberately: `llJson2List`'s answer for a document past the budget
    // is a one-item list of the source (docs/LIMITS.md,
    // `script.json-bytes`), so the source crosses the boundary as the
    // contract's answer whatever bound fires, and a refusal here would
    // answer differently. A bound ahead of this copy would not bound the
    // allocation either, because the answer *is* the document: this entry
    // copies it into the element's string and into the strings block below
    // and the shim copies it into the Lua string, while `transcode`
    // allocates nothing for a valid-UTF-8 document, which passes through
    // borrowed. The parse bound reports the crossing before any element is
    // built.
    let text = match crate::json::transcode(json) {
        Ok(text) => text,
        Err(error) => {
            write_json_err(err, err_cap, &error.to_string());
            return JSON_THROW;
        }
    };
    let elements = match crate::json::json_2_list(&text) {
        Ok(elements) => elements,
        Err(throw) => {
            write_json_err(err, err_cap, &throw.to_string());
            return JSON_THROW;
        }
    };
    // The strings one concatenation, then the elements pointing into it.
    let mut strings: Vec<u8> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(elements.len());
    for element in &elements {
        match element {
            crate::json::Element::Str(text) => {
                spans.push((strings.len(), text.len()));
                strings.extend_from_slice(text.as_bytes());
            }
            _ => spans.push((0, 0)),
        }
    }
    let base = strings.as_ptr();
    let mut block: Vec<FerroanJsonElement> = Vec::with_capacity(elements.len());
    for (element, (offset, len)) in elements.iter().zip(spans) {
        block.push(match element {
            crate::json::Element::Int(value) => FerroanJsonElement {
                tag: JSON_ELEMENT_INT,
                int_value: *value,
                float_bits: 0,
                str_ptr: ptr::null(),
                str_len: 0,
            },
            crate::json::Element::Float(value) => FerroanJsonElement {
                tag: JSON_ELEMENT_FLOAT,
                int_value: 0,
                float_bits: value.to_bits(),
                str_ptr: ptr::null(),
                str_len: 0,
            },
            crate::json::Element::Str(_) => FerroanJsonElement {
                tag: JSON_ELEMENT_STR,
                int_value: 0,
                float_bits: 0,
                // The pointer names `offset` bytes of the strings block
                // below, which outlives the element block's life. The shim
                // reads the bytes before it frees the block, and an empty
                // element never dereferences the pointer (its length is
                // zero, and the shim pushes `""` for it).
                str_ptr: base.wrapping_add(offset),
                str_len: len,
            },
        });
    }
    let strings = std::mem::ManuallyDrop::new(strings);
    let block = std::mem::ManuallyDrop::new(block);
    let list = FerroanJsonList {
        elements: block.as_ptr(),
        element_count: block.len(),
        element_cap: block.capacity(),
        strings: strings.as_ptr(),
        strings_len: strings.len(),
        strings_cap: strings.capacity(),
    };
    // SAFETY: the caller receives the one block and frees it with
    // `ferroan_json_list_free` using the counts and capacities this writes.
    unsafe { *out = Box::into_raw(Box::new(list)) };
    JSON_OK_LIST
}

/// Frees a string block [`ferroan_json_get`] wrote. The shim calls it with
/// the pointer, length and capacity the call returned.
///
/// # Safety
///
/// `ptr`, `len` and `cap` are exactly the values the last [`ferroan_json_get`]
/// wrote for a string-status return, and `ptr` is freed at most once. A null
/// pointer does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_free_string(ptr: *mut u8, len: usize, cap: usize) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: the caller guarantees the pointer, length and capacity came
    // from one `Vec<u8>` this module pushed, and that no other call frees it.
    unsafe {
        drop(Vec::from_raw_parts(ptr, len, cap));
    }
}

/// Frees the block [`ferroan_json_2_list`] wrote.
///
/// # Safety
///
/// `list` is exactly the pointer the last call wrote, and it is freed at most
/// once. A null pointer does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_list_free(list: *mut FerroanJsonList) {
    if list.is_null() {
        return;
    }
    // SAFETY: the caller guarantees the pointer, the counts and the capacities
    // came from one `ferroan_json_2_list` return, that the shim finished
    // reading the elements, and that no other call frees the block. The
    // element and string vectors are the ones this module pushed; their
    // pointers are plain data with no drop glue.
    unsafe {
        let list = *Box::from_raw(list);
        drop(Vec::from_raw_parts(
            list.elements as *mut FerroanJsonElement,
            list.element_count,
            list.element_cap,
        ));
        drop(Vec::from_raw_parts(
            list.strings as *mut u8,
            list.strings_len,
            list.strings_cap,
        ));
    }
}

// ── The list sort boundary (P4.F2.4, Q357) ──────────────────────────────────
//
// `llListSort`, `llSortListStrided` and `llListSortStrided` are Rust in
// `crate::functions::list_sort` and the shim's declarations and trampolines are the
// D123 boundary that marshals the Lua values, the same split the JSON functions
// of P4.F2.6 and P4.F2.7 use. The bodies follow Phlox's LSLSystemAPI.cs at the
// OpenSim-Tranquillity pin in REFERENCES.md
// (7dbaf74dd6d4c520d31875b7e37a31fade29323a): llListSort at 16159-16188,
// llSortListStrided at 16323-16362 and the llListSortStrided forward at
// 21554-21555. The C# sources are not copied.
//
// A list crosses as the flat block below, read the way the engine's own list
// functions read one (lll.cpp): `lua_objlen` is the public form of the
// `luaH_getn` that `GetListLength` uses, and `lua_rawgeti` moves array elements
// without touching the rest of the table. `luaSL_lsl_type` names the element
// kind: an integer is read with `lua_tointegerx`, a string with `lua_tolstring`,
// a float with `lua_tonumberx` narrowed to f32, a vector with `luaL_checkvector`
// and a rotation with `luaSL_checkquaternion`.
//
// A kind the pin's lists cannot hold — a null, a nested list, an error element —
// is `FERROAN_LIST_OTHER`, and the shim raises a Lua error for it rather than
// handing the call a value the port cannot compare. Phlox would compare the
// element's own `ToString()`: both comparators read `a[0]?.ToString() ??
// string.Empty` (LSLSystemAPI.cs 16175-16176) and `va?.ToString() ?? ""`
// (16355), so a null answers the empty string and anything else answers its own
// type's override. That is not `GetLSLStringItem` (LSLList.cs 437-464), the cast
// reader the `llList2*` family uses; the two part company on a float, which the
// cast writes at six fractional digits and `ToString` writes shortest-round-trip.
// No LSL script can build such an element, so the recording carries none and the
// divergence is recorded in docs/found/Q357.md rather than reproduced.
//
// The bound is the port's own: `script.sort-items` is charged inside the Rust
// call before the chunk index vector or the result is allocated, and the shim
// hands over exactly the elements it read, so the length it names describes the
// block it names.

/// The element kinds a list carries across the boundary, matching
/// `FERROAN_LIST_*` in executor.cpp. The shim's `FERROAN_LIST_OTHER` (5) is the
/// kind a list element the pin cannot hold carries, and the shim refuses the
/// call before it sends one, so no entry below reads it.
const LIST_INT: c_int = 0;
const LIST_FLOAT: c_int = 1;
const LIST_STR: c_int = 2;
const LIST_VECTOR: c_int = 3;
const LIST_ROTATION: c_int = 4;

/// The statuses the sort entries return, matching `FERROAN_LIST_SORT_*` in
/// executor.cpp.
const LIST_SORT_OK: c_int = 0;
const LIST_SORT_THROW: c_int = 1;
const LIST_SORT_INTERNAL: c_int = 2;

/// One element of an LSL list, mirroring `FerroanListElement` in executor.cpp.
/// `int_value` carries a [`LIST_INT`] element, `float_value` a [`LIST_FLOAT`]
/// one, `components` a [`LIST_VECTOR`] element (its first three) or a
/// [`LIST_ROTATION`] element (all four), and a [`LIST_STR`] element's `str_ptr`
/// and `str_len` name the bytes the shim read off the Lua stack; they are valid
/// for the call.
#[repr(C)]
pub struct FerroanListElement {
    pub tag: c_int,
    pub int_value: c_int,
    pub float_value: f32,
    pub components: [f32; 4],
    pub str_ptr: *const u8,
    pub str_len: usize,
}

/// The list block a sort entry returns, mirroring `FerroanListBlock` in
/// executor.cpp. The shim reads the elements, pushes them and frees the whole
/// block with [`ferroan_list_block_free`].
#[repr(C)]
pub struct FerroanListBlock {
    pub elements: *const FerroanListElement,
    pub element_count: usize,
    pub element_cap: usize,
    pub strings: *const u8,
    pub strings_len: usize,
    pub strings_cap: usize,
}

/// One element as [`crate::functions::LslValue`], or `None` for a kind the
/// pin's lists cannot hold.
fn list_value_of(element: &FerroanListElement) -> Option<crate::functions::LslValue> {
    use crate::functions::LslValue;
    match element.tag {
        LIST_INT => Some(LslValue::Int(element.int_value)),
        LIST_FLOAT => Some(LslValue::Float(element.float_value)),
        LIST_STR => Some(LslValue::Str(list_text(element))),
        LIST_VECTOR => Some(LslValue::Vector([
            element.components[0],
            element.components[1],
            element.components[2],
        ])),
        LIST_ROTATION => Some(LslValue::Rotation(element.components)),
        // Tag 5, `FERROAN_LIST_OTHER` in executor.cpp: a kind the pin's lists
        // cannot hold — a null, a nested list, an error element. The shim
        // refuses the call before it hands one over, and this is the backstop
        // for a caller that did not. It has no Rust constant because nothing on
        // this side ever writes one.
        _ => None,
    }
}

/// The bytes of a [`LIST_STR`] element as text. A string the script built from
/// raw UTF-16 arrives as the invalid UTF-8 those code units encode to, and
/// `String::from_utf8_lossy` decodes it back the way the runtime's transcode
/// does, which is what [`crate::json::transcode`] does for the JSON boundary.
fn list_text(element: &FerroanListElement) -> String {
    if element.str_ptr.is_null() || element.str_len == 0 {
        return String::new();
    }
    // SAFETY: the shim's contract names `str_len` bytes at `str_ptr`, valid for
    // the call, and a null pointer never carries a length.
    let bytes = unsafe { std::slice::from_raw_parts(element.str_ptr, element.str_len) };
    String::from_utf8_lossy(bytes).into_owned()
}

/// Read the block the shim handed over into the values the port sorts.
///
/// Returns `None` when an element carries a kind the pin's lists cannot hold,
/// so the caller can name it in the refusal instead of comparing it.
fn list_values_of(
    src: *const FerroanListElement,
    src_len: usize,
) -> Option<Vec<crate::functions::LslValue>> {
    if src.is_null() {
        return Some(Vec::new());
    }
    // SAFETY: the caller guarantees the pointer names `src_len` elements the
    // shim built for this call, valid for the call, and a null pointer is only
    // allowed with a zero length.
    let elements: &[FerroanListElement] = unsafe { std::slice::from_raw_parts(src, src_len) };
    let mut values = Vec::with_capacity(elements.len());
    for element in elements {
        values.push(list_value_of(element)?);
    }
    Some(values)
}

/// Write the sorted values back as the heap block the shim frees with
/// [`ferroan_list_block_free`]: the strings one concatenation, then the elements
/// pointing into it, exactly as [`ferroan_json_2_list`] writes its list.
fn write_list_block(
    values: Vec<crate::functions::LslValue>,
    out: *mut *mut FerroanListBlock,
) -> c_int {
    use crate::functions::LslValue;
    let mut strings: Vec<u8> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(values.len());
    for value in &values {
        match value {
            LslValue::Str(text) => {
                spans.push((strings.len(), text.len()));
                strings.extend_from_slice(text.as_bytes());
            }
            _ => spans.push((0, 0)),
        }
    }
    let base = strings.as_ptr();
    let mut block: Vec<FerroanListElement> = Vec::with_capacity(values.len());
    for (value, (offset, len)) in values.iter().zip(spans) {
        block.push(match value {
            LslValue::Int(int) => FerroanListElement {
                tag: LIST_INT,
                int_value: *int,
                float_value: 0.0,
                components: [0.0; 4],
                str_ptr: ptr::null(),
                str_len: 0,
            },
            LslValue::Float(float) => FerroanListElement {
                tag: LIST_FLOAT,
                int_value: 0,
                float_value: *float,
                components: [0.0; 4],
                str_ptr: ptr::null(),
                str_len: 0,
            },
            LslValue::Str(_) => FerroanListElement {
                tag: LIST_STR,
                int_value: 0,
                float_value: 0.0,
                components: [0.0; 4],
                // The pointer names `offset` bytes of the strings block below,
                // which outlives the element block's life. The shim reads the
                // bytes before it frees the block, and an empty element never
                // dereferences the pointer.
                str_ptr: base.wrapping_add(offset),
                str_len: len,
            },
            LslValue::Vector(vector) => FerroanListElement {
                tag: LIST_VECTOR,
                int_value: 0,
                float_value: 0.0,
                components: [vector[0], vector[1], vector[2], 0.0],
                str_ptr: ptr::null(),
                str_len: 0,
            },
            LslValue::Rotation(quaternion) => FerroanListElement {
                tag: LIST_ROTATION,
                int_value: 0,
                float_value: 0.0,
                components: *quaternion,
                str_ptr: ptr::null(),
                str_len: 0,
            },
        });
    }
    let strings = std::mem::ManuallyDrop::new(strings);
    let block = std::mem::ManuallyDrop::new(block);
    let list = FerroanListBlock {
        elements: block.as_ptr(),
        element_count: block.len(),
        element_cap: block.capacity(),
        strings: strings.as_ptr(),
        strings_len: strings.len(),
        strings_cap: strings.capacity(),
    };
    // SAFETY: the caller receives the one block and frees it with
    // `ferroan_list_block_free` using the counts and capacities this writes.
    unsafe { *out = Box::into_raw(Box::new(list)) };
    LIST_SORT_OK
}

/// Whether a list's entry count is inside the port's bound, reporting the
/// refusal through `script.sort-items` when it is not.
///
/// The shim charges the length a Lua table reports before it resizes the block
/// it builds, so an over-budget list never reaches [`ferroan_list_sort`] and the
/// crossing is reported once, here. The same count the port charges inside the
/// two sorts is the backstop for a Rust caller that did not come through the
/// shim.
///
/// The answer is a `c_int` and not a `bool`, which is what
/// [`ferroan_json_entries_ok`] does for the same reason and what every other
/// entry in this boundary does: the shim declares the symbol `int32_t` and tests
/// it with `!`, and a Rust `bool` returned across `extern "C"` carries no
/// guarantee about the upper bits of EAX. Measured on this host's rustc with an
/// opaque call in the body, the `bool` form emits `setae %al` and nothing that
/// zeroes EAX first, so the upper three bytes are whatever the call left, while
/// the `c_int` form emits `xorl %eax, %eax` before the same `setae`. Read as
/// `int32_t`, a `bool` answer is therefore non-zero either way and `!` is false
/// either way: the gate would never refuse and the shim would resize past the
/// bound. The port's own `charge_items` still refuses the call, so the outcome
/// would be a refusal after the allocation rather than before it.
#[unsafe(no_mangle)]
pub extern "C" fn ferroan_list_items_ok(entries: u64) -> c_int {
    i32::from(crate::functions::sort_items_ok(entries))
}

/// `llListSort` (`LSLSystemAPI.cs` 16159-16188) through the boundary.
///
/// # Safety
///
/// `src` names `src_len` [`FerroanListElement`] blocks the shim built for this
/// call from the Lua table, each filled per the struct's contract, and a
/// `LIST_STR` block's bytes are valid for the call. A null pointer is only
/// allowed with a zero length. `out` is writable and `err` names `err_cap`
/// writable bytes. The block written to `out` is kept until the shim frees it
/// exactly once with [`ferroan_list_block_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_sort(
    src: *const FerroanListElement,
    src_len: usize,
    stride: c_int,
    ascending: c_int,
    out: *mut *mut FerroanListBlock,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if out.is_null() {
        write_json_err(err, err_cap, "sort call without a result slot");
        return LIST_SORT_INTERNAL;
    }
    let Some(values) = list_values_of(src, src_len) else {
        write_json_err(
            err,
            err_cap,
            "llListSort: the list holds an element the pin's lists cannot carry",
        );
        return LIST_SORT_THROW;
    };
    match crate::functions::ll_list_sort(&values, stride, ascending) {
        Ok(sorted) => write_list_block(sorted, out),
        Err(error) => {
            write_json_err(err, err_cap, &error.to_string());
            LIST_SORT_THROW
        }
    }
}

/// `llSortListStrided` (`LSLSystemAPI.cs` 16323-16362) through the boundary.
///
/// # Safety
///
/// As [`ferroan_list_sort`], with `stride_index` the fourth argument of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_sort_strided(
    src: *const FerroanListElement,
    src_len: usize,
    stride: c_int,
    stride_index: c_int,
    ascending: c_int,
    out: *mut *mut FerroanListBlock,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if out.is_null() {
        write_json_err(err, err_cap, "sort call without a result slot");
        return LIST_SORT_INTERNAL;
    }
    let Some(values) = list_values_of(src, src_len) else {
        write_json_err(
            err,
            err_cap,
            "llSortListStrided: the list holds an element the pin's lists cannot carry",
        );
        return LIST_SORT_THROW;
    };
    match crate::functions::ll_sort_list_strided(&values, stride, stride_index, ascending) {
        Ok(sorted) => write_list_block(sorted, out),
        Err(error) => {
            write_json_err(err, err_cap, &error.to_string());
            LIST_SORT_THROW
        }
    }
}

/// Frees the block a sort entry wrote.
///
/// # Safety
///
/// `block` is exactly the pointer the last sort entry wrote, and it is freed at
/// most once. A null pointer does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_list_block_free(block: *mut FerroanListBlock) {
    if block.is_null() {
        return;
    }
    // SAFETY: the caller guarantees the pointer, the counts and the capacities
    // came from one sort entry's return, that the shim finished reading the
    // elements, and that no other call frees the block. The element and string
    // vectors are the ones this module pushed; their pointers are plain data
    // with no drop glue.
    unsafe {
        let block = *Box::from_raw(block);
        drop(Vec::from_raw_parts(
            block.elements as *mut FerroanListElement,
            block.element_count,
            block.element_cap,
        ));
        drop(Vec::from_raw_parts(
            block.strings as *mut u8,
            block.strings_len,
            block.strings_cap,
        ));
    }
}

/// Write a string result as the heap block the shim frees with
/// [`ferroan_json_free_string`] after its push copied the bytes.
fn write_json_out(
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    value: String,
) -> c_int {
    let mut block = std::mem::ManuallyDrop::new(value.into_bytes());
    // SAFETY: the caller passes writable `out`, `out_len` and `out_cap` for a
    // string-status return, and frees the block with `ferroan_json_free_string`
    // using the length and capacity this writes.
    unsafe {
        *out = block.as_mut_ptr();
        *out_len = block.len();
        *out_cap = block.capacity();
    }
    JSON_OK_STR
}

/// The [`crate::json::JSON_INVALID`] result. The setters answer the texts the
/// boundary refuses with it, never with a throw.
fn write_json_invalid(out: *mut *mut u8, out_len: *mut usize, out_cap: *mut usize) -> c_int {
    write_json_out(out, out_len, out_cap, crate::json::JSON_INVALID.to_owned())
}

/// The entries charge check the shim's marshalling runs before it allocates
/// (docs/LIMITS.md, `script.json-bytes`): `1` when `entries` elements carrying
/// `text` bytes of texts between them stay inside [`crate::json::JSON_BUDGET`],
/// `0` when they do not — the `script.json-bytes` refusal is reported before
/// the `0` comes back, so the readout exists at the marshalling site as well
/// as at the entries below.
///
/// # Safety
///
/// Pure arithmetic and a diagnostic report: no pointer is named, nothing is
/// kept. The shim calls it on the script thread; the diag counters are locked
/// inside.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_entries_ok(entries: u64, text: u64) -> c_int {
    i32::from(json_entries_charge(entries, text).is_some())
}

/// Writes the [`crate::json::JSON_INVALID`] result block the setters answer a
/// list the shim's marshalling refused before the entry ran with (docs/LIMITS.md,
/// `script.json-bytes`). The block is a heap block the caller frees with
/// [`ferroan_json_free_string`] after its push copied the bytes, as always.
///
/// # Safety
///
/// `out`, `out_len` and `out_cap` are writable, and the caller frees the
/// written block exactly once with [`ferroan_json_free_string`] using the
/// length and capacity written here. A null slot writes nothing and answers
/// [`JSON_INTERNAL`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_invalid(
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
) -> c_int {
    if out.is_null() || out_len.is_null() || out_cap.is_null() {
        return JSON_INTERNAL;
    }
    write_json_invalid(out, out_len, out_cap)
}

/// Refuse a script-supplied text longer than [`crate::json::JSON_BUDGET`]
/// before the boundary copies it — the same budget the document parse uses,
/// and the same `script.json-bytes` readout (docs/LIMITS.md). `Some` when the
/// length is inside the budget.
fn json_bound_len(bytes: &[u8]) -> Option<u64> {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if len > crate::json::JSON_BUDGET {
        refuse(
            SCRIPT_JSON_BYTES,
            Kind::Hard,
            crate::json::JSON_BUDGET,
            len,
            "script.json",
        );
        None
    } else {
        Some(len)
    }
}

/// The charge `entries` boundary elements carry with `text` bytes of their
/// texts between them — [`crate::json::JSON_ENTRY_BYTES`] per element plus the
/// text — and whether it stays inside [`crate::json::JSON_BUDGET`]. Past the
/// budget the `script.json-bytes` refusal is reported here and the result is
/// `None`, so every caller refuses before it copies the list (docs/LIMITS.md).
/// The shim's marshalling runs the same arithmetic through
/// [`ferroan_json_entries_ok`].
fn json_entries_charge(entries: u64, text: u64) -> Option<u64> {
    let charge = entries
        .saturating_mul(crate::json::JSON_ENTRY_BYTES)
        .saturating_add(text);
    if charge > crate::json::JSON_BUDGET {
        refuse(
            SCRIPT_JSON_BYTES,
            Kind::Hard,
            crate::json::JSON_BUDGET,
            charge,
            "script.json",
        );
        None
    } else {
        Some(charge)
    }
}

/// `llJsonSetValue`: running [`crate::json::json_set_value`]. The result is a
/// string block the shim frees with [`ferroan_json_free_string`] after its
/// push copied the bytes. The setter never throws: a document the boundary
/// cannot transcode, a value past the budget or one the boundary cannot
/// transcode, and a specifier key that will not carry are all
/// [`crate::json::JSON_INVALID`], the answers the pin's bare catch (17904)
/// gives. A status other than [`JSON_OK_STR`] is an internal error carrying
/// its text in `err`.
///
/// # Safety
///
/// `json` names `json_len` bytes the shim read off the Lua stack, and a null
/// pointer is only allowed with a zero length. `specs` names `spec_count`
/// specifier blocks the shim built for the call, each filled per the struct's
/// contract; a `JSON_SPEC_STR` block's bytes are valid for the call.
/// `has_value` is 0 or 1; when it is 1, `value` names `value_len` bytes with
/// the same null rule. `out`, `out_len` and `out_cap` are writable, and `err`
/// names `err_cap` writable bytes. None of the pointers are kept past the
/// call except the block written to `out`, which the shim frees exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_set(
    json: *const u8,
    json_len: usize,
    specs: *const FerroanJsonSpecifier,
    spec_count: c_int,
    has_value: c_int,
    value: *const u8,
    value_len: usize,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if out.is_null() || out_len.is_null() || out_cap.is_null() {
        write_json_err(err, err_cap, "json call without a result slot");
        return JSON_INTERNAL;
    }
    if spec_count < 0 {
        write_json_err(err, err_cap, "json call with a negative specifier count");
        return JSON_INTERNAL;
    }
    if has_value != 0 && has_value != 1 {
        write_json_err(err, err_cap, "json call with a malformed value flag");
        return JSON_INTERNAL;
    }
    let count = usize::try_from(spec_count).unwrap_or(usize::MAX);
    if specs.is_null() && count != 0 {
        write_json_err(err, err_cap, "json call without specifier blocks");
        return JSON_INTERNAL;
    }
    // The entries charge bounds the list before the boundary copies it
    // (docs/LIMITS.md, `script.json-bytes`): every element is charged its
    // block and the text it carries, and a list past the budget answers
    // JSON_INVALID with the refusal reported, as a value past the budget does.
    let entries = u64::try_from(count).unwrap_or(u64::MAX);
    let mut text_charge: u64 = 0;
    if json_entries_charge(entries, text_charge).is_none() {
        return write_json_invalid(out, out_len, out_cap);
    }
    let json = json_bytes(json, json_len);
    let value = json_bytes(value, value_len);
    // The document is bounded before the transcode copies it, as the value
    // below is: the copy repairs the engine's surrogate bytes and allocates
    // the whole document, so a refusal here answers the same JSON_INVALID
    // the parse-level bound answers, with the readout ahead of the copy
    // (docs/LIMITS.md, `script.json-bytes`).
    if json_bound_len(json).is_none() {
        return write_json_invalid(out, out_len, out_cap);
    }
    // A document the runtime cannot transcode is JSON_INVALID here, where a
    // getter stops the script: the pin's Parse throws the runtime's
    // ArgumentException on a raw document and the bare catch (17904) answers
    // JSON_INVALID (probe F).
    let text = match crate::json::transcode(json) {
        Ok(text) => text,
        Err(_) => return write_json_invalid(out, out_len, out_cap),
    };
    // The specifier keys are bounded and transcoded before they are copied.
    // A key past the budget or one the runtime cannot transcode becomes
    // `Other`, which fails the set where the pin would have keyed the member
    // with its rendering (a documented divergence, docs/found/Q361.md). A
    // vector's and a rotation's member name is not script text: the Rust side
    // writes it from the four components the shim copied, so its length is
    // the component formatter's and needs no bound of its own.
    let mut keys: Vec<Option<String>> = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: `specs` names `spec_count` blocks and `index` is below it.
        let spec = unsafe { &*specs.add(index) };
        if spec.kind == JSON_SPEC_STR {
            let bytes = json_bytes(spec.str_ptr, spec.str_len);
            match json_bound_len(bytes) {
                None => keys.push(None),
                Some(len) => {
                    text_charge = text_charge.saturating_add(len);
                    if json_entries_charge(entries, text_charge).is_none() {
                        return write_json_invalid(out, out_len, out_cap);
                    }
                    keys.push(
                        crate::json::transcode(bytes)
                            .ok()
                            .map(|text| text.into_owned()),
                    );
                }
            }
        } else {
            keys.push(None);
        }
    }
    let mut specifiers: Vec<crate::json::SetSpecifier<'_>> = Vec::with_capacity(count);
    for (index, key) in keys.iter().enumerate() {
        // SAFETY: the same `spec_count` blocks, read again.
        let spec = unsafe { &*specs.add(index) };
        match spec.kind {
            JSON_SPEC_INT => specifiers.push(crate::json::SetSpecifier::Index(spec.int_value)),
            JSON_SPEC_FLOAT => specifiers.push(crate::json::SetSpecifier::Float(f32::from_bits(
                spec.float_bits,
            ))),
            JSON_SPEC_VECTOR => specifiers.push(crate::json::SetSpecifier::Vector([
                spec.components[0],
                spec.components[1],
                spec.components[2],
            ])),
            JSON_SPEC_QUATERNION => {
                specifiers.push(crate::json::SetSpecifier::Quaternion(spec.components))
            }
            JSON_SPEC_STR => match key {
                Some(key) => specifiers.push(crate::json::SetSpecifier::Key(key)),
                None => specifiers.push(crate::json::SetSpecifier::Other),
            },
            // A key, a list or an error: the pin would render it as text
            // (17924, 17962); this port has no rendering for it and the set
            // fails. A vector and a rotation are not here — the shim hands
            // their components across and [`crate::json`] writes the text the
            // pin's `Vector3.ToString()` and `Quaternion.ToString()` do.
            _ => specifiers.push(crate::json::SetSpecifier::Other),
        }
    }
    // The value is bounded and transcoded before the setter copies it. The
    // pin embeds a lone unit in the value and returns it; this port refuses
    // (a documented divergence, docs/found/Q361.md), and a value past the
    // budget reports the refusal.
    let value_text = if has_value == 0 {
        None
    } else if json_bound_len(value).is_none() {
        return write_json_invalid(out, out_len, out_cap);
    } else {
        match crate::json::transcode(value) {
            Ok(text) => Some(text),
            Err(_) => return write_json_invalid(out, out_len, out_cap),
        }
    };
    let result = crate::json::json_set_value(&text, &specifiers, value_text.as_deref());
    write_json_out(out, out_len, out_cap, result)
}

/// `llList2Json`: running [`crate::json::list_2_json`]. The result is a
/// string block the shim frees with [`ferroan_json_free_string`] after its
/// push copied the bytes. This entry never throws: a nil list, a type the
/// boundary cannot carry, and a text element that will not carry are all
/// [`crate::json::JSON_INVALID`], the answers the pin's bare catch (18166)
/// gives. A status other than [`JSON_OK_STR`] is an internal error carrying
/// its text in `err`.
///
/// # Safety
///
/// `kind` names `kind_len` bytes the shim read off the Lua stack, and a null
/// pointer is only allowed with a zero length. `has_list` is 0 or 1; when it
/// is 1, `values` names `value_count` value blocks the shim built for the
/// call, each filled per the struct's contract; a `JSON_LIST_STR` or
/// `JSON_LIST_RENDERED` block's bytes are valid for the call. `out`,
/// `out_len` and `out_cap` are writable, and `err` names `err_cap` writable
/// bytes. None of the pointers are kept past the call except the block
/// written to `out`, which the shim frees exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_json_list2json(
    kind: *const u8,
    kind_len: usize,
    values: *const FerroanJsonListValue,
    value_count: c_int,
    has_list: c_int,
    out: *mut *mut u8,
    out_len: *mut usize,
    out_cap: *mut usize,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if out.is_null() || out_len.is_null() || out_cap.is_null() {
        write_json_err(err, err_cap, "json call without a result slot");
        return JSON_INTERNAL;
    }
    if value_count < 0 {
        write_json_err(err, err_cap, "json call with a negative value count");
        return JSON_INTERNAL;
    }
    if has_list != 0 && has_list != 1 {
        write_json_err(err, err_cap, "json call with a malformed list flag");
        return JSON_INTERNAL;
    }
    let count = usize::try_from(value_count).unwrap_or(usize::MAX);
    if values.is_null() && count != 0 {
        write_json_err(err, err_cap, "json call without value blocks");
        return JSON_INTERNAL;
    }
    if has_list == 0 {
        // The pin's null list (18135).
        return write_json_invalid(out, out_len, out_cap);
    }
    // The entries charge bounds the list before the boundary copies it
    // (docs/LIMITS.md, `script.json-bytes`): every element is charged its
    // block and the text it carries, and a list past the budget answers
    // JSON_INVALID with the refusal reported, as an element text past the
    // budget does.
    let entries = u64::try_from(count).unwrap_or(u64::MAX);
    let mut text_charge: u64 = 0;
    if json_entries_charge(entries, text_charge).is_none() {
        return write_json_invalid(out, out_len, out_cap);
    }
    let kind = json_bytes(kind, kind_len);
    // A type argument past the budget or one the runtime cannot transcode
    // matches neither constant and is JSON_INVALID, as the pin's comparison
    // answers (18137, 18148, 18165).
    let Some(kind_text) = (match json_bound_len(kind) {
        Some(_) => crate::json::transcode(kind)
            .ok()
            .map(|text| text.into_owned()),
        None => None,
    }) else {
        return write_json_invalid(out, out_len, out_cap);
    };
    // The text elements are bounded and transcoded before the builder copies
    // them. One past the budget or one the runtime cannot transcode answers
    // JSON_INVALID for the whole call; the pin embeds a lone unit and returns
    // it (a documented divergence, docs/found/Q361.md).
    let mut texts: Vec<Option<String>> = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: `values` names `value_count` blocks and `index` is below it.
        let value = unsafe { &*values.add(index) };
        if value.tag == JSON_LIST_STR || value.tag == JSON_LIST_RENDERED {
            let bytes = json_bytes(value.str_ptr, value.str_len);
            match json_bound_len(bytes) {
                None => texts.push(None),
                Some(len) => {
                    text_charge = text_charge.saturating_add(len);
                    if json_entries_charge(entries, text_charge).is_none() {
                        return write_json_invalid(out, out_len, out_cap);
                    }
                    texts.push(
                        crate::json::transcode(bytes)
                            .ok()
                            .map(|text| text.into_owned()),
                    );
                }
            }
        } else {
            texts.push(None);
        }
    }
    let mut built: Vec<crate::json::ListValue<'_>> = Vec::with_capacity(count);
    for (index, text) in texts.iter().enumerate() {
        // SAFETY: the same `value_count` blocks, read again.
        let value = unsafe { &*values.add(index) };
        match value.tag {
            JSON_LIST_INT => built.push(crate::json::ListValue::Int(value.int_value)),
            JSON_LIST_FLOAT => built.push(crate::json::ListValue::Float(value.float_value)),
            JSON_LIST_VECTOR => built.push(crate::json::ListValue::Vector([
                value.components[0],
                value.components[1],
                value.components[2],
            ])),
            JSON_LIST_QUATERNION => {
                built.push(crate::json::ListValue::Quaternion(value.components))
            }
            JSON_LIST_NULL => built.push(crate::json::ListValue::Null),
            _ => match text {
                Some(text) if value.tag == JSON_LIST_STR => {
                    built.push(crate::json::ListValue::Str(text.as_str()))
                }
                Some(text) => built.push(crate::json::ListValue::Rendered(text.as_str())),
                None => return write_json_invalid(out, out_len, out_cap),
            },
        }
    }
    let result = crate::json::list_2_json(&kind_text, Some(&built));
    write_json_out(out, out_len, out_cap, result)
}

// ---------------------------------------------------------------------------
// The format strings of P4.F1.13b (Q348): `osFormatString` and
// `iwFormatString`. The logic is Rust — the composite format port in
// `ferroan-format` for the os body (`LSLSystemAPI.cs` 12324-12327), the
// replacement walk in `functions::formatstrings` for the iw body
// (15733-15766) — and the shim in executor.cpp marshals the LSL list, calls
// the entries below, and turns their statuses into the says, faults, kills
// and sleeps the pin produces.
//
// The boundary charges the call's own texts before it copies them: every
// member carries its block and the bytes of its text against
// [`FORMAT_BUDGET`] ([`ferroan_format_entries_ok`],
// [`format_entries_charge`]), and the format text charges with them, the
// same arithmetic the shim's marshalling runs (`script.format-bytes`,
// docs/LIMITS.md). A list past the budget is a Ferroan refusal
// ([`FORMAT_THROW`]); the pin builds its lists with no cap, so the cap is
// Ferroan's own, the replace-chars precedent.
//
// A status of [`FORMAT_KILL`] carries the pin's thrown text in `err` — the
// gate's denial (`OsslGate.cs` 121-128) or the composite format's
// `FormatException.Message` — and the shim turns it into the script's death
// the way the pin's exception stops it (the kill shout reads the message).
// A status of [`FORMAT_THROW`] is a Ferroan bound the pin does not have: a
// plain fault, the way the JSON and replace refusals answer.
// ---------------------------------------------------------------------------

/// Bytes the format boundary charges a call's own texts against: the member
/// blocks, the member texts and the format text between them. `FORMAT_BUDGET`
/// in `src/executor.cpp` is the same number.
pub(crate) const FORMAT_BUDGET: u64 = 1_048_576;

/// Bytes one member block charges against [`FORMAT_BUDGET`], the struct's own
/// size: [`FORMAT_MEMBER_BLOCK`] in `src/executor.cpp` is the same number.
pub(crate) const FORMAT_MEMBER_BLOCK: u64 = 48;

/// The body [`ferroan_format_call`] runs: `osFormatString` or
/// `iwFormatString`. The `FERROAN_FORMAT_*` constants in executor.cpp are
/// the same numbers.
pub(crate) const FORMAT_OS: c_int = 0;
pub(crate) const FORMAT_IW: c_int = 1;

/// One member block's kind, the `LslValue` it names. The shim's marshalling
/// writes these tags; the pin's side holds Phlox's own list element types
/// (`LSLList.cs` 437-464: a string as it is — a key included, 16128-16129 —
/// an integer and a float in their own digits, a vector and a rotation in
/// their `ToString` frames).
pub(crate) const FORMAT_MEMBER_TEXT: u8 = 0;
pub(crate) const FORMAT_MEMBER_INT: u8 = 1;
pub(crate) const FORMAT_MEMBER_SINGLE: u8 = 2;
pub(crate) const FORMAT_MEMBER_VECTOR: u8 = 3;
pub(crate) const FORMAT_MEMBER_QUATERNION: u8 = 4;

/// What the call answered: the statuses [`ferroan_format_call`] returns.
/// `1` is unused — the pure entries spend it on a string-status result, and
/// the format entries name their block through [`FerroanFormatOut`].
/// `FERROAN_FORMAT_*` in executor.cpp are the same numbers.
pub(crate) const FORMAT_OK: c_int = 0;
pub(crate) const FORMAT_THROW: c_int = 2;
pub(crate) const FORMAT_INTERNAL: c_int = 3;
pub(crate) const FORMAT_KILL: c_int = 4;

/// One member of the call's list, as [`ferroan_format_call`] reads it.
#[repr(C)]
pub(crate) struct FerroanFormatMember {
    /// One of the `FORMAT_MEMBER_*` tags.
    pub tag: u8,
    /// The text bytes of a [`FORMAT_MEMBER_TEXT`] member: valid for the
    /// call, null only with a zero `str_len`. Every other tag ignores both
    /// fields below it and the two above it except `int_value` and
    /// `float_bits`.
    pub str_ptr: *const u8,
    /// The byte length of `str_ptr`.
    pub str_len: usize,
    /// The integer of a [`FORMAT_MEMBER_INT`] member, the LSL integer's own
    /// width (`i32`).
    pub int_value: std::os::raw::c_int,
    /// The floats of the numeric members, raw `f32` bits: one for
    /// [`FORMAT_MEMBER_SINGLE`], three in order for
    /// [`FORMAT_MEMBER_VECTOR`], four in order for
    /// [`FORMAT_MEMBER_QUATERNION`].
    pub float_bits: [u32; 4],
}

/// What [`ferroan_format_call`] writes for a [`FORMAT_OK`] answer. The block
/// is a heap block the shim frees with [`ferroan_format_free_string`] after
/// its push copied the bytes, as always.
#[repr(C)]
pub(crate) struct FerroanFormatOut {
    /// The result text's bytes: the formatted string for the os body, the
    /// final walk text for the iw body, or empty when the iw over-limit path
    /// answered `String.Empty` (`LSLSystemAPI.cs` 15754).
    pub result_ptr: *mut u8,
    /// The result's byte length.
    pub result_len: usize,
    /// The result block's capacity, for the free.
    pub result_cap: usize,
    /// `1` when the iw over-limit path ran: the shim shouts
    /// [`crate::functions::IW_FORMAT_OVER_LIMIT_SHOUT`] on DEBUG_CHANNEL
    /// (`LSLSystemAPI.cs` 15751-15754). Always `0` for the os body.
    pub over_limit: c_int,
    /// The last `ScriptSleep` the call wrote in milliseconds — the throttle's
    /// 100 (15761) or the chat pause's 15 (258-262) — or `-1` for no sleep.
    /// The pin's `NextWakeup` keeps only the latest, so this is the call's
    /// last sleep, not a sum, and the shim sets it, never adds to it.
    pub sleep_ms: c_int,
}

const _: () = assert!(std::mem::size_of::<FerroanFormatMember>() == 48);
const _: () = assert!(std::mem::size_of::<FerroanFormatOut>() == 32);

/// Whether the call's `entries` member blocks with `text` bytes of their
/// texts between them, plus the format text's own bytes, stay inside
/// [`FORMAT_BUDGET`]. Past the budget the `script.format-bytes` refusal is
/// reported here and the result is `None`, so every caller refuses before it
/// copies the list (docs/LIMITS.md). The shim's marshalling runs the same
/// arithmetic through [`ferroan_format_entries_ok`].
fn format_entries_charge(entries: u64, text: u64) -> Option<u64> {
    let charge = entries
        .saturating_mul(FORMAT_MEMBER_BLOCK)
        .saturating_add(text);
    if charge > FORMAT_BUDGET {
        refuse(
            SCRIPT_FORMAT_BYTES,
            Kind::Hard,
            FORMAT_BUDGET,
            charge,
            "script.format",
        );
        None
    } else {
        Some(charge)
    }
}

/// The shim's pre-copy check: `1` when the call it is about to marshal fits
/// [`FORMAT_BUDGET`], `0` when it does not and the refusal is already
/// reported.
///
/// # Safety
///
/// Pure arithmetic and a diagnostic report: no pointer is named, nothing is
/// kept. The shim calls it on the script thread; the diag counters are
/// locked inside.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_format_entries_ok(entries: u64, text: u64) -> c_int {
    i32::from(format_entries_charge(entries, text).is_some())
}

/// Writes the [`FORMAT_OK`] answer block: the result text, the over-limit
/// flag and the call's last sleep. The shim frees the block with
/// [`ferroan_format_free_string`] exactly once, and the in-flight counter
/// covers it the way it covers the pure entries' blocks.
fn write_format_out(
    out: *mut FerroanFormatOut,
    result: Vec<u8>,
    over_limit: bool,
    sleep_ms: Option<u32>,
) -> c_int {
    if out.is_null() {
        return FORMAT_INTERNAL;
    }
    let mut block = std::mem::ManuallyDrop::new(result);
    // SAFETY: the caller passes a writable `out` and frees the block it
    // writes with `ferroan_format_free_string`, exactly once, using the
    // length and capacity written here.
    unsafe {
        (*out).result_ptr = block.as_mut_ptr();
        (*out).result_len = block.len();
        (*out).result_cap = block.capacity();
        (*out).over_limit = c_int::from(over_limit);
        (*out).sleep_ms = match sleep_ms {
            Some(ms) => i32::try_from(ms).unwrap_or(i32::MAX),
            None => -1,
        };
    }
    PURE_BLOCKS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
    FORMAT_OK
}

/// Frees a result block [`ferroan_format_call`] wrote. The shim calls it
/// with the pointer, length and capacity the call returned.
///
/// # Safety
///
/// `ptr`, `len` and `cap` are exactly the values the last
/// [`ferroan_format_call`] wrote for a [`FORMAT_OK`] answer, and `ptr` is
/// freed at most once. A null pointer does nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_format_free_string(ptr: *mut u8, len: usize, cap: usize) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: the caller guarantees the pointer, length and capacity came
    // from one `Vec<u8>` [`write_format_out`] pushed, and that no other
    // call frees it.
    unsafe {
        drop(Vec::from_raw_parts(ptr, len, cap));
    }
    PURE_BLOCKS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
}

/// Writes [`crate::functions::IW_FORMAT_OVER_LIMIT_SHOUT`] into the shim's
/// buffer, so the shout text has the one source the port keeps it in.
/// Answers `0` when the text fits the `cap` bytes with its NUL, `-1` when it
/// does not and nothing was written; the shim's buffer is the same
/// [`ERR_BYTES`] every other entry writes, and the text is far under it.
///
/// # Safety
///
/// `out` names `cap` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_format_over_limit_shout(out: *mut c_char, cap: usize) -> c_int {
    if out.is_null() || cap == 0 {
        return -1;
    }
    let text = crate::functions::IW_FORMAT_OVER_LIMIT_SHOUT;
    if text.len() + 1 > cap {
        return -1;
    }
    // SAFETY: the caller passes a writable `out` of `cap` bytes and the text
    // fits it with the NUL, as the check above established.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr() as *const c_char, out, text.len());
        *out.add(text.len()) = 0;
    }
    0
}

/// One member block as the [`crate::functions::LslValue`] the bodies see, or
/// the text of the Ferroan refusal when the block names bytes the boundary
/// cannot transcode.
fn format_member_value(member: &FerroanFormatMember) -> Result<crate::functions::LslValue, String> {
    match member.tag {
        FORMAT_MEMBER_TEXT => {
            if member.str_ptr.is_null() {
                if member.str_len == 0 {
                    return Ok(crate::functions::LslValue::Str(String::new()));
                }
                return Err("format member names text bytes with a null pointer".to_owned());
            }
            // SAFETY: the caller guarantees `str_ptr` names `str_len` bytes
            // valid for the call.
            let bytes = unsafe { std::slice::from_raw_parts(member.str_ptr, member.str_len) };
            match crate::functions::transcode_text(bytes) {
                Ok(text) => Ok(crate::functions::LslValue::Str(text.into_owned())),
                Err(error) => Err(error.to_string()),
            }
        }
        FORMAT_MEMBER_INT => Ok(crate::functions::LslValue::Int(member.int_value)),
        FORMAT_MEMBER_SINGLE => Ok(crate::functions::LslValue::Float(f32::from_bits(
            member.float_bits[0],
        ))),
        FORMAT_MEMBER_VECTOR => Ok(crate::functions::LslValue::Vector([
            f32::from_bits(member.float_bits[0]),
            f32::from_bits(member.float_bits[1]),
            f32::from_bits(member.float_bits[2]),
        ])),
        FORMAT_MEMBER_QUATERNION => Ok(crate::functions::LslValue::Rotation([
            f32::from_bits(member.float_bits[0]),
            f32::from_bits(member.float_bits[1]),
            f32::from_bits(member.float_bits[2]),
            f32::from_bits(member.float_bits[3]),
        ])),
        _ => Err("format member with an unknown tag".to_owned()),
    }
}

/// The os body's gate test, `OsslCheck(ThreatLevel.VeryLow,
/// "osFormatString")` (`LSLSystemAPI.cs` 12326), against the region's gate
/// the command loop delivered (the `OSSL_GATE` thread-local above). The caller carries no session
/// facts — the host owner is nil and the world is [`NoWorld`] — so a grant
/// that reads the owner, the creator or a role fails closed, the gate row's
/// "later rows pass a scene-backed world" stance (docs/LIMITS.md's gate row);
/// the master switch and the per-function test, the two the pin's own
/// configuration can turn, read no facts. `Err` carries the pin's thrown
/// text; `Ok(())` is allowed.
fn format_gate_check() -> Result<(), String> {
    let gate = OSSL_GATE.with(|slot| slot.borrow().clone());
    let Some(gate) = gate else {
        return Ok(());
    };
    let caller = crate::ossl_gate::CallContext {
        host_owner: uuid::Uuid::nil(),
        host_position: [0.0; 3],
        item: None,
    };
    match gate.check_call(
        crate::ossl_gate::ThreatLevel::VeryLow,
        "osFormatString",
        &caller,
        &crate::ossl_gate::NoWorld,
    ) {
        Ok(()) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// The master-switch test the `ossl` scene bindings run (Q530): the pin's
/// bare `OsslCheck()` — `OsslGate.Check` (`OsslGate.cs` 115–119), the master
/// switch alone, no per-function test — against the region's gate the command
/// loop delivered (the `OSSL_GATE` thread-local above). The generator puts
/// this in front of every `ossl`-table scene arm whose pin body opens with
/// the gate, where the pin puts it at the top of the body: a scene call has
/// no Rust body of its own to run the test, and the frame answers on another
/// thread with no session facts to test. A marker carrying `gate=none`
/// (Q546's `osGetPSTWallclock`, whose pin body reaches neither the gate nor
/// a helper that does) gets the plain arm instead, because a test the pin's
/// body never runs would kill the script under `AllowOSFunctions = false`
/// where the pin answers. `Err` carries the pin's thrown text, `(OWNER)`
/// included; a denial dies as the pin's throw the tick catch stops the
/// script with, the [`SCENE_KILL`] status the shim raises the text from as a
/// kill. A thread that never received a gate runs with the switch on, as the
/// pin's `OsslGate(null)` does.
fn ossl_scene_gate_check() -> Result<(), String> {
    let gate = OSSL_GATE.with(|slot| slot.borrow().clone());
    let Some(gate) = gate else {
        return Ok(());
    };
    match gate.check() {
        Ok(()) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// The master-switch test a pure `ossl` body runs itself (Q432d): the pin's
/// bare `OsslCheck()` — `OsslGate.Check` (`OsslGate.cs` 115–119), the master
/// switch alone — against the region's gate the command loop delivered, the
/// same test [`ossl_scene_gate_check`] runs for the scene arms, which have
/// no Rust body of their own to run it in. A pure body has its own code and
/// the pin's `OsslCheck` line opens each body, so the body calls this and
/// maps a denial to [`Outcome::Kill`], the status the pure path raises as
/// the pin's throw stop, the way the regex entries' call site does. The
/// generated pure arm never runs it: the four `osAES` bodies the lane
/// shipped first are ungated upstream (Q353), so the pin's own line decides
/// per body, not per table.
pub(crate) fn ossl_pure_gate_check() -> Result<(), String> {
    ossl_scene_gate_check()
}

/// `osFormatString` and `iwFormatString`, the two bodies of P4.F1.13b
/// (Q348). The shim marshals the format text and the member list into
/// [`FerroanFormatMember`] blocks and calls this; the result block comes
/// back through `out` and the shim frees it with
/// [`ferroan_format_free_string`].
///
/// The os body runs the region's gate first (the pin checks it before the
/// format, 12326): a denial is [`FORMAT_KILL`] with the pin's thrown text in
/// `err`. Then the composite format port renders the members under en-US;
/// its `FormatException` messages are the pin's kills, verbatim
/// ([`FORMAT_KILL`]), and its limits are Ferroan bounds
/// ([`FORMAT_THROW`]).
///
/// The iw body runs the replacement walk with the region's two engine
/// throttles and the walk's clock — the real monotonic one
/// ([`crate::functions::engine_now_ms`]), unless this thread installed a test
/// clock; the over-limit flag and the call's last sleep come back in `out`.
/// Neither body can fail on the walk itself: the iw port answers the pin's
/// own shapes, and its texts are already transcoded here.
///
/// # Safety
///
/// `format` names `format_len` bytes the shim read off the Lua stack, and a
/// null pointer is only allowed with a zero length. `members` names
/// `member_count` filled [`FerroanFormatMember`] blocks that outlive the
/// call, each filled per the struct's contract; the `member_count` is at
/// most `i32::MAX` and a null pointer only with a zero count. `out` names a
/// writable [`FerroanFormatOut`], and `err` names `err_cap` writable bytes
/// (`ERR_BYTES`). None of the pointers are kept past the call except the
/// block written to `out`, which the shim frees exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferroan_format_call(
    func: c_int,
    format: *const u8,
    format_len: usize,
    members: *const FerroanFormatMember,
    member_count: c_int,
    out: *mut FerroanFormatOut,
    err: *mut c_char,
    err_cap: usize,
) -> c_int {
    if out.is_null() {
        write_err(err, err_cap, "format call without a result block");
        return FORMAT_INTERNAL;
    }
    let count = match u64::try_from(member_count) {
        Ok(count) => count,
        Err(_) => {
            write_err(err, err_cap, "format call with a negative member count");
            return FORMAT_INTERNAL;
        }
    };
    if members.is_null() && count > 0 {
        write_err(
            err,
            err_cap,
            "format call names members with a null pointer",
        );
        return FORMAT_INTERNAL;
    }
    let name = match func {
        FORMAT_OS => "osFormatString",
        FORMAT_IW => "iwFormatString",
        _ => {
            write_err(err, err_cap, "format call with an unknown function id");
            return FORMAT_INTERNAL;
        }
    };

    // Re-charge the call against the budget before the boundary copies it:
    // the member blocks plus the format text and the member texts between
    // them, the same arithmetic the shim ran through
    // [`ferroan_format_entries_ok`] before it built the blocks. The blocks
    // charge alone first, so a count past the block ceiling answers the
    // refusal without scanning the blocks the shim would not have built —
    // and reports it here like every other refusal, for a direct caller the
    // shim's own pre-check never guarded.
    if format_entries_charge(count, 0).is_none() {
        write_err(
            err,
            err_cap,
            &format!("{name}: the member list is over the {SCRIPT_FORMAT_BYTES} budget"),
        );
        return FORMAT_THROW;
    }
    let mut text_charge = u64::try_from(format_len).unwrap_or(u64::MAX);
    if !members.is_null() {
        for index in 0..count {
            // SAFETY: the caller guarantees `members` names `member_count` filled
            // blocks that outlive the call, and the count passed the block
            // ceiling above, so every block's `str_len` reads inside the budget
            // arithmetic.
            let member = unsafe { &*members.add(usize::try_from(index).unwrap_or(0)) };
            text_charge =
                text_charge.saturating_add(u64::try_from(member.str_len).unwrap_or(u64::MAX));
        }
    }
    if format_entries_charge(count, text_charge).is_none() {
        write_err(
            err,
            err_cap,
            &format!("{name}: the call is over the {SCRIPT_FORMAT_BYTES} budget"),
        );
        return FORMAT_THROW;
    }

    if func == FORMAT_OS {
        // The pin's order (12324-12327): the gate first, then the format.
        if let Err(message) = format_gate_check() {
            write_err(err, err_cap, &message);
            return FORMAT_KILL;
        }
    }

    if format.is_null() && format_len > 0 {
        write_err(
            err,
            err_cap,
            "format call names format bytes with a null pointer",
        );
        return FORMAT_INTERNAL;
    }
    let format_bytes: &[u8] = if format.is_null() {
        &[]
    } else {
        // SAFETY: the caller guarantees `format` names `format_len` bytes
        // valid for the call.
        unsafe { std::slice::from_raw_parts(format, format_len) }
    };
    let format_text = match crate::functions::transcode_text(format_bytes) {
        Ok(text) => text,
        Err(error) => {
            write_err(err, err_cap, &format!("{name}: {error}"));
            return FORMAT_THROW;
        }
    };
    let mut values: Vec<crate::functions::LslValue> =
        Vec::with_capacity(usize::try_from(count).unwrap_or(0));
    if !members.is_null() {
        for index in 0..count {
            // SAFETY: the same `member_count` blocks, read again.
            let member = unsafe { &*members.add(usize::try_from(index).unwrap_or(0)) };
            match format_member_value(member) {
                Ok(value) => values.push(value),
                Err(text) => {
                    write_err(err, err_cap, &format!("{name}: {text}"));
                    return FORMAT_THROW;
                }
            }
        }
    }

    if func == FORMAT_OS {
        return match crate::functions::os_format_string(&format_text, &values) {
            Ok(result) => write_format_out(out, result.into_bytes(), false, None),
            Err(ferroan_format::FormatError::Limit { id }) => {
                // The limit readout is already reported inside the port;
                // the cap is Ferroan's own, the pin builds with none.
                write_err(
                    err,
                    err_cap,
                    &format!("{name}: {id} — a Ferroan bound the pin does not have"),
                );
                FORMAT_THROW
            }
            Err(ferroan_format::FormatError::Internal) => {
                write_err(err, err_cap, &format!("{name}: the format parser faulted"));
                FORMAT_INTERNAL
            }
            // Null, Invalid and ArgIndex carry the pin's thrown text: the
            // gate-less `string.Format` (12327) has no catch, so the script
            // dies with the message verbatim.
            Err(error) => {
                write_err(err, err_cap, &error.to_string());
                FORMAT_KILL
            }
        };
    }

    let (format_string_throttle, chat_throttle) = engine_throttles();
    // The walk's clock: the thread's injected one when a test installed it,
    // the real monotonic one otherwise — the production source, and what
    // nothing but a test replaces.
    let injected = FORMAT_CLOCK.with(|slot| slot.borrow().clone());
    let now: &dyn Fn() -> u64 = match injected.as_deref() {
        Some(clock) => clock,
        None => &crate::functions::engine_now_ms,
    };
    let outcome = crate::functions::iw_format_string_with(
        &format_text,
        &values,
        now,
        format_string_throttle,
        chat_throttle,
    );
    write_format_out(
        out,
        outcome.result.into_bytes(),
        outcome.over_limit,
        outcome.last_sleep_ms,
    )
}

#[repr(C)]
#[cfg(feature = "golden-fixtures")]
struct FerroanSaved {
    _private: [u8; 0],
}

#[repr(C)]
struct FerroanPerms {
    _private: [u8; 0],
}

fn read_slice(
    status: i32,
    yield_due: i32,
    handler_active: i32,
    sleep: f32,
    printed: &mut [u8],
    printed_len: usize,
) -> Result<QuantaSlice, ExecError> {
    if printed_len > printed.len() {
        return Err(ExecError::Engine(
            "print record exceeds the buffer".to_owned(),
        ));
    }
    let printed = String::from_utf8(printed[..printed_len].to_vec())
        .map_err(|_| ExecError::Engine("print record is not utf-8".to_owned()))?;
    Ok(QuantaSlice {
        status,
        yield_due: yield_due != 0,
        handler_active: handler_active != 0,
        sleep,
        printed,
    })
}

/// Load one source and run its first resume. The session keeps the script.
pub(crate) fn open_session(
    source: &[u8],
    clock_step: f64,
    quanta: f64,
) -> Result<(QuantaSession, QuantaSlice), ExecError> {
    install_limit_report();
    if !clock_step.is_finite() || !quanta.is_finite() || clock_step < 0.0 || quanta <= 0.0 {
        return Err(ExecError::Clock);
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
        return Err(ExecError::Chunk);
    }
    let mut status = 0i32;
    let mut yield_due = 0i32;
    let mut handler_active = 0i32;
    let mut sleep = 0f32;
    let mut printed = vec![0u8; 4096];
    let mut printed_len = 0usize;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: a non-null return is the one handle. The caller frees it
    // through `QuantaSession`. `source` is borrowed for the call.
    // Lifetime: the shim copies the source and does not keep `printed` or `err`.
    // Threading: the script thread is the caller. The shim locks the quanta
    // clock for this resume only, so another script can run before the next one.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`. `printed` and `err`
    // are the buffers the shim writes.
    let raw = unsafe {
        ferroan_executor_quanta_open(
            source.as_ptr(),
            source.len(),
            clock_step,
            quanta,
            &mut status,
            &mut yield_due,
            &mut handler_active,
            &mut sleep,
            printed.as_mut_ptr(),
            printed.len(),
            &mut printed_len,
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if raw.is_null() {
        return Err(ExecError::Engine(message_from(&err)));
    }
    let slice = match read_slice(
        status,
        yield_due,
        handler_active,
        sleep,
        &mut printed,
        printed_len,
    ) {
        Ok(slice) => slice,
        Err(error) => {
            // SAFETY: `raw` is the handle just returned. This is the one free.
            unsafe { ferroan_executor_quanta_close(raw) }
            return Err(error);
        }
    };
    Ok((
        QuantaSession {
            raw,
            _nosend: PhantomData,
        },
        slice,
    ))
}

impl QuantaSession {
    /// One more window of the same script.
    pub(crate) fn resume(&mut self) -> Result<QuantaSlice, ExecError> {
        let mut status = 0i32;
        let mut yield_due = 0i32;
        let mut handler_active = 0i32;
        let mut sleep = 0f32;
        let mut printed = vec![0u8; 4096];
        let mut printed_len = 0usize;
        let mut err = [0u8; 512];
        // SAFETY:
        // Ownership: `raw` is the handle `open_session` returned and this
        // value still owns it. The call does not free it.
        // Lifetime: `printed` and `err` last for the call.
        // Threading: the script thread owns this value. It is not `Send`.
        // Bounds: `printed` and `err` are the buffers the shim writes.
        let code = unsafe {
            ferroan_executor_quanta_resume(
                self.raw,
                &mut status,
                &mut yield_due,
                &mut handler_active,
                &mut sleep,
                printed.as_mut_ptr(),
                printed.len(),
                &mut printed_len,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if code != 0 {
            return Err(ExecError::Engine(message_from(&err)));
        }
        read_slice(
            status,
            yield_due,
            handler_active,
            sleep,
            &mut printed,
            printed_len,
        )
    }
}

impl Drop for QuantaSession {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // SAFETY:
        // Ownership: `raw` is the handle `open_session` returned. This is the
        // one free. The pointer is cleared so a second drop does not free it.
        // Lifetime: no borrow of the script outlives this call.
        // Threading: drop runs on the thread that owns the value.
        // Bounds: the call takes that one pointer.
        unsafe { ferroan_executor_quanta_close(self.raw) }
        self.raw = ptr::null_mut();
    }
}

/// Bytes one host-supplied key string may hold. `FERROAN_PERMS_KEY_BYTES` in
/// `ferroan_executor.h` is the same number. The pin's keys are UUID text; a
/// key holds no space or control byte, so the readout's lines keep one token
/// per field.
pub const PERMS_KEY_BYTES: usize = 64;

/// Bytes one kept say's text may hold in a permission session's log: the
/// pin's `MaxChatBytes` (`LSLSystemAPI.cs` 1563), the bound `CapChatBytes`
/// applies when it cuts chat (`LSLSystemAPI.cs` 1570). `kPermsChatBytes` in
/// `executor.cpp` is the same number. A say past it is cut, a character the
/// cut would split dropped whole, and the cut reports on `script.chat-bytes`
/// with the say's original length.
pub const PERMS_CHAT_BYTES: u64 = 1024;

/// Says one session's log keeps. `FERROAN_PERMS_SAYS` in
/// `ferroan_executor.h` is the same number; the bound reports as
/// `script.perms-says`.
pub const PERMS_SAYS: u64 = 64;

/// Events one session's log keeps. `FERROAN_PERMS_EVENTS` in
/// `ferroan_executor.h` is the same number; the bound reports as
/// `script.perms-events`.
pub const PERMS_EVENTS: u64 = 64;

/// Slices one `state_entry` or one `run_time_permissions` dispatch takes.
/// `FERROAN_PERMS_SLICES` in `ferroan_executor.h` is the same number; the
/// bound reports as `script.perms-slices` when the budget runs out, as
/// `script.quanta-resumes` does for the quanta resumes. A handler that never
/// returns cannot hold the script thread past one second per slice.
pub const PERMS_SLICES: u64 = 8;

/// The readout buffer one readout writes into. The session bounds the log:
/// [`PERMS_SAYS`] says of at most the pin's 1024 chat bytes each (2048 hex
/// digits and the line's other fields), at most [`PERMS_SAYS`] cut lines,
/// [`PERMS_EVENTS`] event lines and the state lines, so the log stays inside
/// this buffer and the overflow path is a defence, not a mode.
const PERMS_READOUT_BYTES: usize = 192 * 1024;

/// One permission-grant session's observations, as the run produced them.
///
/// The fields are the recording's categories (`fixtures/script-oracle/
/// permissions.txt`): the events the run dispatched in order, with whether
/// the handler ran; the says in order, the channel and the kept text; the
/// question the run asked, the task id and the mask asked, kept after the
/// answer; the Control record the proceeded [`llTakeControls`] wrote; the
/// granter the engine noted for the grant; the mask the grant carries now;
/// the events posted and not yet dispatched; the log drops the readout
/// reported, since the last readout; and the original length of each say the
/// log cut at the pin's chat bound since the last readout, which the
/// recording has no line for because its says stay inside the bound.
///
/// [`llTakeControls`]: https://wiki.secondlife.com/wiki/LlTakeControls
#[derive(Debug, Default, PartialEq)]
pub struct PermsRun {
    /// The events in dispatch order: the name and whether the handler ran.
    pub events: Vec<(String, bool)>,
    /// The says in order.
    pub says: Vec<HostSay>,
    /// The question the run asked: the task id and the mask asked.
    pub question: Option<(String, i32)>,
    /// The Control record: controls, accept and pass_on, as the call passed them.
    pub controls: Option<(i32, i32, i32)>,
    /// The granter the engine noted for the grant.
    pub granter: Option<String>,
    /// The mask the session's grant carries now.
    pub mask: i32,
    /// Events posted and not yet dispatched.
    pub queue: usize,
    /// Says the log dropped at [`PERMS_SAYS`] since the last readout.
    pub dropped_says: u64,
    /// Events the log dropped at [`PERMS_EVENTS`] since the last readout.
    pub dropped_events: u64,
    /// The original byte length of each say the log cut at
    /// [`PERMS_CHAT_BYTES`] since the last readout, in cut order. Each entry
    /// reports once, on `script.chat-bytes`, at the readout that carries it.
    pub cut_says: Vec<u64>,
}

/// One host-supplied key string: at most [`PERMS_KEY_BYTES`], present, and
/// every byte printable without a space. Checked before the command is sent,
/// and again at the shim. A key past the bound is refused on
/// `script.perms-key`; an empty or non-printable key is a validation error,
/// not a bound hit.
pub(crate) fn check_perms_key(key: &str) -> Result<(), ExecError> {
    let len = u64::try_from(key.len()).unwrap_or(u64::MAX);
    if len > PERMS_KEY_BYTES as u64 {
        refuse(
            SCRIPT_PERMS_KEY,
            Kind::Hard,
            PERMS_KEY_BYTES as u64,
            len,
            "script.perms",
        );
        return Err(ExecError::Engine(
            "a permission session key is too long".to_owned(),
        ));
    }
    if key.is_empty() {
        return Err(ExecError::Engine(
            "a permission session key is missing".to_owned(),
        ));
    }
    if !key.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return Err(ExecError::Engine(
            "a permission session key holds a space or control".to_owned(),
        ));
    }
    Ok(())
}

/// One live permission-grant session. The script thread is the only owner.
pub(crate) struct PermsSession {
    raw: *mut FerroanPerms,
    _nosend: PhantomData<*const ()>,
}

impl PermsSession {
    /// Compile one LSL source, run its `state_entry`, and read the run's
    /// first observations. The script thread is the caller.
    pub(crate) fn open(
        source: &[u8],
        task: &str,
        owner: &str,
        clock: crate::stats::RegionClock,
    ) -> Result<(PermsSession, PermsRun), ExecError> {
        bound_source(source)?;
        check_perms_key(task)?;
        check_perms_key(owner)?;
        let mut err = [0u8; 512];
        let mut slices_hit = 0u8;
        // SAFETY:
        // Ownership: the call allocates the one session handle; this value
        // owns it until `Drop`, and nowhere else stores it. `source`, `task`
        // and `owner` are borrowed for the call.
        // Lifetime: the shim does not keep `source`, `task`, `owner` or `err`;
        // it copies what it compiles and stores.
        // Threading: the script thread is the caller and stays the caller of
        // every later call on the handle; the shim refuses a call from
        // another thread.
        // Bounds: `source.len()` is at most `CHUNK_BYTES`, which is
        // `FERROAN_EXECUTOR_CHUNK_BYTES`. The keys are at most
        // `PERMS_KEY_BYTES`, which is `FERROAN_PERMS_KEY_BYTES`. `err.len()`
        // is the capacity the shim writes. `slices_hit` is this value's own
        // byte, borrowed for the call.
        let raw = unsafe {
            ferroan_executor_perms_open(
                source.as_ptr(),
                source.len(),
                task.as_ptr().cast::<c_char>(),
                task.len(),
                owner.as_ptr().cast::<c_char>(),
                owner.len(),
                clock.sim_fps,
                clock.time_dilation,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
                &mut slices_hit,
            )
        };
        if raw.is_null() {
            if slices_hit != 0 {
                refuse(
                    SCRIPT_PERMS_SLICES,
                    Kind::Hard,
                    PERMS_SLICES,
                    PERMS_SLICES,
                    "script.perms",
                );
            }
            return Err(ExecError::Engine(message_from(&err)));
        }
        // The readout runs before the session value exists, so the failure
        // arm's close is the one free and `Drop` never sees the handle.
        let run = match Self::readout_raw(raw) {
            Ok(run) => run,
            Err(error) => {
                // SAFETY:
                // Ownership: `raw` is the handle just returned and the
                // `PermsSession` value is not built, so this is the one free
                // and `Drop` cannot free it again.
                // Lifetime: none.
                // Threading: the script thread owns the handle.
                // Bounds: the call takes that one pointer.
                unsafe { ferroan_executor_perms_close(raw) }
                return Err(error);
            }
        };
        let session = PermsSession {
            raw,
            _nosend: PhantomData,
        };
        Ok((session, run))
    }

    /// The host's answer to the pending question, then the run's
    /// observations. The script thread is the caller.
    pub(crate) fn answer(&mut self, granter: &str, answer: i32) -> Result<PermsRun, ExecError> {
        check_perms_key(granter)?;
        let mut err = [0u8; 512];
        let mut slices_hit = 0u8;
        // SAFETY:
        // Ownership: `raw` is the handle `open` returned and this value still
        // owns. The call does not free it. `granter` is borrowed for the call.
        // Lifetime: the shim does not keep `granter` or `err`; it copies the
        // key it notes.
        // Threading: the script thread is the caller. The shim refuses a call
        // from another thread.
        // Bounds: `granter` is at most `PERMS_KEY_BYTES`, which is
        // `FERROAN_PERMS_KEY_BYTES`. `err.len()` is the capacity the shim
        // writes. `slices_hit` is this value's own byte, borrowed for the
        // call.
        let code = unsafe {
            ferroan_executor_perms_answer(
                self.raw,
                granter.as_ptr().cast::<c_char>(),
                granter.len(),
                answer,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
                &mut slices_hit,
            )
        };
        if code != 0 {
            if slices_hit != 0 {
                refuse(
                    SCRIPT_PERMS_SLICES,
                    Kind::Hard,
                    PERMS_SLICES,
                    PERMS_SLICES,
                    "script.perms",
                );
            }
            return Err(ExecError::Engine(message_from(&err)));
        }
        self.readout()
    }

    /// The run's observations so far. The readout drains the drop counters,
    /// so each drop is reported once, here.
    fn readout(&self) -> Result<PermsRun, ExecError> {
        Self::readout_raw(self.raw)
    }

    /// The readout over one live handle. The caller guarantees `raw` is an
    /// open session handle it owns: [`Self::open`] passes the handle it just
    /// opened, before the session value exists, and [`Self::readout`] passes
    /// the handle its value owns until `Drop`.
    fn readout_raw(raw: *mut FerroanPerms) -> Result<PermsRun, ExecError> {
        let mut buffer = vec![0u8; PERMS_READOUT_BYTES];
        let mut out_len = 0usize;
        let mut err = [0u8; 512];
        // SAFETY:
        // Ownership: `raw` is the open handle the caller owns, as documented
        // on this function. The call writes the log into `buffer`, which is
        // ours.
        // Lifetime: the shim does not keep `buffer` or `err`.
        // Threading: the script thread is the caller.
        // Bounds: `buffer.len()` is the capacity the shim writes; `err.len()`
        // is the capacity the shim writes, including the trailing NUL.
        let code = unsafe {
            ferroan_executor_perms_readout(
                raw,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut out_len,
                err.as_mut_ptr().cast::<c_char>(),
                err.len(),
            )
        };
        if code != 0 {
            return Err(ExecError::Engine(message_from(&err)));
        }
        if out_len > buffer.len() {
            return Err(ExecError::Engine(
                "observation record exceeds the buffer".to_owned(),
            ));
        }
        buffer.truncate(out_len);
        let text = String::from_utf8(buffer)
            .map_err(|_| ExecError::Engine("observation record is not utf-8".to_owned()))?;
        let run = parse_perms_readout(&text)?;
        for observed in &run.cut_says {
            hit(&Hit {
                id: SCRIPT_CHAT_BYTES,
                kind: Kind::Hard,
                configured: PERMS_CHAT_BYTES,
                observed: *observed,
                action: Action::Truncate,
                route: "script perms",
                agent_id: None,
            });
        }
        if run.dropped_says > 0 {
            drop_bound(
                SCRIPT_PERMS_SAYS,
                Kind::Hard,
                PERMS_SAYS,
                run.dropped_says,
                "script perms",
            );
        }
        if run.dropped_events > 0 {
            drop_bound(
                SCRIPT_PERMS_EVENTS,
                Kind::Hard,
                PERMS_EVENTS,
                run.dropped_events,
                "script perms",
            );
        }
        Ok(run)
    }
}

impl Drop for PermsSession {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // SAFETY:
        // Ownership: `raw` is the handle `open` returned and this value still
        // owns it. This is the one free. The pointer is cleared so a second
        // drop does not free it.
        // Lifetime: no borrow of the session outlives this call.
        // Threading: drop runs on the thread that owns the value. The type is
        // not `Send`, so the session is not freed from another thread.
        // Bounds: the call takes that one pointer.
        unsafe { ferroan_executor_perms_close(self.raw) }
        self.raw = ptr::null_mut();
    }
}

/// The readout's lines into [`PermsRun`]. The shim's format is fixed and the
/// session bounds the log, so the parse is exact: every line is one of the
/// known shapes with its field count, the state lines appear once each, the
/// once-only lines appear at most once, and an unknown line, a number that
/// does not parse or a hex field that is odd or not lower hex is an error,
/// never a tolerated variation.
fn parse_perms_readout(text: &str) -> Result<PermsRun, ExecError> {
    fn unknown(line: &str) -> ExecError {
        ExecError::Engine(format!(
            "the observation record holds an unknown line: {line}"
        ))
    }

    fn number<T: std::str::FromStr<Err = std::num::ParseIntError>>(
        text: &str,
        line: &str,
    ) -> Result<T, ExecError> {
        text.parse().map_err(|_| unknown(line))
    }

    let mut run = PermsRun::default();
    let mut seen = [false; 4];
    for line in text.lines() {
        let mut words = line.split(' ');
        let head = words.next().unwrap_or_default();
        match head {
            "event" => {
                let name = words.next().unwrap_or_default();
                let outcome = words.next().unwrap_or_default();
                if words.next().is_some() || name.is_empty() {
                    return Err(unknown(line));
                }
                let ran = match outcome {
                    "ran" => true,
                    "dropped" => false,
                    _ => return Err(unknown(line)),
                };
                run.events.push((name.to_owned(), ran));
            }
            "said" => {
                let channel = words.next().unwrap_or_default();
                let hex = words.next().unwrap_or_default();
                if words.next().is_some() {
                    return Err(unknown(line));
                }
                run.says.push(HostSay {
                    channel: number(channel, line)?,
                    message: unhex(hex)?,
                });
            }
            "question" => {
                if run.question.is_some() {
                    return Err(unknown(line));
                }
                let task = words.next().unwrap_or_default();
                let mask = words.next().unwrap_or_default();
                if words.next().is_some() || task.is_empty() {
                    return Err(unknown(line));
                }
                run.question = Some((task.to_owned(), number(mask, line)?));
            }
            "controls" => {
                if run.controls.is_some() {
                    return Err(unknown(line));
                }
                let controls = words.next().unwrap_or_default();
                let accept = words.next().unwrap_or_default();
                let pass_on = words.next().unwrap_or_default();
                if words.next().is_some() {
                    return Err(unknown(line));
                }
                run.controls = Some((
                    number(controls, line)?,
                    number(accept, line)?,
                    number(pass_on, line)?,
                ));
            }
            "granter" => {
                if run.granter.is_some() {
                    return Err(unknown(line));
                }
                let granter = words.next().unwrap_or_default();
                if words.next().is_some() || granter.is_empty() {
                    return Err(unknown(line));
                }
                run.granter = Some(granter.to_owned());
            }
            "mask" => {
                if seen[0] {
                    return Err(unknown(line));
                }
                let mask = words.next().unwrap_or_default();
                if words.next().is_some() {
                    return Err(unknown(line));
                }
                run.mask = number(mask, line)?;
                seen[0] = true;
            }
            "queue" => {
                if seen[1] {
                    return Err(unknown(line));
                }
                let queue = words.next().unwrap_or_default();
                if words.next().is_some() {
                    return Err(unknown(line));
                }
                run.queue = number(queue, line)?;
                seen[1] = true;
            }
            "cut" => {
                let observed = words.next().unwrap_or_default();
                if words.next().is_some() {
                    return Err(unknown(line));
                }
                run.cut_says.push(number(observed, line)?);
            }
            "dropped-says" => {
                if seen[2] {
                    return Err(unknown(line));
                }
                let dropped = words.next().unwrap_or_default();
                if words.next().is_some() {
                    return Err(unknown(line));
                }
                run.dropped_says = number(dropped, line)?;
                seen[2] = true;
            }
            "dropped-events" => {
                if seen[3] {
                    return Err(unknown(line));
                }
                let dropped = words.next().unwrap_or_default();
                if words.next().is_some() {
                    return Err(unknown(line));
                }
                run.dropped_events = number(dropped, line)?;
                seen[3] = true;
            }
            _ => return Err(unknown(line)),
        }
    }
    if seen.iter().any(|found| !found) {
        return Err(ExecError::Engine(
            "the observation record is incomplete".to_owned(),
        ));
    }
    Ok(run)
}

/// The lowercase hex field a said line carries: even length, every digit
/// lower hex, and no other text folded through.
fn unhex(hex: &str) -> Result<Vec<u8>, ExecError> {
    if !hex.len().is_multiple_of(2) {
        return Err(ExecError::Engine(
            "the observation record holds an odd hex field".to_owned(),
        ));
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0;
    while index < bytes.len() {
        let digit = |c: u8| -> Result<u8, ExecError> {
            match c {
                b'0'..=b'9' => Ok(c - b'0'),
                b'a'..=b'f' => Ok(c - b'a' + 10),
                _ => Err(ExecError::Engine(
                    "the observation record holds a non-hex digit".to_owned(),
                )),
            }
        };
        out.push((digit(bytes[index])? << 4) | digit(bytes[index + 1])?);
        index += 2;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::thread;

    use uuid::Uuid;

    use super::*;
    use crate::ScriptThread;

    /// The first-pass probe's differential for [`bridge_text`]: the lossy
    /// reading of a byte string answers what the raw bytes answer — the
    /// partial-match arms on the bytes stopped at the first byte at or above
    /// 0x80, the full-match grammars none for every non-UTF-8 shape — with
    /// the two ignored-position tuples the golden and the controls beside
    /// them. The battery's classes and the pin-side run are recorded in
    /// docs/found/Q354.md.
    #[test]
    fn the_lossy_reading_answers_what_the_raw_bytes_answer() {
        use crate::functions::{
            cast_to_float, cast_to_int, try_parse_lsl_rotation, try_parse_lsl_vector,
            uuid_try_parse,
        };

        // ASCII controls, the valid multibyte shapes and the invalid UTF-8
        // shapes: stray continuation and lead bytes, truncated sequences, an
        // overlong lead, a surrogate encoding, an out-of-range lead, and the
        // bytes at the start, the middle and the end, inside and outside the
        // tuple parts.
        let battery: &[&str] = &[
            "31",           // "1"
            "312E35",       // "1.5"
            "2D326533",     // "-2e3"
            "202031322020", // "  12  "
            "2030783146",   // " 0x1F"
            "4E614E",       // "NaN"
            "C3A9",         // "é"
            "C3A931",       // "é1"
            "C2A031",       // nbsp "1"
            "E285A0",       // Roman numeral one
            "31E285A0",     // "1Ⅰ"
            "F09D908035",   // "𝐀5"
            "D6A1",         // Arabic-Indic digit one
            "E2889E",       // the infinity symbol
            "EFBFBD31",     // U+FFFD "1"
            "FF",
            "80",
            "C2",
            "C3",
            "A0",
            "C328",           // an overlong lead and a non-continuation
            "E08080",         // a three-byte lead with null continuations
            "E282",           // a truncated three-byte sequence
            "F09F98",         // a truncated four-byte sequence
            "EDA080",         // a surrogate encoding
            "F5808080",       // an out-of-range lead
            "31FF",           // "1" then an invalid byte
            "FF31",           // an invalid byte then "1"
            "A031",           // a stray nbsp byte then "1"
            "20A031",         // space, stray nbsp byte, "1"
            "C231",           // a truncated lead then "1"
            "C2A0FF",         // a valid nbsp then an invalid byte
            "31C2A0FF",       // "1", a valid nbsp, an invalid byte
            "312CFF32",       // "1", invalid, "2"
            "307831FF36",     // "0x1", invalid, "6"
            "3C312C322CFF3E", // "<1,2," invalid ">"
            // 31 hex digits then an invalid byte: 32 characters once the
            // lossy read replaces it, so the UUID path reaches the hex
            // check with the replacement character inside the window.
            "30303030303030303030303030303030303030303030303030303030303030FF",
        ];
        for hex in battery {
            let bytes: Vec<u8> = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            let lossy = bridge_text(&bytes);
            // The stopped reading: the bytes up to the first at or above
            // 0x80, which is ASCII by construction.
            let cut = bytes.iter().position(|b| *b >= 0x80).unwrap_or(bytes.len());
            let stopped = std::str::from_utf8(&bytes[..cut]).expect("an ASCII prefix");
            // The partial-match arms answer on the stopped prefix: the arm
            // consumes the same ASCII bytes under both readings and stops at
            // the same byte, so no answer depends on the bytes past it.
            assert_eq!(
                cast_to_int(&lossy),
                cast_to_int(stopped),
                "cast_to_int of {hex}"
            );
            assert_eq!(
                cast_to_float(&lossy),
                cast_to_float(stopped),
                "cast_to_float of {hex}"
            );
            if std::str::from_utf8(&bytes).is_err() {
                // The full-match grammars answer none for every non-UTF-8
                // shape: the U+FFFD or the multibyte character fails the arm
                // the way the invalid byte stops the raw scan, and the UUID
                // hex check takes nothing but ASCII nibbles, spaces and
                // dashes (the pin's HexNibble, UtilsConversions.cs
                // 2574-2597).
                assert!(uuid_try_parse(&lossy).is_none(), "uuid of {hex}");
                assert!(try_parse_lsl_vector(&lossy).is_none(), "vector of {hex}");
                assert!(
                    try_parse_lsl_rotation(&lossy).is_none(),
                    "rotation of {hex}"
                );
            }
        }
        // The two ignored-position tuples: the vector reads the first three
        // parts and the rotation's w the fourth (Encoding.cs 172-202), so an
        // invalid byte past them changes nothing — the golden the pin's body
        // rule states, the parts' parses measured in the part battery.
        assert_eq!(
            try_parse_lsl_vector(&bridge_text(b"<1,2,3,\xEF\xBF\xBD>")),
            Some([1.0, 2.0, 3.0])
        );
        assert!(try_parse_lsl_rotation(&bridge_text(b"<1,2,3,\xEF\xBF\xBD>")).is_none());
        assert_eq!(
            try_parse_lsl_vector(&bridge_text(b"<1,2,3,4,\xEF\xBF\xBD>")),
            Some([1.0, 2.0, 3.0])
        );
        assert_eq!(
            try_parse_lsl_rotation(&bridge_text(b"<1,2,3,4,\xEF\xBF\xBD>")),
            Some([1.0, 2.0, 3.0, 4.0])
        );
        // The controls: the recorded key text and the plain tuple still
        // answer, and a valid multibyte whitespace trims as the pin's Trim
        // does (measured true on the pin, docs/found/Q354.md).
        assert!(uuid_try_parse(&bridge_text(b"00000000-0000-0000-0000-000000000001")).is_some());
        assert_eq!(
            try_parse_lsl_vector(&bridge_text(b"<1,2,3>")),
            Some([1.0, 2.0, 3.0])
        );
        assert_eq!(
            try_parse_lsl_vector(&bridge_text("<\u{A0}1, 2, 3>".as_bytes())),
            Some([1.0, 2.0, 3.0])
        );
    }

    /// A kind the pin's lists cannot hold — the shim's `FERROAN_LIST_OTHER`, 5 —
    /// is refused rather than compared. The shim will not hand one over, so the
    /// block is built here: this is the backstop for a caller that did, and the
    /// divergence it stands for is docs/found/Q357.md's.
    #[test]
    fn an_element_the_pin_cannot_hold_is_refused() {
        let text = b"nested";
        let elements = [
            FerroanListElement {
                tag: LIST_INT,
                int_value: 7,
                float_value: 0.0,
                components: [0.0; 4],
                str_ptr: std::ptr::null(),
                str_len: 0,
            },
            FerroanListElement {
                tag: 5,
                int_value: 0,
                float_value: 0.0,
                components: [0.0; 4],
                str_ptr: text.as_ptr(),
                str_len: text.len(),
            },
        ];
        assert!(list_values_of(elements.as_ptr(), 1).is_some());
        assert!(
            list_values_of(elements.as_ptr(), 2).is_none(),
            "a tag the pin's lists cannot hold stops the call"
        );
        assert_eq!(list_values_of(std::ptr::null(), 0), Some(Vec::new()));
    }

    /// The C entry the shim charges a list against answers 0 or 1 as an
    /// `int32_t`, which is what `executor.cpp` declares and what its `!` tests.
    /// These two assertions do not compile against a Rust `bool`, and that is
    /// the point of them: the upper bits of EAX are unspecified for a `bool`
    /// across `extern "C"`, so read as `int32_t` the answer is non-zero either
    /// way, `!` is false either way, and the gate would never refuse — the shim
    /// would resize past `script.sort-items` and the port's own `charge_items`
    /// would catch the call after the allocation instead of before it.
    #[test]
    fn the_shims_entry_answers_zero_or_one() {
        // The annotation is half the pin: `bool` does not coerce to `c_int`, so
        // this does not compile if the entry goes back to one, and neither do
        // the two comparisons below it.
        let kept: c_int = ferroan_list_items_ok(1);
        let refused: c_int = ferroan_list_items_ok(u64::MAX);
        assert_eq!(kept, 1, "a source inside the bound is kept");
        assert_eq!(refused, 0, "a source past the bound is refused");
    }

    /// The routing a region-start test hands the script thread: no stored
    /// choice, on a region with the shipped ini's layout (Phlox the default,
    /// both engines loaded, no saved state). Its sources carry no
    /// `//YEngine:` header, so a compile failure stays an ordinary error.
    fn test_routing() -> crate::StartRouting {
        crate::StartRouting {
            object: Uuid::nil(),
            flags: 0,
            layout: crate::EngineLayout::from_region("InWorldz.Phlox", true, true),
        }
    }

    /// Allocates past the default limit with no `pcall`. `seen` is set before
    /// that loop and assigned again only after it. This source is a test
    /// literal. It is not part of `fixtures/script-memory`.
    const UNCAUGHT: &[u8] = b"\
seen = 0
local fill = {}
local n = 0
while n < 64 do
    n += 1
    fill[n] = buffer.create(8192)
end
seen = 1
";

    #[test]
    fn ordinary_eval_reads_the_default_memory_limit() {
        // One chunk per thread. Used and free memory need an instantiated
        // script. That account is `memory_account_matches_the_pin`.
        let getter = ScriptThread::start().unwrap();
        assert_eq!(getter.eval(b"return ll.GetMemoryLimit()").unwrap(), 131_072);
        let below = ScriptThread::start().unwrap();
        assert_eq!(below.eval(b"return ll.SetMemoryLimit(131071)").unwrap(), 0);
        let exact = ScriptThread::start().unwrap();
        assert_eq!(exact.eval(b"return ll.SetMemoryLimit(131072)").unwrap(), 1);
        let above = ScriptThread::start().unwrap();
        assert_eq!(above.eval(b"return ll.SetMemoryLimit(131073)").unwrap(), 0);
    }

    /// The refusal readouts of one limit id, counted from the diag metrics.
    fn refuse_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or(0)
    }

    /// The truncate readouts of one limit id, counted from the diag metrics,
    /// the twin of [`refuse_hits`] for the bounds that cut rather than refuse.
    fn truncate_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"truncate\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or(0)
    }

    /// One `iwMatchString` call through the [`ferroan_regex_call`] boundary,
    /// with the shim's fixed 512-byte error buffer, answering the status and
    /// the text written into `err` up to its first NUL.
    fn drive_regex_kill(subject: &[u8], pattern: &[u8], match_type: c_int) -> (c_int, Vec<u8>) {
        let args = FerroanPureArgs {
            str_ptr: [
                subject.as_ptr(),
                pattern.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
            ],
            str_len: [subject.len(), pattern.len(), 0, 0],
            str_count: 2,
            ints: [match_type, 0, 0, 0],
            int_count: 1,
            floats: [0.0; 2],
            float_count: 0,
            vectors: [[0.0; 3]; 1],
            vector_count: 0,
            lists: [std::ptr::null(); 2],
            list_slots: [0; 2],
            list_tops: [0; 2],
            list_count: 0,
        };
        let mut int_result = 0;
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len = 0usize;
        let mut out_cap = 0usize;
        let mut list: *mut FerroanRegexList = std::ptr::null_mut();
        let mut shout = 0;
        let mut err = [0i8; 512];
        // SAFETY: `args` names the two string slots and the one int this test
        // holds alive across the call, and the bytes they point at are this
        // test's own; `out`, `out_len`, `out_cap`, `list`, `shout` and `err`
        // are this test's writable buffers, `err` being the shim's fixed 512
        // bytes, and the call runs on this test's thread with no other user of
        // any block. A list block, written only on the list status, is freed
        // here exactly once below.
        let status = unsafe {
            ferroan_regex_call(
                REGEX_IW_MATCH_STRING,
                &args,
                &mut int_result,
                &mut out,
                &mut out_len,
                &mut out_cap,
                &mut list,
                &mut shout,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        // SAFETY: the block, if the call wrote one, came from this call and
        // no other call frees it; every other status left the null pointer,
        // which frees nothing.
        unsafe { ferroan_regex_list_free(list) };
        let text = err
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| byte as u8)
            .collect();
        (status, text)
    }

    /// The kill text a regex call stops the script with is the engine's whole
    /// wording, and a pattern the parse rejects can be longer than the shim's
    /// fixed 512-byte `err` buffer: the `Invalid` message quotes the pattern
    /// whole, the input bound admits patterns to 524,288 bytes, and the pin's
    /// `TerminateWithError` carries the engine's message uncapped. The cut is
    /// the divergence, and it reports as `script.regex-kill-bytes` with the
    /// observed length (docs/LIMITS.md, docs/found/Q347.md). The
    /// short-pattern control proves the report is the cut and not the kill: a
    /// kill text that fits reports nothing, and the two past-the-buffer shapes
    /// keep their 511 text bytes and report one truncate each. The 461-group
    /// shape is the boundary: its message is exactly the buffer's size, the
    /// one cut a `>` where `>=` belongs would miss, so that shape is what
    /// kills the off-by-one. Only this test drives a kill text past the
    /// buffer through this boundary, so the before-and-after counts are
    /// race-free against the shared counter.
    #[test]
    fn the_regex_kill_text_reports_its_cut() {
        let id = ferroan_diag::SCRIPT_REGEX_KILL_BYTES;
        let before = truncate_hits(id);

        // A 600-byte pattern of unclosed groups: inside the input bound,
        // invalid at the parse, and quoted whole in the engine's wording —
        // `iwMatchString`'s type 2 anchors it, so the kill text quotes
        // "^(" plus the 600 groups plus "$", and the quote alone is past the
        // buffer's 511 text bytes.
        let long_pattern: Vec<u8> = vec![b'('; 600];
        let (status, text) = drive_regex_kill(b"abc", &long_pattern, 2);
        assert_eq!(
            status, REGEX_KILL,
            "the invalid pattern still stops the script"
        );
        assert_eq!(
            text.len(),
            511,
            "the buffer keeps 511 text bytes and the NUL"
        );
        assert!(
            text.starts_with(b"Invalid pattern '^("),
            "the kill text quotes the anchored pattern whole: {}",
            String::from_utf8_lossy(&text)
        );
        assert_eq!(
            truncate_hits(id),
            before + 1,
            "the cut reports script.regex-kill-bytes"
        );

        // The boundary shape: 461 unclosed groups anchor to 463 characters,
        // the message's fixed parts measure 46 (the control's recorded text
        // over its own quote and offset), and the offset is three digits, so
        // the message is exactly 512 bytes — the buffer's size, one past the
        // 511 text bytes `write_err` keeps. The report must fire here, where
        // a `>` condition instead of `>=` misses the cut by the one byte.
        let edge_pattern: Vec<u8> = vec![b'('; 461];
        let (status, text) = drive_regex_kill(b"abc", &edge_pattern, 2);
        assert_eq!(
            status, REGEX_KILL,
            "the exact-cap pattern also stops the script"
        );
        assert_eq!(
            text.len(),
            511,
            "the exact-cap text is cut to the same 511 bytes"
        );
        assert_eq!(
            truncate_hits(id),
            before + 2,
            "the cut at the buffer's own size reports"
        );

        // The control: the same kill with a pattern that fits the buffer
        // reports no cut and keeps the whole text. `(a` is two characters, an
        // unclosed group, so the anchored form is `^(a$` and the engine's
        // wording is the recorded one, docs/found/Q347.md entry 5.
        let (status, text) = drive_regex_kill(b"abc", b"(a", 2);
        assert_eq!(
            status, REGEX_KILL,
            "the short control also stops the script"
        );
        assert_eq!(
            text,
            b"Invalid pattern '^(a$' at offset 4. Not enough )'s.".to_vec(),
            "the control's kill text is the engine's recorded wording"
        );
        assert!(text.len() < 511, "the control's text fits the buffer");
        assert_eq!(
            truncate_hits(id),
            before + 2,
            "a kill text that fits reports no cut"
        );
    }

    /// The bytes the shim left before the buffer's NUL, as the reader sees
    /// them. Every byte `write_err` can leave is non-zero, so the first NUL is
    /// its terminator and not part of the message.
    fn read_err(buf: &[i8]) -> Vec<u8> {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        buf[..end].iter().map(|&b| b as u8).collect()
    }

    /// The copy into the shim's `err` buffer stops at a character boundary,
    /// the way `routing.rs`'s `refuse_yengine_only` cuts the compiler's reason
    /// at the same buffer's size - `REFUSAL_REASON_BYTES` ties to `ERR_BYTES`,
    /// so the bound and the buffer cannot drift - and as `ferroan-scene` cuts
    /// with `floor_char_boundary` at its own limits. A message that runs past
    /// the buffer ends on a whole code point and never on a split one, so the
    /// bytes the shim hands back are text and not a sequence the reader's lossy
    /// conversion has to replace. The kill text is the flow that can reach
    /// here past the buffer: the engine's `Invalid` wording quotes a
    /// script-controlled pattern whole and `script.regex-bytes` admits patterns
    /// at 524,288 bytes.
    ///
    /// Two-byte characters make the straddle arithmetic exact. 400 copies of
    /// U+00E9 are 800 bytes, the buffer keeps 511 text bytes, and character 255
    /// occupies bytes 510 and 511, so a raw byte count leaves byte 510's lead
    /// with no continuation behind it. A boundary cut leaves 510 bytes and 255
    /// whole characters. The control is the other half of the claim: a message
    /// that fits is written byte for byte, because a `&str`'s own length is
    /// always a character boundary and the walk never moves it.
    #[test]
    fn write_err_cuts_at_a_character_boundary() {
        let fits = "ab\u{e9}cd";
        let mut small = [0i8; ERR_BYTES];
        // Neither writer is an `unsafe fn` - the raw copy is inside it, which
        // is why each carries a SAFETY comment of its own - so the call needs no
        // `unsafe` block, and `unused_unsafe` reads an unnecessary one as an
        // error under this workspace's `-D warnings`. The buffers are this test's
        // own, of `ERR_BYTES` bytes each, on this test's thread, with no other
        // user of either and nothing to free.
        write_err(small.as_mut_ptr(), ERR_BYTES, fits);
        assert_eq!(
            read_err(&small),
            fits.as_bytes().to_vec(),
            "a message that fits the buffer is written whole"
        );

        let long = "\u{e9}".repeat(400);
        assert_eq!(
            long.len(),
            800,
            "the message is past the buffer's 511 text bytes"
        );
        assert!(
            !long.is_char_boundary(511),
            "byte 511 is inside character 255, so a raw count splits it"
        );
        let mut big = [0i8; ERR_BYTES];
        // As above: `write_err` is a safe function, so no `unsafe` block, and
        // `big` is this test's own writable buffer on this test's thread with no
        // other user and nothing to free.
        write_err(big.as_mut_ptr(), ERR_BYTES, &long);
        let written = read_err(&big);
        assert_eq!(
            written.len(),
            510,
            "the copy stops at the last boundary at or below 511, not inside a character"
        );
        assert!(
            std::str::from_utf8(&written).is_ok(),
            "the bytes the shim leaves are valid UTF-8, not a split sequence"
        );
        assert_eq!(
            written.iter().filter(|&&b| b == 0xC3).count(),
            255,
            "every character the buffer keeps is whole: 255 lead bytes, one per character"
        );
    }

    /// The same cut in the JSON boundary's own writer. `write_json_err` copies
    /// into the same `ERR_BYTES` buffer with the same raw byte count, and four
    /// of its nineteen call sites are non-literal - two `error.to_string()`,
    /// two `throw.to_string()` - but none is variable in length: the four
    /// render two types, both in `crate::json`, a `TranscodeError`, a unit
    /// struct with one fixed message, and a `JsonThrow`, whose two variants
    /// are the runtime's exact wording and differ only in a four-digit hex
    /// field. The widest rendering is 82 bytes against the buffer's 511 text
    /// bytes, so the cut is unreachable here and no limit id is owed for it,
    /// as `write_json_err`'s own comment states and the measurement test below
    /// proves; this test pins the writer rather than a reachable flow. The
    /// review named only `write_err`; this is the twin a scan of the file for
    /// the pattern found, and it is fixed by the same walk for the same reason.
    #[test]
    fn write_json_err_cuts_at_a_character_boundary() {
        let long = "\u{e9}".repeat(400);
        assert_eq!(
            long.len(),
            800,
            "the message is past the buffer's 511 text bytes"
        );
        assert!(
            !long.is_char_boundary(511),
            "byte 511 is inside character 255, so a raw count splits it"
        );
        let mut big = [0i8; ERR_BYTES];
        // As above for `write_json_err`, which is a safe function too: the raw
        // copy is inside it, so no `unsafe` block, and `big` is this test's own
        // writable buffer with nothing for the call to free.
        write_json_err(big.as_mut_ptr(), ERR_BYTES, &long);
        let written = read_err(&big);
        assert_eq!(
            written.len(),
            510,
            "the JSON writer stops at the last boundary at or below 511 too"
        );
        assert!(
            std::str::from_utf8(&written).is_ok(),
            "the bytes the JSON writer leaves are valid UTF-8, not a split sequence"
        );
    }

    /// A `JsonThrow`'s variant name, read through a match with **no wildcard
    /// arm**: the compiler rejects a new variant here until an arm names it, so
    /// a variant cannot pass the build unnamed. The arms return different
    /// strings, so `match_same_arms` does not read the match as one.
    fn json_throw_label(throw: &crate::json::JsonThrow) -> &'static str {
        use crate::json::JsonThrow;
        match throw {
            JsonThrow::MissingLowSurrogate => "missing-low-surrogate",
            JsonThrow::InvalidSurrogate(_) => "invalid-surrogate",
        }
    }

    /// The JSON boundary's cut is unreachable, and this is the measurement the
    /// claim rests on. Its four non-literal `write_json_err` call sites render
    /// two types, both in `crate::json`: a `TranscodeError`, which is a unit
    /// struct with one fixed message, and a `JsonThrow`, whose two variants are
    /// the runtime's exact wording and differ only in a four-digit hex field.
    /// The widest rendering is 82 bytes against the buffer's 511 text bytes and
    /// the other fifteen of the boundary's nineteen call sites are fixed
    /// literals, so `err_cut` never moves one of them and no limit id is owed
    /// for a cut that cannot fire.
    ///
    /// **What this test guards and what it does not, written down because a
    /// first draft of it claimed more and the review caught it.** The draft
    /// asserted `renderings.len() == 4` over a four-element array literal - a
    /// compile-time 4 that can never fail - and both this doc and the comment
    /// above `write_json_err` said a new `JsonThrow` variant carrying a script's
    /// text would redden here. It would not: a new variant is never added to a
    /// hand-written list. What actually guards it is [`json_throw_label`], whose
    /// match has no wildcard arm, so a new variant **fails the build** until an
    /// arm names it; that part is compiler-enforced and exhaustive. What no
    /// assertion can do is invent an instance, because Rust does not enumerate
    /// variants at runtime, so the arm's author still has to add the instance to
    /// the loop below - and the label assertion is what pins the loop, by
    /// variant name, so dropping or reordering one reddens while a variant with
    /// an arm and no instance does not. A longer `TranscodeError` message **is**
    /// caught, because this test reads the message and not a constant. Neither
    /// is a readout: the `ferroan_diag` report that would leave one on any
    /// future variable-length message is a limit id, and it is owed only if the
    /// cut becomes reachable, which the measurement above says it does not.
    #[test]
    fn the_json_boundary_messages_are_fixed_and_far_under_the_cap() {
        let cap = ERR_BYTES - 1;
        let mut measured: Vec<(&str, String)> =
            vec![("transcode", crate::json::TranscodeError.to_string())];
        for throw in [
            crate::json::JsonThrow::MissingLowSurrogate,
            crate::json::JsonThrow::InvalidSurrogate(0x0000),
            crate::json::JsonThrow::InvalidSurrogate(0xFFFF),
        ] {
            measured.push((json_throw_label(&throw), throw.to_string()));
        }
        // The variant names the exhaustive match produced for the instances the
        // loop holds. This is the assertion that pins the loop: a dropped or
        // reordered instance reddens it, and so does an arm the match grew.
        assert_eq!(
            measured.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
            vec![
                "transcode",
                "missing-low-surrogate",
                "invalid-surrogate",
                "invalid-surrogate"
            ],
            "the renderings measured are the boundary's four non-literal ones, by variant name"
        );
        for (label, text) in &measured {
            assert!(
                text.len() <= cap,
                "a JSON boundary message ({label}) is {} bytes against the buffer's {} text bytes, so its cut is reachable: {}",
                text.len(),
                cap,
                text
            );
        }
        // The two surrogate forms differ only in a fixed-width hex field, which
        // is what makes the widest one fixed rather than merely small today.
        assert_eq!(
            measured[2].1.len(),
            measured[3].1.len(),
            "the two surrogate forms must differ only in the fixed-width hex field"
        );
    }

    /// The most entries whose blocks alone fit the budget.
    fn max_entries() -> usize {
        (crate::json::JSON_BUDGET / crate::json::JSON_ENTRY_BYTES) as usize
    }

    /// One zeroed specifier block: kind 0 is `JSON_SPEC_INT`, so the charge
    /// loops read it without following any pointer.
    fn int_spec() -> FerroanJsonSpecifier {
        FerroanJsonSpecifier {
            kind: JSON_SPEC_INT,
            int_value: 0,
            float_bits: 0,
            components: [0.0; 4],
            str_ptr: std::ptr::null(),
            str_len: 0,
        }
    }

    /// One zeroed value block, the `JSON_LIST_INT` twin of [`int_spec`].
    fn int_value() -> FerroanJsonListValue {
        FerroanJsonListValue {
            tag: JSON_LIST_INT,
            int_value: 0,
            float_value: 0.0,
            components: [0.0; 4],
            str_ptr: std::ptr::null(),
            str_len: 0,
        }
    }

    /// The entries charge at the setter (docs/LIMITS.md,
    /// `script.json-bytes`): a list whose blocks alone pass the budget, and a
    /// list whose texts pass it mid-walk, answer `JSON_INVALID` and report
    /// the refusal; the list at the charge exactly — blocks alone, and
    /// blocks plus texts — stays through, so the counters are the difference
    /// between the two. The lock serializes the spans against the byte-budget
    /// test's own refusals in this binary.
    #[test]
    fn the_entry_charge_bounds_the_setter() {
        let _lock = crate::json::json_limit_test_lock();
        let id = ferroan_diag::SCRIPT_JSON_BYTES;
        let before = refuse_hits(id);
        let max = max_entries();

        // The blocks alone, one past: refused before any copy.
        let specs: Vec<FerroanJsonSpecifier> = (0..=max).map(|_| int_spec()).collect();
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len = 0usize;
        let mut out_cap = 0usize;
        let mut err = [0i8; 512];
        // SAFETY: `specs` names exactly the `max + 1` blocks this test built,
        // the document is its two bytes, `out`, `out_len`, `out_cap` and `err`
        // are this test's writable buffers, and the written block is read and
        // freed exactly once below.
        let status = unsafe {
            ferroan_json_set(
                b"{}".as_ptr(),
                2,
                specs.as_ptr(),
                i32::try_from(max + 1).expect("a test count fits"),
                0,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(
            status, JSON_OK_STR,
            "the refusal is an answer, not an internal error"
        );
        // SAFETY: `out`, `out_len` and `out_cap` are the block this call
        // wrote; it is read here and freed exactly once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(
            bytes,
            crate::json::JSON_INVALID.as_bytes(),
            "the refusal is the pin's JSON_INVALID"
        );
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 1,
            "the refusal reports script.json-bytes"
        );

        // The texts on top of the blocks, past it mid-walk: twenty elements
        // of 61,440 bytes cross the budget at the eighteenth.
        let text = vec![b'x'; 61_440];
        let specs: Vec<FerroanJsonSpecifier> = (0..20)
            .map(|_| FerroanJsonSpecifier {
                kind: JSON_SPEC_STR,
                str_ptr: text.as_ptr(),
                str_len: text.len(),
                ..int_spec()
            })
            .collect();
        // SAFETY: the same contract as the call above; every block names the
        // one text buffer this test holds for the call.
        let status = unsafe {
            ferroan_json_set(
                b"{}".as_ptr(),
                2,
                specs.as_ptr(),
                20,
                0,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 2,
            "the text crossing reports script.json-bytes"
        );

        // At the charge exactly, blocks alone: 10,922 elements stay through.
        // The path then fails on the document and the answer may be the same
        // bytes, so the counter is the difference.
        let specs: Vec<FerroanJsonSpecifier> = (0..max).map(|_| int_spec()).collect();
        // SAFETY: the same contract as the first call, with `max` blocks.
        let status = unsafe {
            ferroan_json_set(
                b"{}".as_ptr(),
                2,
                specs.as_ptr(),
                i32::try_from(max).expect("a test count fits"),
                0,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let _bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 2,
            "the charge at the budget is not a refusal"
        );

        // At the charge exactly with texts: 10,000 blocks (960,000) plus one
        // 88,576-byte text is 1,048,576 — the budget — and stays through; one
        // byte more refuses.
        let big = vec![b'x'; 88_576];
        let mut specs: Vec<FerroanJsonSpecifier> = (0..9_999).map(|_| int_spec()).collect();
        specs.push(FerroanJsonSpecifier {
            kind: JSON_SPEC_STR,
            str_ptr: big.as_ptr(),
            str_len: big.len(),
            ..int_spec()
        });
        // SAFETY: the same contract as above; the text block names the buffer
        // this test holds for the call.
        let status = unsafe {
            ferroan_json_set(
                b"{}".as_ptr(),
                2,
                specs.as_ptr(),
                10_000,
                0,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let _bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 2,
            "the charge at the budget with texts is not a refusal"
        );
        let mut specs: Vec<FerroanJsonSpecifier> = (0..9_999).map(|_| int_spec()).collect();
        let big = vec![b'x'; 88_577];
        specs.push(FerroanJsonSpecifier {
            kind: JSON_SPEC_STR,
            str_ptr: big.as_ptr(),
            str_len: big.len(),
            ..int_spec()
        });
        // SAFETY: the same contract as the call above.
        let status = unsafe {
            ferroan_json_set(
                b"{}".as_ptr(),
                2,
                specs.as_ptr(),
                10_000,
                0,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 3,
            "one byte past the charge with texts refuses"
        );
    }

    /// The entries charge at `llList2Json`: the same arithmetic answers the
    /// same refusals, and the list at the charge builds the array the pin's
    /// rules write.
    #[test]
    fn the_entry_charge_bounds_list2json() {
        let _lock = crate::json::json_limit_test_lock();
        let id = ferroan_diag::SCRIPT_JSON_BYTES;
        let before = refuse_hits(id);
        let max = max_entries();
        let kind = crate::json::JSON_ARRAY.as_bytes();

        // The blocks alone, one past.
        let values: Vec<FerroanJsonListValue> = (0..=max).map(|_| int_value()).collect();
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len = 0usize;
        let mut out_cap = 0usize;
        let mut err = [0i8; 512];
        // SAFETY: `values` names exactly the `max + 1` blocks this test built,
        // `kind` is the constant's bytes, the out slots and `err` are this
        // test's writable buffers, and the written block is read and freed
        // exactly once below.
        let status = unsafe {
            ferroan_json_list2json(
                kind.as_ptr(),
                kind.len(),
                values.as_ptr(),
                i32::try_from(max + 1).expect("a test count fits"),
                1,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(refuse_hits(id), before + 1);

        // The texts past the budget mid-walk: twenty elements of 61,440 bytes.
        let text = vec![b'x'; 61_440];
        let values: Vec<FerroanJsonListValue> = (0..20)
            .map(|_| FerroanJsonListValue {
                tag: JSON_LIST_STR,
                str_ptr: text.as_ptr(),
                str_len: text.len(),
                ..int_value()
            })
            .collect();
        // SAFETY: the same contract as the call above; every block names the
        // one text buffer this test holds for the call.
        let status = unsafe {
            ferroan_json_list2json(
                kind.as_ptr(),
                kind.len(),
                values.as_ptr(),
                20,
                1,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(refuse_hits(id), before + 2);

        // At the charge exactly: the list builds, ten thousand nine hundred
        // and twenty-two zeros in the array the pin's rules write.
        let values: Vec<FerroanJsonListValue> = (0..max).map(|_| int_value()).collect();
        // SAFETY: the same contract as the first call, with `max` blocks.
        let status = unsafe {
            ferroan_json_list2json(
                kind.as_ptr(),
                kind.len(),
                values.as_ptr(),
                i32::try_from(max).expect("a test count fits"),
                1,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(
            bytes,
            format!("[{}]", (0..max).map(|_| "0").collect::<Vec<_>>().join(",")).as_bytes(),
            "the array at the charge builds byte for byte"
        );
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 2,
            "the charge at the budget is not a refusal"
        );
    }

    /// One zeroed member block: `FORMAT_MEMBER_INT`, so the charge loops read
    /// it without following any pointer — the format twin of [`int_value`].
    fn int_member() -> FerroanFormatMember {
        FerroanFormatMember {
            tag: FORMAT_MEMBER_INT,
            str_ptr: std::ptr::null(),
            str_len: 0,
            int_value: 0,
            float_bits: [0; 4],
        }
    }

    /// The NUL-terminated text `write_err` left in an `err` buffer.
    fn err_text(err: &[i8]) -> String {
        let bytes: Vec<u8> = err
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| byte as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The entries charge at the format boundary (docs/LIMITS.md,
    /// `script.format-bytes`): a member list whose blocks alone pass the
    /// budget, a list whose texts pass it mid-walk and a format text past it
    /// answer [`FORMAT_THROW`] with the refusal's text — the plain fault the
    /// shim raises verbatim, the marshalling's false branch and the throw
    /// branch alike (`src/executor.cpp`) — and report the id; the calls at
    /// the charge exactly, blocks alone and blocks plus texts, stay through
    /// with their formatted results and no report, so the counters are the
    /// difference between the two. The shim's pre-copy check
    /// ([`ferroan_format_entries_ok`], the arithmetic `marshal_format_members`
    /// runs before it resizes and after every text it adds) answers the same
    /// boundary. No run-level test exists because none can: the engine's
    /// 128 KiB script memory limit refuses a script-built list or text past
    /// the charge first — the LIMITS.md row says the boundary does not rely
    /// on it — so the budget is proven here, at the boundary itself.
    #[test]
    fn the_entry_charge_bounds_the_format_calls() {
        let id = ferroan_diag::SCRIPT_FORMAT_BYTES;
        let before = refuse_hits(id);
        let max = (FORMAT_BUDGET / FORMAT_MEMBER_BLOCK) as usize;

        // The blocks alone, one past: refused before any copy, so `out`
        // keeps its zeroed block and no result exists to free.
        let members: Vec<FerroanFormatMember> = (0..=max).map(|_| int_member()).collect();
        let mut out = FerroanFormatOut {
            result_ptr: std::ptr::null_mut(),
            result_len: 0,
            result_cap: 0,
            over_limit: 0,
            sleep_ms: 0,
        };
        let mut err = [0i8; 512];
        // SAFETY: `members` names exactly the `max + 1` blocks this test
        // built, the format is its two bytes, `out` and `err` are this test's
        // writable buffers, and the refusal writes no result block.
        let status = unsafe {
            ferroan_format_call(
                FORMAT_OS,
                b"{}".as_ptr(),
                2,
                members.as_ptr(),
                i32::try_from(max + 1).expect("a test count fits"),
                &mut out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(
            status, FORMAT_THROW,
            "the refusal is an answer, not an internal error"
        );
        assert!(
            out.result_ptr.is_null(),
            "the refusal fires before any copy"
        );
        assert!(
            err_text(&err).contains(SCRIPT_FORMAT_BYTES),
            "the fault text names the id"
        );
        assert_eq!(
            refuse_hits(id),
            before + 1,
            "the block ceiling reports script.format-bytes"
        );

        // The texts on top of the blocks, past it mid-walk: twenty elements
        // of 61,440 bytes cross the budget at the eighteenth.
        let text = vec![b'x'; 61_440];
        let members: Vec<FerroanFormatMember> = (0..20)
            .map(|_| FerroanFormatMember {
                tag: FORMAT_MEMBER_TEXT,
                str_ptr: text.as_ptr(),
                str_len: text.len(),
                ..int_member()
            })
            .collect();
        // SAFETY: the same contract as the call above; every block names the
        // one text buffer this test holds for the call.
        let status = unsafe {
            ferroan_format_call(
                FORMAT_OS,
                b"{}".as_ptr(),
                2,
                members.as_ptr(),
                20,
                &mut out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, FORMAT_THROW);
        assert!(
            err_text(&err).contains(SCRIPT_FORMAT_BYTES),
            "the text crossing's fault names the id"
        );
        assert_eq!(
            refuse_hits(id),
            before + 2,
            "the text crossing reports script.format-bytes"
        );

        // The format text alone, past the budget: the charge starts at it.
        let format = vec![b'a'; (FORMAT_BUDGET + 1) as usize];
        // SAFETY: the format names `format.len()` bytes valid for the call,
        // the call names no members, and the refusal writes no result block.
        let status = unsafe {
            ferroan_format_call(
                FORMAT_OS,
                format.as_ptr(),
                format.len(),
                std::ptr::null(),
                0,
                &mut out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, FORMAT_THROW);
        assert!(
            err_text(&err).contains(SCRIPT_FORMAT_BYTES),
            "the format text's fault names the id"
        );
        assert_eq!(
            refuse_hits(id),
            before + 3,
            "the format text past the budget reports script.format-bytes"
        );

        // At the charge exactly, blocks alone: 21,845 elements stay through,
        // and the os body renders the first member's integer.
        let mut members: Vec<FerroanFormatMember> = (0..max).map(|_| int_member()).collect();
        members[0].int_value = 42;
        // SAFETY: the same contract as the first call, with `max` blocks; the
        // block the call writes is read and freed exactly once below.
        let status = unsafe {
            ferroan_format_call(
                FORMAT_OS,
                b"{0}".as_ptr(),
                3,
                members.as_ptr(),
                i32::try_from(max).expect("a test count fits"),
                &mut out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(
            status, FORMAT_OK,
            "the charge at the budget is not a refusal"
        );
        assert_eq!(out.over_limit, 0, "the os body never over-limits");
        assert_eq!(out.sleep_ms, -1, "the os body sleeps never");
        // SAFETY: the block came from this call; it is read here and freed
        // exactly once below.
        let bytes = unsafe { std::slice::from_raw_parts(out.result_ptr, out.result_len).to_vec() };
        assert_eq!(bytes, b"42", "the call at the charge formats");
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_format_free_string(out.result_ptr, out.result_len, out.result_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 3,
            "the staying calls report nothing"
        );

        // At the charge exactly with texts: the blocks (1,048,560) plus a
        // 16-byte format text is 1,048,576 — the budget — and stays through
        // with the format's own text; one byte more refuses.
        let format = b"0123456789abcdef";
        let members: Vec<FerroanFormatMember> = (0..max).map(|_| int_member()).collect();
        // SAFETY: the same contract as the first call, with `max` blocks and
        // the format's 16 bytes.
        let status = unsafe {
            ferroan_format_call(
                FORMAT_OS,
                format.as_ptr(),
                format.len(),
                members.as_ptr(),
                i32::try_from(max).expect("a test count fits"),
                &mut out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, FORMAT_OK);
        // SAFETY: the block came from this call; it is read here and freed
        // exactly once below.
        let bytes = unsafe { std::slice::from_raw_parts(out.result_ptr, out.result_len).to_vec() };
        assert_eq!(
            bytes, format,
            "the format with no placeholders passes through"
        );
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_format_free_string(out.result_ptr, out.result_len, out.result_cap) };
        assert_eq!(refuse_hits(id), before + 3);

        let format = b"0123456789abcdefg";
        // SAFETY: the same contract, one byte past the budget.
        let status = unsafe {
            ferroan_format_call(
                FORMAT_OS,
                format.as_ptr(),
                format.len(),
                members.as_ptr(),
                i32::try_from(max).expect("a test count fits"),
                &mut out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, FORMAT_THROW);
        assert_eq!(
            refuse_hits(id),
            before + 4,
            "one byte past the budget reports script.format-bytes"
        );

        // The shim's pre-copy check answers the same boundary: the count at
        // the block ceiling with texts inside the budget passes, one more
        // block refuses, and a text past the budget refuses with no blocks.
        // SAFETY: pure arithmetic and a diagnostic report: no pointer is
        // named and nothing is kept.
        assert_eq!(unsafe { ferroan_format_entries_ok(max as u64, 16) }, 1);
        assert_eq!(
            refuse_hits(id),
            before + 4,
            "the pre-copy check passes at the budget"
        );
        // SAFETY: the same.
        assert_eq!(unsafe { ferroan_format_entries_ok((max + 1) as u64, 0) }, 0);
        assert_eq!(refuse_hits(id), before + 5);
        // SAFETY: the same.
        let over_text = unsafe { ferroan_format_entries_ok(0, FORMAT_BUDGET + 1) };
        assert_eq!(over_text, 0);
        assert_eq!(
            refuse_hits(id),
            before + 6,
            "the text past the budget reports through the pre-copy check too"
        );
    }

    /// One `iwFormatString` entry call under one switch pair and clock, the
    /// way the shim calls it: the status, the sleep `out` carries (-1 for
    /// none), the over-limit flag, the result's text and the err buffer's
    /// text. The helper frees the result block before it returns, so nothing
    /// Rust-owned outlives the call.
    fn run_iw_entry(
        members: &[FerroanFormatMember],
        format: &[u8],
        format_throttle: bool,
        chat_throttle: bool,
        clock: Option<Arc<dyn Fn() -> u64>>,
    ) -> (c_int, c_int, c_int, Vec<u8>, String) {
        set_engine_throttles(format_throttle, chat_throttle);
        set_format_clock(clock);
        let mut out = FerroanFormatOut {
            result_ptr: std::ptr::null_mut(),
            result_len: 0,
            result_cap: 0,
            over_limit: 0,
            sleep_ms: 0,
        };
        let mut err = [0i8; 512];
        // SAFETY: `members` names the blocks the caller built and keeps alive
        // for the call, the format names `format.len()` bytes, and `out` and
        // `err` are this helper's writable buffers; the call writes one result
        // block, which the helper reads and frees before it returns.
        let status = unsafe {
            ferroan_format_call(
                FORMAT_IW,
                format.as_ptr(),
                format.len(),
                members.as_ptr(),
                i32::try_from(members.len()).expect("a test count fits"),
                &mut out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        let sleep = out.sleep_ms;
        let over = out.over_limit;
        // SAFETY: the block, when there is one, came from this call and is
        // alive until the free below; the length is the one it wrote.
        let text = unsafe {
            if out.result_ptr.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(out.result_ptr, out.result_len).to_vec()
            }
        };
        if !out.result_ptr.is_null() {
            // SAFETY: the block came from this call and no other call frees it.
            unsafe { ferroan_format_free_string(out.result_ptr, out.result_len, out.result_cap) };
        }
        (status, sleep, over, text, err_text(&err))
    }

    /// The binding's throttle wiring (Q348, review round two): the entry the
    /// shim calls reads the thread's `FormatStringThrottle` switch and hands
    /// it to the walk, and the call's sleep comes back in `out`. The
    /// recording's four throttle sections replay through the port directly,
    /// with the flags spelled out, so a binding that dropped the switch the
    /// thread was given would still match them; with a clock injected here —
    /// the way the recording injects the pin's engine clock — the switch-on
    /// walk whose clock moves writes the throttle's 100 ms, and the same walk
    /// with the switch off, or the clock frozen, writes none. The region-path
    /// tests already prove the sleep's delivery: `out`'s value reaches
    /// `script->setSleep` and the park (the over-limit script's 15 ms).
    #[test]
    fn the_binding_reads_the_format_throttle_switch() {
        let members = vec![int_member(), int_member()];
        let format = b"{0}|{1}";
        let advancing = || {
            let counter = Arc::new(AtomicU64::new(0));
            Arc::new(move || counter.fetch_add(1, Ordering::SeqCst)) as Arc<dyn Fn() -> u64>
        };
        let frozen: Arc<dyn Fn() -> u64> = Arc::new(|| 7u64);

        // The switch on and the clock advancing one millisecond per read, the
        // recording's section-A shape: the walk's throttle sleep, and the
        // result the walk rendered.
        let (status, sleep, over, text, err) =
            run_iw_entry(&members, format, true, true, Some(advancing()));
        assert_eq!(status, FORMAT_OK, "the entry answered: {err}");
        assert_eq!(
            sleep,
            i32::try_from(crate::functions::THROTTLE_SLEEP_MS).expect("the pin's sleep fits"),
            "the switch on with a moving clock writes the throttle's sleep"
        );
        assert_eq!(over, 0, "the walk stayed under the result bound");
        assert_eq!(text, b"0|0", "the walk rendered both members");

        // The switch off and the same advancing clock: the walk reads no
        // clock and writes no sleep — a binding that hardcoded the switch on
        // fails here.
        let (status, sleep, over, text, err) =
            run_iw_entry(&members, format, false, true, Some(advancing()));
        assert_eq!(status, FORMAT_OK, "the entry answered: {err}");
        assert_eq!(sleep, -1, "the switch off writes no sleep");
        assert_eq!(over, 0, "the walk stayed under the result bound");
        assert_eq!(text, b"0|0", "the walk rendered both members");

        // The switch on and the clock frozen: the throttle stays still where
        // the pin stays still, the recording's section-C shape.
        let (status, sleep, over, text, err) =
            run_iw_entry(&members, format, true, true, Some(frozen));
        assert_eq!(status, FORMAT_OK, "the entry answered: {err}");
        assert_eq!(sleep, -1, "a frozen clock writes no sleep");
        assert_eq!(over, 0, "the walk stayed under the result bound");
        assert_eq!(text, b"0|0", "the walk rendered both members");

        // The thread's defaults back for whatever runs on it next.
        set_format_clock(None);
        set_engine_throttles(true, true);
    }

    /// The entries charge at the getters: the same arithmetic stops the
    /// script with the refusal's text, as a document past the budget fails
    /// its parse, and the list at the charge stays through.
    #[test]
    fn the_entry_charge_bounds_the_getter() {
        let _lock = crate::json::json_limit_test_lock();
        let id = ferroan_diag::SCRIPT_JSON_BYTES;
        let before = refuse_hits(id);
        let max = max_entries();

        // The blocks alone, one past: the getter stops.
        let specs: Vec<FerroanJsonSpecifier> = (0..=max).map(|_| int_spec()).collect();
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len = 0usize;
        let mut out_cap = 0usize;
        let mut err = [0i8; 512];
        // SAFETY: `specs` names exactly the `max + 1` blocks this test built,
        // the document is its three bytes, the out slots and `err` are this
        // test's writable buffers, and no block is written on a throw.
        let status = unsafe {
            ferroan_json_get(
                JSON_GET_VALUE,
                b"[1]".as_ptr(),
                3,
                specs.as_ptr(),
                i32::try_from(max + 1).expect("a test count fits"),
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_THROW, "the getter stops the script");
        let end = err.iter().position(|&b| b == 0).unwrap_or(err.len());
        let text: Vec<u8> = err[..end].iter().map(|&b| b as u8).collect();
        let message = String::from_utf8_lossy(&text);
        assert!(
            message.contains("past the budget"),
            "the stop carries the refusal's text: {message}"
        );
        assert_eq!(refuse_hits(id), before + 1);

        // The texts past the budget mid-walk: the getter stops too.
        let text = vec![b'x'; 61_440];
        let specs: Vec<FerroanJsonSpecifier> = (0..20)
            .map(|_| FerroanJsonSpecifier {
                kind: JSON_SPEC_STR,
                str_ptr: text.as_ptr(),
                str_len: text.len(),
                ..int_spec()
            })
            .collect();
        // SAFETY: the same contract as the call above; every block names the
        // one text buffer this test holds for the call.
        let status = unsafe {
            ferroan_json_get(
                JSON_GET_VALUE_TYPE,
                b"[1]".as_ptr(),
                3,
                specs.as_ptr(),
                20,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_THROW);
        assert_eq!(refuse_hits(id), before + 2);

        // At the charge exactly: the getter answers, and the counters stay.
        let specs: Vec<FerroanJsonSpecifier> = (0..max).map(|_| int_spec()).collect();
        // SAFETY: the same contract as the first call, with `max` blocks.
        let status = unsafe {
            ferroan_json_get(
                JSON_GET_VALUE,
                b"[1]".as_ptr(),
                3,
                specs.as_ptr(),
                i32::try_from(max).expect("a test count fits"),
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let _bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 2,
            "the charge at the budget is not a refusal"
        );
    }

    /// The two shim entries and the charge's derivation: the exports answer
    /// what the marshalling relies on, and the per-element charge is the sum
    /// of the copies the boundary makes per element.
    #[test]
    fn the_entries_export_reports_and_answers() {
        let _lock = crate::json::json_limit_test_lock();
        let id = ferroan_diag::SCRIPT_JSON_BYTES;
        let before = refuse_hits(id);

        // The check answers 1 at the charge and 0 past it, reporting only
        // the crossing.
        // SAFETY: the entry names no pointer; it is arithmetic and a diag
        // report on the values this test chooses.
        let at_charge = unsafe { ferroan_json_entries_ok(max_entries() as u64, 0) };
        assert_eq!(at_charge, 1);
        assert_eq!(
            refuse_hits(id),
            before,
            "the charge at the budget is silent"
        );
        // SAFETY: the same contract as the call above.
        let past_charge = unsafe { ferroan_json_entries_ok(max_entries() as u64 + 1, 0) };
        assert_eq!(past_charge, 0);
        assert_eq!(
            refuse_hits(id),
            before + 1,
            "the crossing reports script.json-bytes"
        );
        // SAFETY: the same contract as the call above.
        let text_past = unsafe { ferroan_json_entries_ok(0, crate::json::JSON_BUDGET + 1) };
        assert_eq!(text_past, 0);
        assert_eq!(refuse_hits(id), before + 2);
        // SAFETY: the same contract as the call above.
        let text_at = unsafe { ferroan_json_entries_ok(0, crate::json::JSON_BUDGET) };
        assert_eq!(text_at, 1);
        assert_eq!(refuse_hits(id), before + 2);

        // The invalid-block writer: the fixed JSON_INVALID text, and a null
        // slot an internal error without a write.
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len = 0usize;
        let mut out_cap = 0usize;
        // SAFETY: the slots are this test's writable buffers, and the written
        // block is read and freed exactly once below.
        let status = unsafe { ferroan_json_invalid(&mut out, &mut out_len, &mut out_cap) };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(
            bytes,
            crate::json::JSON_INVALID.as_bytes(),
            "the block is the pin's JSON_INVALID"
        );
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        // SAFETY: a null slot names no buffer; the entry writes nothing and
        // the length and capacity slots keep their initial values.
        let refused =
            unsafe { ferroan_json_invalid(std::ptr::null_mut(), &mut out_len, &mut out_cap) };
        assert_eq!(refused, JSON_INTERNAL);
        assert_eq!(refuse_hits(id), before + 2);
    }

    /// The charge's derivation on the 64-bit targets the repository builds:
    /// the per-element charge is the shim's block, the key slot and the
    /// specifier the call builds. The C++ `static_assert`s hold the two block
    /// sizes; this holds the Rust side and the sum.
    #[test]
    fn the_entry_charge_mirrors_the_copies() {
        assert_eq!(std::mem::size_of::<FerroanJsonSpecifier>(), 48);
        assert_eq!(std::mem::size_of::<FerroanJsonListValue>(), 48);
        assert_eq!(std::mem::size_of::<Option<String>>(), 24);
        assert_eq!(std::mem::size_of::<crate::json::SetSpecifier>(), 24);
        assert_eq!(std::mem::size_of::<crate::json::ListValue>(), 24);
        assert_eq!(std::mem::size_of::<crate::json::Specifier>(), 24);
        assert_eq!(
            (48 + 24 + 24) as u64,
            crate::json::JSON_ENTRY_BYTES,
            "the charge is the block plus the key slot plus the specifier"
        );
    }

    /// The self-review's finding at the post-merge tip: the document
    /// argument reached `transcode` before any bound fired, and the
    /// transcode allocates the whole document when it repairs the engine's
    /// surrogate bytes — the same charge-before-copy gap the entries charge
    /// closed for the lists. The setter and the getter now bound the
    /// document at the entry, ahead of the copy; `llJson2List` keeps the
    /// parse-level bound, because its answer for a past-budget document is
    /// the source itself. The sections pin the answers and the readouts,
    /// and — with a past-budget document whose tail the runtime cannot
    /// transcode — the order: without the entry bound the transcode fails
    /// on the tail and reports nothing, with it the refusal reports first.
    #[test]
    fn the_document_bound_precedes_the_copy() {
        let _lock = crate::json::json_limit_test_lock();
        let id = ferroan_diag::SCRIPT_JSON_BYTES;
        let big = vec![b'x'; (crate::json::JSON_BUDGET + 1) as usize];
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut out_len = 0usize;
        let mut out_cap = 0usize;
        let mut err = [0i8; 512];

        // The setter: the JSON_INVALID answer with the readout.
        let before = refuse_hits(id);
        // SAFETY: the document names `big`, the specifier list is empty,
        // `out`, `out_len`, `out_cap` and `err` are this test's writable
        // buffers, and the written block is read and freed exactly once.
        let status = unsafe {
            ferroan_json_set(
                big.as_ptr(),
                big.len(),
                std::ptr::null(),
                0,
                0,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR, "the refusal is an answer");
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(refuse_hits(id), before + 1, "the document bound reports");

        // The getter: the same JSON_INVALID answer its parse-level bound
        // answers, with the readout.
        let before = refuse_hits(id);
        // SAFETY: the same contract as the setter's call, `func` is the
        // value getter and the specifier list is empty.
        let status = unsafe {
            ferroan_json_get(
                JSON_GET_VALUE,
                big.as_ptr(),
                big.len(),
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR, "the refusal is an answer");
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(refuse_hits(id), before + 1, "the getter's bound reports");

        // `llJson2List` keeps the parse-level bound: the answer is the
        // one-item list of the source, and the readout is the parse's.
        let before = refuse_hits(id);
        let mut list_out: *mut FerroanJsonList = std::ptr::null_mut();
        // SAFETY: the document names `big`, `list_out` and `err` are this
        // test's writable buffers, and the list block is freed once below.
        let status = unsafe {
            ferroan_json_2_list(
                big.as_ptr(),
                big.len(),
                &mut list_out,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_LIST, "the answer is the one-item list");
        // SAFETY: the list block came from this call; it is read here and
        // freed exactly once below, and the element's text names bytes
        // inside it.
        unsafe {
            let list = &*list_out;
            assert_eq!(list.element_count, 1);
            let element = &*list.elements;
            assert_eq!(element.tag, JSON_ELEMENT_STR);
            let text = std::slice::from_raw_parts(element.str_ptr, element.str_len);
            assert_eq!(text, big.as_slice(), "the one item is the source");
        }
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_list_free(list_out) };
        assert_eq!(refuse_hits(id), before + 1, "the parse bound reports");

        // The order: a past-budget document the runtime cannot transcode.
        let mut broken = big.clone();
        broken.push(0xFF);
        let before = refuse_hits(id);
        // SAFETY: the same contract as the setter's first call, with the
        // document naming `broken`.
        let status = unsafe {
            ferroan_json_set(
                broken.as_ptr(),
                broken.len(),
                std::ptr::null(),
                0,
                0,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 1,
            "the bound reports ahead of the transcode's failure"
        );
        let before = refuse_hits(id);
        // SAFETY: the same contract as the getter's first call, with the
        // document naming `broken`.
        let status = unsafe {
            ferroan_json_get(
                JSON_GET_VALUE,
                broken.as_ptr(),
                broken.len(),
                std::ptr::null(),
                0,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(
            status, JSON_OK_STR,
            "the bound answers before the transcode fails"
        );
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, crate::json::JSON_INVALID.as_bytes());
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before + 1,
            "the getter's bound reports ahead"
        );

        // The guard lets an in-budget document through: the setter writes
        // the document it set, the getter reads the element it found, and
        // neither reports a refusal.
        let before = refuse_hits(id);
        let mut spec = int_spec();
        spec.int_value = 1;
        let specs = [spec];
        let value = b"5";
        // SAFETY: `specs` names the one block this test built, the document
        // and the value name their own bytes, `out`, `out_len`, `out_cap`
        // and `err` are this test's writable buffers, and the written block
        // is read and freed exactly once.
        let status = unsafe {
            ferroan_json_set(
                b"[1,2]".as_ptr(),
                5,
                specs.as_ptr(),
                1,
                1,
                value.as_ptr(),
                value.len(),
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, b"[1,5]", "the in-budget document sets");
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before,
            "the in-budget setter reports nothing"
        );

        let specs = [int_spec()];
        // SAFETY: the same contract, the document names its own bytes and
        // the written block is read and freed exactly once.
        let status = unsafe {
            ferroan_json_get(
                JSON_GET_VALUE,
                b"[7,8]".as_ptr(),
                5,
                specs.as_ptr(),
                1,
                &mut out,
                &mut out_len,
                &mut out_cap,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(status, JSON_OK_STR);
        // SAFETY: the block came from this call; it is read and freed once.
        let bytes = unsafe { std::slice::from_raw_parts(out, out_len).to_vec() };
        assert_eq!(bytes, b"7", "the in-budget getter reads the element");
        // SAFETY: the block came from this call and no other call frees it.
        unsafe { ferroan_json_free_string(out, out_len, out_cap) };
        assert_eq!(
            refuse_hits(id),
            before,
            "the in-budget getter reports nothing"
        );
    }

    #[test]
    fn one_chunk_returns_its_integer_on_the_script_thread() {
        let worker = ScriptThread::start().unwrap();
        let (value, ran_on) = worker.eval_thread(b"return 40 + 2").unwrap();
        assert_eq!(value, 42);
        assert_eq!(ran_on, worker.id());
        assert_ne!(ran_on, thread::current().id());
        let again = worker.eval(b"return 1").unwrap_err();
        assert!(again.to_string().contains("one chunk"));
    }

    #[test]
    fn a_chunk_that_does_not_return_an_integer_fails() {
        let worker = ScriptThread::start().unwrap();
        let error = worker.eval(b"return 'Script running'").unwrap_err();
        assert!(error.to_string().contains("integer"));
    }

    #[test]
    fn a_numeric_string_is_not_an_integer() {
        let worker = ScriptThread::start().unwrap();
        let error = worker.eval(b"return '42'").unwrap_err();
        assert!(error.to_string().contains("integer"));
    }

    #[test]
    fn a_fraction_is_not_an_integer() {
        let worker = ScriptThread::start().unwrap();
        let error = worker.eval(b"return 1.5").unwrap_err();
        assert!(error.to_string().contains("integer"));
    }

    #[test]
    fn an_out_of_range_number_is_not_an_integer() {
        let worker = ScriptThread::start().unwrap();
        let error = worker.eval(b"return 2147483648").unwrap_err();
        assert!(error.to_string().contains("integer"));
    }

    #[test]
    fn a_chunk_past_the_cap_is_refused() {
        let worker = ScriptThread::start().unwrap();
        let chunk = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = worker.eval(&chunk).unwrap_err();
        assert!(matches!(error, ExecError::Chunk));
        let mut thread = ScriptThread::start().unwrap();
        // An admitted request; the overlong source is what the boundary refuses.
        let memory = thread.memory_grow(MEMORY_LIMIT_BYTES, &chunk).unwrap_err();
        assert!(matches!(memory, ExecError::Chunk));
        thread.stop().unwrap();
    }

    #[test]
    fn default_scripts_say_script_running_on_channel_zero() {
        let lsl = include_bytes!("../../../fixtures/script-default/lsl.txt");
        let lua = include_bytes!("../../../fixtures/script-default/lua.txt");
        assert_eq!(
            sha256(lsl),
            include_str!("../../../fixtures/script-default/lsl.sha256").trim()
        );
        assert_eq!(
            sha256(lua),
            include_str!("../../../fixtures/script-default/lua.sha256").trim()
        );
        let worker = ScriptThread::start().unwrap();
        let (said, ran_on) = worker.run_script(lsl, true).unwrap();
        assert_eq!(ran_on, worker.id());
        assert_ne!(ran_on, thread::current().id());
        assert_eq!(said.channel, 0);
        assert_eq!(said.message, b"Script running");
        let (said, ran_on) = worker.run_script(lua, false).unwrap();
        assert_eq!(ran_on, worker.id());
        assert_ne!(ran_on, thread::current().id());
        assert_eq!(said.channel, 0);
        assert_eq!(said.message, b"Script running");
    }

    /// P4.F1.7 (Q341) strings against the Phlox recording (P4.19,
    /// `tools/script-oracle`): a real Phlox engine ran the same source and
    /// recorded every say in order, then its `TerminateWithError` killed the
    /// script at the last statement (an `iwSubStringIndex` past the end) and
    /// shouted the error on `DEBUG_CHANNEL`. The recorded says before that
    /// shout must come back byte for byte and in order, the shout itself is
    /// Phlox's and not the engine's, and the run's fault must carry the
    /// pin's exception wording.
    #[test]
    fn the_strings_match_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/strings.txt");
        // The digest is this set's own (`strings.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here.
        let digest = include_str!("../../../fixtures/script-oracle/strings.sha256");
        let script = include_str!("../../../fixtures/script-oracle/strings.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());

        let mut recorded_script = None;
        let mut says: Vec<(i32, Vec<u8>)> = Vec::new();
        let mut state = None;
        for line in text.lines() {
            let mut words = line.split(' ');
            match (words.next(), words.next()) {
                (Some("pin") | Some("engine") | Some("asset"), _) => {}
                (Some("script"), Some(hash)) => recorded_script = Some(hash.to_owned()),
                (Some("said"), Some(channel)) => {
                    let hex = words
                        .next()
                        .unwrap_or_else(|| panic!("said line without bytes: {line}"));
                    says.push((
                        channel
                            .parse()
                            .unwrap_or_else(|e| panic!("bad channel in {line}: {e}")),
                        unhex(hex),
                    ));
                }
                (Some("state"), Some(value)) => state = Some(value.to_owned()),
                (Some("queue"), _) => {}
                _ => panic!("unknown line in strings.txt: {line}"),
            }
        }
        assert_eq!(
            recorded_script.as_deref(),
            Some(sha256(script.as_bytes()).as_str()),
            "the recording is of a different source"
        );
        assert!(says.len() > 1, "the recording has no says");

        // The last say is Phlox's kill shout on DEBUG_CHANNEL, and its text
        // carries the pin's exception wording after "stopped: ".
        let (channel, last) = says.last().cloned().unwrap();
        assert_eq!(channel, i32::MAX, "the kill shout is not on DEBUG_CHANNEL");
        let shout = String::from_utf8(last).unwrap();
        let (_, wording) = shout
            .split_once("encountered a problem and was stopped: ")
            .unwrap_or_else(|| panic!("the kill shout carries no wording: {shout}"));
        assert_eq!(state.as_deref(), Some("Killed"));

        let worker = ScriptThread::start().unwrap();
        let run = worker.run_script_says(script.as_bytes(), true).unwrap();
        // The engine says everything the script said before the throw and
        // none of Phlox's kill shout.
        assert_eq!(run.says.len() + 1, says.len());
        for (want, got) in says.iter().zip(run.says.iter()) {
            assert_eq!(want.0, got.channel);
            assert_eq!(want.1, got.message);
        }
        let fault = run
            .fault
            .as_deref()
            .unwrap_or_else(|| panic!("the throw produced no fault"));
        assert!(
            fault.contains(wording),
            "the fault does not carry the pin's wording: {fault}"
        );
    }

    /// The Q341 review fix: `llReplaceSubString` at the count edges against
    /// the Phlox recording. The two counts beside `i32::MIN` replace every
    /// match, and the minimum count throws the pin's checked `Math.Abs`
    /// `OverflowException` after the empty-input checks and before the
    /// search — the pattern missing changes nothing — and the kill shout
    /// carries that wording.
    #[test]
    fn the_overflow_matches_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/overflow.txt");
        let script = include_str!("../../../fixtures/script-oracle/overflow.lsl");

        let mut recorded_script = None;
        let mut says: Vec<(i32, Vec<u8>)> = Vec::new();
        let mut state = None;
        for line in text.lines() {
            let mut words = line.split(' ');
            match (words.next(), words.next()) {
                (Some("pin") | Some("engine") | Some("asset"), _) => {}
                (Some("script"), Some(hash)) => recorded_script = Some(hash.to_owned()),
                (Some("said"), Some(channel)) => {
                    let hex = words
                        .next()
                        .unwrap_or_else(|| panic!("said line without bytes: {line}"));
                    says.push((
                        channel
                            .parse()
                            .unwrap_or_else(|e| panic!("bad channel in {line}: {e}")),
                        unhex(hex),
                    ));
                }
                (Some("state"), Some(value)) => state = Some(value.to_owned()),
                (Some("queue"), _) => {}
                _ => panic!("unknown line in overflow.txt: {line}"),
            }
        }
        assert_eq!(
            recorded_script.as_deref(),
            Some(sha256(script.as_bytes()).as_str()),
            "the recording is of a different source"
        );
        // Three says on channel 7 and the kill shout.
        assert_eq!(says.len(), 4, "the recording has four says");

        let (channel, last) = says.last().cloned().unwrap();
        assert_eq!(channel, i32::MAX, "the kill shout is not on DEBUG_CHANNEL");
        let shout = String::from_utf8(last).unwrap();
        let (_, wording) = shout
            .split_once("encountered a problem and was stopped: ")
            .unwrap_or_else(|| panic!("the kill shout carries no wording: {shout}"));
        assert_eq!(state.as_deref(), Some("Killed"));

        let worker = ScriptThread::start().unwrap();
        let run = worker.run_script_says(script.as_bytes(), true).unwrap();
        // The engine says everything the script said before the throw and
        // none of Phlox's kill shout.
        assert_eq!(run.says.len() + 1, says.len());
        for (want, got) in says.iter().zip(run.says.iter()) {
            assert_eq!(want.0, got.channel);
            assert_eq!(want.1, got.message);
        }
        let fault = run
            .fault
            .as_deref()
            .unwrap_or_else(|| panic!("the throw produced no fault"));
        assert!(
            fault.contains(wording),
            "the fault does not carry the pin's wording: {fault}"
        );
    }

    /// P4.F1.8 (Q342) base64 and URL against the Phlox recording (P4.19,
    /// `tools/script-oracle`): a real Phlox engine ran the same source on a
    /// frozen clock and recorded every say in order, the sleep each
    /// `llXorBase64Strings` wrote — the script still parked at +299 ms and
    /// running at +300 ms, three times over, because a later `ScriptSleep`
    /// replaces an earlier one instead of adding to it — then its
    /// `TerminateWithError` killed the script at the last statement (an
    /// `llXorBase64StringsCorrect` of a payload that decodes to `""`) and
    /// shouted the error on `DEBUG_CHANNEL`. The recorded says before that
    /// shout must come back byte for byte and in order, the run must have
    /// written the sleep the recording carries, the shout itself is Phlox's
    /// and not the engine's, and the run's fault must carry the pin's
    /// exception wording.
    #[test]
    fn the_base64_match_the_phlox_recording() {
        // The digest is this set's own (`base64.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here.
        let text = include_str!("../../../fixtures/script-oracle/base64.txt");
        let digest = include_str!("../../../fixtures/script-oracle/base64.sha256");
        let script = include_str!("../../../fixtures/script-oracle/base64.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());

        let mut recorded_script = None;
        let mut says: Vec<(i32, Vec<u8>)> = Vec::new();
        let mut sleeps: Vec<i32> = Vec::new();
        let mut parked_at_299 = false;
        let mut ran_at_300 = 0usize;
        let mut state = None;
        for line in text.lines() {
            let mut words = line.split(' ');
            match (words.next(), words.next()) {
                (Some("pin") | Some("engine") | Some("asset"), _) => {}
                (Some("script"), Some(hash)) => recorded_script = Some(hash.to_owned()),
                (Some("said"), Some(channel)) => {
                    let hex = words
                        .next()
                        .unwrap_or_else(|| panic!("said line without bytes: {line}"));
                    says.push((
                        channel
                            .parse()
                            .unwrap_or_else(|e| panic!("bad channel in {line}: {e}")),
                        unhex(hex),
                    ));
                }
                (Some("sleep"), Some(value)) => sleeps.push(
                    value
                        .parse()
                        .unwrap_or_else(|e| panic!("bad sleep in {line}: {e}")),
                ),
                (Some("wake299"), Some("asleep")) => parked_at_299 = true,
                (Some("wake300"), Some("ran")) => ran_at_300 += 1,
                (Some("state"), Some(value)) => state = Some(value.to_owned()),
                _ => panic!("unknown line in base64.txt: {line}"),
            }
        }
        assert_eq!(
            recorded_script.as_deref(),
            Some(sha256(script.as_bytes()).as_str()),
            "the recording is of a different source"
        );
        assert!(says.len() > 1, "the recording has no says");
        // Every sleep the recording carries is the same number, and each one
        // has its step: parked at +299 ms, running at +300 ms.
        assert!(!sleeps.is_empty(), "the recording has no sleeps");
        assert!(
            sleeps.windows(2).all(|pair| pair[0] == pair[1]),
            "the recorded sleeps differ: {sleeps:?}"
        );
        assert!(
            parked_at_299,
            "the recording does not prove the script stayed parked"
        );
        assert_eq!(ran_at_300, sleeps.len(), "a sleep has no 300 ms wake");

        // The last say is Phlox's kill shout on DEBUG_CHANNEL, and its text
        // carries the pin's exception wording after "stopped: ".
        let (channel, last) = says.last().cloned().unwrap();
        assert_eq!(channel, i32::MAX, "the kill shout is not on DEBUG_CHANNEL");
        let shout = String::from_utf8(last).unwrap();
        let (_, wording) = shout
            .split_once("encountered a problem and was stopped: ")
            .unwrap_or_else(|| panic!("the kill shout carries no wording: {shout}"));
        assert_eq!(state.as_deref(), Some("Killed"));

        let worker = ScriptThread::start().unwrap();
        let run = worker.run_script_says(script.as_bytes(), true).unwrap();
        // The engine says everything the script said before the throw and
        // none of Phlox's kill shout.
        assert_eq!(run.says.len() + 1, says.len());
        for (want, got) in says.iter().zip(run.says.iter()) {
            assert_eq!(want.0, got.channel);
            assert_eq!(want.1, got.message);
        }
        // The run wrote the sleep the recording carries; the last write wins.
        assert_eq!(
            run.sleep_ms,
            sleeps[sleeps.len() - 1],
            "the run did not write the recorded sleep"
        );
        let fault = run
            .fault
            .as_deref()
            .unwrap_or_else(|| panic!("the throw produced no fault"));
        assert!(
            fault.contains(wording),
            "the fault does not carry the pin's wording: {fault}"
        );
    }

    fn unhex(hex: &str) -> Vec<u8> {
        assert!(hex.len().is_multiple_of(2), "odd hex: {hex}");
        (0..hex.len() / 2)
            .map(|i| {
                u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
                    .unwrap_or_else(|e| panic!("bad hex {hex}: {e}"))
            })
            .collect()
    }

    #[test]
    fn a_running_script_reads_the_memory_limit_as_an_integer() {
        // Pin values from the oracle header, not from this executor.
        let header = include_str!("../../../fixtures/script-memory/header.txt");
        let limit = field(header, "limit");
        let same = field(header, "same");
        let other = field(header, "other");
        let worker = ScriptThread::start().unwrap();

        // The LSL integer compares equal to the literal, casts to a string
        // without a fraction, and serves as a chat channel.
        let lsl = format!(
            "default{{state_entry(){{\
             if (llGetMemoryLimit() == {limit} && llSetMemoryLimit({limit}) == {same} \
             && llSetMemoryLimit({below}) == {other}) \
             llSay(llGetMemoryLimit(), (string)llGetMemoryLimit()); \
             else llSay(1, \"mismatch\");}}}}",
            below = limit - 1,
        );
        let (said, _) = worker.run_script(lsl.as_bytes(), true).unwrap();
        assert_eq!(said.channel, limit);
        assert_eq!(said.message, limit.to_string().as_bytes());

        let lua = format!(
            "ll.Say(ll.GetMemoryLimit(), \
             if ll.GetMemoryLimit() == {limit} and ll.SetMemoryLimit({limit}) == {same} \
             and ll.SetMemoryLimit({below}) == {other} then \"limit\" else \"mismatch\")",
            below = limit - 1,
        );
        let (said, _) = worker.run_script(lua.as_bytes(), false).unwrap();
        assert_eq!(said.channel, limit);
        assert_eq!(said.message, b"limit");
    }

    /// Q255: a memory grow request past the pin's limit is refused before the
    /// native memory call. The limit is the pin's: `tools/memory-oracle`
    /// records it in `fixtures/script-memory/header.txt` at Pin10. A request
    /// at the limit is admitted; one byte past it is not. The refused request
    /// starts no thread and allocates nothing.
    #[test]
    fn an_oversize_memory_grow_is_refused_before_the_native_call() {
        let header = include_str!("../../../fixtures/script-memory/header.txt");
        let limit = field(header, "limit");
        assert_eq!(u64::try_from(limit).unwrap(), MEMORY_LIMIT_BYTES);
        assert!(admit_memory_grow(MEMORY_LIMIT_BYTES).is_ok());
        assert!(admit_memory_grow(MEMORY_LIMIT_BYTES - 1).is_ok());
        let error = admit_memory_grow(MEMORY_LIMIT_BYTES + 1).unwrap_err();
        assert!(matches!(error, ExecError::Memory), "{error}");
        let error = admit_memory_grow(u64::MAX).unwrap_err();
        assert!(matches!(error, ExecError::Memory), "{error}");
    }

    /// Q255 review fix: the requested size is carried through to the boundary
    /// operation, where it is enforced. An excessive request is refused with
    /// the admission error before the native memory call, and the same request
    /// at the limit is admitted and runs the pin's resize probe. The expected
    /// `limit`, `grew` and `kept` come from `fixtures/script-memory/header.txt`,
    /// the pin's C# oracle, not from decoding the request here.
    #[test]
    fn the_memory_grow_boundary_enforces_the_request_before_the_native_call() {
        let header = include_str!("../../../fixtures/script-memory/header.txt");
        let limit = field(header, "limit");
        assert_eq!(u64::try_from(limit).unwrap(), MEMORY_LIMIT_BYTES);
        let grow_src = include_bytes!("../../../fixtures/script-memory/grow.lua");
        let mut thread = ScriptThread::start().unwrap();
        // An excessive request is refused with the admission error. The Memory
        // variant is produced only by `admit_memory_grow`, so the native shim
        // never ran for it. The entry refuses before a slot or a copy; the
        // boundary operation refuses again before the native call.
        let error = thread
            .memory_grow(MEMORY_LIMIT_BYTES + 1, grow_src)
            .unwrap_err();
        assert!(matches!(error, ExecError::Memory), "{error}");
        let error = thread.memory_grow(u64::MAX, grow_src).unwrap_err();
        assert!(matches!(error, ExecError::Memory), "{error}");
        // The same request one byte under the limit is admitted: the boundary
        // runs the probe and the result matches the pin's recording.
        let grow = thread
            .memory_grow(MEMORY_LIMIT_BYTES - 1, grow_src)
            .unwrap();
        assert_eq!(grow.limit, limit);
        assert_eq!(grow.grew, field(header, "grew"));
        assert_eq!(grow.kept, field(header, "kept"));
        thread.stop().unwrap();
    }

    /// Q255: a non-finite float argument never reaches the native call. The
    /// account stores what the last frame posted, and `run_script` hands that
    /// pair to the engine. A NaN or an infinity in either float is refused
    /// here, on `script.clock-finite`, before the native call. A finite pair,
    /// including 0 and a negative value the pin stores, still runs.
    #[test]
    fn a_non_finite_clock_is_refused_before_the_native_call() {
        let source = include_bytes!("../../../fixtures/script-default/lsl.txt");
        let thread = ScriptThread::start().unwrap();
        thread.end_scene_frame(f32::NAN).unwrap();
        let error = thread.run_script(source, true).unwrap_err();
        assert!(matches!(error, ExecError::Clock), "{error}");
        thread
            .end_frame(crate::RegionClock {
                sim_fps: f32::INFINITY,
                time_dilation: 1.0,
            })
            .unwrap();
        let error = thread.run_script(source, true).unwrap_err();
        assert!(matches!(error, ExecError::Clock), "{error}");
        thread
            .end_frame(crate::RegionClock {
                sim_fps: 45.0,
                time_dilation: 1.0,
            })
            .unwrap();
        let (said, _) = thread.run_script(source, true).unwrap();
        assert_eq!(said.channel, 0);
        assert_eq!(said.message, b"Script running");
    }

    #[test]
    fn a_source_past_the_cap_is_refused() {
        let source = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = run_script(&source, true, crate::RegionClock::default()).unwrap_err();
        assert!(matches!(error, ExecError::Chunk));
    }

    /// The say-list refusal reports the cap that tripped, not one number for
    /// both: the line cap reads one more than the cap, the byte cap the
    /// message-byte total that crossed it. Both leave the `script.say-list`
    /// refusal in ferroan-diag.
    fn assert_say_list_refused(error: ExecError, configured: u64, observed: u64) {
        let ExecError::SayList {
            configured: got_configured,
            observed: got_observed,
        } = error
        else {
            panic!("the run did not refuse on the say-list cap: {error:?}");
        };
        assert_eq!(got_configured, configured);
        assert_eq!(got_observed, observed);
        assert!(
            ferroan_diag::metrics().lines().any(|line| line.starts_with(
                "ferroan_limit_hits_total{limit=\"script.say-list\",action=\"refuse\"}"
            )),
            "the say-list refusal is not in the metrics"
        );
    }

    #[test]
    fn a_run_past_the_line_cap_is_refused() {
        // 300 says against the 256-line cap: the 257th say crosses it, the
        // script runs to the end, and the run stops at 256 recorded lines.
        let source = b"for i = 1, 300 do ll.Say(7, \"line \" .. i) end";
        let error = run_script_says(source, false, crate::RegionClock::default()).unwrap_err();
        assert_say_list_refused(error, SAY_LIST_COUNT, SAY_LIST_COUNT + 1);
    }

    #[test]
    fn a_run_past_the_byte_cap_is_refused() {
        // One 60,000-byte string held in a local and said 20 times: the VM's
        // memory limit bounds what a script holds, while the record's byte
        // cap counts every recorded message. The 17 recorded says carry
        // 1,020,000 bytes; the 18th would take the total past 1,048,576, so
        // the run stops at 17 lines with the byte total the cap refused —
        // not the line count, which is far under its cap.
        let source = b"local big = string.rep(\"a\", 60000)\nfor i = 1, 20 do ll.Say(7, big) end";
        let error = run_script_says(source, false, crate::RegionClock::default()).unwrap_err();
        assert_say_list_refused(error, SAY_LIST_BYTES, 1_080_000);
    }

    /// The `script.replace-chars` bound through the real path: a script
    /// driving the match-count-times-replacement product of two strings the
    /// VM's memory limit allows is refused before the result is built, the
    /// run dies with the refusal text, and the limit leaves its readout in
    /// ferroan-diag. The pin builds the same result with no cap
    /// (`LSLSystemAPI.cs` 15681-15731), so no recording carries this
    /// refusal; the bound is Ferroan's own.
    #[test]
    fn a_replace_past_the_output_cap_is_refused() {
        // The review's shape: two 40,000-unit strings — 80,000 bytes, well
        // under the VM's 131,072-byte memory limit — drive 40,000 hits of a
        // 40,000-unit replacement, 1.6 billion units, past the 1,048,576
        // cap. The refused call says nothing, and the fault carries the
        // limit id.
        // The refusal counter is process-global: the entry test in
        // `functions` asserts a delta on it, and this refusal must not
        // land inside that read, so both hold the one lock.
        let _refusal_lock = crate::hold_replace_refusal_lock();
        let source = b"local s = string.rep(\"a\", 40000)\n\
                       local r = string.rep(\"b\", 40000)\n\
                       ll.Say(7, ll.ReplaceSubString(s, \"a\", r, 0))";
        let run = run_script_says(source, false, crate::RegionClock::default()).unwrap();
        assert!(run.says.is_empty(), "the refused call said nothing");
        let fault = run.fault.expect("the refused call stopped the run");
        assert!(
            fault.contains("script.replace-chars"),
            "the fault does not name the limit: {fault}"
        );
        assert!(
            ferroan_diag::metrics().lines().any(|line| line.starts_with(
                "ferroan_limit_hits_total{limit=\"script.replace-chars\",action=\"refuse\"}"
            )),
            "the replace refusal is not in the metrics"
        );
    }

    /// The `script.replace-chars` bound on `osStringReplace` through the real
    /// path, the way the test above pins `llReplaceSubString`: the refusal is
    /// Ferroan's own (the pin builds the result with no cap,
    /// `LSLSystemAPI.cs` 12541-12546), and the run dies with the refusal text
    /// carrying this function's own name and the limit id. No recording carries
    /// this refusal, so the function name in the fault is what goes red if the
    /// wording or the limit id drifts.
    #[test]
    fn an_os_string_replace_past_the_output_cap_is_refused() {
        // Two 2,000-unit strings (4,000 bytes, well under the VM's
        // 131,072-byte memory limit) drive 2,000 hits of a 2,000-unit
        // replacement, 4,000,000 units, past the 1,048,576 cap. The body
        // computes that length before it grows anything, so the refused call
        // says nothing and the fault carries the wording and the limit id.
        // The refusal counter is process-global and the entry test in
        // `functions` asserts a delta on it, so this refusal holds the one
        // lock the test above does; no metric is asserted here, because the
        // line is shared with that test's and presence would be vacuous.
        let _refusal_lock = crate::hold_replace_refusal_lock();
        let source = b"local s = string.rep(\"a\", 2000)\n\
                       local r = string.rep(\"y\", 2000)\n\
                       ll.Say(7, ossl.osStringReplace(s, \"a\", r))";
        let run = run_script_says(source, false, crate::RegionClock::default()).unwrap();
        assert!(run.says.is_empty(), "the refused call said nothing");
        let fault = run.fault.expect("the refused call stopped the run");
        assert!(
            fault.contains("osStringReplace: the result would be"),
            "the fault is not osStringReplace's refusal: {fault}"
        );
        assert!(
            fault.contains("script.replace-chars"),
            "the fault does not name the limit: {fault}"
        );
    }

    /// The `script.replace-chars` bound on `iwReplaceString` through the real
    /// path, as above. Its own guard answers the original when the pattern or
    /// the replacement runs past 1024 units (`LSLSystemAPI.cs` 15678), so the
    /// drive under the cap uses a 1,024-unit replacement, allowed because the
    /// guard is strict, and 2,000 hits of it, 2,048,000 units, past the
    /// 1,048,576 cap. The fault carries this function's wording.
    #[test]
    fn an_iw_replace_string_past_the_output_cap_is_refused() {
        // string.rep("a", 2000) is 2,000 bytes and the 1,024-unit replacement
        // 1,024, both well under the VM's 131,072-byte memory limit; 2,000 hits
        // of it are 2,048,000 units, past the cap, and the body computes that
        // before it grows anything. The lock and the no-metric-assertion rule
        // are the test above's.
        let _refusal_lock = crate::hold_replace_refusal_lock();
        let source = b"local s = string.rep(\"a\", 2000)\n\
                       local r = string.rep(\"y\", 1024)\n\
                       ll.Say(7, iw.ReplaceString(s, \"a\", r))";
        let run = run_script_says(source, false, crate::RegionClock::default()).unwrap();
        assert!(run.says.is_empty(), "the refused call said nothing");
        let fault = run.fault.expect("the refused call stopped the run");
        assert!(
            fault.contains("iwReplaceString: the result would be"),
            "the fault is not iwReplaceString's refusal: {fault}"
        );
        assert!(
            fault.contains("script.replace-chars"),
            "the fault does not name the limit: {fault}"
        );
    }

    /// A push the VM refuses must release its block (the review's leak).
    /// The result is 200 hits of an 800-unit replacement: 160,000 units,
    /// under the port's own cap and over the VM's 131,072-byte limit, so
    /// the engine refuses the single allocation before it is copied — the
    /// memory callback rejects an allocation larger than the whole limit,
    /// interned or not. The script dies with the engine's memory-error
    /// text, the say before it is kept, and the Rust-owned block is freed
    /// on the refusal path too: the in-flight count returns to its
    /// baseline. One leaked block per refused push would move the count by
    /// the number of pushes, which outweighs any transient in-flight
    /// block of another test's script.
    #[test]
    fn a_push_the_memory_limit_refuses_releases_its_block() {
        let source = b"ll.Say(7, \"before\")\n\
                       local src = string.rep(\"a\", 200)\n\
                       local rep = string.rep(\"b\", 800)\n\
                       local out = ll.ReplaceSubString(src, \"a\", rep, 0)\n\
                       ll.Say(7, \"after\")";
        let pushes = 32u64;
        let before = pure_blocks_in_flight();
        for _ in 0..pushes {
            let run = run_script_says(source, false, crate::RegionClock::default()).unwrap();
            assert_eq!(run.says.len(), 1, "only the say before the refused push");
            assert_eq!(run.says[0].channel, 7);
            assert_eq!(run.says[0].message, b"before");
            let fault = run.fault.expect("the refused push stopped the run");
            assert!(
                fault.contains("not enough memory"),
                "the fault is not the engine's memory error: {fault}"
            );
        }
        let after = pure_blocks_in_flight();
        let delta =
            i64::try_from(after).unwrap_or(i64::MAX) - i64::try_from(before).unwrap_or(i64::MAX);
        assert!(
            delta < 8,
            "refused pushes leaked blocks: {before} in flight, {after} after {pushes} pushes"
        );
    }

    /// The closure push the VM refuses must leave no block behind (the
    /// review's narrower leak window): the closure goes on before the Rust
    /// call, so a script at its memory limit dies on the push with nothing
    /// Rust-owned in existence. The script fills its heap with a string
    /// that leaves the closure's allocation over the limit, then calls a
    /// string-returning pure function: the run dies with the engine's
    /// memory error, the says before it are kept, and the in-flight count
    /// returns to its baseline. N is the middle of the window a scan found
    /// for this source: 128448 and below the whole run succeeds, 128490
    /// and above `string.rep` itself is refused, and between them (the
    /// scan's 128450 to 128488) the closure push is the refusal — the
    /// scan ran three times with the same bounds. With the old order the
    /// block was allocated before the refused push and every run leaked
    /// one, which moves the count by the number of pushes.
    ///
    /// The say between `string.rep` and the pure call is the window
    /// detector: the refusal point is not otherwise observable — a run
    /// refused at `string.rep` faults with the same engine error and holds
    /// no block either — so without it a platform whose accounting moves
    /// the window would pass this test with the old order restored and the
    /// closure order untested. The missing say fails the test instead.
    #[test]
    fn a_refused_closure_push_holds_no_block() {
        let source = b"ll.Say(7, \"before\")\n\
                       local big = string.rep(\"a\", 128468)\n\
                       ll.Say(7, \"mid\")\n\
                       local out = ll.ToUpper(\"x\")\n\
                       ll.Say(7, \"after\")";
        let pushes = 32u64;
        let before = pure_blocks_in_flight();
        for _ in 0..pushes {
            let run = run_script_says(source, false, crate::RegionClock::default()).unwrap();
            assert_eq!(
                run.says.len(),
                2,
                "the say before the pure call is kept; the refusal reached it only when \
                 `string.rep` succeeded — a missing \"mid\" means the refusal window moved \
                 and this run proves nothing about the closure order"
            );
            assert_eq!(run.says[0].channel, 7);
            assert_eq!(run.says[0].message, b"before");
            assert_eq!(run.says[1].message, b"mid");
            let fault = run.fault.expect("the refused push stopped the run");
            assert!(
                fault.contains("not enough memory"),
                "the fault is not the engine's memory error: {fault}"
            );
        }
        let after = pure_blocks_in_flight();
        let delta =
            i64::try_from(after).unwrap_or(i64::MAX) - i64::try_from(before).unwrap_or(i64::MAX);
        assert!(
            delta < 8,
            "refused closure pushes held blocks: {before} in flight, {after} after {pushes} pushes"
        );
    }

    /// The scene answer block lifecycle (Q432c): an answer that materializes
    /// a block — text, key or list — raises the in-flight count, and the
    /// free the shim runs after its push (on the push's success and on the
    /// VM's refusal of it both, the `scene_invoke` guard) returns it to the
    /// baseline and zeroes the slot. This is the Rust half of that guard:
    /// the shipped scene bindings answer a vector and void, which cross
    /// inline, so the text, key and list paths — what a later G12 row's
    /// markers generate against — are exercised here on the encode and free
    /// themselves. No other test of this binary makes a scene call, so the
    /// baseline is stable for the strict per-answer compares.
    #[test]
    fn a_scene_answer_block_returns_to_the_baseline_when_freed() {
        // (the answer, the status it answers, the blocks it materializes)
        let answers: Vec<(SceneValue, c_int, u64)> = vec![
            (SceneValue::Void, SCENE_VOID, 0),
            (SceneValue::Int(4), SCENE_INT, 0),
            (SceneValue::Float(1.5), SCENE_FLOAT, 0),
            (SceneValue::Vector([1.0, 2.0, 3.0]), SCENE_VECTOR, 0),
            (
                SceneValue::Rotation([0.0, 0.0, 0.0, 1.0]),
                SCENE_ROTATION,
                0,
            ),
            (SceneValue::Text(b"hello".to_vec()), SCENE_TEXT, 1),
            (SceneValue::Key(b"0123456789abcdef".to_vec()), SCENE_KEY, 1),
            (
                SceneValue::List(vec![
                    ListValue::Int(7),
                    ListValue::Text(b"inner".to_vec()),
                    ListValue::List(vec![ListValue::Float(1.5), ListValue::Null]),
                ]),
                SCENE_LIST,
                1,
            ),
        ];
        let baseline = scene_blocks_in_flight();
        for (answer, status, blocks) in answers {
            // The answer's bytes, kept because the answer moves into the
            // encode below.
            let want = match &answer {
                SceneValue::Text(bytes) | SceneValue::Key(bytes) => Some(bytes.clone()),
                _ => None,
            };
            let mut result = FerroanSceneResult {
                integer: 0,
                number: 0.0,
                vector: [0.0; 3],
                quaternion: [0.0; 4],
                text_ptr: ptr::null_mut(),
                text_len: 0,
                text_cap: 0,
                list: ptr::null_mut(),
                sleep_ms: 0,
                shout_ptr: ptr::null_mut(),
                shout_len: 0,
                shout_cap: 0,
            };
            let mut err = [0 as c_char; 512];
            let got = encode_scene_result(answer, &mut result, err.as_mut_ptr(), err.len());
            assert_eq!(got, status, "the answer's status is not its kind");
            assert_eq!(
                scene_blocks_in_flight(),
                baseline + blocks,
                "the materialized answer does not hold its block"
            );
            // SAFETY: `result` is the slot this call just wrote; the test
            // owns its blocks and reads them before the free, exactly as the
            // shim does after its push.
            unsafe {
                if let Some(want) = &want {
                    assert_eq!(result.text_len, want.len());
                    assert!(!result.text_ptr.is_null());
                    let bytes = std::slice::from_raw_parts(result.text_ptr, result.text_len);
                    assert_eq!(bytes, want.as_slice());
                }
                if status == SCENE_LIST {
                    let list = &*result.list;
                    // The flat preorder: 7, "inner", the nested list, then
                    // the nested list's own elements.
                    assert_eq!(list.top_count, 3);
                    assert_eq!(list.element_count, 5);
                    assert_eq!((*list.elements).kind, SCENE_KIND_INTEGER);
                    let text = &*list.elements.add(1);
                    assert_eq!(text.kind, SCENE_KIND_STRING);
                    // The text element's pointer names its bytes of the
                    // strings block, which the boxed list outlives.
                    let bytes = std::slice::from_raw_parts(text.text_ptr, text.text_len);
                    assert_eq!(bytes, b"inner".as_slice());
                    let nested = &*list.elements.add(2);
                    assert_eq!(nested.kind, SCENE_KIND_LIST);
                    assert_eq!(nested.child_count, 2);
                    assert_eq!((*list.elements.add(3)).kind, SCENE_KIND_FLOATINGPOINT);
                    assert_eq!((*list.elements.add(4)).kind, SCENE_KIND_NULL);
                }
                ferroan_scene_free_result(&mut result);
            }
            assert_eq!(
                scene_blocks_in_flight(),
                baseline,
                "the freed answer left its block in flight"
            );
            assert!(result.text_ptr.is_null() && result.list.is_null());
            assert_eq!(result.text_len, 0);
            assert_eq!(result.text_cap, 0);
        }
    }

    /// A key answer past the byte cap (`script.scene-key-bytes`) is reported
    /// and answered internal: no block is materialized for it, and the
    /// refusal's text is written to the error slot.
    #[test]
    fn a_key_answer_past_its_cap_materializes_no_block() {
        let baseline = scene_blocks_in_flight();
        let mut result = FerroanSceneResult {
            integer: 0,
            number: 0.0,
            vector: [0.0; 3],
            quaternion: [0.0; 4],
            text_ptr: ptr::null_mut(),
            text_len: 0,
            text_cap: 0,
            list: ptr::null_mut(),
            sleep_ms: 0,
            shout_ptr: ptr::null_mut(),
            shout_len: 0,
            shout_cap: 0,
        };
        let mut err = [0 as c_char; 512];
        let over = vec![
            b'k';
            usize::try_from(crate::scene::SCENE_KEY_BYTES + 1)
                .expect("the cap fits a usize")
        ];
        let got = encode_scene_result(
            SceneValue::Key(over),
            &mut result,
            err.as_mut_ptr(),
            err.len(),
        );
        assert_eq!(got, SCENE_INTERNAL);
        assert_eq!(scene_blocks_in_flight(), baseline);
        // SAFETY: `err` is this test's own 512-byte buffer, and
        // `encode_scene_result` wrote the refusal's NUL-terminated text
        // within its capacity above, so the pointer names valid bytes of
        // the buffer for the whole read; the test thread owns the buffer
        // and nothing else reaches it.
        let text = unsafe {
            std::ffi::CStr::from_ptr(err.as_ptr())
                .to_str()
                .expect("the error slot is valid UTF-8")
        };
        assert!(
            text.contains("key past its byte cap"),
            "the refusal's text is not the cap's: {text}"
        );
    }

    /// A zeroed argument block: every count zero and every pointer null,
    /// the shape the shim's readers leave when a call carries nothing.
    fn args_block() -> FerroanSceneArgs {
        FerroanSceneArgs {
            text_ptr: [ptr::null(); 4],
            text_len: [0; 4],
            text_count: 0,
            ints: [0; 5],
            int_count: 0,
            floats: [0.0; 3],
            float_count: 0,
            vectors: [[0.0; 3]; 2],
            vector_count: 0,
            rotations: [[0.0; 4]; 2],
            rotation_count: 0,
            lists: [ptr::null(); 2],
            list_slots: [0; 2],
            list_tops: [0; 2],
            list_count: 0,
        }
    }

    /// The list argument's decode path — the same `decode_scene_args` the
    /// scene arm runs over the slot the shim's walk fills — on the shapes
    /// the boundary can produce and the malformed shapes it cannot: a
    /// nested list in preorder with a text element's bytes, an empty list,
    /// a null pointer with slots to show and a kind outside the engine's
    /// numbers. No shipped binding carries a list yet (the G12 rows ahead
    /// do, and the first of them drives this through a script), so this is
    /// the executor-level entry the Rust half of the marshalling can have
    /// until then; the shim's own walk and push stay the recorded gap
    /// (docs/found/Q432c.md, D181's Notes).
    #[test]
    fn a_list_argument_decodes_the_way_the_shim_fills_it() {
        let element = |kind: c_int| FerroanSceneElement {
            kind,
            int_value: 0,
            float_value: 0.0,
            components: [0.0; 4],
            text_ptr: ptr::null(),
            text_len: 0,
            child_count: 0,
            child_span: 0,
        };
        // The flat preorder of [7, [2.5, null], "text"]: the child list
        // names its two children one slot ahead, and the text's bytes ride
        // beside the array, as the shim's walk leaves them.
        let text = b"text".to_vec();
        let mut elements = [
            element(SCENE_KIND_INTEGER),
            element(SCENE_KIND_LIST),
            element(SCENE_KIND_FLOATINGPOINT),
            element(SCENE_KIND_NULL),
            element(SCENE_KIND_STRING),
        ];
        elements[0].int_value = 7;
        elements[1].child_count = 2;
        elements[1].child_span = 2;
        elements[2].float_value = 2.5;
        elements[4].text_ptr = text.as_ptr();
        elements[4].text_len = text.len();
        let mut args = args_block();
        args.lists[0] = elements.as_ptr();
        args.list_slots[0] = elements.len();
        args.list_tops[0] = 3;
        args.list_count = 1;
        let decoded = decode_scene_args(&args).expect("the slot is well formed");
        assert_eq!(
            decoded.lists,
            vec![vec![
                ListValue::Int(7),
                ListValue::List(vec![ListValue::Float(2.5), ListValue::Null]),
                ListValue::Text(text.clone()),
            ]],
            "the nested list does not decode the way the preorder names"
        );
        // The empty list: the shim's arena holds no element, its pointer is
        // null and its slots say so.
        let mut args = args_block();
        args.list_count = 1;
        let decoded = decode_scene_args(&args).expect("the empty list is well formed");
        assert_eq!(
            decoded.lists,
            vec![vec![]],
            "the empty list did not decode empty"
        );
        // A null pointer with slots to show is the malformed shape a charged
        // walk cannot produce.
        let mut args = args_block();
        args.list_slots[0] = 3;
        args.list_tops[0] = 1;
        args.list_count = 1;
        let error = decode_scene_args(&args).expect_err("the slot is malformed");
        assert!(error.contains("malformed"), "{error}");
        // A kind outside the engine's numbers is the same shape one level
        // down: the walk cannot produce it, and the decode refuses it.
        let elements = [element(99)];
        let mut args = args_block();
        args.lists[0] = elements.as_ptr();
        args.list_slots[0] = 1;
        args.list_tops[0] = 1;
        args.list_count = 1;
        let error = decode_scene_args(&args).expect_err("the kind is impossible");
        assert!(error.contains("kind the engine does not have"), "{error}");
    }

    /// The no-host refusal (D181): a script the region did not start on a
    /// part — an eval, a quanta session, a restored script until P4.27c
    /// wires its routing — runs with no scene context installed, and the
    /// entry refuses its scene call with its own text and the internal
    /// status rather than answering from nowhere. The refusal is
    /// script-visible, so it carries this test's own check: the text exact,
    /// the status the internal one, the slot untouched and no block held.
    #[test]
    fn a_scene_call_without_a_context_is_refused_with_its_own_text() {
        let baseline = scene_blocks_in_flight();
        let args = args_block();
        let mut result = FerroanSceneResult {
            integer: 0,
            number: 0.0,
            vector: [0.0; 3],
            quaternion: [0.0; 4],
            text_ptr: ptr::null_mut(),
            text_len: 0,
            text_cap: 0,
            list: ptr::null_mut(),
            sleep_ms: 0,
            shout_ptr: ptr::null_mut(),
            shout_len: 0,
            shout_cap: 0,
        };
        let mut err = [0 as c_char; 512];
        // SAFETY: this test thread installs no scene context, which is the
        // state the refusal answers, and `args`, `result` and `err` are this
        // test's own blocks, alive for the whole call; the entry reads
        // nothing else the test does not own.
        let status = unsafe {
            ferroan_scene_call(
                crate::scene_ids::SCENE_GET_SCALE,
                &args,
                // The memory sample the shim reads at the call (Q772); this
                // test's point is the refused context, so the sample is the
                // zero a state with no script gives and nothing reads it.
                0,
                &mut result,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(
            status, SCENE_INTERNAL,
            "the refusal is not the internal status"
        );
        // SAFETY: `write_err` NUL-terminated the refusal's text within the
        // buffer's capacity, and nothing else reaches the buffer; this test
        // thread owns it.
        let text = unsafe {
            std::ffi::CStr::from_ptr(err.as_ptr())
                .to_str()
                .expect("the error slot is valid UTF-8")
        };
        assert_eq!(
            text,
            "scene call without a host: the script is not a region script"
        );
        assert_eq!(
            scene_blocks_in_flight(),
            baseline,
            "the refusal held a block"
        );
        assert!(result.text_ptr.is_null() && result.list.is_null());
    }

    /// The scene list arena registry returns to its baseline on the no-host
    /// refusal after a successful walk (D181's Notes, the registry Q505
    /// settled): the trampoline registers the arena, the walk fills it, the
    /// Rust entry refuses the call with no scene context installed, and
    /// `scene_invoke`'s raise drains the registry before its `luaL_error`
    /// longjmps — a longjmp across the arenas skips their destructors. The
    /// say before the call is the window detector: without it, a run refused
    /// earlier — at compile, at the walk's own budget — would fault with a
    /// different text and prove nothing about this drain. The mutation that
    /// proves this test is the default branch's `scene_arena_drain()` in
    /// `scene_invoke`: without it the arena stays registered and the count
    /// moves by one per run.
    #[test]
    fn a_refused_scene_call_drains_the_list_arenas() {
        let source = b"default {\n\
                         state_entry() {\n\
                             llSay(0, \"before\");\n\
                             llParticleSystem([1, 2]);\n\
                             llSay(0, \"after\");\n\
                         }\n\
                     }";
        let baseline = scene_arenas_in_flight();
        let run = run_script_says(source, true, crate::RegionClock::default()).unwrap();
        assert_eq!(
            run.says.len(),
            1,
            "the say before the scene call is kept; a missing \"before\" means the run \
             never reached the call, and this proves nothing about the drain"
        );
        assert_eq!(run.says[0].message, b"before");
        let fault = run.fault.expect("the no-host refusal stopped the run");
        assert!(
            fault.contains("scene call without a host"),
            "the fault is not the no-host refusal: {fault}"
        );
        assert_eq!(
            scene_arenas_in_flight(),
            baseline,
            "the refused call left its walk's arena registered"
        );
    }

    /// The walk's own budget refusals drain the registry at the refusal site
    /// (`scene_list_refuse`): the argument list is depth 0, every nested
    /// list is charged at its own depth, and the depth past the cap of 16
    /// (`script.scene-list-depth`) is refused at the element that crosses —
    /// after the arena holds every element the walk read before it. The
    /// nesting is charged at the entry, so the innermost empty list still
    /// crosses at its own depth: seventeen nested lists are eighteen
    /// brackets. The LSL compiler refuses list nesting outright ("Lists may
    /// not contain other lists" — the language's lists are flat), so the
    /// depth surface is the Luau environment, where a table is a list in the
    /// walk (`LUA_TTABLE` is `LST_LIST`) and tables nest. The mutation that
    /// proves this test is the drain in `scene_list_refuse`: without it the
    /// refused run leaves the arena the walk built registered.
    #[test]
    fn a_depth_refused_scene_list_drains_the_arenas() {
        let mut source = String::from("ll.ParticleSystem(");
        source.push_str(&"{".repeat(18));
        source.push_str(&"}".repeat(18));
        source.push(')');
        let baseline = scene_arenas_in_flight();
        let run = run_script_says(source.as_bytes(), false, crate::RegionClock::default());
        let run = match run {
            Ok(run) => run,
            // A compile refusal here would fail the test: the refusal this
            // test proves is the walk's budget, and a compile refusal never
            // reaches it.
            Err(error) => panic!("the depth-nested list did not compile: {error:?}"),
        };
        let fault = run.fault.expect("the depth refusal stopped the run");
        assert!(
            fault.contains("past its budget"),
            "the fault is not the walk's budget refusal: {fault}"
        );
        assert_eq!(
            scene_arenas_in_flight(),
            baseline,
            "the refused walk left its arena registered"
        );
    }

    /// Q432d's widened pure grammar on the two-list shape the scene path
    /// already carries: `osDrawPolygon`'s x list walks into its registered
    /// arena, the y list's walk crosses the depth cap, and the refusal
    /// drains the registry before it raises — freeing the first argument's
    /// built arena with the second's (D181's first surface on the pure
    /// path), and the fault names the pure path through the shared walk's
    /// own `what`. The mutation that proves this test is the path name
    /// `pure_list` passes to the walk: with the scene path's name the fault
    /// does not carry "pure function", and the arena baseline is what the
    /// refusal's drain holds for both arguments.
    #[test]
    fn a_depth_refused_pure_list_drains_the_arenas() {
        let mut source = String::from("ossl.osDrawPolygon(\"k\", {1,2,3}, ");
        source.push_str(&"{".repeat(18));
        source.push_str(&"}".repeat(18));
        source.push(')');
        let baseline = scene_arenas_in_flight();
        let run = run_script_says(source.as_bytes(), false, crate::RegionClock::default());
        let run = match run {
            Ok(run) => run,
            // A compile refusal here would fail the test: the refusal this
            // test proves is the walk's budget, and a compile refusal never
            // reaches it.
            Err(error) => panic!("the pure depth-nested list did not compile: {error:?}"),
        };
        let fault = run.fault.expect("the depth refusal stopped the run");
        assert!(
            fault.contains("pure function: the list argument is past its budget"),
            "the fault is not the pure path's budget refusal: {fault}"
        );
        assert_eq!(
            scene_arenas_in_flight(),
            baseline,
            "the refused pure call left its walks' arenas registered"
        );
    }

    /// The two-list shape's entry-check refusal: `osDrawPolygon`'s y
    /// argument is not a list, and the reader's own type refusal raises
    /// through the draining path — the x argument's built arena and the
    /// empty y arena both go with the registry's drain instead of crossing
    /// the longjmp for the next list call's entry to reclaim. The mutation
    /// that proves this test is `pure_list`'s type check losing its
    /// `scene_arena_drain()`: without it the call leaves its arenas
    /// registered.
    #[test]
    fn a_not_a_list_refusal_on_the_second_argument_drains_the_arenas() {
        let source = b"ossl.osDrawPolygon(\"k\", {1,2,3}, 5)";
        let baseline = scene_arenas_in_flight();
        let run = run_script_says(source, false, crate::RegionClock::default());
        let run = match run {
            Ok(run) => run,
            Err(error) => panic!("the not-a-list call did not run: {error:?}"),
        };
        let fault = run.fault.expect("the type refusal stopped the run");
        assert!(
            fault.contains("pure function: argument 3 is not a list"),
            "the fault is not the pure reader's type refusal: {fault}"
        );
        assert_eq!(
            scene_arenas_in_flight(),
            baseline,
            "the not-a-list refusal left the call's arenas registered"
        );
    }

    /// The scene twin: `llSetKeyframedMotion`'s options argument is not a
    /// list, and the frames arena the first walk built goes with the
    /// reader's drain — the scene path's half of the same discipline, on
    /// the two-list binding main carries. The mutation that proves this
    /// test is `scene_list`'s type check losing its `scene_arena_drain()`.
    #[test]
    fn a_not_a_list_refusal_on_a_scene_call_drains_the_arenas() {
        let source = b"ll.SetKeyframedMotion({1,2}, 5)";
        let baseline = scene_arenas_in_flight();
        let run = run_script_says(source, false, crate::RegionClock::default());
        let run = match run {
            Ok(run) => run,
            Err(error) => panic!("the scene not-a-list call did not run: {error:?}"),
        };
        let fault = run.fault.expect("the type refusal stopped the run");
        assert!(
            fault.contains("scene function: argument 2 is not a list"),
            "the fault is not the scene reader's type refusal: {fault}"
        );
        assert_eq!(
            scene_arenas_in_flight(),
            baseline,
            "the not-a-list refusal left the call's arenas registered"
        );
    }

    /// The pure path's own raise, and the one shape a script can build: with
    /// the gate's master switch off the polygon body opens with the pin's
    /// `OsslCheck()` denial — `ossl_polygon`'s gate line, the stop
    /// `the_gate_stops_the_polygon_walk` proves on the region path — and the
    /// trampoline has already walked both lists into their registered arenas
    /// by the time it runs, so the kill's longjmp would cross them were the
    /// KILL branch's drain not to free them first. The refusals above fault
    /// inside the readers' own checks, before `pure_invoke` exists on the
    /// path; this is the first probe whose raise is one of the shim's status
    /// branches', and the mutation that proves it is the KILL branch's
    /// `drain_arenas()`: without it the run's two arenas stay registered and
    /// the baseline reads two high. The branch's other two drains guard
    /// raises no script builds — the push the VM's memory ceiling refuses
    /// past a result its own inputs bound, and the throw whose nested list
    /// the engine's compiler rejects at compile time ("Lists may not contain
    /// other lists", held by `the_engine_rejects_a_nested_list_literal` in
    /// `tests/json_set_host.rs`) or whose null element LSL cannot hold — the
    /// documented defensive half of the same discipline, covered by the
    /// registry's note's "before every raise the shim controls" with the
    /// reachable ones.
    #[test]
    fn a_gated_polygon_kill_drains_the_arenas() {
        let gate = Arc::new(
            OsslGate::new(
                &ferroan_config::Config::parse("[OSSL]\nAllowOSFunctions = false\n")
                    .expect("the [OSSL] text parses"),
            )
            .expect("the gate reads"),
        );
        set_ossl_gate_state(Some(gate));
        let baseline = scene_arenas_in_flight();
        let source = b"ossl.osDrawPolygon(\"\", {1,2,3}, {4,5,6})";
        let run = run_script_says(source, false, crate::RegionClock::default());
        set_ossl_gate_state(None);
        let run = match run {
            Ok(run) => run,
            Err(error) => panic!("the gated polygon call did not run: {error:?}"),
        };
        let fault = run.fault.expect("the gate's stop ended the run");
        assert!(
            fault.contains("All unsafe OSSL funtions disabled"),
            "the fault is not the gate's denial: {fault}"
        );
        assert_eq!(
            scene_arenas_in_flight(),
            baseline,
            "the killed call left its walks' arenas registered"
        );
    }

    /// The success path's bridge: records the func id of every call and
    /// answers void, the kind both particle markers name (`result=void`).
    /// The recording keeps the arena test honest about which call it
    /// counted — a run that died before the binding proved nothing — and
    /// an answer of another kind would fault the run instead of answering
    /// it, as the arm's kind check refuses it.
    struct VoidBridge {
        calls: Arc<std::sync::Mutex<Vec<i32>>>,
    }

    impl SceneBridge for VoidBridge {
        fn call(&self, call: SceneCall) -> SceneAnswer {
            self.calls
                .lock()
                .expect("the test's mutex is not poisoned")
                .push(call.func);
            SceneAnswer::Value(SceneValue::Void)
        }
    }

    /// The success path of the list bindings returns the arena registry to
    /// its baseline — the other half of D181's Notes, the refusal tests
    /// above proving the drain half: the trampoline registers the arena,
    /// the walk fills it, the bridge answers, and the binding's
    /// `scene_arena_free` frees it before the return. Without the free
    /// every answered `llParticleSystem` and `llLinkParticleSystem` leaks
    /// its arena for the life of the script thread, and nothing else in
    /// the suite reads the registry after a successful call. Each binding
    /// is proved in its own run, and the count reads back before the next
    /// run starts: a call's entry `scene_arena_drain` clears whatever the
    /// registry holds, so one run carrying both calls would hide the first
    /// call's leak behind the second's clear. The mutations that prove
    /// each half are removing that binding's `scene_arena_free`.
    #[test]
    fn a_successful_particle_call_drops_its_arena() {
        let baseline = scene_arenas_in_flight();
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let bridge: Arc<dyn SceneBridge> = Arc::new(VoidBridge {
            calls: Arc::clone(&calls),
        });

        // The say after the call is the window detector, as the refusal
        // tests' say before theirs is: it proves the script ran past the
        // scene call, so the count read back below is the post-success-
        // path count and not the count of a run that died inside the call.
        let source = b"default {\n\
                         state_entry() {\n\
                             llSay(0, \"before\");\n\
                             llParticleSystem([1, 2]);\n\
                             llSay(0, \"after\");\n\
                         }\n\
                     }";
        {
            let _context = crate::scene::drive_context(
                Some(&bridge),
                Some(SceneOwner::Part(Uuid::nil())),
                SessionId::Item(Uuid::nil()),
                None,
            )
            .expect("the bridge and the owner are both present");
            let run = run_script_says(source, true, crate::RegionClock::default()).unwrap();
            assert!(
                run.fault.is_none(),
                "the answered call stopped the run: {:?}",
                run.fault
            );
            assert_eq!(run.says.len(), 2, "the run lost a say");
            assert_eq!(run.says[0].message, b"before");
            assert_eq!(run.says[1].message, b"after");
            assert_eq!(
                scene_arenas_in_flight(),
                baseline,
                "the answered llParticleSystem left its arena registered"
            );
        }

        let source = b"default {\n\
                         state_entry() {\n\
                             llSay(0, \"before\");\n\
                             llLinkParticleSystem(2, [1, 2]);\n\
                             llSay(0, \"after\");\n\
                         }\n\
                     }";
        {
            let _context = crate::scene::drive_context(
                Some(&bridge),
                Some(SceneOwner::Part(Uuid::nil())),
                SessionId::Item(Uuid::nil()),
                None,
            )
            .expect("the bridge and the owner are both present");
            let run = run_script_says(source, true, crate::RegionClock::default()).unwrap();
            assert!(
                run.fault.is_none(),
                "the answered call stopped the run: {:?}",
                run.fault
            );
            assert_eq!(run.says.len(), 2, "the run lost a say");
            assert_eq!(run.says[0].message, b"before");
            assert_eq!(run.says[1].message, b"after");
            assert_eq!(
                scene_arenas_in_flight(),
                baseline,
                "the answered llLinkParticleSystem left its arena registered"
            );
        }

        assert_eq!(
            *calls.lock().expect("the test's mutex is not poisoned"),
            vec![
                crate::scene_ids::SCENE_PARTICLE_SYSTEM,
                crate::scene_ids::SCENE_LINK_PARTICLE_SYSTEM,
            ],
            "the bridge did not answer the two particle writes in order"
        );
    }

    /// The Q432d scene-shout bridge: `llGetRenderMaterial`'s call — an id
    /// whose marker answers `text` — is answered the way Q557's inventory
    /// calls are answered, a `Script error: ` shout riding an empty text
    /// value on the `ValueDelayed` answer's shout (Q375's channel), and
    /// every other call an empty text value. The shout text is this test's
    /// own; the pin-matched shout is the replay's.
    struct RenderShoutBridge;

    impl SceneBridge for RenderShoutBridge {
        fn call(&self, call: SceneCall) -> SceneAnswer {
            if call.func == crate::scene_ids::SCENE_GET_RENDER_MATERIAL {
                SceneAnswer::ValueDelayed {
                    value: SceneValue::Text(Vec::new()),
                    sleep_ms: 0,
                    shout: Some("Script error: material \"no-such\" not found".to_string()),
                }
            } else {
                SceneAnswer::Value(SceneValue::Text(Vec::new()))
            }
        }
    }

    /// The whole answer path a script sees for an answer that speaks
    /// (Q432d): the shim says the `Script error: ` text on DEBUG_CHANNEL —
    /// the pin's `ShoutError` spoke before the value reached the script —
    /// and pushes the value, and the script goes on with it. A bridge whose
    /// shout never spoke, whose value never arrived, or whose call stopped
    /// the script fails this by name.
    #[test]
    fn a_scene_shout_speaks_before_its_value_and_the_script_goes_on() {
        let bridge: Arc<dyn SceneBridge> = Arc::new(RenderShoutBridge);
        let source = b"default {\n\
                         state_entry() {\n\
                             llSay(0, \"before\");\n\
                             string m = llGetRenderMaterial(0);\n\
                             llSay(0, \"after[\" + m + \"]\");\n\
                         }\n\
                     }";
        let _context = crate::scene::drive_context(
            Some(&bridge),
            Some(SceneOwner::Part(Uuid::nil())),
            SessionId::Item(Uuid::nil()),
            Some(Uuid::from_u128(0x432d_0001)),
        )
        .expect("the bridge and the owner are both present");
        let run = run_script_says(source, true, crate::RegionClock::default()).unwrap();
        assert!(
            run.fault.is_none(),
            "the answered call stopped the run: {:?}",
            run.fault
        );
        assert_eq!(
            run.says,
            vec![
                HostSay {
                    channel: 0,
                    message: b"before".to_vec(),
                },
                HostSay {
                    channel: i32::MAX,
                    message: b"Script error: material \"no-such\" not found".to_vec(),
                },
                HostSay {
                    channel: 0,
                    message: b"after[]".to_vec(),
                },
            ],
            "the scene shout is not the pin's shape: {:?}",
            run.says
        );
    }

    /// The entry's own contract for an answer that speaks (Q432d): the value
    /// encodes under its own status and the shout text rides the result's
    /// heap block — the pause channel Q375 built, this row the first
    /// consumer of its shout — which the shim frees with
    /// `ferroan_scene_free_result` after it spoke it. The block the call
    /// wrote is freed here exactly once, as every direct entry test frees
    /// its own.
    #[test]
    fn a_shout_answer_rides_its_value_through_the_entry() {
        let baseline = scene_blocks_in_flight();
        let bridge: Arc<dyn SceneBridge> = Arc::new(RenderShoutBridge);
        let _context = crate::scene::drive_context(
            Some(&bridge),
            Some(SceneOwner::Part(Uuid::nil())),
            SessionId::Item(Uuid::nil()),
            None,
        )
        .expect("the bridge and the owner are both present");
        let mut args = args_block();
        args.ints[0] = 0;
        args.int_count = 1;
        let mut result = FerroanSceneResult {
            integer: 0,
            number: 0.0,
            vector: [0.0; 3],
            quaternion: [0.0; 4],
            text_ptr: ptr::null_mut(),
            text_len: 0,
            text_cap: 0,
            list: ptr::null_mut(),
            sleep_ms: 0,
            shout_ptr: ptr::null_mut(),
            shout_len: 0,
            shout_cap: 0,
        };
        let mut err = [0 as c_char; 512];
        // SAFETY: `args` names the one int slot this test holds for the
        // call, and `result` and `err` are this test's own buffers, alive
        // for the whole call; the entry reads nothing else the test does not
        // own.
        let status = unsafe {
            ferroan_scene_call(
                crate::scene_ids::SCENE_GET_RENDER_MATERIAL,
                &args,
                // The memory sample the shim reads at the call (Q772); these
                // tests' point is the shout channel, so the sample is the zero
                // a state with no script gives and nothing reads it.
                0,
                &mut result,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(
            status, SCENE_TEXT,
            "the shout's value is not the text status"
        );
        assert_eq!(
            result.text_len, 0,
            "the shout's value is not the empty text"
        );
        assert_eq!(result.sleep_ms, 0, "the shout's call left a sleep");
        // SAFETY: the call wrote the shout's heap block into the slot on
        // this thread, and `shout_len` is the block's own length; the slice
        // borrows it until the free below, and no other call runs on this
        // thread between the two.
        let text = unsafe {
            std::str::from_utf8(std::slice::from_raw_parts(
                result.shout_ptr as *const u8,
                result.shout_len,
            ))
            .expect("the shout block is valid UTF-8")
        };
        assert_eq!(text, "Script error: material \"no-such\" not found");
        // SAFETY: the block, if the call wrote one, came from this call and
        // no other call frees it; the free releases the shout block with
        // the text block, and it is the shape's defense either way.
        unsafe { ferroan_scene_free_result(&mut result) };
        assert_eq!(
            scene_blocks_in_flight(),
            baseline,
            "the answered shout call held a block"
        );
    }

    /// The contract refusal an answer that speaks can trip (Q432d): a
    /// `ValueDelayed` answer carrying a value the marker's `result` does
    /// not name answers the internal status with the text the contract
    /// names, and its pause — the sleep and the shout alike — never
    /// reaches the script: the admission arm refuses before the thread's
    /// slot is set, so nothing of the refused answer crosses behind the
    /// caller's back.
    #[test]
    fn a_shout_the_binding_does_not_name_is_refused() {
        struct IntShoutBridge;

        impl SceneBridge for IntShoutBridge {
            fn call(&self, _call: SceneCall) -> SceneAnswer {
                SceneAnswer::ValueDelayed {
                    value: SceneValue::Int(3),
                    sleep_ms: 250,
                    shout: Some("Script error: never".to_string()),
                }
            }
        }

        let bridge: Arc<dyn SceneBridge> = Arc::new(IntShoutBridge);
        let _context = crate::scene::drive_context(
            Some(&bridge),
            Some(SceneOwner::Part(Uuid::nil())),
            SessionId::Item(Uuid::nil()),
            None,
        )
        .expect("the bridge and the owner are both present");
        let mut args = args_block();
        args.ints[0] = 0;
        args.int_count = 1;
        let mut result = FerroanSceneResult {
            integer: 0,
            number: 0.0,
            vector: [0.0; 3],
            quaternion: [0.0; 4],
            text_ptr: ptr::null_mut(),
            text_len: 0,
            text_cap: 0,
            list: ptr::null_mut(),
            sleep_ms: 0,
            shout_ptr: ptr::null_mut(),
            shout_len: 0,
            shout_cap: 0,
        };
        let mut err = [0 as c_char; 512];
        // SAFETY: `args` names the one int slot this test holds for the
        // call, and `result` and `err` are this test's own buffers, alive
        // for the whole call; the entry reads nothing else the test does not
        // own.
        let status = unsafe {
            ferroan_scene_call(
                crate::scene_ids::SCENE_GET_RENDER_MATERIAL,
                &args,
                // The memory sample the shim reads at the call (Q772); these
                // tests' point is the shout channel, so the sample is the zero
                // a state with no script gives and nothing reads it.
                0,
                &mut result,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(
            status, SCENE_INTERNAL,
            "the refusal is not the internal status"
        );
        // SAFETY: `write_err` NUL-terminated the refusal's text within the
        // buffer's capacity, and nothing else reaches the buffer; this test
        // thread owns it.
        let text = unsafe {
            std::ffi::CStr::from_ptr(err.as_ptr())
                .to_str()
                .expect("the error slot is valid UTF-8")
        };
        assert_eq!(
            text, "scene call answered a value the binding does not name",
            "the refusal is not the contract's text"
        );
        // The refused answer's pause never crossed: the entry cleared the
        // thread's slot at the call's start and the refusal arm set nothing,
        // so the result carries no sleep and no shout block.
        assert_eq!(result.sleep_ms, 0, "the refused answer left its sleep");
        assert!(
            result.shout_ptr.is_null(),
            "the refused answer left its shout"
        );
        // SAFETY: the slot is this test's own and came from the
        // `ferroan_scene_call` above; the refusal writes no block, and the
        // free finds the null slots this test initialised. This test thread
        // ran the call and runs the free alone; no other call frees it.
        unsafe { ferroan_scene_free_result(&mut result) };
    }

    /// The hash family's refused push holds no string (P4.F1.9's review
    /// fix): a std::string alive at a push the VM refuses is skipped by the
    /// VM's longjmp and its copy leaks — the review's finding, whose scenario
    /// is a script at its memory limit calling `llMD5String(s, 0)`. The
    /// entries compute the hex into a stack buffer and end every string
    /// scope before they push (`digest_hex`'s comment in `executor.cpp`), so
    /// the longjmp finds nothing C++-owned alive. The script fills its heap
    /// with a string that leaves the hex push over the limit, then calls
    /// ll.MD5String: the run dies with the engine's memory error, the says
    /// before it are kept, and the shim's scope count returns to its
    /// baseline — one string alive across the refused push leaves its guard
    /// behind, and the count would move by the number of pushes. N is the
    /// middle of the window a scan found for this source: 128437 and below
    /// the whole run succeeds, 128486 and above `string.rep` itself is
    /// refused, and between them (the scan's 128438 to 128485) the MD5 hex
    /// push is the refusal — the scan ran twice, once with the push moved
    /// back inside its scope, and the count moved by one per run in exactly
    /// that window, which is also the mutation that proves this test. The
    /// say between `string.rep` and the hash call is the window detector:
    /// the refusal point is not otherwise observable — a run refused at
    /// `string.rep` faults with the same engine error and holds no string
    /// either — so without it a platform whose accounting moves the window
    /// would pass this test with the leak restored and the scope order
    /// untested. The missing say fails the test instead.
    #[test]
    fn a_refused_hash_push_holds_no_string() {
        let source = b"ll.Say(7, \"before\")\n\
                       local big = string.rep(\"a\", 128461)\n\
                       ll.Say(7, \"mid\")\n\
                       local out = ll.MD5String(big, 0)\n\
                       ll.Say(7, \"after\")";
        let pushes = 32u64;
        let before = hash_scopes_in_flight();
        for _ in 0..pushes {
            let run = run_script_says(source, false, crate::RegionClock::default()).unwrap();
            assert_eq!(
                run.says.len(),
                2,
                "the say before the hash call is kept; the refusal reached it only when \
                 `string.rep` succeeded — a missing \"mid\" means the refusal window moved \
                 and this run proves nothing about the scope order"
            );
            assert_eq!(run.says[0].channel, 7);
            assert_eq!(run.says[0].message, b"before");
            assert_eq!(run.says[1].message, b"mid");
            let fault = run.fault.expect("the refused push stopped the run");
            assert!(
                fault.contains("not enough memory"),
                "the fault is not the engine's memory error: {fault}"
            );
        }
        let after = hash_scopes_in_flight();
        let delta =
            i64::try_from(after).unwrap_or(i64::MAX) - i64::try_from(before).unwrap_or(i64::MAX);
        assert!(
            delta < 8,
            "refused hash pushes held strings: {before} in flight, {after} after {pushes} pushes"
        );
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(bytes);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn memory_account_matches_the_pin() {
        let header = include_str!("../../../fixtures/script-memory/header.txt");
        let grow_src = include_str!("../../../fixtures/script-memory/grow.lua");
        let pair_src = include_str!("../../../fixtures/script-memory/pair.lua");
        let host_src = include_str!("../../../fixtures/script-memory/host.lua");
        let digest = include_str!("../../../fixtures/script-memory/digest.sha256");
        assert_eq!(
            sha256_memory(header, grow_src, pair_src, host_src),
            digest.trim()
        );
        let limit = field(header, "limit");
        let grew = field(header, "grew");
        let kept = field(header, "kept");
        let grow_by = field(header, "grow_by");
        let slack = field(header, "slack");
        let gap = field(header, "gap");
        let same = field(header, "same");
        let other = field(header, "other");
        assert_eq!(field_text(header, "free"), "limit-used");

        let mut thread = ScriptThread::start().unwrap();
        let caller = std::thread::current().id();

        // The request is admitted at the pin's limit; the resize probe runs.
        let grow = thread
            .memory_grow(MEMORY_LIMIT_BYTES, grow_src.as_bytes())
            .unwrap();
        assert_ne!(thread.ran_on(), caller);
        assert_eq!(thread.ran_on(), thread.id());
        assert_eq!(grow.grew, grew);
        assert_eq!(grow.kept, kept);
        assert_eq!(grow.limit, limit);
        assert!(grow.used >= 0);
        assert!(grow.used <= grow.limit);

        let host = thread.memory_host(host_src.as_bytes()).unwrap();
        assert_ne!(thread.ran_on(), caller);
        assert_eq!(thread.ran_on(), thread.id());
        assert_eq!(host.limit, limit);
        assert_eq!(host.same, same);
        assert_eq!(host.other, other);
        assert_eq!(host.vm_limit, limit);
        assert_eq!(host.used, host.vm_used);
        assert!(host.at_free_used > 0);
        assert_eq!(host.free, host.vm_limit - host.at_free_used);
        assert!(host.free > 0);
        assert!(host.used > 0);

        let pair = thread.memory_pair(pair_src.as_bytes()).unwrap();
        assert_ne!(thread.ran_on(), caller);
        assert_eq!(thread.ran_on(), thread.id());
        assert_eq!(pair.first_base, pair.second_base);
        assert!(pair.first_after > pair.first_base + grow_by);
        assert!(pair.second_after < pair.second_base + slack);
        assert!(pair.first_reading > pair.second_reading + gap);

        let fault = thread.memory_fault(UNCAUGHT).unwrap();
        assert_ne!(thread.ran_on(), caller);
        assert_eq!(thread.ran_on(), thread.id());
        assert!(fault.fault.contains("not enough memory"), "{}", fault.fault);
        assert_ne!(fault.seen, 1);
        thread.stop().unwrap();
    }

    /// The reference text conversion (`SceneObjectPartInventory.cs:553`
    /// `script ??= Utils.BytesToString(asset.Data)`; libopenmetaverse
    /// `UtilsConversions.cs:1894-1903`): one trailing NUL removed, then UTF-8
    /// decoded with replacement, so a byte the decode cannot map becomes
    /// U+FFFD and the compiler never sees the raw asset byte.
    #[test]
    fn the_asset_conversion_removes_one_nul_and_replaces_unmappable_bytes() {
        assert_eq!(asset_text(b"abc\x00"), b"abc");
        // Only one trailing NUL goes: the second is text.
        assert_eq!(asset_text(b"abc\x00\x00"), b"abc\x00");
        assert_eq!(asset_text(b""), b"");
        assert_eq!(asset_text(b"a\xFFb"), "a\u{FFFD}b".as_bytes());
        // A NUL inside the text is not trailing, so it stays.
        assert_eq!(asset_text(b"a\x00b\x00"), b"a\x00b");
    }

    /// End to end through the thread: an unmappable asset byte reaches the
    /// say as U+FFFD, and one trailing NUL on the asset changes nothing.
    #[test]
    fn a_region_start_says_the_converted_asset_text() {
        let mut thread = ScriptThread::start().unwrap();
        let source = b"default { state_entry() { llSay(0, \"a\xFFb\"); } }";
        let start = thread
            .region_start(
                Uuid::from_u128(31),
                Uuid::from_u128(1_000_031),
                source,
                CHANGED_REGION_START,
                true,
                Box::new(|_| {}),
                test_routing(),
                None,
            )
            .unwrap();
        assert_eq!(
            start.says,
            vec![HostSay {
                channel: 0,
                message: b"a\xEF\xBF\xBD\x62".to_vec(),
            }]
        );
        // The same script with one trailing NUL on the asset says the same.
        let mut padded = source.to_vec();
        padded.push(0);
        let start = thread
            .region_start(
                Uuid::from_u128(32),
                Uuid::from_u128(1_000_032),
                &padded,
                CHANGED_REGION_START,
                true,
                Box::new(|_| {}),
                test_routing(),
                None,
            )
            .unwrap();
        assert_eq!(
            start.says,
            vec![HostSay {
                channel: 0,
                message: b"a\xEF\xBF\xBD\x62".to_vec(),
            }]
        );
        thread.stop().unwrap();
    }

    /// The truncation readout names the cap that stopped the outbox and
    /// reports the observed quantity in that cap's unit: the say count for
    /// the 128-say bound, the message bytes for the 131,072-byte bound. A
    /// byte-only overflow on the first message reports the bytes, not the
    /// say count.
    #[test]
    fn the_truncation_readout_reports_the_unit_that_reached_its_limit() {
        // The says cap: 129 says observed against the 128-say bound.
        assert_eq!(truncation_report(1, 0, 129), Some((128, 129)));
        // The bytes cap on the first message: the message bytes observed
        // against the 131,072-byte bound, not the say count.
        assert_eq!(truncation_report(0, 1, 140_000), Some((131_072, 140_000)));
        // No cap flag: nothing to report.
        assert_eq!(truncation_report(0, 0, 0), None);
    }

    fn field(text: &str, key: &str) -> i32 {
        field_text(text, key).parse().unwrap()
    }

    fn field_text<'a>(text: &'a str, key: &str) -> &'a str {
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some(key) {
                return parts.next().unwrap();
            }
        }
        panic!("missing {key}");
    }

    fn sha256_memory(header: &str, grow: &str, pair: &str, host: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(header.as_bytes());
        hasher.update(grow.as_bytes());
        hasher.update(pair.as_bytes());
        hasher.update(host.as_bytes());
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The `FERROAN_CONFORMANCE_CASE_*` defines of `ferroan_executor.h`,
    /// read from the source so the two copies of the case contract are
    /// compared as they ship.
    #[cfg(feature = "conformance")]
    fn header_case_defines() -> std::collections::HashMap<String, i32> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/ferroan_executor.h");
        let header = std::fs::read_to_string(path).expect("the header reads");
        let mut cases = std::collections::HashMap::new();
        for line in header.lines() {
            let line = line.trim_start();
            let Some(rest) = line.strip_prefix("#define FERROAN_CONFORMANCE_CASE_") else {
                continue;
            };
            let mut parts = rest.split_whitespace();
            if let (Some(name), Some(value)) = (parts.next(), parts.next())
                && let Ok(value) = value.parse()
            {
                cases.insert(name.to_owned(), value);
            }
        }
        cases
    }

    /// The `ConformanceCase` values and the header's defines are two copies
    /// of one contract, and nothing else binds them: a renumber on one side
    /// alone would run a case under another case's registrations, and the
    /// OoM environment is a superset of the values one, so a script can
    /// return its expected result under the wrong environment and the drift
    /// stays silent. This compares the two copies.
    #[cfg(feature = "conformance")]
    #[test]
    fn the_case_values_match_the_header() {
        let cases = header_case_defines();
        for (name, case) in [
            ("VALUE", ConformanceCase::Value),
            ("LLEVENTS", ConformanceCase::LLEvents),
            ("LLTIMERS", ConformanceCase::LLTimers),
            ("LYIELDABLE", ConformanceCase::Lyieldable),
            ("LLPRIM", ConformanceCase::Llprim),
            ("LLPARTICLE", ConformanceCase::Llparticle),
            ("MEMORY_HYGIENE", ConformanceCase::MemoryHygiene),
            ("TABLE_CLONE_OOM", ConformanceCase::TableCloneOom),
            ("WEAK_TABLE_OOM", ConformanceCase::WeakTableOom),
            (
                "RULESET_BUILDER_COLLECTION",
                ConformanceCase::RulesetBuilderCollection,
            ),
        ] {
            assert_eq!(
                cases.get(name).copied(),
                Some(case.as_i32()),
                "FERROAN_CONFORMANCE_CASE_{name} has drifted from ConformanceCase::{name}"
            );
        }
    }

    /// The entry refuses a case outside the header's range before it reads
    /// the source. The refusal returns before `init_builtins`, the
    /// environment and any VM call, so this test's thread reaches no engine
    /// state; the ordinary path stays on the script thread through
    /// `run_conformance`. The switch's later `default:` arm — which guards
    /// internal drift, not the caller — refuses with a distinct text, "unwired
    /// conformance case", so this test pins the early check: without it, a
    /// refused value reaches the builtins and the compile first and the text
    /// assertion below fails.
    #[cfg(feature = "conformance")]
    #[test]
    fn an_out_of_range_case_is_refused() {
        let source = b"return 1\n";
        let name = b"probe.lua";
        let mut result = [0u8; 16];
        let mut result_len = 0usize;
        let mut err = [0u8; 128];
        // 10 is one past the union's last case (RULESET_BUILDER_COLLECTION,
        // 9); 5 was Llparticle before P4.28a5's cases joined the range, so
        // both ends are pinned here.
        for case in [10, 99, -1, i32::MIN] {
            // SAFETY:
            // Ownership: the buffers are this call's locals and live until
            // the call returns; the refusal writes only `err` and
            // `*result_len`.
            // Lifetime: `source` and `name` are borrowed for the call, and
            // the refusal path reads neither.
            // Threading: the refusal returns before the engine's builtins,
            // environment or VM, so no thread affinity is touched here.
            // Bounds: `source.len()` is below FERROAN_EXECUTOR_CHUNK_BYTES and
            // `name.len()` below FERROAN_CONFORMANCE_NAME_BYTES; `result` and
            // `err` are the capacities the entry writes.
            let code = unsafe {
                super::ferroan_executor_conformance(
                    source.as_ptr(),
                    source.len(),
                    name.as_ptr().cast::<std::os::raw::c_char>(),
                    name.len(),
                    case,
                    result.as_mut_ptr(),
                    result.len(),
                    &mut result_len,
                    err.as_mut_ptr().cast::<std::os::raw::c_char>(),
                    err.len(),
                )
            };
            assert_eq!(code, 1, "case {case} must be refused");
            let text = String::from_utf8_lossy(&err);
            assert!(
                text.contains("unknown conformance case"),
                "the refusal of case {case} names it: {text}"
            );
        }
    }
}

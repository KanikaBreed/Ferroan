// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The C interface over `Executor`.
//!
//! One value owns one environment. [`Executor::eval`] runs one Luau chunk and
//! returns the integer that chunk returns. A second chunk is refused. The
//! script thread opens that value and is the only thread that calls `eval`.
//! [`run_script`] runs one default script on that thread and records `ll.Say`.
//! That open installs the memory functions, so `ll.GetMemoryLimit` is 131072.
//! The default-script run installs them beside `ll.Say`.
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

use std::error::Error;
use std::ffi::CStr;
use std::fmt;
use std::marker::PhantomData;
use std::os::raw::{c_char, c_int};
use std::ptr;

use ferroan_diag::{
    Kind, SCRIPT_ASSET_BYTES, SCRIPT_CHUNK_BYTES, SCRIPT_QUANTA_RESUMES, SCRIPT_RESTORED_MEMORY,
    SCRIPT_START_SAYS, SCRIPT_STATE_BYTES, drop_bound, refuse,
};

/// Bytes one chunk may contain.
///
/// The executor takes a sized buffer and does not cap it. This is the bound
/// on that buffer. `FERROAN_EXECUTOR_CHUNK_BYTES` in `ferroan_executor.h` is
/// the same number.
pub const CHUNK_BYTES: u64 = 1_048_576;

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
/// byte cap holds 64 full messages. `FERROAN_EXECUTOR_START_SAYS` and
/// `FERROAN_EXECUTOR_START_SAY_BYTES` in `ferroan_executor.h` are the same
/// numbers.
pub const START_SAYS: usize = 64;
pub const START_SAY_BYTES: usize = 65_536;

/// Slices one drive of a held region-start session runs, each a 2.5 ms
/// engine window, before the rest of the start goes back to the run queue.
/// The pin's scheduler gives each script `SCRIPT_TIMESLICE` (8) interpreter
/// ticks a pass (`PhloxExecutionScheduler.cs` 66-68, `DoTimeslices`); the
/// SLua engine's windows are timed instead. A drive that stops here is
/// reported as the `script.region-start-slices` delay. The same count is
/// `FERROAN_EXECUTOR_REGION_START_SLICES` in `ferroan_executor.h`.
pub const REGION_START_SLICES: u32 = 8;

/// The `changed()` bit a fresh region start posts. Phlox `ArrivalChange`
/// returns `CHANGED_REGION_START` (`0x400`) for `StateSource.RegionStart`,
/// and the post happens only when the state has `changed()`. The fixture
/// `fixtures/region-start/start.txt` records both at the pin.
pub const CHANGED_REGION_START: i32 = 0x400;

/// One fresh region start of a loaded prim's LSL item, and the session that
/// keeps it.
///
/// The queued events are what the start posts: `state_entry` always, and
/// `changed` only when the state has `changed()`. The ran events are the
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
    /// The start posts `changed(CHANGED_REGION_START)`: the state has `changed()`.
    pub queued_changed: bool,
    /// `state_entry` ran to completion.
    pub ran_state_entry: bool,
    /// `changed(CHANGED_REGION_START)` ran to completion.
    pub ran_changed: bool,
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
}

/// Resumes of one quanta slice. The pin's loop has no cap. This stops a
/// stuck script from spinning the script thread.
pub const QUANTA_RESUMES: u32 = 32;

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
pub(crate) fn run_script(
    source: &[u8],
    lsl: bool,
    clock: crate::stats::RegionClock,
) -> Result<HostSay, ExecError> {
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
    let mut channel = 0i32;
    let mut message = vec![0u8; 4096];
    let mut message_len = 0usize;
    let mut err = [0u8; 512];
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

/// One kept region-start session on the script thread.
///
/// The shim keeps the instance the fresh start made, as Phlox keeps the
/// interpreter in `m_AllScripts` by item id (`PhloxExecutionScheduler.cs`
/// 372). Drop frees it, and this value is not `Send`: the script thread
/// opens, drives and frees the handle.
pub(crate) struct RegionSession {
    raw: *mut FerroanRegion,
    _nosend: PhantomData<*const ()>,
}

impl Drop for RegionSession {
    fn drop(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // SAFETY:
        // Ownership: `raw` is the handle `region_open` returned and this
        // value still owns. This is the one free, and the pointer is
        // cleared so a second drop does not free it.
        // Lifetime: no borrow of the session outlives this call.
        // Threading: drop runs on the thread that owns the value; the type
        // is not `Send`, so the instance is not freed from another thread.
        // Bounds: the call takes that one pointer and no buffer.
        unsafe { ferroan_executor_region_close(self.raw) }
        self.raw = ptr::null_mut();
    }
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
fn asset_text(source: &[u8]) -> Vec<u8> {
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
    ran_state_entry: i32,
    ran_changed: i32,
    sleep: f32,
    finished: i32,
) -> Result<RegionStart, ExecError> {
    report_truncation(trunc_says, trunc_bytes, trunc_observed);
    Ok(RegionStart {
        queued_state_entry: queued_state_entry != 0,
        queued_changed: queued_changed != 0,
        ran_state_entry: ran_state_entry != 0,
        ran_changed: ran_changed != 0,
        says: read_says(&says[..says_len.min(says.len())])?,
        says_truncated: truncated != 0,
        sleep,
        finished: finished != 0,
        paused: false,
    })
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

/// Open one fresh region start of a loaded prim's LSL item through the shim
/// and keep it.
///
/// `change` is the `changed()` argument (`CHANGED_REGION_START` for a region
/// start). `run` false is the parcel-paused start: the source is compiled and
/// the queued events reported, and nothing runs. The script thread is the
/// caller. The source is bounded by [`CHUNK_BYTES`] before the call and goes
/// through the reference asset text conversion ([`asset_text`]) before it is
/// compiled. A first drive that faults reports the says it made before the
/// fault with it ([`RegionFault`]), and a kill reports itself as one.
pub(crate) fn region_open(
    source: &[u8],
    change: i32,
    run: bool,
    clock: crate::stats::RegionClock,
) -> Result<(RegionSession, RegionStart), RegionFault> {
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
    let mut ran_state_entry = 0i32;
    let mut ran_changed = 0i32;
    let mut sleep = 0f32;
    let mut finished = 0i32;
    let mut killed = 0i32;
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: the call returns the one handle of this session. This
    // value frees it through `ferroan_executor_region_close` in `Drop`, and
    // nothing else frees it. `text` is borrowed for the call: the shim
    // compiles and copies what it reads. `says` and `err` are ours, and the
    // shim copies the record into `says`.
    // Lifetime: the shim keeps `says`, `err` and the integer outs for the
    // call only. The record's host context points into the session itself,
    // never into anything the caller owns.
    // Threading: the script thread is the caller; the handle is opened,
    // driven and closed on this thread, and `RegionSession` is not `Send`.
    // A say callback runs on this same thread, and the shim flags a say
    // from another.
    // Bounds: `source.len()` is at most `CHUNK_BYTES`, checked above, and
    // `text` is no longer than `source`. `says.len()` is `SAYS_BUFFER`,
    // the outbox cap the shim packs into. `err.len()` is the capacity the
    // shim writes.
    let raw = unsafe {
        ferroan_executor_region_open(
            text.as_ptr(),
            text.len(),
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
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
    if raw.is_null() {
        return Err(RegionFault {
            says: faulted_says(&says, says_len, trunc_says, trunc_bytes, trunc_observed),
            error: ExecError::Engine(message_from(&err)),
            killed: killed != 0,
        });
    }
    let start = read_start(
        &says,
        says_len,
        truncated,
        trunc_says,
        trunc_bytes,
        trunc_observed,
        queued_state_entry,
        queued_changed,
        ran_state_entry,
        ran_changed,
        sleep,
        finished,
    );
    match start {
        Ok(start) => Ok((
            RegionSession {
                raw,
                _nosend: PhantomData,
            },
            start,
        )),
        Err(error) => {
            // SAFETY: `raw` is the handle this call just returned, and
            // nothing else holds it. This is the one free; the read failure
            // leaves the session without an owner.
            unsafe { ferroan_executor_region_close(raw) }
            Err(error.into())
        }
    }
}

/// Drive one kept region-start session once and report its record.
///
/// The scheduler served the sleep: the shim clears it before the window,
/// resumes any handler in flight, commits a pending state change and runs
/// the pending state bits and the posted changed. A drive that stops with
/// `sleep` above zero parked the script again; `finished` says the sequence
/// ran to its end. The script thread owns the session. A drive that faults
/// reports the says it made before the fault with it ([`RegionFault`]),
/// and a kill reports itself as one.
pub(crate) fn region_continue(
    session: &mut RegionSession,
    clock: crate::stats::RegionClock,
) -> Result<RegionStart, RegionFault> {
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
    let mut err = [0u8; 512];
    // SAFETY:
    // Ownership: `raw` is the handle `region_open` returned and this value
    // still owns; the call does not free it. `says` and `err` are ours, and
    // the shim copies the record into `says`.
    // Lifetime: the shim keeps `says`, `err` and the integer outs for the
    // call only, and does not keep `source` (there is none here).
    // Threading: the script thread is the caller and owns this value; it is
    // not `Send`. A say callback runs on this same thread, and the shim
    // flags a say from another.
    // Bounds: `says.len()` is `SAYS_BUFFER`, the
    // record cap the shim packs into. `err.len()` is the capacity the shim
    // writes.
    let code = unsafe {
        ferroan_executor_region_continue(
            session.raw,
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
            err.as_mut_ptr().cast::<c_char>(),
            err.len(),
        )
    };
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
    read_start(
        &says,
        says_len,
        truncated,
        trunc_says,
        trunc_bytes,
        trunc_observed,
        queued_state_entry,
        queued_changed,
        ran_state_entry,
        ran_changed,
        sleep,
        finished,
    )
    .map_err(RegionFault::from)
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
/// the call and the shim checks them again before the engine reads them. A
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
    // ran flags stay false, and the says are empty until a drive makes them.
    let start = RegionStart {
        queued_state_entry: false,
        queued_changed: false,
        ran_state_entry: false,
        ran_changed: false,
        says: Vec::new(),
        says_truncated: false,
        sleep,
        finished: finished != 0,
        paused: false,
    };
    Ok((
        RegionSession {
            raw,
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
    /// `clock_step` or `quanta` is not a finite value this call can run.
    Clock,
    /// The slice was still preempted at [`QUANTA_RESUMES`].
    Resume,
    /// The script thread already has [`crate::thread::COMMAND_QUEUE`] commands waiting.
    Backlog,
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
            Self::Clock => formatter.write_str("script clock is not finite"),
            Self::Resume => formatter.write_str("quanta resume did not finish"),
            Self::Backlog => write!(
                formatter,
                "script command queue is at {}",
                crate::thread::COMMAND_QUEUE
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

/// Run the resize source. The clock does not advance, and this does not call `lua_gc`.
///
/// The script thread is the caller. A public entry point does not call this.
pub(crate) fn memory_grow(source: &[u8]) -> Result<MemoryGrow, ExecError> {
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
    // Bounds: `source.len()` is at most `CHUNK_BYTES`. `err.len()` is the
    // capacity the shim writes, including the trailing NUL.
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
        err: *mut c_char,
        err_cap: usize,
    ) -> *mut FerroanRegion;
    fn ferroan_executor_region_continue(
        region: *mut FerroanRegion,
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
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn ferroan_executor_region_close(region: *mut FerroanRegion);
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

#[repr(C)]
struct FerroanQuanta {
    _private: [u8; 0],
}

#[repr(C)]
struct FerroanRegion {
    _private: [u8; 0],
}

#[repr(C)]
#[cfg(feature = "golden-fixtures")]
struct FerroanSaved {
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

#[cfg(test)]
mod tests {
    use std::thread;

    use uuid::Uuid;

    use super::*;
    use crate::ScriptThread;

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
        let memory = thread.memory_grow(&chunk).unwrap_err();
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

    #[test]
    fn a_source_past_the_cap_is_refused() {
        let source = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = run_script(&source, true, crate::RegionClock::default()).unwrap_err();
        assert!(matches!(error, ExecError::Chunk));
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

        let grow = thread.memory_grow(grow_src.as_bytes()).unwrap();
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
    /// the 64-say bound, the message bytes for the 65,536-byte bound. A
    /// byte-only overflow on the first message reports the bytes, not the
    /// say count.
    #[test]
    fn the_truncation_readout_reports_the_unit_that_reached_its_limit() {
        // The says cap: 65 says observed against the 64-say bound.
        assert_eq!(truncation_report(1, 0, 65), Some((64, 65)));
        // The bytes cap on the first message: the message bytes observed
        // against the 65,536-byte bound, not the say count.
        assert_eq!(truncation_report(0, 1, 70_000), Some((65_536, 70_000)));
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
}

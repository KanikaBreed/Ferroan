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
    Action, Hit, Kind, SCRIPT_CHAT_BYTES, SCRIPT_CHUNK_BYTES, SCRIPT_PERMS_EVENTS,
    SCRIPT_PERMS_KEY, SCRIPT_PERMS_SAYS, SCRIPT_PERMS_SLICES, SCRIPT_QUANTA_RESUMES,
    SCRIPT_START_SAYS, drop_bound, hit, refuse,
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

#[repr(C)]
struct FerroanQuanta {
    _private: [u8; 0],
}

#[repr(C)]
struct FerroanRegion {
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

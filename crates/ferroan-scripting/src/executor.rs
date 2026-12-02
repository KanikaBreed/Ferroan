// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The C interface over `Executor`.
//!
//! One value owns one environment. [`Executor::eval`] runs one Luau chunk and
//! returns the integer that chunk returns. A second chunk is refused. The
//! script thread opens that value and is the only thread that calls `eval`.
//! [`run_script`] runs one default script on that thread and records `ll.Say`.
//! [`run_quanta`] runs one Luau slice on that thread. The thread parks a
//! sleep and wakes it.

use std::error::Error;
use std::ffi::CStr;
use std::fmt;
use std::marker::PhantomData;
use std::os::raw::{c_char, c_int};
use std::ptr;

use ferroan_diag::{Kind, SCRIPT_CHUNK_BYTES, SCRIPT_QUANTA_RESUMES, refuse};

/// Bytes one chunk may contain.
///
/// The executor takes a sized buffer and does not cap it. This is the bound
/// on that buffer. `FERROAN_EXECUTOR_CHUNK_BYTES` in `ferroan_executor.h` is
/// the same number.
pub const CHUNK_BYTES: u64 = 1_048_576;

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
#[derive(Debug, PartialEq, Eq)]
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
/// the environment.
pub(crate) fn run_script(source: &[u8], lsl: bool) -> Result<HostSay, ExecError> {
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
        channel: *mut i32,
        message: *mut u8,
        message_cap: usize,
        message_len: *mut usize,
        err: *mut c_char,
        err_cap: usize,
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
}

#[repr(C)]
struct FerroanQuanta {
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

    use super::*;
    use crate::ScriptThread;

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
    fn a_source_past_the_cap_is_refused() {
        let source = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = run_script(&source, true).unwrap_err();
        assert!(matches!(error, ExecError::Chunk));
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(bytes);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The C interface over `Executor`.
//!
//! One value owns one environment. [`Executor::eval`] runs one Luau chunk and
//! returns the integer that chunk returns. A second chunk is refused. The
//! value is not shared across threads: the engine's environment is exclusive
//! to the thread that opened it. The script thread still only parks. Park and
//! wake, and the default LSL script, are later rows.

use std::error::Error;
use std::ffi::CStr;
use std::fmt;
use std::marker::PhantomData;
use std::os::raw::{c_char, c_int};
use std::ptr;

use ferroan_diag::{Kind, SCRIPT_CHUNK_BYTES, refuse};

/// Bytes one chunk may contain.
///
/// The executor takes a sized buffer and does not cap it. This is the bound
/// on that buffer. `FERROAN_EXECUTOR_CHUNK_BYTES` in `ferroan_executor.h` is
/// the same number.
pub const CHUNK_BYTES: u64 = 1_048_576;

/// The engine did not open, or the chunk did not return an integer.
#[derive(Debug)]
pub enum ExecError {
    /// `ferroan_executor_open` returned null.
    Open,
    /// The chunk is longer than [`CHUNK_BYTES`].
    Chunk,
    /// The engine rejected the chunk. The text is the shim's message.
    Engine(String),
}

impl fmt::Display for ExecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => formatter.write_str("script engine did not open"),
            Self::Chunk => write!(formatter, "script chunk is longer than {CHUNK_BYTES} bytes"),
            Self::Engine(message) => formatter.write_str(message),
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
    /// Open one environment.
    pub fn open() -> Result<Self, ExecError> {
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

// SAFETY: these three functions are the C API in `ferroan_executor.h`.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_chunk_returns_its_integer() {
        let mut vm = Executor::open().unwrap();
        assert_eq!(vm.eval(b"return 40 + 2").unwrap(), 42);
        let again = vm.eval(b"return 1").unwrap_err();
        assert!(again.to_string().contains("one chunk"));
    }

    #[test]
    fn a_chunk_that_does_not_return_an_integer_fails() {
        let mut vm = Executor::open().unwrap();
        let error = vm.eval(b"return 'Script running'").unwrap_err();
        assert!(error.to_string().contains("integer"));
    }

    #[test]
    fn a_chunk_past_the_cap_is_refused() {
        let mut vm = Executor::open().unwrap();
        let chunk = vec![b'a'; (CHUNK_BYTES as usize) + 1];
        let error = vm.eval(&chunk).unwrap_err();
        assert!(matches!(error, ExecError::Chunk));
    }
}

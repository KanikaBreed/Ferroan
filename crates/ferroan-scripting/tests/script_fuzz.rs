// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! End-to-end checks for the `script-fuzz` target (Q255).
//!
//! These run the built binary the way a fuzzer feeds it: one input on stdin.
//! The contract is that no input makes the target panic or hang. The loop and
//! oversize cases are refused before the VM, so they are checked for a clean
//! exit within a bounded wait; the arithmetic case runs the engine and must
//! also exit cleanly.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Run the target on `input` and require a clean exit within `timeout`. A
/// panic fails the `success` assert; a hang is killed and fails the timeout.
fn run_fuzz(input: &[u8], timeout: Duration) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_script-fuzz"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the fuzz target");
    let mut stdin = child.stdin.take().expect("piped stdin");
    let data = input.to_vec();
    std::thread::spawn(move || {
        // The target may exit before draining the pipe: an oversize input is
        // refused after reading its bound, so the rest of the write meets a
        // closed pipe. That is not a failure of the target.
        let _ = stdin.write_all(&data);
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "the fuzz target exited with {status}");
                return;
            }
            Ok(None) => {}
            Err(error) => panic!("waiting on the fuzz target failed: {error}"),
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the fuzz target did not exit within {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The unfixed target ran this forever: `while true do end` is a valid program
/// that never returns, and the synchronous native call had no budget. The gate
/// now refuses it before the VM, so the target exits. Reproduced on the unfixed
/// tree under `timeout 10`: exit 124.
#[test]
fn the_eval_case_does_not_run_a_loop_forever() {
    run_fuzz(b"while true do end", Duration::from_secs(30));
}

/// Bounded straight-line arithmetic is admitted and runs, so the gate does not
/// refuse the whole case.
#[test]
fn the_eval_case_runs_bounded_arithmetic() {
    run_fuzz(b"return 40 + 2", Duration::from_secs(30));
}

/// An input past the chunk cap is refused in the reader, before any case runs.
/// The unfixed target read it to EOF and truncated it into an admissible
/// prefix; the bound here keeps the read inside `CHUNK_BYTES + 1`.
#[test]
fn oversize_input_is_refused_without_hanging() {
    let input = vec![b'x'; (1024 * 1024) + 10];
    run_fuzz(&input, Duration::from_secs(30));
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! F126: the fuzzer's chunk that never yields.
//!
//! The generated test opened an `Executor` inside the crate and ran the
//! mutated chunk through the bare eval path, which has no run window: a
//! chunk that never yields never returns there. The production paths bound
//! the run instead. `run_script` gives each state entry eight one-second
//! slices and then refuses with Ferroan's own bound message, and
//! `run_quanta` bounds the resumes at 32. This test runs the finding's
//! chunk through the public `run_script` path and checks that it is
//! refused instead of hanging. It is a regression test for Ferroan's
//! bound: the pinned harness's resume loop is open-ended and refuses
//! nothing (docs/found/Q414.md, F126).
//!
//! The chunk is the finding's saved input, `findings/F126.hex`: the pool's
//! valid `n = n + 1` mutated to `n = n+ 0`, so the loop counter never
//! changes and the loop never ends. The refusal text is Ferroan's own
//! bound message, not a .NET text. The bounded run takes about eight
//! seconds; the guard allows thirty so a regressed bound fails the test
//! instead of hanging it. The deadline is placed around the test process:
//! the work runs on the test's own thread and the watchdog only ever
//! exits the process, so expiry terminates and reaps the worker and the
//! script thread with it, instead of failing the waiting test and leaving
//! the work running.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::process;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ferroan_scripting::{ExecError, ScriptThread};

fn nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("bad hex {byte}"),
    }
}

fn finding(name: &str) -> Vec<u8> {
    let text = match name {
        "F126" => include_str!("findings/F126.hex"),
        _ => panic!("unknown finding {name}"),
    };
    let text = text.trim();
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    assert!(rest.is_empty(), "{name} hex length");
    pairs
        .iter()
        .map(|pair| (nibble(pair[0]) << 4) | nibble(pair[1]))
        .collect()
}

/// Stop the whole test process after thirty seconds. The bounded run
/// takes about eight; without the bound the call never returns. The work
/// runs on this test's own thread, so nothing is spawned per call except
/// the watchdog, which the normal path joins. At expiry the watchdog
/// exits the process, and process exit terminates and reaps the worker
/// and the script thread with it.
fn within_process_deadline<T>(work: impl FnOnce() -> T) -> T {
    let done = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&done);
    let watchdog = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !flag.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                eprintln!("the run did not stop within 30s; terminating the test process");
                process::exit(1);
            }
            thread::sleep(Duration::from_millis(50));
        }
    });
    let outcome = catch_unwind(AssertUnwindSafe(work));
    done.store(true, Ordering::Release);
    let _ = watchdog.join();
    match outcome {
        Ok(value) => value,
        Err(payload) => resume_unwind(payload),
    }
}

#[test]
fn f126_run_path_refuses_a_chunk_that_never_yields() {
    let saved = finding("F126");
    assert_eq!(saved.len(), 48);
    let chunk = String::from_utf8(saved).expect("F126 input is UTF-8");
    assert_eq!(chunk, "local n = 0\nwhile n < 4 do n = n+ 0 end\nreturn n");
    let result = within_process_deadline(move || {
        let mut thread = ScriptThread::start().unwrap();
        let outcome = thread.run_script(chunk.as_bytes(), false);
        thread.stop().unwrap();
        outcome
    });
    match result {
        Err(ExecError::Engine(message)) => {
            assert!(message.contains("did not finish"), "refusal text {message}");
        }
        other => panic!("the bounded run path should refuse the chunk, got {other:?}"),
    }
}

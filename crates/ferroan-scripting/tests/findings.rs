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
//! refused instead of hanging.
//!
//! The chunk is the finding's saved input, `findings/F126.hex`: the pool's
//! valid `n = n + 1` mutated to `n = n+ 0`, so the loop counter never
//! changes and the loop never ends. The refusal text is the executor's own
//! bound message, not a .NET text. The bounded run takes about eight
//! seconds; the guard allows thirty so a regressed bound fails the test
//! instead of hanging it.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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

fn panic_text(payload: Box<dyn Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<String>() {
        return text.clone();
    }
    if let Some(text) = payload.downcast_ref::<&str>() {
        return (*text).to_owned();
    }
    "call panicked".to_owned()
}

/// Stop waiting after thirty seconds. The bounded run takes about eight;
/// without the bound the call never returns, and the test has to fail.
fn within<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let value = catch_unwind(AssertUnwindSafe(work));
        let _ = tx.send(value);
    });
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(value)) => value,
        Ok(Err(payload)) => panic!("{}", panic_text(payload)),
        Err(_) => panic!("the run did not stop within 30s"),
    }
}

#[test]
fn f126_run_path_refuses_a_chunk_that_never_yields() {
    let saved = finding("F126");
    assert_eq!(saved.len(), 48);
    let chunk = String::from_utf8(saved).expect("F126 input is UTF-8");
    assert_eq!(chunk, "local n = 0\nwhile n < 4 do n = n+ 0 end\nreturn n");
    let result = within(move || {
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

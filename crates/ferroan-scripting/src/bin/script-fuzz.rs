// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read one input from stdin and drive the scripting native boundary (Q255).
//!
//! `cargo xtask check` compiles this. A fuzzer can feed it the same way:
//! every refusal returns an error and does not panic, and no input grows a
//! buffer past [`CHUNK_BYTES`]. The target is not a coverage-guided fuzzer.
//!
//! The first input byte selects the case. A case that needs bytes it does
//! not have reads zeros for them, so a short input still runs:
//!
//! - `0`, the queue: every following byte posts one event into an
//!   [`EventQueue`], the byte modulo 6 picking the kind. A post past a cap
//!   is dropped on `script.event-queue`, `script.other-answer` or
//!   `script.event-retain`, and the queue never holds more than
//!   [`EVENT_RETAIN`] events. Every third byte also takes the oldest event,
//!   so admitted posts keep arriving.
//! - `1`, the memory grow: the next 8 bytes, big-endian, are the grow
//!   request. [`admit_memory_grow`] refuses a request past the 131,072-byte
//!   `MEMORY_LIMIT_BYTES` on `script.memory-grow` before any native call and
//!   before a thread starts. An admitted request runs the pin's grow source
//!   on a started script thread.
//! - `2`, the clock: the next 8 bytes are two big-endian `f32` patterns, the
//!   `sim_fps` and `time_dilation` pair a frame stores. A non-finite pair is
//!   refused on `script.clock-finite` before the native call; a finite pair
//!   runs the default script.
//! - anything else: the whole input is one chunk for [`ScriptThread::eval`],
//!   which refuses an overlong chunk on `script.chunk-bytes` before the call.
//!
//! The results are ignored: the contract is that no input panics, hangs or
//! grows a buffer. The regression tests assert each refusal.

use std::io::Read;

use ferroan_scripting::{
    CHUNK_BYTES, EVENT_RETAIN, EventQueue, Posted, RegionClock, ScriptThread, admit_memory_grow,
};

const GROW_SOURCE: &[u8] = include_bytes!("../../../../fixtures/script-memory/grow.lua");
const DEFAULT_SCRIPT: &[u8] = include_bytes!("../../../../fixtures/script-default/lsl.txt");

fn main() {
    let mut buf = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut buf);
    if buf.len() > CHUNK_BYTES as usize {
        buf.truncate(CHUNK_BYTES as usize);
    }
    match buf.first() {
        None => {}
        Some(&0) => queue_case(&buf[1..]),
        Some(&1) => memory_case(&buf[1..]),
        Some(&2) => clock_case(&buf[1..]),
        Some(_) => eval_case(&buf),
    }
}

/// Copy the first `out.len()` bytes of `rest` into `out`, zero-padding the
/// rest. A short input reads zeros for the bytes it does not have.
fn zero_filled(out: &mut [u8; 8], rest: &[u8]) {
    for (slot, byte) in out.iter_mut().zip(rest.iter()) {
        *slot = *byte;
    }
}

fn queue_case(rest: &[u8]) {
    let mut queue = EventQueue::new();
    for (index, byte) in rest.iter().enumerate() {
        let event = match byte % 6 {
            0 => Posted::Ordinary,
            1 => Posted::OnRez,
            2 => Posted::StateEntry,
            3 => Posted::StateExit,
            4 => Posted::Timer,
            _ => Posted::OtherAnswer,
        };
        let _ = queue.push(event);
        debug_assert!(queue.len() <= EVENT_RETAIN);
        if index % 3 == 0 {
            let _ = queue.pop();
        }
    }
}

fn memory_case(rest: &[u8]) {
    let mut request = [0u8; 8];
    zero_filled(&mut request, rest);
    let bytes = u64::from_be_bytes(request);
    if admit_memory_grow(bytes).is_err() {
        // Refused before any native call. No thread, no engine.
        return;
    }
    if let Ok(thread) = ScriptThread::start() {
        let _ = thread.memory_grow(GROW_SOURCE);
    }
}

fn clock_case(rest: &[u8]) {
    let mut patterns = [0u8; 8];
    zero_filled(&mut patterns, rest);
    let sim_fps = f32::from_bits(
        u32::from(patterns[0]) << 24
            | u32::from(patterns[1]) << 16
            | u32::from(patterns[2]) << 8
            | u32::from(patterns[3]),
    );
    let time_dilation = f32::from_bits(
        u32::from(patterns[4]) << 24
            | u32::from(patterns[5]) << 16
            | u32::from(patterns[6]) << 8
            | u32::from(patterns[7]),
    );
    let Ok(thread) = ScriptThread::start() else {
        return;
    };
    let _ = thread.end_frame(RegionClock {
        sim_fps,
        time_dilation,
    });
    let _ = thread.run_script(DEFAULT_SCRIPT, true);
}

fn eval_case(input: &[u8]) {
    if let Ok(thread) = ScriptThread::start() {
        let _ = thread.eval(input);
    }
}

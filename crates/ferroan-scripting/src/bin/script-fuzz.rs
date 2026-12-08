// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read one input from stdin and drive the scripting native boundary (Q255).
//!
//! `cargo xtask check` compiles this. A fuzzer can feed it the same way:
//! every refusal returns an error and does not panic. The input is read with
//! a bound of one byte past [`CHUNK_BYTES`], so no input grows the buffer
//! past the cap; an oversize input is refused on `script.chunk-bytes` before
//! it is dispatched, not truncated into an admissible prefix. The eval case
//! runs only bounded straight-line arithmetic, so a chunk that never returns
//! cannot reach the synchronous native call. The target is not a
//! coverage-guided fuzzer.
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
//!   request, and the request is carried through to [`ScriptThread::memory_grow`].
//!   The boundary operation refuses a request past the 131,072-byte
//!   `MEMORY_LIMIT_BYTES` on `script.memory-grow` before the native memory
//!   call. An admitted request runs the pin's grow source.
//! - `2`, the clock: the next 8 bytes are two big-endian `f32` patterns, the
//!   `sim_fps` and `time_dilation` pair a frame stores. A non-finite pair is
//!   refused on `script.clock-finite` before the native call; a finite pair
//!   runs the default script.
//! - anything else: the whole input is one chunk for [`ScriptThread::eval`],
//!   but only after [`eval_gate`] admits it as bounded straight-line
//!   arithmetic. Input outside that grammar, or past [`EVAL_MAX_OPS`] binary
//!   operations, is refused on `script.eval-ops` before the VM call.
//!
//! The case results are ignored: the contract is that no input panics, hangs
//! or grows a buffer. The target writes one outcome line to stdout — which
//! case ran, or which refusal stopped it — so a regression test can tell a
//! refusal from a dispatch; the fuzzer ignores the line. The regression tests
//! assert each refusal and each dispatch.

use std::io::{Read, Write};

use ferroan_diag::{Kind, SCRIPT_EVAL_OPS, SCRIPT_EVENT_RETAIN, refuse};
use ferroan_scripting::{
    CHUNK_BYTES, EVENT_RETAIN, EventQueue, Posted, RegionClock, ScriptThread, admit_source_len,
};

const GROW_SOURCE: &[u8] = include_bytes!("../../../../fixtures/script-memory/grow.lua");
const DEFAULT_SCRIPT: &[u8] = include_bytes!("../../../../fixtures/script-default/lsl.txt");

/// Binary operations the eval case runs in one chunk. The grammar below is
/// what keeps the chunk terminating; this bound is the work budget the
/// `script.eval-ops` readout reports.
const EVAL_MAX_OPS: usize = 4096;

/// A byte that may continue a Luau identifier or keyword.
fn is_ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// A byte that separates tokens without forming one.
fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

/// Decide whether `input` is bounded straight-line arithmetic: an optional
/// `return` keyword followed by an expression over decimal literals, `.`, the
/// binary operators `+ - * / %`, parentheses and whitespace. Such a chunk has
/// no loop, call, recursion or identifier, so the compiler and the VM run it
/// to completion; the deep nesting the compiler handles is bounded by the
/// input length the reader already enforces.
///
/// Any other byte, a `return` glued to an identifier character, no decimal
/// digit at all, or more than [`EVAL_MAX_OPS`] binary operators leaves the
/// case. The error is the number of binary operators recognised when the gate
/// stopped, which is the `script.eval-ops` observed value.
fn eval_gate(input: &[u8]) -> Result<(), usize> {
    let mut i = 0;
    let n = input.len();
    while i < n && is_ws(input[i]) {
        i += 1;
    }
    if input[i..].starts_with(b"return") {
        let after = i + 6;
        // The keyword must not be the start of a longer identifier.
        if after >= n || !is_ident_char(input[after]) {
            i = after;
        }
    }
    let mut ops = 0;
    let mut digits = 0;
    while i < n {
        let c = input[i];
        if is_ws(c) {
            i += 1;
        } else if c.is_ascii_digit() {
            digits += 1;
            i += 1;
        } else if c == b'(' || c == b')' || c == b'.' {
            i += 1;
        } else if c == b'+' || c == b'-' || c == b'*' || c == b'/' || c == b'%' {
            ops += 1;
            if ops > EVAL_MAX_OPS {
                return Err(ops);
            }
            i += 1;
        } else {
            // A letter other than the `return` keyword, a quote, a bracket,
            // a comma, an assignment, a comparison: outside the grammar.
            return Err(ops);
        }
    }
    if digits == 0 {
        return Err(ops);
    }
    Ok(())
}

fn main() {
    // Write one outcome line to stdout so a regression test can tell a
    // refusal from a dispatch. A closed pipe or a failed write is not a
    // target failure, so the line is written leniently.
    let outcome = run();
    let _ = writeln!(std::io::stdout(), "{outcome}");
}

/// Read one bounded input, dispatch it, and return the outcome line.
fn run() -> &'static str {
    let mut buf = Vec::new();
    // Read at most one byte past the cap: that is enough to tell an
    // admissible input from an oversize one without allocating more than the
    // bound allows, so the read itself stays inside `CHUNK_BYTES + 1`.
    let read = std::io::stdin().take(CHUNK_BYTES + 1).read_to_end(&mut buf);
    if let Err(error) = read {
        // A stdin failure is not a fuzz input. Report it and stop rather than
        // dispatch on a partial read.
        ferroan_diag::log_error("script.fuzz", &error);
        return "read-error";
    }
    if buf.len() > CHUNK_BYTES as usize {
        // Oversize input is refused before dispatch and reported on
        // `script.chunk-bytes`; it is not truncated into an admissible prefix.
        let _ = admit_source_len(buf.len());
        return "refused script.chunk-bytes";
    }
    match buf.first() {
        None => "empty",
        Some(&0) => {
            queue_case(&buf[1..]);
            "case queue"
        }
        Some(&1) => {
            memory_case(&buf[1..]);
            "case memory"
        }
        Some(&2) => {
            clock_case(&buf[1..]);
            "case clock"
        }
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
        if queue.len() > EVENT_RETAIN {
            // The library's retain cap regressed: report it on
            // `script.event-retain` and stop posting. The check runs in every
            // build, not only in debug, so a release fuzz run cannot miss it.
            refuse(
                SCRIPT_EVENT_RETAIN,
                Kind::Hard,
                EVENT_RETAIN as u64,
                queue.len() as u64,
                "script.fuzz",
            );
            break;
        }
        if index % 3 == 0 {
            let _ = queue.pop();
        }
    }
}

fn memory_case(rest: &[u8]) {
    let mut request = [0u8; 8];
    zero_filled(&mut request, rest);
    let bytes = u64::from_be_bytes(request);
    if let Ok(thread) = ScriptThread::start() {
        // The decoded request rides through to the boundary operation, which
        // refuses it past the limit before the native memory call. The harness
        // does not check it separately; the operation is what enforces it.
        let _ = thread.memory_grow(bytes, GROW_SOURCE);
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

fn eval_case(input: &[u8]) -> &'static str {
    // Only bounded straight-line arithmetic reaches the VM. A chunk that
    // never returns (a loop, a call, a recursion) is refused here, on
    // `script.eval-ops`, before the synchronous native call.
    if let Err(ops) = eval_gate(input) {
        refuse(
            SCRIPT_EVAL_OPS,
            Kind::Hard,
            EVAL_MAX_OPS as u64,
            ops as u64,
            "script.eval",
        );
        return "refused script.eval-ops";
    }
    if let Ok(thread) = ScriptThread::start() {
        let _ = thread.eval(input);
    }
    "case eval"
}

#[cfg(test)]
mod tests {
    use super::{EVAL_MAX_OPS, eval_gate};

    /// The admitted language is straight-line arithmetic: an optional `return`
    /// over decimal literals, `.`, `+ - * / %`, parentheses and whitespace.
    /// These inputs have no loop, call, recursion or identifier, so the VM
    /// runs them to completion.
    #[test]
    fn bounded_arithmetic_is_admitted() {
        assert!(eval_gate(b"return 1").is_ok());
        assert!(eval_gate(b"return 40 + 2").is_ok());
        assert!(eval_gate(b"return 1+2*3-4/5").is_ok());
        assert!(eval_gate(b"  return\t1\r\n").is_ok());
        assert!(eval_gate(b"return(1+2)").is_ok());
        assert!(eval_gate(b"return -1").is_ok());
        assert!(eval_gate(b"1 + 2").is_ok());
        // Exactly the operation budget is still admitted.
        let mut at_budget = b"return 1".to_vec();
        for _ in 0..EVAL_MAX_OPS {
            at_budget.extend_from_slice(b"+1");
        }
        assert!(eval_gate(&at_budget).is_ok());
    }

    /// A loop, a call or a recursion can never appear in the admitted grammar,
    /// and each of these is refused before the VM. `while true do end` is the
    /// input that made the unfixed target run forever.
    #[test]
    fn unbounded_or_foreign_input_is_refused() {
        assert!(eval_gate(b"while true do end").is_err());
        assert!(eval_gate(b"repeat until true").is_err());
        assert!(eval_gate(b"for i = 1, 10 do end return 1").is_err());
        assert!(eval_gate(b"function f() return f() end return f()").is_err());
        assert!(eval_gate(b"return x").is_err());
        assert!(eval_gate(b"RETURN 1").is_err());
        assert!(eval_gate(b"return1").is_err());
        assert!(eval_gate(b"return").is_err());
        assert!(eval_gate(b"return +").is_err());
        assert!(eval_gate(b"return 1 ;").is_err());
        assert!(eval_gate(b"return {1}").is_err());
        assert!(eval_gate(b"return 1 == 2").is_err());
        assert!(eval_gate(b"return \"a\"").is_err());
    }

    /// One operator past the budget is refused, and the error is the count the
    /// gate recognised when it stopped: the `script.eval-ops` observed value.
    #[test]
    fn the_operation_budget_is_enforced() {
        let mut over = b"return 1".to_vec();
        for _ in 0..=EVAL_MAX_OPS {
            over.extend_from_slice(b"+1");
        }
        assert_eq!(eval_gate(&over), Err(EVAL_MAX_OPS + 1));
        // A grammar violation reports the operators seen before it.
        assert_eq!(eval_gate(b"while true do end"), Err(0));
        assert_eq!(eval_gate(b"return 1 + 2 + ;"), Err(2));
    }
}

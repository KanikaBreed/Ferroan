// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restores the pinned engine's saved-thread fixtures through the shim and
//! runs each scenario's verify, the evidence P4.27a names.
//!
//! `fixtures/exec-thread/` holds four scenarios copied byte for byte from the
//! pinned `slua` tree's `tests/conformance/exec/` directory
//! (`secondlife/slua` at `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1`): the
//! compiled asset (`exec3.0-ares7.0.sluac`), the `serializeState` payload the
//! engine saved from it (`exec3.0-ares7.0.state`) and the scenario's source.
//! There, the `SLExecutor golden fixtures` test (`SLGoldenFixtures.test.cpp`,
//! the case at 451) restores every committed state, serializes it again
//! immediately, runs the scenario's verify and serializes once more at the
//! end. Here the same flow runs through Ferroan's shim (`SavedThread::open`
//! over the engine's `restoreState`): the registers are read and compared
//! with the registers the payload itself records — the pinned engine's own
//! `serializeState` output, read back by [`payload_registers`] — the verify
//! dispatches and resumes, both re-serialized payloads are re-opened onto the
//! same asset and checked again, and the printed lines and the dispatched
//! event are compared with the pinned verify's expectations, kept as the
//! excerpt fixture `verify-excerpt.cpp` and read back by
//! [`the_verify_literals_match_the_pinned_excerpt`]. The payload is the
//! executor state only — sleep, memory limit, fault, the state registers and
//! the thread blob; host state is P4.27b and is not in it.

#![cfg(feature = "golden-fixtures")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::{
    DEFAULT_MEMORY_LIMIT, EVENT_MOVING_START, ExecError, RUN_OK, RUN_PREEMPTED, STATE_BYTES,
    SavedRegisters, SavedThread,
};
use sha2::{Digest, Sha256};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/exec-thread");

/// The resumes one restore-to-completion loop may need. A scenario's handler
/// finishes in a few windows of the shim's bounded run; the cap is the
/// safety net, and hitting it fails the test.
const RESUME_CAP: usize = 512;

fn fixture(rel: &str) -> &'static [u8] {
    match rel {
        "between-handlers/exec3.0-ares7.0.sluac" => {
            include_bytes!("../../../fixtures/exec-thread/between-handlers/exec3.0-ares7.0.sluac")
        }
        "between-handlers/exec3.0-ares7.0.state" => {
            include_bytes!("../../../fixtures/exec-thread/between-handlers/exec3.0-ares7.0.state")
        }
        "between-handlers/source.lua" => {
            include_bytes!("../../../fixtures/exec-thread/between-handlers/source.lua")
        }
        "between-handlers-lsl/exec3.0-ares7.0.sluac" => {
            include_bytes!(
                "../../../fixtures/exec-thread/between-handlers-lsl/exec3.0-ares7.0.sluac"
            )
        }
        "between-handlers-lsl/exec3.0-ares7.0.state" => {
            include_bytes!(
                "../../../fixtures/exec-thread/between-handlers-lsl/exec3.0-ares7.0.state"
            )
        }
        "between-handlers-lsl/source.lsl" => {
            include_bytes!("../../../fixtures/exec-thread/between-handlers-lsl/source.lsl")
        }
        "verify-excerpt.cpp" => {
            include_bytes!("../../../fixtures/exec-thread/verify-excerpt.cpp")
        }
        "yielded-handler-lsl/exec3.0-ares7.0.sluac" => {
            include_bytes!(
                "../../../fixtures/exec-thread/yielded-handler-lsl/exec3.0-ares7.0.sluac"
            )
        }
        "yielded-handler-lsl/exec3.0-ares7.0.state" => {
            include_bytes!(
                "../../../fixtures/exec-thread/yielded-handler-lsl/exec3.0-ares7.0.state"
            )
        }
        "yielded-handler-lsl/source.lsl" => {
            include_bytes!("../../../fixtures/exec-thread/yielded-handler-lsl/source.lsl")
        }
        "yielded-main/exec3.0-ares7.0.sluac" => {
            include_bytes!("../../../fixtures/exec-thread/yielded-main/exec3.0-ares7.0.sluac")
        }
        "yielded-main/exec3.0-ares7.0.state" => {
            include_bytes!("../../../fixtures/exec-thread/yielded-main/exec3.0-ares7.0.state")
        }
        "yielded-main/source.lua" => {
            include_bytes!("../../../fixtures/exec-thread/yielded-main/source.lua")
        }
        other => panic!("unknown fixture {other}"),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The digest manifest covers every fixture file, so a swapped or truncated
/// file fails before the restore reads it.
#[test]
fn the_fixture_digest_is_the_pinned_capture() {
    let digest = std::fs::read_to_string(format!("{DIR}/digest.sha256")).unwrap();
    let mut lines = 0;
    for line in digest.lines() {
        let (want, path) = line
            .split_once("  ")
            .unwrap_or_else(|| panic!("a digest line is hash and path: {line}"));
        let got = sha256_hex(fixture(path));
        assert_eq!(got, want, "the digest of {path}");
        lines += 1;
    }
    assert_eq!(lines, 13, "the manifest covers every fixture file");
}

/// A little-endian reader over the payload's fixed layout.
///
/// [`payload_registers`] walks the whole payload with it and
/// [`memory_limit_offset`] stops at the memory-limit field; both validate
/// the tags and the words on the way, so a payload that is not this layout
/// fails the walk rather than reading the wrong bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize, what: &str) -> &'a [u8] {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .unwrap_or_else(|| panic!("the payload ends inside the {what}"));
        let slice = &self.bytes[self.at..end];
        self.at = end;
        slice
    }

    fn u8(&mut self, what: &str) -> u8 {
        self.take(1, what)[0]
    }

    fn u32(&mut self, what: &str) -> u32 {
        let b = self.take(4, what);
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    fn i32(&mut self, what: &str) -> i32 {
        self.u32(what) as i32
    }

    fn u64(&mut self, what: &str) -> u64 {
        let b = self.take(8, what);
        let mut buf = [0u8; 8];
        buf.copy_from_slice(b);
        u64::from_le_bytes(buf)
    }

    fn f32(&mut self, what: &str) -> f32 {
        f32::from_bits(self.u32(what))
    }

    /// A length-prefixed string, skipped: the registers do not read it.
    fn string(&mut self, what: &str) {
        let len = usize::try_from(self.u32(what)).expect("a length fits a usize");
        self.take(len, what);
    }

    /// A length-prefixed section, handed back bounded and stepped over.
    fn section(&mut self, what: &str) -> Reader<'a> {
        let len = usize::try_from(self.u32(what)).expect("a length fits a usize");
        Reader {
            bytes: self.take(len, what),
            at: 0,
        }
    }
}

/// The registers a payload records, read from the payload's own bytes.
///
/// This is the pinned engine's own record, not a Ferroan reading. The
/// committed `.state` files are `Script::serializeState` output
/// (`Executor/src/Script.cpp` 664 at the pin), and the core section it
/// writes — sleep, memory limit, fault, the state registers — is the fixed
/// little-endian layout of `Common/include/Luau/ByteStream.h`.
/// `Script::restoreState` (726) reads that layout back and assigns the six
/// registers straight from it (`mSleep` 886, `mCurrentState` 892,
/// `mCurrentHandler` 894, `mStickyHandler` 895, `mCurrentEvents` 896), and
/// it refuses a payload whose handler register disagrees with its handler
/// thread (`isHandlerActive() != (current_handler != 0)`, the homework check
/// at 868–869), so a payload that opens carries exactly the registers this
/// reads, `handler_active` being `current_handler != 0`.
///
/// [`restore_verify_and_resave`] compares these against what the shim reads
/// back: the engine's record against the engine's read through Ferroan's
/// `ferroan_executor_saved_open`, so a wrong register read there, a swapped
/// field across the C boundary or a wrong mapping in Rust fails the test
/// instead of being enshrined.
///
/// The layout, in the order `restoreState` reads it: the base fingerprint —
/// the `EXEC` tag, major, minor and a zero required-features word — then the
/// concrete fingerprint the same way, then the core section: a u32 byte count
/// and its body of f32 sleep, u32 memory limit, u8 fault kind, the fault and
/// extended fault strings (each a u32 byte count and the bytes), u8 main
/// function complete, u8 the flavor, u32 the API version, s32 the current and
/// next state, and the four u64s current handler, sticky handler, current
/// events and registered handlers; then the thread blob string and the extra
/// section, each a u32 byte count and its bytes. A payload that does not end
/// exactly at the extra section is refused, as `restoreState` refuses it.
fn payload_registers(payload: &[u8]) -> SavedRegisters {
    let mut reader = Reader {
        bytes: payload,
        at: 0,
    };
    // The two fingerprints, each a tag, major, minor and a required-features
    // word the pin leaves zero; `restoreState` refuses a nonzero word.
    for who in ["the base", "the concrete"] {
        let tag = reader.take(4, &format!("{who} fingerprint tag"));
        assert_eq!(tag, b"EXEC", "the {who} fingerprint tag");
        reader.u32(&format!("{who} fingerprint major"));
        reader.u32(&format!("{who} fingerprint minor"));
        assert_eq!(
            reader.u64(&format!("{who} required features")),
            0,
            "the {who} required features"
        );
    }
    let mut core = reader.section("the core section");
    let sleep = core.f32("the sleep");
    core.u32("the memory limit");
    core.u8("the fault kind");
    core.string("the fault string");
    core.string("the extended fault string");
    core.u8("the main function complete flag");
    core.u8("the flavor");
    core.u32("the api version");
    let current_state = core.i32("the current state");
    core.i32("the next state");
    let current_handler = core.u64("the current handler") as i64;
    let sticky_handler = core.u64("the sticky handler") as i64;
    let current_events = core.u64("the current events") as i64;
    core.u64("the registered handlers");
    assert_eq!(
        core.at,
        core.bytes.len(),
        "the core section ends at its fields"
    );
    reader.string("the thread blob");
    reader.section("the extra section");
    assert_eq!(
        reader.at,
        reader.bytes.len(),
        "the payload ends at the extra section"
    );
    SavedRegisters {
        current_handler,
        sticky_handler,
        current_events,
        current_state,
        handler_active: current_handler != 0,
        sleep,
    }
}

/// The absolute byte offset of the payload's u32 memory-limit field.
///
/// The layout `restoreState` reads (`Executor/src/Script.cpp` 726 at the
/// pin): the base fingerprint — the `EXEC` tag, major, minor and a zero
/// required-features word — then the concrete fingerprint the same way, then
/// the core section: a u32 byte count, the f32 sleep and the u32 memory
/// limit. The walk validates the tags and the words, so a payload that is
/// not this layout fails here rather than patching the wrong bytes.
fn memory_limit_offset(payload: &[u8]) -> usize {
    let mut reader = Reader {
        bytes: payload,
        at: 0,
    };
    for who in ["the base", "the concrete"] {
        let tag = reader.take(4, &format!("{who} fingerprint tag"));
        assert_eq!(tag, b"EXEC", "the {who} fingerprint tag");
        reader.u32(&format!("{who} fingerprint major"));
        reader.u32(&format!("{who} fingerprint minor"));
        assert_eq!(
            reader.u64(&format!("{who} required features")),
            0,
            "the {who} required features"
        );
    }
    let core_at = reader.at;
    let core_len =
        usize::try_from(reader.u32("the core section length")).expect("a length fits a usize");
    reader.f32("the sleep");
    let limit_at = reader.at;
    assert!(
        limit_at + 4 <= core_at + 4 + core_len && core_at + 4 + core_len <= payload.len(),
        "the memory-limit field is inside the core section"
    );
    limit_at
}

/// The payload's bytes with its u32 memory-limit field set to `limit`.
fn with_memory_limit(payload: &[u8], limit: u32) -> Vec<u8> {
    let at = memory_limit_offset(payload);
    let mut out = payload.to_vec();
    out[at..at + 4].copy_from_slice(&limit.to_le_bytes());
    out
}

/// The `script.restored-memory` refusal count in this process's diag.
fn restored_memory_refusals() -> u64 {
    const PREFIX: &str =
        "ferroan_limit_hits_total{limit=\"script.restored-memory\",action=\"refuse\"}";
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(PREFIX))
        .and_then(|rest| rest.trim().parse().ok())
        .unwrap_or(0)
}

/// One scenario's fixture set and what its verify reports. The registers are
/// not a constant here: they are the payload's own record, read by
/// [`payload_registers`] at the open and compared with what the shim reads
/// back; the printed lines and the dispatched event are the pinned excerpt's,
/// read back by [`the_verify_literals_match_the_pinned_excerpt`].
struct Scenario {
    name: &'static str,
    /// The printed lines the scenario's verify checks through
    /// `moving_start`, one per line, in the host capture's order.
    prints: &'static str,
    /// The verify resumes a handler in flight to completion before
    /// dispatching, the two scenarios captured mid-handler.
    resumed_first: bool,
}

/// An SLua script resting between handlers: a table, a buffer, a vector, a
/// coroutine suspended inside its yield and a closure upvalue that kept
/// counting. The verify dispatches `moving_start` and checks every observable
/// survived the round trip.
const BETWEEN_HANDLERS: Scenario = Scenario {
    name: "between-handlers",
    prints: "counter ok\ntable ok\nbuffer ok\nvector ok\ncoroutine ok\nupvalue ok",
    resumed_first: false,
};

/// An SLua main function suspended mid-loop. The verify resumes it to
/// completion, then checks `done ok` through `moving_start`.
const YIELDED_MAIN: Scenario = Scenario {
    name: "yielded-main",
    prints: "done ok",
    resumed_first: true,
};

/// An LSL script resting between handlers, its `state_entry` already run.
/// The verify checks `counter ok` through `moving_start`.
const BETWEEN_HANDLERS_LSL: Scenario = Scenario {
    name: "between-handlers-lsl",
    prints: "counter ok",
    resumed_first: false,
};

/// An LSL `state_entry` suspended mid-loop. The verify resumes the handler in
/// flight to completion, then checks `done ok` through `moving_start`.
const YIELDED_HANDLER_LSL: Scenario = Scenario {
    name: "yielded-handler-lsl",
    prints: "done ok",
    resumed_first: true,
};

/// Resumes the handler in flight to completion, the engine's own
/// `resumeToCompletion`: bank and zero, resume, repeat while preempted.
fn resume_to_completion(saved: &mut SavedThread) -> ferroan_scripting::SavedRun {
    let mut resumes = 0;
    let mut run = saved.resume().expect("the resume ran");
    while run.status == RUN_PREEMPTED {
        resumes += 1;
        assert!(
            resumes <= RESUME_CAP,
            "the script did not finish in {RESUME_CAP} resumes"
        );
        run = saved.resume().expect("the resume ran");
    }
    assert_eq!(
        run.status,
        RUN_OK,
        "the resume ended with {}",
        run.status_name()
    );
    run
}

/// Dispatches `moving_start`, the event every scenario's verify checks with.
fn dispatch_moving_start(saved: &mut SavedThread) -> ferroan_scripting::SavedRun {
    let run = saved
        .dispatch(EVENT_MOVING_START)
        .expect("the dispatch ran");
    assert_eq!(
        run.status,
        RUN_OK,
        "moving_start ended with {}",
        run.status_name()
    );
    run
}

fn printed_text(run: &ferroan_scripting::SavedRun) -> String {
    String::from_utf8(run.printed.clone()).expect("the prints are utf-8")
}

/// Runs one scenario's verify the way the pinned test runs it: resume the
/// handler in flight to completion first when the scenario was captured
/// mid-handler, then dispatch `moving_start`. The pinned `dispatch` helper
/// requires the Ok status and the pinned `resumeToCompletion` requires the
/// final Ok; both are asserted here. The reply is the host's whole print
/// capture, one line each.
fn run_verify(scenario: &Scenario, saved: &mut SavedThread) -> String {
    if scenario.resumed_first {
        resume_to_completion(saved);
    }
    printed_text(&dispatch_moving_start(saved))
}

/// Serializes the thread again. The golden test serializes at two points —
/// "Make sure we can serialize it again immediately after we load" and the
/// final sanity check — and both calls below are this one; the payload is
/// not empty, the engine always writes a header, and the callers re-open
/// both re-saved payloads, so the re-serialization is checked by the same
/// comparison that can fail.
fn save_payload(saved: &mut SavedThread, when: &str) -> Vec<u8> {
    let mut buf = Vec::new();
    saved.save(&mut buf).expect("the save ran");
    assert!(!buf.is_empty(), "the {when} payload is not empty");
    buf
}

/// The golden test's load case for one scenario, through the shim: restore,
/// read the registers and compare them with the payload's own record,
/// serialize immediately, run the verify, serialize again, then re-open both
/// re-saved payloads onto the same asset — the first through the whole verify
/// again, the second through its registers and a clean dispatch.
fn restore_verify_and_resave(scenario: &Scenario) {
    let asset = fixture(&format!("{}/exec3.0-ares7.0.sluac", scenario.name));
    let state = fixture(&format!("{}/exec3.0-ares7.0.state", scenario.name));
    // The payload's own record: what the pinned engine wrote when it saved
    // the scenario, and what `restoreState` assigns back onto the instance.
    let recorded = payload_registers(state);
    let (mut saved, registers) = match SavedThread::open(asset, state) {
        Ok((saved, registers)) => (saved, registers),
        Err(error) => panic!("the fixture {} did not restore: {error}", scenario.name),
    };
    assert_eq!(
        registers, recorded,
        "{}: the open reads the registers the payload records",
        scenario.name
    );

    // The pinned load case serializes immediately after the load, before the
    // verify. That payload is re-opened below and checked by the same
    // comparison that can fail.
    let immediately = save_payload(&mut saved, "immediately-after-load");
    let printed = run_verify(scenario, &mut saved);
    assert_eq!(
        printed, scenario.prints,
        "{}: the restored script reports what it held",
        scenario.name
    );

    // The pinned load case serializes once more at the end.
    let after = save_payload(&mut saved, "after-the-verify");

    // The re-opened immediately-saved payload must carry the same registers
    // the first payload recorded and print the same lines, so the
    // re-serialization is checked against the first restore rather than only
    // against non-emptiness.
    let (mut again, registers_again) = match SavedThread::open(asset, &immediately) {
        Ok((saved, registers)) => (saved, registers),
        Err(error) => panic!(
            "{}: the immediately-saved payload did not restore: {error}",
            scenario.name
        ),
    };
    assert_eq!(
        registers_again, recorded,
        "{}: the immediately-saved payload carries the same registers",
        scenario.name
    );
    let printed_again = run_verify(scenario, &mut again);
    assert_eq!(
        printed_again, scenario.prints,
        "{}: the immediately-saved payload reports the same lines",
        scenario.name
    );

    // The after-the-verify payload is the engine's record of the state the
    // verify left: its registers are compared with its own record, and it
    // must dispatch again cleanly. Its prints are not the verify's lines —
    // between-handlers' coroutine and upvalue advanced past what the verify
    // checks — so only the registers and the clean dispatch are compared.
    // The verify advanced the state — moving_start completed, which zeroes
    // `current_handler` and leaves `sticky_handler` on the dispatched bit
    // (`Script.cpp` 349-350, 601-608; that derivation is Ferroan's reading
    // of the engine, the record compared here is the engine's own) — so the
    // after record must differ from the pre-verify one: a payload that
    // ignored the verify would not differ.
    let (mut third, registers_third) = match SavedThread::open(asset, &after) {
        Ok((saved, registers)) => (saved, registers),
        Err(error) => panic!(
            "{}: the after-the-verify payload did not restore: {error}",
            scenario.name
        ),
    };
    let recorded_after = payload_registers(&after);
    assert_eq!(
        registers_third, recorded_after,
        "{}: the open reads the registers the after-the-verify payload records",
        scenario.name
    );
    assert_ne!(
        recorded_after, recorded,
        "{}: the verify advanced the state the after-the-verify payload records",
        scenario.name
    );
    let run = third
        .dispatch(EVENT_MOVING_START)
        .expect("the dispatch ran");
    assert_eq!(
        run.status, RUN_OK,
        "{}: the re-opened payload dispatches cleanly",
        scenario.name
    );
}

/// An SLua script resting between handlers: a table, a buffer, a vector, a
/// coroutine suspended inside its yield and a closure upvalue that kept
/// counting. The verify dispatches `moving_start` and checks every
/// observable survived the round trip.
#[test]
fn between_handlers_restores_and_reports() {
    restore_verify_and_resave(&BETWEEN_HANDLERS);
}

/// An SLua main function suspended mid-loop: the restore resumes it where it
/// stopped, it finishes, and `moving_start` then sees the completed sum. The
/// pinned verify also checks `isMainFunctionComplete` there; the shim does
/// not expose that register, and the resume answering Ok plus the completed
/// sum is what this harness can check — the gap is recorded in the fixtures
/// README.
#[test]
fn yielded_main_restores_and_completes() {
    restore_verify_and_resave(&YIELDED_MAIN);
}

/// An LSL script resting between handlers, its `state_entry` already run:
/// the registers read as the fixture's verify reads them, and `moving_start`
/// then sees the counter the saved state held.
#[test]
fn between_handlers_lsl_restores_and_reports() {
    restore_verify_and_resave(&BETWEEN_HANDLERS_LSL);
}

/// An LSL `state_entry` suspended mid-loop: the restore resumes the handler
/// in flight inside that handler, it finishes, and `moving_start` then sees
/// the loop's result.
#[test]
fn yielded_handler_lsl_restores_and_completes() {
    restore_verify_and_resave(&YIELDED_HANDLER_LSL);
}

/// The quoted strings of the excerpt block's one `checkCapture(ts.host.
/// printed, {...})` call, in the host capture's order.
fn excerpt_prints(block: &str, scenario: &str) -> Vec<String> {
    const OPEN: &str = "checkCapture(ts.host.printed, {";
    let open = block
        .find(OPEN)
        .map(|at| at + OPEN.len())
        .unwrap_or_else(|| panic!("the {scenario} entry captures its prints"));
    let close = block[open..]
        .find("});")
        .map(|at| at + open)
        .unwrap_or_else(|| panic!("the {scenario} capture closes"));
    block[open..close]
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The printed lines and the dispatched event the tests above assert as
/// literals are the pinned excerpt's: for every scenario, the excerpt's
/// verify dispatches `moving_start` and its `checkCapture` lists exactly the
/// lines the scenario asserts. The excerpt is the fixture the literals
/// transcribe and `digest.sha256` covers it, so a changed literal or a
/// swapped excerpt fails here; the excerpt itself is checkable against the
/// pinned tree by diffing it against `tests/SLGoldenFixtures.test.cpp` at
/// `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1`, as the fixtures README says.
#[test]
fn the_verify_literals_match_the_pinned_excerpt() {
    let text = std::str::from_utf8(fixture("verify-excerpt.cpp")).expect("the excerpt is utf-8");
    for scenario in [
        &BETWEEN_HANDLERS,
        &YIELDED_MAIN,
        &BETWEEN_HANDLERS_LSL,
        &YIELDED_HANDLER_LSL,
    ] {
        // The marker carries the closing quote and comma, so a scenario name
        // that prefixes another (`between-handlers` and
        // `between-handlers-lsl`) still matches its own entry only. The
        // block ends at the next entry, so the checks below read this
        // scenario's verify alone and not a later entry's.
        let marker = format!("{{\"{}\",", scenario.name);
        let start = text
            .find(&marker)
            .unwrap_or_else(|| panic!("the excerpt has a {} entry", scenario.name));
        let rest = start + marker.len();
        let end = text[rest..]
            .find("\n    {\"")
            .map_or(text.len(), |at| rest + at);
        let block = &text[start..end];
        assert!(
            block.contains("dispatch(ts.exec, LSLEvent::MovingStart);"),
            "{}: the pinned verify dispatches moving_start",
            scenario.name
        );
        let prints = excerpt_prints(block, scenario.name);
        assert_eq!(
            prints.join("\n"),
            scenario.prints,
            "{}: the asserted lines are the excerpt's",
            scenario.name
        );
    }
}

/// A payload past [`STATE_BYTES`] is refused before the engine reads it, on
/// the limit's readout.
#[test]
fn a_payload_past_the_cap_is_refused() {
    let asset = fixture("between-handlers-lsl/exec3.0-ares7.0.sluac");
    let state = vec![0u8; STATE_BYTES as usize + 1];
    let error = SavedThread::open(asset, &state)
        .expect_err("the payload is past the cap")
        .to_string();
    assert!(
        error.contains("past its byte cap"),
        "the refusal names the cap: {error}"
    );
}

/// An asset past the shim's asset cap is refused before the engine reads it.
#[test]
fn an_asset_past_the_cap_is_refused() {
    let asset = vec![0u8; ferroan_scripting::ASSET_BYTES as usize + 1];
    let state = fixture("between-handlers-lsl/exec3.0-ares7.0.state");
    let error = SavedThread::open(&asset, state)
        .expect_err("the asset is past the cap")
        .to_string();
    assert!(
        error.contains("past its byte cap"),
        "the refusal names the cap: {error}"
    );
}

/// A truncated payload is refused by the engine's own parse, cleanly: the
/// whole payload is parsed before anything is touched, so the failure leaves
/// nothing half-restored.
#[test]
fn a_truncated_payload_is_refused_cleanly() {
    let asset = fixture("between-handlers-lsl/exec3.0-ares7.0.sluac");
    let full = fixture("between-handlers-lsl/exec3.0-ares7.0.state");
    let truncated = &full[..full.len() / 2];
    let error = SavedThread::open(asset, truncated)
        .expect_err("the truncated payload is refused")
        .to_string();
    assert!(!error.is_empty(), "the refusal carries the engine's text");
}

/// A payload whose flavor disagrees with the asset is refused before it is
/// forked: the LSL payload against an SLua asset's image.
#[test]
fn a_flavor_mismatch_is_refused() {
    let lsl_asset = fixture("between-handlers-lsl/exec3.0-ares7.0.sluac");
    let luau_state = fixture("between-handlers/exec3.0-ares7.0.state");
    let error = SavedThread::open(lsl_asset, luau_state)
        .expect_err("the flavor mismatch is refused")
        .to_string();
    assert!(!error.is_empty(), "the refusal carries the engine's text");
}

/// An event index the registry does not know is refused by the shim before
/// the engine sees it. The engine asserts the name resolves
/// (`LUAU_ASSERT_ALWAYS` at `callEventHandler`, `Script.cpp`), which aborts
/// the process in every build, so the guard in
/// `ferroan_executor_saved_dispatch` is the only thing between a bad index
/// and the abort; without it these dispatches would take the process down
/// instead of answering. The registry at the pin names 43 events
/// (`LSLBuiltins.h` `LUAU_LSL_EVENTS`, `FinalDamage` the last), so `KnownCount`
/// is 44: index 0 and the negative one are below the registry, 44 and the two
/// large ones are at or past its end.
#[test]
fn an_unknown_event_index_is_refused() {
    let (mut saved, _registers) = {
        let asset = fixture("between-handlers-lsl/exec3.0-ares7.0.sluac");
        let state = fixture("between-handlers-lsl/exec3.0-ares7.0.state");
        match SavedThread::open(asset, state) {
            Ok((saved, registers)) => (saved, registers),
            Err(error) => panic!("the fixture did not restore: {error}"),
        }
    };
    for event in [0, -1, 44, 1000, i32::MAX] {
        let error = saved
            .dispatch(event)
            .expect_err("the unknown event index is refused")
            .to_string();
        assert!(
            error.contains("unknown event"),
            "the refusal names the index {event}: {error}"
        );
    }
}

/// Serialises the two memory-limit tests: both assert on the same
/// process-wide diag counter, so side by side they would race.
static LIMIT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A restored payload whose memory limit is above the engine default is
/// refused: the engine's `restoreState` applies the payload's own limit with
/// `setMemoryLimitUnsafe` (`Script.cpp` 887), and Ferroan refuses the
/// session before the handle is handed over, on `script.restored-memory`.
/// The fixture payloads carry the engine default, read from the payload's
/// own record, so the bound is exercised one above it and at the largest
/// limit the engine's own parse accepts.
#[test]
fn a_restored_memory_limit_above_the_default_is_refused() {
    let _guard = LIMIT_TEST_LOCK
        .lock()
        .expect("the other memory-limit test is not running");
    let asset = fixture("between-handlers-lsl/exec3.0-ares7.0.sluac");
    let state = fixture("between-handlers-lsl/exec3.0-ares7.0.state");
    let at = memory_limit_offset(state);
    let recorded = u32::from_le_bytes(state[at..at + 4].try_into().unwrap());
    assert_eq!(
        i64::from(recorded),
        DEFAULT_MEMORY_LIMIT,
        "the fixture payload carries the engine default limit"
    );
    let before = restored_memory_refusals();
    // The first refusal's readout carries the payload's own limit, not the
    // cap: an implementation reporting the bound or a constant fails here.
    // The diag ring keeps an id's first line and suppresses the later ones
    // inside the minute, so the observed value is read from the first.
    let first = DEFAULT_MEMORY_LIMIT as u32 + 1;
    let error = SavedThread::open(asset, &with_memory_limit(state, first))
        .expect_err("the payload's limit is above the default");
    assert!(
        matches!(error, ExecError::MemoryLimit),
        "the refusal is the memory-limit one, got: {error}"
    );
    assert!(
        ferroan_diag::render().contains(&format!(
            "limit script.restored-memory hard refuse configured={DEFAULT_MEMORY_LIMIT} observed={first}"
        )),
        "the readout reports the payload's own limit"
    );
    // The engine's own parse ceiling, INT32_MAX, is above the default too.
    let error = SavedThread::open(asset, &with_memory_limit(state, i32::MAX as u32))
        .expect_err("the payload's limit is above the default");
    assert!(
        matches!(error, ExecError::MemoryLimit),
        "the refusal is the memory-limit one, got: {error}"
    );
    assert_eq!(
        restored_memory_refusals(),
        before + 2,
        "each refusal reports on script.restored-memory"
    );
}

/// A payload whose limit is below the default still restores: the bound is
/// "above the default", not "any change". The engine's own `setMemoryLimit`
/// lowers a limit (`Script.cpp` 1163–1174), so a saved script can carry
/// less; an implementation that refused every limit but the default would
/// fail here.
#[test]
fn a_lowered_memory_limit_still_restores() {
    let _guard = LIMIT_TEST_LOCK
        .lock()
        .expect("the other memory-limit test is not running");
    let asset = fixture("between-handlers-lsl/exec3.0-ares7.0.sluac");
    let state = fixture("between-handlers-lsl/exec3.0-ares7.0.state");
    let recorded = payload_registers(state);
    let before = restored_memory_refusals();
    let (mut saved, registers) = SavedThread::open(asset, &with_memory_limit(state, 65_536))
        .expect("the lowered limit restores");
    assert_eq!(
        registers, recorded,
        "the open reads the registers the payload records"
    );
    let run = saved
        .dispatch(EVENT_MOVING_START)
        .expect("the dispatch ran");
    assert_eq!(
        run.status,
        RUN_OK,
        "the restored script runs under the lowered limit: {}",
        run.status_name()
    );
    assert_eq!(
        restored_memory_refusals(),
        before,
        "a restored session reports no refusal"
    );
}

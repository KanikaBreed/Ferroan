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
//! with what the pinned engine's own semantics leave, the verify dispatches
//! and resumes, both re-serialized payloads are re-opened onto the same asset
//! and checked again, and the printed lines and the dispatched event are
//! compared with the pinned verify's expectations, kept as the excerpt
//! fixture `verify-excerpt.cpp` and read back by
//! [`the_verify_literals_match_the_pinned_excerpt`]. The payload is the
//! executor state only — sleep, memory limit, fault, the state registers and
//! the thread blob; host state is P4.27b and is not in it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::{
    EVENT_MOVING_START, RUN_OK, RUN_PREEMPTED, STATE_BYTES, SavedRegisters, SavedThread,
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

/// `LSLEventBit::StateEntry`, the first event of the engine's registry
/// (`LSLBuiltins.h` `LUAU_LSL_EVENTS`, the bit `1 << (1 - 1)`).
/// `Script::loadDefaultState` writes it to both handler registers whatever
/// the flavor (`Script.cpp` 239-240), `Script::callEventHandler` writes the
/// dispatched event's bit to both and clears that bit from `current_events`
/// (`Script.cpp` 349-350), and a completed handler zeroes `current_handler`
/// and leaves `sticky_handler` (`destroyHandlerThread`, `Script.cpp`
/// 601-608). A preemption leaves both registers as they were.
const STATE_ENTRY_BIT: i64 = 1;

/// `LSLEventBit::MovingStart`, the 29th event of the registry (the bit
/// `1 << 28`): the handler the verify's last dispatch leaves in
/// `sticky_handler` once it completes.
const MOVING_START_BIT: i64 = 1 << 28;

/// One scenario's fixture set, the registers its arrange leaves, and what
/// its verify reports. The register values are derived from the pinned
/// engine at the notes on each constant below; the printed lines and the
/// dispatched event are the pinned excerpt's, read back by
/// [`the_verify_literals_match_the_pinned_excerpt`].
struct Scenario {
    name: &'static str,
    /// The registers the restored script carries, read once at the open:
    /// what the pinned `arrange` lambda leaves in the engine.
    registers: SavedRegisters,
    /// The printed lines the scenario's verify checks through
    /// `moving_start`, one per line, in the host capture's order.
    prints: &'static str,
    /// The verify resumes a handler in flight to completion before
    /// dispatching, the two scenarios captured mid-handler.
    resumed_first: bool,
}

/// The registers the payload saved after the verify carries, every scenario:
/// `moving_start` dispatched and completed is the last handler any of them
/// ran. `callEventHandler` wrote its bit to both registers (`Script.cpp`
/// 349), the completion zeroed `current_handler` and left `sticky_handler`
/// (`Script.cpp` 607), and `moving_start` queues no event. None of the four
/// sleeps: the preemptions are on the clock, not parked, and the verify's
/// dispatches serve any sleep before they run.
const RESTING_AFTER_VERIFY: SavedRegisters = SavedRegisters {
    current_handler: 0,
    sticky_handler: MOVING_START_BIT,
    current_events: 0,
    current_state: 0,
    handler_active: false,
    sleep: 0.0,
};

/// An SLua script resting between handlers. The arrange ran the staged main
/// to completion (`TestScript::start`: `loadDefaultState` then `resume`), so
/// both handler registers carry the StateEntry bit from the load
/// (`Script.cpp` 239-240) and the completed main zeroed `current_handler`
/// (`Script.cpp` 607) while `sticky_handler` kept it. An SLua load leaves no
/// event pending (`Script.cpp` 244), the state is 0 and the script is not
/// parked.
const BETWEEN_HANDLERS: Scenario = Scenario {
    name: "between-handlers",
    registers: SavedRegisters {
        current_handler: 0,
        sticky_handler: STATE_ENTRY_BIT,
        current_events: 0,
        current_state: 0,
        handler_active: false,
        sleep: 0.0,
    },
    prints: "counter ok\ntable ok\nbuffer ok\nvector ok\ncoroutine ok\nupvalue ok",
    resumed_first: false,
};

/// An SLua main function suspended mid-loop. The arrange loaded the default
/// state — both handler registers the StateEntry bit (`Script.cpp`
/// 239-240) — and resumed until preempted; the preemption leaves the
/// registers as they were and the handler thread alive, so the staged main
/// is the handler in flight and no event is pending (an SLua load leaves
/// none, `Script.cpp` 244).
const YIELDED_MAIN: Scenario = Scenario {
    name: "yielded-main",
    registers: SavedRegisters {
        current_handler: STATE_ENTRY_BIT,
        sticky_handler: STATE_ENTRY_BIT,
        current_events: 0,
        current_state: 0,
        handler_active: true,
        sleep: 0.0,
    },
    prints: "done ok",
    resumed_first: true,
};

/// An LSL script resting between handlers, its `state_entry` already run.
/// The arrange dispatched `state_entry` to completion: `callEventHandler`
/// wrote the StateEntry bit to both registers and cleared it from
/// `current_events` (`Script.cpp` 349-350) — an LSL load leaves that bit
/// pending (`Script.cpp` 244) — and the completion zeroed `current_handler`
/// (`Script.cpp` 607). The state is 0 and no event is left; the pinned
/// verify checks both through the registers.
const BETWEEN_HANDLERS_LSL: Scenario = Scenario {
    name: "between-handlers-lsl",
    registers: SavedRegisters {
        current_handler: 0,
        sticky_handler: STATE_ENTRY_BIT,
        current_events: 0,
        current_state: 0,
        handler_active: false,
        sleep: 0.0,
    },
    prints: "counter ok",
    resumed_first: false,
};

/// An LSL `state_entry` suspended mid-loop. The arrange dispatched it until
/// preempted: both handler registers carry the StateEntry bit
/// (`Script.cpp` 349), the bit was cleared from `current_events` as the
/// dispatch started (`Script.cpp` 350) and the loop queues no event, so the
/// state_entry is the handler in flight and nothing awaits dispatch.
const YIELDED_HANDLER_LSL: Scenario = Scenario {
    name: "yielded-handler-lsl",
    registers: SavedRegisters {
        current_handler: STATE_ENTRY_BIT,
        sticky_handler: STATE_ENTRY_BIT,
        current_events: 0,
        current_state: 0,
        handler_active: true,
        sleep: 0.0,
    },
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
/// read and compare the registers, serialize immediately, run the verify,
/// serialize again, then re-open both re-saved payloads onto the same asset
/// — the first through the whole verify, the second through its registers
/// and a clean dispatch.
fn restore_verify_and_resave(scenario: &Scenario) {
    let asset = fixture(&format!("{}/exec3.0-ares7.0.sluac", scenario.name));
    let state = fixture(&format!("{}/exec3.0-ares7.0.state", scenario.name));
    let (mut saved, registers) = match SavedThread::open(asset, state) {
        Ok((saved, registers)) => (saved, registers),
        Err(error) => panic!("the fixture {} did not restore: {error}", scenario.name),
    };
    assert_eq!(
        registers, scenario.registers,
        "{}: the registers the arrange left",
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
    // and print the same lines, so the re-serialization is checked against
    // the first restore rather than only against non-emptiness.
    let (mut again, registers_again) = match SavedThread::open(asset, &immediately) {
        Ok((saved, registers)) => (saved, registers),
        Err(error) => panic!(
            "{}: the immediately-saved payload did not restore: {error}",
            scenario.name
        ),
    };
    assert_eq!(
        registers_again, scenario.registers,
        "{}: the immediately-saved payload carries the same registers",
        scenario.name
    );
    let printed_again = run_verify(scenario, &mut again);
    assert_eq!(
        printed_again, scenario.prints,
        "{}: the immediately-saved payload reports the same lines",
        scenario.name
    );

    // The after-the-verify payload captured the advanced state: its
    // registers must show moving_start as the last completed handler, and it
    // must dispatch again cleanly. Its prints are not the verify's lines —
    // between-handlers' coroutine and upvalue advanced past what the verify
    // checks — so only the registers and the clean dispatch are compared.
    let (mut third, registers_third) = match SavedThread::open(asset, &after) {
        Ok((saved, registers)) => (saved, registers),
        Err(error) => panic!(
            "{}: the after-the-verify payload did not restore: {error}",
            scenario.name
        ),
    };
    assert_eq!(
        registers_third, RESTING_AFTER_VERIFY,
        "{}: the after-the-verify payload rests after moving_start",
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

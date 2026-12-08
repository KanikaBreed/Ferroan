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
//! the case at 451) restores every committed state and runs the scenario's
//! verify against it; here the same restore runs through Ferroan's shim
//! (`SavedThread::open` over the engine's `restoreState`), the registers are
//! read, the verify dispatches and resumes, and the thread is serialized
//! again. The payload is the executor state only — sleep, memory limit,
//! fault, the state registers and the thread blob; host state is P4.27b and
//! is not in it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::{EVENT_MOVING_START, RUN_OK, RUN_PREEMPTED, STATE_BYTES, SavedThread};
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
    assert_eq!(lines, 12, "the manifest covers every fixture file");
}

/// Restores one scenario's payload onto its asset and reports the registers.
fn open_scenario(scenario: &str) -> (SavedThread, ferroan_scripting::SavedRegisters) {
    let asset = fixture(&format!("{scenario}/exec3.0-ares7.0.sluac"));
    let state = fixture(&format!("{scenario}/exec3.0-ares7.0.state"));
    match SavedThread::open(asset, state) {
        Ok((saved, registers)) => (saved, registers),
        Err(error) => panic!("the fixture {scenario} did not restore: {error}"),
    }
}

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

/// Serializes the thread again; the golden test's "serialize it again
/// immediately after we load" and the final sanity check, in one.
fn save_again(saved: &mut SavedThread) {
    let mut buf = Vec::new();
    saved.save(&mut buf).expect("the save ran");
    assert!(!buf.is_empty(), "the payload is not empty");
}

/// An SLua script resting between handlers: a table, a buffer, a vector, a
/// coroutine suspended inside its yield and a closure upvalue that kept
/// counting. The verify dispatches `moving_start` and checks every
/// observable survived the round trip.
#[test]
fn between_handlers_restores_and_reports() {
    let (mut saved, registers) = open_scenario("between-handlers");
    assert!(
        !registers.handler_active,
        "a resting script has no handler in flight"
    );
    assert_eq!(registers.current_events, 0, "no event awaits dispatch");
    assert_eq!(registers.current_state, 0, "an SLua script has one state");

    let run = dispatch_moving_start(&mut saved);
    assert_eq!(
        printed_text(&run),
        "counter ok\ntable ok\nbuffer ok\nvector ok\ncoroutine ok\nupvalue ok",
        "the restored script reports what it held"
    );
    save_again(&mut saved);
}

/// An SLua main function suspended mid-loop: the restore resumes it where it
/// stopped, it finishes, and `moving_start` then sees the completed sum.
#[test]
fn yielded_main_restores_and_completes() {
    let (mut saved, registers) = open_scenario("yielded-main");
    assert!(
        registers.handler_active,
        "the staged main is the handler in flight"
    );

    resume_to_completion(&mut saved);
    let run = dispatch_moving_start(&mut saved);
    assert_eq!(printed_text(&run), "done ok");
    save_again(&mut saved);
}

/// An LSL script resting between handlers, its `state_entry` already run:
/// the registers read as the fixture's verify reads them, and `moving_start`
/// then sees the counter the saved state held.
#[test]
fn between_handlers_lsl_restores_and_reports() {
    let (mut saved, registers) = open_scenario("between-handlers-lsl");
    assert!(!registers.handler_active, "no handler in flight");
    assert_eq!(registers.current_state, 0, "the state the save carried");
    assert_eq!(registers.current_events, 0, "no event awaits dispatch");

    let run = dispatch_moving_start(&mut saved);
    assert_eq!(printed_text(&run), "counter ok");
    save_again(&mut saved);
}

/// An LSL `state_entry` suspended mid-loop: the restore resumes the handler
/// in flight inside that handler, it finishes, and `moving_start` then sees
/// the loop's result.
#[test]
fn yielded_handler_lsl_restores_and_completes() {
    let (mut saved, registers) = open_scenario("yielded-handler-lsl");
    assert!(
        registers.handler_active,
        "the state_entry is the handler in flight"
    );

    resume_to_completion(&mut saved);
    let run = dispatch_moving_start(&mut saved);
    assert_eq!(printed_text(&run), "done ok");
    save_again(&mut saved);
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

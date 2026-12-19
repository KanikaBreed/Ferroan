// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F1.13b format-string cases (Q348) against the Phlox recording.
//! The recording is `fixtures/script-oracle/formatstrings.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin: the two
//! script-driven result sections (`os-result`, `iw-result`) say one case per
//! line as `label|value`, the three kill sections (`os-bad`, `os-bad2`,
//! `os-disabled`) stop the script with the pin's shout and termination
//! reason, `iw-over` runs the pin's own over-limit path, and the four
//! `iw-throttle-*` sections are direct calls on the pinned API with the
//! harness clock injected (the recording reads the wake the pin's
//! `NextWakeup` kept). The seven `.lsl` inputs are the scripts the recording
//! is of.
//!
//! The result sections replay here through the default-script run, which
//! installs the same bindings the region start does: every said line must
//! match the recording byte for byte, including the over-limit shout. The
//! kill sections replay through `region_start`, the production path with the
//! kill semantics: the start's answer is the pin's termination reason, the
//! notes carry the says and the shout, and `RegionNote::Killed` carries the
//! message. The disabled section's gate goes through `set_ossl_gate`, the
//! command the region frame sends. The throttle sections replay against
//! [`iw_format_string_with`] with the same injected-clock shapes the
//! recording uses — a per-read advancing clock, a frozen one, and the
//! throttle off — and compare the result, the over-limit flag and the call's
//! last sleep against the recorded wake.
//!
//! The digest (`formatstrings.sha256`, written by the oracle beside the
//! recording) covers the file, so the comparison is against Phlox's own
//! answers, not a Ferroan round trip.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use ferroan_config::Config;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, EngineThrottles, IW_FORMAT_OVER_LIMIT_SHOUT,
    IwFormatOutcome, LslValue, OsslGate, RegionNote, RegionSink, ScheduleError, ScriptThread,
    StartRouting, iw_format_string_with,
};
use uuid::Uuid;

/// The pin the recordings are of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// One section of the recording, in the file's order. The script-driven
/// sections carry the says and the settled state; the kill sections carry
/// the status line's termination reason; the direct-call sections carry the
/// result bytes, the settled state and the wake the call wrote.
struct Section {
    name: String,
    script: Option<String>,
    asset: Option<String>,
    config: Vec<String>,
    says: Vec<(i32, Vec<u8>)>,
    terminated: Option<String>,
    run_state: Option<String>,
    result: Option<Vec<u8>>,
    /// The recorded wake in milliseconds: `None` for the line's absence and
    /// for `wake none`, the pin's `NextWakeup` delta otherwise.
    wake: Option<Option<u64>>,
    queue: Option<usize>,
}

/// The whole recording: the pin and engine header, then the sections.
struct Recording {
    sections: Vec<Section>,
}

fn recording() -> Recording {
    let text = include_str!("../../../fixtures/script-oracle/formatstrings.txt");
    let digest = include_str!("../../../fixtures/script-oracle/formatstrings.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let mut sections: Vec<Section> = Vec::new();
    let mut seen_header = false;
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a recording line has no value: {line}"));
        match key {
            "pin" => {
                assert_eq!(
                    rest, PIN,
                    "formatstrings.txt is not the recording at the pin"
                );
                assert!(!seen_header, "the pin line is not the header");
                seen_header = true;
            }
            "engine" => {
                assert_eq!(
                    rest, "InWorldz.Phlox",
                    "formatstrings.txt was not recorded on the pinned Phlox engine"
                );
                seen_header = true;
            }
            "section" => sections.push(Section {
                name: rest.to_owned(),
                script: None,
                asset: None,
                config: Vec::new(),
                says: Vec::new(),
                terminated: None,
                run_state: None,
                result: None,
                wake: None,
                queue: None,
            }),
            _ => {
                let section = sections
                    .last_mut()
                    .unwrap_or_else(|| panic!("the {key} line precedes every section"));
                match key {
                    "script" => section.script = Some(rest.to_owned()),
                    "asset" => section.asset = Some(rest.to_owned()),
                    "config" => section.config.push(rest.to_owned()),
                    "said" => {
                        let mut words = rest.split(' ');
                        let channel: i32 = words.next().unwrap().parse().unwrap();
                        let bytes = hex_decode(words.next().unwrap());
                        assert!(words.next().is_none(), "a said line has extra words");
                        section.says.push((channel, bytes));
                    }
                    "status" => {
                        section.terminated = Some(
                            rest.split_once("terminated=")
                                .unwrap_or_else(|| panic!("the status line has no reason: {line}"))
                                .1
                                .to_owned(),
                        );
                    }
                    "run-state" => section.run_state = Some(rest.to_owned()),
                    "result" => section.result = Some(hex_decode(rest)),
                    "wake" => {
                        section.wake = Some(if rest == "none" {
                            None
                        } else {
                            Some(rest.parse().unwrap_or_else(|error| {
                                panic!("the wake line is not a number: {line} ({error})")
                            }))
                        })
                    }
                    "queue" => section.queue = Some(rest.parse().unwrap()),
                    "on-run-queue" => {
                        // The pin's per-script run queue after the kill: the
                        // pin kept the killed script off it. Ferroan's region
                        // path keeps no run queue yet; the closed session is
                        // that none survives the kill (docs/found/Q336.md).
                        assert_eq!(rest, "false", "the pin kept the killed script queued");
                    }
                    other => panic!("unknown line in formatstrings.txt: {other}"),
                }
            }
        }
    }
    assert!(
        seen_header,
        "the recording does not open with the pin and engine"
    );
    Recording { sections }
}

fn section<'a>(recording: &'a Recording, name: &str) -> &'a Section {
    recording
        .sections
        .iter()
        .find(|section| section.name == name)
        .unwrap_or_else(|| panic!("the recording has no {name} section"))
}

fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// Collect the notes until the kill note or a quiet window.
fn collect_notes(rx: &mpsc::Receiver<RegionNote>) -> Vec<RegionNote> {
    let mut out = Vec::new();
    while let Ok(note) = rx.recv_timeout(SETTLE) {
        let terminal = matches!(note, RegionNote::Killed { .. } | RegionNote::Fault(_));
        out.push(note);
        if terminal {
            break;
        }
    }
    out
}

fn flatten_says(notes: &[RegionNote]) -> Vec<(i32, Vec<u8>)> {
    notes
        .iter()
        .flat_map(|note| match note {
            RegionNote::Says(says) => says
                .iter()
                .map(|say| (say.channel, say.message.clone()))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect()
}

/// One result section replayed through the default-script run: every said
/// line matches the recording byte for byte, and the script ran to the end.
///
/// Both throttle switches are off, which is what the recording's observables
/// already carry: the script sections ran with `ChatThrottle = false` (so
/// the chat pause never slept) and the walks were small enough that the real
/// clock never moved inside one (so the throttle never wrote its 100 ms);
/// the direct-call sections froze the clock outright. The engine writes a
/// sleep mid-handler as an immediate interrupt, and the default-script run
/// never serves one — a sleep here would park the run where the recording
/// shows a completed script. The switches' effect on the engine itself is
/// proven separately, through the region park and the port's injected-clock
/// tests.
fn replay_result_section(source: &[u8], name: &str, recorded: &Section) {
    assert_eq!(
        recorded.queue,
        Some(0),
        "the {name} recording left events in the queue"
    );
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_engine_throttles(EngineThrottles {
            format_string_throttle: false,
            chat_throttle: false,
        })
        .unwrap();
    let run = worker.run_script_says(source, true).unwrap();
    assert!(
        run.fault.is_none(),
        "the {name} script did not run to the end: {:?}",
        run.fault
    );
    let says: Vec<(i32, Vec<u8>)> = run
        .says
        .iter()
        .map(|say| (say.channel, say.message.clone()))
        .collect();
    assert_eq!(
        says, recorded.says,
        "the {name} section does not match the recording"
    );
    worker.stop().unwrap();
}

/// One kill section replayed through the region start: the start's answer is
/// the pin's termination reason, the notes carry the recorded says, and the
/// kill note carries the same reason.
fn replay_kill_section(
    source: &[u8],
    item: Uuid,
    name: &str,
    recorded: &Section,
    gate: Option<&str>,
) {
    assert_eq!(
        recorded.queue,
        Some(0),
        "the {name} recording left events in the queue"
    );
    let asset = Uuid::parse_str(
        recorded
            .asset
            .as_deref()
            .expect("the section names an asset"),
    )
    .expect("the recording's asset is a UUID");
    let terminated = recorded
        .terminated
        .as_deref()
        .expect("the kill recording has a termination reason");
    let mut worker = ScriptThread::start().unwrap();
    if let Some(ini) = gate {
        // The recording's config line is the section's whole configuration:
        // `Allow_osFormatString=false` in `[OSSL]`, the shape the harness
        // wrote and the gate reads (OsslGate.cs 150-155).
        let config = Config::parse(ini).expect("the gate text parses");
        worker
            .set_ossl_gate(Arc::new(OsslGate::new(&config).expect("the gate reads")))
            .unwrap();
    }
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let result = worker.region_start(
        item,
        asset,
        source,
        CHANGED_REGION_START,
        true,
        sink,
        routing(),
        None,
    );
    match result {
        Err(ScheduleError::Engine(message)) => assert_eq!(
            message, terminated,
            "the {name} start's answer is not the pin's termination reason"
        ),
        Ok(start) => panic!("the {name} kill returned: {start:?}"),
        Err(other) => panic!("the {name} kill refused: {other}"),
    }
    let notes = collect_notes(&rx);
    let says = flatten_says(&notes);
    assert_eq!(
        says, recorded.says,
        "the {name} section does not match the recording"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == terminated),
        "the {name} kill did not end in the kill note: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The over-limit shout's one source: the port's constant and the recording's
/// bytes are the same text.
fn assert_shout_constant(recorded: &Section, index: usize) {
    let (channel, bytes) = recorded
        .says
        .get(index)
        .unwrap_or_else(|| panic!("the section has no said line {index}"));
    assert_eq!(*channel, DEBUG_CHANNEL, "the shout is not on DEBUG_CHANNEL");
    assert_eq!(
        bytes,
        IW_FORMAT_OVER_LIMIT_SHOUT.as_bytes(),
        "the recording's shout is not the port's constant"
    );
}

/// `os-result`: the composite format's cases through the production path.
#[test]
fn the_os_result_section_matches_the_recording() {
    let recording = recording();
    let section = section(&recording, "os-result");
    let source: &[u8] = include_bytes!("../../../fixtures/script-oracle/formatstrings-os.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of formatstrings-os.lsl"
    );
    assert_eq!(
        section.run_state.as_deref(),
        Some("Waiting"),
        "the pin's section did not settle"
    );
    assert_eq!(
        section.says.len(),
        20,
        "the recording does not carry twenty lines"
    );
    replay_result_section(source, "os-result", section);
}

/// `iw-result`: the replacement walk's cases, including the three cut cases
/// whose sampled windows carry the UTF-16 boundary either way a wrong cut
/// would land it.
#[test]
fn the_iw_result_section_matches_the_recording() {
    let recording = recording();
    let section = section(&recording, "iw-result");
    let source: &[u8] = include_bytes!("../../../fixtures/script-oracle/formatstrings-iw.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of formatstrings-iw.lsl"
    );
    assert_eq!(
        section.run_state.as_deref(),
        Some("Waiting"),
        "the pin's section did not settle"
    );
    replay_result_section(source, "iw-result", section);
}

/// `iw-over`: the pin's own over-limit path — the shout on DEBUG_CHANNEL
/// with the port's constant text, the empty answer, and the script going on.
#[test]
fn the_over_limit_section_matches_the_recording() {
    let recording = recording();
    let section = section(&recording, "iw-over");
    let source: &[u8] = include_bytes!("../../../fixtures/script-oracle/formatstrings-iw-over.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of formatstrings-iw-over.lsl"
    );
    assert_eq!(
        section.run_state.as_deref(),
        Some("Waiting"),
        "the pin's section did not settle"
    );
    assert_eq!(section.says.len(), 3, "the section did not say three lines");
    assert_shout_constant(section, 1);
    replay_result_section(source, "iw-over", section);
}

/// `os-bad`: the index past the argument list. The pin's `FormatException`
/// message is the termination reason, byte for byte, and the script dies.
#[test]
fn the_bad_index_kill_matches_the_recording() {
    let recording = recording();
    let section = section(&recording, "os-bad");
    let source: &[u8] = include_bytes!("../../../fixtures/script-oracle/formatstrings-os-bad.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of formatstrings-os-bad.lsl"
    );
    replay_kill_section(source, Uuid::from_u128(0x3481), "os-bad", section, None);
}

/// `os-bad2`: the unclosed format item, the other parse failure.
#[test]
fn the_unclosed_item_kill_matches_the_recording() {
    let recording = recording();
    let section = section(&recording, "os-bad2");
    let source: &[u8] = include_bytes!("../../../fixtures/script-oracle/formatstrings-os-bad2.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of formatstrings-os-bad2.lsl"
    );
    replay_kill_section(source, Uuid::from_u128(0x3482), "os-bad2", section, None);
}

/// `os-disabled`: the gate's per-function refusal. The recording's config
/// line is the section's whole configuration, and the kill carries the
/// gate's exact text.
#[test]
fn the_disabled_gate_kill_matches_the_recording() {
    let recording = recording();
    let section = section(&recording, "os-disabled");
    let source: &[u8] =
        include_bytes!("../../../fixtures/script-oracle/formatstrings-os-disabled.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of formatstrings-os-disabled.lsl"
    );
    assert_eq!(
        section.config,
        vec!["Allow_osFormatString=false".to_owned()],
        "the section's configuration is not the one the gate reads"
    );
    replay_kill_section(
        source,
        Uuid::from_u128(0x3483),
        "os-disabled",
        section,
        Some("[OSSL]\nAllow_osFormatString = false\n"),
    );
}

/// The recording's four direct-call sections against the port's injected
/// clock: the result bytes, the settled state the wake agrees with, and the
/// wake itself. The call shapes are the recording's own (the harness's
/// `DirectCall` arguments): `{0}|{1}` over "a" and "b" for the three
/// throttle states, and the over-limit pair for the fourth.
#[test]
fn the_throttle_sections_match_the_recording() {
    let recording = recording();

    // A: the throttle on with the clock advancing one millisecond per read.
    let advanced = section(&recording, "iw-throttle-advanced");
    let now = Cell::new(1_000_000u64);
    let outcome = iw_format_string_with(
        "{0}|{1}",
        &[LslValue::Str("a".to_owned()), LslValue::Str("b".to_owned())],
        &|| {
            let value = now.get() + 1;
            now.set(value);
            value
        },
        true,
        true,
    );
    assert_throttle_section(advanced, &outcome, false);

    // B: the throttle off — no read of the clock's movement, no sleep.
    let off = section(&recording, "iw-throttle-off");
    let now = Cell::new(1_000_000u64);
    let outcome = iw_format_string_with(
        "{0}|{1}",
        &[LslValue::Str("a".to_owned()), LslValue::Str("b".to_owned())],
        &|| {
            let value = now.get() + 1;
            now.set(value);
            value
        },
        false,
        true,
    );
    assert_throttle_section(off, &outcome, false);

    // C: the throttle on with the clock frozen — the walk answers without a
    // sleep because the clock never moved.
    let frozen = section(&recording, "iw-throttle-frozen");
    let now = Cell::new(1_000_000u64);
    let outcome = iw_format_string_with(
        "{0}|{1}",
        &[LslValue::Str("a".to_owned()), LslValue::Str("b".to_owned())],
        &|| now.get(),
        true,
        true,
    );
    assert_throttle_section(frozen, &outcome, false);

    // D: the over-limit path with the throttle on and the clock advancing:
    // the shout's 15 ms replaces the 100 ms already written, the result is
    // the empty string, and the recording's said line is the port's shout.
    let over = section(&recording, "iw-throttle-over");
    assert_eq!(
        over.says.len(),
        1,
        "the over-limit call shouted more than one line"
    );
    assert_shout_constant(over, 0);
    let format: String = "p".repeat(32000) + "{0}{1}";
    let values = [
        LslValue::Str("v".repeat(100)),
        LslValue::Str("w".repeat(1023)),
    ];
    let now = Cell::new(1_000_000u64);
    let outcome = iw_format_string_with(
        &format,
        &values,
        &|| {
            let value = now.get() + 1;
            now.set(value);
            value
        },
        true,
        true,
    );
    assert_throttle_section(over, &outcome, true);
}

/// One direct-call section against one port outcome: the result bytes, the
/// settled state the sleep flag agrees with, and the wake.
fn assert_throttle_section(recorded: &Section, outcome: &IwFormatOutcome, over_limit: bool) {
    assert_eq!(
        recorded.queue,
        Some(0),
        "the {} recording left events in the queue",
        recorded.name
    );
    assert_eq!(
        recorded.result.as_deref(),
        Some(outcome.result.as_bytes()),
        "the {} result is not the port's",
        recorded.name
    );
    assert_eq!(
        outcome.over_limit, over_limit,
        "the {} over-limit flag",
        recorded.name
    );
    let state = recorded
        .run_state
        .as_deref()
        .unwrap_or_else(|| panic!("the {} section has no run-state line", recorded.name));
    match state {
        "Sleeping" => assert!(
            outcome.last_sleep_ms.is_some(),
            "the {} section slept in the pin's recording but not in the port",
            recorded.name
        ),
        "Waiting" => assert!(
            outcome.last_sleep_ms.is_none(),
            "the {} section's port wrote a sleep the pin's recording does not have",
            recorded.name
        ),
        other => panic!("the {} section settled in state {other}", recorded.name),
    }
    let wake = recorded
        .wake
        .unwrap_or_else(|| panic!("the {} section has no wake line", recorded.name));
    match (wake, outcome.last_sleep_ms) {
        (None, None) => {}
        (Some(ms), Some(sleep)) => assert_eq!(
            u64::from(sleep),
            ms,
            "the {} wake is not the port's sleep",
            recorded.name
        ),
        (wake, sleep) => panic!(
            "the {} section recorded wake {wake:?} and the port wrote sleep {sleep:?}",
            recorded.name
        ),
    }
}

/// The engine throttle switch the region frame installs reaches the
/// bindings, observed through the park the over-limit call leaves. The
/// recording's iw-over section ran with the chat throttle off, so its three
/// says are the same either way — what changes is the sleep: with
/// ChatThrottle on (the pin's default) the shout's `ChatSleep` 15 ms is
/// written mid-handler, and the engine interrupts the running handler the
/// moment a sleep is written (the pin's scheduler parks after the handler
/// instead), so the first drive stops after the two says made before the
/// call, parked for exactly the chat pause; with it off the same script
/// finishes with no sleep at all. The off case is the one that proves the
/// wiring: a binding that never read the switch would still hold the pin's
/// default and park.
///
/// The drive runs that section's shape with its two build loops replaced by
/// literals ([`over_limit_source`]): 33 `{0}` holes against one 1023-unit
/// value, the same 33 x 1023 = 33,759 units past the pin's 32,768 check
/// (`LSLSystemAPI.cs` 15751-15754) and the same three says, at a fraction of
/// the work. The fixture's own script cannot carry the observation. Its
/// 1023 concatenations and 33 list copies (`formatstrings-iw-over.lsl` 6-15)
/// all precede the call, so a drive that ends before the binding's write
/// answers something other than the park the switch chose, and nothing in
/// that answer separates a binding that read the switch from one that did
/// not: an inequality admits any larger sleep a wrong binding left, and
/// driving the parked session to its end answers a wrong binding's finished
/// record too.
///
/// The drive's bound is interpreter work, not charged time:
/// `REGION_START_SLICES` 8 slices (`src/executor.rs`), each a window of
/// `kRegionStartWorkQuanta` 8,192 reads of the engine's work clock
/// (`src/executor.cpp`), sized and measured in
/// `docs/limits/script.region-start-slices.md` and bracketed from both sides
/// by `tests/region_start_work_bound.rs`. The engine's slowness punishment —
/// `Script.cpp` 1042-1047 multiplying the overrun by 5 and 1071-1076 raising
/// it only above 3 x quanta, a figure in the clock's own units that the
/// engine adds to a sleep measured in seconds — is dropped where the drive
/// reads it, never reported or served as the script's park. A drive that
/// outruns the budget therefore answers no sleep at all and the
/// `script.region-start-slices` delay, so the engine's readout can no longer
/// stand in for the binding's. Both scripts sit inside the budget: measured
/// with the chat throttle off, the fixture's own bytes finish one drive with
/// all three says and no delay hit (`docs/found/Q630a.md`), and the literals
/// reach the call at a fraction of that work. The park the test asserts is
/// therefore the binding's, and both halves' exact assertions stand. The
/// recorded script keeps its own replay in
/// `the_over_limit_section_matches_the_recording`, and
/// `docs/found/Q348.md` carries the two required-gate runs that went red on
/// the heavy one under the wall-clock window this replaced.
#[test]
fn the_engine_throttle_switch_reaches_the_binding() {
    let recording = recording();
    let section = section(&recording, "iw-over");
    let source = over_limit_source();
    let source: &[u8] = source.as_bytes();
    let item = Uuid::from_u128(0x3486);
    let asset = Uuid::from_u128(0x3487);

    // ChatThrottle on: the handler yields to the shout's chat pause, the
    // first drive carries the two says made before the call, and the park is
    // exactly the chat pause. The walk's own 100 ms never enters it — the
    // over-limit path answers before the throttle block (15751-15756), and
    // the ChatSleep replaces what came before it.
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_engine_throttles(EngineThrottles::defaults())
        .unwrap();
    let start = worker
        .region_start(
            item,
            asset,
            source,
            CHANGED_REGION_START,
            true,
            Box::new(|_| {}),
            routing(),
            None,
        )
        .unwrap();
    assert!(
        !start.ran_state_entry,
        "the over-limit handler ran to its end with the chat throttle on"
    );
    assert!(!start.finished, "the parked start reported itself finished");
    assert!(
        (start.sleep - 0.015).abs() < 1e-6,
        "the park is not ChatSleep's 15 ms: {}",
        start.sleep
    );
    let says: Vec<(i32, Vec<u8>)> = start
        .says
        .iter()
        .map(|say| (say.channel, say.message.clone()))
        .collect();
    assert_eq!(
        says,
        section.says[..2],
        "the first drive does not carry the recording's first two says"
    );
    worker.stop().unwrap();

    // ChatThrottle off (and the walk's throttle off, so the real clock's
    // movement cannot write the 100 ms): the ChatSleep does nothing, the
    // call writes no sleep, and the same script finishes with all three
    // recorded says. A binding that never read the switch holds the pin's
    // default, writes the pause at the shout and is interrupted there, so it
    // never finishes and this half fails on the park it did not write.
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_engine_throttles(EngineThrottles {
            format_string_throttle: false,
            chat_throttle: false,
        })
        .unwrap();
    let start = worker
        .region_start(
            item,
            asset,
            source,
            CHANGED_REGION_START,
            true,
            Box::new(|_| {}),
            routing(),
            None,
        )
        .unwrap();
    assert_eq!(start.sleep, 0.0, "the chat-throttle-off start parked");
    assert!(
        start.ran_state_entry,
        "the chat-throttle-off handler did not run to its end"
    );
    assert!(start.finished, "the chat-throttle-off start did not finish");
    let says: Vec<(i32, Vec<u8>)> = start
        .says
        .iter()
        .map(|say| (say.channel, say.message.clone()))
        .collect();
    assert_eq!(
        says, section.says,
        "the region replay of iw-over does not match the recording"
    );
    worker.stop().unwrap();
}

/// The light over-limit drive: the recorded `iw-over` section's shape with
/// its two build loops replaced by literals. 33 `{0}` holes against one
/// 1023-unit value is 33 x 1023 = 33,759 units, past the pin's 32,768
/// (`LSLSystemAPI.cs` 15751-15754), and the over-limit path answers before
/// the throttle block, so the drive's three says are the section's three:
/// the line before the call, the port's constant on DEBUG_CHANNEL, and the
/// line after it carrying the empty answer's length.
fn over_limit_source() -> String {
    let holes = "{0}".repeat(33);
    let value = "a".repeat(1023);
    let mut source = String::from("default\n{\n    state_entry()\n    {\n");
    source.push_str("        llSay(0, \"over-before\");\n");
    source.push_str("        string f = \"");
    source.push_str(&holes);
    source.push_str("\";\n");
    source.push_str("        string v = \"");
    source.push_str(&value);
    source.push_str("\";\n");
    source.push_str("        list vals = [v];\n");
    source.push_str("        string r = iwFormatString(f, vals);\n");
    source.push_str("        llSay(0, \"over-after|\" + (string)llStringLength(r));\n");
    source.push_str("    }\n}\n");
    source
}

/// The quanta session's entry: the scheduled and quanta runs build their
/// environment from `populate_print`, the third site `register_formatstrings`
/// installs at (`src/executor.cpp`), beside the default-script run's and the
/// region start's — the site the replays above do not cover. Both quanta
/// entries compile their source as Luau (`run_quanta`'s contract, the
/// `compileAssetOrThrow` path), and the install puts the two bindings on the
/// global `ossl` and `iw` tables, so the calls below name them the way the
/// tables carry them. An install that dropped them here fails through the
/// environment's own placeholder: `register_ossl` keeps every declared name
/// bound, so the field holds the unported stub, whose `Command not
/// implemented` shout the quanta environment drops (it carries no `ll.Say`)
/// and whose answer is the type's zero — the record comes back empty against
/// the expected lines, the detection shape the JSON getters' registration
/// gap carries in `tests/json_host.rs`.
fn quanta_format_source() -> &'static [u8] {
    br#"print(tostring(ossl.osFormatString("value: {0}", {"hello"})))
print(tostring(iw.iwFormatString("{0}-{1}", {"a", "b"})))
"#
}

/// The expected printed lines: the composite format renders the member and
/// the replacement walk joins its two holes.
const QUANTA_FORMAT_LINES: [&str; 2] = ["value: hello", "a-b"];

#[test]
fn a_quanta_script_sees_the_format_strings() {
    let mut worker = ScriptThread::start().unwrap();
    // The walk's throttle is off, so the call writes no sleep and the first
    // resume finishes the slice.
    worker
        .set_engine_throttles(EngineThrottles {
            format_string_throttle: false,
            chat_throttle: false,
        })
        .unwrap();
    let run = worker
        .run_quanta(quanta_format_source(), 0.001, 1.0)
        .unwrap();
    assert_eq!(
        run.first_status, 0,
        "the script did not finish: {}",
        run.printed
    );
    let lines: Vec<&str> = run.printed.lines().collect();
    assert_eq!(lines, QUANTA_FORMAT_LINES, "printed: {:?}", run.printed);
    worker.stop().unwrap();
}

/// The scheduled entry: `begin_script` and `resume_script` build their
/// sessions on the second quanta entry (`ferroan_executor_quanta_open`), the
/// other consumer of `populate_print`.
#[test]
fn a_scheduled_script_sees_the_format_strings() {
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_engine_throttles(EngineThrottles {
            format_string_throttle: false,
            chat_throttle: false,
        })
        .unwrap();
    let mut slice = worker
        .begin_script(1, quanta_format_source(), 0.001, 1.0)
        .unwrap();
    let mut steps = 0;
    while slice.status == 1 && steps < 64 {
        slice = worker.resume_script(1).unwrap();
        steps += 1;
    }
    assert_eq!(
        slice.status, 0,
        "the script did not finish: {}",
        slice.printed
    );
    let lines: Vec<&str> = slice.printed.lines().collect();
    assert_eq!(lines, QUANTA_FORMAT_LINES, "printed: {:?}", slice.printed);
    worker.stop().unwrap();
}

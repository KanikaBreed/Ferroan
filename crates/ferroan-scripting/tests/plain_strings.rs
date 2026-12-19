// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The plain string helpers of P4.F1.12 (Q346) against the Phlox recording.
//!
//! `fixtures/script-oracle/plainstrings.txt` records three runs of one real
//! Phlox engine at the pin: every answer of the twelve helpers in one
//! script, ending with the row's kill — the five-argument
//! `osStringLastIndexOf` whose clamped window would start before the
//! string (TB167); the four ungated helpers answering with the master
//! switch off while the gated `osStringStartsWith` stops the script with
//! the gate's text; and the kill on its own small script, with the pin's
//! status and run queue, the way `int-kill.txt` records Q336's.
//! `plainstrings.sha256` is that file's SHA-256, the per-set digest the
//! oracle tool writes beside every recording (Q432).
//!
//! The cases section replays through `ScriptThread::run_script_says`, the
//! strings recording's own path; the two stopped sections replay through
//! the region start, the path that carries the shout, the termination
//! reason and the kill note.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::Duration;

use ferroan_config::Config;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, HostSay, OsslGate, RegionNote, RegionSink,
    ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

/// The probed .NET 10 message the pin's five-argument `osStringLastIndexOf`
/// raises when the clamped window would start before the string (TB167,
/// docs/found/Q346.md). The recording's shout carries it, the stop's reason
/// is it, and the engine's fault must carry it.
const COUNT_MESSAGE: &str = "Count must be positive and count must refer to a location within the string/array/collection. (Parameter 'count')";

fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

fn gate(ini: &str) -> OsslGate {
    OsslGate::new(&Config::parse(ini).expect("the [OSSL] text parses")).expect("the gate reads")
}

/// The notes one region start leaves, until the sink is quiet.
fn notes(rx: &mpsc::Receiver<RegionNote>) -> Vec<RegionNote> {
    let mut out = Vec::new();
    let mut wait = WAIT;
    while let Ok(note) = rx.recv_timeout(wait) {
        out.push(note);
        wait = SETTLE;
    }
    out
}

fn says(notes: &[RegionNote]) -> Vec<HostSay> {
    notes
        .iter()
        .flat_map(|note| match note {
            RegionNote::Says(says) => says.clone(),
            _ => Vec::new(),
        })
        .collect()
}

fn start(
    worker: &ScriptThread,
    item: u128,
    asset: Uuid,
    source: &[u8],
) -> (Result<(), ScheduleError>, Vec<RegionNote>) {
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let result = worker
        .region_start(
            Uuid::from_u128(item),
            asset,
            source,
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            // The region's URL module (P4.F3.9, Q373): this row calls none of
            // the session's four URL calls, so the missing module is what the
            // drive carries.
            None,
        )
        .map(|_| ());
    (result, notes(&rx))
}

/// A denied or killed start's answer, split-tolerant.
///
/// The first drive is a budget of eight 2.5 ms wall-clock windows
/// (`kRegionStartSlices` × `kRegionStartQuanta`, `executor.cpp` 11144 and
/// 11154, the count from `ferroan_executor.h` 38), and a loaded host can
/// end it before the probed call — at the slice cap, or on the engine's
/// punishment sleep on a window that overruns three times its quanta
/// (`Script.cpp` `tryYield`, `executor.cpp` 11151-11152) — with the script
/// thread's scheduler driving the rest (`schedule_held`, `thread.rs` 2410)
/// and the kill arriving on a later drive as the sink's last note. The pin
/// never stalls a start on a wall clock: its slice is a count of interpreter
/// ticks per pass (`PhloxExecutionScheduler.cs` 66-69, `DoTimeslices` at
/// 1406), so a slow machine spans more passes with the same observable
/// output. A first drive's answer is therefore a host-speed contract in the
/// killed shape: the Err arm stays exact — the pin's termination reason —
/// and the Ok arm defers to the caller's notes asserts, which carry the
/// verdict in both shapes. The family's full record is `url_bounds.rs`'s
/// release test and `permrestore_restore.rs`'s drain.
fn accept_denial(result: &Result<(), ScheduleError>, terminated: &str, label: &str) {
    match result {
        Err(ScheduleError::Engine(text)) => assert_eq!(
            text, terminated,
            "{label} did not stop on the master switch the way the pin does"
        ),
        Ok(()) => {}
        Err(other) => panic!("{label} did not stop on the master switch: {other:?}"),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "a half byte in the recording");
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// One section of `plainstrings.txt`.
#[derive(Default)]
struct Section {
    script: Option<String>,
    asset: Option<String>,
    says: Vec<HostSay>,
    state: Option<String>,
    status: Option<String>,
    on_run_queue: Option<String>,
    queue: Option<String>,
}

/// `plainstrings.txt` by section, after checking its digest, the pin and
/// the engine.
fn recording() -> BTreeMap<String, Section> {
    let text = include_str!("../../../fixtures/script-oracle/plainstrings.txt");
    let digest = include_str!("../../../fixtures/script-oracle/plainstrings.sha256");
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "plainstrings.sha256 is not the digest of plainstrings.txt"
    );
    let mut sections: BTreeMap<String, Section> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a plainstrings.txt line has no value: {line}"));
        match key {
            "pin" => assert_eq!(
                rest, PIN,
                "plainstrings.txt is not the recording at the pin"
            ),
            "engine" => assert_eq!(
                rest, "InWorldz.Phlox",
                "plainstrings.txt is not Phlox's recording"
            ),
            "section" => {
                current = Some(rest.to_owned());
                sections.entry(rest.to_owned()).or_default();
            }
            _ => {
                let name = current.clone().expect("a line before the first section");
                let section = sections.get_mut(&name).unwrap();
                match key {
                    "script" => section.script = Some(rest.to_owned()),
                    "asset" => {
                        // The cases section carries the item beside the
                        // asset; the two stopped sections carry the asset
                        // alone.
                        let (asset, _) = match rest.split_once(" item ") {
                            Some((asset, item)) => (asset, Some(item.to_owned())),
                            None => (rest, None),
                        };
                        section.asset = Some(asset.to_owned());
                    }
                    "said" => {
                        let (channel, bytes) =
                            rest.split_once(' ').expect("a said line has two words");
                        section.says.push(HostSay {
                            channel: channel.parse().unwrap(),
                            message: hex_decode(bytes),
                        });
                    }
                    "state" => section.state = Some(rest.to_owned()),
                    "status" => section.status = Some(rest.to_owned()),
                    "on-run-queue" => section.on_run_queue = Some(rest.to_owned()),
                    "queue" => section.queue = Some(rest.to_owned()),
                    _ => panic!("unknown line in plainstrings.txt: {line}"),
                }
            }
        }
    }
    assert_eq!(
        sections.len(),
        3,
        "the recording does not hold the three sections"
    );
    sections
}

/// The cases section against the pin: every answer of the twelve helpers,
/// byte for byte and in order — the collation edges, the windows and the
/// clamps the plan names — and the kill at the end, whose shout carries the
/// probed count message and whose wording the engine's fault must carry.
#[test]
fn the_plain_string_cases_match_the_phlox_recording() {
    let recording = recording();
    let section = &recording["cases"];
    let source = include_bytes!("../../../fixtures/script-oracle/plainstrings-cases.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of plainstrings-cases.lsl"
    );
    assert_eq!(section.state.as_deref(), Some("Killed"));
    let says = &section.says;
    assert!(says.len() > 1, "the recording has no says");
    // Every case says on channel 7; the last is the kill shout on
    // DEBUG_CHANNEL, and its text carries the wording after "stopped: ".
    for say in &says[..says.len() - 1] {
        assert_eq!(say.channel, 7, "a case say is not on channel 7");
    }
    let last = says.last().unwrap();
    assert_eq!(
        last.channel, DEBUG_CHANNEL,
        "the kill shout is not on DEBUG_CHANNEL"
    );
    let shout = String::from_utf8(last.message.clone()).unwrap();
    let (_, wording) = shout
        .split_once("encountered a problem and was stopped: ")
        .unwrap_or_else(|| panic!("the kill shout carries no wording: {shout}"));
    assert_eq!(
        wording, COUNT_MESSAGE,
        "the pin's kill wording is not the probed message"
    );

    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_script_says(source, true).unwrap();
    // The engine says everything the script said before the throw and
    // none of Phlox's kill shout.
    assert_eq!(run.says.len() + 1, says.len());
    for (want, got) in says.iter().zip(run.says.iter()) {
        assert_eq!(want.channel, got.channel);
        assert_eq!(want.message, got.message);
    }
    let fault = run
        .fault
        .as_deref()
        .unwrap_or_else(|| panic!("the throw produced no fault"));
    assert!(
        fault.contains(COUNT_MESSAGE),
        "the fault does not carry the probed message: {fault}"
    );
    worker.stop().unwrap();
}

/// The denied section against the pin: with the master switch off the four
/// ungated helpers answer, the gated `osStringStartsWith` stops the script
/// with the gate's text, the start answers the pin's termination reason and
/// the item is no longer held. "after" is never said.
#[test]
fn the_denied_run_matches_the_phlox_recording() {
    let recording = recording();
    let section = &recording["denied"];
    let source = include_bytes!("../../../fixtures/script-oracle/plainstrings-denied.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of plainstrings-denied.lsl"
    );
    let status = section.status.as_deref().expect("a status line");
    assert!(
        status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
        "the denied script's status is {status}"
    );
    assert_eq!(section.on_run_queue.as_deref(), Some("false"));
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();
    // The recorded says: the four ungated answers and the gate's shout.
    assert_eq!(section.says.len(), 6, "the denied run's says are not six");
    assert_eq!(
        section.says[5].channel, DEBUG_CHANNEL,
        "the stop's shout is not on DEBUG_CHANNEL"
    );

    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(std::sync::Arc::new(gate(
            "[OSSL]\nAllowOSFunctions = false\n",
        )))
        .unwrap();
    let item = Uuid::from_u128(0x346_0002);
    let (result, notes) = start(&worker, item.as_u128(), asset, source);
    accept_denial(&result, &terminated, "the denied start");
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the stopped script is still held"
    );
    worker.stop().unwrap();
}

/// Every one of the eight gated forms stops on the master switch, not only the
/// one the recording's `denied` section drives.
///
/// The recording reaches one gated name, `osStringStartsWith`, because a
/// section is one script and the first gated call stops it. The other seven
/// are gated at the pin exactly the same way — `OsslCheck()` is each body's
/// first statement, `LSLSystemAPI.cs` 12481, 12489, 12497, 12505, 12515, 12523,
/// 12551 and 12560 — and a form that lost its test would answer with the switch
/// off where the pin stops. This drives all eight through the same region start
/// the recording's two stopped sections use, one script per form, and requires
/// each to stop with the text the recording carries: the gate's wording is read
/// off the `denied` section's `terminated=` and not written here, so the
/// expected text is the pin's and not Ferroan's.
///
/// It is a wiring test and not a recording replay, and the difference is
/// recorded rather than hidden: the recording cannot reach the other seven
/// without a fourth section, and cutting one is a regenerate of every set the
/// tool records. What makes it non-vacuous is that dropping the gate from any
/// one entry turns that form's run red — the script would say its `after` line
/// and the start would answer `Ok` instead of the pin's stop — which is the
/// mutation this test exists for.
#[test]
fn every_gated_form_stops_on_the_switch() {
    let recording = recording();
    let section = &recording["denied"];
    let status = section.status.as_deref().expect("a status line");
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(std::sync::Arc::new(gate(
            "[OSSL]\nAllowOSFunctions = false\n",
        )))
        .unwrap();

    // One script per gated form, each on arguments that answer rather than
    // throw: a form whose window throw fired would stop the script for the
    // row's other kill and hide a missing gate behind it.
    let forms = [
        (
            "osStringStartsWith",
            "integer",
            "osStringStartsWith(\"abc\", \"ab\", 0)",
        ),
        (
            "osStringEndsWith",
            "integer",
            "osStringEndsWith(\"abc\", \"bc\", 0)",
        ),
        (
            "osStringIndexOf",
            "integer",
            "osStringIndexOf(\"abcabc\", \"bc\", 0)",
        ),
        (
            "osStringIndexOf of five arguments",
            "integer",
            "osStringIndexOf(\"abcabc\", \"bc\", 3, 2, 0)",
        ),
        (
            "osStringLastIndexOf",
            "integer",
            "osStringLastIndexOf(\"abcabc\", \"bc\", 0)",
        ),
        (
            "osStringLastIndexOf of five arguments",
            "integer",
            "osStringLastIndexOf(\"abcabc\", \"bc\", 3, 2, 0)",
        ),
        (
            "osStringSubString of two arguments",
            "string",
            "osStringSubString(\"abcdef\", 2)",
        ),
        (
            "osStringSubString of three arguments",
            "string",
            "osStringSubString(\"abcdef\", 2, 2)",
        ),
    ];
    for (index, (name, kind, call)) in forms.iter().enumerate() {
        let source = format!(
            "default {{\n    state_entry() {{\n        llSay(0, \"before\");\n        \
             {kind} r = {call};\n        llSay(0, \"after|\" + (string)r);\n    }}\n}}\n"
        );
        let item = Uuid::from_u128(0x346_0100 + index as u128);
        let (result, notes) = start(&worker, item.as_u128(), asset, source.as_bytes());
        accept_denial(&result, &terminated, name);
        let spoken: Vec<Vec<u8>> = says(&notes).into_iter().map(|say| say.message).collect();
        assert!(
            !spoken.iter().any(|text| text.starts_with(b"after")),
            "{name} said past the gated call: {spoken:?}"
        );
        assert!(
            matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
            "{name}'s last note is not the pin's stop: {notes:?}"
        );
        assert!(
            worker.region_state(item).unwrap().is_none(),
            "{name}'s stopped script is still held"
        );
    }
    worker.stop().unwrap();
}

/// The kill section against the pin: the say before, the shout carrying the
/// probed count message, the stop's reason and the kill note — the region
/// path's whole kill for TB167, the way Q336's modulus-zero kill is
/// recorded and replayed.
#[test]
fn the_kill_matches_the_phlox_recording() {
    let recording = recording();
    let section = &recording["kill"];
    let source = include_bytes!("../../../fixtures/script-oracle/plainstrings-kill.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source).as_str()),
        "the recording is not of plainstrings-kill.lsl"
    );
    let status = section.status.as_deref().expect("a status line");
    assert!(
        status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
        "the killed script's status is {status}"
    );
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    assert_eq!(
        terminated, COUNT_MESSAGE,
        "the stop's reason is not the probed message"
    );
    assert_eq!(section.on_run_queue.as_deref(), Some("false"));
    assert_eq!(
        section.queue.as_deref(),
        Some("0"),
        "the pin's queue after the kill is not empty"
    );
    let recorded = &section.says;
    assert_eq!(
        recorded.len(),
        2,
        "the kill run said more than the before-say and the shout"
    );
    assert_eq!(recorded[0].channel, 0, "the first say is not on channel 0");
    assert_eq!(
        recorded[1].channel, DEBUG_CHANNEL,
        "the shout is not on DEBUG_CHANNEL"
    );
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x346_0003);
    let (result, notes) = start(&worker, item.as_u128(), asset, source);
    accept_denial(&result, &terminated, "the killed start");
    assert_eq!(says(&notes), *recorded, "the notes' says are not the pin's");
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
        "the last note is not the pin's kill: {notes:?}"
    );
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the killed script is still held"
    );
    worker.stop().unwrap();
}

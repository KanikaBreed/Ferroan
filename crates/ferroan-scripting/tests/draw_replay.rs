// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.G16.1's (Q522) draw recording against the pin:
//! `fixtures/script-oracle/draw.txt`, written by `tools/script-oracle` from
//! a real Phlox engine on the Tranquillity pin, replayed here on the
//! patched engine through the region start — the production path for a
//! loaded prim's scripts, and the one that carries the bindings the
//! region-start environment installs.
//!
//! The recording holds three sections, one per group the row needs:
//! `line`, both `osDrawLine` forms — the five-argument form on the widened
//! pure integer cap, the three-argument form told apart by arity, negative
//! and large integers, and one chain of the two so the returned list text
//! feeds the next call — `polygon`, the two list-taking draw calls with
//! the pin's refusals and the float-element cases that carry the fixed-six
//! rule's own edges — both rounding directions of a tie, the negative zero
//! the Halcyon rule keeps signless, the underflow to all zeros, the huge
//! value's full expansion and the widening's seven-significant-digit trap —
//! and `shapes`, the row's other seven commands, each with the row's
//! integer, negative and large arguments, the carried draw list and the two
//! chains that pin `osMovePen`'s missing trailing space in a composed
//! answer. Every fact is the
//! function's own return value: each case says its result beside its name on
//! channel 0, so the said bytes are the whole compare, and the recording's
//! `script` line ties each section to its own source's hash.
//!
//! The seven gate probes beside the replay carry what the recording cannot:
//! the pin's bodies open with the bare `OsslCheck()` (the master switch
//! alone), so each gate call site — the five-argument form, the
//! three-argument form, the polygon walk both polygon bodies share,
//! `osMovePen`, `osDrawText`, the sized-shape build the four share and
//! `osDrawImage` — answers the pin's stop with `AllowOSFunctions = false`,
//! the text the pin's own throws carry (the upstream `funtions` spelling
//! and all).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, mpsc};
use std::time::Duration;

use ferroan_config::Config;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, HostSay, OsslGate, RanEvent, RegionNote,
    RegionSink, ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

/// The rezzed script's item id per run — the three section replays and the
/// seven gate probes each carry their own — and the probes' assets, all
/// distinct from every other test's.
const ITEM_LINE: u128 = 0x432d_0041;
const ITEM_POLYGON: u128 = 0x432d_0042;
const ITEM_FIVE_GATED: u128 = 0x432d_0043;
const ITEM_THREE_GATED: u128 = 0x432d_0044;
const ITEM_POLYGON_GATED: u128 = 0x432d_0045;
const ITEM_SHAPES: u128 = 0x522d_0001;
const ITEM_MOVE_PEN_GATED: u128 = 0x522d_0002;
const ITEM_TEXT_GATED: u128 = 0x522d_0003;
const ITEM_SHAPE_GATED: u128 = 0x522d_0004;
const ITEM_IMAGE_GATED: u128 = 0x522d_0005;
const ASSET_LINE_FIVE: u128 = 0x432d_0051;
const ASSET_LINE_THREE: u128 = 0x432d_0052;
const ASSET_POLYGON: u128 = 0x432d_0053;
const ASSET_MOVE_PEN: u128 = 0x522d_0011;
const ASSET_TEXT: u128 = 0x522d_0012;
const ASSET_SHAPE: u128 = 0x522d_0013;
const ASSET_IMAGE: u128 = 0x522d_0014;

/// The pin's master-switch text, verbatim (`OsslGate.cs` 115-119).
const DENIAL: &str = "OSSL Permission Error: All unsafe OSSL funtions disabled";

/// One recorded section: its name, engine, script hash, the said bytes in
/// case order and the queue the run left.
struct DrawSection {
    name: String,
    engine: String,
    script: String,
    says: Vec<Vec<u8>>,
    queue: Option<usize>,
}

/// One section's script source and case list.
struct DrawScript {
    name: &'static str,
    source: &'static str,
    cases: Vec<(String, String)>,
    hash: String,
}

struct DrawRecording {
    sections: Vec<DrawSection>,
    scripts: Vec<DrawScript>,
}

impl DrawRecording {
    fn section(&self, name: &str) -> &DrawSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }

    fn script(&self, name: &str) -> &DrawScript {
        self.scripts
            .iter()
            .find(|script| script.name == name)
            .unwrap_or_else(|| panic!("the replay holds no {name} script"))
    }
}

fn draw_recording() -> DrawRecording {
    let text = include_str!("../../../fixtures/script-oracle/draw.txt");
    let digest = include_str!("../../../fixtures/script-oracle/draw.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let mut scripts: Vec<DrawScript> = Vec::new();
    for (name, source) in [
        (
            "line",
            include_str!("../../../fixtures/script-oracle/draw-line.lsl"),
        ),
        (
            "polygon",
            include_str!("../../../fixtures/script-oracle/draw-polygon.lsl"),
        ),
        (
            "shapes",
            include_str!("../../../fixtures/script-oracle/draw-shapes.lsl"),
        ),
    ] {
        let cases_text = match name {
            "line" => include_str!("../../../fixtures/script-oracle/draw-line-cases.txt"),
            "shapes" => include_str!("../../../fixtures/script-oracle/draw-shapes-cases.txt"),
            _ => include_str!("../../../fixtures/script-oracle/draw-polygon-cases.txt"),
        };
        let cases: Vec<(String, String)> = cases_text
            .lines()
            .map(|line| {
                let (case, expr) = line
                    .split_once('\t')
                    .unwrap_or_else(|| panic!("a case line has no tab: {line}"));
                (case.to_owned(), expr.to_owned())
            })
            .collect();
        assert!(!cases.is_empty(), "the {name} case list is empty");
        scripts.push(DrawScript {
            name,
            source,
            cases,
            hash: sha256_hex(source.as_bytes()),
        });
    }

    let mut sections: Vec<DrawSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let kind = words
            .next()
            .unwrap_or_else(|| panic!("an empty line in draw.txt"));
        match kind {
            "pin" => {
                assert_eq!(
                    words.next(),
                    Some(PIN),
                    "draw.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            "section" => {
                let name = one_word(&mut words, "a section name", line);
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(DrawSection {
                    name,
                    engine: String::new(),
                    script: String::new(),
                    says: Vec::new(),
                    queue: None,
                });
            }
            "engine" => {
                let engine = one_word(&mut words, "an engine name", line);
                assert!(words.next().is_none(), "an engine line has extra words");
                sections.last_mut().expect("parse checked").engine = engine;
            }
            "script" => {
                let hash = one_word(&mut words, "a script hash", line);
                assert!(words.next().is_none(), "a script line has extra words");
                sections.last_mut().expect("parse checked").script = hash;
            }
            "said" => {
                let channel: i32 = one_word(&mut words, "a said channel", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the said channel is not a number ({error}): {line}")
                    });
                let bytes = hex_decode(&one_word(&mut words, "a said hex", line));
                assert!(words.next().is_none(), "a said line has extra words");
                assert_eq!(channel, 0, "the recording holds a say on channel {channel}");
                sections.last_mut().expect("parse checked").says.push(bytes);
            }
            "queue" => {
                let count: usize = one_word(&mut words, "a queue count", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the queue count is not a number ({error}): {line}")
                    });
                assert!(words.next().is_none(), "a queue line has extra words");
                sections.last_mut().expect("parse checked").queue = Some(count);
            }
            other => panic!("unknown line in draw.txt: {other}"),
        }
    }

    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["line", "polygon", "shapes"],
        "the recording's sections are not the row's three groups"
    );
    for section in &sections {
        assert_eq!(
            section.engine, "InWorldz.Phlox",
            "the {} section was not recorded on the pinned Phlox engine",
            section.name
        );
        let script = scripts
            .iter()
            .find(|script| script.name == section.name)
            .unwrap_or_else(|| panic!("the {} section has no script of its own", section.name));
        assert_eq!(
            section.script, script.hash,
            "the {} section is not the recording of its own script",
            section.name
        );
        assert_eq!(
            section.says.len(),
            script.cases.len(),
            "the {} section recorded {} says for {} cases",
            section.name,
            section.says.len(),
            script.cases.len()
        );
        assert_eq!(
            section.queue,
            Some(0),
            "the {} section left events in the queue",
            section.name
        );
    }

    DrawRecording { sections, scripts }
}

fn one_word(words: &mut std::str::Split<'_, char>, what: &str, line: &str) -> String {
    words
        .next()
        .unwrap_or_else(|| panic!("{what} is missing from: {line}"))
        .to_owned()
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| {
            u8::from_str_radix(&text[2 * i..2 * i + 2], 16)
                .unwrap_or_else(|error| panic!("a hex byte is invalid ({error})"))
        })
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn gate(ini: &str) -> Arc<OsslGate> {
    Arc::new(
        OsslGate::new(&Config::parse(ini).expect("the [OSSL] text parses"))
            .expect("the gate reads"),
    )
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

/// The routing a region-start test hands the script thread, as the
/// script thread's own tests do.
fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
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
            test_routing(),
            None,
        )
        .map(|_| ());
    (result, notes(&rx))
}

fn debug_say(text: &str) -> HostSay {
    HostSay {
        channel: DEBUG_CHANNEL,
        message: text.as_bytes().to_vec(),
    }
}

/// One section's replay: the recording's script on the patched engine, its
/// said lines against the pin's byte for byte, each named by its case, and
/// the run's notes carrying nothing but the state entry's say — the draw
/// calls post no event and answer no fault.
fn replay_section(name: &str, item: u128) {
    let recording = draw_recording();
    let section = recording.section(name);
    let script = recording.script(name);
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, item, Uuid::nil(), script.source.as_bytes());
    result.unwrap();
    let got = says(&notes);
    assert_eq!(
        got.len(),
        section.says.len(),
        "the {name} section said {} lines, the pin recorded {}",
        got.len(),
        section.says.len()
    );
    for (((case, _expr), say), want) in script.cases.iter().zip(&got).zip(&section.says) {
        assert_eq!(say.channel, 0, "the case {case} did not say on channel 0");
        assert_eq!(
            &say.message,
            want,
            "case {case}: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&say.message),
            String::from_utf8_lossy(want)
        );
    }
    assert_eq!(
        notes
            .iter()
            .filter_map(|note| match note {
                RegionNote::Ran(events) => Some(events.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![vec![(RanEvent::StateEntry, true)]],
        "the {name} section's ran events are not the state entry alone, completed"
    );
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "the {name} section did not go on quietly: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The line section: both `osDrawLine` forms with their integer range and
/// the chain, the widened pure integer cap's first runtime walk.
#[test]
fn the_line_section_matches_the_phlox_recording() {
    replay_section("line", ITEM_LINE);
}

/// The polygon section: the two list-taking calls, the pin's two refusals
/// and the float element's rendering — the pure list kind's first runtime
/// walk, from the LSL literal through the charged walk to the body's text.
#[test]
fn the_polygon_section_matches_the_phlox_recording() {
    replay_section("polygon", ITEM_POLYGON);
}

/// The shapes section: the row's other seven commands — `osMovePen`,
/// `osDrawText`, the four sized shapes and `osDrawImage` — each with the
/// row's integer, negative and large arguments, the carried draw list and
/// the two chains, `osMovePen`'s missing trailing space pinned byte for byte
/// on its own and composed into the next call's answer.
#[test]
fn the_shapes_section_matches_the_phlox_recording() {
    replay_section("shapes", ITEM_SHAPES);
}

/// The five-argument form under the gate's master switch off: the pin's bare
/// `OsslCheck()` throws and `TerminateWithError` stops the script, so the
/// start answers the gate's text and the kill shout carries it beside the
/// asset.
#[test]
fn the_gate_stops_the_five_argument_form() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osDrawLine(\"\", 1, 2, 3, 4);\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::from_u128(ASSET_LINE_FIVE);
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, ITEM_FIVE_GATED, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(DENIAL.to_owned())));
    assert_eq!(
        says(&notes),
        [debug_say(&format!(
            "Script error: Script {asset} encountered a problem and was stopped: {DENIAL}"
        ))],
        "the five-argument form's kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == DENIAL),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The three-argument form's own gate line — a separate body, a separate
/// probe, so the arity dispatch cannot hide a missing test.
#[test]
fn the_gate_stops_the_three_argument_form() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osDrawLine(\"base \", 5, 6);\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::from_u128(ASSET_LINE_THREE);
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, ITEM_THREE_GATED, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(DENIAL.to_owned())));
    assert_eq!(
        says(&notes),
        [debug_say(&format!(
            "Script error: Script {asset} encountered a problem and was stopped: {DENIAL}"
        ))],
        "the three-argument form's kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == DENIAL),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The polygon walk's gate line, which both polygon bodies share: the filled
/// form runs the same line, so this probe covers the pair.
#[test]
fn the_gate_stops_the_polygon_walk() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osDrawPolygon(\"\", [1, 2, 3], [1, 2, 3]);\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::from_u128(ASSET_POLYGON);
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, ITEM_POLYGON_GATED, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(DENIAL.to_owned())));
    assert_eq!(
        says(&notes),
        [debug_say(&format!(
            "Script error: Script {asset} encountered a problem and was stopped: {DENIAL}"
        ))],
        "the polygon walk's kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == DENIAL),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// `osMovePen`'s own gate line (LSLSystemAPI.cs 13884): a separate body, a
/// separate probe, so the seven new commands' gate checks cannot hide a
/// missing test in another's shadow.
#[test]
fn the_gate_stops_the_move_pen() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osMovePen(\"\", 1, 2);\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::from_u128(ASSET_MOVE_PEN);
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, ITEM_MOVE_PEN_GATED, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(DENIAL.to_owned())));
    assert_eq!(
        says(&notes),
        [debug_say(&format!(
            "Script error: Script {asset} encountered a problem and was stopped: {DENIAL}"
        ))],
        "the move pen's kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == DENIAL),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// `osDrawText`'s own gate line (LSLSystemAPI.cs 13890).
#[test]
fn the_gate_stops_the_draw_text() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osDrawText(\"\", \"x\");\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::from_u128(ASSET_TEXT);
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, ITEM_TEXT_GATED, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(DENIAL.to_owned())));
    assert_eq!(
        says(&notes),
        [debug_say(&format!(
            "Script error: Script {asset} encountered a problem and was stopped: {DENIAL}"
        ))],
        "the draw text's kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == DENIAL),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The sized-shape build's gate line, which all four shape bodies share:
/// the other three keywords run the same line, so this probe covers the
/// four, as the polygon walk's probe covers its pair.
#[test]
fn the_gate_stops_the_shape_build() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osDrawEllipse(\"\", 1, 2);\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::from_u128(ASSET_SHAPE);
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, ITEM_SHAPE_GATED, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(DENIAL.to_owned())));
    assert_eq!(
        says(&notes),
        [debug_say(&format!(
            "Script error: Script {asset} encountered a problem and was stopped: {DENIAL}"
        ))],
        "the shape build's kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == DENIAL),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// `osDrawImage`'s own gate line (LSLSystemAPI.cs 13934).
#[test]
fn the_gate_stops_the_draw_image() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osDrawImage(\"\", 1, 2, \"u.png\");\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::from_u128(ASSET_IMAGE);
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, ITEM_IMAGE_GATED, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(DENIAL.to_owned())));
    assert_eq!(
        says(&notes),
        [debug_say(&format!(
            "Script error: Script {asset} encountered a problem and was stopped: {DENIAL}"
        ))],
        "the draw image's kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == DENIAL),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

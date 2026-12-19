// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F2.1 list accessors (Q354, the ll* half) against the Phlox
//! recordings. The recording is `fixtures/script-oracle/list-access.txt`,
//! written by `tools/script-oracle` from a real Phlox engine on the pin:
//! every case said with `llSay` on channel 0 as the case name and the
//! `(string)(expr)` text. `list-access.lsl` is the script the recording is
//! of, and `list-access-cases.txt` the name and expression of every said
//! line, both from the tool's one case list.
//!
//! The whole fixture script replays here on the Ferroan engine through the
//! default-script run, and every said line must match the recording byte for
//! byte. Two later tests cover the entries the production path uses: the
//! region start sees the same accessors through the LSL table, and the
//! scheduled quanta entry sees them through `llcompat` beside the engine's
//! own `ll` natives. The FormatException edge the recording leaves out (the
//! leading-space hex the pin's `CastToInt` cannot answer) is run to the
//! script's death on both entries, with the pin's message text. The bare-dot
//! tuple part — one the pin's parse fails for a mantissa with no digit — is
//! probed on the default entry to the zero vector the pin's `GetVector3Item`
//! keeps, the shape the recording's own bad-string cases (`vec_at_5`) carry.
//!
//! The osListAs* half of the row waits on the Q418 OSSL routing; when it
//! lands it is a recording set of its own beside this one, writing its own
//! `<set>.sha256` beside its recording, and no shared listing moves (Q432).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, RegionNote, RegionSink, ScheduleError,
    ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The routing a region-start test hands the script thread, in the shape the
/// other recording compares use: no stored choice, on a region with the
/// shipped ini's layout (Phlox the default, both engines loaded, no saved
/// state). The sources here carry no `//YEngine:` header, so a compile
/// failure stays an ordinary error.
fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// The pin the recordings are of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The pin's fixed window that proves something did not happen
/// (`tools/region-trace-oracle` `Settle`: 200 ms).
const SETTLE: Duration = Duration::from_millis(200);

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

/// The pin's recording of the value run: one case per said line, the case
/// name from `list-access-cases.txt` and the recorded bytes.
struct ListAccessRecording {
    cases: Vec<(&'static str, Vec<u8>)>,
}

fn list_access_recording() -> ListAccessRecording {
    let text = include_str!("../../../fixtures/script-oracle/list-access.txt");
    let cases = include_str!("../../../fixtures/script-oracle/list-access-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/list-access.lsl");
    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "list-access.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "list-access.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in list-access.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "list-access.txt is not the recording of list-access.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");

    let names: Vec<&str> = cases
        .lines()
        .map(|line| {
            let (name, expr) = line
                .split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"));
            assert!(!expr.is_empty(), "case {name} has no expression");
            name
        })
        .collect();
    assert_eq!(names.len(), said.len(), "one recording line per case");
    let mut seen = std::collections::HashSet::new();
    for name in &names {
        assert!(seen.insert(*name), "the case name {name} repeats");
    }
    let out = names
        .iter()
        .zip(said.iter())
        .map(|(name, (channel, bytes))| {
            assert_eq!(*channel, 0, "the case {name} was not said on channel 0");
            (*name, bytes.clone())
        })
        .collect();
    ListAccessRecording { cases: out }
}

/// Every case, replayed on the Ferroan engine: the whole fixture script —
/// the very source the pin ran — says the recorded text byte for byte, in
/// order, with no fault. The recording is the pin's, and its own digest
/// (`list-access.sha256`, written by the oracle beside it) covers it, so
/// the comparison is against Phlox's own answers, not a Ferroan round trip.
#[test]
fn the_list_access_cases_match_the_phlox_recording() {
    let text = include_str!("../../../fixtures/script-oracle/list-access.txt");
    let digest = include_str!("../../../fixtures/script-oracle/list-access.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let recording = list_access_recording();
    let script = include_bytes!("../../../fixtures/script-oracle/list-access.lsl");
    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_script_says(script, true).unwrap();
    assert!(run.fault.is_none(), "the replay faulted: {:?}", run.fault);
    assert_eq!(
        run.says.len(),
        recording.cases.len(),
        "the engine said {} lines, the recording {} ",
        run.says.len(),
        recording.cases.len()
    );
    for (index, ((name, recorded), said)) in recording.cases.iter().zip(run.says.iter()).enumerate()
    {
        assert_eq!(said.channel, 0, "case {name} was not said on channel 0");
        let text = String::from_utf8_lossy(&said.message);
        assert!(
            text.starts_with(&format!("{name} ")),
            "said line {index} is case {name}, the engine said {text:?}"
        );
        assert_eq!(
            said.message,
            *recorded,
            "case {name}: Ferroan says {:?}, the Phlox recording says {:?}",
            text,
            String::from_utf8_lossy(recorded)
        );
    }
    worker.stop().unwrap();
}

/// The region-start entry sees the accessors too: `populate_start` installs
/// them where the production region start runs user LSL. Cases across the
/// paths — the hex cast, the six-digit vector text, the key string's entry
/// type, the rotation's five-digit text, the three-part rotation's w rule
/// and the hex float the engine's `atof` would answer 31 — through
/// `llSay`, the said bytes the pin recorded, and the session held after the
/// start as any finished start is.
#[test]
fn a_region_start_sees_the_phlox_list_values() {
    let recording = list_access_recording();
    let wanted = [
        "int_at_3",
        "str_at_6",
        "type_at_4",
        "rot_at_7",
        "rparse_three_unit",
        "fstr_hex",
        "key_compressed",
    ];
    let selected: Vec<&(&'static str, Vec<u8>)> = wanted
        .iter()
        .map(|name| {
            recording
                .cases
                .iter()
                .find(|case| case.0 == *name)
                .unwrap_or_else(|| panic!("the fixture records no {name} case"))
        })
        .collect();
    let cases = include_str!("../../../fixtures/script-oracle/list-access-cases.txt");
    let expr_of = |name: &str| -> &'static str {
        cases
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(case, _)| *case == name)
            .map(|(_, expr)| expr)
            .unwrap_or_else(|| panic!("the case list carries no {name}"))
    };
    let mut source = String::from("default\n{\n    state_entry()\n    {\n");
    for (name, _) in &selected {
        // The wrapper the fixture's tool uses: the case name, then the
        // recorded expression cast to the string the say carries — the
        // expression closes its own call, so the line ends `)));`.
        source.push_str(&format!(
            "        llSay(0, \"{name} \" + (string)({}));\n",
            expr_of(name)
        ));
    }
    source.push_str("    }\n}\n");
    let expected: Vec<HostSay> = selected
        .iter()
        .map(|(_, bytes)| HostSay {
            channel: 0,
            message: bytes.clone(),
        })
        .collect();

    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x33605);
    let asset = Uuid::from_u128(0x933605);
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let start = worker
        .region_start(
            item,
            asset,
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
        )
        .unwrap();
    assert!(start.finished, "the region start did not finish");
    assert!(start.ran_state_entry, "state_entry did not run");
    assert_eq!(start.says, expected, "the says the start recorded");
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => {
            assert_eq!(says, expected, "the says the sink was handed")
        }
        Ok(other) => panic!("the sink got {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    }
    // The ran-event trace (P4.6) rides the sink beside the says: this test
    // carries the says, and the start's completed events are the trace.
    // Only the trace is tolerated — a stray note in the window is a failure,
    // as thread.rs's assert_quiet and region_trace.rs's says_then_settle
    // make it; the old `if let` swallowed a note that was not the trace.
    loop {
        match rx.recv_timeout(SETTLE) {
            Ok(RegionNote::Ran(_)) => {}
            Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
            Err(_) => break,
        }
    }
    assert!(
        worker.region_state(item).unwrap().is_some(),
        "the finished start stays held"
    );
    worker.stop().unwrap();
}

/// The scheduled entry sees the accessors through `llcompat`, where the
/// LSL-semantics replacements belong in an SLua environment, beside the
/// engine's own `ll` natives: the engine reads a 1-based index there and
/// answers with its own casts, the replacement reads the pin's 0-based way.
/// The expected lines are the recorded values and the engine's documented
/// SLua surface; the smoke of both answers is what the row's rule states.
#[test]
fn a_scheduled_script_sees_the_phlox_list_values() {
    let source = b"print(tostring(llcompat.GetListLength({7, 2.5, \"1e3\"})))\n\
                   print(tostring(ll.List2Integer({7, 2.5}, 1)))\n\
                   print(tostring(llcompat.List2Integer({7, 2.5}, 1)))\n\
                   print(tostring(llcompat.List2Integer({7, 2.5}, 0)))\n\
                   print(tostring(llcompat.List2Integer({7, 2.5}, -1)))\n\
                   print(tostring(llcompat.List2Float({\"1e3\"}, 0)))\n\
                   print(tostring(llcompat.List2String({7}, 0)))\n\
                   print(tostring(llcompat.List2String({2.5}, 0)))\n\
                   print(tostring(llcompat.List2Key({\"hello\"}, 0)))\n\
                   print(tostring(llcompat.GetListEntryType({\"00000000-0000-0000-0000-000000000001\"}, 0)))\n\
                   print(tostring(llcompat.GetListEntryType({\"abc\"}, 0)))\n\
                   print(tostring(llcompat.List2Vector({\"1, 2, 3\"}, 0)))\n\
                   print(tostring(llcompat.List2Rot({\"<1,0,0>\"}, 0)))\n";
    let mut worker = ScriptThread::start().unwrap();
    let mut slice = worker.begin_script(1, source, 0.001, 1.0).unwrap();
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
    assert_eq!(lines.len(), 13, "printed: {:?}", slice.printed);
    // The length; then the engine's own native at its 1-based index; then the
    // replacement at the pin's indices: 0-based, and a negative index wrapped
    // once. The float of "1e3" is the pin's grammar's 1000.0, and the string
    // of the SLua table's 7 is the six-digit form the SLua width answers.
    // The entry type of the key-looking string is the pin's TYPE_KEY, where
    // the engine's stored code would say 3; "abc" says 3. The tuple parses
    // the way GetVector3Item and GetQuaternionItem read a string element —
    // and the rotation's `<1,0,0>` answers the w 0 the unit rule leaves, a
    // shape the identity fallback of a handler that skipped the string
    // element would answer `<0, 0, 0, 1>` for.
    assert_eq!(lines[0], "3", "the length is not the recorded one");
    assert_eq!(
        lines[1], "7",
        "the engine's native did not read its 1-based index"
    );
    assert_eq!(lines[2], "2", "llcompat.List2Integer is not 0-based");
    assert_eq!(
        lines[3], "7",
        "llcompat.List2Integer at 0 is not the first element"
    );
    assert_eq!(lines[4], "2", "a negative index did not wrap once");
    assert_eq!(
        lines[5], "1000",
        "llcompat.List2Float is not the pin's grammar"
    );
    assert_eq!(
        lines[6], "7.000000",
        "llcompat.List2String of 7 is not the six-digit form"
    );
    assert_eq!(
        lines[7], "2.500000",
        "llcompat.List2String of 2.5 is not the six-digit form"
    );
    assert_eq!(
        lines[8], "hello",
        "llcompat.List2Key did not return the string as it is"
    );
    assert_eq!(lines[9], "4", "the key string is not TYPE_KEY");
    assert_eq!(lines[10], "3", "a non-key string is not TYPE_STRING");
    assert_eq!(
        lines[11], "<1, 2, 3>",
        "llcompat.List2Vector did not parse the tuple"
    );
    assert_eq!(
        lines[12], "<1, 0, 0, 0>",
        "llcompat.List2Rot did not take the unit-rule w (the identity would say <0, 0, 0, 1>)"
    );
    worker.stop().unwrap();
}

/// The FormatException edge the recording leaves out: the leading-space hex
/// " 0x1F", which the pin's `CastToInt` answers with the hex arm and then a
/// `Substring(2)` that leaves "x1F" — an uncaught `FormatException`, the
/// pin's tick catch stops the script with it (PhloxExecutionScheduler.cs
/// 1441-1452), and the shout's message is the .NET one. The shim raises the
/// same text, the script stops after its earlier say, and both the default
/// run and the region start carry it. docs/found/Q354.md records the case.
#[test]
fn the_format_exception_edge_stops_the_script_with_the_pins_message() {
    let message = "The input string 'x1F' was not in a correct format.";
    let source = b"default {\n\
                   state_entry() {\n\
                   llSay(0, \"before\");\n\
                   llList2Integer([\" 0x1F\"], 0);\n\
                   llSay(0, \"after\");\n\
                   }\n\
                   }";

    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_script_says(source, true).unwrap();
    assert_eq!(
        run.says.len(),
        1,
        "the script said {:?} before it stopped",
        run.says
    );
    assert_eq!(
        String::from_utf8_lossy(&run.says[0].message),
        "before",
        "the say before the kill is not the recorded one"
    );
    assert_eq!(
        run.fault.as_deref(),
        Some(message),
        "the default run's fault is not the pin's FormatException text"
    );

    // The production path: the region start answers the engine's message and
    // the session does not stay held — the script is stopped, as the pin's
    // kill stops it.
    let item = Uuid::from_u128(0x33606);
    let asset = Uuid::from_u128(0x933606);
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
        Err(ScheduleError::Engine(text)) => assert_eq!(
            text, message,
            "the start's answer is not the pin's FormatException text"
        ),
        Ok(start) => panic!("the killed start returned: {start:?}"),
        Err(other) => panic!("the killed start refused: {other}"),
    }
    // The comment above claims the release; the readout proves it: the
    // fault path answers before the session is inserted, so the killed
    // item reads `None` — a start that leaked its session would keep the
    // item's slot and pass every assertion here.
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the killed start's session stays held"
    );
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => assert_eq!(
            says.len(),
            1,
            "the kill run said {:?} before it stopped",
            says
        ),
        Ok(other) => panic!("the first note is not the say before the kill: {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    }
    worker.stop().unwrap();
}

/// The bare-dot tuple part, probed end to end: the pin's part parse fails a
/// part whose mantissa carries no digit — measured on its own methods at the
/// pin, "." "-." "+." ".e5" and the Unicode-digit forms all fail while ".5",
/// "5." and "5.e5" parse — so `GetVector3Item` (LSLList.cs 345-366) keeps
/// `Vector3.Zero` for the whole string and the cast says the zero form the
/// recording's bad-string cases carry. Without the digit guard in
/// `try_parse_framework_single` the part parsed as 0 and the say carried
/// `<0.00000, 2.00000, 3.00000>`. docs/found/Q354.md records the fix.
#[test]
fn a_bare_dot_tuple_part_says_the_pins_zero_vector() {
    let source = b"default {\n\
                   state_entry() {\n\
                   llSay(0, (string)llList2Vector([\"., 2, 3\"], 0));\n\
                   }\n\
                   }";
    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_script_says(source, true).unwrap();
    assert!(run.fault.is_none(), "the probe faulted: {:?}", run.fault);
    assert_eq!(run.says.len(), 1, "the probe said {:?}", run.says);
    assert_eq!(
        String::from_utf8_lossy(&run.says[0].message),
        "<0.00000, 0.00000, 0.00000>",
        "the bare-dot part did not say the pin's zero vector"
    );
    worker.stop().unwrap();
}

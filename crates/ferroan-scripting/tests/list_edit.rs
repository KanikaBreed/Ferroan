// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The P4.F2.2 structural list edit cases (Q355) against the Phlox recording.
//!
//! The recording is `fixtures/script-oracle/list-edit.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin: forty-two
//! cases of `llList2List`, `llDeleteSubList`, `llListInsertList`,
//! `llListReplaceList`, `llList2ListStrided`, `llList2ListSlice` and
//! `osOldList2ListStrided`, each said with `llSay` on channel 0 as the case
//! name and the `(string)(expr)` text. Every case runs on the same
//! seven-element mixed-type list, and `(string)` of a list is the elements'
//! string forms concatenated — an int decimal, a float six digits, a string
//! as it is, a vector `<x.000000, y.000000, z.000000>` — so types and order
//! are exact in the text. `list-edit.lsl` is the script the recording is of,
//! and `list-edit-cases.txt` the name and expression of every said line,
//! both from the tool's one case list.
//!
//! The cases are replayed here on the Ferroan engine with the same name and
//! expression, and the said text must match the recording byte for byte.
//! Later tests cover the entries the production path uses: the region start
//! sees one case per function, `osOldList2ListStrided` included; a quanta
//! session sees the family through `llcompat`, with `ll` keeping the
//! engine's own SLua semantics; and the row's one out-of-range edge — a
//! start still negative after the length was added once, where the pin's
//! `data[i]` read throws `IndexOutOfRangeException` and the tick catch
//! stops the script — dies the way the pin's stop does, on both the worker
//! entry and the region path.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, ExecError, HostSay, RegionNote, RegionSink, ScheduleError,
    ScriptThread,
};
use uuid::Uuid;

/// The pin the recordings are of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The pin's fixed window that proves something did not happen
/// (`tools/region-trace-oracle` `Settle`: 200 ms).
const SETTLE: Duration = Duration::from_millis(200);

/// The pin's `IndexOutOfRangeException` message, as the .NET 10 runtime
/// words it (the capture at docs/found/Q415.md, .NET 10.0.114). This is the
/// text the pin's `osOldList2ListStrided` stop carries: the body reads
/// `data[i]` for every multiple of the stride in its passes (LSLSystemAPI.cs
/// 11992-12025), and a start still negative after the length was added once
/// puts a negative index in the loop. The row's recording names no kill
/// case, so the edge is not in `list-edit.txt`; the expectation is the
/// message the pin's stop would carry, and the engine reproduces it through
/// the Q336 kill mechanism (docs/found/Q355.md).
const INDEX_OUT_OF_RANGE: &str = "Index was outside the bounds of the array.";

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

/// The pin's recording of the list-edit run: one case per said line, the
/// case name and expression from `list-edit-cases.txt` beside the recorded
/// bytes.
struct ListRecording {
    cases: Vec<(&'static str, &'static str, Vec<u8>)>,
}

fn list_recording() -> ListRecording {
    let text = include_str!("../../../fixtures/script-oracle/list-edit.txt");
    let cases = include_str!("../../../fixtures/script-oracle/list-edit-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/list-edit.lsl");
    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "list-edit.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "list-edit.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in list-edit.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "list-edit.txt is not the recording of list-edit.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");

    let names: Vec<(&str, &str)> = cases
        .lines()
        .map(|line| {
            line.split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"))
        })
        .collect();
    assert_eq!(names.len(), said.len(), "one recording line per case");
    assert!(!names.is_empty());
    let out = names
        .iter()
        .zip(said.iter())
        .map(|((name, expr), (channel, bytes))| {
            assert_eq!(*channel, 0, "the case {name} was not said on channel 0");
            (*name, *expr, bytes.clone())
        })
        .collect();
    ListRecording { cases: out }
}

/// Every case, replayed on the Ferroan engine: the default-script run says
/// the recorded text byte for byte. The recording is the pin's, and the
/// digest covers the whole recording set, so the comparison is against
/// Phlox's own answers, not a Ferroan round trip.
#[test]
fn the_list_cases_match_the_phlox_recording() {
    let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
    let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
    let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
    let permissions = include_str!("../../../fixtures/script-oracle/permissions.txt");
    let int = include_str!("../../../fixtures/script-oracle/int.txt");
    let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
    let text = include_str!("../../../fixtures/script-oracle/list-edit.txt");
    let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
    assert_eq!(
        sha256_hex(
            format!("{defaults}{flood}{reset}{permissions}{int}{int_kill}{text}").as_bytes()
        ),
        digest.trim(),
        "the digest does not cover the recordings"
    );

    let recording = list_recording();
    let mut worker = ScriptThread::start().unwrap();
    for (name, expr, said) in &recording.cases {
        let source =
            format!("default{{state_entry(){{llSay(0, \"{name} \" + (string)({expr}));}}}}");
        let (run, _) = worker.run_script(source.as_bytes(), true).unwrap();
        assert_eq!(run.channel, 0, "case {name} did not say on channel 0");
        assert_eq!(
            run.message,
            *said,
            "case {name}: Ferroan says {:?}, the Phlox recording says {:?}",
            String::from_utf8_lossy(&run.message),
            String::from_utf8_lossy(said)
        );
    }
    worker.stop().unwrap();
}

/// The region-start entry sees the family too: `populate_start` installs
/// the functions where the production region start runs user LSL, and
/// `osOldList2ListStrided` reaches it under the mangled name the compiler
/// imports (docs/found/Q355.md). One recorded case per function — the
/// negative end, the past-end clamp, the inverted range, the out-of-stride
/// slice index and the two-pass wrap included — said through the start,
/// with the bytes the pin recorded.
#[test]
fn a_region_start_sees_the_phlox_list_values() {
    let recording = list_recording();
    let wanted = [
        "l2l_normal",
        "dsl_neg_end",
        "ins_past_end",
        "rep_inverted",
        "str_off_multiple",
        "slice_neg",
        "old_twopass",
    ];
    let selected: Vec<&(&'static str, &'static str, Vec<u8>)> = wanted
        .iter()
        .map(|name| {
            recording
                .cases
                .iter()
                .find(|case| case.0 == *name)
                .unwrap_or_else(|| panic!("the fixture records no {name} case"))
        })
        .collect();
    let mut source = String::from("default\n{\n    state_entry()\n    {\n");
    for (name, expr, _) in &selected {
        source.push_str(&format!(
            "        llSay(0, \"{name} \" + (string)({expr}));\n"
        ));
    }
    source.push_str("    }\n}\n");
    let expected: Vec<HostSay> = selected
        .iter()
        .map(|(_, _, bytes)| HostSay {
            channel: 0,
            message: bytes.clone(),
        })
        .collect();

    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x35501);
    let asset = Uuid::from_u128(0x935501);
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
    if let Ok(note) = rx.recv_timeout(SETTLE) {
        panic!("a note arrived inside the settle window: {note:?}");
    }
    assert!(
        worker.region_state(item).unwrap().is_some(),
        "the finished start stays held"
    );
    worker.stop().unwrap();
}

/// The row's one out-of-range edge, on both entries. A start still negative
/// after the length was added once (`-10` on a seven-element list) puts a
/// negative index in the stride loop, where the pin's `data[i]` read throws
/// `IndexOutOfRangeException` and the tick catch stops the script
/// (PhloxExecutionScheduler.cs 1441-1452). The worker entry carries the
/// engine's message as its error. The region path — the one the pin's stop
/// applies to — dies the way the pin's recording of the same mechanism
/// shows (`int-kill.txt`): the say before the call, the shout on
/// DEBUG_CHANNEL with the asset and the message, `RegionNote::Killed`
/// carrying the message, nothing after, and the item no longer held.
#[test]
fn the_osold_negative_start_stop_matches_the_pin() {
    // The base list of the recording, with a start of -10: -10 + 7 = -3,
    // still negative, so the first multiple of the stride in the pass is
    // index -3 and the pin's array read throws there.
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"before\");\n        osOldList2ListStrided([1, 2.5, \"x\", <4,5,6>, 7.5, \"z\", 8], -10, 5, 1);\n        llSay(0, \"after\");\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();

    // The worker entry: the engine's message, and no say back — the run
    // died before it could answer.
    match worker.run_script(source, true) {
        Err(ExecError::Engine(message)) => assert_eq!(
            message, INDEX_OUT_OF_RANGE,
            "the default-script run does not carry the pin's message"
        ),
        Ok((say, _)) => panic!(
            "the default-script run survived the kill: channel {} message {:?}",
            say.channel,
            String::from_utf8_lossy(&say.message)
        ),
        Err(other) => panic!("the default-script run refused: {other}"),
    }

    // The region path: the pin's stop, in the pin's order.
    let item = Uuid::from_u128(0x35502);
    let asset = Uuid::from_u128(0x935502);
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    match worker.region_start(item, asset, source, CHANGED_REGION_START, true, sink) {
        Err(ScheduleError::Engine(message)) => assert_eq!(
            message, INDEX_OUT_OF_RANGE,
            "the start's answer is not the pin's termination reason"
        ),
        Ok(start) => panic!("the killed start returned: {start:?}"),
        Err(other) => panic!("the killed start refused: {other}"),
    }
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => assert_eq!(
            says,
            vec![HostSay {
                channel: 0,
                message: b"before".to_vec(),
            }],
            "the say before the kill"
        ),
        Ok(other) => panic!("the first note is not the say before the kill: {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    }
    let shout = format!(
        "Script error: Script {asset} encountered a problem and was stopped: {INDEX_OUT_OF_RANGE}"
    );
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => assert_eq!(
            says,
            vec![HostSay {
                channel: DEBUG_CHANNEL,
                message: shout.into_bytes(),
            }],
            "the shout is not the pin's stop shout"
        ),
        Ok(other) => panic!("the shout note is not a say: {other:?}"),
        Err(error) => panic!("no shout note arrived: {error}"),
    }
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Killed { message }) => assert_eq!(
            message, INDEX_OUT_OF_RANGE,
            "the kill note is not the pin's termination reason"
        ),
        Ok(other) => panic!("the third note is not the kill: {other:?}"),
        Err(error) => panic!("no kill note arrived: {error}"),
    }
    if let Ok(note) = rx.recv_timeout(SETTLE) {
        panic!("a note arrived after the kill: {note:?}");
    }
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the killed script is still held"
    );
    worker.stop().unwrap();
}

/// What the quanta script's nineteen print lines must say, and what each
/// line is. The values are the recorded cases' on the same list minus the
/// vector (Luau has no vector literal), so every function is exercised and
/// every element the assertions touch is checked, not only a count.
const QUANTA_EXPECTED: [(&str, &str); 19] = [
    ("2.5", "llcompat.List2List(L, 1, 3)[1]"),
    ("7.5", "llcompat.List2List(L, 1, 3)[3]"),
    ("3", "#llcompat.List2List(L, 1, 3)"),
    ("4", "#llcompat.DeleteSubList(L, 1, 2)"),
    ("1", "llcompat.DeleteSubList(L, 1, 2)[1]"),
    ("8", "llcompat.DeleteSubList(L, 1, 2)[4]"),
    ("7", "#llcompat.ListInsertList(L, {0.5}, 2)"),
    ("0.5", "llcompat.ListInsertList(L, {0.5}, 2)[3]"),
    ("5", "#llcompat.ListReplaceList(L, {9.5}, 2, 3)"),
    ("9.5", "llcompat.ListReplaceList(L, {9.5}, 2, 3)[3]"),
    ("3", "#llcompat.List2ListStrided(L, 0, 5, 2)"),
    ("1", "llcompat.List2ListStrided(L, 0, 5, 2)[1]"),
    (
        "z",
        "llcompat.List2ListStrided(L, 0, 5, 2)[3] — the walk is 0, 2, 4 and index 4 is \"z\"",
    ),
    ("2", "#llcompat.List2ListSlice(L, 0, -1, 3, 0)"),
    ("7.5", "llcompat.List2ListSlice(L, 0, -1, 3, 0)[2]"),
    ("2", "#llcompat.OldList2ListStrided(L, 3, 1, 2)"),
    ("1", "llcompat.OldList2ListStrided(L, 3, 1, 2)[1]"),
    ("z", "llcompat.OldList2ListStrided(L, 3, 1, 2)[2]"),
    (
        "10",
        "ll.List2List({10, 20, 30}, 1, 2)[1] keeps the engine's own semantics",
    ),
];

/// The quanta entry is the third environment site: `populate_print` installs
/// the family where `begin_script` and `run_quanta` build their environment
/// (the same setup the default-script run uses, Q336), and this test is what
/// keeps that wiring falsifiable — without it, deleting the call would leave
/// the suite green. The quanta environment is the engine's SLua one, so the
/// family reaches it through `llcompat`: the engine registers the
/// compat-eligible four into `ll` with compat mode off there (lll.cpp
/// 1049-1059), and the last line pins that `ll` keeps them — a port that
/// dropped the environment condition would shadow `ll.List2List` and answer
/// LSL's `[1, 2]`, whose first element is 20, where the engine's 1-based
/// range says 10. The script is Luau, not LSL: bare statements and the list
/// without its vector element (Luau has no vector literal), and every print
/// wrapped in `tostring` — the quanta print record takes strings only, so a
/// bare length or number marks the record bad. The recording's `(string)`
/// text is the LSL replay's job; this test's is the wiring and the values.
#[test]
fn a_quanta_session_sees_the_phlox_list_values() {
    let source = b"local L = {1, 2.5, \"x\", 7.5, \"z\", 8}\n\
                   print(tostring(llcompat.List2List(L, 1, 3)[1]))\n\
                   print(tostring(llcompat.List2List(L, 1, 3)[3]))\n\
                   print(tostring(#llcompat.List2List(L, 1, 3)))\n\
                   print(tostring(#llcompat.DeleteSubList(L, 1, 2)))\n\
                   print(tostring(llcompat.DeleteSubList(L, 1, 2)[1]))\n\
                   print(tostring(llcompat.DeleteSubList(L, 1, 2)[4]))\n\
                   print(tostring(#llcompat.ListInsertList(L, {0.5}, 2)))\n\
                   print(tostring(llcompat.ListInsertList(L, {0.5}, 2)[3]))\n\
                   print(tostring(#llcompat.ListReplaceList(L, {9.5}, 2, 3)))\n\
                   print(tostring(llcompat.ListReplaceList(L, {9.5}, 2, 3)[3]))\n\
                   print(tostring(#llcompat.List2ListStrided(L, 0, 5, 2)))\n\
                   print(tostring(llcompat.List2ListStrided(L, 0, 5, 2)[1]))\n\
                   print(tostring(llcompat.List2ListStrided(L, 0, 5, 2)[3]))\n\
                   print(tostring(#llcompat.List2ListSlice(L, 0, -1, 3, 0)))\n\
                   print(tostring(llcompat.List2ListSlice(L, 0, -1, 3, 0)[2]))\n\
                   print(tostring(#llcompat.OldList2ListStrided(L, 3, 1, 2)))\n\
                   print(tostring(llcompat.OldList2ListStrided(L, 3, 1, 2)[1]))\n\
                   print(tostring(llcompat.OldList2ListStrided(L, 3, 1, 2)[2]))\n\
                   print(tostring(ll.List2List({10, 20, 30}, 1, 2)[1]))\n";
    let mut worker = ScriptThread::start().unwrap();

    // The scheduled entry, resumed until it finishes.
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
    assert_eq!(
        lines.len(),
        QUANTA_EXPECTED.len(),
        "printed: {:?}",
        slice.printed
    );
    for (i, (want, what)) in QUANTA_EXPECTED.iter().enumerate() {
        assert_eq!(lines[i], *want, "{what}: printed {:?}", slice.printed);
    }

    // The one-shot entry, the same source.
    let run = worker.run_quanta(source, 0.001, 1.0).unwrap();
    assert_eq!(
        run.first_status, 0,
        "the quanta run did not finish: {}",
        run.printed
    );
    let lines: Vec<&str> = run.printed.lines().collect();
    assert_eq!(
        lines.len(),
        QUANTA_EXPECTED.len(),
        "printed: {:?}",
        run.printed
    );
    for (i, (want, what)) in QUANTA_EXPECTED.iter().enumerate() {
        assert_eq!(lines[i], *want, "{what}: printed {:?}", run.printed);
    }
    worker.stop().unwrap();
}

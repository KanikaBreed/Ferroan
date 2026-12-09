// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F2.2 structural list edit cases (Q355) against the Phlox recording.
//!
//! The recording is `fixtures/script-oracle/list-edit.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin: forty-seven
//! cases of `llList2List`, `llDeleteSubList`, `llListInsertList`,
//! `llListReplaceList`, `llList2ListStrided`, `llList2ListSlice` and
//! `osOldList2ListStrided`, each said with `llSay` on channel 0 as the case
//! name and the `(string)(expr)` text. Forty-two of the cases run on the
//! same seven-element mixed-type list; the five `*_empty_src` cases run on
//! the empty list or an empty insert source — the pin's null-or-empty
//! answers (`LSLSystemAPI.cs` 16100, 16111, 16218, 16231 and 16313), which
//! the handlers state as their early returns — and `(string)` of a list is
//! the elements' string forms concatenated — an int decimal, a float six
//! digits, a string as it is, a vector `<x.000000, y.000000, z.000000>` —
//! so types and order are exact in the text. `list-edit.lsl` is the script
//! the recording is of, and `list-edit-cases.txt` the name and expression
//! of every said line, both from the tool's one case list.
//!
//! The cases are replayed here on the Ferroan engine with the same name and
//! expression, and the said text must match the recording byte for byte.
//! Nine of the forty-seven are `osOldList2ListStrided` cases and stay in the
//! recording as recorded-but-pending: the review of 9 December dropped the
//! os* half of the row until the `ossl` routing (Q418) lands — D10 puts the
//! OSSL surface on that table, the row lists its P4.16 dependency, and the
//! engine registers neither the mangled name nor a declaration (the
//! mechanism and the standing order are in docs/found/Q355.md) — so the
//! replay skips them by exact name in [`PENDING`], and the row that
//! registers the body under `ossl` replays them against the same bytes.
//! Later tests cover the entries the production path uses: the region start
//! sees one case per installed function, and a quanta session sees the
//! family through `llcompat`, with `ll` keeping the engine's own SLua
//! semantics.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, RegionNote, RegionSink, ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The routing a region-start test hands the script thread, as the sibling
/// recording tests' own `routing()` does (Q294's argument): no stored
/// choice, on a region with the shipped ini's layout.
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

/// The nine `osOldList2ListStrided` cases the recording holds and this
/// engine does not replay: the review of 9 December dropped the os* half of
/// the row until the `ossl` routing (Q418) lands — the manager's standing
/// order of 8 December holds the os* halves of mixed rows until then
/// (docs/found/Q355.md) — so no declaration is appended to the builtins
/// text and no handler is registered: a replay of these cases would not
/// even compile (`E_UNDECLARED`). The skip is by exact name and pinned to
/// the recording by
/// [`the_pending_skip_is_pinned_to_the_recorded_os_cases`]: every name
/// here must be one of the recording's `osOldList2ListStrided` cases,
/// every recorded case of that function must be here, every installed
/// function must keep a replayed case, and the replayed count is asserted
/// against the recording's — so a stale or a widened list fails the suite.
/// The row that registers the body under `ossl` replays these against the
/// recorded bytes.
const PENDING: [&str; 9] = [
    "old_twopass",
    "old_stride_zero_based",
    "old_stride_zero",
    "old_neg_stride",
    "old_equal_ends",
    "old_past_end",
    "old_both_past",
    "old_neg_index",
    "old_neg_end",
];

/// The six functions `populate_listedit` installs: every one of them must
/// keep at least one replayed case, so a widened skip list cannot retire a
/// function's comparisons silently.
const INSTALLED: [&str; 6] = [
    "llList2List",
    "llDeleteSubList",
    "llList2ListStrided",
    "llListInsertList",
    "llList2ListSlice",
    "llListReplaceList",
];

/// The one os* name the pending cases record; the skip list is pinned to
/// the recording's cases of it.
const PENDING_FUNCTION: &str = "osOldList2ListStrided";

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

/// Every installed case, replayed on the Ferroan engine: the default-script
/// run says the recorded text byte for byte. The recording is the pin's,
/// and the digest covers the whole recording set, so the comparison is
/// against Phlox's own answers, not a Ferroan round trip. The nine
/// `osOldList2ListStrided` cases are recorded-but-pending ([`PENDING`]).
#[test]
fn the_list_cases_match_the_phlox_recording() {
    let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
    let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
    let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
    let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
    let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
    let permissions = include_str!("../../../fixtures/script-oracle/permissions.txt");
    let int = include_str!("../../../fixtures/script-oracle/int.txt");
    let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
    let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
    let min_delay = include_str!("../../../fixtures/script-oracle/mindelay.txt");
    let timers = include_str!("../../../fixtures/script-oracle/timers.txt");
    let vec = include_str!("../../../fixtures/script-oracle/vec.txt");
    let json = include_str!("../../../fixtures/script-oracle/json.txt");
    let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
    let json_list = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
    let text = include_str!("../../../fixtures/script-oracle/list-edit.txt");
    let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
    assert_eq!(
        sha256_hex(
            format!(
                "{defaults}{flood}{strings}{overflow}{reset}{permissions}{int}{int_kill}{parse}{min_delay}{timers}{vec}{json}{json_get}{json_list}{text}"
            )
            .as_bytes()
        ),
        digest.trim(),
        "the digest does not cover the recordings"
    );

    let recording = list_recording();
    for name in PENDING {
        assert!(
            recording.cases.iter().any(|case| case.0 == name),
            "PENDING names a case the recording does not hold: {name}"
        );
    }
    let mut worker = ScriptThread::start().unwrap();
    let mut replayed = 0;
    for (name, expr, said) in &recording.cases {
        if PENDING.contains(name) {
            continue;
        }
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
        replayed += 1;
    }
    assert_eq!(
        replayed,
        recording.cases.len() - PENDING.len(),
        "the replay did not cover every installed case"
    );
    worker.stop().unwrap();
}

/// The skip list is pinned to the recording, not free to grow: the
/// replayed-count assertion above accounts for the skip, so a recorded
/// case added to [`PENDING`] would leave the replay green — the first-pass
/// review of 9 December named exactly that hole. This test derives the
/// os* set from the recording itself, every case whose expression calls
/// [`PENDING_FUNCTION`], and asserts that [`PENDING`] is exactly that set
/// in both directions, and that every installed function keeps at least
/// one replayed case. A widened skip therefore cannot silently retire a
/// comparison the row owes: a non-os* name fails the first assertion, an
/// unskipped os* case fails the second, and skipping every case of an
/// installed function fails the last.
#[test]
fn the_pending_skip_is_pinned_to_the_recorded_os_cases() {
    let recording = list_recording();
    let os_prefix = format!("{PENDING_FUNCTION}(");
    let os_cases: Vec<&str> = recording
        .cases
        .iter()
        .filter(|(_, expr, _)| expr.starts_with(&os_prefix))
        .map(|(name, _, _)| *name)
        .collect();
    assert!(
        !os_cases.is_empty(),
        "the recording holds no {PENDING_FUNCTION} case for the skip to be pinned to"
    );
    for name in PENDING {
        assert!(
            os_cases.contains(&name),
            "PENDING skips {name}, which is not one of the recording's {PENDING_FUNCTION} cases"
        );
    }
    for name in &os_cases {
        assert!(
            PENDING.contains(name),
            "the recording holds the {PENDING_FUNCTION} case {name}, which PENDING does not skip"
        );
    }
    for function in INSTALLED {
        let prefix = format!("{function}(");
        assert!(
            recording
                .cases
                .iter()
                .any(|(name, expr, _)| !PENDING.contains(name) && expr.starts_with(&prefix)),
            "no replayed case exercises {function}, so the skip retired it"
        );
    }
}

/// The region-start entry sees the family too: `populate_start` installs
/// the functions where the production region start runs user LSL. One
/// recorded case per installed function — the negative end, the past-end
/// clamp, the inverted range and the out-of-stride slice index included —
/// said through the start, with the bytes the pin recorded.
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
            routing(),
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

/// What the quanta script's sixteen print lines must say, and what each
/// line is. The values are the recorded cases' on the same list minus the
/// vector (Luau has no vector literal), so every installed function is
/// exercised and every element the assertions touch is checked, not only a
/// count.
const QUANTA_EXPECTED: [(&str, &str); 16] = [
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

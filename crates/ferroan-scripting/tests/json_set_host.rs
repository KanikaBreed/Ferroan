// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.F2.7 (Q361) as scripts see it: llJsonSetValue and llList2Json through
//! the script host, against the Phlox recording.
//!
//! The result cases run as the recording's own cases, joined into one say per
//! script, because `run_script` records one say. The expected bytes are the
//! recording's `say` lines decoded from the capture, so the comparison side is
//! the pin's, not this crate's. The setters never throw — the pin's bare catch
//! (LSLSystemAPI.cs 17904, 18166) answers the runtime's exceptions with
//! JSON_INVALID — so the whole script runs and says every case, and there is
//! no death fixture here. Two engine-specific readings the fixture cannot
//! carry (the byte-order mark and the raw lone unit arrive as the raw bytes
//! the engine's lexer holds; the fixture spells them `llChar`, which the
//! engine does not have) join the script the way Q360's g08 and FIX 4 did,
//! and the two documented divergences of docs/found/Q361.md carry their own
//! tests with the engine's answers.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, RegionNote, RegionSink, ScriptThread, StartRouting,
};
use uuid::Uuid;

fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// One recorded `say` line's hex back to its bytes.
fn unhex(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    assert_eq!(bytes.len() % 2, 0, "a hex line has an even length");
    (0..bytes.len() / 2)
        .map(|i| {
            let hi = (bytes[2 * i] as char).to_digit(16).expect("a hex digit");
            let lo = (bytes[2 * i + 1] as char)
                .to_digit(16)
                .expect("a hex digit");
            (hi * 16 + lo) as u8
        })
        .collect()
}

/// The SHA-256 of the bytes, lowercase hex — the form the oracle's
/// `<set>.sha256` holds beside each recording.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The say lines the pin recorded for `json-set.lsl`, in the order the script
/// says them: s01-s48, then L01-L24.
fn recorded_says() -> Vec<Vec<u8>> {
    let text = include_str!("../../../fixtures/script-oracle/json-set.txt");
    // The recording is the one the oracle digested beside it (Q432):
    // `json-set.sha256` is the SHA-256 of `json-set.txt` alone.
    assert_eq!(
        sha256_hex(text.as_bytes()),
        include_str!("../../../fixtures/script-oracle/json-set.sha256").trim(),
        "json-set.txt does not match json-set.sha256"
    );
    assert!(
        text.starts_with("pin 7dbaf74dd6d4c520d31875b7e37a31fade29323a\n"),
        "the recording is the pin's"
    );
    let mut state = None;
    let mut says = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("say ") {
            says.push(unhex(rest));
        } else if let Some(rest) = line.strip_prefix("state ") {
            state = Some(rest.to_owned());
        }
    }
    assert_eq!(state.as_deref(), Some("Waiting"), "the script finished");
    says
}

/// The recording's 72 cases in its order, joined into one say. The two engine
/// readings the fixture spells `llChar` arrive as the raw bytes: s25's
/// byte-order mark as the three bytes the mark encodes to, in a literal of
/// its own (the engine's lexer refuses a mark joined with escapes and
/// brackets in one literal — Q360's g08 split, docs/found/Q360.md), and s28's
/// lone unit as the three bytes U+D800 encodes to (Q360's FIX 4 pattern).
/// And L12/L13 exchange the fixture's two expressions: the engine's
/// `llPow(0.0, -1.0)` is +Inf where the pin's is -Inf (docs/found/Q361.md
/// records the llPow sign divergence), so each line carries the expression
/// that feeds the setter the float its recorded answer was made from — the
/// recorded bytes hold, and the setter's ±Inf rendering is what they compare.
/// The answers are the recording's, including s25's and s28's JSON_INVALID.
fn setter_script() -> Vec<u8> {
    [
        r#"string deep(integer d)
{
    string s = "1";
    integer i;
    for (i = 0; i < d; i++)
    {
        s = "[" + s + "]";
    }
    return s;
}

list zeros(integer n)
{
    list s = [];
    integer i;
    for (i = 0; i < n; i++)
    {
        s = s + [0];
    }
    return s;
}

default
{
    state_entry()
    {
        key k = "12345678-1234-1234-1234-123456789abc";
        string out = "";
        out = out + "s01 " + llJsonSetValue("{}", [], "x");
        out = out + "s02 " + llJsonSetValue("", [0], "x");
        out = out + "s03 " + llJsonSetValue("", ["a"], "x");
        out = out + "s04 " + llJsonSetValue("{\"a\": 1}", ["a"], "x");
        out = out + "s05 " + llJsonSetValue("{\"b\": 1, \"a\": 2}", ["c"], "x");
        out = out + "s06 " + llJsonSetValue("{\"b\": 1, \"a\": 2}", ["b"], "x");
        out = out + "s07 " + llJsonSetValue("{\"a\": 1, \"a\": 2}", ["a"], "x");
        out = out + "s08 " + llJsonSetValue("[10, 20, 30]", [1], "x");
        out = out + "s09 " + llJsonSetValue("[10, 20, 30]", [3], "x");
        out = out + "s10 " + llJsonSetValue("[10, 20, 30]", [JSON_APPEND], "x");
        out = out + "s11 " + llJsonSetValue("[10, 20, 30]", [5], "x");
        out = out + "s12 " + llJsonSetValue("[10, 20, 30]", [1], JSON_DELETE);
        out = out + "s13 " + llJsonSetValue("{\"a\": 1, \"b\": 2}", ["a"], JSON_DELETE);
        out = out + "s14 " + llJsonSetValue("{\"a\": 1}", ["b"], JSON_DELETE);
        out = out + "s15 " + llJsonSetValue("{\"a\": {\"b\": 1}}", ["a", "b"], "x");
        out = out + "s16 " + llJsonSetValue("{\"a\": 5}", ["a", 0], "x");
        out = out + "s17 " + llJsonSetValue("[10, 20]", ["0"], "x");
        out = out + "s18 " + llJsonSetValue("[10, 20]", [2.0], "x");
        out = out + "s19 " + llJsonSetValue("[10, 20]", [-1.0], "x");
        out = out + "s20 " + llJsonSetValue("[10, 20]", [2.5], "x");
        out = out + "s21 " + llJsonSetValue("{\"a\": 1}", [2.5], "x");
        out = out + "s22 " + llJsonSetValue("{\"k\": 1.50, \"s\": \" a \"}", ["j"], "x");
        out = out + "s23 " + llJsonSetValue("{\"k\": \"\\u0041\"}", ["j"], "x");
        out = out + "s24 " + llJsonSetValue("{\"\\u0041\": 1}", ["j"], "x");
        out = out + "s25 " + llJsonSetValue(""#
            .as_bytes(),
        &[0xEF, 0xBB, 0xBF],
        r#"" + "{\"a\": 1}", ["b"], "x");
        out = out + "s26 " + llJsonSetValue("not json", [0], "x");
        out = out + "s27 " + llJsonSetValue(deep(65), zeros(65), "x");
        out = out + "s28 " + llJsonSetValue("[" + ""#
            .as_bytes(),
        &[0xED, 0xA0, 0x80],
        r#"" + "]", [0], "x");
        out = out + "s29 " + llJsonSetValue("", [0], "42");
        out = out + "s30 " + llJsonSetValue("", [0], " x ");
        out = out + "s31 " + llJsonSetValue("", [0], " 42 ");
        out = out + "s32 " + llJsonSetValue("", [0], JSON_TRUE);
        out = out + "s33 " + llJsonSetValue("", [0, 0], "{\"a\": 1}");
        out = out + "s34 " + llJsonSetValue("[10]", [-1], JSON_DELETE);
        out = out + "s35 " + llJsonSetValue("", [0], "a\"b\\c\td");
        out = out + "s36 " + llJsonSetValue("{\"a\": 1}", [k], "x");
        out = out + "s37 " + llJsonSetValue("[[1, 2], [3, 4]]", [0, 1], "x");
        out = out + "s38 " + llJsonSetValue("[10, 20]", [" 1 "], "x");
        out = out + "s39 " + llJsonSetValue("{\"a\": 1}", [2], "x");
        out = out + "s40 " + llJsonGetValue("{\"12345678-1234-1234-1234-123456789abc\": 1}", [k]);
        out = out + "s41 " + llJsonValueType("{\"12345678-1234-1234-1234-123456789abc\": 1}", [k]);
        out = out + "s42 " + llJsonSetValue("{\"a\": 0}", ["a"], "\"q\"");
        out = out + "s43 " + llJsonSetValue("{}", [<1, 2.5, -3>], "x");
        out = out + "s44 " + llJsonSetValue("", [<1, 2.5, -3>], "x");
        out = out + "s45 " + llJsonSetValue("{}", [<0, 0, 0, 1>], "x");
        out = out + "s46 " + llJsonSetValue("", [<0, 0, 0, 1>], "x");
        out = out + "s47 " + llJsonSetValue("{}", [(float)"1e999"], "x");
        out = out + "s48 " + llJsonSetValue("{}", [(float)"-1e999"], "x");
        out = out + "L01 " + llList2Json(JSON_ARRAY, [1, 2.5, "hi", JSON_NULL]);
        out = out + "L02 " + llList2Json(JSON_ARRAY, []);
        out = out + "L03 " + llList2Json(JSON_OBJECT, ["a", 1, "b", "two"]);
        out = out + "L04 " + llList2Json(JSON_OBJECT, []);
        out = out + "L05 " + llList2Json(JSON_OBJECT, ["a", 1, "b"]);
        out = out + "L06 " + llList2Json(JSON_OBJECT, [1, "x"]);
        out = out + "L07 " + llList2Json("array", [1]);
        out = out + "L08 " + llList2Json(JSON_ARRAY, [1.0 / 3.0]);
        out = out + "L09 " + llList2Json(JSON_ARRAY, [1e9]);
        out = out + "L10 " + llList2Json(JSON_ARRAY, [-0.0]);
        out = out + "L11 " + llList2Json(JSON_ARRAY, [llSqrt(-1.0)]);
        out = out + "L12 " + llList2Json(JSON_ARRAY, [0.0 - llPow(0.0, -1.0)]);
        out = out + "L13 " + llList2Json(JSON_ARRAY, [llPow(0.0, -1.0)]);
        out = out + "L14 " + llList2Json(JSON_ARRAY, ["  hi  "]);
        out = out + "L15 " + llList2Json(JSON_ARRAY, [" true ", JSON_FALSE]);
        out = out + "L16 " + llList2Json(JSON_ARRAY, ["42"]);
        out = out + "L17 " + llList2Json(JSON_ARRAY, ["[1, 2]", "{\"a\": 1}", "\"x\""]);
        out = out + "L18 " + llList2Json(JSON_ARRAY, [<1, 2.5, -3>]);
        out = out + "L19 " + llList2Json(JSON_ARRAY, [<123456.789, 0.0234375, 0.0078125>]);
        out = out + "L20 " + llList2Json(JSON_ARRAY, [<0, 0, 0, 1>]);
        out = out + "L21 " + llList2Json(JSON_ARRAY, [k]);
        out = out + "L22 " + llList2Json(JSON_OBJECT, [k, "v"]);
        out = out + "L23 " + llList2Json(JSON_OBJECT, ["a", "[1]"]);
        out = out + "L24 " + llList2Json(JSON_ARRAY, [NULL_KEY]);
        llSay(0, out);
    }
}"#
        .as_bytes(),
    ]
    .concat()
}

#[test]
fn the_recorded_setter_cases_match_the_recording() {
    let says = recorded_says();
    assert_eq!(says.len(), 72, "one say per case");
    let expected: Vec<u8> = says.concat();
    let mut thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_script(&setter_script(), true).unwrap();
    thread.stop().unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(say.message, expected, "the 72 setter cases, byte for byte");
}

#[test]
fn the_engine_rejects_a_nested_list_literal() {
    // The rendering divergence docs/found/Q361.md records: the pin renders a
    // nested list element through LSLList.ToString() — brackets,
    // comma-separated, each element's own ToString — and quotes the text;
    // the engine's element cast joins the elements with the empty separator
    // and no brackets. The divergence is unreachable from an engine script:
    // the engine's LSL compiler (Tailslide) rejects a nested list literal at
    // compile time — "Lists may not contain other lists" (logger.cc) — and
    // llJson2List flattens nested JSON to its raw text in both engines
    // (Q360's port, the recording's shape), so no engine script holds a list
    // inside a list. The test holds the engine's refusal; the pin's rendering
    // is not compared here because no engine run can produce it.
    let source = r#"default
{
    state_entry()
    {
        llSay(0, llList2Json(JSON_ARRAY, [[1, 2]]));
    }
}"#;
    let mut thread = ScriptThread::start().unwrap();
    let error = thread.run_script(source.as_bytes(), true).unwrap_err();
    thread.stop().unwrap();
    let text = error.to_string();
    assert!(
        text.contains("Lists may not contain other lists"),
        "the engine's refusal, not a different error: {text}"
    );
}

#[test]
fn a_value_with_a_lone_unit_is_refused() {
    // The divergence docs/found/Q361.md records on the value side: the pin
    // embeds a lone unit the value carries and returns the document with it
    // (JsonQuote writes the unit as it is); the boundary here cannot carry a
    // lone unit into a Rust string, and the setter answers JSON_INVALID —
    // the same answer the pin gives a raw document (17904), never a stop.
    // The three bytes are U+D800 as the engine's string conversions encode
    // it, the bytes Q360's FIX 4 reproduction produced.
    let source: Vec<u8> = [
        r#"default
{
    state_entry()
    {
        llSay(0, llJsonSetValue("", [0], ""#
            .as_bytes(),
        &[0xED, 0xA0, 0x80],
        r#""));
    }
}"#
        .as_bytes(),
    ]
    .concat();
    let mut thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_script(&source, true).unwrap();
    thread.stop().unwrap();
    // JSON_INVALID, U+FDD0, as its UTF-8.
    assert_eq!(say.message, [0xEF, 0xB7, 0x90]);
}

/// The refusal readouts of one limit id, counted from the diag metrics.
fn refuse_hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The entries charge does not refuse a list the engine lets a script build:
/// 200 elements cross the shim's marshalling twice — the build writes the
/// array the pin's rules write, the getter's walk misses and answers
/// JSON_INVALID — and no `script.json-bytes` refusal is recorded. The
/// engine's own memory budget refuses a script-built list past a few thousand
/// elements (the probe numbers are in docs/found/Q361.md), so the charge —
/// which a list past 10,922 elements would cross — bounds the boundary layer
/// itself; this test holds the other side, that a legal list stays legal
/// through it.
#[test]
fn a_vm_legal_list_is_not_refused_by_the_entries_charge() {
    let source = r#"list zeros(integer n)
{
    list s = [];
    integer i;
    for (i = 0; i < n; i++)
    {
        s += 0;
    }
    return s;
}

default
{
    state_entry()
    {
        list g = zeros(200);
        llSay(0, "L " + llList2Json(JSON_ARRAY, g) + " G " + llJsonGetValue("[1,2]", g));
    }
}"#;
    let id = ferroan_diag::SCRIPT_JSON_BYTES;
    let before = refuse_hits(id);
    let mut thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_script(source.as_bytes(), true).unwrap();
    thread.stop().unwrap();
    // The array is 200 zeros joined, and the getter's path misses at the
    // second index into the scalar, answering JSON_INVALID (U+FDD0, its UTF-8
    // as in the lone-unit test above) — the point here is that both answers
    // arrive and no refusal is recorded, rather than the entries charge
    // answering either.
    let expected = format!(
        "L [{}] G \u{FDD0}",
        (0..200).map(|_| "0").collect::<Vec<_>>().join(",")
    );
    assert_eq!(
        say.message,
        expected.as_bytes(),
        "the 200-element list builds and reads through the charge"
    );
    assert_eq!(
        refuse_hits(id),
        before,
        "a VM-legal list records no entries refusal"
    );
}

/// The install check: every script environment installs both setters, and
/// each entry point is exercised. The kind arguments are the constants
/// `ll.JsonValueType` answers — U+FDD2 and U+FDD1 — so the check also reads
/// the constants back across the boundary the way a script's own constants
/// arrive. An install that dropped either name leaves the LSL compiler's
/// imported calls without a function, and the run fails or prints `nil`.
fn quanta_setter_source() -> &'static [u8] {
    br#"print(tostring(ll.JsonSetValue('{"a": 1}', {'b'}, 'x')))
print(tostring(llcompat.JsonSetValue('[1]', {0}, 'x')))
print(tostring(ll.List2Json(ll.JsonValueType('[1]'), {7})))
print(tostring(llcompat.List2Json(ll.JsonValueType('{"a": 1}'), {'k', 1})))
"#
}

/// The expected printed lines: the set answers, the appends and the builds
/// answer, on both tables.
const QUANTA_SETTER_LINES: [&str; 4] = ["{\"a\":1,\"b\":\"x\"}", "[\"x\"]", "[7]", "{\"k\":1}"];

#[test]
fn a_quanta_script_sees_the_json_setters() {
    let mut worker = ScriptThread::start().unwrap();
    // The script neither sleeps nor shouts, so the first resume finishes the
    // slice.
    let run = worker
        .run_quanta(quanta_setter_source(), 0.001, 1.0)
        .unwrap();
    assert_eq!(
        run.first_status, 0,
        "the script did not finish: {}",
        run.printed
    );
    let lines: Vec<&str> = run.printed.lines().collect();
    assert_eq!(lines, QUANTA_SETTER_LINES, "printed: {:?}", run.printed);
    worker.stop().unwrap();
}

/// The scheduled entry: `begin_script` and `resume_script` build their
/// sessions on the second quanta entry, the other consumer of
/// `populate_print` (Q360's review FIX).
#[test]
fn a_scheduled_script_sees_the_json_setters() {
    let mut worker = ScriptThread::start().unwrap();
    let mut slice = worker
        .begin_script(1, quanta_setter_source(), 0.001, 1.0)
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
    assert_eq!(lines, QUANTA_SETTER_LINES, "printed: {:?}", slice.printed);
    worker.stop().unwrap();
}

/// The region-start entry: a region-start script is user LSL, and the say
/// carries the set's answer and a build's, with the float written the way
/// the invariant `ToString()` writes it (`2.5`, not six digits — the float
/// arm of llList2Json, 18174-18181).
#[test]
fn a_region_start_sees_the_json_setters() {
    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x36101);
    let asset = Uuid::from_u128(0x936101);
    let (tx, _rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let source = br#"default { state_entry() { llSay(0, "s " + llJsonSetValue("{\"a\": 1}", ["b"], "x") + " L " + llList2Json(JSON_ARRAY, [1, 2.5])); } }"#;
    let start = worker
        .region_start(
            item,
            asset,
            source,
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
        )
        .unwrap();
    assert!(start.finished, "the region start did not finish");
    assert!(start.ran_state_entry, "state_entry did not run");
    assert_eq!(start.says.len(), 1, "says: {:?}", start.says);
    assert_eq!(start.says[0].channel, 0, "the say is not on channel 0");
    assert_eq!(
        start.says[0].message, b"s {\"a\":1,\"b\":\"x\"} L [1,2.5]",
        "the setters did not answer through the region start"
    );
    worker.stop().unwrap();
}

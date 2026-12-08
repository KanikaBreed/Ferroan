// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! P4.F2.6 (Q360) as scripts see it: the three JSON getters through the
//! script host, against the Phlox recording and the two death fixtures.
//!
//! The result cases run as the recording's own cases, joined into one say per
//! script, because `run_script` records one say. The expected bytes are the
//! recording's `say` lines decoded from the capture, so the comparison side is
//! the pin's, not this crate's. The death cases run the death fixtures as
//! written and compare the stop with the recording's `terminated` line; the
//! FIX 2, FIX 3 and FIX 4 deaths have no fixture of their own and carry the
//! runtime's message, which the crate's unit tests hold against the probes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::ScriptThread;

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

/// The 35 say lines the pin recorded for `json.lsl`, in the order the script
/// says them: g01-g13, t01-t09, d01-d04, j01-j09.
fn recorded_says() -> Vec<Vec<u8>> {
    let text = include_str!("../../../fixtures/script-oracle/json.txt");
    assert!(
        text.starts_with("pin 7dbaf74dd6d4c520d31875b7e37a31fade29323a\n"),
        "the recording is the pin's"
    );
    text.lines()
        .filter_map(|line| line.strip_prefix("say "))
        .map(unhex)
        .collect()
}

/// The `terminated` line of a death recording: the exact message the stop
/// carried.
fn terminated_message(fixture: &str) -> String {
    for line in fixture.lines() {
        if let Some(rest) = line.strip_prefix("terminated ") {
            return rest.to_owned();
        }
    }
    panic!("the recording has no terminated line");
}

/// Run one LSL source and return the message the stop carried. A script that
/// keeps running is a test failure, not a message.
fn stop_message(source: &[u8]) -> String {
    let mut thread = ScriptThread::start().unwrap();
    let result = thread.run_script(source, true);
    thread.stop().unwrap();
    match result {
        Ok((say, _)) => panic!("the script kept running and said {:?}", say.message),
        Err(error) => error.to_string(),
    }
}

#[test]
fn the_getters_answer_from_a_script() {
    let mut thread = ScriptThread::start().unwrap();
    let source = br#"default
{
    state_entry()
    {
        llSay(0, llJsonGetValue("{\"greeting\": \"hello\"}", ["greeting"]));
    }
}"#;
    let (say, _) = thread.run_script(source, true).unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(say.message, b"hello");
    thread.stop().unwrap();
}

/// The recording's 25 getter cases (g01-g13, t01-t09, d01-d03), in its order,
/// joined into one say. g08 spells the byte-order mark as the raw bytes the
/// pin's `llChar(65279)` produces: the engine has no `llChar`, and a literal
/// carries the same three bytes the compiler hands the string as it is. The
/// mark joins the document from its own literal because the engine's lexer
/// refuses one literal holding the mark, an escape and a bracket together —
/// the join is what the fixture's concatenation does at run time anyway, and
/// the answer is the recording's ("g08 2"). docs/found/Q360.md records the
/// lexer refusal.
fn getter_script() -> Vec<u8> {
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
        string out = "";
        out = out + "g01 " + llJsonGetValue("true", []);
        out = out + "g02 " + llJsonGetValue("{\"greeting\": \"hello\"}", ["greeting"]);
        out = out + "g03 " + llJsonGetValue("[10, 20, 30]", [1]);
        out = out + "g04 " + llJsonGetValue("{ \"a\" : {\"b\" : 1} }", ["a"]);
        out = out + "g05 " + llJsonGetValue("[10, 20.50, 1e2]", [1]);
        out = out + "g06 " + llJsonGetValue("[10]", ["a"]);
        out = out + "g07 " + llJsonGetValue("{\"a\": 1}", [0]);
        out = out + "g08 " + llJsonGetValue(""#
            .as_bytes(),
        &[0xEF, 0xBB, 0xBF],
        r#"" + "{\"a\": [1, 2]}", ["a", 1]);
        out = out + "g09 " + llJsonGetValue("{\"a\": 1}", ["b"]);
        out = out + "g10 " + llJsonGetValue("[10]", [5]);
        out = out + "g11 " + llJsonGetValue("[10]", [-1]);
        out = out + "g12 " + llJsonGetValue("{\"a\": 1, \"a\": 2}", ["a"]);
        out = out + "g13 " + llJsonGetValue("True", []);
        out = out + "t01 " + llJsonValueType("{\"a\": 1}", []);
        out = out + "t02 " + llJsonValueType("[1]", []);
        out = out + "t03 " + llJsonValueType("5", []);
        out = out + "t04 " + llJsonValueType("\"abc\"", []);
        out = out + "t05 " + llJsonValueType("true", []);
        out = out + "t06 " + llJsonValueType("false", []);
        out = out + "t07 " + llJsonValueType("null", []);
        out = out + "t08 " + llJsonValueType("{\"a\": 1}", ["b"]);
        out = out + "t09 " + llJsonValueType("\"\\ud800\"", []);
        out = out + "d01 " + llJsonGetValue(deep(64), zeros(64));
        out = out + "d02 " + llJsonGetValue(deep(65), zeros(65));
        out = out + "d03 " + llJsonValueType(deep(65), zeros(65));
        llSay(0, out);
    }
}"#
        .as_bytes(),
    ]
    .concat()
}

#[test]
fn the_recorded_getter_cases_match_the_recording() {
    let says = recorded_says();
    assert_eq!(says.len(), 35);
    let expected: Vec<u8> = says[..25].concat();
    let mut thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_script(&getter_script(), true).unwrap();
    thread.stop().unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(say.message, expected, "the 25 getter cases, byte for byte");
}

/// The recording's list cases but for j06, with the fixture's own `show`
/// helper, joined into one say. j06 has its own test below: the engine's
/// float rendering diverges from the pin's there, and the divergence is the
/// engine's, not the getter's.
fn list_script() -> Vec<u8> {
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

string show(list v)
{
    integer n = llGetListLength(v);
    string s = "n" + (string)n;
    integer i;
    for (i = 0; i < n; i++)
    {
        s = s + " " + (string)llGetListEntryType(v, i) + ":" + llList2String(v, i);
    }
    return s;
}

default
{
    state_entry()
    {
        string out = "";
        out = out + "d04 " + show(llJson2List(deep(65)));
        out = out + "j01 " + show(llJson2List(""));
        out = out + "j02 " + show(llJson2List("not json"));
        out = out + "j03 " + show(llJson2List("[1, 1.0]"));
        out = out + "j04 " + show(llJson2List("[3000000000]"));
        out = out + "j05 " + show(llJson2List("[1e2]"));
        out = out + "j07 " + show(llJson2List("{\"a\": 1, \"b\": \"two\"}"));
        out = out + "j08 " + show(llJson2List("[1, [2, 3], {\"b\": 4}]"));
        out = out + "j09 " + show(llJson2List("true"));
        llSay(0, out);
    }
}"#
    .as_bytes()
    .to_vec()
}

#[test]
fn the_recorded_list_cases_match_the_recording() {
    let says = recorded_says();
    // All of the recording's list lines but j06 (index 31), in its order.
    let mut expected: Vec<u8> = Vec::new();
    for line in says[25..31].iter().chain(says[32..].iter()) {
        expected.extend_from_slice(line);
    }
    let mut thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_script(&list_script(), true).unwrap();
    thread.stop().unwrap();
    assert_eq!(say.channel, 0);
    assert_eq!(say.message, expected, "the 9 list cases, byte for byte");
}

#[test]
fn the_engine_renders_a_large_float_element_at_seven_digits() {
    // j06 of the recording: the pin said "j06 n1 2:12345679395506094080.000000",
    // the full expansion of the f32 its GetSingle parsed. The element here is
    // that same f32 — the crate's unit tests hold its bits — but the engine's
    // own llList2String renders a float past seven significant digits at
    // those digits, "12345680000000000000.000000". A bare LSL literal shows
    // the same rendering (llList2String([12345678901234567890.0], 0)), so the
    // divergence is the engine's float-to-string cast, not the getter's
    // element, and llList2String is an engine builtin this item does not
    // replace. docs/found/Q360.md records it.
    let source = r#"string show(list v)
{
    integer n = llGetListLength(v);
    string s = "n" + (string)n;
    integer i;
    for (i = 0; i < n; i++)
    {
        s = s + " " + (string)llGetListEntryType(v, i) + ":" + llList2String(v, i);
    }
    return s;
}

default
{
    state_entry()
    {
        llSay(0, "j06 " + show(llJson2List("[12345678901234567890]")));
    }
}"#;
    let mut thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_script(source.as_bytes(), true).unwrap();
    thread.stop().unwrap();
    assert_eq!(say.message, b"j06 n1 2:12345680000000000000.000000");
}

#[test]
fn a_lone_surrogate_value_stops_the_script() {
    // The fixture as written: it says "before" and then dies. The stop is
    // the recording's terminated line, byte for byte; the say before the
    // stop is the Phlox harness's record, and `run_script` surfaces the stop.
    let source = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.lsl");
    let want = terminated_message(include_str!(
        "../../../fixtures/script-oracle/json-lone-surrogate-get.txt"
    ));
    assert_eq!(stop_message(source.as_bytes()), want);
}

#[test]
fn a_lone_surrogate_element_stops_json2list() {
    let source = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.lsl");
    let want = terminated_message(include_str!(
        "../../../fixtures/script-oracle/json-lone-surrogate-list.txt"
    ));
    assert_eq!(stop_message(source.as_bytes()), want);
}

#[test]
fn a_malformed_member_name_stops_both_getters() {
    // FIX 2: the lookup of "a" reads past its match into the malformed name
    // and stops there, through either getter — the probe-confirmed rule the
    // crate's unit tests hold.
    let want = terminated_message(include_str!(
        "../../../fixtures/script-oracle/json-lone-surrogate-get.txt"
    ));
    let value = r#"default
{
    state_entry()
    {
        llSay(0, llJsonGetValue("{\"a\":1,\"\\ud800\":2}", ["a"]));
    }
}"#;
    let value_type = r#"default
{
    state_entry()
    {
        llSay(0, llJsonValueType("{\"a\":1,\"\\ud800\":2}", ["a"]));
    }
}"#;
    assert_eq!(stop_message(value.as_bytes()), want);
    assert_eq!(stop_message(value_type.as_bytes()), want);
}

#[test]
fn the_escape_form_names_the_surrogate_error() {
    // FIX 3: the high-surrogate escape followed by the escape for `a` names
    // that unit; the same units spelled with a literal `a` name the missing
    // low surrogate instead (the crate's unit tests hold both).
    let source = r#"default
{
    state_entry()
    {
        llSay(0, llJsonGetValue("\"\\ud800\\u0061\"", []));
    }
}"#;
    assert_eq!(
        stop_message(source.as_bytes()),
        "Cannot read invalid UTF-16 JSON text as string. Invalid surrogate value: '0x0061'."
    );
}

#[test]
fn a_raw_unpaired_unit_stops_the_script() {
    // FIX 4: the string a script built from raw UTF-16 arrives as the
    // invalid UTF-8 its code units encode to — here the three bytes of
    // U+D800 in the literal, the bytes the Phlox reproduction's
    // `llGetSubString(llChar(128512), 0, 0)` produces — and the boundary
    // stops the script with the runtime's transcode message.
    let source: Vec<u8> = [
        "default\n{\n    state_entry()\n    {\n        llSay(0, llJsonGetValue(\"".as_bytes(),
        &[0xED, 0xA0, 0x80],
        "\", []));\n    }\n}".as_bytes(),
    ]
    .concat();
    assert_eq!(
        stop_message(&source),
        "Cannot transcode invalid UTF-16 string to UTF-8 JSON text."
    );
}

#[test]
fn a_raw_surrogate_pair_reads_back() {
    // FIX 4, the other half: a pair transcodes to the character it names, so
    // a getter reads it back. U+10000 comes out as its four-byte UTF-8.
    let source: Vec<u8> = [
        r#"default
{
    state_entry()
    {
        llSay(0, llJsonGetValue("[\""#
            .as_bytes(),
        &[0xED, 0xA0, 0x80, 0xED, 0xB0, 0x80],
        r#"\"]", [0]));
    }
}"#
        .as_bytes(),
    ]
    .concat();
    let mut thread = ScriptThread::start().unwrap();
    let (say, _) = thread.run_script(&source, true).unwrap();
    thread.stop().unwrap();
    assert_eq!(say.message, [0xF0, 0x90, 0x80, 0x80]);
}

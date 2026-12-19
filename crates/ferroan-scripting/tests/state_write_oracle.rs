// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.25b's write side against the pin's own capture: the recording
//! `fixtures/script-oracle/snapshot.txt` — the Q279 run's two `GetXMLState`
//! documents — rebuilt from its lines and written back through
//! `write_xml_state`.
//!
//! The row: the wrapper carries the queue, the running flag and no stack
//! frames; the outer element carries `Engine="YEngine"`, `UUID` and `Asset`;
//! the inner `<ScriptState SourceHash>` is the pin's `sourceHash`. The
//! capture is the authority on all of it, and every input below is read off
//! the recording's own lines — the item, asset and source hash, the eleven
//! array lengths and their kept entries, the ehArgs value, the flags and
//! codes, the permissions, the detect records, the queue with its parameters
//! and detect records, the plugin list, the experience key and the heap use —
//! with the declarations parsed back out of the capture's own
//! `GlobalsSignature` attribute. The queued section's written document must
//! equal the capture byte for byte and hash to the section's `document`
//! line; the frames section's must equal the capture in everything except
//! the `<Snapshot>` text, whose blob the writer produces without the frames
//! the capture carries: the writer's frameless stream is the capture's blob
//! up to its closing string, the capture continues with the recorded frame's
//! name and call number, and both streams end with the empty closing string.
//!
//! What the fixture proves, against the port:
//!
//! - the digest is the set's own, `snapshot.sha256`, the SHA-256 of
//!   `snapshot.txt` alone, and the recording names Pin10;
//! - the queued capture, rebuilt from its lines and written, is the capture:
//!   byte for byte, and its SHA-256 is the `document` line. The writer's
//!   attribute order, escaping, element order, value texts, base64 and blob
//!   bytes all ride in that one comparison;
//! - the frames capture is the same in everything but the `<Snapshot>` text,
//!   and the writer's blob is the capture's blob minus the frame the writer
//!   refuses to carry: the shared prefix, the recorded frame's funcName and
//!   callNo where the capture's frame loop put them, and the closing string
//!   both streams end with;
//! - the writer's own blob reads back through `decode_snapshot` and the
//!   written document through `load_snapshot`: every field of the recording's
//!   lines — migration version, the flag, the codes, the absent marker, the
//!   ehArgs value and its one argument, all eleven array lengths and their
//!   kept entries, the permissions, the top-level detect record's ten fields,
//!   the two queued events with their parameter and detect lines, the nine
//!   plugin entries — comes back out of the writer's output;
//! - the frames section's `stackframes` is at least one: the capture really
//!   carried the frame the writer leaves out, so the prefix proof rests on a
//!   stream the pin wrote with frames and the writer without.
//!
//! The expectations the fixture cannot falsify, and where each one comes
//! from. Every one is a literal written in this file rather than a read of
//! the recording:
//!
//! - the pin revision `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, from
//!   `docs/REFERENCES.md` at Pin10;
//! - the schema version `1` and the fingerprint `LS,LSL,MOD,OSSL` the
//!   capture's own attributes carry and the writer's constants answer
//!   (`XMRInstMain.cs` 167, the `*_Api` classes `ApiManager` scans);
//! - the eleven slot names and their order, `SendArrays`' order
//!   (`XMRInstAbstract.cs` 43-63), which the `arraylen`/`arraynull`/`kept`
//!   lines are keyed by;
//! - the eleven element codes the arrays carry, `SysType2String` over
//!   `KnownSysType2String` (`XMRInstAbstract.cs` 1732-1772): `xa`, `ch`,
//!   `do`, `in`, `li`, `ob`, `ro`, `st`, `ve`, `sc` and `de[]`;
//! - the kept lines' default entries: the run records only the non-default
//!   ones (a zero float or integer, a null string, a zero vector), so a slot
//!   shorter than its kept lines' indices would be rebuilt from the default
//!   each kind holds — the writer's `Encode::Null` for a null string, the
//!   zero for the numbers;
//! - the base64 standard alphabet with padding, `Convert.ToBase64String`'s;
//! - the frame line's three fields, the index, the funcName and the call
//!   number (`tools/script-oracle/Sets/Snapshot.cs`, the frame loop's own
//!   `Write(funcName)` / `Write(callNo)` order, `XMRInstAbstract.cs`
//!   1501-1506).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use ferroan_scripting::{
    ArrayData, DetectParam, Encode, Global, GlobalArray, HandlerState, ParamValue, StateDocument,
    StatePermissions, StateValue, Value, WriteEvent, XmlState, decode_snapshot, load_snapshot,
    write_xml_state,
};

/// The Pin10 revision in `docs/REFERENCES.md`, which the recording names.
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

const RECORDING: &str = include_str!("../../../fixtures/script-oracle/snapshot.txt");
const DIGEST: &str = include_str!("../../../fixtures/script-oracle/snapshot.sha256");

/// The eleven slots in `SendArrays`' order: the array, the recording's slot
/// name, and the element code the blob's SYSARRAY carries.
const SLOTS: [(GlobalArray, &str, &str); 11] = [
    (GlobalArray::Arrays, "arr", "xa"),
    (GlobalArray::Chars, "chars", "ch"),
    (GlobalArray::Floats, "floats", "do"),
    (GlobalArray::Integers, "integers", "in"),
    (GlobalArray::Lists, "lists", "li"),
    (GlobalArray::Objects, "objects", "ob"),
    (GlobalArray::Rotations, "rotations", "ro"),
    (GlobalArray::Strings, "strings", "st"),
    (GlobalArray::Vectors, "vectors", "ve"),
    (GlobalArray::SdtObjects, "sdt-objects", "sc"),
    (GlobalArray::SdtInterfaces, "sdt-interfaces", "de[]"),
];

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// ── The recording ────────────────────────────────────────────────────────────

/// One section of the recording: its name and the lines it carries, in order.
struct Section {
    name: String,
    lines: Vec<String>,
}

impl Section {
    /// The tab-separated fields of every line keyed `key`, the key stripped.
    /// A longer key that starts with `key` does not match: what follows the
    /// key has to be a tab.
    fn fields(&self, key: &str) -> Vec<Vec<&str>> {
        self.lines
            .iter()
            .filter_map(|line| line.strip_prefix(key))
            .filter_map(|rest| rest.strip_prefix('\t'))
            .map(|rest| rest.split('\t').collect())
            .collect()
    }

    /// The one line keyed `key`, and its single value.
    fn value(&self, key: &str) -> &str {
        let found = self.fields(key);
        assert_eq!(
            found.len(),
            1,
            "{} holds {} {key} lines",
            self.name,
            found.len()
        );
        assert_eq!(found[0].len(), 1, "{key} carries {} fields", found[0].len());
        found[0][0]
    }
}

/// The recording parsed into its three header lines and its two sections.
fn recording() -> (String, String, String, Vec<Section>) {
    let mut pin = None;
    let mut script = None;
    let mut frames_script = None;
    let mut sections: Vec<Section> = Vec::new();
    for line in RECORDING.lines() {
        if let Some(rest) = line.strip_prefix("pin ") {
            pin = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("script ") {
            script = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("frames-script ") {
            frames_script = Some(rest.to_owned());
        } else if let Some(name) = line.strip_prefix("section ") {
            sections.push(Section {
                name: name.to_owned(),
                lines: Vec::new(),
            });
        } else if let Some(section) = sections.last_mut() {
            section.lines.push(line.to_owned());
        } else {
            panic!("a line before any section: {line}");
        }
    }
    (
        pin.expect("the recording names no pin"),
        script.expect("the recording names no script"),
        frames_script.expect("the recording names no frames-script"),
        sections,
    )
}

// ── The capture's small readers ──────────────────────────────────────────────

/// One double-quoted attribute of the capture, the first spelling of the
/// name: the root comes first, so `<State>`'s attributes win over
/// `<ScriptState>`'s when both carry the name.
fn capture_attr(document: &str, name: &str) -> String {
    let needle = format!("{name}=\"");
    let rest = document
        .split_once(&needle)
        .unwrap_or_else(|| panic!("the capture carries no {name} attribute"))
        .1;
    rest.split_once('"')
        .unwrap_or_else(|| panic!("the capture's {name} attribute is not closed"))
        .0
        .to_owned()
}

/// One `<name>text</name>` element of the capture, when it carries one.
fn capture_text(document: &str, name: &str) -> Option<String> {
    let rest = document.split_once(&format!("<{name}>"))?.1;
    let text = rest.split_once(&format!("</{name}>"))?.0;
    Some(text.to_owned())
}

/// An `<x, y, z>` or `<x, y, z, s>` field as its doubles. The recording's
/// detect lines carry the tool's round-trip rendering over the live
/// instance's values; both sides are parsed and the writer's six-decimal
/// rendering is compared within its precision.
fn numbers(text: &str) -> Vec<f64> {
    text.strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or_else(|| {
            panic!("a vector or rotation field that is not wrapped in angle brackets: {text}")
        })
        .split(',')
        .map(|field| {
            field.trim().parse().unwrap_or_else(|error| {
                panic!("a vector field that is not a number: {field}: {error}")
            })
        })
        .collect()
}

fn vec3(text: &str) -> [f64; 3] {
    let fields = numbers(text);
    assert_eq!(
        fields.len(),
        3,
        "a vector field that is not three numbers: {text}"
    );
    [fields[0], fields[1], fields[2]]
}

fn quat(text: &str) -> [f64; 4] {
    let fields = numbers(text);
    assert_eq!(
        fields.len(),
        4,
        "a rotation field that is not four numbers: {text}"
    );
    [fields[0], fields[1], fields[2], fields[3]]
}

/// The capture's detect attributes render at six decimals, so a number read
/// off the capture is rounded by at most half of its last decimal place; the
/// two sides' numbers are compared within 1e-6, orders of magnitude past it.
const DETECT_NEAR: f64 = 1e-6;

fn near3(got: [f64; 3], text: &str, what: &str) {
    let want = vec3(text);
    for index in 0..3 {
        assert!(
            (got[index] - want[index]).abs() <= DETECT_NEAR,
            "{what} field {index} is {} against {text}",
            got[index]
        );
    }
}

fn near4(got: [f64; 4], text: &str, what: &str) {
    let want = quat(text);
    for index in 0..4 {
        assert!(
            (got[index] - want[index]).abs() <= DETECT_NEAR,
            "{what} field {index} is {} against {text}",
            got[index]
        );
    }
}

fn parse_uuid(text: &str, what: &str) -> Uuid {
    Uuid::parse_str(text).unwrap_or_else(|error| panic!("{what} is not a UUID: {text}: {error}"))
}

fn parse_i32(text: &str, what: &str) -> i32 {
    text.parse()
        .unwrap_or_else(|error| panic!("{what} is not an integer: {text}: {error}"))
}

// ── The recording's values as writer inputs ─────────────────────────────────

/// One recorded CLR type and text as the [`StateValue`] the writer carries,
/// through the same allow-list resolution the reader makes. A type the
/// comparison does not map stops the test by name rather than being written
/// as a guess.
fn state_value_for(clr_type: &str, text: &str) -> StateValue {
    match clr_type {
        "System.Boolean" => StateValue::Bool(text == "True"),
        "System.Int32" => StateValue::Int(parse_i32(text, "an Int32 text")),
        "System.Int64" => StateValue::Long(text.parse().expect("an Int64 text that is not one")),
        "System.Single" => StateValue::Float(text.parse().expect("a Single text that is not one")),
        "System.Double" => StateValue::Double(text.parse().expect("a Double text that is not one")),
        "System.String" => StateValue::Text(text.to_owned()),
        "OpenMetaverse.UUID" => StateValue::Uuid(parse_uuid(text, "a UUID text")),
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger" => {
            StateValue::LslInt(parse_i32(text, "an LSLInteger text"))
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLFloat" => {
            StateValue::LslFloat(text.parse().expect("an LSLFloat text that is not one"))
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLString" => {
            StateValue::LslText(text.to_owned())
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Vector3" => StateValue::Vector(vec3(text)),
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Quaternion" => {
            StateValue::Rotation(quat(text))
        }
        other => panic!("the recording wrote a {other} the comparison does not map"),
    }
}

/// One recorded CLR type and text as the [`Encode`] the blob carries, for
/// the ehArgs object array. A type the blob codec does not carry stops the
/// test by name.
fn encode_for(clr_type: &str, text: &str) -> Encode {
    match clr_type {
        "System.Boolean" => Encode::Bool(text == "True"),
        "System.Int32" => Encode::Int(parse_i32(text, "an Int32 text")),
        "System.Single" => Encode::Float(text.parse().expect("a Single text that is not one")),
        "System.Double" => Encode::Double(text.parse().expect("a Double text that is not one")),
        "System.String" => Encode::Str(Rc::from(text)),
        other => panic!("the recording wrote a {other} the blob comparison does not map"),
    }
}

/// The capture's `GlobalsSignature` parsed back into the writer's inputs:
/// the eleven sizes and the declarations, each name one of the eleven.
fn parse_signature(signature: &str) -> ([i32; 11], Vec<Global>) {
    let mut parts = signature.split(';');
    let sizes_text = parts
        .next()
        .expect("the signature has no size list")
        .strip_prefix("sz=")
        .expect("the signature's first group is not sz=");
    let fields: Vec<&str> = sizes_text.split(',').collect();
    assert_eq!(
        fields.len(),
        11,
        "the signature's size list is not eleven long"
    );
    let mut sizes = [0; 11];
    for (index, field) in fields.iter().enumerate() {
        sizes[index] = parse_i32(field, "a signature size");
    }
    let mut globals = Vec::new();
    for group in parts {
        let (name, slots) = group
            .split_once(':')
            .unwrap_or_else(|| panic!("a signature group without slots: {group}"));
        assert!(
            GlobalArray::from_type_name(name).is_some(),
            "the signature names {name}, which is not one of the eleven"
        );
        for slot in slots.split(',').filter(|slot| !slot.is_empty()) {
            let (index, global_name) = slot
                .split_once('=')
                .unwrap_or_else(|| panic!("a signature slot without an index: {slot}"));
            globals.push(Global {
                name: global_name.to_owned(),
                type_name: name.to_owned(),
                index: parse_i32(index, "a signature slot index"),
            });
        }
    }
    (sizes, globals)
}

/// The section's eleven arrays as the writer's inputs: `None` for a slot the
/// instance holds no array of, and one `ArrayData` per length line, rebuilt
/// from the kept lines over the default each kind holds. The run records only
/// the non-default entries (a zero float or integer, a null string, a zero
/// vector), so a slot can be longer than its kept lines; the default fills
/// the rest, the way the pin's own arrays hold them.
fn build_arrays(section: &Section) -> Vec<Option<Rc<ArrayData>>> {
    let kept = section.fields("kept");
    SLOTS
        .iter()
        .map(|&(_array, slot, code)| {
            let nulls = section
                .fields("arraynull")
                .iter()
                .any(|fields| fields[0] == slot);
            if nulls {
                assert!(
                    section.fields("arraylen").iter().all(|f| f[0] != slot),
                    "{slot} carries both an arraynull and an arraylen line"
                );
                return None;
            }
            let lengths: Vec<Vec<&str>> = section
                .fields("arraylen")
                .iter()
                .filter(|fields| fields[0] == slot)
                .cloned()
                .collect();
            assert_eq!(
                lengths.len(),
                1,
                "{slot} carries {} length lines",
                lengths.len()
            );
            assert_eq!(
                lengths[0].len(),
                2,
                "an arraylen line carries the slot and the length"
            );
            let len: usize = lengths[0][1]
                .parse()
                .expect("an arraylen that is not a number");
            let mut entries: Vec<(usize, Encode)> = Vec::new();
            let mut slot_kept: Vec<Vec<&str>> = kept
                .iter()
                .filter(|fields| fields[0] == slot)
                .cloned()
                .collect();
            slot_kept.sort_by_key(|fields| {
                fields[1]
                    .parse::<usize>()
                    .expect("a kept index that is not a number")
            });
            for fields in &slot_kept {
                assert_eq!(
                    fields.len(),
                    3,
                    "a kept line carries the slot, the index and the text"
                );
                let index: usize = fields[1]
                    .parse()
                    .expect("a kept index that is not a number");
                assert!(index < len, "a kept {slot} index past the array's length");
                let encode = match slot {
                    "floats" => {
                        Encode::Double(fields[2].parse().expect("a kept float that is not one"))
                    }
                    "integers" => Encode::Int(parse_i32(fields[2], "a kept integer")),
                    "strings" => Encode::Str(Rc::from(fields[2])),
                    "vectors" => {
                        let components = vec3(fields[2]);
                        Encode::Vector(components[0], components[1], components[2])
                    }
                    other => panic!(
                        "the recording keeps a {other} entry; the run only records the four \
                         script-typed slots"
                    ),
                };
                entries.push((index, encode));
            }
            // The default each of the four kinds holds where the run recorded
            // no entry; the seven other slots the run requires empty.
            let default = match slot {
                "floats" => Encode::Double(0.0),
                "integers" => Encode::Int(0),
                "strings" => Encode::Null,
                "vectors" => Encode::Vector(0.0, 0.0, 0.0),
                _ => {
                    assert_eq!(len, 0, "the instance holds a non-empty {slot} array");
                    return Some(Rc::new(ArrayData {
                        code,
                        items: Vec::new(),
                    }));
                }
            };
            let mut items = vec![default; len];
            for (index, encode) in entries {
                items[index] = encode;
            }
            Some(Rc::new(ArrayData { code, items }))
        })
        .collect()
}

/// The section's ehArgs as the writer's input: `None` for the null a
/// completed handler leaves, one `object[]` for the grab path's own array.
fn build_eh_args(section: &Section) -> Option<Rc<ArrayData>> {
    let head = section.value("eh-args");
    if head == "null" {
        assert!(
            section.fields("eh-arg").is_empty(),
            "the run recorded eh-arg lines for null ehArgs"
        );
        return None;
    }
    let count: usize = head.parse().expect("an eh-args count that is not a number");
    let args = section.fields("eh-arg");
    assert_eq!(
        args.len(),
        count,
        "the run recorded {} eh-arg lines for {count}",
        args.len()
    );
    let items: Vec<Encode> = args
        .iter()
        .enumerate()
        .map(|(index, fields)| {
            assert_eq!(fields.len(), 3, "an eh-arg line carries 3 fields");
            assert_eq!(
                fields[0],
                index.to_string(),
                "the eh-arg lines are not numbered in order"
            );
            encode_for(fields[1], fields[2])
        })
        .collect();
    Some(Rc::new(ArrayData { code: "ob", items }))
}

/// One detect line — `qdetect` or `detectrec` — as its [`DetectParam`]: the
/// index pair, then the ten fields in the writer's order.
fn detect_from_fields(fields: &[&str]) -> DetectParam {
    assert_eq!(fields.len(), 12, "a detect line carries 12 fields");
    DetectParam {
        key: parse_uuid(fields[2], "a detect key"),
        offset_pos: vec3(fields[3]),
        link_num: parse_i32(fields[4], "a linkNum"),
        group: parse_uuid(fields[5], "a detect group"),
        name: fields[6].to_owned(),
        owner: parse_uuid(fields[7], "a detect owner"),
        position: vec3(fields[8]),
        rotation: quat(fields[9]),
        kind: parse_i32(fields[10], "a detect type"),
        velocity: vec3(fields[11]),
    }
}

/// The section's top-level `<DetectArray>` records: the `detectrec` lines,
/// the run's index `0` meaning the top-level array, the records numbered in
/// order behind it.
fn build_top_detect(section: &Section) -> Option<Vec<DetectParam>> {
    let count: usize = section
        .value("detect")
        .parse()
        .expect("a detect count that is not a number");
    let lines = section.fields("detectrec");
    assert_eq!(
        lines.len(),
        count,
        "the run recorded {} detectrec lines for {count}",
        lines.len()
    );
    if count == 0 {
        assert!(lines.is_empty());
        return None;
    }
    Some(
        lines
            .iter()
            .enumerate()
            .map(|(index, fields)| {
                assert_eq!(
                    fields[0], "0",
                    "a detectrec line is not the top-level array's"
                );
                assert_eq!(
                    fields[1],
                    (index + 1).to_string(),
                    "the detectrec lines are not numbered in order"
                );
                detect_from_fields(fields)
            })
            .collect(),
    )
}

/// The section's queue as the writer's inputs: the `qevent` lines with their
/// `qparam` and `qdetect` lines behind them, each event's counts checked
/// against its own lines. The names borrow the section; the values are owned.
fn build_queue(section: &Section) -> (Vec<&str>, Vec<Vec<StateValue>>, Vec<Vec<DetectParam>>) {
    let count: usize = section
        .value("queue")
        .parse()
        .expect("a queue count that is not a number");
    let events = section.fields("qevent");
    assert_eq!(
        events.len(),
        count,
        "the run recorded {} qevent lines for {count}",
        events.len()
    );
    let qparams = section.fields("qparam");
    let qdetects = section.fields("qdetect");
    let mut names = Vec::new();
    let mut params_all = Vec::new();
    let mut detects_all = Vec::new();
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.len(), 4, "a qevent line carries 4 fields");
        assert_eq!(
            event[0],
            (index + 1).to_string(),
            "the qevent lines are not numbered in order"
        );
        names.push(event[1]);
        let param_count: usize = event[2]
            .parse()
            .expect("a parameter count that is not a number");
        let event_params: Vec<Vec<&str>> = qparams
            .iter()
            .filter(|fields| fields[0] == event[0])
            .cloned()
            .collect();
        assert_eq!(
            event_params.len(),
            param_count,
            "event {} records {} parameters and {} qparam lines",
            event[0],
            param_count,
            event_params.len()
        );
        let params: Vec<StateValue> = event_params
            .iter()
            .enumerate()
            .map(|(position, fields)| {
                assert_eq!(fields.len(), 4, "a qparam line carries 4 fields");
                assert_eq!(
                    fields[1],
                    position.to_string(),
                    "the qparam lines are not numbered in order"
                );
                state_value_for(fields[2], fields[3])
            })
            .collect();
        params_all.push(params);
        let detect_count: usize = event[3]
            .parse()
            .expect("a detect count that is not a number");
        let event_detects: Vec<Vec<&str>> = qdetects
            .iter()
            .filter(|fields| fields[0] == event[0])
            .cloned()
            .collect();
        assert_eq!(
            event_detects.len(),
            detect_count,
            "event {} records {} detects and {} qdetect lines",
            event[0],
            detect_count,
            event_detects.len()
        );
        detects_all.push(
            event_detects
                .iter()
                .enumerate()
                .map(|(position, fields)| {
                    assert_eq!(
                        fields[1],
                        (position + 1).to_string(),
                        "the qdetect lines are not numbered in order"
                    );
                    detect_from_fields(fields)
                })
                .collect(),
        );
    }
    (names, params_all, detects_all)
}

/// The section's plugin entries as the writer's inputs, numbered in order.
fn build_plugins(section: &Section) -> Vec<StateValue> {
    let count: usize = section
        .value("plugins")
        .parse()
        .expect("a plugin count that is not a number");
    let entries = section.fields("pluginentry");
    assert_eq!(
        entries.len(),
        count,
        "the run recorded {} pluginentry lines for {count}",
        entries.len()
    );
    entries
        .iter()
        .map(|fields| {
            assert_eq!(fields.len(), 3, "a pluginentry line carries 3 fields");
            state_value_for(fields[1], fields[2])
        })
        .collect()
}

// ── The written document against the recording's lines ──────────────────────

/// One decoded blob value as the text the recording writes it in, the same
/// mapping the Q279 run's reader comparison makes.
fn value_text(value: &Value<'_>) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::I32(value) => value.to_string(),
        Value::LslInt(value) => value.to_string(),
        Value::F64(bits) => f64::from_bits(*bits).to_string(),
        Value::LslFloat(bits) => f64::from_bits(*bits).to_string(),
        Value::F32(bits) => f32::from_bits(*bits).to_string(),
        Value::Bool(value) => {
            if *value {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Value::Char(value) => value.to_string(),
        Value::Str(value) => (*value).to_owned(),
        Value::LslStr(Some(value)) => (*value).to_owned(),
        Value::LslStr(None) => "null".to_owned(),
        Value::Vector { x, y, z } => format!(
            "<{}, {}, {}>",
            f64::from_bits(*x),
            f64::from_bits(*y),
            f64::from_bits(*z)
        ),
        Value::Rotation { x, y, z, s } => format!(
            "<{}, {}, {}, {}>",
            f64::from_bits(*x),
            f64::from_bits(*y),
            f64::from_bits(*z),
            f64::from_bits(*s)
        ),
        other => panic!("the recording does not write this blob value: {other:?}"),
    }
}

/// One CLR type name and text as the [`ParamValue`] the reader resolves them
/// to, the same allow-list resolution the Q279 comparison makes.
fn param_value_for(clr_type: &str, text: &str) -> ParamValue {
    match clr_type {
        "System.Int32" => ParamValue::Integer(parse_i32(text, "an Int32 text")),
        "System.Int64" => ParamValue::Long(text.parse().expect("an Int64 text that is not one")),
        "System.Double" => ParamValue::Float(text.parse().expect("a Double text that is not one")),
        "System.Single" => ParamValue::Single(text.parse().expect("a Single text that is not one")),
        "System.Boolean" => ParamValue::Bool(text == "True"),
        "System.String" => ParamValue::Text(text.to_owned()),
        "OpenMetaverse.UUID" => ParamValue::Uuid(parse_uuid(text, "a UUID text")),
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger" => {
            ParamValue::Integer(parse_i32(text, "an LSLInteger text"))
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLFloat" => {
            ParamValue::Float(text.parse().expect("an LSLFloat text that is not one"))
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLString" => {
            ParamValue::Text(text.to_owned())
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Vector3" => ParamValue::Vector(vec3(text)),
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Quaternion" => {
            ParamValue::Rotation(quat(text))
        }
        other => panic!("the recording wrote a {other} the comparison does not map"),
    }
}

/// The written document's wrapper against the section's lines: the ids and
/// hash, the flags, the guarded scrpTime, the permissions, the top-level
/// detect records against the `detectrec` lines within the six-decimal
/// rendering, the queue against the `qevent`, `qparam` and `qdetect` lines,
/// the plugins against the `pluginentry` lines, and the two elements the
/// capture carries but the recording has no line for.
fn compare_document(section: &Section, capture: &str, document: &StateDocument) {
    assert_eq!(document.asset, section.value("asset"));
    assert_eq!(document.source_hash, section.value("source-hash"));
    assert_eq!(document.state_schema_version, "1");
    assert_eq!(
        document.migration_version,
        section.value("migration-version")
    );
    assert_eq!(document.api_fingerprint, "LS,LSL,MOD,OSSL");
    assert_eq!(document.running, section.value("running") == "true");
    assert_eq!(document.do_gbl_init, section.value("dogblinit") == "true");
    assert_eq!(
        document.scrp_time,
        Some(0.0),
        "the normalized scrpTime did not come back"
    );
    let delay = capture_text(capture, "mEvtDly");
    assert_eq!(
        document.min_event_delay,
        delay
            .as_deref()
            .map(|text| text.parse().expect("an mEvtDly that is not a number"))
    );
    assert_eq!(
        document.permissions,
        StatePermissions {
            granter: parse_uuid(section.value("perms-granter"), "the granter"),
            mask: parse_i32(section.value("perms-mask"), "the mask"),
        }
    );

    let detect_count: usize = section.value("detect").parse().expect("a detect count");
    assert_eq!(document.detect.len(), detect_count);
    assert_eq!(document.detect_skipped, 0);
    let lines = section.fields("detectrec");
    for (index, record) in document.detect.iter().enumerate() {
        let fields = lines
            .get(index)
            .unwrap_or_else(|| panic!("a detectrec line {index}"));
        assert_eq!(fields[0], "0");
        assert_eq!(fields[1], (index + 1).to_string());
        assert_eq!(record.key, parse_uuid(fields[2], "a detect key"));
        near3(record.offset_pos, fields[3], "pos");
        assert_eq!(record.link_num, parse_i32(fields[4], "linkNum"));
        assert_eq!(record.group, parse_uuid(fields[5], "group"));
        assert_eq!(record.name, fields[6]);
        assert_eq!(record.owner, parse_uuid(fields[7], "owner"));
        near3(record.position, fields[8], "position");
        near4(record.rotation, fields[9], "rotation");
        assert_eq!(record.kind, parse_i32(fields[10], "type"));
        near3(record.velocity, fields[11], "velocity");
    }

    let queue_count: usize = section.value("queue").parse().expect("a queue count");
    assert_eq!(document.queue.len(), queue_count);
    let events = section.fields("qevent");
    for (index, event) in document.queue.iter().enumerate() {
        let line = events
            .get(index)
            .unwrap_or_else(|| panic!("a qevent line {index}"));
        assert_eq!(line[0], (index + 1).to_string());
        assert_eq!(event.name, line[1]);
        let param_count: usize = line[2].parse().expect("a parameter count");
        assert_eq!(event.params.len(), param_count);
        assert_eq!(event.detect_skipped, 0);
        let qparams: Vec<Vec<&str>> = section
            .fields("qparam")
            .iter()
            .filter(|fields| fields[0] == line[0])
            .cloned()
            .collect();
        for (position, param) in event.params.iter().enumerate() {
            let fields = qparams
                .get(position)
                .unwrap_or_else(|| panic!("a qparam line {position}"));
            assert_eq!(fields[1], position.to_string());
            assert_eq!(
                param,
                &param_value_for(fields[2], fields[3]),
                "parameter {position}"
            );
        }
        let detect_count: usize = line[3].parse().expect("a detect count");
        assert_eq!(event.detect.len(), detect_count);
        let qdetects: Vec<Vec<&str>> = section
            .fields("qdetect")
            .iter()
            .filter(|fields| fields[0] == line[0])
            .cloned()
            .collect();
        for (position, record) in event.detect.iter().enumerate() {
            let fields = qdetects
                .get(position)
                .unwrap_or_else(|| panic!("a qdetect line {position}"));
            assert_eq!(fields[1], (position + 1).to_string());
            assert_eq!(record.key, parse_uuid(fields[2], "a detect key"));
            near3(record.offset_pos, fields[3], "pos");
            assert_eq!(record.link_num, parse_i32(fields[4], "linkNum"));
            assert_eq!(record.group, parse_uuid(fields[5], "group"));
            assert_eq!(record.name, fields[6]);
            assert_eq!(record.owner, parse_uuid(fields[7], "owner"));
            near3(record.position, fields[8], "position");
            near4(record.rotation, fields[9], "rotation");
            assert_eq!(record.kind, parse_i32(fields[10], "type"));
            near3(record.velocity, fields[11], "velocity");
        }
    }

    let plugin_count: usize = section.value("plugins").parse().expect("a plugin count");
    assert_eq!(document.plugins.len(), plugin_count);
    let entries = section.fields("pluginentry");
    for (index, plugin) in document.plugins.iter().enumerate() {
        let fields = entries
            .get(index)
            .unwrap_or_else(|| panic!("a pluginentry line {index}"));
        assert_eq!(fields[0], index.to_string());
        assert_eq!(
            plugin,
            &param_value_for(fields[1], fields[2]),
            "plugin entry {index}"
        );
    }

    assert_eq!(
        document.experience_key,
        Some(parse_uuid(
            &capture_text(capture, "ExperienceKey").expect("the capture carries no ExperienceKey"),
            "the experience key"
        ))
    );
    assert_eq!(
        document.local_heap_use,
        capture_text(capture, "LHeapUse")
            .map(|text| text.parse().expect("an LHeapUse that is not a number"))
    );
}

/// The writer's decoded blob against the section's lines: the migration
/// version, the flag, the two codes, the marker's absence or value, the
/// ehArgs value and its arguments, and all eleven arrays length for length
/// and kept entry for kept entry.
fn compare_handler(section: &Section, handler: &HandlerState) {
    assert_eq!(
        handler.migration_version,
        section
            .value("migration-version")
            .parse()
            .expect("a migration version"),
        "the blob's migration byte"
    );
    assert_eq!(handler.do_gbl_init, section.value("dogblinit") == "true");
    assert_eq!(
        handler.state_code,
        parse_i32(section.value("statecode"), "the state code")
    );
    assert_eq!(
        handler.event_code,
        parse_i32(section.value("eventcode"), "the event code")
    );
    let new_state = parse_i32(section.value("new-state-code"), "the new state code");
    assert_eq!(
        handler.new_state_code,
        if new_state >= 0 {
            Some(new_state)
        } else {
            None
        },
        "the marker's code"
    );

    let head = section.value("eh-args");
    if head == "null" {
        assert!(
            matches!(handler.eh_args(), Value::Null),
            "the blob's ehArgs is not null: {:?}",
            handler.eh_args()
        );
    } else {
        let count: usize = head.parse().expect("an eh-args count");
        let items = match handler.eh_args() {
            Value::Array { items, .. } => items,
            other => panic!("the blob's ehArgs is not an array: {other:?}"),
        };
        assert_eq!(items.len(), count);
        for (index, line) in section.fields("eh-arg").iter().enumerate() {
            assert_eq!(line[0], index.to_string());
            let value = items
                .get(index)
                .unwrap_or_else(|| panic!("an eh-arg line past the blob"));
            assert_eq!(value_text(&value), line[2], "eh-arg {index}");
        }
    }

    for &(array, slot, _code) in SLOTS.iter() {
        let nulls = section
            .fields("arraynull")
            .iter()
            .any(|fields| fields[0] == slot);
        if nulls {
            assert!(
                handler.arrays().get(array, 0).is_none(),
                "{slot} reads back non-empty from a null slot"
            );
            continue;
        }
        let lengths: Vec<Vec<&str>> = section
            .fields("arraylen")
            .iter()
            .filter(|fields| fields[0] == slot)
            .cloned()
            .collect();
        assert_eq!(
            lengths.len(),
            1,
            "{slot} carries {} length lines",
            lengths.len()
        );
        let len: usize = lengths[0][1]
            .parse()
            .expect("an arraylen that is not a number");
        if len > 0 {
            assert!(
                handler.arrays().get(array, len - 1).is_some(),
                "{slot} reads back short of its recorded length"
            );
        }
        assert!(
            handler.arrays().get(array, len).is_none(),
            "{slot} reads back past its recorded length"
        );
        let mut kept: Vec<Vec<&str>> = section
            .fields("kept")
            .iter()
            .filter(|fields| fields[0] == slot)
            .cloned()
            .collect();
        kept.sort_by_key(|fields| {
            fields[1]
                .parse::<usize>()
                .expect("a kept index that is not a number")
        });
        for fields in kept {
            let index: usize = fields[1].parse().expect("a kept index");
            let value = handler
                .arrays()
                .get(array, index)
                .unwrap_or_else(|| panic!("a kept {slot} entry past the decoded array"));
            assert_eq!(value_text(&value), fields[2], "kept {slot} {index}");
        }
    }
}

// ── The two comparisons ──────────────────────────────────────────────────────

/// Every input the writer takes, read off one section of the recording.
struct Rebuilt<'a> {
    capture: String,
    item: Uuid,
    asset: Uuid,
    source_hash: &'a str,
    sizes: [i32; 11],
    globals: Vec<Global>,
    arrays: Vec<Option<Rc<ArrayData>>>,
    eh_args: Option<Rc<ArrayData>>,
    running: bool,
    do_gbl_init: bool,
    state_code: i32,
    event_code: i32,
    new_state_code: i32,
    script_time: f64,
    min_event_delay: f64,
    permissions: StatePermissions,
    detect: Option<Vec<DetectParam>>,
    names: Vec<&'a str>,
    params: Vec<Vec<StateValue>>,
    detects: Vec<Vec<DetectParam>>,
    plugins: Vec<StateValue>,
    experience_key: Uuid,
    local_heap_use: i32,
}

/// The section rebuilt into an [`XmlState`], every input off the recording's
/// own lines and the capture's own attributes. The sizes come from the
/// capture's `GlobalsSignature` — the attribute the writer must reproduce —
/// and are cross-checked against the `arraylen` lines, the two readings of
/// the instance's arrays agreeing in this recording.
fn rebuild<'a>(section: &'a Section) -> Rebuilt<'a> {
    let capture = section.value("capture").to_owned();
    assert_eq!(section.value("scrp-time"), "normalized");
    let (sizes, globals) = parse_signature(&capture_attr(&capture, "GlobalsSignature"));
    // The array lengths the run read off the instance agree with the sizes
    // the signature prints.
    for &(array, slot, _code) in SLOTS.iter() {
        let lengths: Vec<Vec<&str>> = section
            .fields("arraylen")
            .iter()
            .filter(|fields| fields[0] == slot)
            .cloned()
            .collect();
        if lengths.is_empty() {
            assert!(
                section.fields("arraynull").iter().any(|f| f[0] == slot),
                "{slot} carries neither an arraynull nor an arraylen line"
            );
            continue;
        }
        let len: i32 = lengths[0][1]
            .parse()
            .expect("an arraylen that is not a number");
        assert_eq!(
            sizes[array.index()],
            len,
            "the signature's {slot} size and the run's array length disagree"
        );
    }
    let granter = parse_uuid(section.value("perms-granter"), "the granter");
    let mask = parse_i32(section.value("perms-mask"), "the mask");
    let detect = build_top_detect(section);
    let (names, params, detects) = build_queue(section);
    let plugins = build_plugins(section);
    let min_event_delay = capture_text(&capture, "mEvtDly")
        .map(|text| text.parse().expect("an mEvtDly that is not a number"))
        .unwrap_or(0.0);
    let experience_key = parse_uuid(
        &capture_text(&capture, "ExperienceKey").expect("the capture carries no ExperienceKey"),
        "the experience key",
    );
    let local_heap_use = capture_text(&capture, "LHeapUse")
        .map(|text| text.parse().expect("an LHeapUse that is not a number"))
        .unwrap_or(0);
    Rebuilt {
        capture,
        item: parse_uuid(section.value("item"), "the item"),
        asset: parse_uuid(section.value("asset"), "the asset"),
        source_hash: section.value("source-hash"),
        sizes,
        globals,
        arrays: build_arrays(section),
        eh_args: build_eh_args(section),
        running: section.value("running") == "true",
        do_gbl_init: section.value("dogblinit") == "true",
        state_code: parse_i32(section.value("statecode"), "the state code"),
        event_code: parse_i32(section.value("eventcode"), "the event code"),
        new_state_code: parse_i32(section.value("new-state-code"), "the new state code"),
        script_time: 0.0,
        min_event_delay,
        permissions: StatePermissions { granter, mask },
        detect,
        names,
        params,
        detects,
        plugins,
        experience_key,
        local_heap_use,
    }
}

impl Rebuilt<'_> {
    /// The queue as [`WriteEvent`]s over the owned parameters and detect
    /// records, the names the section's own lines carry.
    fn queue(&self) -> Vec<WriteEvent<'_>> {
        self.names
            .iter()
            .zip(self.params.iter())
            .zip(self.detects.iter())
            .map(|((name, params), detect)| WriteEvent {
                name,
                params: params.as_slice(),
                detect: detect.as_slice(),
            })
            .collect()
    }

    /// The writer's inputs. The queue is passed in because the events borrow
    /// the parameters and detect records this struct owns, and a struct
    /// cannot hold a queue that borrows itself.
    fn state<'a>(&'a self, queue: &'a [WriteEvent<'a>]) -> XmlState<'a> {
        let array_refs: [Option<&Rc<ArrayData>>; 11] =
            std::array::from_fn(|index| self.arrays[index].as_ref());
        XmlState {
            item: self.item,
            asset: self.asset,
            source_hash: self.source_hash,
            globals_sizes: self.sizes,
            globals: &self.globals,
            globals_arrays: array_refs,
            eh_args: self.eh_args.as_ref(),
            running: self.running,
            do_gbl_init: self.do_gbl_init,
            state_code: self.state_code,
            event_code: self.event_code,
            new_state_code: self.new_state_code,
            script_time: self.script_time,
            min_event_delay: self.min_event_delay,
            permissions: self.permissions,
            detect: self.detect.as_deref(),
            queue,
            plugins: &self.plugins,
            experience_key: self.experience_key,
            local_heap_use: self.local_heap_use,
        }
    }

    /// The written document against the capture: byte for byte, or the first
    /// differing offset and a window around it.
    fn assert_same_document(&self, written: &str) {
        if written == self.capture {
            return;
        }
        let first = written
            .chars()
            .zip(self.capture.chars())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| written.chars().count().min(self.capture.chars().count()));
        let byte: usize = written
            .char_indices()
            .nth(first)
            .map(|(index, _)| index)
            .unwrap_or(written.len());
        let window = 60;
        panic!(
            "the written document differs at character {first} (byte {byte}):\n\
             written: …{}\n\
             captured: …{}",
            &written[byte.saturating_sub(window)..(byte + window).min(written.len())],
            &self.capture[byte.saturating_sub(window)..(byte + window).min(self.capture.len())]
        );
    }
}

// ── The tests ────────────────────────────────────────────────────────────────

/// The recording is the set's own, and it is the two sections of the row.
#[test]
fn the_recording_is_intact() {
    let (pin, _script, _frames_script, sections) = recording();
    assert_eq!(
        sha256(RECORDING),
        DIGEST.trim(),
        "the digest does not cover the recording"
    );
    assert_eq!(pin, PIN, "the recording does not name the pin");
    assert_eq!(
        sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["queued", "frames"],
        "the recording's sections are not the row's two"
    );
}

/// The queued capture — the frameless one: the two touches with their
/// parameters and detect records, the listener's plugin block, the four
/// globals and the null ehArgs a completed handler leaves — rebuilt from the
/// recording's lines and written back is the capture, byte for byte, and its
/// document line hashes it.
#[test]
fn the_queued_capture_is_reproduced_byte_for_byte() {
    let (_pin, _script, _frames_script, sections) = recording();
    let queued = sections
        .iter()
        .find(|section| section.name == "queued")
        .expect("the recording has no queued section");
    let rebuilt = rebuild(queued);
    assert_eq!(queued.value("eh-args"), "null");
    assert_eq!(queued.value("stackframes"), "0");
    assert_eq!(queued.value("detect"), "0");
    let queue = rebuilt.queue();
    let written = write_xml_state(&rebuilt.state(&queue)).expect("the write refused");
    rebuilt.assert_same_document(&written);
    assert_eq!(
        sha256(&written),
        queued.value("document"),
        "the document line"
    );

    // The read path: the written document loads, and every line of the
    // recording comes back out of it.
    let loaded = load_snapshot(rebuilt.item, written.as_bytes())
        .unwrap_or_else(|failure| panic!("the written document does not load: {failure:?}"));
    compare_document(queued, &rebuilt.capture, &loaded.document);
    compare_handler(queued, &loaded.handler);
}

/// The frames capture — the one written mid-handler: the ehArgs the grab
/// path's own array, the spinning touch's one top-level detect record, the
/// flag and the event code, and the stack frame the writer refuses to carry.
/// Everything but the `<Snapshot>` text is the capture's; the blob is the
/// capture's frameless prefix, the capture continues with the recorded
/// frame's name and call number, and both streams end with the empty closing
/// string.
#[test]
fn the_frames_capture_is_reproduced_except_its_frames() {
    let (_pin, _script, _frames_script, sections) = recording();
    let frames = sections
        .iter()
        .find(|section| section.name == "frames")
        .expect("the recording has no frames section");
    let rebuilt = rebuild(frames);
    // The capture really carried the frame the writer leaves out.
    let stackframes: usize = frames
        .value("stackframes")
        .parse()
        .expect("a stackframes count that is not a number");
    assert!(stackframes >= 1, "the capture carried no frame");
    let frame_lines = frames.fields("frame");
    assert_eq!(
        frame_lines.len(),
        stackframes,
        "the frame lines are not one per frame"
    );
    assert_eq!(frames.value("eh-args"), "1");
    assert_eq!(frames.value("dogblinit"), "true");
    assert_eq!(frames.value("queue"), "0");
    assert_eq!(frames.value("plugins"), "0");

    let queue = rebuilt.queue();
    let written = write_xml_state(&rebuilt.state(&queue)).expect("the write refused");

    // Everything except the <Snapshot> text is the capture's.
    let (written_head, written_rest) = written
        .split_once("<Snapshot>")
        .expect("the written document has no Snapshot element");
    let (written_blob, written_tail) = written_rest
        .split_once("</Snapshot>")
        .expect("the written Snapshot is not closed");
    let (capture_head, capture_rest) = rebuilt
        .capture
        .split_once("<Snapshot>")
        .expect("the capture has no Snapshot element");
    let (capture_blob, capture_tail) = capture_rest
        .split_once("</Snapshot>")
        .expect("the capture's Snapshot is not closed");
    assert_eq!(
        written_head, capture_head,
        "the written head is not the capture's"
    );
    assert_eq!(
        written_tail, capture_tail,
        "the written tail is not the capture's"
    );

    // The blobs: the writer's frameless stream is the capture's up to its
    // closing string, and the capture continues with the recorded frames.
    let written_bytes = STANDARD
        .decode(written_blob)
        .expect("the written blob is not base64");
    let capture_bytes = STANDARD
        .decode(capture_blob)
        .expect("the capture's blob is not base64");
    let shared = written_bytes.len() - 1;
    assert!(
        capture_bytes.len() > written_bytes.len(),
        "the capture's blob is not longer than the frameless stream"
    );
    assert_eq!(
        written_bytes[shared], 0,
        "the frameless stream does not end with the closing string"
    );
    assert!(
        capture_bytes.starts_with(&written_bytes[..shared]),
        "the capture's blob does not start with the writer's frameless stream"
    );
    let mut offset = shared;
    for (index, line) in frame_lines.iter().enumerate() {
        assert_eq!(line.len(), 3, "a frame line carries 3 fields");
        assert_eq!(
            line[0],
            index.to_string(),
            "the frame lines are not numbered in order"
        );
        assert!(
            line[1].len() < 128,
            "a funcName the stream would 7-bit-encode"
        );
        let mut expected = vec![line[1].len() as u8];
        expected.extend_from_slice(line[1].as_bytes());
        expected.extend_from_slice(&parse_i32(line[2], "a callNo").to_le_bytes());
        let end = offset + expected.len();
        assert!(
            end < capture_bytes.len(),
            "the capture's blob ends before the frame at {offset}"
        );
        assert_eq!(
            capture_bytes[offset..end],
            expected[..],
            "the capture's frame at {offset} is not the recorded funcName and callNo"
        );
        offset = end;
    }
    // What follows the last recorded field is the frame's saved-object
    // array — an `object[]` SYSARRAY, as the capture's blob shows — and the
    // closing string ends the capture's stream too.
    assert!(
        capture_bytes[offset..].starts_with(&[0x09, 0x02, b'o', b'b']),
        "the capture's frame does not continue with the saved-object array"
    );
    assert_eq!(
        capture_bytes[capture_bytes.len() - 1],
        0,
        "the capture's blob does not end with the closing string"
    );

    // The writer's own blob reads back: every field of the recording's lines
    // comes out of it, and the written document loads through the read path.
    let handler = decode_snapshot(&written_bytes)
        .unwrap_or_else(|failure| panic!("the written blob does not decode: {failure:?}"));
    compare_handler(frames, &handler);
    let loaded = load_snapshot(rebuilt.item, written.as_bytes())
        .unwrap_or_else(|failure| panic!("the written document does not load: {failure:?}"));
    compare_document(frames, &rebuilt.capture, &loaded.document);
    compare_handler(frames, &loaded.handler);
}

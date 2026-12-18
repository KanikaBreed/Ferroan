// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The wire layer against the capture: the envelope steps of
//! `fixtures/profiles/service.json`, the member forms of
//! `fixtures/profiles/members.json` and the scalar forms of
//! `fixtures/profiles/scalars.json`, recorded by the pinned connector,
//! `OSD.SerializeMembers` on a real `BaseHttpServer`, and the pinned runtime's
//! own answer for a Real and for a UUID text. The expectations are the recorded
//! output of `tools/profiles-oracle` at OpenSim-NGC/OpenSim-Tranquillity
//! 7dbaf74dd6d4c520d31875b7e37a31fade29323a, not a reading of the source.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use ferroan_diag::{PROFILES_RPC_BYTES, PROFILES_RPC_DEPTH};
use uuid::Uuid;

use super::rpc::{MAX_RPC_BODY_BYTES, MAX_RPC_DEPTH};
use super::{
    JsonError, JsonRpcRegistry, JsonRpcResponse, Osd, OsdMembers, deserialize_json,
    deserialize_members, handle_post_root, serialize_json_string,
};
use crate::profiles::{
    UserAppData, UserClassifiedAdd, UserPreferences, UserProfileNotes, UserProfilePick,
    UserProfileProperties,
};

fn local() -> IpAddr {
    IpAddr::from(Ipv4Addr::LOCALHOST)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes a recorded `*_hex` field holds, so a test drives the body the pin
/// read rather than one it re-encodes and hopes agrees.
fn unhex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the recorded hex is whole pairs of digits"
    );
    (0..text.len() / 2)
        .map(|index| {
            let pair = text
                .get(index * 2..index * 2 + 2)
                .expect("a whole pair of digits");
            u8::from_str_radix(pair, 16)
                .unwrap_or_else(|error| panic!("the recorded hex holds digits: {pair}: {error}"))
        })
        .collect()
}

/// The five byte order marks `decode` switches on, the two UTF-32 ones first
/// because `FF FE 00 00` is both a UTF-32LE mark and the start of a UTF-16LE
/// one, and the order is what decides between them.
const BYTE_ORDER_MARKS: [&[u8]; 5] = [
    &[0x00, 0x00, 0xFE, 0xFF],
    &[0xFF, 0xFE, 0x00, 0x00],
    &[0xFE, 0xFF],
    &[0xFF, 0xFE],
    &[0xEF, 0xBB, 0xBF],
];

/// `fixtures/profiles/scalars.json`, compiled in so a fixture that is missing or
/// moved fails the build rather than skipping the comparison.
fn scalars() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../../../fixtures/profiles/scalars.json"
    ))
    .expect("scalars.json parses")
}

/// `fixtures/profiles/members.json`, compiled in so a fixture that is missing or
/// moved fails the build rather than skipping the comparison.
fn members() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../../../fixtures/profiles/members.json"
    ))
    .expect("members.json parses")
}

/// One answer the pin gave, which is `{ok, value}` or the `{ok, error,
/// message}` a throw became; a throw is a failure here, not an expectation.
fn recorded(row: &serde_json::Value, key: &str, context: &str) -> String {
    let answer = &row[key];
    assert!(
        answer["ok"].as_bool().unwrap_or(false),
        "{context}{key} threw: {answer}"
    );
    answer["value"]
        .as_str()
        .unwrap_or_else(|| panic!("{context}{key}"))
        .to_owned()
}

/// The input one recorded row carries. A Real arrives by its bits, because `NaN`
/// and the two infinities have no JSON number that round trips to them, and a
/// UUID-typed member by the `input` column beside the text, because a UUID's JSON
/// is a string and reading that text back gives a string rather than the UUID the
/// pin was handed. Every other form is the JSON text the pin's own writer gave
/// it, which `coerce` records as `text` and `osd_as_string` as `json`.
fn recorded_input(row: &serde_json::Value, context: &str) -> Osd {
    if let Some(bits) = row["bits"].as_str() {
        let value = u64::from_str_radix(bits, 16)
            .unwrap_or_else(|error| panic!("{context}the recorded bits are hex: {error}"));
        return Osd::Real(f64::from_bits(value));
    }
    if row["input"].as_str() == Some("UUID") {
        let written = row["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{context}the row carries no text: {row}"));
        // The record's `text` column is the value's JSON, and a UUID's JSON is a
        // quoted string — which is what a request body carries one in — so it is
        // unwrapped before it is parsed. Reading it as the body would give a
        // string, and the pin was handed a UUID.
        let inner: String = serde_json::from_str(written)
            .unwrap_or_else(|error| panic!("{context}the recorded UUID is a JSON string: {error}"));
        let value = Uuid::parse_str(&inner)
            .unwrap_or_else(|error| panic!("{context}the recorded UUID text parses: {error}"));
        return Osd::Uuid(value);
    }
    let text = row["text"]
        .as_str()
        .or_else(|| row["json"].as_str())
        // `osd_as_string` wraps every answer in the oracle's `Guard`, so its
        // `json` column is `{ok, value}` and not the text itself.
        .or_else(|| row["json"]["value"].as_str())
        .unwrap_or_else(|| panic!("{context}the row carries no text: {row}"));
    osd_of_text(text, context)
}

/// The value the recorded JSON text carries. It is read as a member of an
/// object, because a bare scalar is not a document this reader accepts — the
/// capture records a top-level array as a 500 too — and a request body does not
/// carry one either.
fn osd_of_text(text: &str, context: &str) -> Osd {
    let body = format!("{{\"v\":{text}}}");
    let parsed = deserialize_json(body.as_bytes(), MAX_RPC_DEPTH)
        .unwrap_or_else(|error| panic!("{context}{body} parses: {error:?}"));
    parsed.get("v").clone()
}

/// One `coerce` row read end to end: the map the recorded form goes into, the
/// class that carries the field, and the field afterwards. The record's own
/// field name is asserted, so a cell cannot be read by a kind that does not
/// carry it.
fn coerced(kind: &str, field: &str, osd: &Osd) -> String {
    let (recorded_field, value) = match kind {
        "uuid" => {
            let mut map = Osd::map();
            map.insert("ClassifiedId", osd.clone());
            (
                "ClassifiedId",
                deserialize_members::<UserClassifiedAdd>(&map)
                    .classified_id
                    .to_string(),
            )
        }
        "int" => {
            let mut map = Osd::map();
            map.insert("CreationDate", osd.clone());
            (
                "CreationDate",
                deserialize_members::<UserClassifiedAdd>(&map)
                    .creation_date
                    .to_string(),
            )
        }
        "byte" => {
            let mut map = Osd::map();
            map.insert("Flags", osd.clone());
            (
                "Flags",
                deserialize_members::<UserClassifiedAdd>(&map)
                    .flags
                    .to_string(),
            )
        }
        "bool" => {
            let mut map = Osd::map();
            map.insert("TopPick", osd.clone());
            let read = deserialize_members::<UserProfilePick>(&map).top_pick;
            // The record spells a boolean the way C#'s `Convert.ToString` does,
            // `True` and `False`, so the read is rendered that way and not in
            // Rust's lowercase.
            (
                "TopPick",
                if read {
                    "True".to_owned()
                } else {
                    "False".to_owned()
                },
            )
        }
        "string" => {
            let mut map = Osd::map();
            map.insert("Name", osd.clone());
            ("Name", deserialize_members::<UserClassifiedAdd>(&map).name)
        }
        "string, null default" => {
            let mut map = Osd::map();
            map.insert("Notes", osd.clone());
            (
                "Notes",
                deserialize_members::<UserProfileNotes>(&map)
                    .notes
                    .unwrap_or_else(|| "<null>".to_owned()),
            )
        }
        other => panic!("unrecorded kind {other}"),
    };
    assert_eq!(
        field, recorded_field,
        "the record's field for a {kind} cell"
    );
    value
}

/// The class the record names, as the member map a fresh instance of it gives.
fn fresh_members(label: &str) -> Osd {
    match label {
        "UserClassifiedAdd" => UserClassifiedAdd::fresh().to_osd(),
        "UserProfilePick" => UserProfilePick::fresh().to_osd(),
        "UserProfileNotes" => UserProfileNotes::fresh().to_osd(),
        "UserProfileProperties" => UserProfileProperties::fresh().to_osd(),
        "UserPreferences" => UserPreferences::fresh().to_osd(),
        "UserAppData" => UserAppData::fresh().to_osd(),
        other => panic!("unrecorded class {other}"),
    }
}

/// The class the record names, with `map` read into a fresh instance of it and
/// written back the way `SerializeMembers` and `SerializeJsonString` do.
fn read_class(label: &str, map: &Osd) -> String {
    match label {
        "UserClassifiedAdd" => {
            serialize_json_string(&deserialize_members::<UserClassifiedAdd>(map).to_osd())
        }
        "UserProfilePick" => {
            serialize_json_string(&deserialize_members::<UserProfilePick>(map).to_osd())
        }
        "UserProfileNotes" => {
            serialize_json_string(&deserialize_members::<UserProfileNotes>(map).to_osd())
        }
        "UserProfileProperties" => {
            serialize_json_string(&deserialize_members::<UserProfileProperties>(map).to_osd())
        }
        "UserPreferences" => {
            serialize_json_string(&deserialize_members::<UserPreferences>(map).to_osd())
        }
        "UserAppData" => serialize_json_string(&deserialize_members::<UserAppData>(map).to_osd()),
        other => panic!("unrecorded class {other}"),
    }
}

fn refuse_count(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The envelope steps the wire layer answers without a method handler: the
/// version, the unknown, blank and missing method, the malformed body, the two
/// the pin answers 500 with no body, and the two content types it refuses. The
/// steps that reach a handler (`avatarpicksrequest` and the rest) are P1.11e.
const ENVELOPE_STEPS: &[&str] = &[
    "version is a number",
    "unknown method",
    "blank method",
    "no method key",
    "malformed json",
    "top level array",
    "number past long",
    "charset suffix refused",
    "json type refused",
];

#[tokio::test]
async fn the_envelope_cases_match_the_capture() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/profiles/service.json"
    ))
    .expect("service.json parses");
    let steps = fixture["steps"].as_array().expect("steps is an array");
    // The registry here is empty, as the wire layer's own is: the eighteen names
    // are registered by P1.11e's connector, and `profiles_service.rs` replays
    // every method the capture reaches one with. Out of scope here; the steps
    // below are the ones the envelope alone answers.
    let registry = JsonRpcRegistry::new();
    let mut checked = 0;
    for step in steps {
        let label = step["label"].as_str().expect("label");
        if !ENVELOPE_STEPS.contains(&label) {
            continue;
        }
        checked += 1;
        let body = step["body"].as_str().expect("body").as_bytes();
        let request_type = step["requestType"].as_str().expect("requestType");
        let shard = step["shard"].as_bool().expect("shard");
        let reply = handle_post_root(request_type, body, local(), shard, &registry).await;
        let context = format!("{label}: ");
        assert_eq!(
            reply.status,
            step["status"].as_u64().expect("status") as u16,
            "{context}status"
        );
        assert_eq!(
            reply.content_type,
            step["contentType"].as_str().expect("contentType"),
            "{context}content type"
        );
        assert_eq!(
            hex(&reply.body),
            step["reply"].as_str().expect("reply"),
            "{context}reply"
        );
    }
    assert_eq!(
        checked,
        ENVELOPE_STEPS.len(),
        "every named envelope step is in the capture"
    );
}

/// The capture's own record: each step the wire layer answers is one the pin
/// answered, and the two 500s carry no body while every 200 carries the
/// `text/html; charset=UTF-8` default the pin leaves.
#[test]
fn the_capture_records_what_the_wire_layer_answers() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/profiles/service.json"
    ))
    .expect("service.json parses");
    let steps = fixture["steps"].as_array().expect("steps is an array");
    for label in ENVELOPE_STEPS {
        let step = steps
            .iter()
            .find(|step| step["label"].as_str() == Some(label))
            .unwrap_or_else(|| panic!("{label} is in the capture"));
        let status = step["status"].as_u64().expect("status");
        if *label == "top level array" || *label == "number past long" {
            assert_eq!(status, 500, "{label} is the 500 the cast throws");
            assert_eq!(step["reply"].as_str(), Some(""), "{label} has no body");
        } else if *label == "charset suffix refused" || *label == "json type refused" {
            assert_eq!(status, 404, "{label} is the 404 the content type refuses");
            assert_eq!(step["reply"].as_str(), Some(""), "{label} has no body");
        } else {
            assert_eq!(status, 200, "{label} is answered 200");
        }
    }
}

fn round_trip(base: &str, serialized: &str) -> String {
    let osd = deserialize_json(serialized.as_bytes(), 256).expect("the recorded map parses");
    match base {
        "UserClassifiedAdd" => {
            serialize_json_string(&deserialize_members::<UserClassifiedAdd>(&osd).to_osd())
        }
        "UserProfilePick" => {
            serialize_json_string(&deserialize_members::<UserProfilePick>(&osd).to_osd())
        }
        "UserProfileNotes" => {
            serialize_json_string(&deserialize_members::<UserProfileNotes>(&osd).to_osd())
        }
        "UserProfileProperties" => {
            serialize_json_string(&deserialize_members::<UserProfileProperties>(&osd).to_osd())
        }
        "UserPreferences" => {
            serialize_json_string(&deserialize_members::<UserPreferences>(&osd).to_osd())
        }
        "UserAppData" => serialize_json_string(&deserialize_members::<UserAppData>(&osd).to_osd()),
        other => panic!("members.json names an unknown class {other}"),
    }
}

#[test]
fn the_member_forms_round_trip_through_the_capture() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/profiles/members.json"
    ))
    .expect("members.json parses");
    let members = fixture["members"].as_array().expect("members is an array");
    let mut checked = 0;
    for member in members {
        let label = member["label"].as_str().expect("label");
        let serialized = member["serialized"].as_str().expect("serialized");
        let base = label.split(" defaults").next().unwrap_or(label);
        // The oracle's own round trip first: its recorded map re-serializes to
        // itself, so a difference below is Ferroan's, not the capture's.
        assert_eq!(
            member["round_trip"].as_str(),
            Some(serialized),
            "{label}: the capture round trips"
        );
        assert_eq!(
            member["same"].as_bool(),
            Some(true),
            "{label}: the capture agrees"
        );
        assert_eq!(
            round_trip(base, serialized),
            serialized,
            "{label}: the member forms round trip"
        );
        checked += 1;
    }
    assert_eq!(
        checked,
        members.len(),
        "every recorded member case round trips"
    );
    assert!(
        members.len() >= 12,
        "members.json carries the six classes at their set values and their defaults"
    );
}

/// The two texts a Real goes out as, both recorded at the pin: `OSD.AsString`,
/// which is what the reply's `id` carries when the request sent a number, and
/// `OSDParser.SerializeJsonString`, which is what the writer emits. They are
/// not one text — the exponent letter's case and the infinity words differ —
/// and the record covers both ends of the exponent window, a negative zero,
/// the subnormal, the two extremes, NaN and both infinities.
///
/// One value diverges and the test says so rather than passing over it: an
/// exact tie between two 16-digit texts, which .NET rounds half to even and
/// [`ferroan_llsd`]'s shortest form does not. That divergence is recorded in
/// `crates/ferroan-llsd/README.md` and left to its own item; this asserts the
/// pin's text and ours both, so it cannot widen silently or be read as a match.
#[test]
fn the_real_forms_match_the_pinned_runtime() {
    let fixture = scalars();
    let reals = fixture["reals"].as_array().expect("reals is an array");
    let mut checked = 0;
    let mut diverged = 0;
    for row in reals {
        let label = row["label"].as_str().expect("label");
        let context = format!("{label}: ");
        let bits =
            u64::from_str_radix(row["bits"].as_str().expect("bits"), 16).expect("bits are hex");
        let value = f64::from_bits(bits);
        let pin_as_string = recorded(row, "as_string", &context);
        let pin_json = recorded(row, "json", &context);
        let ours_as_string = Osd::Real(value).as_string();
        let ours_json = serialize_json_string(&Osd::Real(value));
        if ours_as_string == pin_as_string && ours_json == pin_json {
            checked += 1;
            continue;
        }
        assert_eq!(
            pin_as_string, PIN_TIE_TEXT,
            "{context}an unrecorded divergence: the pin answered {pin_as_string}"
        );
        assert_eq!(
            pin_json, PIN_TIE_TEXT,
            "{context}the writer's text for the tie"
        );
        assert_eq!(
            ours_as_string, OUR_TIE_TEXT,
            "{context}the tie this crate inherits, recorded not fixed"
        );
        assert_eq!(
            ours_json, OUR_TIE_TEXT,
            "{context}the writer's text for the tie"
        );
        diverged += 1;
    }
    assert_eq!(
        diverged, 1,
        "the one recorded divergence is the one exact tie"
    );
    assert_eq!(
        checked + diverged,
        reals.len(),
        "every recorded real is compared"
    );
    assert!(
        reals.len() >= 26,
        "scalars.json carries the exponent window's edges, the subnormal, the \
         extremes, NaN and both infinities"
    );
}

/// A request body carries a UUID field as a JSON string, and the pin reads that
/// text through `UUID.TryParse`, leaving `UUID.Zero` where it is not a UUID.
/// Rust's `Uuid::parse_str` is not that grammar: it takes the braced and
/// `urn:uuid:` texts the pin refuses and refuses the space-padded ones the pin
/// accepts, so each of those spellings is in the record, along with the
/// 36-character bodies whose hyphens are not at indexes 8, 13, 18 and 23 and
/// the tab, newline and NUL forms at either end.
#[test]
fn the_uuid_texts_match_what_deserialize_members_answers() {
    let fixture = scalars();
    let rows = fixture["uuid_text"]
        .as_array()
        .expect("uuid_text is an array");
    let zero = "00000000-0000-0000-0000-000000000000";
    let mut checked = 0;
    for row in rows {
        let input = row["input"].as_str().expect("input");
        let context = format!("{input:?}: ");
        let expected = recorded(row, "field", &context);

        // The rule the wire layer relies on: the field is what `UUID.TryParse`
        // answers, and the zero UUID where it refuses.
        let try_parse = &row["try_parse"];
        if try_parse["ok"].as_bool().unwrap_or(false) {
            assert_eq!(
                try_parse["value"].as_str(),
                Some(expected.as_str()),
                "{context}the field is TryParse's answer"
            );
        } else {
            assert_eq!(
                expected, zero,
                "{context}a refused text leaves the zero UUID"
            );
        }

        // And the path the wire layer actually runs: the string on the request
        // map, read into a fresh instance by `DeserializeMembers`.
        let mut map = Osd::map();
        map.insert("ClassifiedId", Osd::String(input.to_owned()));
        let classified = deserialize_members::<UserClassifiedAdd>(&map);
        assert_eq!(
            classified.classified_id.to_string(),
            expected,
            "{context}ClassifiedId"
        );
        checked += 1;
    }
    assert_eq!(checked, rows.len(), "every recorded text is read");
    assert!(
        rows.len() >= 15,
        "scalars.json carries the braced, urn, simple, padded, tab, newline and \
         NUL spellings"
    );
}

/// The `id` is copied out before the version is tested
/// (`BaseHttpServer.cs` 1448), so a number the request sends as its `id`
/// reaches the reply through `OSD.AsString`. This drives the real `POST /`
/// function over the bodies `scalars.json`'s `json_id` array records and
/// compares the reply with what the pin's own reader answered for each, which
/// is what keeps the unit test above from being the whole of the evidence.
///
/// The array also decides the status of a body the reader refuses. The pin
/// calls `OSDParser.DeserializeJson` inside a `try` that catches only
/// `LitJson.JsonException` (1431-1439), so a recorded `json_exception` of false
/// means the throw escapes to the 500 with no body — which is the shape
/// `service.json`'s "number past long" step carries, and the reason that step's
/// own literal is in the array: it is the cell that says the mapping is the
/// capture's and not a reading of it.
#[tokio::test]
async fn a_real_id_reaches_the_reply_as_the_pin_writes_it() {
    let fixture = scalars();
    let reals = fixture["reals"].as_array().expect("reals is an array");
    let rows = fixture["json_id"].as_array().expect("json_id is an array");
    let registry = JsonRpcRegistry::new();
    let mut checked = 0;
    let mut refused = 0;
    let mut dropped = 0;
    for row in rows {
        let literal = row["literal"].as_str().expect("literal");
        let text = row["body"].as_str().expect("body");
        let context = format!("{literal}: ");
        let reply = handle_post_root(
            "application/json-rpc",
            text.as_bytes(),
            local(),
            false,
            &registry,
        )
        .await;
        if !row["ok"].as_bool().expect("ok") {
            let json = row["json_exception"].as_bool().expect("json_exception");
            let error = row["error"].as_str().expect("error");
            if json {
                assert_eq!(reply.status, 200, "{context}a JSON exception is caught");
                let sent = String::from_utf8_lossy(&reply.body);
                assert!(
                    sent.contains("\"code\":-32604"),
                    "{context}the caught throw is the internal error: {sent}"
                );
            } else {
                assert_eq!(
                    reply.status, 500,
                    "{context}{error} escapes the catch clause"
                );
                assert!(
                    reply.body.is_empty(),
                    "{context}an escaping throw has no body"
                );
            }
            refused += 1;
            checked += 1;
            continue;
        }

        let expected = row["as_string"].as_str().expect("as_string");
        let id_json = recorded(row, "id_json", &context);
        assert_eq!(reply.status, 200, "{context}the pin answers 200");
        let sent = String::from_utf8_lossy(&reply.body);
        // The handler sets `jsonRpcResponse.Id = val.AsString()`
        // (`BaseHttpServer.cs` 1448), whose setter is
        // `Reply["id"] = OSD.FromString(value)` (`JsonRpcResponse.cs` 105), and
        // `Serialize()` ends in `OSDParser.SerializeJsonString(Reply)` (139),
        // which drops a member whose value is the empty string. So an empty
        // `AsString` means the reply carries no `id` at all rather than an empty
        // one — which is the shape `service.json`'s "null id" step answers.
        if expected.is_empty() {
            dropped += 1;
            assert!(
                !sent.contains("\"id\":"),
                "{context}an empty AsString is dropped, not written empty: {sent}"
            );
            assert!(
                sent.starts_with("{\"jsonrpc\":"),
                "{context}the envelope opens with what it does carry: {sent}"
            );
        } else {
            // The recorded opening is the pin's own serialization of the
            // one-member reply map, so a non-ASCII `AsString` is compared as the
            // escaped text the wire carries and not as the raw characters —
            // `1e400`'s infinity is U+221E to `AsString`, and the wire
            // carries the escape for that code point rather than the
            // character itself.
            // The map's closing brace is not part of the reply's opening,
            // because the reply's map carries `jsonrpc` and `error` after the id.
            let opening = id_json
                .strip_suffix('}')
                .unwrap_or_else(|| panic!("{context}the recorded id member is a map: {id_json}"));
            assert!(
                sent.starts_with(opening),
                "{context}the reply's id is not the recorded AsString: {sent}"
            );
        }
        assert!(
            sent.ends_with("\"message\":\"No handler defined for no_such\"}}"),
            "{context}the rest of the envelope is the pin's: {sent}"
        );

        // And the reader's own answer: the id text above is `AsString` of what
        // `DeserializeJson` boxed, so the type has to be the recorded one and,
        // for a Real, the bits have to be one of the recorded reals.
        let request = deserialize_json(text.as_bytes(), MAX_RPC_DEPTH)
            .unwrap_or_else(|error| panic!("{context}{literal} parses: {error:?}"));
        let boxed = match request.get("id") {
            Osd::Real(_) => "Real",
            Osd::Integer(_) => "Integer",
            Osd::Boolean(_) => "Boolean",
            Osd::String(_) => "String",
            Osd::Map(_) => "Map",
            Osd::Array(_) => "Array",
            _ => "Unknown",
        };
        assert_eq!(
            boxed,
            row["id_type"].as_str().expect("id_type"),
            "{context}the OSD type the pin boxed the id as"
        );
        if let Osd::Real(value) = request.get("id") {
            let bits = format!("{:016x}", f64::to_bits(*value));
            let value_row = reals
                .iter()
                .find(|row| row["bits"].as_str() == Some(bits.as_str()))
                .unwrap_or_else(|| panic!("{context}{literal} is not among the recorded reals"));
            assert_eq!(
                recorded(value_row, "as_string", &context),
                expected,
                "{context}the reply's id is the recorded AsString of the recorded value"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, rows.len(), "every recorded body is driven");
    assert!(
        rows.len() >= 12 && refused >= 1 && dropped >= 1,
        "the array carries the exponent window's edges, a negative zero, a \
         number past `double`'s range, the capture's own past-long literal, a \
         boolean, an integer, a string, a null, a map and an array, and at \
         least one body whose AsString is empty and so drops the member"
    );
}

/// `OSD.AsString` of every OSD type a body can carry, which is the text the
/// reply's `id` carries and the text a `string` field is read through. The
/// boolean is the cell that matters: the pin writes `"1"` and `"0"`, and this
/// crate answered Rust's own words for it until the record said otherwise.
#[test]
fn the_as_string_forms_match_the_pinned_runtime() {
    let fixture = scalars();
    let rows = fixture["osd_as_string"]
        .as_array()
        .expect("osd_as_string is an array");
    let mut checked = 0;
    for row in rows {
        let label = row["label"].as_str().expect("label");
        let context = format!("{label}: ");
        let expected = recorded(row, "as_string", &context);
        let osd = recorded_input(row, &context);
        assert_eq!(
            osd.as_string(),
            expected,
            "{context}OSD.AsString of the recorded value"
        );
        // And the same value written out, which is the other text the wire layer
        // produces and the one whose differences `format_json_real` names: a
        // whole real carries `.0`, an infinity is `Infinity.0` and an exponent
        // letter is uppercase.
        assert_eq!(
            serialize_json_string(&osd),
            recorded(row, "json", &context),
            "{context}SerializeJsonString of the recorded value"
        );
        checked += 1;
    }
    assert_eq!(checked, rows.len(), "every recorded form is read");
    assert!(
        rows.len() >= 12,
        "the record carries a boolean both ways, four integers, five reals \
         including `NaN` and an infinity, and a string both ways"
    );
}

/// Whether a run of UTF-16 units holds a surrogate that belongs to no pair: a
/// high one with no low after it, or a low one with no high before it. A *paired*
/// surrogate is not broken, and the row carrying one is the row the reader's
/// rejoin has to answer — so the test's two branches turn on this and not on
/// whether the units hold any surrogate at all.
fn unpaired(units: &[u32]) -> bool {
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if (0xD800..=0xDBFF).contains(&unit) {
            match units.get(index + 1) {
                Some(low) if (0xDC00..=0xDFFF).contains(low) => index += 2,
                _ => return true,
            }
        } else if (0xDC00..=0xDFFF).contains(&unit) {
            return true;
        } else {
            index += 1;
        }
    }
    false
}

/// The `u`-escape forms a request body can carry inside a string, measured at the
/// pin twice over: what its reader leaves in the string, and what its writer gives
/// back for that string.
///
/// The pair is the row that decides the reader — a Rust `char` cannot hold a
/// broken half, so the port rejoins a high escape with the low one that follows
/// it — and the four rows whose units hold a lone surrogate are the divergence
/// `docs/found/Q34d.md` records: the pin keeps the unit and writes it back
/// unchanged, while the port reads U+FFFD and writes that. They are asserted to
/// differ rather than to match, so the test cannot pass by comparing nothing.
#[test]
fn the_string_escapes_match_the_pinned_reader_and_writer() {
    let fixture = scalars();
    let rows = fixture["string_bodies"]
        .as_array()
        .expect("string_bodies is an array");
    let mut read = 0;
    let mut written = 0;
    let mut diverged = 0;
    for row in rows {
        let label = row["label"].as_str().expect("label");
        let context = format!("{label}: ");
        let body = row["body"].as_str().expect("body").as_bytes();
        assert!(
            row["ok"].as_bool().expect("ok"),
            "{context}the pin reads it"
        );
        assert_eq!(
            row["type"].as_str().expect("type"),
            "String",
            "{context}the pin boxes it as a string"
        );
        let parsed = deserialize_json(body, MAX_RPC_DEPTH)
            .unwrap_or_else(|error| panic!("{context}{label} parses: {error:?}"));
        let Osd::String(text) = parsed.get("v") else {
            panic!("{context}the pin boxes it as a string and so does this reader")
        };

        // What the reader's string encodes to, which is what a Rust consumer of
        // the same value holds: the pin's UTF-16 units joined for a pair and
        // U+FFFD for a broken half, both of which this reader answers the same.
        assert_eq!(
            hex(text.as_bytes()).to_uppercase(),
            row["utf8_hex"].as_str().expect("utf8_hex"),
            "{context}the bytes the reader's string encodes to"
        );

        let units: Vec<u32> = row["units"]
            .as_array()
            .expect("units is an array")
            .iter()
            .map(|unit| unit.as_u64().expect("a unit") as u32)
            .collect();
        let serialized = serialize_json_string(&parsed);
        if unpaired(&units) {
            diverged += 1;
            assert_ne!(
                hex(serialized.as_bytes()).to_uppercase(),
                row["serialized_hex"].as_str().expect("serialized_hex"),
                "{context}a lone surrogate is the recorded divergence, not a match"
            );
        } else {
            written += 1;
            assert_eq!(
                hex(serialized.as_bytes()).to_uppercase(),
                row["serialized_hex"].as_str().expect("serialized_hex"),
                "{context}the writer's text for the recorded value"
            );
        }
        read += 1;
    }
    assert_eq!(read, rows.len(), "every recorded body is read");
    assert!(
        rows.len() >= 28 && written >= 24 && diverged >= 4,
        "the record carries the pair, the four broken halves, both boundaries of \
         the raw run, the five short forms, the two characters always escaped, and \
         the non-ASCII characters posted raw and as an escape alike"
    );
}

/// The bodies the handler answers `-32604` for, and the two it reads. The pin's
/// message is recorded for each, and the record says the two agree on four of the
/// refusals and not on the other ten: LitJson has a second and a third message,
/// for a token and for a character the reader did not expect, while the port
/// sends the one text the capture's single case recorded for every refusal.
///
/// That divergence is `docs/found/Q34d.md`'s and not something this test closes.
/// The reader is a NuGet assembly with no source in the pin, and the rule that
/// separates the two messages cannot be derived from these rows — `{"a":}` and
/// `{"a":1,}` both answer "Invalid token" where `{"a":.5}` answers "Invalid
/// character", so the split is neither positional nor by character class. What
/// the test pins is the part that is functional: which bodies the pin reads,
/// which it refuses, which refusal the catch clause catches, and the text of the
/// two it reads.
#[test]
fn the_malformed_bodies_are_read_and_refused_as_the_pin_reads_them() {
    let fixture = scalars();
    let rows = fixture["malformed_bodies"]
        .as_array()
        .expect("malformed_bodies is an array");
    let mut read = 0;
    let mut caught = 0;
    let mut escaped = 0;
    let mut same_text = 0;
    for row in rows {
        let label = row["label"].as_str().expect("label");
        let context = format!("{label}: ");
        let body = row["body"].as_str().expect("body").as_bytes();
        let outcome = deserialize_json(body, MAX_RPC_DEPTH);
        if row["ok"].as_bool().expect("ok") {
            read += 1;
            let parsed =
                outcome.unwrap_or_else(|error| panic!("{context}the pin reads it: {error:?}"));
            assert_eq!(
                hex(serialize_json_string(&parsed).as_bytes()).to_uppercase(),
                row["serialized_hex"].as_str().expect("serialized_hex"),
                "{context}the value this reader built"
            );
            continue;
        }
        let is_json_exception = row["json_exception"].as_bool().expect("json_exception");
        match outcome {
            Ok(value) => panic!("{context}the pin refuses it and this reader read {value:?}"),
            Err(JsonError::Invalid(text)) => {
                assert!(
                    is_json_exception,
                    "{context}the pin's refusal is the caught type"
                );
                caught += 1;
                if text == row["message"].as_str().expect("message") {
                    same_text += 1;
                }
            }
            Err(error) => {
                assert!(
                    !is_json_exception,
                    "{context}the pin's refusal is a cast that escapes the catch \
                     clause, and this reader's is {error:?}"
                );
                escaped += 1;
            }
        }
    }
    assert_eq!(
        (read, caught, escaped, same_text),
        (2, 14, 1, 4),
        "the record reads two bodies, refuses fourteen as the type the catch clause \
         names and one as a cast that escapes it, and four of those fourteen carry \
         the text this port sends for every refusal"
    );
}

/// The four byte orders a request body can arrive in, each as the pin reads it.
///
/// All four marks are honoured: a UTF-16LE, a UTF-16BE and a UTF-32LE body read
/// beside the two UTF-8 ones, so `decode` switching on the mark is the pin's
/// rule and not a tolerance this port added. The first run of this array
/// measured nothing and said otherwise — `Encoding.GetBytes` does not write the
/// preamble, so every "with BOM" row went out unmarked and the pin refused all
/// six as UTF-8 full of NUL bytes. The mark check below is what stops that
/// recurring: a row that carries no mark is not a decoder row.
///
/// The rows that decide the decoder's pairing are the four emoji ones. A UTF-16
/// body carries U+1F600 as two units, D83D and DE00, and the pin rejoins them;
/// a decoder that reads each unit on its own answers two replacement characters,
/// which is what `units16` did until this row was written.
#[test]
fn a_body_in_any_of_the_four_encodings_is_read_as_the_pin_reads_it() {
    let fixture = scalars();
    let rows = fixture["decoder_bodies"]
        .as_array()
        .expect("decoder_bodies is an array");
    let mut marked = 0;
    let mut paired = 0;
    for row in rows {
        let label = row["label"].as_str().expect("label");
        let context = format!("{label}: ");
        let body = unhex(row["body_hex"].as_str().expect("body_hex"));
        let codec = row["codec"].as_u64().expect("codec");
        assert!(
            codec == 4 || BYTE_ORDER_MARKS.iter().any(|mark| body.starts_with(mark)),
            "{context}a row is a marked body or the unmarked UTF-8 control, and an \
             unmarked body measures nothing here"
        );
        if codec == 4 {
            marked += 1;
        }

        let units: Vec<u32> = row["units"]
            .as_array()
            .expect("units is an array")
            .iter()
            .map(|unit| unit.as_u64().expect("a unit") as u32)
            .collect();
        if units.iter().any(|unit| (0xD800..=0xDFFF).contains(unit)) {
            paired += 1;
            assert!(
                !unpaired(&units),
                "{context}no row here carries a broken half; the pair rows are the \
                 ones that decide the rejoin"
            );
        }

        assert!(
            row["ok"].as_bool().expect("ok"),
            "{context}the pin reads it"
        );
        let parsed = deserialize_json(&body, MAX_RPC_DEPTH)
            .unwrap_or_else(|error| panic!("{context}{label} parses: {error:?}"));
        let Osd::String(text) = parsed.get("v") else {
            panic!("{context}the pin boxes it as a string and so does this reader")
        };
        assert_eq!(
            hex(text.as_bytes()).to_uppercase(),
            row["utf8_hex"].as_str().expect("utf8_hex"),
            "{context}the bytes the reader's string encodes to"
        );
        assert_eq!(
            hex(serialize_json_string(&parsed).as_bytes()).to_uppercase(),
            row["serialized_hex"].as_str().expect("serialized_hex"),
            "{context}the writer's text for the recorded value"
        );
    }
    assert_eq!(
        (rows.len(), rows.len() - marked, paired),
        (9, 8, 4),
        "the record carries six marked non-UTF-8 bodies across all three of the \
         other encodings, the unmarked UTF-8 control beside the marked UTF-8 one, \
         and four bodies whose character is a surrogate pair"
    );
}

/// The exact tie `crates/ferroan-llsd/README.md` records: the pin rounds half
/// to even, `format_real`'s shortest form does not.
const PIN_TIE_TEXT: &str = "0.7068252563476562";
const OUR_TIE_TEXT: &str = "0.7068252563476563";

/// A default model answers only the members the writer does not drop, which is
/// the rule the capture's defaults rows record and what makes a wrong drop rule
/// fail rather than pass.
#[test]
fn a_default_model_answers_only_what_the_writer_keeps() {
    let classified = serialize_json_string(&UserClassifiedAdd::fresh().to_osd());
    assert_eq!(classified, r#"{"GlobalPos":"<0,0,0>"}"#);
    let app = serialize_json_string(&UserAppData::fresh().to_osd());
    assert_eq!(
        app, r#"{"UserId":"00000000-0000-0000-0000-000000000000"}"#,
        "a string field holding the zero UUID's text is kept, a UUID field is not"
    );
    let notes = serialize_json_string(&UserProfileNotes::fresh().to_osd());
    assert_eq!(notes, "{}", "a null note is an undef the writer drops");
}

/// The value one limit id's entry file states, read from the entry.
///
/// `cargo xtask check`'s limit gate pins that every id in the diagnostics catalog
/// holds its own entry under `docs/limits/` and has a call site, and not the value
/// an entry states, so an entry could drift from the constant it describes and
/// nothing would say so. This layer's two entries state their bound as a bare
/// count or as a binary megabyte, and those are the two forms read here.
fn documented_value(id: &str) -> usize {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/limits")
        .join(format!("{id}.md"));
    let table = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let prefix = format!("| `{id}` |");
    let row = table
        .lines()
        .find(|line| line.starts_with(prefix.as_str()))
        .unwrap_or_else(|| panic!("docs/limits/{id}.md carries a row for {id}"));
    // The value column, indexed from the header row: id, value, where, and so on.
    let value = row
        .split('|')
        .nth(2)
        .expect("a limits row has a value column")
        .trim();
    match value.strip_suffix(" MiB") {
        Some(mebibytes) => {
            mebibytes
                .trim()
                .parse::<usize>()
                .unwrap_or_else(|error| panic!("docs/limits/{id}.md states {value}: {error}"))
                * 1024
                * 1024
        }
        None => value
            .parse()
            .unwrap_or_else(|error| panic!("docs/limits/{id}.md states {value}: {error}")),
    }
}

#[tokio::test]
async fn the_request_bounds_refuse_instead_of_reading() {
    assert_eq!(
        MAX_RPC_BODY_BYTES,
        documented_value("profiles.rpc-bytes"),
        "the profiles.rpc-bytes entry states the body bound this layer enforces"
    );
    assert_eq!(
        MAX_RPC_DEPTH,
        documented_value("profiles.rpc-depth"),
        "the profiles.rpc-depth entry states the nesting bound this layer enforces"
    );

    let registry = JsonRpcRegistry::new();
    let before_bytes = refuse_count(PROFILES_RPC_BYTES);
    let big = vec![b'x'; MAX_RPC_BODY_BYTES + 1];
    let reply = handle_post_root("application/json-rpc", &big, local(), false, &registry).await;
    assert_eq!(reply.status, 500, "a body past the cap is refused");
    assert!(reply.body.is_empty());
    assert_eq!(
        refuse_count(PROFILES_RPC_BYTES),
        before_bytes + 1,
        "the body bound reports itself once through ferroan-diag"
    );

    let before_depth = refuse_count(PROFILES_RPC_DEPTH);
    let deep = format!(
        "{}1{}",
        "[".repeat(MAX_RPC_DEPTH + 72),
        "]".repeat(MAX_RPC_DEPTH + 72)
    );
    let reply = handle_post_root(
        "application/json-rpc",
        deep.as_bytes(),
        local(),
        false,
        &registry,
    )
    .await;
    assert_eq!(reply.status, 500, "nesting past the cap is refused");
    assert!(reply.body.is_empty());
    assert_eq!(
        refuse_count(PROFILES_RPC_DEPTH),
        before_depth + 1,
        "the nesting bound reports itself once through ferroan-diag"
    );
}

/// The capture's eighty-deep params are under the cap, so the bound refuses only
/// what the pin would recurse on, not a body the pin answers.
#[tokio::test]
async fn nesting_under_the_cap_is_parsed() {
    let deep = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"x\",\"params\":{}1{}}}",
        "[".repeat(80),
        "]".repeat(80)
    );
    let registry = JsonRpcRegistry::new();
    let reply = handle_post_root(
        "application/json-rpc",
        deep.as_bytes(),
        local(),
        false,
        &registry,
    )
    .await;
    // The method is unregistered, so the envelope answers, not the depth bound.
    assert_eq!(reply.status, 200);
    assert!(
        reply
            .body
            .starts_with(b"{\"id\":\"1\",\"jsonrpc\":\"2.0\",\"error\"")
    );
}

/// A registered method is dispatched with the caller's address and the shard
/// flag on the request map, as `BaseHttpServer.cs` 1459-1460 place them, and the
/// handler's result is the reply's. The eighteen real handlers are P1.11e; this
/// pins the dispatch the wire layer makes around one of them.
#[tokio::test]
async fn a_registered_method_is_dispatched_with_the_caller_keys() {
    let mut registry = JsonRpcRegistry::new();
    registry.insert(
        "echo",
        Arc::new(|req: &Osd, resp: &mut JsonRpcResponse| {
            let address = req.get("__opensim_remote_address").as_string();
            let shard = *req.get("__opensim_llhttprequest") == Osd::Boolean(true);
            resp.result = Some(Osd::Array(vec![Osd::String(address), Osd::Boolean(shard)]));
            Box::pin(std::future::ready(true))
        }),
    );
    let body = r#"{"jsonrpc":"2.0","id":"1","method":"echo"}"#;
    let reply = handle_post_root(
        "application/json-rpc",
        body.as_bytes(),
        local(),
        true,
        &registry,
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        String::from_utf8_lossy(&reply.body),
        r#"{"id":"1","jsonrpc":"2.0","result":["127.0.0.1",true]}"#,
        "the handler saw the caller's address and the shard flag"
    );
}

/// A handler that answers false without setting a code is the `-32604` the
/// pin's unspecified-error path answers (`BaseHttpServer.cs` 1462-1468).
#[tokio::test]
async fn a_handler_that_answers_false_without_a_code_is_internal_error() {
    let mut registry = JsonRpcRegistry::new();
    registry.insert(
        "fail",
        Arc::new(|_req: &Osd, _resp: &mut JsonRpcResponse| Box::pin(std::future::ready(false))),
    );
    let body = r#"{"jsonrpc":"2.0","id":"1","method":"fail"}"#;
    let reply = handle_post_root(
        "application/json-rpc",
        body.as_bytes(),
        local(),
        false,
        &registry,
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        String::from_utf8_lossy(&reply.body),
        r#"{"id":"1","jsonrpc":"2.0","error":{"code":-32604}}"#,
        "a false answer with no code of its own is the internal error"
    );
}

/// An empty, whitespace or comment-only body reads as no value, and the
/// `(OSDMap)` cast on it throws where the wire layer does not catch: 500 with no
/// body, the status the sibling port in `ferroan-client` pins. The capture has
/// no such step, so this is the row's own bound on the malformed request.
#[tokio::test]
async fn an_empty_body_is_a_500_not_an_envelope() {
    let registry = JsonRpcRegistry::new();
    for body in ["", "   ", "// only a comment", "/* mid */"] {
        let reply = handle_post_root(
            "application/json-rpc",
            body.as_bytes(),
            local(),
            false,
            &registry,
        )
        .await;
        assert_eq!(reply.status, 500, "{body:?} reads as no value");
        assert!(reply.body.is_empty(), "{body:?} has no body");
    }
}

/// `OSD.DeserializeMembers` reads a field by the type it declares, so a member
/// of another type is coerced and not defaulted. Every cell of that rule is
/// recorded: one row per declared kind against every form a body can carry it
/// in, including the texts that are not numbers, the integers that do not fit a
/// byte, the reals on both sides of a half-to-even tie and the three a JSON
/// number cannot carry.
#[test]
fn the_coerced_forms_match_what_deserialize_members_answers() {
    let fixture = members();
    let rows = fixture["coerce"].as_array().expect("coerce is an array");
    let mut checked = 0;
    for row in rows {
        let kind = row["kind"].as_str().expect("kind");
        let field = row["field"].as_str().expect("field");
        let text = row["text"].as_str().expect("text");
        let context = format!("{kind} {field} <- {text}: ");
        assert!(
            row["ok"].as_bool().unwrap_or(false),
            "{context}the pin threw: {row}"
        );
        let osd = recorded_input(row, &context);
        assert_eq!(
            coerced(kind, field, &osd),
            row["value"].as_str().expect("value"),
            "{context}the coerced field"
        );
        checked += 1;
    }
    assert_eq!(checked, rows.len(), "every recorded cell is read");
    assert!(
        rows.len() >= 300,
        "the record carries every declared kind against every form a body can \
         carry it in, the six compounds and the JSON null among them, and the \
         signed infinity words beside the abbreviation the pin refuses; the floor \
         is above what losing one kind or the whole new block would leave, so a \
         fixture that lost rows cannot pass it by losing them in whole kinds"
    );
}

/// The same rule over a whole map at once, which is the shape a client that
/// sends the wrong type for an object produces: every member carries the same
/// OSD type and the pin coerces each field independently rather than refusing
/// the map or stopping at the first mismatch.
#[test]
fn a_map_whose_every_member_mismatches_is_coerced_field_by_field() {
    let fixture = members();
    let rows = fixture["mismatch"]
        .as_array()
        .expect("mismatch is an array");
    let mut checked = 0;
    for row in rows {
        let label = row["label"].as_str().expect("label");
        let variant = row["variant"].as_str().expect("variant");
        let text = row["value"].as_str().expect("value");
        let context = format!("{label} {variant}: ");
        assert!(
            row["ok"].as_bool().unwrap_or(false),
            "{context}the pin threw: {row}"
        );
        let osd = osd_of_text(text, &context);
        let mut map = Osd::map();
        match fresh_members(label) {
            Osd::Map(fresh) => {
                for (key, _) in fresh {
                    map.insert(key, osd.clone());
                }
            }
            other => panic!("{context}{label} gives no members: {other:?}"),
        }
        assert_eq!(
            read_class(label, &map),
            row["after"].as_str().expect("after"),
            "{context}the whole map"
        );
        checked += 1;
    }
    assert_eq!(checked, rows.len(), "every recorded map is read");
    assert_eq!(
        rows.len(),
        24,
        "six classes against the four variants, one map each"
    );
}

/// The JSON number texts a body can carry where an `int` field is expected, read
/// by the wire layer's own reader and then by `DeserializeMembers`. The two ends
/// decide the reader: a number past `long` is the one the pin's cast throws on,
/// which is the literal `service.json`'s "number past long" step records and the
/// capture answers 500 with no body, and `1e400` is the one it saturates.
#[test]
fn a_number_text_reaches_an_int_field_the_way_the_pins_reader_boxes_it() {
    let fixture = members();
    let rows = fixture["coerce_numbers"]
        .as_array()
        .expect("coerce_numbers is an array");
    let mut checked = 0;
    let mut refused = 0;
    for row in rows {
        let text = row["text"].as_str().expect("text");
        let context = format!("{text}: ");
        let body = format!("{{\"n\":{text}}}");
        let parsed = deserialize_json(body.as_bytes(), MAX_RPC_DEPTH);
        if !row["ok"].as_bool().expect("ok") {
            assert!(
                parsed.is_err(),
                "{context}the pin threw {} and this reader must refuse too",
                row["error"].as_str().expect("error")
            );
            refused += 1;
            checked += 1;
            continue;
        }
        let osd = parsed
            .unwrap_or_else(|error| panic!("{context}the pin read it and this must too: {error:?}"))
            .get("n")
            .clone();
        assert_eq!(
            serialize_json_string(&osd),
            row["osd"].as_str().expect("osd"),
            "{context}the OSD the pin boxed"
        );
        let mut map = Osd::map();
        map.insert("CreationDate", osd);
        assert_eq!(
            deserialize_members::<UserClassifiedAdd>(&map)
                .creation_date
                .to_string(),
            row["field"].as_str().expect("field"),
            "{context}the int field"
        );
        checked += 1;
    }
    assert_eq!(checked, rows.len(), "every recorded number text is read");
    assert_eq!(refused, 1, "the one text past `long` is the one refusal");
    assert!(
        rows.len() >= 12,
        "the record carries both ends of the integer range, the two that do not \
         fit an int, the saturation and the tie"
    );
}

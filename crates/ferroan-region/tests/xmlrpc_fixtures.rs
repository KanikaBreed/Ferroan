// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Digest, literal lines and wire bodies from `tools/xmlrpc-oracle`, which
//! compiles the pin's own `XMLRPCModule.cs` at Pin10 and drives it. Every
//! expected value here comes from that run, never from a Ferroan round trip.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use ferroan_region::script_http::HttpConfig;
use ferroan_region::xmlrpc::{
    BODY_BYTE_CAP, Bound, CHANNEL_CAP, FAULT_CODE, FAULT_INVALID_CHANNEL, FAULT_SCRIPT_TIMEOUT,
    NOT_FOUND_WARNING, OUTBOUND_CAP, OutboundCall, OutboundResult, PENDING_CAP,
    REMOTE_REPLY_POLL_MS, REMOTE_REPLY_TIMEOUT_MS, REMOVE_COMPLETED_WARNING, RemoveOutcome,
    ReplyError, ReplyMatch, RpcRequest, Throw, VALUE_BYTE_CAP, XmlRpcConfig, XmlRpcError,
    XmlRpcModule, XmlRpcOutcome, XmlRpcReply, XmlValue, construct_uuid, outbound_call, parse_call,
    parse_reply_members, port_from, try_parse_uuid,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/xmlrpc/{name}"))
}

fn text(name: &str) -> String {
    fs::read_to_string(fixture(name)).unwrap_or_else(|error| panic!("read {name}: {error}"))
}

fn file(name: &str) -> Vec<u8> {
    fs::read(fixture(name)).unwrap_or_else(|error| panic!("read {name}: {error}"))
}

fn line_of(id: &str) -> String {
    let literals: Vec<Value> =
        serde_json::from_str(&text("literals.json")).unwrap_or_else(|error| panic!("{error}"));
    literals
        .iter()
        .find(|entry| entry["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("no literal {id}"))["line"]
        .as_str()
        .unwrap_or_else(|| panic!("literal {id} has no line"))
        .to_owned()
}

fn uuid_str(value: &str) -> Uuid {
    Uuid::parse_str(value).unwrap_or_else(|_| panic!("uuid {value}"))
}

const ITEM: &str = "00000000-0000-4000-8000-000000000001";
const CHANNEL: &str = "00000000-0000-4000-8000-000000000010";

/// One inbound `methodCall` body, spelled the way `XmlRpcRequestDeserializer`
/// reads it: the three members the module looks for, in the order the pin's own
/// probe writes them.
fn call_body(channel: &str, int_type: &str, int_value: &str, string_value: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName>\
         <params><param><value><struct>\
         <member><name>Channel</name><value><string>{channel}</string></value></member>\
         <member><name>IntValue</name><value><{int_type}>{int_value}</{int_type}></value></member>\
         <member><name>StringValue</name><value><string>{string_value}</string></value></member>\
         </struct></value></param></params></methodCall>"
    )
}

fn request_body(channel: &str, int_value: &str, string_value: &str) -> String {
    call_body(channel, "i4", int_value, string_value)
}

fn module_at(port: i32) -> XmlRpcModule {
    XmlRpcModule::new(XmlRpcConfig::new(port, 0), &Default::default())
        .unwrap_or_else(|error| panic!("module at {port}: {error:?}"))
}

/// A `wait` that records every poll and never answers, so the handler runs its
/// loop to the pin's timeout without the test sleeping for it.
#[derive(Default)]
struct Polls(Vec<i64>);

impl Polls {
    fn run(&mut self) -> impl FnMut(i64) + '_ {
        |milliseconds: i64| self.0.push(milliseconds)
    }
}

// ------------------------------------------------------------------ digests

/// The fixture set is the one the oracle wrote at the pin, and its digest is
/// the one it computed over those literal lines.
#[test]
fn literals_match_the_dotnet_digest() {
    let literals: Vec<Value> = serde_json::from_str(&text("literals.json")).unwrap();
    let digest_file: Value = serde_json::from_str(&text("digest.json")).unwrap();
    assert_eq!(
        digest_file["pin"],
        "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
    );
    assert_eq!(digest_file["culture"], "en-US");
    assert_eq!(
        digest_file["module"],
        "Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs"
    );
    // The suite records nothing runtime-specific: no exception text, no
    // culture-formatted number and no wall-clock value.
    assert!(
        digest_file["runtime"]
            .as_str()
            .is_some_and(|runtime| runtime.starts_with(".NET 10.")),
        "runtime {:?}",
        digest_file["runtime"]
    );
    assert_eq!(digest_file["cases"], literals.len());

    let mut canonical = String::new();
    for entry in &literals {
        canonical.push_str(entry["line"].as_str().unwrap());
        canonical.push('\n');
    }
    let digest = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    assert_eq!(
        digest,
        digest_file["digest"].as_str().unwrap(),
        "the recorded literal lines do not hash to the recorded digest"
    );
}

/// Every case the oracle records is asserted somewhere below. A case added to
/// the oracle without a Rust assertion fails here rather than going unread.
#[test]
fn every_recorded_case_is_covered() {
    let literals: Vec<Value> = serde_json::from_str(&text("literals.json")).unwrap();
    let recorded: BTreeSet<&str> = literals
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect();
    let covered: BTreeSet<&str> = COVERED.iter().copied().collect();
    assert_eq!(
        recorded, covered,
        "the oracle's cases and the assertions disagree"
    );
    assert!(
        recorded.len() >= 30,
        "only {} cases recorded",
        recorded.len()
    );
}

#[test]
fn empty_response_is_the_pin_bytes() {
    // Four malformed structs and the empty struct all answer the same response:
    // no value set, so the serializer writes a self-closing `<value />`.
    for name in [
        "reply-malformed-no-channel.xml",
        "reply-malformed-no-intvalue.xml",
        "reply-malformed-no-stringvalue.xml",
        "reply-malformed-empty-struct.xml",
    ] {
        let recorded = file(name);
        assert!(!recorded.is_empty(), "{name} recorded no bytes");
        assert_eq!(
            XmlRpcReply::Empty.body(),
            String::from_utf8_lossy(&recorded),
            "{name}"
        );
    }
    // The four cases the oracle recorded as `fault=none threw=none`.
    for id in [
        "outcome-malformed-empty-struct",
        "outcome-malformed-no-channel",
        "outcome-malformed-no-intvalue",
        "outcome-malformed-no-stringvalue",
    ] {
        let line = line_of(id);
        assert!(line.contains("fault=none"), "{id}: {line}");
        assert!(line.contains("threw=none"), "{id}: {line}");
    }
}

#[test]
fn the_three_outcomes_are_the_pin_bytes() {
    // `Invalid channel`: a registered-format channel the module has not open.
    let module = module_at(9100);
    let call = parse_call(request_body(CHANNEL, "5", "ping").as_bytes()).unwrap();
    let mut wait = Polls::default();
    let outcome = module.handle_request(&call, &mut wait.run()).unwrap();
    assert_eq!(
        outcome,
        XmlRpcOutcome::Reply(XmlRpcReply::Fault {
            code: FAULT_CODE,
            text: FAULT_INVALID_CHANNEL,
        })
    );
    assert!(
        wait.0.is_empty(),
        "an unknown channel must not wait, polled {} times",
        wait.0.len()
    );
    let recorded = file("reply-unknown-channel.xml");
    assert_eq!(recorded.len(), 288);
    assert_eq!(
        XmlRpcReply::Fault {
            code: FAULT_CODE,
            text: FAULT_INVALID_CHANNEL,
        }
        .body(),
        String::from_utf8_lossy(&recorded)
    );
    let line = line_of("outcome-unknown-channel");
    assert!(line.contains("fault=-1 Invalid channel"), "{line}");
    assert!(line.contains("bytes=288"), "{line}");

    // `Script timeout`: the channel is open and the script never answers. The
    // wait loop is the pin's, so the poll count is the evidence rather than a
    // nine-second sleep.
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let call = parse_call(request_body(CHANNEL, "5", "ping").as_bytes()).unwrap();
    let mut polls = Polls::default();
    let outcome = module.handle_request(&call, &mut polls.run()).unwrap();
    assert_eq!(
        outcome,
        XmlRpcOutcome::Reply(XmlRpcReply::Fault {
            code: FAULT_CODE,
            text: FAULT_SCRIPT_TIMEOUT,
        })
    );
    // The pin's own two numbers, written here as the literals the recording
    // carries rather than read back from the constants: an expectation built
    // from the constant it checks moves with it and cannot fail.
    assert_eq!(
        polls.0,
        vec![300; 30],
        "the wait loop must poll every 300 ms until 9000 ms have passed, so 30 polls"
    );
    assert_eq!(REMOTE_REPLY_POLL_MS, 300, "`RemoteReplyScriptWait`");
    assert_eq!(REMOTE_REPLY_TIMEOUT_MS, 9_000, "`RemoteReplyScriptTimeout`");
    let recorded = file("reply-timeout.xml");
    assert_eq!(recorded.len(), 287);
    assert_eq!(
        XmlRpcReply::Fault {
            code: FAULT_CODE,
            text: FAULT_SCRIPT_TIMEOUT,
        }
        .body(),
        String::from_utf8_lossy(&recorded)
    );
    let line = line_of("outcome-timeout");
    assert!(line.contains("fault=-1 Script timeout"), "{line}");
    assert!(line.contains("drained=True"), "{line}");
    assert!(line.contains("waited-at-least-9000=True"), "{line}");
}

#[test]
fn an_answered_reply_is_the_pin_bytes() {
    // `StringValue` and `IntValue`, and an array of one struct around them
    // because the pin sets `response.Value` to the `ArrayList` at 496-499.
    let recorded = file("reply-by-message-id.xml");
    assert_eq!(recorded.len(), 318);
    assert_eq!(
        XmlRpcReply::Answered {
            string_value: "pong".to_owned(),
            int_value: 7,
        }
        .body(),
        String::from_utf8_lossy(&recorded)
    );
    assert_eq!(
        XmlRpcReply::Answered {
            string_value: "pong".to_owned(),
            int_value: 7,
        }
        .body(),
        text("reply-by-channel.xml"),
        "a reply matched by channel answers the same bytes"
    );
    let line = line_of("reply-by-message-id");
    assert!(line.contains("fault=none"), "{line}");
    assert!(line.contains("pending-after=False"), "{line}");
    assert!(line.contains("logs=0"), "{line}");
    assert!(line_of("reply-by-channel").contains("pending-after=False"));
}

#[test]
fn the_writer_escapes_three_entities_and_not_quotes() {
    // `XmlTextWriter` escapes `&`, `<` and `>` and leaves both quotes alone, so
    // `ferroan_llsd::xml::escape`, which writes all five, is not the writer.
    let recorded = file("reply-escaped.xml");
    assert_eq!(recorded.len(), 333);
    assert_eq!(
        XmlRpcReply::Answered {
            string_value: "a<b>&\"c'd".to_owned(),
            int_value: 7,
        }
        .body(),
        String::from_utf8_lossy(&recorded)
    );
    assert!(
        recorded.windows(19).count() > 0
            && String::from_utf8_lossy(&recorded).contains("a&lt;b&gt;&amp;\"c'd")
    );
    assert!(line_of("reply-escaped").contains("fault=none"));
}

/// The exact text the `reply-control-text` and `send-control-text` oracle
/// cases post: `a`, the twenty-eight characters XML 1.0 content cannot carry
/// except NUL, then CR, TAB, LF, DEL, NEL and `z`. NUL is posted separately,
/// in `reply-nul-text`, because the send-direction canonicalization reads the
/// capture back through the pin's own deserializer and this keeps the
/// reference to a character no XML 1.0 reader accepts out of that round trip.
fn control_text() -> String {
    let mut text = String::from("a");
    for code in [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x0B, 0x0C] {
        text.push(char::from(code));
    }
    for code in 0x0E..=0x1F {
        text.push(char::from(code));
    }
    text.push(char::from(0x0D)); // CR
    text.push(char::from(0x09)); // TAB
    text.push(char::from(0x0A)); // LF
    text.push(char::from(0x7F)); // DEL
    text.push(char::from(0x85)); // NEL
    text.push('z');
    text
}

#[test]
fn the_writer_references_every_character_xml_cannot_carry() {
    // The measured writer rule: the twenty-nine characters XML 1.0 content
    // cannot carry go out as `&#xN;` references — uppercase hex, no padding —
    // and CR, TAB, LF and the legal DEL and NEL go out raw, because XML 1.0
    // allows them. The three fixtures are the pin's own serializer output in
    // both directions, so a `push_text` that pushes control characters raw —
    // what it did before the measurement — answers different bytes here.
    let recorded = file("reply-control-text.xml");
    assert_eq!(
        XmlRpcReply::Answered {
            string_value: control_text(),
            int_value: 7,
        }
        .body(),
        String::from_utf8_lossy(&recorded)
    );
    assert!(line_of("reply-control-text").contains("thrown=none fault=none"));

    let recorded = file("sent-control-text.xml");
    let call = outbound_call(CHANNEL, "http://127.0.0.1:9/rpc", 3, &control_text());
    assert_eq!(call.body, String::from_utf8_lossy(&recorded));
    let line = line_of("send-control-text");
    assert!(line.contains("captured=1 canonical=ok"), "{line}");

    let recorded = file("reply-nul-text.xml");
    let mut nul = String::from("a");
    nul.push(char::from(0));
    nul.push('b');
    assert_eq!(
        XmlRpcReply::Answered {
            string_value: nul,
            int_value: 7,
        }
        .body(),
        String::from_utf8_lossy(&recorded)
    );
    assert!(String::from_utf8_lossy(&recorded).contains("a&#x0;b"));
    assert!(line_of("reply-nul-text").contains("thrown=none fault=none"));
}

#[test]
fn a_reply_carrying_the_references_decodes_back_to_the_text() {
    // The round trip: a C# peer answers control text with references, and
    // Ferroan's reply reader must decode them back to the characters the
    // sending script supplied — `reply-control-text.xml` and
    // `reply-nul-text.xml` are the pin's bytes for exactly that exchange.
    let recorded = file("reply-control-text.xml");
    let members = parse_reply_members(&recorded).expect("the recorded reply parses");
    assert_eq!(
        members,
        vec![
            ("IntValue".to_owned(), XmlValue::Number(7)),
            ("StringValue".to_owned(), XmlValue::Text(control_text())),
        ],
        "the references decode to the characters the text carried"
    );

    let mut nul = String::from("a");
    nul.push(char::from(0));
    nul.push('b');
    let members = parse_reply_members(&file("reply-nul-text.xml")).expect("the NUL reply parses");
    assert_eq!(
        members,
        vec![
            ("IntValue".to_owned(), XmlValue::Number(7)),
            ("StringValue".to_owned(), XmlValue::Text(nul)),
        ],
        "the NUL reference decodes back to NUL"
    );
}

#[test]
fn a_thrown_case_records_no_bytes() {
    // `new UUID((string) requestData["Channel"])` (466) and
    // `Convert.ToInt32(requestData["IntValue"])` (470) both throw, so the
    // handler answers nothing and the server's own fault replaces it.
    for (id, name, thrown) in [
        (
            "outcome-channel-garbage",
            "reply-channel-garbage.xml",
            Throw::BadChannel,
        ),
        (
            "outcome-malformed-int-value-not-a-number",
            "reply-malformed-int-value-not-a-number.xml",
            Throw::UnreadableMember,
        ),
    ] {
        assert!(file(name).is_empty(), "{name} recorded bytes for a throw");
        let line = line_of(id);
        assert!(line.contains("threw=FormatException"), "{id}: {line}");
        assert!(line.contains("bytes=0"), "{id}: {line}");
        // The same two cases, driven through the module rather than read back.
        let module = module_at(9100);
        module
            .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
            .unwrap();
        let body = if id == "outcome-channel-garbage" {
            call_body("not-a-uuid", "i4", "5", "ping")
        } else {
            call_body(CHANNEL, "string", "abc", "ping")
        };
        let call = parse_call(body.as_bytes()).unwrap();
        let outcome = module.handle_request(&call, &mut |_| {}).unwrap();
        assert_eq!(outcome, XmlRpcOutcome::Threw(thrown), "{id}");
    }
}

#[test]
fn the_outbound_bodies_are_the_pin_bytes() {
    // `Channel`, `IntValue` and `StringValue` in ordinal key order, with
    // `IntValue` written as text because the pin stores `Convert.ToString(Idata)`.
    let recorded = file("sent-allowed.xml");
    assert_eq!(recorded.len(), 417);
    let call = outbound_call(CHANNEL, "http://127.0.0.1:9/rpc", 3, "ping");
    assert_eq!(call.method, "llRemoteData");
    assert_eq!(call.body, String::from_utf8_lossy(&recorded));
    // The raw capture has the pin's random member order and the same bytes once
    // canonicalized, which is what `sent-allowed-raw.xml` records.
    assert_eq!(file("sent-allowed-raw.xml").len(), 417);

    let recorded = file("sent-channel-method.xml");
    assert_eq!(recorded.len(), 314);
    let call = outbound_call("myRemoteMethod", "http://127.0.0.1:9/rpc", 3, "ping");
    assert_eq!(call.method, "myRemoteMethod");
    assert_eq!(call.body, String::from_utf8_lossy(&recorded));
    assert!(!call.body.contains("<name>Channel</name>"));

    let recorded = file("sent-escaped.xml");
    assert_eq!(recorded.len(), 432);
    let call = outbound_call(CHANNEL, "http://127.0.0.1:9/rpc", 3, "a<b>&\"c'd");
    assert_eq!(call.body, String::from_utf8_lossy(&recorded));

    // An empty channel is not a channel that failed to parse. `SendRequest`'s
    // `string.IsNullOrEmpty(Channel)` guard at 707 keeps the method name
    // `llRemoteData` and adds no `Channel` member, so the empty text does not
    // become the method name the way text that is not a UUID does. The recorded
    // case is what says so: a bare `UUID.TryParse` reading predicts an empty
    // `<methodName>`, and the pin's own bytes rule that out.
    let recorded = file("sent-empty-channel.xml");
    assert_eq!(recorded.len(), 312);
    let call = outbound_call("", "http://127.0.0.1:9/rpc", 3, "ping");
    assert_eq!(call.method, "llRemoteData");
    assert_eq!(call.body, String::from_utf8_lossy(&recorded));
    assert!(!call.body.contains("<name>Channel</name>"));

    for id in [
        "send-allowed",
        "send-channel-as-method",
        "send-escaped",
        "send-empty-channel",
    ] {
        assert!(line_of(id).contains("xml-rpc="), "{id}");
    }
    assert!(line_of("send-allowed").contains("xml-rpc=llRemoteData"));
    assert!(line_of("send-channel-as-method").contains("xml-rpc=myRemoteMethod"));
    assert!(line_of("send-empty-channel").contains("xml-rpc=llRemoteData"));
}

/// `(Hashtable) request.Params[0]` (460) on a parameter that is not a struct:
/// the cast throws before any key is read, so this is a fourth outcome the row
/// does not name and the pin records as `InvalidCastException`.
#[test]
fn a_param_that_is_not_a_struct_throws_before_any_key_is_read() {
    let body = "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName>\
                <params><param><value><string>not a struct</string></value></param>\
                </params></methodCall>";
    let call = parse_call(body.as_bytes()).unwrap();
    assert_eq!(call.method, "llRemoteData");
    assert!(
        call.param.is_none(),
        "a parameter that is not a struct parses to no parameter"
    );
    let module = module_at(9100);
    let outcome = module.handle_request(&call, &mut |_| {}).unwrap();
    assert_eq!(outcome, XmlRpcOutcome::Threw(Throw::NoParamStruct));

    // A document that is not a `methodCall` at all is a parse error rather than
    // a throw: there is no request to hand the module.
    assert_eq!(
        parse_call(b"<methodResponse/>").unwrap_err(),
        XmlRpcError::NotAMethodCall
    );

    assert!(file("reply-no-param-struct.xml").is_empty());
    let recorded = line_of("outcome-no-param-struct");
    assert!(
        recorded.contains("threw=InvalidCastException"),
        "{recorded}"
    );
    assert!(recorded.contains("bytes=0"), "{recorded}");
}

// -------------------------------------------------------------------- gates

#[test]
fn the_port_gate_matches_the_pin() {
    for (id, ini, enabled, port) in [
        ("gate-port-zero", "[XMLRPC]\nXmlRpcPort = 0\n", false, 0),
        ("gate-port-set", "[XMLRPC]\nXmlRpcPort = 9100\n", true, 9100),
        (
            "gate-port-negative",
            "[XMLRPC]\nXmlRpcPort = -1\n",
            false,
            -1,
        ),
        (
            "gate-port-unparsable",
            "[XMLRPC]\nXmlRpcPort = not-a-number\n",
            false,
            0,
        ),
        ("gate-port-missing", "[Network]\n", false, 0),
    ] {
        let config = ferroan_config::Config::parse(ini).unwrap();
        let read = port_from(&config);
        let module = module_at(read);
        assert_eq!(module.enabled(), enabled, "{id}");
        assert_eq!(module.port(), port, "{id}");
        let recorded = line_of(id);
        // C# writes a bool as `True` or `False`, which is what the recorded
        // line carries.
        assert!(
            recorded.contains(&format!(
                "enabled={} port={port}",
                if enabled { "True" } else { "False" }
            )),
            "{id}: {recorded}"
        );
    }
}

// -------------------------------------------------------------- channel map

#[test]
fn the_channel_map_matches_the_pin() {
    let item = uuid_str(ITEM);
    let other = uuid_str("00000000-0000-4000-8000-000000000002");

    // A random channel when the proposal is zero, the first channel again for
    // the same item, and a different one for another item.
    let module = module_at(9100);
    let first = module.open_channel(7, item, Uuid::nil()).unwrap();
    let second = module
        .open_channel(7, item, uuid_str("00000000-0000-4000-8000-000000000009"))
        .unwrap();
    let elsewhere = module.open_channel(7, other, Uuid::nil()).unwrap();
    assert_ne!(first, Uuid::nil());
    assert_eq!(first.to_string().len(), 36);
    assert_eq!(second, first);
    assert_ne!(elsewhere, first);
    let recorded = line_of("channel-random");
    assert!(recorded.contains("not-zero=True"), "{recorded}");
    assert!(recorded.contains("well-formed=True"), "{recorded}");
    assert!(
        recorded.contains("same-item-returns-first=True"),
        "{recorded}"
    );
    assert!(recorded.contains("other-item-differs=True"), "{recorded}");

    // A proposed channel is kept as it is.
    let module = module_at(9100);
    let proposed = uuid_str("00000000-0000-4000-8000-00000000000a");
    assert_eq!(
        module.open_channel(3, item, proposed).unwrap(),
        proposed,
        "{}",
        line_of("channel-proposed")
    );
    assert!(line_of("channel-proposed").contains("returned=00000000-0000-4000-8000-00000000000a"));

    // Closing a channel does not stop the item opening it again.
    let module = module_at(9100);
    let closed = uuid_str("00000000-0000-4000-8000-00000000000b");
    module.open_channel(3, item, closed).unwrap();
    module.close_channel(closed);
    assert_eq!(
        module.open_channel(3, item, closed).unwrap(),
        closed,
        "{}",
        line_of("channel-close-then-reopen")
    );
    let recorded = line_of("channel-close-then-reopen");
    assert!(recorded.contains("reopened=True"), "{recorded}");

    // `DeleteChannels` (249-270) adds the item id and removes it from a map
    // keyed by channel id, so it deletes nothing. Both channels still answer.
    let module = module_at(9100);
    let kept = uuid_str("00000000-0000-4000-8000-00000000000c");
    let dropped = uuid_str("00000000-0000-4000-8000-00000000000d");
    module.open_channel(3, item, kept).unwrap();
    module.open_channel(3, other, dropped).unwrap();
    assert_eq!(module.delete_channels(item), 0);
    assert_eq!(
        line_of("channel-delete-by-item"),
        "channel-delete-by-item | kept=none dropped=none"
    );
}

// ------------------------------------------------------- queue and replies

/// Open a channel, post `body` and answer it from a pump thread the way a
/// region's script engine does: drain `next_completed_request` under the lock
/// and reply. Returns the handler's outcome and the request the wait drained.
fn post_and_answer(
    body: &str,
    sdata: &str,
    idata: i32,
    by_message_id: bool,
) -> (XmlRpcOutcome, RpcRequest, ReplyMatch) {
    let module = std::sync::Arc::new(module_at(9100));
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let call = parse_call(body.as_bytes()).unwrap();
    let sdata = sdata.to_owned();

    // The reply is driven from inside the `wait` closure rather than from a pump
    // thread. `handle_request` builds the queue cell under `state()` and releases
    // it before the wait loop, so the closure holds no lock the drain or the
    // reply needs, and `next_completed_request` and `remote_data_reply` both take
    // `&self`. That removes the race the thread introduced: the closure polls once
    // a millisecond, so the handler gave up after about thirty milliseconds of
    // real time, and on a loaded host the pump could be scheduled later than that
    // and the handler would answer `Script timeout` instead of the reply. Answering
    // from the closure makes the count exactly one poll every time.
    let mut polls = 0_usize;
    let mut answered: Option<(RpcRequest, ReplyMatch)> = None;
    let outcome = module
        .handle_request(&call, &mut |_| {
            polls += 1;
            if answered.is_some() {
                return;
            }
            let Some(request) = module.next_completed_request() else {
                return;
            };
            let message = if by_message_id {
                request.message.to_string()
            } else {
                Uuid::nil().to_string()
            };
            let matched = module
                .remote_data_reply(&request.channel.to_string(), &message, &sdata, idata)
                .unwrap();
            answered = Some((request, matched));
        })
        .unwrap();
    // The loop tests the processed flag before it sleeps, so answering on the
    // first poll ends it there. A loop that ignored the flag polls the full thirty
    // and still answers, which is why the count is asserted and not only the
    // outcome; the count is exact rather than a bound because nothing is racing it
    // now, and an expectation loose enough to survive a loaded machine is also
    // loose enough to survive a loop that never stops.
    assert_eq!(
        polls, 1,
        "the answered request must stop at the poll that set the flag"
    );
    let (drained, matched) = answered.expect("the wait closure answered the request");
    (outcome, drained, matched)
}

#[test]
fn the_queued_request_carries_what_the_pin_records() {
    let (outcome, drained, matched) =
        post_and_answer(&request_body(CHANNEL, "5", "ping"), "pong", 7, true);
    assert_eq!(matched, ReplyMatch::Matched);
    assert_eq!(
        outcome,
        XmlRpcOutcome::Reply(XmlRpcReply::Answered {
            string_value: "pong".to_owned(),
            int_value: 7,
        })
    );
    assert_eq!(drained.local, 11);
    assert_eq!(drained.item, uuid_str(ITEM));
    assert_eq!(drained.channel, uuid_str(CHANNEL));
    assert_eq!(drained.string_value, "ping");
    assert_eq!(drained.int_value, 5);
    assert_ne!(drained.message, Uuid::nil());

    let recorded = line_of("queue-next-request");
    assert!(recorded.contains("local-id=11"), "{recorded}");
    assert!(recorded.contains(&format!("item-id={ITEM}")), "{recorded}");
    assert!(
        recorded.contains(&format!("channel={CHANNEL}")),
        "{recorded}"
    );
    assert!(recorded.contains("str-val=ping"), "{recorded}");
    assert!(recorded.contains("int-value=5"), "{recorded}");
    assert!(recorded.contains("message-id-not-zero=True"), "{recorded}");

    // `pending-after=False`: the request left `m_rpcPending` when the pump took
    // it, whichever way the reply was matched.
    let module = module_at(9100);
    assert!(!module.has_requests());
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    assert!(!module.has_requests(), "opening a channel queues nothing");
}

#[test]
fn an_int_value_that_arrives_as_text_still_converts() {
    // `Convert.ToInt32(requestData["IntValue"])` (470) on a `<string>` member.
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let body = call_body(CHANNEL, "string", "5", "ping");
    let (outcome, drained, _) = post_and_answer(&body, "pong", 7, true);
    assert_eq!(drained.int_value, 5);
    assert!(matches!(
        outcome,
        XmlRpcOutcome::Reply(XmlRpcReply::Answered { int_value: 7, .. })
    ));
    assert_eq!(
        line_of("int-value-from-string"),
        "int-value-from-string | int-value=5 fault=none"
    );
}

#[test]
fn a_padded_i4_is_trimmed_with_the_pins_whitespace_set_and_no_wider() {
    // `XmlRpcRequestDeserializer` trims an `<i4>` and an `<int>` with a narrower
    // set than `str::trim`. Measured on .NET 10.0.15 for linux-x64 against the
    // pin's own `Library/xmlrpc.dll` at `7dbaf74dd6`, over seventeen code points:
    // U+0009, U+000A, U+000C, U+000D and U+0020 each hand over `Int32(5)` and the
    // pin's `Convert.ToInt32` at 470 gives 5; the eleven Unicode spaces U+0085,
    // U+00A0, U+1680, U+2000, U+2007, U+200A, U+2028, U+2029, U+202F, U+205F and
    // U+3000 each throw `FormatException` inside the deserializer and never reach
    // 470; and U+000B throws `XmlException`, because XML 1.0 does not allow it.
    // `char::is_ascii_whitespace` is exactly those five, so `parse_value` trims
    // with the predicate `int32_from_text` already used and the two readers cannot
    // drift apart, while a plain `trim` — `char::is_whitespace`, true for all
    // seventeen — would queue eleven requests the pin refuses.
    //
    // U+000B is in the refusing list for a reason the pin reaches differently: its
    // parser refuses the document, `ferroan_llsd::xml` makes no control-character
    // check so this module does see the text, and the trim does not cover it, so
    // the member is unreadable. Both refuse.
    for pad in [
        "\u{000b}", "\u{0085}", "\u{00a0}", "\u{1680}", "\u{2000}", "\u{2007}", "\u{200a}",
        "\u{2028}", "\u{2029}", "\u{202f}", "\u{205f}", "\u{3000}",
    ] {
        for ty in ["i4", "int"] {
            let module = module_at(9100);
            module
                .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
                .unwrap();
            let body = call_body(CHANNEL, ty, &format!("{pad}5{pad}"), "ping");
            let call = parse_call(body.as_bytes()).unwrap();
            let mut polls = Polls::default();
            assert_eq!(
                module.handle_request(&call, &mut polls.run()).unwrap(),
                XmlRpcOutcome::Threw(Throw::UnreadableMember),
                "an {ty} padded with U+{:04X} is a document the pin refuses",
                pad.chars().next().unwrap() as u32
            );
            assert!(
                !module.has_requests(),
                "and nothing is queued for an U+{:04X} pad",
                pad.chars().next().unwrap() as u32
            );
        }
    }
    // The five the pin does trim still convert on both spellings, so what changed
    // is the set and not a refusal.
    for pad in ["\t", "\n", "\u{000c}", "\r", " "] {
        for ty in ["i4", "int"] {
            let module = module_at(9100);
            module
                .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
                .unwrap();
            let body = call_body(CHANNEL, ty, &format!("{pad}5{pad}"), "ping");
            let call = parse_call(body.as_bytes()).unwrap();
            let mut polls = Polls::default();
            assert_eq!(
                module.handle_request(&call, &mut polls.run()).unwrap(),
                XmlRpcOutcome::Reply(XmlRpcReply::Fault {
                    code: FAULT_CODE,
                    text: FAULT_SCRIPT_TIMEOUT,
                }),
                "an {ty} padded with U+{:04X} gets past 470 and reaches the timeout",
                pad.chars().next().unwrap() as u32
            );
            let drained = module
                .next_completed_request()
                .expect("an ASCII pad queues the request");
            assert_eq!(
                drained.int_value,
                5,
                "an {ty} padded with U+{:04X} converts to 5",
                pad.chars().next().unwrap() as u32
            );
            // The literals, not the constants: an expectation built from the
            // constant it checks moves with it and cannot fail.
            assert_eq!(
                polls.0,
                vec![300; 30],
                "an {ty} padded with U+{:04X} waits the pin's 9000 ms in 300 ms polls",
                pad.chars().next().unwrap() as u32
            );
        }
    }
}

/// The typed children `parse_value` does not convert, pinned on Ferroan's own
/// answer. The pin's `XmlRpcRequestDeserializer` and `XmlRpcResponseDeserializer`
/// ship in `Library/xmlrpc.dll` rather than in the tree, so what a peer other
/// than the pin posts there was measured by running that DLL at `7dbaf74dd6` and
/// is recorded in `docs/found/Q568.md`: `<double>5` hands over `Double(5)` and
/// gives 5, `<double>2.7` gives 3, `<boolean>1` gives 1, and `<i8>`, `<float>`,
/// `<unsignedInt>`, `<nil>` and an unrecognised type name all fall back to
/// `String(5)` and give 5. `parse_value` maps only `<i4>`, `<int>`, `<string>`
/// and `<dateTime.iso8601>`, and answers [`XmlValue::Other`] for the rest, whose
/// `to_int32` is `None`, so this module answers `UnreadableMember` and the
/// transport answers `-32603` where the pin converts.
///
/// The divergence is left in place: the row names neither a reply's member
/// typing nor a peer that is not the pin, no fixture posts any of these children
/// and porting the arms would move every recorded body. What this adds is the
/// pin, so that changing `parse_value`'s typing is red until the decision that
/// allows it exists. `<base64>` and `<boolean>true` are in the list because the
/// outcome agrees and the mechanism does not: the pin throws
/// `InvalidCastException` out of `Convert.ToInt32` at 470 and `FormatException`
/// inside the deserializer, and both arrive here as `UnreadableMember`.
#[test]
fn the_typed_children_the_pin_converts_are_pinned_as_refusals() {
    for (ty, text) in [
        ("double", "5"),
        ("double", "2.7"),
        ("boolean", "1"),
        ("boolean", "true"),
        ("i8", "5"),
        ("float", "5"),
        ("unsignedInt", "5"),
        ("nil", "5"),
        ("base64", "YWJj"),
        ("not-a-type", "5"),
    ] {
        let module = module_at(9100);
        module
            .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
            .unwrap();
        let body = call_body(CHANNEL, ty, text, "ping");
        let call = parse_call(body.as_bytes()).unwrap();
        let mut polls = Polls::default();
        assert_eq!(
            module.handle_request(&call, &mut polls.run()).unwrap(),
            XmlRpcOutcome::Threw(Throw::UnreadableMember),
            "an <{ty}> of {text} is a member this module cannot read"
        );
        assert!(
            !module.has_requests(),
            "and nothing is queued for an <{ty}> of {text}"
        );
    }

    // `<dateTime.iso8601>` is the one child the pin's deserializer refuses and
    // this module converts, in the other direction: `parse_value` maps it to
    // text, so `5` reaches `int32_from_text` and gives 5, while the DLL
    // measurement records that the pin makes it a `DateTime` when the text is a
    // date and throws `FormatException` when it is not, so `<dateTime.iso8601>5`
    // never reaches 470 there.
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let body = call_body(CHANNEL, "dateTime.iso8601", "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();
    let mut polls = Polls::default();
    assert_eq!(
        module.handle_request(&call, &mut polls.run()).unwrap(),
        XmlRpcOutcome::Reply(XmlRpcReply::Fault {
            code: FAULT_CODE,
            text: FAULT_SCRIPT_TIMEOUT,
        }),
        "a <dateTime.iso8601> gets past 470 and reaches the timeout"
    );
    assert_eq!(
        module
            .next_completed_request()
            .expect("the date-time child queues the request")
            .int_value,
        5,
        "and converts to 5, where the pin refuses the document"
    );
}

#[test]
fn an_unknown_channel_faults_before_the_module_reads_the_two_members() {
    // `XMLRPCModule.cs` 468 is `if (m_openChannels.TryGetValue(channel, out
    // rpcChanInfo))` and both member reads are inside it: 470
    // `Convert.ToInt32(requestData["IntValue"])` and 471
    // `(string) requestData["StringValue"]`. The `-1 Invalid channel` fault is the
    // `else` at 510. A post that is therefore both unknown-channel and malformed
    // faults rather than throwing. No recorded case posts the combination:
    // `outcome-unknown-channel` carries a readable `IntValue` (`fault=-1 Invalid
    // channel threw=none bytes=288`) and `outcome-malformed-int-value-not-a-number`
    // carries a known channel (`threw=FormatException bytes=0`), so this order is
    // this row's reading of the pin's source rather than a recording, and
    // `docs/found/Q568.md` says so.
    let unlisted = "00000000-0000-4000-8000-0000000000ee";
    let numeric_string_value = format!(
        "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName>\
         <params><param><value><struct>\
         <member><name>Channel</name><value><string>{unlisted}</string></value></member>\
         <member><name>IntValue</name><value><string>5</string></value></member>\
         <member><name>StringValue</name><value><i4>5</i4></value></member>\
         </struct></value></param></params></methodCall>"
    );
    for (label, body) in [
        (
            "an unreadable IntValue",
            call_body(unlisted, "string", "abc", "ping"),
        ),
        ("a numeric StringValue", numeric_string_value),
    ] {
        let module = module_at(9100);
        module
            .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
            .unwrap();
        let call = parse_call(body.as_bytes()).unwrap();
        let mut polls = Polls::default();
        assert_eq!(
            module.handle_request(&call, &mut polls.run()).unwrap(),
            XmlRpcOutcome::Reply(XmlRpcReply::Fault {
                code: FAULT_CODE,
                text: FAULT_INVALID_CHANNEL,
            }),
            "{label} on an unlisted channel faults Invalid channel, because 468 gates 470 and 471"
        );
        assert!(
            !module.has_requests(),
            "{label}: an unknown channel queues nothing"
        );
        assert!(
            polls.0.is_empty(),
            "{label}: the fault is answered before the wait loop, so it never polls"
        );
    }
}

#[test]
fn a_reply_that_matches_nothing_warns_and_changes_nothing() {
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let unknown_channel = uuid_str("00000000-0000-4000-8000-0000000000ee");
    let unknown_message = uuid_str("00000000-0000-4000-8000-0000000000ef");

    // A reply whose channel and message id are both unknown.
    assert_eq!(
        module
            .remote_data_reply(
                &unknown_channel.to_string(),
                &unknown_message.to_string(),
                "pong",
                7
            )
            .unwrap(),
        ReplyMatch::NotFound
    );
    // A zero message id scans the channel, so an unknown channel misses too.
    assert_eq!(
        module
            .remote_data_reply(
                &unknown_channel.to_string(),
                &Uuid::nil().to_string(),
                "pong",
                7
            )
            .unwrap(),
        ReplyMatch::NotFound
    );
    let recorded = line_of("reply-not-found");
    let warnings = recorded.matches(NOT_FOUND_WARNING).count();
    assert_eq!(warnings, 2, "{}", recorded);
    assert!(recorded.contains("logs=Warning"), "{recorded}");
    assert_eq!(
        NOT_FOUND_WARNING,
        "[XML RPC MODULE]: Channel or message_id not found"
    );
}

#[test]
fn a_reply_with_an_unreadable_key_throws_rather_than_warns() {
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    // `new UUID(message_id)` (281) then `new UUID(channel)` (282): the pin's
    // constructor throws, so the warning at 306 is never reached.
    assert_eq!(
        module
            .remote_data_reply("not-a-uuid", "also-not-a-uuid", "pong", 7)
            .unwrap_err(),
        ReplyError::BadKey
    );
    assert_eq!(
        line_of("reply-garbage-keys"),
        "reply-garbage-keys | threw=FormatException logs=none"
    );
    // A message id the constructor accepts but that matches nothing still
    // warns, which is what separates the two paths.
    assert_eq!(
        module
            .remote_data_reply(
                &uuid_str("00000000-0000-4000-8000-0000000000ee").to_string(),
                &uuid_str("00000000-0000-4000-8000-0000000000ef").to_string(),
                "pong",
                7
            )
            .unwrap(),
        ReplyMatch::NotFound
    );
}

#[test]
fn removing_an_unknown_completed_request_reports_the_pin_error() {
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    // The oracle answers one request and then removes an id it never saw, so
    // `m_rpcPending` is empty and `hasRequests` is false on both sides.
    let (outcome, _, _) = post_and_answer(&request_body(CHANNEL, "5", "ping"), "pong", 7, true);
    assert!(matches!(
        outcome,
        XmlRpcOutcome::Reply(XmlRpcReply::Answered { .. })
    ));
    assert_eq!(
        module.remove_completed_request(uuid_str("00000000-0000-4000-8000-0000000000fe")),
        RemoveOutcome::Unknown
    );
    let recorded = line_of("queue-remove-completed-unknown");
    assert!(recorded.contains("has-requests-before=False"), "{recorded}");
    assert!(recorded.contains("drained=True"), "{recorded}");
    assert!(recorded.contains("logs=Error"), "{recorded}");
    assert!(recorded.contains(REMOVE_COMPLETED_WARNING), "{recorded}");
    assert_eq!(
        REMOVE_COMPLETED_WARNING,
        "[XML RPC MODULE]: UNABLE TO REMOVE COMPLETED REQUEST"
    );
}

/// The branch a script actually reaches after draining. `GetNextCompletedRequest`
/// (340-363) removes the request from `m_rpcPending` and adds it to
/// `m_rpcPendingResponses` under the lock, and the pin's own comment at 336-338
/// says so: "the request is moved to the awaiting-reply list here, under the
/// lock, and no other pump can take it as well. RemoveCompletedRequest afterwards
/// has nothing left to do." So `RemoveCompletedRequest` (365-380) misses the
/// first branch, and its `else if (!m_rpcPendingResponses.ContainsKey(id))` at
/// 375 is false, which skips the `LogError` at 377 — the pin is silent, and
/// `AlreadyAwaiting` is that silence.
///
/// `Moved` is the branch before it and no caller can reach it: the only way to
/// learn a message id is a successful drain, and a drain is what moves the
/// entry. The pin has the same unreachable branch, for the same reason.
#[test]
fn a_request_the_script_already_took_is_awaiting_rather_than_moved() {
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let body = request_body(CHANNEL, "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();
    module.handle_request(&call, &mut |_| {}).unwrap();

    let drained = module
        .next_completed_request()
        .expect("the post queued and the drain took it");
    assert_eq!(
        module.remove_completed_request(drained.message),
        RemoveOutcome::AlreadyAwaiting,
        "the drain moved the entry, so the pin's `else if` at 375 is false"
    );
    assert_eq!(
        module.remove_completed_request(drained.message),
        RemoveOutcome::AlreadyAwaiting,
        "a second call takes the same silent branch, as the pin's does"
    );
    assert_eq!(
        module.remove_completed_request(uuid_str("00000000-0000-4000-8000-0000000000fe")),
        RemoveOutcome::Unknown,
        "an id the module never saw is the one branch that logs"
    );
    // The entry is still retained, which is the leak TB292 records: nothing
    // removed it here, and only a reply matched by message id would have.
    assert!(
        !module.has_requests(),
        "the queue is empty, which says nothing about the retained entry"
    );
}

/// A channel-matched reply scans `m_rpcPendingResponses` and keeps going, so
/// the entry it answers is the **last** one on that channel rather than the
/// first. Two requests share one channel here, which is the only way the
/// difference is observable.
///
/// The second handler drives the drain and the reply from inside its own `wait`
/// closure, as `post_and_answer` does, so no assertion here depends on a wall
/// clock: driving them from the main thread instead would leave the reply to
/// land inside whichever handler's thirty-millisecond budget was still open,
/// and a host busy enough to delay the main thread past the second handler's
/// budget would time both out and fail `two requests timed out`.
#[test]
fn a_channel_matched_reply_takes_the_last_request_on_the_channel() {
    let module = std::sync::Arc::new(module_at(9100));
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let (gate_tx, gate_rx) = std::sync::mpsc::channel();
    let spawn = |body: String, tag: &'static str, pump: bool| {
        let module = std::sync::Arc::clone(&module);
        let sender = tx.clone();
        // The first poll announces that this request is queued and the handler
        // is inside the wait loop. Gating on that rather than sleeping keeps
        // the queue order the order the two were posted, which is the order the
        // pump below drains in.
        let mut gate = Some(gate_tx.clone());
        std::thread::spawn(move || {
            let call = parse_call(body.as_bytes()).unwrap();
            // One millisecond per poll, as in `post_and_answer`.
            let mut pumped: Option<(Vec<Option<String>>, ReplyMatch)> = None;
            let outcome = module
                .handle_request(&call, &mut |_: i64| {
                    if let Some(gate) = gate.take() {
                        let _ = gate.send(tag);
                    }
                    // The reply is driven from inside the handler that is
                    // waiting for it, for the reason `post_and_answer` gives:
                    // nothing here depends on a wall clock. The gate has
                    // already put both requests in `m_rpcPending`, so the pump
                    // takes alpha then beta and the channel-matched reply
                    // answers the last of the two. The other one is never
                    // marked processed, so it runs out its own thirty polls
                    // whichever way the two threads are scheduled.
                    if pump && pumped.is_none() {
                        let alpha = module.next_completed_request().map(|r| r.string_value);
                        let beta = module.next_completed_request().map(|r| r.string_value);
                        let matched = module
                            .remote_data_reply(CHANNEL, &Uuid::nil().to_string(), "pong", 7)
                            .unwrap();
                        pumped = Some((vec![alpha, beta], matched));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                })
                .unwrap();
            let _ = sender.send((tag, outcome, pumped));
        })
    };

    let first = spawn(request_body(CHANNEL, "1", "alpha"), "first", false);
    assert_eq!(
        gate_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        "first"
    );
    let second = spawn(request_body(CHANNEL, "2", "beta"), "second", true);
    assert_eq!(
        gate_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        "second"
    );

    let mut answered = None;
    let mut timed_out = None;
    let mut pumped = None;
    for _ in 0..2 {
        let (tag, outcome, record) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        if let Some(record) = record {
            assert!(pumped.is_none(), "two handlers drove a reply");
            pumped = Some((tag, record));
        }
        match outcome {
            XmlRpcOutcome::Reply(XmlRpcReply::Answered {
                string_value,
                int_value,
            }) => {
                assert_eq!(string_value, "pong");
                assert_eq!(int_value, 7);
                assert!(answered.is_none(), "two requests answered");
                answered = Some(tag);
            }
            XmlRpcOutcome::Reply(XmlRpcReply::Fault { code, text }) => {
                assert_eq!(code, FAULT_CODE);
                assert_eq!(text, FAULT_SCRIPT_TIMEOUT);
                assert!(timed_out.is_none(), "two requests timed out");
                timed_out = Some(tag);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }
    let (pump_tag, (drained, matched)) = pumped.expect("the second handler drove the reply");
    assert_eq!(pump_tag, "second", "only the second handler drives a reply");
    assert_eq!(
        drained,
        vec![Some("alpha".to_string()), Some("beta".to_string())],
        "`m_rpcPending` is drained in insertion order, so the channel holds alpha then beta"
    );
    assert_eq!(matched, ReplyMatch::Matched);
    assert_eq!(
        answered,
        Some("second"),
        "the scan must take the last match"
    );
    assert_eq!(timed_out, Some("first"));
    first.join().unwrap();
    second.join().unwrap();
}

/// Nothing drains `m_rpcPendingResponses` except a reply matched by message id,
/// so a reply whose message id is zero retains the entry it answered: the removal
/// at 302 is `Remove(message_key)` and in that branch `message_key` is
/// `UUID.Zero` (TB292's second path). The pin retains it without a cap; Ferroan
/// counts both dictionaries and refuses a new post past `PENDING_CAP`.
///
/// These are the entries the cap must keep refusing on. Each is answered before
/// its handler's wait loop expires, so `handle_request` never marks it given up
/// and the eviction pass leaves it: a reply a script has already been given is
/// retained work, not a fault the module has moved past. The expired half is what
/// the pass reclaims, and the two tests below cover that.
#[test]
fn the_retained_requests_are_bounded() {
    assert_eq!(
        PENDING_CAP, 4_096,
        "`docs/LIMITS.md` records `xmlrpc.pending` at 4,096 retained requests"
    );
    let _pending = pending_tests();
    let id = ferroan_diag::XMLRPC_PENDING;
    let refused = refuse_hits(id);
    let dropped = drop_hits(id);
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let body = request_body(CHANNEL, "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();

    for index in 0..PENDING_CAP {
        // Queue the request, let a pump take it and answer it by channel, which
        // is what leaves it behind. Answering from inside the wait closure rather
        // than from a pump thread is what `post_and_answer` does and for the same
        // reason: `handle_request` releases the state lock before it waits, so the
        // closure holds no lock the drain or the reply needs, and nothing here
        // races the wall clock.
        let outcome = module
            .handle_request(&call, &mut |_| {
                let Some(request) = module.next_completed_request() else {
                    return;
                };
                module
                    .remote_data_reply(
                        &request.channel.to_string(),
                        &Uuid::nil().to_string(),
                        "pong",
                        7,
                    )
                    .unwrap();
            })
            .unwrap();
        assert_eq!(
            outcome,
            XmlRpcOutcome::Reply(XmlRpcReply::Answered {
                string_value: "pong".to_owned(),
                int_value: 7,
            }),
            "request {index} should have been answered by channel"
        );
    }

    // The queue is empty again, but every answered request is retained, so the
    // next post is refused. Bounding `m_rpcPending` alone would let this through,
    // which is the whole point of counting both.
    assert!(
        !module.has_requests(),
        "`has_requests` answers for the queue alone, as the pin's does"
    );
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap_err(),
        Bound::Pending
    );
    assert_eq!(refuse_hits(id), refused + 1, "the refusal reports {id}");
    assert_eq!(
        drop_hits(id),
        dropped,
        "an entry a script has been answered is not reclaimed"
    );
    assert_eq!(
        module.remove_completed_request(uuid_str("00000000-0000-4000-8000-0000000000fe")),
        RemoveOutcome::Unknown,
        "an id the module never saw is still the pin's own error"
    );
}

/// `xmlrpc.pending` is not a permanent refusal. A post that arrives while no
/// script engine pumps is itself a retained entry, and every one of them ends at
/// the `Script timeout` fault the row names as a normal outcome, so a cap with no
/// eviction pass would leave `llRemoteData` refusing every post for the life of
/// the module once 4,096 had accumulated. The entries whose handler has given up
/// are reclaimed instead, each reported as a `drop` on the same limit id, and the
/// post that found the cap full is accepted. Both dictionaries are covered, in two
/// phases: the queue, which is the state until P4.G5.1 lands, and
/// `m_rpcPendingResponses`, which nothing drains at all (TB292).
#[test]
fn the_cap_reclaims_the_entries_whose_handler_has_given_up() {
    let _pending = pending_tests();
    let id = ferroan_diag::XMLRPC_PENDING;
    let refused = refuse_hits(id);
    let dropped = drop_hits(id);
    let module = module_at(9101);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let body = request_body(CHANNEL, "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();
    let timeout = XmlRpcOutcome::Reply(XmlRpcReply::Fault {
        code: FAULT_CODE,
        text: FAULT_SCRIPT_TIMEOUT,
    });

    // Phase one is the state the review names and the one nothing drains yet: no
    // script engine pumps until P4.G5.1 lands, so every post is queued, every
    // handler runs its wait loop to the `Script timeout` fault, and every entry is
    // retained in `m_rpcPending` with its handler gone. The wait closure does
    // nothing, so filling costs thirty no-op polls per request rather than thirty
    // milliseconds.
    for index in 0..PENDING_CAP {
        assert_eq!(
            module.handle_request(&call, &mut |_| {}).unwrap(),
            timeout,
            "request {index} should have timed out"
        );
    }
    assert!(
        module.has_requests(),
        "the queue is full, which is the state until P4.G5.1 lands"
    );
    assert_eq!(refuse_hits(id), refused, "filling the cap refuses nothing");
    assert_eq!(drop_hits(id), dropped, "filling the cap reclaims nothing");

    // The next post finds the cap full and is accepted: every retained entry is
    // one its handler has already faulted, so all of them go.
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap(),
        timeout,
        "a post past the cap is accepted once the expired entries go"
    );
    assert_eq!(
        drop_hits(id),
        dropped + PENDING_CAP as u64,
        "every reclaimed entry reports {id}"
    );
    assert_eq!(
        refuse_hits(id),
        refused,
        "a cap the pass emptied is not a refusal"
    );

    // Recovery is not a one-off. The entry the accepted post left is itself
    // expired, so the next post is accepted below the cap and reclaims nothing.
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap(),
        timeout,
        "the post after a reclaim is accepted too"
    );
    assert_eq!(
        drop_hits(id),
        dropped + PENDING_CAP as u64,
        "a post below the cap reclaims nothing"
    );
    assert_eq!(refuse_hits(id), refused, "and refuses nothing");

    // Phase two reaches the same cap through `m_rpcPendingResponses` alone, the
    // half nothing drains at all (TB292): a pump takes each request out of the
    // queue and its handler faults, so the entry is retained in the second
    // dictionary. A fresh module, so the accounting is the phase one one.
    let module = module_at(9107);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let after_first = drop_hits(id);
    for index in 0..PENDING_CAP {
        assert_eq!(
            module.handle_request(&call, &mut |_| {}).unwrap(),
            timeout,
            "drained request {index} should have timed out"
        );
        assert!(
            module.next_completed_request().is_some(),
            "drain {index} should have moved the request out of the queue"
        );
    }
    assert!(
        !module.has_requests(),
        "the queue is drained, so the cap is reached through `m_rpcPendingResponses` alone"
    );
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap(),
        timeout,
        "a post past the cap is accepted through the second dictionary too"
    );
    assert_eq!(
        drop_hits(id),
        after_first + PENDING_CAP as u64,
        "the second dictionary's expired entries are reclaimed as well"
    );
    assert_eq!(refuse_hits(id), refused, "and nothing is refused");
}

/// The test fills the pending cap with one open channel per retained entry, so
/// the channel cap has to reach the pending cap. A const, because a channel cap
/// lowered below it should fail the build rather than the run.
const _: () = assert!(PENDING_CAP <= CHANNEL_CAP);

/// The pass takes the entries whose handler has given up and leaves every other
/// retained entry where it was, which is the part of this change that could cost
/// a script its reply. Both halves of the cap are filled at once — half answered
/// by channel and retained, half expired — so the post that finds the cap full
/// reclaims exactly the expired half and is accepted, and every answered channel
/// is still matchable afterwards while every expired one is not.
///
/// One channel per entry, so "still matchable" names an entry rather than the
/// last one on a shared channel. The order the survivors keep is `Vec::retain`'s
/// own guarantee; the two scans that read that order are `pump-drains-in-reverse-order`
/// and `a_channel_matched_reply_takes_the_last_request_on_the_channel`, neither of
/// which this change touches.
#[test]
fn the_cap_reclaims_only_the_entries_no_handler_is_waiting_on() {
    let _pending = pending_tests();
    let id = ferroan_diag::XMLRPC_PENDING;
    let refused = refuse_hits(id);
    let dropped = drop_hits(id);
    let live = PENDING_CAP / 2;
    let expired = PENDING_CAP - live;
    let channels: Vec<Uuid> = (0..PENDING_CAP as u32).map(channel_of).collect();
    let module = module_at(9102);
    for (index, channel) in channels.iter().enumerate() {
        module
            .open_channel(10 + index as u32, item_of(index as u32), *channel)
            .unwrap_or_else(|error| panic!("open channel {index}: {error:?}"));
    }
    let timeout = XmlRpcOutcome::Reply(XmlRpcReply::Fault {
        code: FAULT_CODE,
        text: FAULT_SCRIPT_TIMEOUT,
    });

    for (index, channel) in channels.iter().enumerate() {
        let body = request_body(&channel.to_string(), "5", "ping");
        let call = parse_call(body.as_bytes()).unwrap();
        if index < live {
            let outcome = module
                .handle_request(&call, &mut |_| {
                    let Some(request) = module.next_completed_request() else {
                        return;
                    };
                    module
                        .remote_data_reply(
                            &request.channel.to_string(),
                            &Uuid::nil().to_string(),
                            "pong",
                            7,
                        )
                        .unwrap();
                })
                .unwrap();
            assert_eq!(
                outcome,
                XmlRpcOutcome::Reply(XmlRpcReply::Answered {
                    string_value: "pong".to_owned(),
                    int_value: 7,
                }),
                "answered request {index}"
            );
        } else {
            assert_eq!(
                module.handle_request(&call, &mut |_| {}).unwrap(),
                timeout,
                "expired request {index}"
            );
            assert!(module.next_completed_request().is_some(), "drain {index}");
        }
    }

    let body = request_body(&channels[0].to_string(), "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap(),
        timeout,
        "a post that finds the cap full is accepted once the expired half goes"
    );
    assert_eq!(
        drop_hits(id),
        dropped + expired as u64,
        "exactly the expired half is reclaimed, and each entry reports {id}"
    );
    assert_eq!(refuse_hits(id), refused, "and nothing is refused");

    for (index, channel) in channels.iter().enumerate().take(live) {
        assert_eq!(
            module.remote_data_reply(&channel.to_string(), &Uuid::nil().to_string(), "again", 1,),
            Ok(ReplyMatch::Matched),
            "answered channel {index} must still be retained"
        );
    }
    for (index, channel) in channels.iter().enumerate().skip(live) {
        assert_eq!(
            module.remote_data_reply(&channel.to_string(), &Uuid::nil().to_string(), "again", 1,),
            Ok(ReplyMatch::NotFound),
            "expired channel {index} must have been reclaimed"
        );
    }
}

// ------------------------------------------------------------------- bounds

/// A distinct item id, so the channel test can fill the map with items rather
/// than reopen one.
fn item_of(index: u32) -> Uuid {
    Uuid::from_fields(index, 0x4000, 0x8000, &[0; 8])
}

/// A distinct channel key, never equal to `item_of` at the same index, so the
/// pending-cap test can give every retained entry a channel of its own and name
/// the ones the eviction pass took.
fn channel_of(index: u32) -> Uuid {
    Uuid::from_fields(index, 0x4000, 0x8000, &[0x51; 8])
}

/// The readouts of one limit id and action, counted from the diag metrics, the
/// way the snapshot tests in `ferroan-scripting` count them. Each bound test
/// below counts one id and one action and no other, so the counts cannot race a
/// sibling test's. Two tests drive `xmlrpc.pending` and they count different
/// actions — `refuse` for the post a full collection turns away, `drop` for an
/// entry the full collection reclaimed — so neither reads the other's counter.
fn action_hits(id: &str, action: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The refusals one limit id reports.
fn refuse_hits(id: &str) -> u64 {
    action_hits(id, "refuse")
}

/// The entries one limit id reclaimed instead of refusing a new one.
fn drop_hits(id: &str) -> u64 {
    action_hits(id, "drop")
}

/// The three tests that drive `xmlrpc.pending` all read the diag counters, and
/// those counters are process-global while cargo runs one binary's tests in
/// parallel: a sibling's reclaim or refusal lands inside another's delta, which
/// is how this guard came to be. Each takes it for the length of its test, so the
/// three run in sequence and every other bound test — each of which counts an id
/// no sibling drives — is unaffected.
static PENDING_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn pending_tests() -> std::sync::MutexGuard<'static, ()> {
    PENDING_TESTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// A `methodCall` whose whole body is exactly `total` bytes. The padding is in
/// the method name, which no bound charges, so the body charge is the only one
/// in play.
fn call_body_of_len(total: usize) -> Vec<u8> {
    const HEAD: &str = "<methodCall><methodName>";
    const TAIL: &str = "</methodName></methodCall>";
    assert!(
        total > HEAD.len() + TAIL.len(),
        "a body of at least the frame"
    );
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(HEAD.as_bytes());
    out.extend(std::iter::repeat_n(b'a', total - HEAD.len() - TAIL.len()));
    out.extend_from_slice(TAIL.as_bytes());
    assert_eq!(out.len(), total);
    out
}

/// A `methodResponse` whose whole body is exactly `total` bytes: three members
/// whose value texts split the padding, each well under `VALUE_BYTE_CAP`, so a
/// refusal here is the body charge and not the value charge.
fn reply_body_of_len(total: usize) -> Vec<u8> {
    const HEAD: &[u8] = b"<methodResponse><params><param><value><struct>";
    const TAIL: &[u8] = b"</struct></value></param></params></methodResponse>";
    const NAMES: [&str; 3] = ["Channel", "IntValue", "StringValue"];
    const FRAME: &[u8] = b"<member><name></name><value></value></member>";
    let frame = HEAD.len()
        + TAIL.len()
        + NAMES.iter().map(|name| name.len()).sum::<usize>()
        + NAMES.len() * FRAME.len();
    assert!(total > frame, "a reply body of at least {frame} bytes");
    let texts = total - frame;
    let share = texts / NAMES.len();
    assert!(
        share <= VALUE_BYTE_CAP,
        "each value text must stay under the value cap, got {share}"
    );
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(HEAD);
    for (index, name) in NAMES.iter().enumerate() {
        out.extend_from_slice(b"<member><name>");
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b"</name><value>");
        let last = index + 1 == NAMES.len();
        let text = if last { texts - share * index } else { share };
        out.extend(std::iter::repeat_n(b'0', text));
        out.extend_from_slice(b"</value></member>");
    }
    out.extend_from_slice(TAIL);
    assert_eq!(out.len(), total);
    out
}

/// A `methodCall` whose first parameter struct holds one member, so a member
/// name and a member value can be charged separately.
fn one_member_call(name: &str, value: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName>\
         <params><param><value><struct>\
         <member><name>{name}</name><value><string>{value}</string></value></member>\
         </struct></value></param></params></methodCall>"
    )
}

/// `xmlrpc.body-bytes`: the two inbound documents are charged whole, before
/// either is parsed, and the cap is one the document may reach.
#[test]
fn the_two_inbound_bodies_are_charged_before_they_are_parsed() {
    assert_eq!(
        BODY_BYTE_CAP, 16_384,
        "`docs/LIMITS.md` records `xmlrpc.body-bytes` at 16,384 bytes"
    );
    let id = ferroan_diag::XMLRPC_BODY_BYTES;
    let before = refuse_hits(id);

    // A body at the cap parses: the charge is `len <= cap`, not `len < cap`.
    let call = call_body_of_len(BODY_BYTE_CAP);
    let parsed = parse_call(&call).expect("a body at the cap parses");
    assert!(
        !parsed.method.is_empty() && parsed.method.chars().all(|ch| ch == 'a'),
        "the padding is the method name, which no bound charges"
    );
    assert!(parsed.param.is_none(), "the frame carries no params");

    assert_eq!(
        parse_call(&call_body_of_len(BODY_BYTE_CAP + 1)).unwrap_err(),
        XmlRpcError::Bound(Bound::Body),
        "one byte past the cap refuses the whole body"
    );
    assert_eq!(refuse_hits(id), before + 1, "the refusal reports {id}");

    let reply = reply_body_of_len(BODY_BYTE_CAP);
    let members = parse_reply_members(&reply).expect("a body at the cap parses");
    assert_eq!(members.len(), 3);
    assert!(
        members.iter().all(
            |(_, value)| matches!(value, XmlValue::Text(text) if text.len() <= VALUE_BYTE_CAP)
        ),
        "every value text stays under the value cap, so the body is what is charged"
    );

    assert_eq!(
        parse_reply_members(&reply_body_of_len(BODY_BYTE_CAP + 1)).unwrap_err(),
        XmlRpcError::Bound(Bound::Body),
        "the reply is charged the same way"
    );
    assert_eq!(refuse_hits(id), before + 2, "each refusal reports {id}");
}

/// `xmlrpc.value-bytes`: every string the module keeps is charged before it
/// keeps it — a member name, a member value, and the three texts
/// `RemoteDataReply` and `llSendRemoteData` take from outside — and the charge
/// comes before the UUID constructors and before the URL filter.
#[test]
fn the_strings_the_module_keeps_are_charged() {
    assert_eq!(
        VALUE_BYTE_CAP, 8_192,
        "`docs/LIMITS.md` records `xmlrpc.value-bytes` at 8,192 bytes"
    );
    let id = ferroan_diag::XMLRPC_VALUE_BYTES;
    let before = refuse_hits(id);
    let over = "x".repeat(VALUE_BYTE_CAP + 1);

    // A member name, charged first and with the body still under the body cap,
    // so only this bound can refuse.
    let name = one_member_call(&over, "ping");
    assert!(
        name.len() < BODY_BYTE_CAP,
        "the body must stay under the body cap to isolate this bound"
    );
    assert_eq!(
        parse_call(name.as_bytes()).unwrap_err(),
        XmlRpcError::Bound(Bound::Value)
    );
    assert_eq!(refuse_hits(id), before + 1, "the name reports {id}");

    // A member value text. A name at the cap with an empty value parses, and
    // so does a value at the cap: the charge is `len <= cap`.
    let at = one_member_call(&"n".repeat(VALUE_BYTE_CAP), "");
    assert_eq!(
        parse_call(at.as_bytes())
            .unwrap()
            .param
            .expect("a struct")
            .len(),
        1
    );
    let at = one_member_call("Channel", &over[..VALUE_BYTE_CAP]);
    assert_eq!(
        parse_call(at.as_bytes())
            .unwrap()
            .param
            .expect("a struct")
            .len(),
        1
    );
    assert_eq!(
        parse_call(one_member_call("Channel", &over).as_bytes()).unwrap_err(),
        XmlRpcError::Bound(Bound::Value)
    );
    assert_eq!(refuse_hits(id), before + 2, "the value text reports {id}");
    // `parse_reply_members` charges its members through the same `read_members`.
    let reply = format!(
        "<methodResponse><params><param><value><struct>\
         <member><name>StringValue</name><value><string>{over}</string></value></member>\
         </struct></value></param></params></methodResponse>"
    );
    assert_eq!(
        parse_reply_members(reply.as_bytes()).unwrap_err(),
        XmlRpcError::Bound(Bound::Value)
    );
    assert_eq!(refuse_hits(id), before + 3);

    // A reply's channel, message id and `Sdata`, charged in that order before
    // either UUID is constructed.
    let module = module_at(9101);
    let zero = "00000000-0000-4000-8000-000000000000";
    for (channel, message_id, sdata) in [
        (over.as_str(), zero, "ping"),
        (CHANNEL, &over, "ping"),
        (CHANNEL, zero, &over),
    ] {
        assert_eq!(
            module
                .remote_data_reply(channel, message_id, sdata, 1)
                .unwrap_err(),
            ReplyError::Bound(Bound::Value)
        );
    }
    assert_eq!(refuse_hits(id), before + 6, "all three texts report {id}");

    // `llSendRemoteData` charges the channel, the destination and the `Sdata`
    // before the filter runs, so a long `Sdata` refuses even at a destination
    // the filter would have refused and the transport never runs.
    let mut sent = 0usize;
    for (channel, dest, sdata) in [
        (over.as_str(), "http://example.invalid/rpc", "ping"),
        (CHANNEL, &over, "ping"),
        (CHANNEL, "http://10.0.0.1/rpc", &over),
    ] {
        let id_out = module.send_remote_data(
            1,
            uuid_str(ITEM),
            channel,
            dest,
            3,
            sdata,
            &Default::default(),
            &mut |_| {
                sent += 1;
                unreachable!("a refused text must not reach the transport")
            },
        );
        assert_eq!(id_out.unwrap_err(), Bound::Value);
    }
    assert_eq!(sent, 0);
    assert_eq!(refuse_hits(id), before + 9, "all three report {id}");
}

/// `xmlrpc.channels`: the cap counts open channels, which is one entry per
/// item, so reopening an item is not charged.
#[test]
fn the_channel_map_is_bounded() {
    assert_eq!(
        CHANNEL_CAP, 4_096,
        "`docs/LIMITS.md` records `xmlrpc.channels` at 4,096 open channels"
    );
    let id = ferroan_diag::XMLRPC_CHANNELS;
    let module = module_at(9102);
    let before = refuse_hits(id);

    let first = module
        .open_channel(11, item_of(1), Uuid::nil())
        .expect("the first channel opens");
    assert_ne!(first, Uuid::nil(), "a nil proposal draws a random channel");

    for index in 2..=(CHANNEL_CAP as u32) {
        let channel = module
            .open_channel(11, item_of(index), Uuid::nil())
            .unwrap_or_else(|error| panic!("channel {index}: {error:?}"));
        assert_ne!(channel, Uuid::nil());
    }
    assert_eq!(refuse_hits(id), before, "the cap-th open is not refused");

    // A second open for an item already open returns the first channel and is
    // charged nothing, so the map is full of items, not of opens.
    assert_eq!(
        module
            .open_channel(11, item_of(1), Uuid::nil())
            .expect("a reopen returns the first channel"),
        first
    );
    assert_eq!(refuse_hits(id), before, "the reopen reports nothing");

    assert_eq!(
        module
            .open_channel(11, item_of(CHANNEL_CAP as u32 + 1), Uuid::nil())
            .unwrap_err(),
        Bound::Channels
    );
    assert_eq!(refuse_hits(id), before + 1, "the refusal reports {id}");

    // Closing a channel frees its slot, so the next open is not refused.
    // `CloseXMLRPCChannel` (201-210) removes by channel id; the pin's
    // `DeleteChannels` does not, which is TB291.
    module.close_channel(first);
    let opened = module
        .open_channel(11, item_of(CHANNEL_CAP as u32 + 1), Uuid::nil())
        .expect("the close freed a slot");
    assert_ne!(opened, Uuid::nil());
    assert_eq!(
        refuse_hits(id),
        before + 1,
        "the freed open reports nothing"
    );
}

/// `xmlrpc.outbound`: `m_pendingSRDResponses` is bounded too, and an entry stays
/// there until the script side drains it, so the cap counts undrained sends.
#[test]
fn the_outbound_list_is_bounded() {
    assert_eq!(
        OUTBOUND_CAP, 4_096,
        "`docs/LIMITS.md` records `xmlrpc.outbound` at 4,096 pending sends"
    );
    let id = ferroan_diag::XMLRPC_OUTBOUND;
    let module = module_at(9103);
    let before = refuse_hits(id);
    let mut send = |_: OutboundCall| -> OutboundResult { OutboundResult::Members(Vec::new()) };

    for index in 0..OUTBOUND_CAP {
        let sent = module
            .send_remote_data(
                1,
                uuid_str(ITEM),
                CHANNEL,
                "http://example.invalid/rpc",
                3,
                "ping",
                &Default::default(),
                &mut send,
            )
            .unwrap_or_else(|error| panic!("send {index}: {error:?}"));
        assert_ne!(sent, Uuid::nil(), "an allowed destination gets an id");
    }
    assert_eq!(refuse_hits(id), before, "the cap-th send is not refused");

    assert_eq!(
        module
            .send_remote_data(
                1,
                uuid_str(ITEM),
                CHANNEL,
                "http://example.invalid/rpc",
                3,
                "ping",
                &Default::default(),
                &mut send,
            )
            .unwrap_err(),
        Bound::Outbound
    );
    assert_eq!(refuse_hits(id), before + 1, "the refusal reports {id}");

    // A disallowed destination answers the zero UUID and is charged nothing, so
    // a full list does not turn a refused destination into a refusal.
    assert_eq!(
        module
            .send_remote_data(
                1,
                uuid_str(ITEM),
                CHANNEL,
                "http://10.0.0.1/rpc",
                3,
                "ping",
                &Default::default(),
                &mut |_| unreachable!("a refused destination must not be sent"),
            )
            .unwrap(),
        Uuid::nil()
    );
    assert_eq!(refuse_hits(id), before + 1, "the refusal reports nothing");

    // Draining one frees a slot, and the next send is not refused.
    assert!(module.next_completed_send().is_some(), "a send completed");
    assert_ne!(
        module
            .send_remote_data(
                1,
                uuid_str(ITEM),
                CHANNEL,
                "http://example.invalid/rpc",
                3,
                "ping",
                &Default::default(),
                &mut send,
            )
            .expect("the drain freed a slot"),
        Uuid::nil()
    );
    assert_eq!(
        refuse_hits(id),
        before + 1,
        "the freed send reports nothing"
    );
}

// ---------------------------------------------------------------- outbound

#[test]
fn a_refused_destination_answers_the_zero_uuid() {
    // The five recorded refusals, and the ftp and unregistered-scheme ones
    // whatever the scheme: `Uri.TryCreate` accepts every absolute URI and
    // `CheckAllowed` judges `url.Host` for all of them, so `ftp://127.0.0.1/x`
    // answers `UUID.Zero` like an http one
    // (`send-refused-ftp-loopback`), and so does `x+y-z.w://127.0.0.1/x`,
    // whose scheme carries the other characters RFC 3986 permits
    // (`send-refused-unregistered-scheme`, measured: a narrower grammar would
    // answer `None` here and the send would go out unfiltered).
    for (case, dest) in [
        ("send-refused-private", "http://10.0.0.1/rpc"),
        ("send-refused-loopback", "http://127.0.0.1:9/rpc"),
        (
            "send-refused-metadata",
            "http://169.254.169.254/latest/meta-data/",
        ),
        ("send-refused-ftp-loopback", "ftp://127.0.0.1/x"),
        ("send-refused-unregistered-scheme", "x+y-z.w://127.0.0.1/x"),
    ] {
        let module = module_at(9100);
        let mut sent = 0usize;
        let id = module
            .send_remote_data(
                1,
                uuid_str(ITEM),
                CHANNEL,
                dest,
                3,
                "ping",
                &Default::default(),
                &mut |_| {
                    sent += 1;
                    unreachable!("a refused destination must not be sent")
                },
            )
            .unwrap();
        assert_eq!(id, Uuid::nil(), "{case}");
        assert_eq!(sent, 0, "{case}");
        assert_eq!(module.next_completed_send(), None, "{case}");
        let recorded = line_of(case);
        assert!(recorded.contains("id-zero=True"), "{case}: {recorded}");
        assert!(recorded.contains("sent=0"), "{case}: {recorded}");
        assert!(recorded.contains("drained=False"), "{case}: {recorded}");
    }
}

/// The outbound lifecycle the pin records: a fault reply answers `Sdata` and
/// `Idata`, a destination nothing listens on leaves the exception in `Sdata`
/// and `Idata` untouched, and `CancelSRDRequests` then
/// `RemoveCompletedSRDRequest` leave nothing behind and log nothing.
#[test]
fn the_outbound_lifecycle_matches_the_pin() {
    let item = uuid_str(ITEM);
    let pong = || {
        OutboundResult::Members(vec![
            ("StringValue".to_owned(), XmlValue::Text("pong".to_owned())),
            ("IntValue".to_owned(), XmlValue::Number(7)),
        ])
    };
    let mut send = |_: OutboundCall| pong();

    // `SendRemoteDataRequest.SendRequest` (772-779) reads a fault reply into the
    // same two fields as an ordinary one, in the same order.
    let module = module_at(9100);
    let id = module
        .send_remote_data(
            1,
            item,
            CHANNEL,
            "http://example.invalid/rpc",
            3,
            "ping",
            &Default::default(),
            &mut |_| {
                OutboundResult::Members(vec![
                    ("faultCode".to_owned(), XmlValue::Number(-1)),
                    ("faultString".to_owned(), XmlValue::Text("boom".to_owned())),
                ])
            },
        )
        .unwrap();
    let done = module.next_completed_send().expect("the send finished");
    assert_eq!(done.id, id);
    assert!(done.finished);
    assert_eq!(done.sdata, "boom");
    assert_eq!(done.idata, -1);
    let recorded = line_of("send-fault-reply");
    assert!(recorded.contains("sdata=boom"), "{recorded}");
    assert!(recorded.contains("idata=-1"), "{recorded}");
    assert!(recorded.contains("finished=True"), "{recorded}");

    // `CancelSRDRequests` (439-452) removes the entry, so nothing drains; a
    // second send for the same item still completes; and removing an id that is
    // no longer there logs nothing, unlike `RemoveCompletedRequest`.
    let module = module_at(9100);
    let id = module
        .send_remote_data(
            1,
            item,
            CHANNEL,
            "http://example.invalid/rpc",
            3,
            "ping",
            &Default::default(),
            &mut send,
        )
        .unwrap();
    assert_ne!(id, Uuid::nil());
    assert_eq!(module.cancel_sends(item), 1);
    assert_eq!(module.next_completed_send(), None);
    let again = module
        .send_remote_data(
            1,
            item,
            CHANNEL,
            "http://example.invalid/rpc",
            3,
            "ping",
            &Default::default(),
            &mut send,
        )
        .unwrap();
    assert_ne!(again, id, "the second send is a new request");
    let drained = module
        .next_completed_send()
        .expect("the second send finished");
    assert_eq!(drained.id, again);
    assert_eq!(drained.sdata, "pong");
    module.remove_completed_send(drained.id);
    module.remove_completed_send(Uuid::nil());
    assert_eq!(module.next_completed_send(), None);
    let recorded = line_of("srd-cancel-and-remove");
    assert!(recorded.contains("id-not-zero=True"), "{recorded}");
    assert!(recorded.contains("cancel-threw=none"), "{recorded}");
    assert!(
        recorded.contains("cancelled-drains-null=True"),
        "{recorded}"
    );
    assert!(recorded.contains("redrained-sdata=pong"), "{recorded}");
    assert!(recorded.contains("logs=none"), "{recorded}");

    // A destination nothing listens on: the exception text becomes `Sdata` and
    // `Idata` stays where the caller put it. `xmlrpc_wire.rs` drives the same
    // case over a socket nothing is bound to.
    let module = module_at(9100);
    let id = module
        .send_remote_data(
            1,
            item,
            CHANNEL,
            "http://example.invalid/rpc",
            3,
            "ping",
            &Default::default(),
            &mut |_| OutboundResult::Failed("connection refused".to_owned()),
        )
        .unwrap();
    let failed = module.next_completed_send().expect("the send finished");
    assert_eq!(failed.id, id);
    assert!(failed.finished);
    assert!(!failed.sdata.is_empty());
    assert_eq!(failed.idata, 3);
    let recorded = line_of("send-connection-refused");
    assert!(recorded.contains("finished=True"), "{recorded}");
    assert!(recorded.contains("sdata-nonempty=True"), "{recorded}");
    assert!(recorded.contains("idata=3"), "{recorded}");
}

/// The reply the pin's own handler writes for an answered request — an
/// `ArrayList` of one struct, serialized as `<array><data><value><struct>` —
/// fed back through `SendRemoteData`. `SendRequest` takes the struct from
/// either reply shape (753-762), so the script sees `pong` and 7. Before the
/// array shape was read, a peer answering the way the pin's handler answers
/// left the send `Failed`: the script saw error text in `Sdata` and kept its
/// own `Idata`. The bytes are the ones `reply-by-message-id.xml` records from
/// the handler's own run, and the recorded line is the pin's `SendRequest`
/// reading them.
#[test]
fn the_array_shaped_reply_is_read_as_the_pin_reads_it() {
    let recorded_reply = file("reply-by-message-id.xml");
    let members = parse_reply_members(&recorded_reply).expect("the recorded reply parses");
    assert_eq!(
        members,
        vec![
            ("IntValue".to_owned(), XmlValue::Number(7)),
            ("StringValue".to_owned(), XmlValue::Text("pong".to_owned())),
        ],
        "the array shape reads the struct its one element carries"
    );
    let module = module_at(9100);
    let id = module
        .send_remote_data(
            1,
            uuid_str(ITEM),
            CHANNEL,
            "http://example.invalid/rpc",
            3,
            "ping",
            &Default::default(),
            &mut |_| match parse_reply_members(&recorded_reply) {
                Ok(members) => OutboundResult::Members(members),
                Err(error) => OutboundResult::Failed(error.to_string()),
            },
        )
        .unwrap();
    assert_ne!(id, Uuid::nil());
    let done = module.next_completed_send().expect("the send finished");
    assert_eq!(done.id, id);
    assert!(done.finished);
    assert_eq!(done.sdata, "pong");
    assert_eq!(done.idata, 7);
    let recorded = line_of("send-array-reply");
    assert!(recorded.contains("sdata=pong"), "{recorded}");
    assert!(recorded.contains("idata=7"), "{recorded}");
    assert!(recorded.contains("finished=True"), "{recorded}");
}

/// The standard `<fault>` element a specification-following peer answers with.
/// Measured, not reasoned: `send-fault-element` records the pin's own
/// `SendRequest` answering `Sdata="boom"` and `Idata=-1` from it, because
/// `XmlRpcResponseDeserializer` delivers the two members as the `Hashtable`
/// value the 753-755 branch reads. The pin's own serializer never writes a
/// `<fault>` element (TB257 records it writes an ordinary struct), so the
/// shape arrives from a peer that follows the specification, and the bytes
/// fed are on disk beside the line.
#[test]
fn the_fault_element_reply_is_read_as_the_pin_reads_it() {
    let recorded_reply = file("reply-fault-element.xml");
    let members = parse_reply_members(&recorded_reply).expect("the recorded reply parses");
    assert_eq!(
        members,
        vec![
            ("faultCode".to_owned(), XmlValue::Number(-1)),
            ("faultString".to_owned(), XmlValue::Text("boom".to_owned())),
        ],
        "the fault element reads the struct its value carries"
    );
    let module = module_at(9100);
    let id = module
        .send_remote_data(
            1,
            uuid_str(ITEM),
            CHANNEL,
            "http://example.invalid/rpc",
            3,
            "ping",
            &Default::default(),
            &mut |_| match parse_reply_members(&recorded_reply) {
                Ok(members) => OutboundResult::Members(members),
                Err(error) => OutboundResult::Failed(error.to_string()),
            },
        )
        .unwrap();
    assert_ne!(id, Uuid::nil());
    let done = module.next_completed_send().expect("the send finished");
    assert_eq!(done.id, id);
    assert!(done.finished);
    assert_eq!(done.sdata, "boom");
    assert_eq!(done.idata, -1);
    let recorded = line_of("send-fault-element");
    assert!(recorded.contains("sdata-is-boom=True"), "{recorded}");
    assert!(recorded.contains("idata=-1"), "{recorded}");
    assert!(recorded.contains("finished=True"), "{recorded}");
}

/// The port the gate judges an ftp destination at. `send-ftp-exception-port`
/// records the pin letting `ftp://127.0.0.1/x` through on the endpoint
/// exception `127.0.0.1:21`, which matches only if `Uri.Port` answers ftp's
/// registered default, 21; the send then fails on a scheme the `HttpClient`
/// does not speak, and the gate is what the case measures. Ferroan reads the
/// same default port, so the same exception lets the same destination through
/// here — and an exception at any other port leaves the refusal standing,
/// which is the negative control on the port itself.
#[test]
fn the_ftp_gate_judges_the_default_port() {
    let mut outbound = HttpConfig::pin_defaults(0);
    outbound.except = "127.0.0.1:21".to_owned();
    let module = XmlRpcModule::new(
        XmlRpcConfig {
            port: 9100,
            outbound,
        },
        &Default::default(),
    )
    .unwrap();
    let mut sent = 0usize;
    let id = module
        .send_remote_data(
            1,
            uuid_str(ITEM),
            CHANNEL,
            "ftp://127.0.0.1/x",
            3,
            "ping",
            &Default::default(),
            &mut |_| {
                sent += 1;
                OutboundResult::Failed("the transport does not speak ftp".to_owned())
            },
        )
        .unwrap();
    assert_ne!(
        id,
        Uuid::nil(),
        "the exception at ftp's default port must let the destination through"
    );
    assert_eq!(sent, 1);
    let done = module.next_completed_send().expect("the send finished");
    assert_eq!(done.id, id);
    assert!(done.finished);
    let recorded = line_of("send-ftp-exception-port");
    assert!(recorded.contains("id-zero=False"), "{recorded}");
    assert!(recorded.contains("drained=True"), "{recorded}");

    // The negative control: the same destination against an exception at
    // port 22 is still refused, so the match is on the port and not on the
    // host alone.
    let mut outbound = HttpConfig::pin_defaults(0);
    outbound.except = "127.0.0.1:22".to_owned();
    let module = XmlRpcModule::new(
        XmlRpcConfig {
            port: 9100,
            outbound,
        },
        &Default::default(),
    )
    .unwrap();
    let mut sent = 0usize;
    let id = module
        .send_remote_data(
            1,
            uuid_str(ITEM),
            CHANNEL,
            "ftp://127.0.0.1/x",
            3,
            "ping",
            &Default::default(),
            &mut |_| {
                sent += 1;
                OutboundResult::Failed("must not be sent".to_owned())
            },
        )
        .unwrap();
    assert_eq!(id, Uuid::nil(), "port 22 is not ftp's default");
    assert_eq!(sent, 0);
    assert_eq!(module.next_completed_send(), None);
}

/// A reply carrying both a value member and a fault member. `SendRequest`'s four
/// checks are a fixed sequence — `StringValue`, `IntValue`, `faultString`,
/// `faultCode`, each an independent `if` (764-779) — and not a walk over the
/// reply's members, so the fault wins whichever order the server listed them in.
/// The recorded reply lists the fault first, which is the order that tells the
/// two apart: a walk ends at `pong` and 7, the pin ends at `boom` and -1.
#[test]
fn a_reply_carrying_both_ends_at_the_fault() {
    let recorded = file("reply-both-value-and-fault.xml");
    let members = parse_reply_members(&recorded).expect("the recorded reply parses");
    assert_eq!(
        members
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["faultString", "faultCode", "StringValue", "IntValue"],
        "the fault is listed first, so a walk over the members would end at the values"
    );

    let line = line_of("send-value-and-fault");
    let field = |name: &str| {
        line.split_once(&format!("{name}="))
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .unwrap_or_else(|| panic!("{name} is not recorded in {line}"))
            .to_owned()
    };

    let module = module_at(9104);
    let id = module
        .send_remote_data(
            1,
            uuid_str(ITEM),
            CHANNEL,
            "http://example.invalid/rpc",
            3,
            "ping",
            &Default::default(),
            // The transport is the one `xmlrpc_wire.rs` runs over a socket: read
            // the reply, parse it, hand the members to the module.
            &mut |_| {
                OutboundResult::Members(
                    parse_reply_members(&recorded).expect("the recorded reply parses"),
                )
            },
        )
        .unwrap();
    let done = module.next_completed_send().expect("the send finished");
    assert_eq!(done.id, id);
    assert!(done.finished);
    assert_eq!(done.sdata, field("sdata"), "the pin's own drained Sdata");
    assert_eq!(
        done.idata,
        field("idata").parse::<i32>().expect("a recorded int"),
        "the pin's own drained Idata"
    );
    assert_eq!(field("finished"), "True", "{line}");
    // The values above are the recording's, not this test's: a reply listing the
    // same four members in ordinal order answers the same two, because the
    // sequence is fixed.
    assert!(line.contains("sdata=boom"), "{line}");
    assert!(line.contains("idata=-1"), "{line}");
}

/// A member posted twice. Neither of the pin's deserializers accepts one: both
/// build their `Hashtable` with `Add`, so the pin throws `ArgumentException` and
/// the module never sees the document. `queue-duplicate-int-value` records the
/// inbound path throwing, and `send-duplicate-fault-string` records the reply
/// path leaving neither value in `Sdata` and `Idata` at the one its caller
/// passed, which is what `SendRequest`'s catch (783-788) does when the
/// deserializer throws before the four checks run. Ferroan refuses the document
/// rather than choosing an end, so neither a first-wins nor a last-wins reader
/// is a choice the pin ever makes.
#[test]
fn a_member_posted_twice_is_refused_rather_than_read() {
    let call = format!(
        "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName>\
         <params><param><value><struct>\
         <member><name>Channel</name><value><string>{CHANNEL}</string></value></member>\
         <member><name>IntValue</name><value><i4>5</i4></value></member>\
         <member><name>IntValue</name><value><i4>6</i4></value></member>\
         <member><name>StringValue</name><value><string>ping</string></value></member>\
         </struct></value></param></params></methodCall>"
    );
    assert_eq!(
        parse_call(call.as_bytes()).unwrap_err(),
        XmlRpcError::DuplicateMember("IntValue".to_owned()),
        "the second IntValue is the repeat, so that is the name the error carries"
    );

    let reply = "<methodResponse><params><param><value><struct>\
                 <member><name>faultString</name><value><string>first</string></value></member>\
                 <member><name>faultString</name><value><string>second</string></value></member>\
                 </struct></value></param></params></methodResponse>";
    assert_eq!(
        parse_reply_members(reply.as_bytes()).unwrap_err(),
        XmlRpcError::DuplicateMember("faultString".to_owned())
    );

    // What the pin did, recorded rather than reasoned.
    let recorded = line_of("queue-duplicate-int-value");
    assert!(recorded.contains("deserializer=threw"), "{recorded}");
    assert!(recorded.contains("int-value=none"), "{recorded}");
    let recorded = line_of("send-duplicate-fault-string");
    assert!(recorded.contains("sdata-is-first=False"), "{recorded}");
    assert!(recorded.contains("sdata-is-second=False"), "{recorded}");
    assert!(recorded.contains("idata=3"), "{recorded}");
    assert!(recorded.contains("finished=True"), "{recorded}");

    // The refusal is the repeat and not the shape: the same struct without the
    // second `IntValue` parses to three members.
    let plain = request_body(CHANNEL, "5", "ping");
    assert_eq!(
        parse_call(plain.as_bytes())
            .unwrap()
            .param
            .expect("a struct")
            .len(),
        3
    );
}
/// A reply whose number `Convert.ToInt32` cannot read, pinned in the direction
/// [`apply_outbound_result`] departs from the pin. `SendRequest` wraps the four
/// reply checks (764-779) in one `try`, whose catch (782-788) writes the
/// exception's message into `Sdata` and whose `finally` (789-795) still sets
/// `_finished`, so an unreadable `<IntValue>` or `<faultCode>` arrives in the pin
/// as .NET's message text in `Sdata` with `Idata` where it was. Ferroan has no
/// message to write: it leaves the field the caller put it at and still marks
/// the request finished, which the doc comment calls "the one place this row
/// departs from the pin". A departure with no test is a departure nobody notices,
/// so the two shapes are pinned here — the field survives, and `finished` is set
/// regardless, which is what the pin's `finally` guarantees and what makes the
/// entry drainable.
///
/// Driven through `send_remote_data` and `next_completed_send` rather than by
/// calling `apply_outbound_result` on a constructed request, because that is the
/// path a transport's result takes.
#[test]
fn an_unreadable_reply_number_leaves_the_field_and_still_finishes() {
    let item = uuid_str(ITEM);
    for (label, members, expected_sdata) in [
        (
            "an unreadable IntValue",
            vec![
                ("StringValue".to_owned(), XmlValue::Text("pong".to_owned())),
                (
                    "IntValue".to_owned(),
                    XmlValue::Text("not-a-number".to_owned()),
                ),
            ],
            "pong",
        ),
        (
            "an unreadable faultCode",
            vec![
                ("faultString".to_owned(), XmlValue::Text("boom".to_owned())),
                ("faultCode".to_owned(), XmlValue::Other),
            ],
            "boom",
        ),
        (
            "an <i4> too wide for an i32",
            vec![("IntValue".to_owned(), XmlValue::Number(4_294_967_296))],
            "ping",
        ),
    ] {
        let mut send =
            move |_: OutboundCall| -> OutboundResult { OutboundResult::Members(members.clone()) };
        let module = module_at(9105);
        let id = module
            .send_remote_data(
                1,
                item,
                CHANNEL,
                "http://example.invalid/rpc",
                3,
                "ping",
                &Default::default(),
                &mut send,
            )
            .unwrap_or_else(|error| panic!("{label}: {error:?}"));
        assert_ne!(id, Uuid::nil(), "{label}");
        let done = module
            .next_completed_send()
            .unwrap_or_else(|| panic!("{label}: the entry never drained"));
        assert_eq!(done.id, id, "{label}");
        assert!(
            done.finished,
            "{label}: the pin's `finally` (789-795) sets `_finished` whatever the four checks did"
        );
        assert_eq!(
            done.idata, 3,
            "{label}: `Idata` stays where the caller put it"
        );
        assert_eq!(done.sdata, expected_sdata, "{label}");
    }
}

// ------------------------------------------------------- uuid spellings

#[test]
fn the_two_uuid_rules_differ_exactly_as_recorded() {
    // `new UUID(string)` (281-282, 466) reads the head and ignores the rest;
    // `UUID.TryParse` (708) additionally requires only ASCII spaces after it.
    // Every spelling and every answer is recorded in one literal line.
    let recorded = line_of("uuid-constructor-spellings");
    for entry in recorded.split(" | ").skip(1) {
        let (name, answers) = entry.split_once(' ').unwrap_or_else(|| panic!("{entry}"));
        let mut parts = answers.split(' ');
        let ctor = parts.next().unwrap().strip_prefix("ctor=").unwrap();
        let attempt = parts.next().unwrap().strip_prefix("try=").unwrap();
        let text = spelling(name);
        let constructed = construct_uuid(text).ok().map(|value| value.to_string());
        let parsed = try_parse_uuid(text).map(|value| value.to_string());
        assert_eq!(
            constructed.as_deref(),
            (ctor != "FormatException").then_some(ctor),
            "constructor {name}"
        );
        assert_eq!(
            parsed.as_deref(),
            (attempt != "False").then_some(attempt),
            "TryParse {name}"
        );
    }
    // The two rules really do differ, or the case proves nothing.
    assert!(construct_uuid("000000000000400080000000000000011").is_ok());
    assert!(try_parse_uuid("000000000000400080000000000000011").is_none());
    assert!(construct_uuid("00000000-0000-4000-8000-0000000000011").is_ok());
    assert!(try_parse_uuid("00000000-0000-4000-8000-0000000000011").is_none());
    // A tab is not a space: both rules refuse it.
    assert!(construct_uuid("\t00000000-0000-4000-8000-000000000001").is_err());
    assert!(try_parse_uuid("\t00000000-0000-4000-8000-000000000001").is_none());
}

/// The spelling text the oracle probed, keyed by the name it recorded.
fn spelling(name: &str) -> &'static str {
    match name {
        "hyphenated" => "00000000-0000-4000-8000-000000000001",
        "upper" => "00000000-0000-4000-8000-00000000000A",
        "simple" => "00000000000040008000000000000001",
        "braced" => "{00000000-0000-4000-8000-000000000001}",
        "urn" => "urn:uuid:00000000-0000-4000-8000-000000000001",
        "lead-space" => " 00000000-0000-4000-8000-000000000001",
        "trail-space" => "00000000-0000-4000-8000-000000000001 ",
        "both-space" => " 00000000-0000-4000-8000-000000000001 ",
        "tab" => "\t00000000-0000-4000-8000-000000000001",
        "short" => "00000000-0000-4000-8000-00000000000",
        "long" => "00000000-0000-4000-8000-0000000000011",
        "non-hex" => "00000000-0000-4000-8000-00000000000z",
        "empty" => "",
        "nil" => "00000000-0000-0000-0000-000000000000",
        "two-lead-space" => "  00000000-0000-4000-8000-000000000001",
        "hyphen-wrong-slot" => "0000000-00000-4000-8000-000000000001",
        "simple-trail-junk" => "0000000000004000800000000000000X",
        "simple-33" => "000000000000400080000000000000011",
        "hyphenated-38-junk" => "00000000-0000-4000-8000-0000000000011z",
        other => panic!("uncovered spelling {other}"),
    }
}

/// Every case the oracle records, so a case added there without an assertion
/// here fails `every_recorded_case_is_covered`.
const COVERED: &[&str] = &[
    "channel-close-then-reopen",
    "channel-delete-by-item",
    "channel-proposed",
    "channel-random",
    "gate-port-missing",
    "gate-port-negative",
    "gate-port-set",
    "gate-port-unparsable",
    "gate-port-zero",
    "int-value-from-string",
    "outcome-channel-garbage",
    "outcome-malformed-empty-struct",
    "outcome-malformed-int-value-not-a-number",
    "outcome-malformed-no-channel",
    "outcome-malformed-no-intvalue",
    "outcome-malformed-no-stringvalue",
    "outcome-no-param-struct",
    "outcome-timeout",
    "outcome-unknown-channel",
    "queue-duplicate-int-value",
    "queue-next-request",
    "queue-remove-completed-unknown",
    "reply-by-channel",
    "reply-by-message-id",
    "reply-control-text",
    "reply-escaped",
    "reply-garbage-keys",
    "reply-not-found",
    "reply-nul-text",
    "send-allowed",
    "send-array-reply",
    "send-channel-as-method",
    "send-connection-refused",
    "send-control-text",
    "send-duplicate-fault-string",
    "send-empty-channel",
    "send-escaped",
    "send-fault-element",
    "send-fault-reply",
    "send-ftp-exception-port",
    "send-refused-ftp-loopback",
    "send-refused-loopback",
    "send-refused-metadata",
    "send-refused-private",
    "send-refused-unregistered-scheme",
    "send-value-and-fault",
    "srd-cancel-and-remove",
    "uuid-constructor-spellings",
];

/// The state a reply that lands after the wait loop's last processed test and
/// before `handle_request`'s `given_up` mark leaves: the entry is marked and
/// answered at once. The race's exact interleaving is not constructible through
/// the public API — the mark is set inside `handle_request`, and a reply that
/// lands inside the loop is seen by the test after the loop — so this drives the
/// same final state through the same public calls in the opposite order: a post
/// whose handler expires, a drain, then the channel-matched reply. The eviction
/// pass reads only the final state, and the pin keeps an entry shaped like this
/// one: it caps nothing, its channel scan (288-290) has no processed filter and
/// re-matches a later reply, and `RemoveCompletedRequest` (365-380) finds the
/// entry and is silent. The cap pass must therefore reclaim only the no-reply
/// half of the marked entries.
#[test]
fn the_cap_does_not_reclaim_an_entry_a_reply_reached() {
    let _pending = pending_tests();
    let id = ferroan_diag::XMLRPC_PENDING;
    let refused = refuse_hits(id);
    let dropped = drop_hits(id);
    let module = module_at(9102);
    let timeout = XmlRpcOutcome::Reply(XmlRpcReply::Fault {
        code: FAULT_CODE,
        text: FAULT_SCRIPT_TIMEOUT,
    });

    // The race entry: it expires with no reply in the loop, is drained, and the
    // channel-matched reply lands afterwards — both marks, still retained.
    let race_channel = channel_of(0);
    module
        .open_channel(10, item_of(0), race_channel)
        .unwrap_or_else(|error| panic!("open race channel: {error:?}"));
    let body = request_body(&race_channel.to_string(), "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap(),
        timeout,
        "the race entry's handler expires"
    );
    let drained = module
        .next_completed_request()
        .expect("the drain takes the expired entry");
    assert_eq!(
        module.remote_data_reply(
            &race_channel.to_string(),
            &Uuid::nil().to_string(),
            "late",
            9,
        ),
        Ok(ReplyMatch::Matched),
        "the late reply matches the channel and marks the entry processed"
    );

    // Fill the cap with the dead half: entries that expired with no reply.
    for index in 1..PENDING_CAP as u32 {
        let channel = channel_of(index);
        module
            .open_channel(10 + index, item_of(index), channel)
            .unwrap_or_else(|error| panic!("open channel {index}: {error:?}"));
        let body = request_body(&channel.to_string(), "5", "ping");
        let call = parse_call(body.as_bytes()).unwrap();
        assert_eq!(
            module.handle_request(&call, &mut |_| {}).unwrap(),
            timeout,
            "fill {index}"
        );
    }

    // The next post reaches the cap: the dead half is reclaimed, the race entry
    // is not, and the post is accepted rather than refused.
    let body = request_body(&race_channel.to_string(), "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap(),
        timeout,
        "a post that finds the cap full is accepted once the dead half goes"
    );
    assert_eq!(
        drop_hits(id),
        dropped + (PENDING_CAP - 1) as u64,
        "exactly the no-reply half is reclaimed, and the answered one is not"
    );
    assert_eq!(refuse_hits(id), refused, "and nothing is refused");

    // The race entry survived, so the engine's confirmation finds it silently
    // and the pin's channel re-match still answers — the two behaviors the
    // eviction would have cost.
    assert_eq!(
        module.remove_completed_request(drained.message),
        RemoveOutcome::AlreadyAwaiting,
        "the answered entry is still retained, as the pin's is"
    );
    assert_eq!(
        module.remote_data_reply(
            &race_channel.to_string(),
            &Uuid::nil().to_string(),
            "again",
            1,
        ),
        Ok(ReplyMatch::Matched),
        "a later reply to the channel still finds the entry, as the pin's scan does"
    );
}

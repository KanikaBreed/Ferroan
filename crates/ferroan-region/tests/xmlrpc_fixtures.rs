// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Digest, literal lines and wire bodies from `tools/xmlrpc-oracle`, which
//! compiles the pin's own `XMLRPCModule.cs` at Pin10 and drives it. Every
//! expected value here comes from that run, never from a Ferroan round trip.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ferroan_region::xmlrpc::{
    Bound, FAULT_CODE, FAULT_INVALID_CHANNEL, FAULT_SCRIPT_TIMEOUT, NOT_FOUND_WARNING,
    OutboundCall, OutboundResult, PENDING_CAP, REMOTE_REPLY_POLL_MS, REMOTE_REPLY_TIMEOUT_MS,
    REMOVE_COMPLETED_WARNING, RemoveOutcome, ReplyError, ReplyMatch, RpcRequest, Throw,
    XmlRpcConfig, XmlRpcError, XmlRpcModule, XmlRpcOutcome, XmlRpcReply, XmlValue, construct_uuid,
    outbound_call, parse_call, port_from, try_parse_uuid,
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

    for id in ["send-allowed", "send-channel-as-method", "send-escaped"] {
        assert!(line_of(id).contains("xml-rpc="), "{id}");
    }
    assert!(line_of("send-allowed").contains("xml-rpc=llRemoteData"));
    assert!(line_of("send-channel-as-method").contains("xml-rpc=myRemoteMethod"));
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
/// and reply. Returns the handler's outcome and the request the pump drained.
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

    let (tx, rx) = std::sync::mpsc::channel();
    let pump = {
        let module = std::sync::Arc::clone(&module);
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline {
                let Some(request) = module.next_completed_request() else {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                };
                let message = if by_message_id {
                    request.message.to_string()
                } else {
                    Uuid::nil().to_string()
                };
                let matched = module
                    .remote_data_reply(&request.channel.to_string(), &message, &sdata, idata)
                    .unwrap();
                let _ = tx.send((request, matched));
                return;
            }
            panic!("the pump never saw the queued request");
        })
    };

    let mut polls = 0_usize;
    let outcome = module
        // One millisecond per poll rather than the pin's 300: the poll count is
        // what the assertions read, and sleeping the real interval costs nine
        // seconds in the tests that time out.
        .handle_request(&call, &mut |_| {
            polls += 1;
            std::thread::sleep(Duration::from_millis(1));
        })
        .unwrap();
    // The loop tests the processed flag before it sleeps, so an answered
    // request stops within a poll or two. A loop that only counts time polls
    // the full thirty and still answers, which is why the count is asserted and
    // not just the outcome. The bound is the full count rather than a tight one
    // so a loaded machine cannot make this fail.
    assert!(
        polls < 30,
        "the answered request polled {polls} times; the wait loop must stop when the flag is set"
    );
    let (drained, matched) = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the pump delivered the request");
    pump.join().unwrap();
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

/// A channel-matched reply scans `m_rpcPendingResponses` and keeps going, so
/// the entry it answers is the **last** one on that channel rather than the
/// first. Two requests share one channel here, which is the only way the
/// difference is observable.
#[test]
fn a_channel_matched_reply_takes_the_last_request_on_the_channel() {
    let module = std::sync::Arc::new(module_at(9100));
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let (gate_tx, gate_rx) = std::sync::mpsc::channel();
    let spawn = |body: String, tag: &'static str| {
        let module = std::sync::Arc::clone(&module);
        let sender = tx.clone();
        // The first poll announces that this request is queued and the handler
        // is inside the wait loop. Gating on that rather than sleeping keeps
        // the queue order the order the two were posted, and keeps the test
        // inside the handler's thirty-millisecond timeout.
        let mut gate = Some(gate_tx.clone());
        std::thread::spawn(move || {
            let call = parse_call(body.as_bytes()).unwrap();
            // One millisecond per poll, as in `post_and_answer`.
            let outcome = module
                .handle_request(&call, &mut |_: i64| {
                    if let Some(gate) = gate.take() {
                        let _ = gate.send(tag);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                })
                .unwrap();
            let _ = sender.send((tag, outcome));
        })
    };

    let first = spawn(request_body(CHANNEL, "1", "alpha"), "first");
    assert_eq!(
        gate_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        "first"
    );
    let second = spawn(request_body(CHANNEL, "2", "beta"), "second");
    assert_eq!(
        gate_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        "second"
    );

    // The pump takes them in insertion order, so `m_rpcPendingResponses` holds
    // alpha then beta.
    let alpha = module.next_completed_request().expect("alpha queued");
    let beta = module.next_completed_request().expect("beta queued");
    assert_eq!(alpha.string_value, "alpha");
    assert_eq!(beta.string_value, "beta");
    assert_eq!(
        module
            .remote_data_reply(CHANNEL, &Uuid::nil().to_string(), "pong", 7)
            .unwrap(),
        ReplyMatch::Matched
    );

    let mut answered = None;
    let mut timed_out = None;
    for _ in 0..2 {
        let (tag, outcome) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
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
/// so a request whose script never answers — the row's own `Script timeout`
/// outcome — retains its entry (TB274). The pin retains it without a cap;
/// Ferroan counts both dictionaries and refuses a new post past `PENDING_CAP`.
///
/// Each request is queued and then drained without being answered, and the wait
/// closure does nothing, so filling the dictionary costs thirty no-op polls per
/// request rather than thirty milliseconds.
#[test]
fn the_retained_requests_are_bounded() {
    let module = module_at(9100);
    module
        .open_channel(11, uuid_str(ITEM), uuid_str(CHANNEL))
        .unwrap();
    let body = request_body(CHANNEL, "5", "ping");
    let call = parse_call(body.as_bytes()).unwrap();

    for index in 0..PENDING_CAP {
        let outcome = module.handle_request(&call, &mut |_| {}).unwrap();
        assert_eq!(
            outcome,
            XmlRpcOutcome::Reply(XmlRpcReply::Fault {
                code: FAULT_CODE,
                text: FAULT_SCRIPT_TIMEOUT
            }),
            "request {index} should have timed out"
        );
        assert!(
            module.next_completed_request().is_some(),
            "drain {index} should have moved the request out of the queue"
        );
    }

    // The queue is empty again, but every drained request is retained and
    // unanswered, so the next post is refused. Bounding `m_rpcPending` alone
    // would let this through, which is the whole point of counting both.
    assert!(
        !module.has_requests(),
        "`has_requests` answers for the queue alone, as the pin's does"
    );
    assert_eq!(
        module.handle_request(&call, &mut |_| {}).unwrap_err(),
        Bound::Pending
    );
    assert_eq!(
        module.remove_completed_request(uuid_str("00000000-0000-4000-8000-0000000000fe")),
        RemoveOutcome::Unknown,
        "an id the module never saw is still the pin's own error"
    );
}

// ---------------------------------------------------------------- outbound

#[test]
fn a_refused_destination_answers_the_zero_uuid() {
    for (case, dest) in [
        ("send-refused-private", "http://10.0.0.1/rpc"),
        ("send-refused-loopback", "http://127.0.0.1:9/rpc"),
        (
            "send-refused-metadata",
            "http://169.254.169.254/latest/meta-data/",
        ),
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
    "queue-next-request",
    "queue-remove-completed-unknown",
    "reply-by-channel",
    "reply-by-message-id",
    "reply-escaped",
    "reply-garbage-keys",
    "reply-not-found",
    "send-allowed",
    "send-channel-as-method",
    "send-connection-refused",
    "send-escaped",
    "send-fault-reply",
    "send-refused-loopback",
    "send-refused-metadata",
    "send-refused-private",
    "srd-cancel-and-remove",
    "uuid-constructor-spellings",
];

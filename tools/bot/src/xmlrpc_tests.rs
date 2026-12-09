// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The XML-RPC codec against bodies the pinned C# wrote or read
//! (`fixtures/login`, from `cargo xtask login generate`).

use super::*;
use crate::login::{LoginRequest, build_params};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/../../fixtures/login/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {path}: {error}"))
}

/// The request `fixtures/login/request.xml` holds.
pub(crate) fn fixture_request() -> LoginRequest {
    LoginRequest {
        login_uri: "http://127.0.0.1:9000/".into(),
        username: "Fixture Resident".into(),
        password: "fixture-password".into(),
        start: "last".into(),
    }
}

/// `request.xml` is the bot's own output, not evidence: it is the input the
/// login oracle feeds to the pinned handler, and this test keeps it equal to
/// what the bot sends now, so the C# results in `request.json` describe the
/// current call. The member values are pinned against C# by
/// `every_member_reaches_csharp_with_its_type` and by
/// `login_tests::device_labels_and_version_are_the_ones_csharp_create_agent_recorded`.
#[test]
fn the_login_call_is_the_request_the_csharp_handler_read() {
    let body = build_call(
        "login_to_simulator",
        &build_params(&fixture_request()).unwrap(),
    );
    let path = format!(
        "{}/../../fixtures/login/request.xml",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("FERROAN_BLESS_LOGIN").is_some() {
        std::fs::write(&path, &body).unwrap();
    }
    assert_eq!(body.as_bytes(), fixture("request.xml").as_slice());
}

#[test]
fn every_member_reaches_csharp_with_its_type() {
    let json: serde_json::Value = serde_json::from_slice(&fixture("request.json")).unwrap();
    let params = build_params(&fixture_request()).unwrap();
    let ours = params.as_map().unwrap();
    let members = json["members"].as_object().unwrap();
    assert_eq!(members.len(), ours.len());
    for (name, value) in ours {
        let seen = &members[name.as_str()];
        match value {
            Llsd::String(text) => {
                assert_eq!(seen["type"], "System.String", "{name}");
                assert_eq!(seen["value"], text.as_str(), "{name}");
            }
            Llsd::Integer(number) => {
                assert_eq!(seen["type"], "System.Int32", "{name}");
                assert_eq!(seen["value"], number.to_string(), "{name}");
            }
            Llsd::Array(items) => {
                assert_eq!(seen["type"], "System.Collections.ArrayList", "{name}");
                let seen_items = seen["items"].as_array().unwrap();
                assert_eq!(seen_items.len(), items.len(), "{name}");
                for (item, seen) in items.iter().zip(seen_items) {
                    assert_eq!(seen["type"], "System.String", "{name}");
                    assert_eq!(seen["value"], item.as_str(), "{name}");
                }
            }
            other => panic!("{name}: unexpected {other:?}"),
        }
    }
}

#[test]
fn csharp_success_reply_decodes_with_its_types() {
    let reply = parse_response(&fixture("reply-success.xml")).unwrap();
    assert_eq!(reply.get("login"), &Llsd::String("true".into()));
    assert_eq!(reply.get("sim_port"), &Llsd::Integer(9001));
    assert_eq!(reply.get("circuit_code"), &Llsd::Integer(1_966_080_123));
    assert_eq!(reply.get("region_size_x"), &Llsd::Integer(512));
    assert_eq!(
        reply.get("look_at"),
        &Llsd::String("[r0.99949799999999999756,r0.03166859999999999814,r0]".into())
    );
    let skeleton = reply.get("inventory-skeleton");
    assert_eq!(skeleton.len(), 1);
    assert_eq!(skeleton.at(0).get("type_default"), &Llsd::Integer(8));
    assert_eq!(
        skeleton.at(0).get("name"),
        &Llsd::String("My Inventory".into())
    );
    assert!(reply.get("event_notifications").is_array());
    assert_eq!(
        reply.get("login-flags").at(0).get("gendered"),
        &Llsd::String("Y".into())
    );
}

#[test]
fn csharp_refusal_decodes() {
    let reply = parse_response(&fixture("reply-refused.xml")).unwrap();
    assert_eq!(reply.get("login"), &Llsd::String("false".into()));
    assert_eq!(reply.get("reason"), &Llsd::String("key".into()));
    assert!(
        reply
            .get("message")
            .as_str()
            .starts_with("Could not authenticate")
    );
}

#[test]
fn csharp_fault_is_an_error() {
    match parse_response(&fixture("reply-fault.xml")) {
        Err(XmlRpcError::Fault { code, message }) => {
            assert_eq!(code, -32603);
            assert!(message.ends_with("threw exception: fixture"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn untyped_text_is_a_string_and_every_scalar_type_decodes() {
    let body = b"<?xml version=\"1.0\"?><methodResponse><params><param><value><struct>\
        <member><name>bare</name><value>plain &amp; simple</value></member>\
        <member><name>int</name><value><int>-7</int></value></member>\
        <member><name>yes</name><value><boolean>1</boolean></value></member>\
        <member><name>real</name><value><double>2.5</double></value></member>\
        <member><name>bytes</name><value><base64>AQID</base64></value></member>\
        <member><name>when</name><value><dateTime.iso8601>20261208T00:00:00</dateTime.iso8601></value></member>\
        <member><name>empty</name><value></value></member>\
        <member><name>list</name><value><array><data><value><i4>1</i4></value><value>two</value></data></array></value></member>\
        </struct></value></param></params></methodResponse>";
    let value = parse_response(body).unwrap();
    assert_eq!(value.get("bare"), &Llsd::String("plain & simple".into()));
    assert_eq!(value.get("int"), &Llsd::Integer(-7));
    assert_eq!(value.get("yes"), &Llsd::Boolean(true));
    assert_eq!(value.get("real"), &Llsd::Real(2.5));
    assert_eq!(value.get("bytes"), &Llsd::Binary(vec![1, 2, 3]));
    assert_eq!(value.get("when"), &Llsd::String("20261208T00:00:00".into()));
    assert_eq!(value.get("empty"), &Llsd::String(String::new()));
    assert_eq!(
        value.get("list"),
        &Llsd::Array(vec![Llsd::Integer(1), Llsd::String("two".into())])
    );
}

#[test]
fn malformed_replies_are_refused() {
    for body in [
        &b"<methodCall><params/></methodCall>"[..],
        b"<methodResponse></methodResponse>",
        b"<methodResponse><params><param><value><i4>x</i4></value></param></params></methodResponse>",
        b"<methodResponse><params><param><value><boolean>2</boolean></value></param></params></methodResponse>",
        b"<methodResponse><params><param><value><unknown/></value></param></params></methodResponse>",
        b"<methodResponse><params><param><value><struct><member><value>1</value></member></struct></value></param></params></methodResponse>",
    ] {
        assert!(
            matches!(parse_response(body), Err(XmlRpcError::Malformed)),
            "{}",
            String::from_utf8_lossy(body)
        );
    }
    assert!(matches!(
        parse_response(b"<methodResponse>"),
        Err(XmlRpcError::Xml(_))
    ));
}

#[test]
fn text_is_escaped_in_a_call() {
    let mut param = Map::new();
    param.insert("a<b".into(), Llsd::String("x & \"y\" > z".into()));
    let body = build_call("m&n", &Llsd::Map(param));
    assert!(
        body.starts_with("<?xml version=\"1.0\"?><methodCall><methodName>m&amp;n</methodName>")
    );
    assert!(body.contains("<name>a&lt;b</name>"));
    assert!(!body.contains("x & "));
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q36a: the login wire layer against the C# recordings.
//!
//! Every comparison here is against a file `cargo xtask login generate`
//! wrote from the pinned classes (`fixtures/login`, at
//! OpenSim-NGC/OpenSim-Tranquillity @ the pin in `docs/REFERENCES.md`);
//! none is against a Ferroan round trip. A handler that answers a wrong
//! text, a serializer that reorders a member, a parser that trims what the
//! runtime keeps, or a rule that lets a credential through differs by at
//! least one byte from these files, and each test names the recordings it
//! pins.
//!
//! The router tests drive the real axum router with the peer address the
//! connect-info layer would supply (the region's
//! `into_make_service_with_connect_info` pattern; the mount that supplies
//! it for real is P1.13b's).

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use ferroan_config::Config;
use ferroan_http::{ReplyBody, XmlValue, parse_call, serialize_reply};
use ferroan_llsd::{from_xml, to_xml};
use ferroan_services::login::{
    Appended, CONNECTOR, FailedLoginResponse, LLLoginHandlers, LoginHttp, LoginReply, LoginRequest,
    LoginService, LoginSetup, PIN_MODULE, SECTION,
};
use tower::ServiceExt;

/// The peer the oracle drives with: `CallerAddress` at port 50000.
fn peer() -> SocketAddr {
    "192.0.2.10:50000".parse().expect("the oracle's peer")
}

/// The three values `BaseHttpServer` appends for a request that carried no
/// script marker and no `X-Forwarded-For`: what every recording but
/// `request-appended-params.json` drives.
fn appended() -> Appended<'static> {
    Appended {
        marked: false,
        xff: None,
    }
}

// The fixtures and the JSON recordings beside them.

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/login")
}

fn fixture(name: &str) -> Vec<u8> {
    let path = fixture_root().join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("missing {name}: {error}"))
}

fn recording(name: &str) -> serde_json::Value {
    let text = String::from_utf8(fixture(name)).expect("utf-8");
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name} is not JSON: {error}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X}")).collect()
}

// The oracle's wire builders, mirrored so a case is the recording's own
// input parsed by Ferroan's own decoder.

fn call(method: &str, params: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\"?><methodCall><methodName>{method}</methodName><params>{params}</params></methodCall>"
    )
    .into_bytes()
}

fn param(members: &str) -> String {
    format!("<param><value><struct>{members}</struct></value></param>")
}

fn s(name: &str, value: &str) -> String {
    format!("<member><name>{name}</name><value><string>{value}</string></value></member>")
}

fn nil(name: &str) -> String {
    format!("<member><name>{name}</name><value><nil/></value></member>")
}

fn decoded(body: &[u8]) -> ferroan_http::Call {
    parse_call(body).expect("the recording's body decodes")
}

// The recording service: what the tests compare the handlers' arguments
// against is the request the handlers built.

#[derive(Default)]
struct Recorder {
    logins: Mutex<Vec<LoginRequest>>,
    levels: Mutex<Vec<LevelCall>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LevelCall {
    first: String,
    last: String,
    passwd: String,
    level: i32,
    client_ip: SocketAddr,
}

impl LoginService for Recorder {
    fn login(&self, request: &LoginRequest) -> LoginReply {
        self.logins.lock().expect("lock").push(request.clone());
        LoginReply::Failed(FailedLoginResponse::user_problem())
    }

    fn set_level(
        &self,
        first: &str,
        last: &str,
        passwd: &str,
        level: i32,
        client_ip: SocketAddr,
    ) -> XmlValue {
        self.levels.lock().expect("lock").push(LevelCall {
            first: first.to_string(),
            last: last.to_string(),
            passwd: passwd.to_string(),
            level,
            client_ip,
        });
        // The pin's successful SetLevel reply: the bool `true` under
        // "success" (LLLoginService.cs 350; Q580's third finding).
        XmlValue::struct_of(vec![("success".to_string(), XmlValue::Bool(true))])
    }
}

impl Recorder {
    fn logins(&self) -> Vec<LoginRequest> {
        self.logins.lock().expect("lock").clone()
    }
    fn levels(&self) -> Vec<LevelCall> {
        self.levels.lock().expect("lock").clone()
    }
}

/// The arguments the recorded `login_service_args` objects carry, in the
/// request struct's terms.
fn recorded_args(object: &serde_json::Value) -> Vec<(String, String)> {
    object
        .as_object()
        .expect("an args object")
        .iter()
        .map(|(key, value)| {
            (
                key.clone(),
                value.as_str().expect("a string value").to_string(),
            )
        })
        .collect()
}

fn request_args(request: &LoginRequest) -> Vec<(String, String)> {
    vec![
        ("channel".into(), request.channel.clone()),
        ("clientVersion".into(), request.client_version.clone()),
        ("firstName".into(), request.first.clone()),
        ("id0".into(), request.id0.clone()),
        ("lastName".into(), request.last.clone()),
        ("mac".into(), request.mac.clone()),
        ("passwd".into(), request.passwd.clone()),
        ("scopeID".into(), request.scope_id.to_string()),
        ("startLocation".into(), request.start_location.clone()),
    ]
}

// The eight statics, kebab-named as their fixture files are.

type StaticMaker = fn() -> FailedLoginResponse;

const STATICS: &[(&str, StaticMaker)] = &[
    ("user-problem", FailedLoginResponse::user_problem),
    ("grid-problem", FailedLoginResponse::grid_problem),
    ("inventory-problem", FailedLoginResponse::inventory_problem),
    (
        "dead-region-problem",
        FailedLoginResponse::dead_region_problem,
    ),
    (
        "login-blocked-problem",
        FailedLoginResponse::login_blocked_problem,
    ),
    (
        "unverified-account-problem",
        FailedLoginResponse::unverified_account_problem,
    ),
    (
        "already-logged-in-problem",
        FailedLoginResponse::already_logged_in_problem,
    ),
    ("internal-error", FailedLoginResponse::internal_error),
];

/// Every recorded reply class the row names: the eight `LLFailedLoginResponse`
/// statics through both serializers. A retyped message, a reordered member or
/// a dropped trailing space differs by a byte from these files.
#[test]
fn the_eight_statics_are_the_recorded_bytes() {
    for (name, make) in STATICS {
        let reply = make();
        let xml = serialize_reply(&ReplyBody::Param(reply.to_hashtable()));
        assert_eq!(
            xml,
            fixture(&format!("failed-{name}.xml")),
            "{name} over XML-RPC"
        );
        let llsd = to_xml(&reply.to_osd_map());
        assert_eq!(
            llsd,
            fixture(&format!("failed-{name}.llsd")),
            "{name} over LLSD"
        );
    }
    // The bot-era refused fixture is the same recording under its own name.
    assert_eq!(
        fixture("reply-refused.xml"),
        fixture("failed-user-problem.xml")
    );
}

/// The unregistered blocked reply (145–155): the same text as the static,
/// which the fixture pins.
#[test]
fn the_blocked_reply_matches_the_static_it_shares_text_with() {
    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);
    let bytes = serialize_reply(&ReplyBody::Param(handlers.handle_xmlrpc_login_blocked()));
    assert_eq!(bytes, fixture("failed-login-blocked-problem.xml"));
}

/// The two handler failures: `FailedXMLRPCResponse` from a request without
/// `first`, and `FailedOSDResponse` from the real LLSD handler on a map
/// without `first`.
#[test]
fn the_handler_failures_are_the_recorded_bytes() {
    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);

    let body = call("login_to_simulator", &param(&s("last", "Resident")));
    let parsed = decoded(&body);
    let reply = handlers
        .handle_xmlrpc_login(&parsed.params, peer(), &appended())
        .expect("the failure is a reply, not a throw");
    assert!(recorder.logins().is_empty());
    assert_eq!(
        serialize_reply(&ReplyBody::Param(reply)),
        fixture("failed-credentials-xmlrpc.xml")
    );

    // The LLSD failure: the oracle's input was the map {last, passwd}.
    let llsd = from_xml(
        b"<llsd><map><key>last</key><string>Resident</string><key>passwd</key><string>pw</string></map></llsd>",
    )
    .expect("the map decodes");
    assert!(recorder.logins().is_empty());
    let reply = handlers
        .handle_llsd_login(&llsd, peer())
        .expect("the failure is a reply, not a throw");
    assert_eq!(to_xml(&reply), fixture("failed-credentials-llsd.llsd"));
}

/// The parse, cast and parameter faults and the not-found fault, each built
/// the way the dispatch builds it: the handler's `Err` text into the
/// `-32603` envelope, the missing method into `-32601`.
#[test]
fn the_faults_are_the_recorded_bytes() {
    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);

    // The (Hashtable) cast at 57: a string param.
    let body = call(
        "login_to_simulator",
        "<param><value><string>oops</string></value></param>",
    );
    let parsed = decoded(&body);
    let error = handlers
        .handle_xmlrpc_login(&parsed.params, peer(), &appended())
        .expect_err("the cast throws");
    assert_eq!(
        error,
        "Unable to cast object of type 'System.String' to type 'System.Collections.Hashtable'."
    );
    assert_eq!(
        serialize_reply(&ReplyBody::handler_fault(
            "login_to_simulator",
            "192.0.2.10",
            &error
        )),
        fixture("fault-login-bad-param.xml")
    );

    // The Params[0] index: a wire call with no param reaches the handler
    // with the caller endpoint BaseHttpServer appended, and the cast fails
    // on it.
    let body = call("login_to_simulator", "");
    let parsed = decoded(&body);
    assert!(parsed.params.is_empty());
    let error = handlers
        .handle_xmlrpc_login(&parsed.params, peer(), &appended())
        .expect_err("the cast throws");
    assert_eq!(
        error,
        "Unable to cast object of type 'System.Net.IPEndPoint' to type 'System.Collections.Hashtable'."
    );
    assert_eq!(
        serialize_reply(&ReplyBody::handler_fault(
            "login_to_simulator",
            "192.0.2.10",
            &error
        )),
        fixture("fault-login-no-params.xml")
    );

    // The not-found fault: the assembly's own code and text.
    assert_eq!(
        serialize_reply(&ReplyBody::method_not_found("no_such_method")),
        fixture("fault-method-not-found.xml")
    );

    // The envelope itself, against the bot-era synthetic fault.
    assert_eq!(
        serialize_reply(&ReplyBody::handler_fault(
            "login_to_simulator",
            "192.0.2.10",
            "fixture"
        )),
        fixture("reply-fault.xml")
    );
}

/// The first param's shape against both registered methods, replayed from
/// `fixtures/login/request-first-params.json`: the nil the pin's cast accepts
/// and then null-checks, the two integer spellings, the boolean, the double,
/// the date and the array the cast refuses - each fault naming the runtime type
/// the pinned deserializer produced - and a struct that satisfies both
/// credential rules as the control. Every row is the serialized reply the real
/// handler gave, so the cast's own message text and the `-32603` envelope
/// beside it are pinned rather than paraphrased.
#[test]
fn the_first_param_shapes_match_the_recording() {
    let recorded = recording("request-first-params.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 18, "the recording's own case count");
    let mut shapes: Vec<&str> = cases
        .iter()
        .map(|case| case["shape"].as_str().expect("shape"))
        .collect();
    let shapes_covered = shapes.len();
    shapes.sort_unstable();
    shapes.dedup();
    assert_eq!(shapes.len(), 9, "the shapes the recording covers");
    assert_eq!(shapes_covered, cases.len(), "every case names a shape");
    for shape in &shapes {
        let under = cases
            .iter()
            .filter(|case| case["shape"].as_str() == Some(*shape))
            .count();
        assert_eq!(under, 2, "{shape} under both registered methods");
    }

    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);
    let mut refusals = 0;
    for case in cases {
        let shape = case["shape"].as_str().expect("shape");
        let method = case["method"].as_str().expect("method");
        let want = case["reply"].as_str().unwrap_or_else(|| {
            panic!("{shape} under {method} carries neither a reply nor an exception")
        });
        let parsed = decoded(case["xml"].as_str().expect("xml").as_bytes());
        let answer = if method == "set_login_level" {
            handlers.handle_xmlrpc_set_login_level(&parsed.params, peer(), &appended())
        } else {
            handlers.handle_xmlrpc_login(&parsed.params, peer(), &appended())
        };
        let built = match answer {
            Ok(value) => serialize_reply(&ReplyBody::Param(value)),
            Err(text) => {
                refusals += 1;
                serialize_reply(&ReplyBody::handler_fault(method, "192.0.2.10", &text))
            }
        };
        assert_eq!(built, want.as_bytes(), "{shape} under {method}");
    }
    // Seven of the nine shapes are not a Hashtable: the nil is the one the
    // cast accepts and the struct the one it wants, so fourteen of the
    // eighteen rows are the cast's refusal and the recorder never sees a
    // login from them but the control's two.
    assert_eq!(refusals, 14, "the rows the (Hashtable) cast threw on");
    assert_eq!(
        recorder.logins().len(),
        1,
        "only the struct control logs in"
    );
    assert_eq!(
        recorder.levels().len(),
        1,
        "only the struct control sets a level"
    );
}

/// The param count's effect on the three values `BaseHttpServer` appends,
/// replayed from `fixtures/login/request-appended-params.json`. Every row is
/// the serialized reply the real handlers gave for one wire body under one of
/// the two registered methods, beside what the login service saw. A handler
/// that reads the wire params alone instead of the list the pin builds
/// differs on the two- and three-param rows, which answer the `(string)`
/// cast's fault on `System.Uri` and on the caller's type, and on the
/// four-param rows, whose recorded address is the fourth param's and not the
/// `X-Forwarded-For` header those rows also carry. A handler that always
/// names `System.Net.IPEndPoint` differs on the marked rows, one that skips
/// the null test differs on the nil and whitespace rows, and one that
/// null-checks the request data before it reads `Params[3]` differs on
/// `two-params-nil-first`, which faults on the URL where that order answers
/// the failure.
#[test]
fn the_appended_param_shift_matches_the_recording() {
    let recorded = recording("request-appended-params.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert_eq!(
        cases.len(),
        30,
        "fifteen cases under both registered methods"
    );
    let mut names: Vec<String> = Vec::new();
    for case in cases {
        let name = case["case"].as_str().expect("case");
        let method = case["method"].as_str().expect("method");
        let want = case["reply"].as_str().expect("reply");
        let calls = case["service_calls"].as_u64().expect("service_calls");
        let xff = case["xff"].as_str().expect("xff");
        names.push(name.to_string());
        let parsed = decoded(case["xml"].as_str().expect("xml").as_bytes());
        assert_eq!(
            parsed.params.len(),
            case["params"].as_u64().expect("params") as usize,
            "{name} carries the param count it records"
        );
        let appended = Appended {
            marked: case["marked"].as_bool().expect("marked"),
            xff: if xff == "null" { None } else { Some(xff) },
        };
        let recorder = Recorder::default();
        let handlers = LLLoginHandlers::new(&recorder, case["proxy"].as_bool().expect("proxy"));
        let answer = if method == "set_login_level" {
            handlers.handle_xmlrpc_set_login_level(&parsed.params, peer(), &appended)
        } else {
            handlers.handle_xmlrpc_login(&parsed.params, peer(), &appended)
        };
        let built = match answer {
            Ok(value) => serialize_reply(&ReplyBody::Param(value)),
            Err(text) => serialize_reply(&ReplyBody::handler_fault(method, "192.0.2.10", &text)),
        };
        assert_eq!(built, want.as_bytes(), "{name} under {method}");
        // What the service saw, row by row: the call count, and on a login
        // both addresses the handler classified. A count of zero is the fault
        // rows, where the cast threw before the service was reached.
        let logins = recorder.logins();
        let levels = recorder.levels();
        if method == "set_login_level" {
            assert_eq!(levels.len() as u64, calls, "{name} level calls");
            assert!(logins.is_empty(), "{name} logged in");
            // SetLevel takes no classified address, so these rows carry none.
            assert_eq!(
                case["viewer_source"].as_str(),
                Some("null"),
                "{name} classified an address for SetLevel"
            );
            if calls > 0 {
                assert_eq!(
                    levels[0].client_ip.to_string(),
                    case["set_level_ip"].as_str().expect("set_level_ip"),
                    "{name} address"
                );
            }
        } else {
            assert_eq!(logins.len() as u64, calls, "{name} login calls");
            assert!(levels.is_empty(), "{name} set a level");
            if calls > 0 {
                assert_eq!(
                    logins[0].client_ip.to_string(),
                    case["client_ip"].as_str().expect("client_ip"),
                    "{name} recorded address"
                );
                assert_eq!(
                    logins[0].viewer_source.to_string(),
                    case["viewer_source"].as_str().expect("viewer_source"),
                    "{name} classified address"
                );
            }
        }
    }
    let mut distinct = names.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 15, "the cases the recording covers");
    for case_name in &distinct {
        assert_eq!(
            names.iter().filter(|seen| *seen == case_name).count(),
            2,
            "{case_name} is not under both registered methods"
        );
    }
    // The four-param rows are the ones that tell a fourth param and the
    // header apart, so every one of them carries a header the param beats.
    let four_param: Vec<&serde_json::Value> = cases
        .iter()
        .filter(|case| case["params"].as_u64() == Some(4))
        .collect();
    assert_eq!(
        four_param.len(),
        12,
        "six four-param cases under both methods"
    );
    for case in four_param {
        assert_eq!(
            case["xff"].as_str(),
            Some("203.0.113.9"),
            "{} carries no header to disagree with",
            case["case"].as_str().expect("case")
        );
    }
    // And the two-param rows are the ones that put a `System.Uri` at index 3,
    // nil first param or not: the cast runs before the null check.
    let two = cases
        .iter()
        .filter(|case| case["params"].as_u64() == Some(2))
        .collect::<Vec<_>>();
    assert_eq!(two.len(), 4, "the two-param cases under both methods");
    for case in two {
        let names = case["case"].as_str().expect("case");
        let names_url = case["reply"]
            .as_str()
            .expect("reply")
            .contains("Unable to cast object of type 'System.Uri'");
        if case["method"].as_str() == Some("login_to_simulator") {
            assert!(
                names_url,
                "{names} does not name the URL the shift put at Params[3]"
            );
        } else {
            // `set_login_level` reads `Params[0]` only, so the shift does not
            // reach it and the count changes nothing.
            assert!(!names_url, "{names} named a URL it never reads");
        }
    }
}

/// `set_login_level`'s `Int32.Parse` (171) on every recorded input: junk,
/// overflow, the group separator, the padded text whose quote settles, the
/// NBSP level the parser's own white set refuses, the escapes level whose
/// references decode to a message the writer's own rules escape, the
/// controls level whose references and raw DEL fault the same writer's
/// hex references and raw byte, and the whitespace-only level the
/// deserializer answers with null. A parser that
/// trims differently, accepts separators, trims Unicode white or quotes the
/// trimmed text differs by a byte from these files.
#[test]
fn set_login_level_parsing_is_the_recorded_behaviour() {
    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);

    for (level, file) in [
        ("not-a-level", "fault-set-login-level.xml"),
        ("99999999999999", "fault-set-login-level-overflow.xml"),
        ("1,000", "fault-set-login-level-groups.xml"),
        (" junk ", "fault-set-login-level-padded.xml"),
        ("\u{A0}5", "fault-set-login-level-nbsp.xml"),
        (
            "&amp;\t&lt;&gt;\r\n&#11;",
            "fault-set-login-level-escapes.xml",
        ),
        (
            "&#0;&#8;&#12;&#31;\u{7F}",
            "fault-set-login-level-escapes-controls.xml",
        ),
    ] {
        let body = call(
            "set_login_level",
            &param(
                &(s("first", "Fixture")
                    + &s("last", "Resident")
                    + &s("passwd", "pw")
                    + &s("level", level)),
            ),
        );
        let parsed = decoded(&body);
        let error = handlers
            .handle_xmlrpc_set_login_level(&parsed.params, peer(), &appended())
            .expect_err("the parse throws");
        assert_eq!(
            serialize_reply(&ReplyBody::handler_fault(
                "set_login_level",
                "192.0.2.10",
                &error
            )),
            fixture(file),
            "level {level:?}"
        );
    }
    assert!(recorder.levels().is_empty());

    // The whitespace-only level: null through the deserializer, so the
    // handler's null check answers the failure hash, not a fault.
    let body = call(
        "set_login_level",
        &param(
            &(s("first", "Fixture")
                + &s("last", "Resident")
                + &s("passwd", "pw")
                + &s("level", " ")),
        ),
    );
    let parsed = decoded(&body);
    let reply = handlers
        .handle_xmlrpc_set_login_level(&parsed.params, peer(), &appended())
        .expect("the failure hash is a reply");
    assert_eq!(
        serialize_reply(&ReplyBody::Param(reply)),
        fixture("reply-set-login-level-blank.xml")
    );
    assert!(recorder.levels().is_empty());
}

/// A parsed level reaches the service with the pin's own arguments and the
/// connection's address — `set_login_level` never reads the forwarded
/// header.
#[test]
fn a_parsed_level_reaches_the_service() {
    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);
    let body = call(
        "set_login_level",
        &param(
            &(s("first", "Fixture")
                + &s("last", "Resident")
                + &s("passwd", "pw")
                + &s("level", " 2 ")),
        ),
    );
    let parsed = decoded(&body);
    let reply = handlers
        .handle_xmlrpc_set_login_level(&parsed.params, peer(), &appended())
        .expect("the reply");
    assert_eq!(
        reply.member("success"),
        Some(&XmlValue::Bool(true)),
        "the pin's successful SetLevel reply carries the bool"
    );
    assert_eq!(
        serialize_reply(&ReplyBody::Param(reply.clone())),
        fixture("reply-set-login-level.xml"),
        "the recorded success reply, byte for byte"
    );
    assert_eq!(
        recorder.levels(),
        vec![LevelCall {
            first: "Fixture".into(),
            last: "Resident".into(),
            passwd: "pw".into(),
            level: 2,
            client_ip: peer(),
        }]
    );
}

/// The serializer's `<double>` spelling, byte for byte against the
/// oracle's recording of the pinned serializer: the probe's boundary
/// rows, the range's ends, the subnormals, the repeated fraction and the
/// three specials, in the recording's own order. The formatter's rows
/// alone live in the http crate's spelling test. Two literals are
/// written in their shortest round-trip form — the same doubles the
/// oracle sends as `123456789.123456789` and `1234567890123456.75`,
/// which `clippy::excessive_precision` refuses as literal text.
#[test]
fn the_double_spelling_matches_the_recording() {
    let values = [
        1.5,
        3.0,
        0.0,
        -0.0,
        0.1,
        1.0 / 3.0,
        123456789.12345679,
        1e14,
        1e15,
        1e16,
        1e17,
        1e18,
        1e20,
        9.999999999999999e14,
        1.2345678901234567e15,
        123456789012345.6,
        1234567890123456.8,
        9007199254740992.0,
        18014398509481984.0,
        1e-4,
        1e-5,
        5e-5,
        1.5e-5,
        9.99e-5,
        1e-6,
        -2.5e-7,
        -1e-5,
        1e-100,
        1e100,
        -1e100,
        1e308,
        -1e308,
        1e-323,
        5e-324,
        0.000123,
        1234.5678,
        f64::MIN,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    let members: Vec<(String, XmlValue)> = values
        .iter()
        .enumerate()
        .map(|(index, value)| (format!("d{index:02}"), XmlValue::Real(*value)))
        .collect();
    assert_eq!(
        serialize_reply(&ReplyBody::Param(XmlValue::struct_of(members))),
        fixture("reply-doubles.xml")
    );
}

/// The deserializer's recorded `<double>` grammar: every text the oracle
/// drove through the pinned deserializer, rebuilt from the recording's own
/// character references and run through this decoder. The aligned cases
/// answer the recorded value bit for bit; the comma-grouped thousands the
/// pinned parse reads are the deviation Ferroan's arm records, and this
/// decoder refuses them, so the counter at the end proves that branch ran.
#[test]
fn the_double_grammar_matches_the_recording() {
    let recorded = recording("request-doubles.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 40, "the recording's own case count");
    let mut deviations = 0;
    for case in cases {
        let input = case["input"].as_str().expect("input");
        let xml = case["xml"].as_str().expect("xml");
        let body = format!(
            "<methodCall><methodName>m</methodName><params><param><value><double>{xml}</double></value></param></params></methodCall>"
        );
        let parsed = parse_call(body.as_bytes());
        match case.get("value").and_then(|value| value.as_str()) {
            Some(want) => {
                let comma = input.contains(',');
                match parsed {
                    Ok(call) => {
                        assert!(
                            !comma,
                            "{input:?}: the pinned thousands are the recorded deviation, and this arm reads them"
                        );
                        let got = match &call.params[0] {
                            XmlValue::Real(number) => *number,
                            other => panic!("{input:?}: decoded to {}", other.clr_type()),
                        };
                        let expected = want.parse::<f64>().expect("the recording's own text");
                        if expected.is_nan() {
                            // The recording's NaN carries no sign - the
                            // serializer writes the word - so the observable
                            // agreement is is_nan: Rust's parse keeps the
                            // sign of "-NaN" where the pin canonicalises,
                            // and neither sign ever reaches the wire.
                            assert!(got.is_nan(), "{input:?}: the value the pin produced");
                        } else {
                            assert_eq!(
                                got.to_bits(),
                                expected.to_bits(),
                                "{input:?}: the value the pin produced"
                            );
                        }
                    }
                    Err(error) => {
                        assert!(
                            comma,
                            "{input:?}: the pin read {want} and this arm refused it outside the recorded comma deviation: {error:?}"
                        );
                        deviations += 1;
                    }
                }
            }
            None => {
                let exception = case["exception"].as_str().expect("the recorded exception");
                assert!(
                    parsed.is_err(),
                    "{input:?}: the pin threw {exception} and this arm read it"
                );
            }
        }
    }
    assert_eq!(deviations, 7, "the recorded comma-grouped thousands");
}

/// The string rows against the recording: each recorded body text through
/// Ferroan's own `parse_call`, the member compared byte for byte with the
/// hex the pinned deserializer produced - or the `null` a whitespace-only
/// member maps to, whose whole extent `request-strings.json` records: the
/// ASCII whites - space, tab, LF, CR - are the pinned `null`s, and VT, FF,
/// NEL, the no-break space, U+1680, U+2000, U+2028/9, U+202F, U+205F,
/// U+3000 and NUL are Strings.
/// The literal CR and CRLF rows are the parity claim
/// `fixtures/login/request-strings.json` backs: the pinned reader performs
/// no end-of-line normalisation, so neither does this one.
#[test]
fn the_string_members_match_the_recording() {
    let recorded = recording("request-strings.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 23, "the recording's own case count");
    for case in cases {
        let input = case["input"].as_str().expect("input");
        let xml = case["xml"].as_str().expect("xml");
        let body = format!(
            "<methodCall><methodName>m</methodName><params><param><value><struct><member><name>k</name><value><string>{xml}</string></value></member></struct></value></param></params></methodCall>"
        );
        let call = parse_call(body.as_bytes()).unwrap_or_else(|error| panic!("{input:?}: {error}"));
        let member = call
            .params
            .first()
            .and_then(|value| value.member("k"))
            .unwrap_or_else(|| panic!("{input:?}: no member k"));
        match case["type"].as_str().expect("type") {
            "null" => assert_eq!(*member, XmlValue::Nil, "{input:?}: the pinned null"),
            "System.String" => {
                let want = case["value"].as_str().expect("value");
                let got = match member {
                    XmlValue::Text(text) => hex(text.as_bytes()),
                    other => panic!("{input:?}: decoded to {}", other.clr_type()),
                };
                assert_eq!(got, want, "{input:?}: the bytes the pin produced");
            }
            other => panic!("{input:?}: the recording named {other}"),
        }
    }
}

/// The deserializer's recorded `<i4>`, `<int>` and `<boolean>` grammar:
/// every text the oracle drove through the pinned deserializer, rebuilt
/// from the recording's own character references and run through this
/// decoder, with the CLR type and the `.ToString()` text the pinned value
/// carried compared beside it. The grammar lives in `xmlrpc.dll`, which
/// the pin ships as a binary and whose code is not copied, so the
/// recording is the only observable evidence these three arms have: it
/// settles the `<boolean>` arm's Int16 range and carries both of its ends,
/// where the arm's unit matrices in `crates/ferroan-http/src/xmlrpc.rs`
/// carry the same rule at the rows the recording does not.
#[test]
fn the_integer_and_boolean_grammar_matches_the_recording() {
    let recorded = recording("request-integers.json");
    let cases = recorded["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 135, "the recording's own case count");
    for member in ["i4", "int", "boolean"] {
        let rows = cases
            .iter()
            .filter(|case| case["member"].as_str() == Some(member))
            .count();
        assert_eq!(
            rows, 45,
            "{member}: every text is recorded under the member"
        );
    }
    let mut refusals = 0;
    for case in cases {
        let member = case["member"].as_str().expect("member");
        let input = case["input"].as_str().expect("input");
        let xml = case["xml"].as_str().expect("xml");
        let body = format!(
            "<methodCall><methodName>m</methodName><params><param><value><{member}>{xml}</{member}></value></param></params></methodCall>"
        );
        let parsed = parse_call(body.as_bytes());
        match case.get("exception").and_then(|value| value.as_str()) {
            Some(exception) => {
                refusals += 1;
                assert!(
                    parsed.is_err(),
                    "{member} {input:?}: the pin threw {exception} and this arm read it"
                );
            }
            None => {
                let call = parsed.unwrap_or_else(|error| panic!("{member} {input:?}: {error}"));
                let got = &call.params[0];
                assert_eq!(
                    got.clr_type(),
                    case["type"].as_str().expect("type"),
                    "{member} {input:?}: the CLR type the pin produced"
                );
                assert_eq!(
                    got.clr_string(),
                    case["value"].as_str().expect("value"),
                    "{member} {input:?}: the value the pin produced"
                );
            }
        }
    }
    assert_eq!(refusals, 61, "the rows the pin threw on");
}

/// The deserializer's CLR mapping, member for member: `request-types.xml`
/// parsed and compared with `request-types.json`. The empty, space-only and
/// bare-empty members are the `null`s; the padded one keeps its text; the
/// date is the recorded en-US text with its narrow no-break space.
#[test]
fn the_type_probe_matches_member_for_member() {
    let recorded = recording("request-types.json");
    let parsed = decoded(&fixture("request-types.xml"));
    let table = match &parsed.params[0] {
        XmlValue::Struct(table) => table,
        other => panic!("the probe's param is not a struct: {}", other.clr_type()),
    };
    let members = recorded["members"].as_object().expect("members object");
    assert_eq!(
        members.len(),
        table.len(),
        "every recorded member is decoded, and nothing else is"
    );
    for (key, entry) in members {
        let value = table
            .get(key)
            .unwrap_or_else(|| panic!("member {key} missing"));
        let null = *value == XmlValue::Nil;
        assert_eq!(
            value.clr_type(),
            entry["type"].as_str().expect("type"),
            "{key}: the CLR type"
        );
        let expected = if null {
            "null".to_string()
        } else {
            value.clr_string()
        };
        assert_eq!(
            expected,
            entry["to_string"].as_str().expect("to_string"),
            "{key}: the text the handlers' ToString sees"
        );
    }
}

/// The address rule, every recorded case: `request-addresses.json`. The
/// forwarded address carries port 0; the classified address follows
/// `HasProxy`; garbage and empty headers keep the connection's own.
#[test]
fn the_address_rule_matches_every_recorded_case() {
    let recorded = recording("request-addresses.json");
    for case in recorded["cases"].as_array().expect("cases") {
        let name = case["case"].as_str().expect("case name");
        let proxy = case["proxy"].as_bool().expect("proxy");
        let xff = case["xff"].as_str().expect("xff");
        let recorder = Recorder::default();
        let handlers = LLLoginHandlers::new(&recorder, proxy);
        let body = call(
            "login_to_simulator",
            &param(&(s("first", "Fixture") + &s("last", "Resident") + &s("passwd", "pw"))),
        );
        let parsed = decoded(&body);
        handlers
            .handle_xmlrpc_login(
                &parsed.params,
                peer(),
                &Appended {
                    marked: false,
                    xff: if xff == "null" { None } else { Some(xff) },
                },
            )
            .expect("the reply");
        let request = recorder
            .logins()
            .into_iter()
            .next()
            .expect("the service was called");
        let want_ip: SocketAddr = case["client_ip"]
            .as_str()
            .expect("client_ip")
            .parse()
            .expect("address");
        let want_viewer: IpAddr = case["viewer_source"]
            .as_str()
            .expect("viewer_source")
            .parse()
            .expect("address");
        assert_eq!(request.client_ip, want_ip, "{name}: the recorded address");
        assert_eq!(
            request.viewer_source, want_viewer,
            "{name}: the classified address"
        );
    }
}

/// The credential rule, every recorded case: `request-credentials.json`,
/// whose inputs this test rebuilds exactly as the oracle sent them. The
/// classification mirrors the oracle's: the service was called with the
/// recorded arguments, the handler answered the recorded failure, or the
/// handler threw into the recorded fault.
#[test]
fn the_credential_rule_matches_every_recorded_case() {
    let recorded = recording("request-credentials.json");
    let zero = "00000000-0000-0000-0000-000000000000";
    let cases: &[(&str, String)] = &[
        (
            "passwd",
            s("first", "Fixture") + &s("last", "Resident") + &s("passwd", "pw"),
        ),
        (
            "web-key",
            s("first", "Fixture") + &s("last", "Resident") + &s("web_login_key", "abc123"),
        ),
        (
            "web-key-zero-dashed",
            s("first", "Fixture") + &s("last", "Resident") + &s("web_login_key", zero),
        ),
        (
            "web-key-zero-plain",
            s("first", "Fixture")
                + &s("last", "Resident")
                + &s("web_login_key", "00000000000000000000000000000000"),
        ),
        // An empty `<string>` is null through the deserializer, so this is
        // the same refusal the zero key gets.
        (
            "web-key-empty",
            s("first", "Fixture") + &s("last", "Resident") + &s("web_login_key", ""),
        ),
        (
            "web-key-and-passwd",
            s("first", "Fixture")
                + &s("last", "Resident")
                + &s("passwd", "pw")
                + &s("web_login_key", "abc123"),
        ),
        ("no-first", s("last", "Resident") + &s("passwd", "pw")),
        (
            "first-nil",
            nil("first") + &s("last", "Resident") + &s("passwd", "pw"),
        ),
        (
            "last-nil",
            s("first", "Fixture") + &nil("last") + &s("passwd", "pw"),
        ),
        (
            "passwd-nil",
            s("first", "Fixture") + &s("last", "Resident") + &nil("passwd"),
        ),
        // The web-key branch requires the passwd member to be absent, not
        // merely null.
        (
            "passwd-nil-and-web-key",
            s("first", "Fixture")
                + &s("last", "Resident")
                + &nil("passwd")
                + &s("web_login_key", "abc123"),
        ),
        (
            "scope-garbage",
            s("first", "Fixture")
                + &s("last", "Resident")
                + &s("passwd", "pw")
                + &s("scope_id", "not-a-uuid"),
        ),
        (
            "scope-plain-hex",
            s("first", "Fixture")
                + &s("last", "Resident")
                + &s("passwd", "pw")
                + &s("scope_id", "00000000000000000000000000000001"),
        ),
        (
            "scope-braced",
            s("first", "Fixture")
                + &s("last", "Resident")
                + &s("passwd", "pw")
                + &s("scope_id", &format!("{{{zero}}}")),
        ),
        // A whitespace-only start is null, and 110-111 stringifies it
        // without a null check.
        (
            "start-blank",
            s("first", "Fixture") + &s("last", "Resident") + &s("passwd", "pw") + &s("start", " "),
        ),
    ];
    let recorded_cases = recorded["cases"].as_array().expect("cases");
    assert_eq!(
        cases.len(),
        recorded_cases.len(),
        "the test mirrors every recorded case"
    );
    for (name, members) in cases {
        let case = recorded_cases
            .iter()
            .find(|case| case["case"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("the recording has no {name} case"));
        let recorder = Recorder::default();
        let handlers = LLLoginHandlers::new(&recorder, false);
        let body = call("login_to_simulator", &param(members));
        let parsed = decoded(&body);
        let result = handlers.handle_xmlrpc_login(&parsed.params, peer(), &appended());
        let logins = recorder.logins();
        match case["result"].as_str().expect("result") {
            "service" => {
                let request = logins.into_iter().next().expect("the service was called");
                assert_eq!(
                    request_args(&request),
                    recorded_args(&case["login_service_args"]),
                    "{name}: the recorded arguments"
                );
            }
            "failed-credentials-xmlrpc" => {
                assert!(
                    logins.is_empty(),
                    "{name}: the rule refused before the service"
                );
                let reply = result.expect("the failure is a reply");
                assert_eq!(
                    serialize_reply(&ReplyBody::Param(reply)),
                    fixture("failed-credentials-xmlrpc.xml"),
                    "{name}: the recorded failure"
                );
            }
            "fault" => {
                assert!(logins.is_empty(), "{name}: the throw preceded the service");
                let error = result.expect_err("{name}: the handler threw");
                let bytes = serialize_reply(&ReplyBody::handler_fault(
                    "login_to_simulator",
                    "192.0.2.10",
                    &error,
                ));
                assert_eq!(
                    hex(&bytes),
                    case["fault_bytes"].as_str().expect("fault_bytes"),
                    "{name}: the recorded fault (message {error:?})"
                );
            }
            other => panic!("unrecorded result {other} for {name}"),
        }
    }
}

/// The LLSD form: `request-llsd.xml` through the handler against
/// `request-llsd.json` and `reply-llsd.xml`, the missing-key map against
/// the lenient indexer's recording, and the non-map request against the
/// failure the recording notes.
#[test]
fn the_llsd_form_matches_the_recording() {
    let recorded = recording("request-llsd.json");
    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);

    let llsd = from_xml(&fixture("request-llsd.xml")).expect("the form decodes");
    let reply = handlers
        .handle_llsd_login(&llsd, peer())
        .expect("the reply");
    let logins = recorder.logins();
    assert_eq!(logins.len(), 1, "the ten-argument Login was called once");
    assert_eq!(
        request_args(&logins[0]),
        recorded_args(&recorded["login_service_args"]),
        "the recorded arguments"
    );
    assert_eq!(logins[0].client_ip, peer());
    assert_eq!(
        logins[0].viewer_source,
        "192.0.2.10".parse::<IpAddr>().expect("ip")
    );
    assert_eq!(
        to_xml(&reply),
        fixture("reply-llsd.xml"),
        "the recorded reply"
    );

    // The missing-key drive: the oracle's map without `version`, and the
    // empty member the lenient OSDMap indexer answers with.
    let missing = from_xml(
        b"<llsd><map><key>first</key><string>Fixture</string><key>last</key><string>Resident</string><key>passwd</key><string>$1$c8bb92c7cea0c507b569cf2ddc73896c</string><key>start</key><string>last</string><key>channel</key><string>Ferroan Bot</string><key>mac</key><string>0f5a39cc9a19df5fbd6964023ad37534</string><key>id0</key><string>48c037d88d22c5ee0d6dc1eb95091145</string></map></llsd>",
    )
    .expect("the missing map decodes");
    let missing_recorder = Recorder::default();
    let missing_handlers = LLLoginHandlers::new(&missing_recorder, false);
    let reply = missing_handlers
        .handle_llsd_login(&missing, peer())
        .expect("the lenient indexer throws nothing");
    let logins = missing_recorder.logins();
    assert_eq!(logins.len(), 1);
    assert_eq!(
        logins[0].client_version, "",
        "the missing member arrives empty"
    );
    assert_eq!(
        request_args(&logins[0]),
        recorded_args(&recorded["missing_key"]["login_service_args"]),
        "the recorded missing-key arguments"
    );
    assert!(recorded["missing_key"]["exception"].is_null());
    assert_eq!(recorded["missing_key"]["calls"].as_i64(), Some(1));
    assert_eq!(to_xml(&reply), fixture("reply-llsd.xml"));

    // The present-but-null member drive: the recording's wire form carries
    // the three credential members as `<undef/>`, which the pin's
    // `TryGetValue` passes and whose `AsString()` is "", so Login is called
    // with three empty strings. The expected arguments are the recording's.
    let undef_xml = recorded["undef_members"]["request_xml"]
        .as_str()
        .expect("the recorded wire form");
    let undef = from_xml(undef_xml.as_bytes()).expect("the undef form decodes");
    let undef_recorder = Recorder::default();
    let undef_handlers = LLLoginHandlers::new(&undef_recorder, false);
    let reply = undef_handlers
        .handle_llsd_login(&undef, peer())
        .expect("the reply");
    let logins = undef_recorder.logins();
    assert_eq!(logins.len(), 1, "the present-null members still call Login");
    assert_eq!(
        request_args(&logins[0]),
        recorded_args(&recorded["undef_members"]["login_service_args"]),
        "the recorded present-null arguments"
    );
    assert!(recorded["undef_members"]["exception"].is_null());
    assert_eq!(recorded["undef_members"]["calls"].as_i64(), Some(1));
    assert_eq!(to_xml(&reply), fixture("reply-llsd.xml"));

    // The non-map request: the handler's own answer is the LLSD failure,
    // which the recording notes is the same reply as the missing-`first`
    // case; the router answers 400 before the handler (the next test).
    let not_a_map = from_xml(b"<llsd><string>x</string></llsd>").expect("it decodes");
    let reply = handlers
        .handle_llsd_login(&not_a_map, peer())
        .expect("the reply");
    assert_eq!(to_xml(&reply), fixture("failed-credentials-llsd.llsd"));
}

/// A bad scope over LLSD throws into BaseHttpServer's catch, which answers
/// the 400 with no body.
#[test]
fn an_llsd_bad_scope_is_a_handler_error() {
    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);
    let llsd = from_xml(
        b"<llsd><map><key>first</key><string>Fixture</string><key>last</key><string>Resident</string><key>passwd</key><string>pw</string><key>scope_id</key><string>not-a-uuid</string></map></llsd>",
    )
    .expect("it decodes");
    assert_eq!(
        handlers.handle_llsd_login(&llsd, peer()),
        Err("Invalid UUID".to_string())
    );
}

// The bot's own call, end to end: `request.xml` through the decoder and the
// handler against `request.json`, whose members map is the deserializer's
// own record of the same body.

#[test]
fn the_bot_request_decodes_member_for_member_and_reaches_the_service() {
    let recorded = recording("request.json");
    let parsed = decoded(&fixture("request.xml"));
    assert_eq!(parsed.method, "login_to_simulator");
    let table = match &parsed.params[0] {
        XmlValue::Struct(table) => table,
        other => panic!("not a struct: {}", other.clr_type()),
    };
    let members = recorded["members"].as_object().expect("members");
    for (key, entry) in members {
        let value = table
            .get(key)
            .unwrap_or_else(|| panic!("member {key} missing"));
        assert_eq!(
            value.clr_type(),
            entry["type"].as_str().expect("type"),
            "{key}: the CLR type"
        );
        match value {
            XmlValue::Array(items) => {
                let recorded_items = entry["items"]
                    .as_array()
                    .unwrap_or_else(|| panic!("items {key}"));
                assert_eq!(items.len(), recorded_items.len(), "{key}: the item count");
                for (index, (item, recorded_item)) in items.iter().zip(recorded_items).enumerate() {
                    assert_eq!(
                        item.clr_type(),
                        recorded_item["type"].as_str().expect("type"),
                        "{key}[{index}]"
                    );
                    assert_eq!(
                        item.clr_string(),
                        recorded_item["value"].as_str().expect("value"),
                        "{key}[{index}]"
                    );
                }
            }
            other => {
                assert_eq!(
                    other.clr_string(),
                    entry["value"].as_str().expect("value"),
                    "{key}"
                );
            }
        }
    }

    let recorder = Recorder::default();
    let handlers = LLLoginHandlers::new(&recorder, false);
    handlers
        .handle_xmlrpc_login(&parsed.params, peer(), &appended())
        .expect("the reply");
    let logins = recorder.logins();
    assert_eq!(logins.len(), 1);
    assert_eq!(
        request_args(&logins[0]),
        recorded_args(&recorded["login_service_args"]),
        "the arguments the pinned handler read"
    );
    assert_eq!(logins[0].client_ip, peer());
    assert_eq!(
        logins[0].viewer_source,
        "192.0.2.10".parse::<IpAddr>().expect("ip")
    );
}

// The router: the real axum stack, the peer through the connect-info
// extension, and the recorded replies byte for byte.

struct Answer {
    status: StatusCode,
    content_type: String,
    cors: Option<String>,
    body: Vec<u8>,
}

async fn call_router(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
    peer: SocketAddr,
) -> Answer {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::from(body)).expect("request");
    // The peer the connect-info layer supplies in production; axum's own
    // test middleware stands in for it.
    let app = app
        .clone()
        .layer(axum::extract::connect_info::MockConnectInfo(peer));
    let response = app.oneshot(request).await.expect("service");
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let cors = response
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = axum::body::to_bytes(response.into_body(), 4_000_000)
        .await
        .expect("body")
        .to_vec();
    Answer {
        status,
        content_type,
        cors,
        body,
    }
}

fn router(proxy: bool) -> (Router, Arc<Recorder>) {
    let recorder = Arc::new(Recorder::default());
    let service: Arc<dyn LoginService> = recorder.clone();
    let http = LoginHttp::new(service, proxy);
    (http.into_router(), recorder)
}

/// The XML-RPC mode end to end: the bot's body over the wire, the recorded
/// reply byte for byte, the CORS header the found branch adds, and the
/// arguments the service received.
#[tokio::test]
async fn the_login_route_answers_the_recorded_reply() {
    let (app, recorder) = router(false);
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml")],
        fixture("request.xml"),
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.content_type, "text/xml");
    assert_eq!(answer.cors.as_deref(), Some("*"));
    assert_eq!(answer.body, fixture("failed-user-problem.xml"));
    let logins = recorder.logins();
    assert_eq!(logins.len(), 1);
    let recorded = recording("request.json");
    assert_eq!(
        request_args(&logins[0]),
        recorded_args(&recorded["login_service_args"])
    );
}

/// The LLSD mode end to end: the recorded form in, the recorded reply out.
#[tokio::test]
async fn the_llsd_route_answers_the_recorded_reply() {
    let (app, recorder) = router(false);
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "application/llsd+xml")],
        fixture("request-llsd.xml"),
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.content_type, "application/llsd+xml");
    // The LLSD branch carries no CORS header at the pin (1509–1516).
    assert_eq!(answer.cors, None);
    assert_eq!(answer.body, fixture("reply-llsd.xml"));
    assert_eq!(recorder.logins().len(), 1);
}

/// The statuses the pin answers around the two modes: the GET with no body
/// is the 404, the json-rpc content type is P1.11d's and this build answers
/// it the 404 (`docs/found/Q36a.md`), the listener-level OPTIONS 200 is not
/// this router's (the same record), a garbage body and a whitespace method
/// name are 404s, and the LLSD mode's decode, non-map and handler-throw
/// failures are 400s with no body.
#[tokio::test]
async fn the_modes_answer_the_statuses_the_pin_answers() {
    let (app, _recorder) = router(false);

    let answer = call_router(&app, "GET", "/", &[], Vec::new(), peer()).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(answer.body.is_empty());

    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "application/json-rpc")],
        br#"{"jsonrpc":"2.0","method":"login","id":1}"#.to_vec(),
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(answer.body.is_empty());

    // The pin answers OPTIONS at the listener level with 200 and three CORS
    // headers; this router answers it through the content-type switch, and
    // docs/found/Q36a.md records the gap.
    let answer = call_router(&app, "OPTIONS", "/", &[], Vec::new(), peer()).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);

    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml")],
        b"not xml at all".to_vec(),
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(answer.body.is_empty());

    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml")],
        b"<?xml version=\"1.0\"?><methodCall><methodName>   </methodName><params><param><value><struct/></value></param></params></methodCall>"
            .to_vec(),
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);

    // The LLSD mode: garbage, a non-map and a bad scope are the 400s the
    // pin's catch-all answers.
    for body in [
        b"not llsd".to_vec(),
        b"<llsd><string>x</string></llsd>".to_vec(),
        b"<llsd><map><key>first</key><string>F</string><key>last</key><string>L</string><key>passwd</key><string>p</string><key>scope_id</key><string>not-a-uuid</string></map></llsd>"
            .to_vec(),
    ] {
        let answer = call_router(
            &app,
            "POST",
            "/",
            &[("content-type", "application/llsd+xml")],
            body,
            peer(),
        )
        .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.body.is_empty());
    }
}

/// The two headers the dispatch reads off the request, end to end through the
/// real router: the script marker, which makes the appended caller a
/// `ScriptRequestEndPoint` and so names that type in the cast's fault, and
/// the param count, which moves `Params[3]` off the `X-Forwarded-For` header
/// onto the fourth wire param. Every byte compared here is
/// `fixtures/login/request-appended-params.json`'s, and the marker header is
/// sent exactly when the row records the marker, so a dispatch that read the
/// wire params alone, that always named `System.Net.IPEndPoint`, or that took
/// the address from the header instead of the param fails here too.
#[tokio::test]
async fn the_script_marker_and_the_param_shift_reach_the_handler() {
    let recorded = recording("request-appended-params.json");
    let cases = recorded["cases"].as_array().expect("cases");
    for (name, method) in [
        ("no-params-marked", "login_to_simulator"),
        ("two-params", "login_to_simulator"),
        ("four-params-ip", "login_to_simulator"),
    ] {
        let case = cases
            .iter()
            .find(|case| {
                case["case"].as_str() == Some(name) && case["method"].as_str() == Some(method)
            })
            .unwrap_or_else(|| panic!("the recording carries no {name} under {method}"));
        let (app, recorder) = router(false);
        let mut headers = vec![("content-type", "text/xml")];
        if case["marked"].as_bool().expect("marked") {
            headers.push(("x-secondlife-shard", "test-shard"));
        }
        let xff = case["xff"].as_str().expect("xff");
        if xff != "null" {
            headers.push(("x-forwarded-for", xff));
        }
        let answer = call_router(
            &app,
            "POST",
            "/",
            &headers,
            case["xml"].as_str().expect("xml").as_bytes().to_vec(),
            peer(),
        )
        .await;
        assert_eq!(answer.status, StatusCode::OK, "{name} under the router");
        assert_eq!(answer.content_type, "text/xml", "{name} under the router");
        assert_eq!(answer.cors.as_deref(), Some("*"), "{name} under the router");
        assert_eq!(
            answer.body,
            case["reply"].as_str().expect("reply").as_bytes(),
            "{name} under {method} through the router"
        );
        let logins = recorder.logins();
        if case["service_calls"].as_u64() == Some(1) {
            assert_eq!(logins.len(), 1, "{name} reached the service");
            assert_eq!(
                logins[0].client_ip.to_string(),
                case["client_ip"].as_str().expect("client_ip"),
                "{name} address through the router"
            );
        } else {
            assert!(logins.is_empty(), "{name} reached the service");
        }
    }
}

/// The not-found fault: 200, `text/xml`, the recorded bytes, and no CORS
/// header — the pin adds it on the found branch only (1261).
#[tokio::test]
async fn the_not_found_fault_carries_no_cors_header() {
    let (app, _recorder) = router(false);
    let body = call("no_such_method", &param(&s("first", "Fixture")));
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml")],
        body,
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.content_type, "text/xml");
    assert_eq!(answer.cors, None);
    assert_eq!(answer.body, fixture("fault-method-not-found.xml"));
}

/// A handler that throws: the `-32603` fault with the recorded text and the
/// CORS header, whose address is the connection's own even when the
/// forwarded header is present.
#[tokio::test]
async fn the_handler_fault_carries_the_peer_address_not_the_forwarded_one() {
    let (app, _recorder) = router(false);
    let body = call("login_to_simulator", "");
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[
            ("content-type", "text/xml"),
            ("x-forwarded-for", "203.0.113.9"),
        ],
        body,
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.cors.as_deref(), Some("*"));
    assert_eq!(answer.body, fixture("fault-login-no-params.xml"));
}

/// The gzip rule: either header equal to `gzip` decompresses, a corrupt
/// body is the logged 404.
#[tokio::test]
async fn gzip_bodies_decompress_and_corrupt_ones_are_404() {
    let (app, _recorder) = router(false);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&fixture("request.xml")).expect("write");
    let gzipped = encoder.finish().expect("finish");

    for header_name in ["content-encoding", "x-content-encoding"] {
        let answer = call_router(
            &app,
            "POST",
            "/",
            &[("content-type", "text/xml"), (header_name, "gzip")],
            gzipped.clone(),
            peer(),
        )
        .await;
        assert_eq!(answer.status, StatusCode::OK, "{header_name}");
        assert_eq!(
            answer.body,
            fixture("failed-user-problem.xml"),
            "{header_name}"
        );
    }

    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml"), ("content-encoding", "gzip")],
        b"this is not gzip".to_vec(),
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(answer.body.is_empty());
}

/// The bound both modes carry: the wire body and the decompressed one are
/// refused past 1 MiB under `http.post-body`, and each refusal is counted.
#[tokio::test]
async fn oversized_bodies_are_refused_and_counted() {
    let (app, _recorder) = router(false);
    let before = refuse_count(&ferroan_diag::metrics(), ferroan_diag::HTTP_POST_BODY);

    let oversized = vec![b'A'; 1024 * 1024 + 1];
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml")],
        oversized,
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);

    // The decompression bound: two megabytes of zeros gzip to a few
    // kilobytes and decode past the cap.
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(&vec![0u8; 2 * 1024 * 1024])
        .expect("write");
    let bomb = encoder.finish().expect("finish");
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml"), ("content-encoding", "gzip")],
        bomb,
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);

    let after = refuse_count(&ferroan_diag::metrics(), ferroan_diag::HTTP_POST_BODY);
    assert_eq!(after - before, 2, "both refusals are counted");
}

fn refuse_count(snapshot: &str, limit: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
    snapshot
        .lines()
        .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
        .unwrap_or(0)
}

/// The forwarded header through the router: the recorded address reaches the
/// service, and the classified address follows `HasProxy`.
#[tokio::test]
async fn the_forwarded_header_reaches_the_service() {
    let (app, recorder) = router(false);
    let body = call(
        "login_to_simulator",
        &param(&(s("first", "Fixture") + &s("last", "Resident") + &s("passwd", "pw"))),
    );
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[
            ("content-type", "text/xml"),
            ("x-forwarded-for", "203.0.113.9"),
        ],
        body.clone(),
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK);
    let logins = recorder.logins();
    assert_eq!(logins.len(), 1);
    assert_eq!(
        logins[0].client_ip,
        "203.0.113.9:0".parse::<SocketAddr>().expect("address")
    );
    assert_eq!(
        logins[0].viewer_source,
        "192.0.2.10".parse::<IpAddr>().expect("ip")
    );

    // With the proxy flag the classified address is the forwarded one.
    let (proxy_app, proxy_recorder) = router(true);
    call_router(
        &proxy_app,
        "POST",
        "/",
        &[
            ("content-type", "text/xml"),
            ("x-forwarded-for", "203.0.113.9"),
        ],
        body,
        peer(),
    )
    .await;
    let logins = proxy_recorder.logins();
    assert_eq!(logins.len(), 1);
    assert_eq!(
        logins[0].viewer_source,
        "203.0.113.9".parse::<IpAddr>().expect("ip")
    );
}

/// `set_login_level` through the router: the recorded faults and the
/// successful reply answer byte for byte, and a parsed level reaches the
/// service.
#[tokio::test]
async fn the_set_login_level_route_answers_the_recorded_faults() {
    let (app, recorder) = router(false);
    for (level, file) in [
        ("not-a-level", "fault-set-login-level.xml"),
        ("99999999999999", "fault-set-login-level-overflow.xml"),
        ("1,000", "fault-set-login-level-groups.xml"),
        (" junk ", "fault-set-login-level-padded.xml"),
        ("\u{A0}5", "fault-set-login-level-nbsp.xml"),
        (
            "&amp;\t&lt;&gt;\r\n&#11;",
            "fault-set-login-level-escapes.xml",
        ),
        (
            "&#0;&#8;&#12;&#31;\u{7F}",
            "fault-set-login-level-escapes-controls.xml",
        ),
    ] {
        let body = call(
            "set_login_level",
            &param(
                &(s("first", "Fixture")
                    + &s("last", "Resident")
                    + &s("passwd", "pw")
                    + &s("level", level)),
            ),
        );
        let answer = call_router(
            &app,
            "POST",
            "/",
            &[("content-type", "text/xml")],
            body,
            peer(),
        )
        .await;
        assert_eq!(answer.status, StatusCode::OK, "{level:?}");
        assert_eq!(answer.cors.as_deref(), Some("*"), "{level:?}");
        assert_eq!(answer.body, fixture(file), "{level:?}");
    }
    assert!(recorder.levels().is_empty());

    let body = call(
        "set_login_level",
        &param(
            &(s("first", "Fixture")
                + &s("last", "Resident")
                + &s("passwd", "pw")
                + &s("level", "2")),
        ),
    );
    let answer = call_router(
        &app,
        "POST",
        "/",
        &[("content-type", "text/xml")],
        body,
        peer(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(
        answer.body,
        fixture("reply-set-login-level.xml"),
        "the recorded success reply"
    );
    assert_eq!(recorder.levels().len(), 1);
}

// The connector's reads run through Nini Core's tolerance, which the recording
// pins: the pinned reader over an ini file the oracle wrote, then `GetBoolean`
// and `GetInt` on the section `LLLoginServiceInConnector` reads.

/// `fixtures/login/request-nini.json` replayed through `LoginSetup::open`:
/// every text the pinned Nini Core was fed and the answer its `GetBoolean` and
/// `GetInt` gave. The recording's `raw` column is what the reader stored after
/// its own trimming - a trailing no-break space and a leading space or tab go,
/// a leading no-break space, VT, FF, U+2000, U+3000 and every NUL stay - and
/// explains each verdict rather than being asserted here, because Ferroan's
/// reader is `ferroan-config`'s and not this row's. What is asserted is the
/// whole rule the two reads reproduce.
///
/// The recording's last four boolean rows hold the order of the two halves
/// apart, which no earlier row could: the reader trims first and keeps the
/// NUL, so `"true\u0000 "` stores `true\u0000` and reads, while `"\u0000 true"`,
/// `"true \u0000"` and `"true\t\u0000"` store text whose NULs `GetBoolean`
/// strips and leave white at an end the reader never saw, and each throws
/// `ArgumentException: Alias value not found`. A read that stripped the NULs
/// and then trimmed would answer `true` for all three.
#[test]
fn the_nini_rows_match_the_recording() {
    let recorded = recording("request-nini.json");
    assert_eq!(
        recorded["nini"].as_str().expect("the library"),
        "0.9.2.16",
        "the nini-core version NOTICE.md names"
    );
    let bools = recorded["booleans"].as_array().expect("booleans");
    let ints = recorded["integers"].as_array().expect("integers");
    assert_eq!(bools.len(), 36, "the recording's own boolean rows");
    assert_eq!(ints.len(), 28, "the recording's own integer rows");
    // Neither read's refusal branch may go unexercised: a recording where
    // every row answered would pass a read that never refuses anything.
    assert!(bools.iter().any(|row| row.get("value").is_some()));
    assert!(bools.iter().any(|row| row.get("exception").is_some()));
    assert!(ints.iter().any(|row| row.get("value").is_some()));
    assert!(ints.iter().any(|row| row.get("exception").is_some()));
    assert!(
        ints.iter().any(|row| row["exception"]
            .as_str()
            .is_some_and(|text| text.starts_with("OverflowException"))),
        "the recording carries an overflow row, so the two Int32 messages are told apart"
    );

    for row in bools {
        let input = row["input"].as_str().expect("input");
        let mut config = Config::default();
        config.set(SECTION, "LocalServiceModule", PIN_MODULE);
        config.set(SECTION, "HasProxy", input);
        match row.get("value") {
            Some(value) => assert_eq!(
                LoginSetup::open(&config)
                    .unwrap_or_else(|error| {
                        panic!("{input:?} reads as a Boolean in the pin: {error}")
                    })
                    .proxy,
                value.as_bool().expect("a Boolean"),
                "HasProxy {input:?}"
            ),
            None => {
                let exception = row["exception"].as_str().expect("exception");
                assert!(
                    exception.starts_with("ArgumentException"),
                    "{input:?}: {exception}"
                );
                let error = LoginSetup::open(&config).expect_err(input);
                assert_eq!(
                    error.to_string(),
                    format!("{SECTION} HasProxy is not true or false"),
                    "HasProxy {input:?}"
                );
            }
        }
    }

    for row in ints {
        let input = row["input"].as_str().expect("input");
        let mut config = Config::default();
        config.set(SECTION, "LocalServiceModule", PIN_MODULE);
        config.set(SECTION, "DOSRequestTimeFrameMS", input);
        match row.get("value") {
            Some(value) => {
                let number = value.as_i64().expect("an integer");
                let setup = LoginSetup::open(&config).unwrap_or_else(|error| {
                    panic!("{input:?} reads as an integer in the pin: {error}")
                });
                assert_eq!(
                    setup.dos.request_time_frame_ms,
                    i32::try_from(number).expect("the recording's integer fits an i32"),
                    "DOSRequestTimeFrameMS {input:?}"
                );
            }
            None => {
                let exception = row["exception"].as_str().expect("exception");
                let want = if exception.starts_with("OverflowException") {
                    format!("{SECTION} DOSRequestTimeFrameMS is outside the Int32 range")
                } else {
                    assert!(
                        exception.starts_with("FormatException"),
                        "{input:?}: {exception}"
                    );
                    format!("{SECTION} DOSRequestTimeFrameMS is not an integer")
                };
                let error = LoginSetup::open(&config).expect_err(input);
                assert_eq!(error.to_string(), want, "DOSRequestTimeFrameMS {input:?}");
            }
        }
    }
}

// The gating and the refusal: the section-only ini, the listed ini, the
// listed-without-section error and the refusal that names the module.

#[test]
fn the_gating_modes_select_the_same_section() {
    // Section only, no list: present means served.
    let mut config = Config::default();
    assert!(!LoginSetup::selected(&config, 8002).expect("selected"));
    config.set(SECTION, "LocalServiceModule", PIN_MODULE);
    assert!(LoginSetup::selected(&config, 8002).expect("selected"));

    // Listed with the pin's own entry on the network port: served.
    let mut config = Config::default();
    config.set(SECTION, "LocalServiceModule", PIN_MODULE);
    config.set(
        "ServiceList",
        "LLLoginServiceInConnector",
        &format!("8002/{CONNECTOR}"),
    );
    assert!(LoginSetup::selected(&config, 8002).expect("selected"));
    let setup = LoginSetup::open(&config).expect("opened");
    assert_eq!(setup.module, PIN_MODULE);

    // Listed on another port: a second listener this build does not open.
    let mut config = Config::default();
    config.set(SECTION, "LocalServiceModule", PIN_MODULE);
    config.set(
        "ServiceList",
        "LLLoginServiceInConnector",
        &format!("8004/{CONNECTOR}"),
    );
    assert!(LoginSetup::selected(&config, 8002).is_err());

    // Listed but section-less: the pin's own error text.
    let mut config = Config::default();
    config.set("Startup", "ServiceConnectors", CONNECTOR);
    let error = LoginSetup::selected(&config, 8002).expect_err("the section is missing");
    assert_eq!(error.to_string(), "No section LoginService in config file");
}

/// The refusal the process answers: it names the module the section
/// carries, and the reads before it keep the pin's texts.
#[test]
fn the_refusal_names_the_module_and_the_reads_keep_the_pin_texts() {
    let mut config = Config::default();
    config.set(SECTION, "LocalServiceModule", PIN_MODULE);
    let setup = LoginSetup::open(&config).expect("opened");
    assert_eq!(
        setup.refusal(),
        "the login section names OpenSim.Services.LLLoginService.dll:LLLoginService; this build does not serve a login service yet"
    );

    config.set(SECTION, "LocalServiceModule", "");
    assert_eq!(
        LoginSetup::open(&config).unwrap_err().to_string(),
        "No LocalServiceModule for LoginService in config file"
    );
}

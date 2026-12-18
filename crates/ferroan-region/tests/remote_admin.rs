#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The remote-admin listener, auth (P5.74, Q688) and the five P5.75b method
//! bodies (Q691), checked against `fixtures/remote-admin/`, which
//! `tools/remote-admin-oracle` writes from the pinned C# at Pin10
//! `7dbaf74dd6`.
//!
//! Nothing here is compared against a Ferroan round trip. `auth.json` carries
//! the reply the plugin's own `InvokeXmlRpcMethod` wrote, `http.json` the reply
//! the pinned `BaseHttpServer` gave to a real POST, `methods.json` the name
//! table lifted out of `RemoteAdminPlugin.cs`, `ini.json` the answers the
//! pin's own Nini gives for the shipped `RegionServerDefaults.ini`, and
//! `messages.json` the replies and the viewer deliveries the five bodies wrote
//! on seated presences.
//!
//! Regenerate with `cargo xtask remote-admin generate`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ferroan_region::config::RemoteAdminSettings;
use ferroan_region::remote_admin::{
    AdminRegion, BindPolicy, BindRefusal, CONSOLE_COMMAND_METHOD, MAX_REQUEST_BODY, METHOD_NAMES,
    RemoteAdmin, Reply, SERVER_ERROR_METHOD, SHIPPED_PASSWORD,
};
use ferroan_scene::terse::ViewerFeed;
use ferroan_scene::{AvatarLook, AvatarPacket, DeleteRights, Presence, TerrainFrame, ViewerLink};
use serde_json::Value;
use uuid::Uuid;

fn fixture(name: &str) -> Value {
    let path =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/remote-admin/").to_string() + name;
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {path}: {error}"));
    let value: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {path}: {error}"));
    // Every file the oracle writes carries the pin it was recorded at, so a
    // fixture left behind by an older pin cannot stand in for the current one.
    assert_eq!(
        value["revision"].as_str(),
        Some("7dbaf74dd6d4c520d31875b7e37a31fade29323a"),
        "{path} is recorded at Pin10"
    );
    value
}

/// The region's own HTTP port in this file's settings, never a remote-admin port.
const HTTP_PORT: u16 = 9000;

fn settings(password: &str, addresses: &[&str]) -> RemoteAdminSettings {
    RemoteAdminSettings {
        enabled: true,
        port: 0,
        bind_ip_address: String::new(),
        access_password: password.to_owned(),
        access_ip_addresses: addresses.iter().map(|text| (*text).to_owned()).collect(),
        enabled_methods: "all".to_owned(),
    }
}

/// A listener on an ephemeral loopback port, served the way `main.rs` serves a
/// server of its own.
async fn listener(admin: RemoteAdmin) -> String {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind an ephemeral port");
    let address = socket.local_addr().expect("the bound address");
    tokio::spawn(async move {
        axum::serve(
            socket,
            RemoteAdmin::router(Arc::new(admin))
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("the listener serves");
    });
    format!("http://{address}/")
}

/// Every auth case, byte for byte — through a real listener for the caller
/// the socket can present, and through the dispatch directly for a case
/// recorded against another caller, with the recorded caller itself.
///
/// A case whose body did not run has a complete pin reply, so the bytes must
/// match. A case whose body did run carries the member the fixture's own
/// stub handler added in place of the body, so its recorded bytes are the
/// stub's and are not compared; what the recording settles for those cases
/// is the member set the pin's passing checks leave — the stub's member
/// alone, with no `accepted` and nothing else — and the test reads that set
/// out of `reply_members` rather than restating it. Since Q691 the recorded
/// method, `admin_broadcast`, has a real body: for it the test asserts the
/// pin's whole reply to that request on a listener with no scene, read out
/// of `fixtures/remote-admin/messages.json`'s empty-host broadcast case,
/// which records the same reply from a real scene — the flags set before
/// the walk and the walk's answer out of the reply; every other name still
/// has no body, and answers the catch shape below.
#[tokio::test]
async fn the_pins_failure_is_the_answer() {
    let recorded = fixture("auth.json");
    for case in recorded["cases"].as_array().expect("an array") {
        let label = case["label"].as_str().expect("a label");
        let password = case["configured_password"].as_str().expect("a password");
        let addresses: Vec<&str> = case["access_ip_addresses"]
            .as_array()
            .expect("an array")
            .iter()
            .map(|entry| entry.as_str().expect("an address"))
            .collect();
        let admin = RemoteAdmin::new(&settings(password, &addresses))
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        let request = case["request"].as_str().expect("a request").to_owned();
        // The listener can only present the caller it connects from, so a
        // case recorded against another caller — the IPv4-mapped IPv6 one,
        // which 228's `ToString` prints in its IPv6 form and an IPv4-written
        // list entry misses — is driven through `handle` with the recorded
        // caller, and asserts the same recorded answer.
        let caller_text = case["caller"].as_str().expect("a caller");
        if caller_text != "127.0.0.1" {
            let caller: std::net::IpAddr = caller_text
                .parse()
                .unwrap_or_else(|e| panic!("{label}: {e}"));
            let bytes = match admin.handle(request.as_bytes(), caller, false).await {
                Reply::Xml { body, .. } => body,
                Reply::NotFound => {
                    panic!(
                        "{label}: the recorded caller's answer is a 404, which the plugin's method does not answer"
                    )
                }
                Reply::TooLarge => {
                    panic!(
                        "{label}: the recorded caller's answer is a 413, which the plugin's method does not answer"
                    )
                }
            };
            assert_recorded_reply(case, label, &bytes);
            continue;
        }
        let url = listener(admin).await;
        let response = reqwest::Client::new()
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "text/xml")
            .body(request)
            .send()
            .await
            .expect("the listener answers");

        assert_eq!(response.status().as_u16(), 200, "{label}: the status");
        assert_eq!(
            header(&response, "content-type"),
            "text/xml",
            "{label}: the content type"
        );
        assert_eq!(
            header(&response, "connection"),
            "close",
            "{label}: the plugin registers every handler with keepAlive false"
        );
        assert_eq!(
            header(&response, "access-control-allow-origin"),
            "*",
            "{label}: a method was found, so 1258 adds the CORS header"
        );
        let bytes = response.bytes().await.expect("the reply body").to_vec();
        assert_recorded_reply(case, label, &bytes);
    }
}

/// What the recording settles for one case: the pin's whole reply for a case
/// whose body did not run, and for one whose body did, the member set its
/// passing checks leave plus — since Q691 — the pin's whole reply to a
/// request whose method now has a real body.
fn assert_recorded_reply(case: &serde_json::Value, label: &str, bytes: &[u8]) {
    if case["body_ran"].as_bool().expect("a flag") {
        // The pin's passing reply, read from the recording: the fixture's
        // stub handler adds `body_ran` and nothing else, because neither
        // check writes a member on the pass — `accepted` appears only where
        // a check threw. The stub's bytes are not Ferroan's answer for a
        // ported body, so for the one method these six cases drive the test
        // asserts the pin's whole reply instead, read out of
        // `messages.json` below rather than restated — and for every other
        // name the catch shape still proves the absence of `accepted`.
        let expected: serde_json::Value = serde_json::json!([
            { "name": "body_ran", "type": "Boolean", "value": 1 }
        ]);
        assert_eq!(
            case["reply_members"], expected,
            "{label}: the pin's passing reply is the fixture handler's member alone, so no check wrote one"
        );
        let request = case["request"].as_str().expect("a request");
        let method = request
            .split("<methodName>")
            .nth(1)
            .and_then(|rest| rest.split("</methodName>").next())
            .expect("a method name");
        let got = members(bytes);
        if method == "admin_broadcast" {
            // Q691's body on a listener with no scene: 444–445 sets both
            // flags before the walk, and the walk the empty manager answers
            // adds nothing — the same reply `messages.json` records from the
            // empty scene, whose walk found no presence either. The expected
            // bytes are read out of the recording, not restated: the
            // empty-host case is the listener's own answer at the pin, and
            // the member order inside it is the reply's ordinal one.
            let recorded = fixture("messages.json");
            let empty_host = recorded["cases"]
                .as_array()
                .expect("an array")
                .iter()
                .find(|case| {
                    case["label"].as_str()
                        == Some("the broadcast over an empty host still answers accepted")
                })
                .expect("the recording's empty-host broadcast case");
            assert_eq!(
                bytes,
                hex(empty_host["reply_hex"].as_str().expect("hex")),
                "{label}: the pin's broadcast reply, member set and values"
            );
        } else {
            assert!(
                !got.iter().any(|(name, _)| name == "accepted"),
                "{label}: no check threw, so `accepted` is absent: {got:?}"
            );
            assert_eq!(
                got,
                vec![
                    ("error".to_owned(), "string".to_owned()),
                    ("success".to_owned(), "boolean".to_owned()),
                ],
                "{label}: the body this build does not have, in the shape the pin's catch at 232-239 writes"
            );
        }
    } else {
        assert_eq!(
            bytes,
            hex(case["reply_hex"].as_str().expect("hex")),
            "{label}: the reply the pinned InvokeXmlRpcMethod wrote"
        );
    }
}

/// The dispatch decisions, from the pinned `BaseHttpServer` over a real socket.
#[tokio::test]
async fn the_dispatch_is_the_pinned_one() {
    let recorded = fixture("http.json");
    // The fault code cannot be read back out of a recorded reply, because the
    // reply's member order is the pin's per-process hash order, so `http.json`
    // records the whole `XmlRpcErrorCodes` table and this takes the one code the
    // row answers from it. Reading it here rather than from the constant is the
    // point: the per-case assertion below formats a code into the reply it
    // expects, so a constant compared only against itself cannot fail, and
    // without this line nothing in the crate held `-32601` but its definition.
    let codes = recorded["error_codes"]
        .as_object()
        .expect("an object of codes");
    let fault_code = codes["SERVER_ERROR_METHOD"]
        .as_str()
        .expect("a recorded code");
    assert_eq!(
        fault_code,
        SERVER_ERROR_METHOD.to_string(),
        "the fault code this row answers is not the pin's XmlRpcErrorCodes.SERVER_ERROR_METHOD"
    );
    let admin = RemoteAdmin::new(&settings("s3cret-pass", &[])).expect("a listener");
    let base = listener(admin).await.trim_end_matches('/').to_owned();
    for case in recorded["cases"].as_array().expect("an array") {
        let label = case["label"].as_str().expect("a label");
        let body: Vec<u8> = hex(case["request_hex"].as_str().expect("hex"));
        let content_type = case["content_type"].as_str().expect("a content type");
        let url = format!("{}{}", base, case["path"].as_str().expect("a path"));
        // The fixture records the method too: `HandleRequest` answers OPTIONS
        // before it tests the path (622-637), and a GET at the root reaches the
        // XML-RPC dispatch like a POST does (639 never tests the method).
        let method = match case["method"].as_str().expect("a method") {
            "OPTIONS" => reqwest::Method::OPTIONS,
            "GET" => reqwest::Method::GET,
            "POST" => reqwest::Method::POST,
            other => panic!("{label}: the fixture records an unexpected method {other}"),
        };
        let mut request = reqwest::Client::new()
            .request(method, &url)
            .body(body.clone());
        if !content_type.is_empty() {
            request = request.header(reqwest::header::CONTENT_TYPE, content_type);
        }
        // 1158 reads either header, so a recorded gzip case is replayed with
        // the header the pin saw and not with one Ferroan invented.
        let encoding = case["content_encoding"].as_str().expect("an encoding");
        if !encoding.is_empty() {
            let name = case["encoding_header"].as_str().expect("a header name");
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .expect("a header name the fixture records");
            request = request.header(name, encoding);
        }
        let response = request.send().await.expect("the listener answers");
        assert_eq!(
            response.status().as_u16(),
            case["status"].as_u64().expect("a status") as u16,
            "{label}: the status"
        );
        assert_eq!(
            header(&response, "connection"),
            case["connection"].as_str().expect("a connection"),
            "{label}: the connection policy"
        );
        assert_eq!(
            header(&response, "access-control-allow-origin"),
            case["access_control_allow_origin"]
                .as_str()
                .expect("a cors value"),
            "{label}: the CORS header, which 1258 adds only when a method was found"
        );
        let reply_type = header(&response, "content-type");
        let bytes = response.bytes().await.expect("the reply body").to_vec();
        // A case whose body ran carries the fixture's own member, so its length
        // is the pin's and not Ferroan's; the length is compared only where the
        // whole reply is the pin's.
        let complete = !case["reply"].to_string().contains("body_ran");
        if complete {
            assert_eq!(
                bytes.len(),
                case["reply_length"].as_u64().expect("a length") as usize,
                "{label}: the reply length"
            );
            assert_eq!(
                reply_type,
                case["reply_content_type"].as_str().expect("a content type"),
                "{label}: the reply content type"
            );
        }
        if case["reply"].get("fault").is_some() {
            let plain = std::str::from_utf8(&bytes).expect("a reply is UTF-8");
            assert!(
                plain.contains(&format!("<i4>{fault_code}</i4>")),
                "{label}: the fault code is not the pin's recorded SERVER_ERROR_METHOD: {plain}"
            );
            // The fault string carries the requested method name, which a caller
            // controls, so the fixture records its bytes and the pinned writer's
            // escaping of them is compared rather than assumed.
            const OPEN: &str = "<name>faultString</name><value><string>";
            let open = plain
                .find(OPEN)
                .map(|start| start + OPEN.len())
                .expect("a fault string");
            let end = plain[open..]
                .find("</string>")
                .map(|stop| open + stop)
                .expect("the end of the fault string");
            assert_eq!(
                hex(case["fault_string_hex"].as_str().expect("hex")),
                bytes[open..end].to_vec(),
                "{label}: the fault string the pinned writer escaped: {plain}"
            );
        }
        // The oracle dumps the reply's root attributes beside its bytes, and this
        // test compares a reply's length rather than its whole body, so the dump
        // is the only place a root attribute would show. The pin answers a bare
        // `<methodResponse>`, and a case that answered nothing records `empty`
        // and has no root at all rather than a root with none.
        match case["reply"].get("root_attributes") {
            Some(attributes) => assert!(
                attributes.as_object().expect("an object").is_empty(),
                "{label}: the pin's reply root carries attributes"
            ),
            None => assert_eq!(
                case["reply"]["empty"].as_bool(),
                Some(true),
                "{label}: a reply with neither root attributes nor a root"
            ),
        }
    }
}

/// `port = 0` puts the dispatch on the region's own server's root and changes
/// nothing else about it.
#[tokio::test]
async fn the_shared_server_answers_only_its_root() {
    let admin = Arc::new(RemoteAdmin::new(&settings("s3cret-pass", &[])).expect("a listener"));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = socket.local_addr().expect("the address");
    // A stand-in for the caps fallback, which answers 404 with no body for a
    // path the region does not serve.
    let app = axum::Router::new()
        .fallback(not_found)
        .layer(axum::middleware::from_fn_with_state(
            admin,
            RemoteAdmin::middleware,
        ));
    tokio::spawn(async move {
        axum::serve(
            socket,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("the listener serves");
    });
    let base = format!("http://{address}");
    let client = reqwest::Client::new();

    // A body the dispatch answers if it ever sees one: `admin_broadcast` with a
    // password the pin refuses, which `fixtures/remote-admin/http.json` records
    // as 200 and a `wrong password` fault carrying `Access-Control-Allow-Origin:
    // *`. The two requests below must pass the middleware on, and an empty or
    // unparsable body answers 404 from the dispatch too, so only a body that
    // would answer 200 tells the two guards from no guards at all.
    let dispatchable = "<methodCall><methodName>admin_broadcast</methodName><params><param><value><struct>\
                        <member><name>password</name><value><string>nope</string></value></member>\
                        </struct></value></param></params></methodCall>";

    let wrong = client
        .post(format!("{base}/"))
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(dispatchable.to_owned())
        .send()
        .await
        .expect("the root answers");
    assert_eq!(wrong.status().as_u16(), 200);
    assert!(
        String::from_utf8_lossy(&wrong.bytes().await.expect("the reply"))
            .contains("wrong password"),
        "the root reached the auth"
    );

    let elsewhere = client
        .post(format!("{base}/simstatus"))
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(dispatchable.to_owned())
        .send()
        .await
        .expect("another path answers");
    assert_eq!(
        elsewhere.status().as_u16(),
        404,
        "a path that is not the root is not dispatched to XML-RPC (HandleRequest 639)"
    );
    assert!(
        elsewhere
            .headers()
            .get(reqwest::header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none(),
        "the dispatch's CORS header is not on a reply the middleware passed on"
    );

    let options = client
        .request(reqwest::Method::OPTIONS, format!("{base}/"))
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(dispatchable.to_owned())
        .send()
        .await
        .expect("OPTIONS answers");
    assert_eq!(
        options.status().as_u16(),
        404,
        "OPTIONS at the root still reaches the fallback, as it does when remote admin is off"
    );
    assert!(
        options
            .headers()
            .get(reqwest::header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none(),
        "the pin answers OPTIONS itself before the path test (622-637); Ferroan's \
         shared server passes it to the region, which answers it as it does today \
         (docs/found/Q688.md)"
    );
}

/// `root_with` reads the caller from the connect-info extension and refuses
/// without it: a listener that cannot know the caller's address cannot satisfy
/// the address list, and refusing is the only answer that is not a guess. The
/// test pins that refusal branch. The production carry is pinned in the region
/// binary, not here: `serve` and the binary's own
/// `the_shared_mount_dispatches_the_root` both mount through
/// `shared_http_service` (`crates/ferroan-region/src/main.rs`), which carries
/// the extension over a real socket, so a wiring change that drops it fails
/// that test (Q688's first-pass review).
#[tokio::test]
async fn a_root_request_with_no_connect_info_is_refused() {
    let admin = Arc::new(RemoteAdmin::new(&settings("s3cret-pass", &[])).expect("a listener"));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = socket.local_addr().expect("the address");
    // The same app as `the_shared_server_answers_only_its_root`, served with
    // the plain Router and therefore without the extension.
    let app = axum::Router::new()
        .fallback(not_found)
        .layer(axum::middleware::from_fn_with_state(
            admin,
            RemoteAdmin::middleware,
        ));
    tokio::spawn(async move {
        axum::serve(socket, app).await.expect("the listener serves");
    });
    // A body the dispatch would answer 200 for if it ever saw one with an
    // address — the wrong-password `admin_broadcast` the test above sends —
    // so the 404 below can only come from the refusal and not from an
    // unparsable body.
    let body = "<methodCall><methodName>admin_broadcast</methodName><params><param><value><struct>\
                   <member><name>password</name><value><string>nope</string></value></member>\
                   </struct></value></param></params></methodCall>";
    let refused = reqwest::Client::new()
        .post(format!("http://{address}/"))
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(body.to_owned())
        .send()
        .await
        .expect("the refusal answers");
    assert_eq!(
        refused.status().as_u16(),
        404,
        "no connect info carries no caller address, and the refusal answers 404"
    );
    assert!(
        refused.bytes().await.expect("the reply").is_empty(),
        "the refusal carries no body, as `Reply::NotFound` writes"
    );
}

async fn not_found() -> (axum::http::StatusCode, String) {
    (axum::http::StatusCode::NOT_FOUND, String::new())
}

/// A declared length past the bound is refused before the body is read, the way
/// `HttpRequest.cs` 327-328 answers, so no 250 MiB is ever allocated.
#[tokio::test]
async fn an_oversized_body_is_refused() {
    let admin = RemoteAdmin::new(&settings("s3cret-pass", &[])).expect("a listener");
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = socket.local_addr().expect("the address");
    tokio::spawn(async move {
        axum::serve(
            socket,
            RemoteAdmin::router(Arc::new(admin))
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("the listener serves");
    });
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("connect");
    let request = format!(
        "POST / HTTP/1.1\r\nHost: {address}\r\nContent-Type: text/xml\r\n\
         Content-Length: {}\r\n\r\nx",
        MAX_REQUEST_BODY as u64 + 1
    );
    stream.write_all(request.as_bytes()).await.expect("write");
    stream.flush().await.expect("flush");
    let mut head = [0_u8; 512];
    let read = stream.read(&mut head).await.expect("read");
    let head = String::from_utf8_lossy(&head[..read]).to_string();
    assert!(
        head.starts_with("HTTP/1.1 413"),
        "the declared length is past the bound: {head}"
    );
}

/// A gzip body past the bound is refused while it is being inflated.
///
/// The declared `Content-Length` check above says nothing about what a
/// compressed stream holds, so `handle` bounds the decoder with a `take` one
/// byte past the cap instead of checking the length after `read_to_end`, which
/// would admit a few hundred KiB of gzip that expands to gigabytes and allocate
/// all of it first. This body tells the two apart. It inflates to twice the cap
/// and is then cut short near the end of its wire, so a reader that inflates the
/// whole stream runs into the cut and answers the 404 a body it could not decode
/// gets, while the bounded reader stops at cap+1 bytes — about half the wire,
/// well in front of the cut — never sees it, and answers 413. The wire stays
/// small because the buffer is one repeated byte, and the listener still answers
/// a normal request afterwards.
///
/// The refusal is not asserted against `ferroan_diag`'s counter here: that
/// counter is process-global and `an_oversized_body_is_refused` raises the same
/// id from another thread of the same binary, so a delta would be a race rather
/// than a proof. The status is what tells the bounded reader from one that
/// inflates the whole stream, and that is what this test is for.
#[tokio::test]
async fn a_gzip_body_past_the_bound_is_refused_while_it_inflates() {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    // Twice the cap, so that cutting the last hundredth off the wire still
    // leaves close to twice the cap in front of the cut. The buffer is one
    // repeated byte, which is what keeps the wire small.
    let chunk = vec![b'a'; 1 << 20];
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut inflated = 0_usize;
    while inflated < MAX_REQUEST_BODY.saturating_mul(2) {
        encoder
            .write_all(&chunk)
            .expect("the encoder takes a chunk");
        inflated += chunk.len();
    }
    let mut wire = encoder.finish().expect("the stream completes");
    assert!(
        wire.len() * 8 < MAX_REQUEST_BODY,
        "the wire is small: {} bytes for {} inflated",
        wire.len(),
        inflated
    );
    // Cut near the end rather than dropping only the eight-byte trailer, so the
    // stream is incomplete in its deflate data and cannot decode to its end.
    let dropped = (wire.len() / 100).max(8);
    assert!(
        dropped < wire.len(),
        "the wire is too short to cut: {dropped} of {}",
        wire.len()
    );
    wire.truncate(wire.len() - dropped);

    let base = listener(RemoteAdmin::new(&settings("s3cret-pass", &[])).expect("a listener")).await;
    let response = reqwest::Client::new()
        .post(&base)
        .header(reqwest::header::CONTENT_ENCODING, "gzip")
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(wire)
        .send()
        .await
        .expect("the listener answers");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::PAYLOAD_TOO_LARGE,
        "a body past the bound while it inflates is 413, not the 404 a body that \
         could not be decoded gets: the bounded reader stopped before the cut"
    );

    // The listener is still serving, and the refusal did not take it down.
    let again = reqwest::Client::new()
        .post(&base)
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(
            "<methodCall><methodName>admin_broadcast</methodName><params><param><value><struct>\
             <member><name>password</name><value><string>nope</string></value></member>\
             </struct></value></param></params></methodCall>",
        )
        .send()
        .await
        .expect("the listener answers again");
    assert_eq!(
        again.status().as_u16(),
        200,
        "the listener is still serving after a refused body"
    );
}

/// A body deeper than the XML reader follows is a refused body, not a crash.
///
/// `Value::parse` walks the tree `ferroan_llsd::xml::parse_document` already
/// built, and that reader stops at 256 levels of nesting and reports
/// `llsd.xml-depth` (`crates/ferroan-llsd/src/xml.rs` 30 and 301-307), so the
/// recursion this row's dispatch performs cannot grow past it however deep the
/// body is and no second bound is needed here. The body below is about 900
/// elements deep, three times past that bound, and answers the 404 a refused
/// body answers; the listener is still serving after it.
#[tokio::test]
async fn a_body_deeper_than_the_xml_reader_is_refused() {
    let admin = RemoteAdmin::new(&settings("s3cret-pass", &[])).expect("a listener");
    let base = listener(admin).await;
    let client = reqwest::Client::new();

    let deep = "<methodCall><methodName>admin_broadcast</methodName><params><param><value>"
        .to_owned()
        + &"<array><data><value>".repeat(300)
        + &"</value></data></array>".repeat(300)
        + "</value></param></params></methodCall>";
    assert!(deep.len() > 8_000, "the body is deep, not merely long");

    let refused = client
        .post(&base)
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(deep)
        .send()
        .await
        .expect("the deep body answers");
    assert_eq!(
        refused.status().as_u16(),
        404,
        "a body past the reader's depth bound is refused, as 1176-1189 refuses one"
    );
    assert_eq!(
        refused.bytes().await.expect("the reply").len(),
        0,
        "the 404 carries no body, as the recorded cases do"
    );

    let after = client
        .post(&base)
        .header(reqwest::header::CONTENT_TYPE, "text/xml")
        .body(
            "<methodCall><methodName>admin_broadcast</methodName><params><param><value><struct>\
             <member><name>password</name><value><string>nope</string></value></member>\
             </struct></value></param></params></methodCall>"
                .to_owned(),
        )
        .send()
        .await
        .expect("the listener still serves");
    assert_eq!(
        after.status().as_u16(),
        200,
        "the listener survived a body three times the reader's depth bound"
    );
}

/// The name table is the pin's, in the pin's order.
#[test]
fn the_name_table_is_the_pinned_one() {
    let recorded = fixture("methods.json");
    let pinned: Vec<String> = recorded["names"]
        .as_array()
        .expect("an array of names")
        .iter()
        .map(|entry| entry["name"].as_str().expect("a name").to_owned())
        .collect();
    let mut ferroan: Vec<String> = METHOD_NAMES.iter().map(|name| (*name).to_owned()).collect();
    ferroan.push(CONSOLE_COMMAND_METHOD.to_owned());
    assert_eq!(
        ferroan, pinned,
        "the registered names must match RemoteAdminPlugin.cs in source order"
    );
    assert_eq!(recorded["count"].as_u64(), Some(ferroan.len() as u64));
}

/// The lines the row cites are the lines the code is on.
#[test]
fn the_cited_lines_hold_the_cited_code() {
    let anchors = fixture("methods.json")["anchors"]
        .as_object()
        .expect("an object")
        .clone();
    for (key, expected) in [
        ("enabled_methods_default", 170),
        ("console_command_guard", 176),
        ("all_branch", 181),
        ("add_handler_all", 185),
        ("whitelist_branch", 190),
        ("add_handler_whitelist", 192),
        ("catch_null_reference", 197),
    ] {
        assert_eq!(
            anchors[key].as_u64(),
            Some(expected),
            "{key} is not on the line the row cites"
        );
    }
    // The number is half of the claim and the text is the other half: 181
    // registers every name for an empty key *and* for `"all"`, and a needle
    // search for `enabledMethods.ToLower() == "all"` cannot show the second
    // half. `anchor_lines` carries each line out of the pin, so the empty-key
    // reading `the_whitelist_is_the_pins_and_an_unknown_name_stops_startup`
    // rests on the pin's own source and not on a reading of it.
    let lines = fixture("methods.json")["anchor_lines"]
        .as_object()
        .expect("an object")
        .clone();
    for (key, expected) in [
        (
            "enabled_methods_default",
            r#"string enabledMethods = m_config.GetString("enabled_methods", "all");"#,
        ),
        (
            "console_command_guard",
            "if (!String.IsNullOrEmpty(enabledMethods))",
        ),
        (
            "all_branch",
            r#"if (enabledMethods.ToLower() == "all" || String.IsNullOrEmpty(enabledMethods))"#,
        ),
        (
            "whitelist_branch",
            "foreach (string enabledMethod in enabledMethods.Split('|'))",
        ),
        (
            "add_handler_all",
            "m_httpServer.AddXmlRPCHandler(method, availableMethods[method], false);",
        ),
        (
            "add_handler_whitelist",
            "m_httpServer.AddXmlRPCHandler(enabledMethod, availableMethods[enabledMethod], false);",
        ),
        ("catch_null_reference", "catch (NullReferenceException)"),
    ] {
        assert_eq!(
            lines[key].as_str().expect("the recorded text"),
            expected,
            "{key} is not the line the row cites"
        );
    }
}

/// A configured name the plugin does not register stops startup (TB242), and
/// the whitelist is registered exactly as 176-194 registers it.
#[test]
fn the_whitelist_is_the_pins_and_an_unknown_name_stops_startup() {
    let recorded = fixture("methods.json");
    let pinned: Vec<String> = recorded["names"]
        .as_array()
        .expect("an array of names")
        .iter()
        .map(|entry| entry["name"].as_str().expect("a name").to_owned())
        .collect();
    let console = pinned
        .iter()
        .position(|name| name == CONSOLE_COMMAND_METHOD)
        .expect("the console command is in the pinned table");
    let without_console: Vec<String> = pinned
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != console)
        .map(|(_, name)| name.to_owned())
        .collect();

    // An empty key is not a whitelist. 181 reads
    // `enabledMethods.ToLower() == "all" || String.IsNullOrEmpty(enabledMethods)`
    // and `anchor_lines` records that text out of the pin, so the empty half is
    // the pin's and not a reading of it; 176 guards the console command on
    // `!String.IsNullOrEmpty(enabledMethods)`, so an empty key registers the
    // other names and not it. Both sides of the two comparisons below come from
    // the fixture, so neither follows a change to `METHOD_NAMES`.
    assert_eq!(
        ferroan_region::remote_admin::registered_names(""),
        without_console,
        "an empty key registers every pinned name but the console command"
    );
    assert_eq!(
        ferroan_region::remote_admin::registered_names("all"),
        pinned,
        "\"all\" registers the pinned table in source order"
    );

    for (configured, expected) in [
        ("admin_nope", "admin_nope"),
        ("admin_broadcast ", "admin_broadcast "),
        ("Admin_Broadcast", "Admin_Broadcast"),
        ("admin_broadcast|admin_nope", "admin_nope"),
    ] {
        let error = RemoteAdmin::new(&RemoteAdminSettings {
            enabled_methods: configured.to_owned(),
            ..settings("s3cret-pass", &[])
        })
        .err()
        .unwrap_or_else(|| panic!("{configured:?} must be refused (TB242)"));
        assert_eq!(error.0, expected, "{configured:?}");
    }

    // 190-192 registers the configured names and nothing else: split on `|`, in
    // the order they were written, with no lookup into the table, which is why
    // `Admin_Broadcast` above is refused rather than matched.
    for (configured, expected) in [
        ("all", pinned.clone()),
        ("ALL", pinned.clone()),
        ("admin_broadcast", vec!["admin_broadcast".to_owned()]),
        (
            "admin_broadcast|admin_alert_user",
            vec!["admin_broadcast".to_owned(), "admin_alert_user".to_owned()],
        ),
        (
            CONSOLE_COMMAND_METHOD,
            vec![CONSOLE_COMMAND_METHOD.to_owned()],
        ),
    ] {
        assert_eq!(
            ferroan_region::remote_admin::registered_names(configured),
            expected,
            "enabled_methods = {configured:?}"
        );
    }
}

/// The bind policy: off unless enabled, and refused without a usable password.
#[test]
fn the_bind_policy_follows_section_5_item_4() {
    let mut off = settings(SHIPPED_PASSWORD, &[]);
    off.enabled = false;
    assert_eq!(RemoteAdmin::bind_policy(&off, HTTP_PORT), BindPolicy::Off);

    let empty = RemoteAdminSettings {
        access_password: String::new(),
        ..settings("", &[])
    };
    assert_eq!(
        RemoteAdmin::bind_policy(&empty, HTTP_PORT),
        BindPolicy::Refused(BindRefusal::EmptyPassword)
    );
    assert_eq!(
        &*BindRefusal::EmptyPassword.reason(),
        "access_password is empty"
    );

    let shipped = settings(SHIPPED_PASSWORD, &[]);
    assert_eq!(
        RemoteAdmin::bind_policy(&shipped, HTTP_PORT),
        BindPolicy::Refused(BindRefusal::ShippedPassword)
    );
    assert_eq!(
        &*BindRefusal::ShippedPassword.reason(),
        "access_password is still the shipped word"
    );

    assert_eq!(
        RemoteAdmin::bind_policy(&shipped, HTTP_PORT),
        BindPolicy::Refused(BindRefusal::ShippedPassword)
    );
    let chosen = settings("s3cret-pass", &[]);
    assert_eq!(
        RemoteAdmin::bind_policy(&chosen, HTTP_PORT),
        BindPolicy::Shared
    );

    let mut listening = settings("s3cret-pass", &[]);
    listening.port = 9001;
    assert_eq!(
        RemoteAdmin::bind_policy(&listening, HTTP_PORT),
        BindPolicy::Listen {
            address: None,
            port: 9001
        }
    );
    listening.bind_ip_address = "192.0.2.9".to_owned();
    assert_eq!(
        RemoteAdmin::bind_policy(&listening, HTTP_PORT),
        BindPolicy::Listen {
            address: Some("192.0.2.9".parse().expect("an address")),
            port: 9001
        }
    );

    // RemoteAdminPlugin.cs 120 parses with IPAddress.Parse, so an address that
    // is not one throws there and no listener is created. Falling back to every
    // interface is the other way a typo moves a listener, so this refuses.
    listening.bind_ip_address = "admin.example".to_owned();
    assert_eq!(
        RemoteAdmin::bind_policy(&listening, HTTP_PORT),
        BindPolicy::Refused(BindRefusal::BadAddress("admin.example".to_owned()))
    );
    assert_eq!(
        &*BindRefusal::BadAddress("admin.example".to_owned()).reason(),
        "[RemoteAdmin] bind_ip_address \"admin.example\" is not an IP address"
    );
    // 119-120 parses before 121 asks for the server, so a bad address is refused
    // even where the port is zero and the address would not be used.
    listening.port = 0;
    assert_eq!(
        RemoteAdmin::bind_policy(&listening, HTTP_PORT),
        BindPolicy::Refused(BindRefusal::BadAddress("admin.example".to_owned()))
    );
}

/// `MainServer.GetHttpServer` 382–385 answers the default server when the
/// requested port is its own, so the remote admin shares the region's server
/// instead of trying to bind a port already taken.
#[test]
fn the_region_port_is_shared_and_not_a_second_listener() {
    let mut settings = settings("s3cret-pass", &[]);
    settings.port = HTTP_PORT;
    assert_eq!(
        RemoteAdmin::bind_policy(&settings, HTTP_PORT),
        BindPolicy::Shared
    );
    settings.port = HTTP_PORT + 1;
    assert_eq!(
        RemoteAdmin::bind_policy(&settings, HTTP_PORT),
        BindPolicy::Listen {
            address: None,
            port: HTTP_PORT + 1
        }
    );
}

/// The shipped file's section reads as the pin's Nini reads it.
#[test]
fn the_shipped_section_is_off_and_keeps_its_word() {
    let shipped = fixture("ini.json")["shipped"]
        .as_object()
        .expect("an object")
        .clone();
    for key in [
        "enabled",
        "port",
        "access_password",
        "access_ip_addresses",
        "bind_ip_address",
        "enabled_methods",
    ] {
        assert_eq!(shipped[key]["ok"], Value::Bool(true), "{key} reads");
    }
    assert_eq!(shipped["enabled"]["value"], Value::from("False"));
    assert_eq!(shipped["port"]["value"], Value::from("0"));
    assert_eq!(shipped["access_password"]["value"], Value::from("unknown"));
    assert_eq!(shipped["access_ip_addresses"]["value"], Value::from(""));
    assert_eq!(shipped["bind_ip_address"]["value"], Value::from(""));
    assert_eq!(shipped["enabled_methods"]["value"], Value::from("all"));
    // `enabled = false` binds nothing, so the shipped word never reaches a check.
    let mut off = settings(SHIPPED_PASSWORD, &[]);
    off.enabled = false;
    assert_eq!(RemoteAdmin::bind_policy(&off, HTTP_PORT), BindPolicy::Off);
}

/// Nini answers only `true` and `false`, in any case, and throws on the rest.
/// Ferroan's reader must not be more generous.
#[test]
fn nini_answers_only_true_and_false() {
    let probes = fixture("ini.json")["boolean_probes"]
        .as_array()
        .expect("an array")
        .clone();
    let mut accepted = 0;
    for probe in probes.iter() {
        let text = probe["text"].as_str().expect("a text");
        if probe["ok"].as_bool().expect("an ok") {
            assert!(
                text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false"),
                "Nini accepted {text:?}, which Ferroan's reader must also accept"
            );
            accepted += 1;
        } else {
            assert_eq!(
                probe["error"],
                Value::from("ArgumentException"),
                "{text:?} is refused by Nini"
            );
        }
    }
    assert_eq!(
        accepted, 5,
        "true, false, TRUE, False and True are the five Nini accepts"
    );
    assert_eq!(
        probes[0]["default_when_absent"],
        Value::Bool(false),
        "the shipped key's default"
    );
}

fn header(response: &reqwest::Response, name: &str) -> String {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned()
}

/// Every `member` in a reply, as its name and the XML-RPC type its value
/// carries, in the order the reply wrote them.
fn members(reply: &[u8]) -> Vec<(String, String)> {
    let document = ferroan_llsd::xml::parse_document(reply).expect("the reply parses");
    assert_eq!(
        document.name, "methodResponse",
        "the reply is a methodResponse"
    );
    let mut found = Vec::new();
    collect(&document, &mut found);
    found
}

fn collect(element: &ferroan_llsd::xml::Element, found: &mut Vec<(String, String)>) {
    if element.name == "member" {
        let name = element
            .child("name")
            .map(|child| child.text())
            .unwrap_or_default();
        let kind = element
            .child("value")
            .and_then(|value| value.elements().next().map(|child| child.name.clone()))
            .unwrap_or_default();
        found.push((name, kind));
        return;
    }
    for child in element.elements() {
        collect(child, found);
    }
}

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "an even number of hex digits");
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).expect("a hex pair"))
        .collect()
}

// ---------------------------------------------------------------- messages

/// The password the recording's requests carry, and the empty list that
/// admits every address (246).
const REPLAY_PASSWORD: &str = "s3cret-pass";

/// One seated Ferroan host: the listener the recording's scenes answer
/// through, and each root's viewer feed.
struct Host {
    admin: RemoteAdmin,
    feeds: HashMap<Uuid, Arc<ViewerFeed>>,
}

/// The five bodies of P5.75b (Q691) against `messages.json`: every recorded
/// case driven through the dispatch on a Ferroan frame that seats the
/// recorded presences, the reply compared byte for byte and every delivery
/// read off the feed the recording says received it.
///
/// The roots seat through the doors the login path ends at — attach, arrive
/// — and the children as view children, which is Ferroan's true child: the
/// flag and no actor, no viewer of its own, so the recording's child rows
/// read as the empty deliveries the walk's skip answers (the frame's own
/// tests hold the skip). Each host is built once and every feed drained
/// before each case, so the packets read after a call are the call's alone
/// and a delivery the recording does not carry fails here.
///
/// Two readings the recording cannot carry, applied where they belong and
/// documented in docs/found/Q691.md: the version member's middle is
/// Ferroan's own build text behind the pin's layout, and the dialog's null
/// message is the pin's client-side dereference the per-presence catch
/// swallows (TB395), which the replay reads as the walk Ferroan skips.
#[tokio::test]
async fn the_five_bodies_answer_the_recording() {
    let recorded = fixture("messages.json");
    let regions: Vec<&Value> = recorded["regions"]
        .as_array()
        .expect("an array")
        .iter()
        .collect();
    assert_eq!(regions.len(), 3, "the recording seats three hosts");

    // One host per recorded region, and the merged host the multi-scene
    // cases ran against: all three scenes' presences on one frame, which is
    // what a one-region Ferroan process answers for the same requests.
    let mut hosts: HashMap<String, Host> = HashMap::new();
    for region in &regions {
        let name = region["name"].as_str().expect("a name").to_owned();
        hosts.insert(name.clone(), seated_host(&[region], region).await);
    }
    let merged = seated_host(&regions, regions[0]).await;

    let mut seen = 0;
    for case in recorded["cases"].as_array().expect("an array") {
        let label = case["label"].as_str().expect("a label");
        let method = case["method"].as_str().expect("a method");
        let names: Vec<&str> = case["host"]
            .as_array()
            .expect("an array")
            .iter()
            .map(|name| name.as_str().expect("a name"))
            .collect();
        let host = if names.len() == 1 {
            hosts
                .get(names[0])
                .unwrap_or_else(|| panic!("{label}: no host named {}", names[0]))
        } else {
            assert_eq!(
                names.len(),
                regions.len(),
                "{label}: the recorded hosts are not the three regions"
            );
            &merged
        };
        // Drain first: the packets read after the call are the call's alone.
        for feed in host.feeds.values() {
            feed.take_avatar_packets(usize::MAX);
        }
        // The request the oracle sent is recorded as the body's UTF-8 text,
        // the reply as both hex and text: the hex is the byte-for-byte
        // comparison, the text the version case's layout reading takes.
        let request = case["request"].as_str().expect("a request").as_bytes();
        let Reply::Xml { body, cors } = host
            .admin
            .handle(request, "127.0.0.1".parse().expect("a caller"), false)
            .await
        else {
            panic!("{label}: the dispatch did not answer a body");
        };
        assert!(
            cors,
            "{label}: a method was found, so 1258 adds the CORS header"
        );
        if method == "XmlRpcGetOpenSimVersion" {
            assert_version_reply(label, case, &body);
        } else {
            assert_eq!(
                &body,
                &hex(case["reply_hex"].as_str().expect("hex")),
                "{label}: the reply the pinned body wrote"
            );
        }
        deliveries(label, method, case, host);
        seen += 1;
    }
    assert_eq!(seen, 50, "every recorded case ran");
}

async fn seated_host(regions: &[&Value], identity: &Value) -> Host {
    let frame = TerrainFrame::start_without_map().expect("a frame");
    let mut feeds: HashMap<Uuid, Arc<ViewerFeed>> = HashMap::new();
    let mut roots: Vec<Uuid> = Vec::new();
    for region in regions {
        let mut region_roots: Vec<Uuid> = Vec::new();
        for presence in region["presences"].as_array().expect("presences") {
            let agent = Uuid::parse_str(presence["agent"].as_str().expect("an agent"))
                .unwrap_or_else(|error| panic!("the recorded agent: {error}"));
            if presence["is_child_agent"].as_bool().expect("a flag") {
                // The owner is the region's first root; the seat's only use
                // of it is cleanup, as the frame's own tests hold.
                let owner = region_roots
                    .first()
                    .copied()
                    .or(roots.first().copied())
                    .expect("a root to own the child");
                frame
                    .seat_view_child(agent, pose([130.0, 130.0, 25.0]), owner)
                    .expect("the seat posts")
                    .wait()
                    .await
                    .expect("the seat answers");
            } else {
                let feed = frame.new_feed();
                feeds.insert(agent, Arc::clone(&feed));
                let link = ViewerLink {
                    feed,
                    seeds_sent: Arc::new(AtomicBool::new(true)),
                    circuit_open: Arc::new(AtomicBool::new(true)),
                    look: look(agent),
                    teleport_flags: 1 << 7,
                    rights: DeleteRights::default(),
                    viewer_god: false,
                };
                frame
                    .attach(agent, link)
                    .expect("the attach posts")
                    .wait()
                    .await
                    .expect("the attach answers");
                frame
                    .arrive(agent, pose([128.0, 128.0, 25.0]), [0.0; 3])
                    .expect("the arrive posts")
                    .wait()
                    .await
                    .expect("the arrive answers");
                region_roots.push(agent);
                roots.push(agent);
            }
        }
    }
    // Drain the seating traffic: the arrival's own packets are not the
    // bodies', and the replay reads only what a call wrote.
    for feed in feeds.values() {
        feed.take_avatar_packets(usize::MAX);
    }
    let admin = RemoteAdmin::new(&settings(REPLAY_PASSWORD, &[]))
        .expect("a listener")
        .with_region(AdminRegion {
            id: Uuid::parse_str(identity["id"].as_str().expect("an id"))
                .unwrap_or_else(|error| panic!("the recorded id: {error}")),
            name: identity["name"].as_str().expect("a name").to_owned(),
            frame: Some(Arc::new(frame)),
        });
    Host { admin, feeds }
}

/// One recorded case's deliveries against the feeds the call wrote.
fn deliveries(label: &str, method: &str, case: &Value, host: &Host) {
    for delivery in case["deliveries"].as_array().expect("deliveries") {
        let agent = Uuid::parse_str(delivery["agent"].as_str().expect("an agent"))
            .unwrap_or_else(|error| panic!("{label}: the recorded agent: {error}"));
        let packets = match host.feeds.get(&agent) {
            Some(feed) => feed.take_avatar_packets(usize::MAX),
            // The recording's child: Ferroan's view child has no viewer of
            // its own, so the row can only read empty — and it does, because
            // the walk skips children.
            None => {
                assert!(
                    delivery["alerts"].as_array().expect("alerts").is_empty()
                        && delivery["agent_alerts"]
                            .as_array()
                            .expect("agent_alerts")
                            .is_empty(),
                    "{label}: the child {agent} received nothing in the recording"
                );
                continue;
            }
        };
        let alerts: Vec<String> = packets
            .iter()
            .filter_map(|packet| match packet {
                AvatarPacket::Alert(text) => Some(text.clone()),
                _ => None,
            })
            .collect();
        let agent_alerts: Vec<String> = packets
            .iter()
            .filter_map(|packet| match packet {
                AvatarPacket::AgentAlert(text) => Some(text.clone()),
                _ => None,
            })
            .collect();
        let expected_alerts: Vec<String> = delivery["alerts"]
            .as_array()
            .expect("alerts")
            .iter()
            .filter_map(|text| feed_text(text, method))
            .collect();
        let expected_agent_alerts: Vec<String> = delivery["agent_alerts"]
            .as_array()
            .expect("agent_alerts")
            .iter()
            .filter_map(|entry| {
                // The pin's dialog walk always sends the modal flag false
                // (DialogModule.cs 192), and the feed carries the text the
                // builder turns into the flag. A dialog null records no
                // delivery on Ferroan's side (TB395), and `feed_text` answers
                // `None` for it, so the entry drops here.
                assert!(
                    !entry["modal"].as_bool().expect("a modal flag"),
                    "{label}: the pin's dialog walk is not modal"
                );
                feed_text(&entry["text"], method)
            })
            .collect();
        assert_eq!(alerts, expected_alerts, "{label}: the alert deliveries");
        assert_eq!(
            agent_alerts, expected_agent_alerts,
            "{label}: the agent-alert deliveries"
        );
    }
}

/// One recorded delivery text as the Ferroan feed must carry it.
///
/// The recorded null is the pin's null message: `messages.json` records the
/// body-to-client contract, and the pinned `TestClient` fires with the null
/// the body handed it — including for the empty-text cases, because the
/// pinned deserializer boxes an empty `<string>` element as the same null. What the feed sees is Ferroan's reading of it — the
/// alert and broadcast paths carry the null as the empty text, the pin's
/// `StringToBytes256` reading the null as the empty span and answering the
/// empty field — and the dialog walk, whose client-side dereference the
/// per-presence catch swallows (TB395, `LLClientView.cs` 3237), the walk
/// Ferroan skips for the null, so the entry delivers nothing.
fn feed_text(recorded: &Value, method: &str) -> Option<String> {
    match recorded {
        Value::Null if method == "XmlRpcDialogMethod" => None,
        Value::Null => Some(String::new()),
        Value::String(text) => Some(field_text(text)),
        other => panic!("the recorded delivery is not a text: {other}"),
    }
}

/// One recorded delivery text as the feed must carry it, past the body's
/// cut — and not a copy of the cut. The one recorded text past one
/// recipient's field is the 300-x message, and its feed text is the pin's
/// field rule stated as a literal: 254 bytes of 'x'. The replay therefore
/// anchors the value against the pin's rule and not against the production
/// code it checks — a copy of `bounded_message` here would drift with it,
/// the mistake commit `b7294d256` removed from the wire rule for exactly
/// this reason — while the cut's own rule (the first NUL, the
/// character-boundary floor, the terminator) is pinned by the crate's
/// composition test against the client's real builders. Every other
/// recorded text sits inside the field and passes through whole.
fn field_text(text: &str) -> String {
    if text.len() <= 254 {
        return text.to_owned();
    }
    assert!(
        text.len() == 300 && text.chars().all(|c| c == 'x'),
        "a recorded delivery text past the field is not the 300-x case the literal stands for"
    );
    "x".repeat(254)
}

/// The version reply against the recording: Ferroan's own build text behind
/// the pin's layout, and nothing else different.
fn assert_version_reply(label: &str, case: &Value, body: &[u8]) {
    let recorded = case["reply"].as_str().expect("a reply").to_owned();
    let ferroan = String::from_utf8(body.to_vec()).expect("utf-8");
    let recorded_version = version_member(label, &recorded);
    let ferroan_version = version_member(label, &ferroan);
    // The recorded layout is the pin's: `ServerBase.GetVersionText`
    // (766–769) around `VersionInfo.Version`, the SIM pair `VersionInfo.cs`
    // 78–79's 0.3 and 0.8.
    assert!(
        recorded_version.starts_with("Version: OpenSim-NGC Tranquillity "),
        "{label}: the recorded version: {recorded_version}"
    );
    assert!(
        recorded_version.ends_with(" (SIM-0.3/0.8)"),
        "{label}: the recorded version's SIM pair: {recorded_version}"
    );
    // Ferroan answers the same layout around its own build text — the Q435
    // answer 5 reading `docs/found/Q460.md`'s recording holds, and
    // docs/found/Q691.md records the divergence, the pin's 48-character
    // padding and build suffixes among it.
    let middle = concat!("Ferroan ", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        ferroan_version,
        format!("Version: {middle} (SIM-0.3/0.8)"),
        "{label}: the version Ferroan answers"
    );
    // And the version member's value is the only difference between the two
    // replies: the members, their order and the success flag are the pin's.
    assert_eq!(
        ferroan.replace(&ferroan_version, &recorded_version),
        recorded,
        "{label}: the reply differs in the version member alone"
    );
}

/// The `version` member's `<string>` value.
fn version_member(label: &str, reply: &str) -> String {
    const MARKER: &str = "<name>version</name><value><string>";
    let start = reply
        .find(MARKER)
        .unwrap_or_else(|| panic!("{label}: no version member in the reply"))
        + MARKER.len();
    let end = start
        + reply[start..]
            .find("</string>")
            .unwrap_or_else(|| panic!("{label}: no version text in the reply"));
    reply[start..end].to_owned()
}

fn pose(position: [f32; 3]) -> Presence {
    Presence {
        position,
        rotation: [0.0, 0.0, 0.0, 1.0],
        velocity: [0.0, 0.0, 0.0],
        control_flags: 0,
        draw_distance: 255.0,
    }
}

fn look(agent: Uuid) -> Arc<AvatarLook> {
    Arc::new(AvatarLook {
        first_name: agent.as_u128().to_string(),
        last_name: "Resident".to_owned(),
        title: String::new(),
        visual_params: vec![1, 2, 3],
        texture: vec![4, 5],
        height: 1.9,
        hover: 0.0,
    })
}

// ------------------------------------------------- the stopped-frame arm

/// The alert's frame-failure arm carries the `accepted` member through the
/// throw, and the reply is the pin's catch shape around it.
///
/// The expectation's sources: the member shape is the pin's — the catch at
/// `RemoteAdminPlugin.cs` 232–239 leaves the members the body set standing
/// and writes `success` false and `error` over them, the shape
/// `messages.json`'s "no region parameter at all" case records from the pin
/// (`accepted` false there because `CheckRegionParams` set it at 2470, true
/// here because the alert body sets it at 411 before the door) — and the
/// error text is Ferroan's own, which the pin has no state to answer: its
/// manager holds the scene or the lookup misses. docs/found/Q691.md records
/// both beside the hook this test needs.
///
/// The hook: `TerrainFrame::stop` stops the worker without dropping the
/// frame, the state no production read reaches because the listener holds
/// the frame's arc for its life. The request is then either refused at the
/// send or queued and dropped unanswered, and both of the body's arms
/// answer the one throw, so the reply is the same whatever interleaving the
/// worker's exit picks.
#[tokio::test]
async fn the_alert_to_a_stopped_frame_rides_the_catch_shape() {
    let frame = TerrainFrame::start_without_map().expect("a frame");
    frame.stop();
    let admin = RemoteAdmin::new(&settings(REPLAY_PASSWORD, &[]))
        .expect("a listener")
        .with_region(AdminRegion {
            id: Uuid::parse_str("00000691-0000-4000-8000-000000000001").expect("the recorded id"),
            name: "Ferroan Messages".to_owned(),
            frame: Some(Arc::new(frame)),
        });
    // The request the recording's alert cases send, with the host's own
    // root as the agent: the parse at 413 accepts the text, so the door is
    // reached with `accepted` true already in the members.
    let request = "<methodCall><methodName>admin_alert_user</methodName><params><param><value><struct><member><name>password</name><value><string>s3cret-pass</string></value></member><member><name>agent_id</name><value><string>00000691-0000-4000-8000-0000000000a1</string></value></member><member><name>message</name><value><string>hello</string></value></member></struct></value></param></params></methodCall>";
    let Reply::Xml { body, .. } = admin
        .handle(
            request.as_bytes(),
            "127.0.0.1".parse().expect("a caller"),
            false,
        )
        .await
    else {
        panic!("the stopped frame still answers the dispatch");
    };
    assert_eq!(
        member_values(&body),
        vec![
            ("accepted".to_owned(), "boolean".to_owned(), "1".to_owned()),
            (
                "error".to_owned(),
                "string".to_owned(),
                "the region's scene is not running".to_owned()
            ),
            ("success".to_owned(), "boolean".to_owned(), "0".to_owned()),
        ],
        "the throw carries the accepted true the body set at 411, and the catch writes its own two members over it"
    );
}

/// Every `member` in a reply, as its name, the XML-RPC type its value
/// carries and the value's text, in the order the reply wrote them — the
/// reading for a reply whose text is Ferroan's own and so has no recorded
/// bytes to compare against.
fn member_values(reply: &[u8]) -> Vec<(String, String, String)> {
    let document = ferroan_llsd::xml::parse_document(reply).expect("the reply parses");
    assert_eq!(
        document.name, "methodResponse",
        "the reply is a methodResponse"
    );
    let mut found = Vec::new();
    collect_values(&document, &mut found);
    found
}

fn collect_values(element: &ferroan_llsd::xml::Element, found: &mut Vec<(String, String, String)>) {
    if element.name == "member" {
        let name = element
            .child("name")
            .map(|child| child.text())
            .unwrap_or_default();
        let (kind, value) = element
            .child("value")
            .and_then(|value| {
                value
                    .elements()
                    .next()
                    .map(|child| (child.name.clone(), child.text()))
            })
            .unwrap_or_default();
        found.push((name, kind, value));
        return;
    }
    for child in element.elements() {
        collect_values(child, found);
    }
}

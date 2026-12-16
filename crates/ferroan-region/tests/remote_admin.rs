#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The remote-admin listener and auth (P5.74, Q688), checked against
//! `fixtures/remote-admin/`, which `tools/remote-admin-oracle` writes from the
//! pinned C# at Pin10 `7dbaf74dd6`.
//!
//! Nothing here is compared against a Ferroan round trip. `auth.json` carries
//! the reply the plugin's own `InvokeXmlRpcMethod` wrote, `http.json` the reply
//! the pinned `BaseHttpServer` gave to a real POST, `methods.json` the name
//! table lifted out of `RemoteAdminPlugin.cs`, and `ini.json` the answers the
//! pin's own Nini gives for the shipped `RegionServerDefaults.ini`.
//!
//! Regenerate with `cargo xtask remote-admin generate`.

use std::net::SocketAddr;
use std::sync::Arc;

use ferroan_region::config::RemoteAdminSettings;
use ferroan_region::remote_admin::{
    BindPolicy, BindRefusal, CONSOLE_COMMAND_METHOD, MAX_REQUEST_BODY, METHOD_NAMES, RemoteAdmin,
    Reply, SERVER_ERROR_METHOD, SHIPPED_PASSWORD,
};
use serde_json::Value;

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
/// handler added, because no method body is ported here, so its bytes are not
/// the pin's and are not compared; what the recording settles for those cases
/// is the member set the pin's passing checks leave — the fixture handler's
/// member alone, with no `accepted` and nothing else — and the test reads that
/// set out of `reply_members` rather than restating it.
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
        let admin = RemoteAdmin::new(&settings(password, &addresses), None)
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
            let bytes = match admin.handle(request.as_bytes(), caller, false) {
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
/// whose body did not run, the member set its passing checks leave for one
/// whose body did.
fn assert_recorded_reply(case: &serde_json::Value, label: &str, bytes: &[u8]) {
    if case["body_ran"].as_bool().expect("a flag") {
        // The pin's passing reply, read from the recording: the fixture's
        // handler adds `body_ran` and nothing else, because neither check
        // writes a member on the pass — `accepted` appears only where a
        // check threw. Ferroan cannot reproduce the handler's member (no
        // method body is ported), so the bytes are not compared; the
        // shared invariant is the absence of `accepted`, and this reads
        // the pin's side of it from the capture instead of restating it.
        let expected: serde_json::Value = serde_json::json!([
            { "name": "body_ran", "type": "Boolean", "value": 1 }
        ]);
        assert_eq!(
            case["reply_members"], expected,
            "{label}: the pin's passing reply is the fixture handler's member alone, so no check wrote one"
        );
        let got = members(bytes);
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
    } else {
        assert_eq!(
            bytes,
            hex(case["reply_hex"].as_str().expect("hex")),
            "{label}: the reply the pinned InvokeXmlRpcMethod wrote"
        );
    }
}

/// The two whitespace faces of the deserializer's no-text-captured rule, read
/// through the password check. The loop in `the_pins_failure_is_the_answer`
/// above drives every recorded case and compares its bytes, so this names the
/// pair and the two answers it separates: a `<string>` whose text is a single
/// space captures no text node, boxes as the null `CheckStringParameters`
/// (2431-2446) finds empty at 2440, and answers the empty member's message; a
/// non-breaking space is not a character XML calls whitespace, is captured,
/// and reaches the comparison at 253, which answers `wrong password`. A
/// reader that kept either as the member's text gives the second answer for
/// the first; one that trimmed by Rust's `char::is_whitespace` — which calls
/// U+00A0 whitespace — gives the first answer for the second. The rule is the
/// deserializer's and not the method's, so `reset-land.json` records the same
/// two faces for the reset's `music` member: the pin logs `musicURL=unchanged`
/// and writes no parcel for the space, and writes the captured character for
/// the non-breaking one.
#[test]
fn the_whitespace_password_faces_are_recorded_and_told_apart() {
    let recorded = fixture("auth.json");
    let cases = recorded["cases"].as_array().expect("an array");
    let reply_of = |label: &str| -> String {
        let case = cases
            .iter()
            .find(|case| case["label"].as_str() == Some(label))
            .unwrap_or_else(|| panic!("auth.json carries no case {label:?}"));
        assert_eq!(
            case["body_ran"].as_bool(),
            Some(false),
            "{label}: the password check threw, so the pin's body never ran"
        );
        case["reply"].as_str().expect("the reply").to_owned()
    };

    let space = reply_of(
        "the password member is a single space, which the deserializer captures no text for",
    );
    let nbsp =
        reply_of("the password member is a non-breaking space, which the deserializer captures");
    assert!(
        space.contains("<string>parameter password is empty</string>"),
        "a single-space password captures no text node, so the pin answers the empty member's message: {space}"
    );
    assert!(
        nbsp.contains("<string>wrong password</string>"),
        "a non-breaking space is not XML whitespace, so the pin compares it and refuses it: {nbsp}"
    );
    assert_ne!(
        space, nbsp,
        "the two faces must not share one answer, or neither is pinned"
    );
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
    let admin = RemoteAdmin::new(&settings("s3cret-pass", &[]), None).expect("a listener");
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
    let admin =
        Arc::new(RemoteAdmin::new(&settings("s3cret-pass", &[]), None).expect("a listener"));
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
    let admin =
        Arc::new(RemoteAdmin::new(&settings("s3cret-pass", &[]), None).expect("a listener"));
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
    let admin = RemoteAdmin::new(&settings("s3cret-pass", &[]), None).expect("a listener");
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

    let base =
        listener(RemoteAdmin::new(&settings("s3cret-pass", &[]), None).expect("a listener")).await;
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
    let admin = RemoteAdmin::new(&settings("s3cret-pass", &[]), None).expect("a listener");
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
        let error = RemoteAdmin::new(
            &RemoteAdminSettings {
                enabled_methods: configured.to_owned(),
                ..settings("s3cret-pass", &[])
            },
            None,
        )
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

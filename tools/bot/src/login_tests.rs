// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Login against the replies the pinned C# wrote (`fixtures/login`).

use super::*;
use crate::body::read_http_request;
use crate::xmlrpc::parse_response;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/../../fixtures/login/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {path}: {error}"))
}

fn request(uri: &str) -> LoginRequest {
    LoginRequest {
        login_uri: uri.into(),
        username: "Fixture Resident".into(),
        password: "fixture-password".into(),
        start: "last".into(),
    }
}

#[test]
fn the_password_is_dollar_one_and_the_md5_hex() {
    // md5("password") is the RFC 1321 test vector's well-known digest.
    assert_eq!(
        hash_password("password", false),
        "$1$5f4dcc3b5aa765d61d8327deb882cf99"
    );
    let already = "$1$5f4dcc3b5aa765d61d8327deb882cf99";
    assert_eq!(hash_password(already, false), already);
    // Only a complete hash passes through.
    assert_ne!(hash_password("$1$short", false), "$1$short");
    let long = "abcdefghijklmnopqrstuvwxyz";
    assert_eq!(
        hash_password(long, true),
        hash_password("abcdefghijklmnop", false)
    );
    assert_ne!(hash_password(long, false), hash_password(long, true));
}

#[test]
fn csharp_login_service_receives_the_hashed_password() {
    let json: serde_json::Value = serde_json::from_slice(&fixture("request.json")).unwrap();
    assert_eq!(
        json["login_service_args"]["passwd"],
        hash_password("fixture-password", false).as_str()
    );
    assert_eq!(
        json["login_service_args"]["clientVersion"],
        format!("{CHANNEL} {LOGIN_VERSION}").as_str()
    );
    assert_eq!(json["login_service_args"]["channel"], CHANNEL);
    assert_eq!(json["login_service_args"]["startLocation"], "last");
}

/// `mac`, `id0` and `version` are not checked by the login handler: it
/// passes them to the login service, which hands them to the region in
/// `CreateAgent`. Tranquillity's CreateAgent recorded them, from a live C#
/// grid run and not from this builder, in
/// `fixtures/region-login/exchanges.json` (`mac`, `id0`, `viewer`). The pinned
/// handler, run by the login oracle on the bot's call, must read the same
/// values (`LLLoginHandlers.HandleXMLRPCLogin`, `request.json`).
#[test]
fn device_labels_and_version_are_the_ones_csharp_create_agent_recorded() {
    let path = format!(
        "{}/../../fixtures/region-login/exchanges.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("read {path}: {error}"));
    let exchanges: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let recorded = &exchanges["create-agent"]["request"];
    let handler: serde_json::Value = serde_json::from_slice(&fixture("request.json")).unwrap();
    let handler = &handler["login_service_args"];
    let params = build_params(&request("http://127.0.0.1:9000/")).unwrap();
    for (member, region_field, handler_field) in [
        ("mac", "mac", "mac"),
        ("id0", "id0", "id0"),
        ("version", "viewer", "clientVersion"),
    ] {
        let sent = params.get(member).as_str();
        assert!(!sent.is_empty(), "{member}");
        assert_eq!(recorded[region_field].as_str(), Some(sent), "{member}");
        assert_eq!(handler[handler_field].as_str(), Some(sent), "{member}");
    }
}

#[test]
fn names_split_on_space_and_dot() {
    let split = |name: &str| split_username(name);
    assert_eq!(split("Test User"), ("Test".into(), "User".into()));
    assert_eq!(split("test.user"), ("test".into(), "user".into()));
    assert_eq!(split("  solo "), ("solo".into(), "Resident".into()));
    assert_eq!(split("a b c"), ("a".into(), "b".into()));
}

#[test]
fn only_second_life_hosts_are_linden_grids() {
    assert!(is_linden_grid(
        "https://login.agni.lindenlab.com/cgi-bin/login.cgi"
    ));
    assert!(is_linden_grid("https://login.aditi.lindenlab.com/"));
    assert!(!is_linden_grid("http://127.0.0.1:9000/"));
    assert!(!is_linden_grid("http://notlindenlab.com/"));
    assert!(!is_linden_grid("not a uri"));
}

#[test]
fn bad_credentials_are_refused_before_sending() {
    let mut empty = request("http://127.0.0.1:9000/");
    empty.password.clear();
    assert!(matches!(build_params(&empty), Err(LoginError::Credentials)));
    let mut long = request("http://127.0.0.1:9000/");
    long.username = format!("{} Resident", "x".repeat(65));
    assert!(matches!(build_params(&long), Err(LoginError::Credentials)));
    let mut blank = request("http://127.0.0.1:9000/");
    blank.username = " . ".into();
    assert!(matches!(build_params(&blank), Err(LoginError::Credentials)));
}

#[test]
fn ll_vectors_parse_with_or_without_spaces() {
    assert_eq!(
        parse_ll_vector("[r0.99949799999999999756,r0.03166859999999999814,r0]"),
        Some([0.999_498, 0.031_668_6, 0.0])
    );
    assert_eq!(parse_ll_vector("[r0.1, r0.9, r0]"), Some([0.1, 0.9, 0.0]));
    assert_eq!(parse_ll_vector("[r1,r2]"), None);
    assert_eq!(parse_ll_vector("r1,r2,r3"), None);
}

#[test]
fn csharp_success_reply_gives_the_circuit() {
    let reply = parse_success(parse_response(&fixture("reply-success.xml")).unwrap()).unwrap();
    assert_eq!(
        reply.agent_id,
        Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0001)
    );
    assert_eq!(
        reply.session_id,
        Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0002)
    );
    assert_eq!(
        reply.secure_session_id,
        Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0003)
    );
    assert_eq!(reply.first_name, "Fixture");
    assert_eq!(reply.last_name, "Resident");
    assert_eq!(reply.sim_ip, Ipv4Addr::LOCALHOST);
    assert_eq!(reply.sim_port, 9001);
    assert_eq!(reply.circuit_code, 1_966_080_123);
    assert_eq!((reply.region_x, reply.region_y), (256_000, 256_256));
    assert_eq!((reply.region_size_x, reply.region_size_y), (512, 256));
    assert_eq!(
        reply.seed_capability,
        "http://127.0.0.1:9000/CAPS/00000000000040008000000000000006/"
    );
    assert_eq!(reply.look_at, [0.999_498, 0.031_668_6, 0.0]);
    assert_eq!(reply.message, "Welcome to OpenSim!");
    assert_eq!(
        reply.inventory_root,
        Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0010)
    );
    assert_eq!(reply.raw.get("agent_access"), &Llsd::String("M".into()));
    let shown = format!("{reply:?}");
    assert!(
        !shown.contains("00000000-0000-4000-8000-000000000002"),
        "{shown}"
    );
}

#[test]
fn csharp_refusal_is_refused_with_its_reason() {
    match parse_success(parse_response(&fixture("reply-refused.xml")).unwrap()) {
        Err(LoginError::Refused { reason, message }) => {
            assert_eq!(reason, "key");
            assert!(message.starts_with("Could not authenticate"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_missing_region_size_is_256() {
    let mut value = parse_response(&fixture("reply-success.xml")).unwrap();
    if let Llsd::Map(map) = &mut value {
        map.shift_remove("region_size_x");
        map.insert("region_size_y".into(), Llsd::Integer(0));
    }
    let reply = parse_success(value).unwrap();
    assert_eq!((reply.region_size_x, reply.region_size_y), (256, 256));
}

#[test]
fn a_success_without_the_circuit_is_malformed() {
    for key in [
        "sim_ip",
        "sim_port",
        "circuit_code",
        "agent_id",
        "seed_capability",
    ] {
        let mut value = parse_response(&fixture("reply-success.xml")).unwrap();
        if let Llsd::Map(map) = &mut value {
            map.shift_remove(key);
        }
        assert!(
            matches!(parse_success(value), Err(LoginError::Malformed(_))),
            "{key}"
        );
    }
}

#[test]
fn the_password_never_appears_in_debug_output() {
    let shown = format!("{:?}", request("http://127.0.0.1/"));
    assert!(!shown.contains("fixture-password"), "{shown}");
}

/// Serve one HTTP reply per entry, returning each request's bytes.
async fn serve(replies: Vec<Vec<u8>>) -> (String, tokio::task::JoinHandle<Vec<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut seen = Vec::new();
        for reply in replies {
            let (mut sock, _) = listener.accept().await.unwrap();
            seen.push(read_http_request(&mut sock).await);
            sock.write_all(&reply).await.unwrap();
            sock.shutdown().await.unwrap();
        }
        seen
    });
    (base, task)
}

fn http_ok(body: &[u8]) -> Vec<u8> {
    let mut reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    reply.extend_from_slice(body);
    reply
}

fn indeterminate(next: &str) -> Vec<u8> {
    http_ok(
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodResponse><params><param><value><struct>\
             <member><name>login</name><value><string>indeterminate</string></value></member>\
             <member><name>next_url</name><value><string>{next}</string></value></member>\
             <member><name>message</name><value><string>moved</string></value></member>\
             </struct></value></param></params></methodResponse>"
        )
        .as_bytes(),
    )
}

#[tokio::test]
async fn login_posts_text_xml_and_reads_the_csharp_reply() {
    let (base, server) = serve(vec![http_ok(&fixture("reply-success.xml"))]).await;
    let http = http_client().unwrap();
    let reply = login(&http, &request(&base)).await.unwrap();
    assert_eq!(reply.sim_port, 9001);
    let seen = server.await.unwrap();
    let text = String::from_utf8_lossy(&seen[0]);
    assert!(text.starts_with("POST / HTTP/1.1"), "{text}");
    assert!(
        text.to_ascii_lowercase().contains("content-type: text/xml"),
        "{text}"
    );
    assert!(seen[0].ends_with(&fixture("request.xml")));
}

#[tokio::test]
async fn an_indeterminate_reply_is_followed_on_the_same_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let next = format!("{base}next");
    let replies = vec![indeterminate(&next), http_ok(&fixture("reply-success.xml"))];
    let server = tokio::spawn(async move {
        let mut paths = Vec::new();
        for reply in replies {
            let (mut sock, _) = listener.accept().await.unwrap();
            let seen = read_http_request(&mut sock).await;
            paths.push(
                String::from_utf8_lossy(&seen)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned(),
            );
            sock.write_all(&reply).await.unwrap();
            sock.shutdown().await.unwrap();
        }
        paths
    });
    let reply = login(&http_client().unwrap(), &request(&base))
        .await
        .unwrap();
    assert_eq!(reply.sim_port, 9001);
    assert_eq!(
        server.await.unwrap(),
        ["POST / HTTP/1.1", "POST /next HTTP/1.1"]
    );
}

#[tokio::test]
async fn a_redirect_to_another_server_stops_the_login() {
    let (base, server) = serve(vec![indeterminate("http://192.0.2.7:9000/")]).await;
    let result = login(&http_client().unwrap(), &request(&base)).await;
    assert!(
        matches!(result, Err(LoginError::Refused { .. })),
        "{result:?}"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn endless_redirects_stop_after_five() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let reply = indeterminate(&base);
    let server = tokio::spawn(async move {
        let mut count = 0;
        while let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(Duration::from_secs(2), listener.accept()).await
        {
            read_http_request(&mut sock).await;
            sock.write_all(&reply).await.unwrap();
            sock.shutdown().await.unwrap();
            count += 1;
        }
        count
    });
    let result = login(&http_client().unwrap(), &request(&base)).await;
    assert!(
        matches!(result, Err(LoginError::TooManyRedirects)),
        "{result:?}"
    );
    assert_eq!(server.await.unwrap(), REDIRECT_LIMIT + 1);
}

#[tokio::test]
async fn an_oversized_reply_is_refused() {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        MAX_LOGIN_BODY + 1
    );
    let (base, server) = serve(vec![head.into_bytes()]).await;
    let result = login(&http_client().unwrap(), &request(&base)).await;
    assert!(
        matches!(result, Err(LoginError::TooLarge { got, limit }) if got == MAX_LOGIN_BODY + 1 && limit == MAX_LOGIN_BODY),
        "{result:?}"
    );
    server.await.unwrap();
    assert!(
        ferroan_diag::metrics().contains(&format!("limit=\"{BOT_LOGIN_BODY}\",action=\"refuse\""))
    );
}

#[tokio::test]
async fn an_http_error_and_a_fault_are_errors() {
    let (base, server) = serve(vec![
        b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec(),
        http_ok(&fixture("reply-fault.xml")),
        http_ok(b"not xml"),
    ])
    .await;
    let http = http_client().unwrap();
    assert!(matches!(
        login(&http, &request(&base)).await,
        Err(LoginError::Status(500))
    ));
    assert!(matches!(
        login(&http, &request(&base)).await,
        Err(LoginError::Fault { code: -32603, .. })
    ));
    assert!(matches!(
        login(&http, &request(&base)).await,
        Err(LoginError::NotXmlRpc)
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn the_login_goes_into_the_live_harness_trace_and_redacts() {
    let (base, server) = serve(vec![http_ok(&fixture("reply-success.xml"))]).await;
    let http = http_client().unwrap();
    let trace = crate::trace::HttpTrace::new();
    trace
        .scope(async { login(&http, &request(&base)).await.unwrap() })
        .await;
    server.await.unwrap();
    let records = trace.records();
    assert_eq!(records.len(), 2);
    assert!(records[0].bytes.starts_with(b"POST / HTTP/1.1\r\n"));
    assert!(records[0].bytes.ends_with(&fixture("request.xml")));
    assert!(records[1].bytes.starts_with(b"HTTP/1.1 200 "));
    assert!(records[1].bytes.ends_with(&fixture("reply-success.xml")));
    let hash = hash_password("fixture-password", false);
    let redacted = ferroan_capture::redact_records(&records).unwrap();
    let text = String::from_utf8_lossy(&redacted[0].bytes);
    assert!(!text.contains(&hash), "{text}");
}

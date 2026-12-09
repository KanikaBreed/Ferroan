// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The seed and the event queue against the C# grid's bodies
//! (`fixtures/caps`) and the layouts `EventQueueGetHandlers` writes.

use super::*;
use crate::body::read_http_request;
use base64::Engine as _;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/../../fixtures/caps/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {path}: {error}"))
}

#[test]
fn poll_bodies_are_the_ones_the_csharp_grid_received() {
    assert_eq!(poll_body(Some(13_075_747)), fixture("events.request.xml"));
    assert_eq!(
        poll_body(Some(13_075_748)),
        fixture("empty-poll.request.xml")
    );
    assert_eq!(
        poll_body(None),
        b"<llsd><map><key>done</key><boolean>0</boolean></map></llsd>"
    );
}

#[test]
fn the_seed_names_are_an_llsd_array_in_the_csharp_form() {
    // The capture asked for EventQueueGet alone; the encoding is the same.
    assert_eq!(
        to_xml(&Llsd::Array(vec![Llsd::String("EventQueueGet".into())])),
        fixture("seed.request.xml")
    );
    let body = seed_body(&["EventQueueGet".into(), "SimulatorFeatures".into()]);
    let names = from_xml(&body).unwrap();
    let names: Vec<&str> = names.as_array().iter().map(Llsd::as_str).collect();
    let mut expected = SEED_CAPS.to_vec();
    expected.push("SimulatorFeatures");
    assert_eq!(names, expected);
}

#[test]
fn csharp_seed_replies_give_the_granted_urls() {
    for name in ["seed.response.xml", "seed-uri.response.xml"] {
        let caps = granted(&fixture(name)).unwrap();
        assert_eq!(caps.len(), 1, "{name}");
        assert_eq!(
            caps["EventQueueGet"],
            "http://192.0.2.1:9000/CE/00000000-0000-4000-8000-000000000001"
        );
    }
    let mixed = granted(
        b"<llsd><map><key>A</key><uri>http://x/a</uri><key>B</key><integer>1</integer></map></llsd>",
    )
    .unwrap();
    assert_eq!(mixed.len(), 1);
    assert_eq!(mixed["A"], "http://x/a");
    assert!(matches!(
        granted(b"<llsd><array/></llsd>"),
        Err(CapsError::Malformed)
    ));
}

#[test]
fn the_csharp_event_batch_parses_and_names_the_neighbour() {
    let batch = parse_event_queue(&fixture("events.response.xml")).unwrap();
    assert_eq!(batch.id, 13_075_748);
    let names: Vec<&str> = batch
        .events
        .iter()
        .map(|event| event.message.as_str())
        .collect();
    assert_eq!(names, ["EnableSimulator", "EstablishAgentCommunication"]);

    let enable = crossing_hint(&batch.events[0].message, &batch.events[0].body).unwrap();
    assert_eq!(enable.ip, [192, 0, 2, 1]);
    assert_eq!(enable.port, 9001);
    assert_eq!(enable.handle, Some(0x0003_e900_0003_e800));
    assert_eq!(enable.seed, None);
    assert!(!enable.finish);

    let establish = crossing_hint(&batch.events[1].message, &batch.events[1].body).unwrap();
    assert_eq!((establish.ip, establish.port), ([192, 0, 2, 1], 9001));
    assert_eq!(establish.handle, None);
    assert_eq!(
        establish.seed.as_deref(),
        Some("http://192.0.2.1:9001/CAPS/000000000000400080000000000000030000/")
    );
    assert!(!establish.finish);
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A batch laid out as `EventQueueGetHandlers` writes TeleportFinish and
/// CrossedRegion: `ulong` and `uint` as big-endian binary, the address as
/// `GetAddressBytes`.
fn finish_batch(port: u16) -> Vec<u8> {
    let handle = b64(&0x0003_e900_0003_e800u64.to_be_bytes());
    let ip = b64(&[127, 0, 0, 1]);
    let size = b64(&256u32.to_be_bytes());
    format!(
        "<llsd><map><key>events</key><array>\
         <map><key>message</key><string>TeleportFinish</string><key>body</key><map>\
         <key>Info</key><array><map>\
         <key>AgentID</key><uuid>00000000-0000-4000-8000-000000000001</uuid>\
         <key>LocationID</key><binary>AAAABA==</binary>\
         <key>SimIP</key><binary>{ip}</binary><key>SimPort</key><integer>{port}</integer>\
         <key>RegionHandle</key><binary>{handle}</binary>\
         <key>SeedCapability</key><string>http://127.0.0.1:9001/CAPS/seed/</string>\
         <key>SimAccess</key><integer>13</integer><key>TeleportFlags</key><binary>AAAAEA==</binary>\
         <key>RegionSizeX</key><binary>{size}</binary><key>RegionSizeY</key><binary>{size}</binary>\
         </map></array></map></map>\
         <map><key>message</key><string>CrossedRegion</string><key>body</key><map>\
         <key>AgentData</key><array><map>\
         <key>AgentID</key><uuid>00000000-0000-4000-8000-000000000001</uuid>\
         <key>SessionID</key><uuid>00000000-0000-4000-8000-000000000002</uuid>\
         </map></array>\
         <key>Info</key><array><map>\
         <key>LookAt</key><array><real>1</real><real>0</real><real>0</real></array>\
         <key>Position</key><array><real>3</real><real>128</real><real>25</real></array>\
         </map></array>\
         <key>RegionData</key><array><map>\
         <key>RegionHandle</key><binary>{handle}</binary>\
         <key>SeedCapability</key><string>http://127.0.0.1:9001/CAPS/cross/</string>\
         <key>SimIP</key><binary>{ip}</binary><key>SimPort</key><integer>{port}</integer>\
         <key>RegionSizeX</key><binary>{size}</binary><key>RegionSizeY</key><binary>{size}</binary>\
         </map></array></map></map>\
         <map><key>message</key><string>ParcelProperties</string><key>body</key><map/></map>\
         </array><key>id</key><integer>3</integer></map></llsd>"
    )
    .into_bytes()
}

#[test]
fn teleport_finish_and_crossed_region_finish_at_the_destination() {
    let batch = parse_event_queue(&finish_batch(9001)).unwrap();
    assert_eq!(batch.id, 3);
    let teleport = crossing_hint(&batch.events[0].message, &batch.events[0].body).unwrap();
    assert_eq!((teleport.ip, teleport.port), ([127, 0, 0, 1], 9001));
    assert_eq!(teleport.handle, Some(0x0003_e900_0003_e800));
    assert_eq!(
        teleport.seed.as_deref(),
        Some("http://127.0.0.1:9001/CAPS/seed/")
    );
    assert!(teleport.finish);
    let cross = crossing_hint(&batch.events[1].message, &batch.events[1].body).unwrap();
    assert_eq!(cross.handle, Some(0x0003_e900_0003_e800));
    assert_eq!(
        cross.seed.as_deref(),
        Some("http://127.0.0.1:9001/CAPS/cross/")
    );
    assert!(cross.finish);
    assert!(crossing_hint(&batch.events[2].message, &batch.events[2].body).is_none());
}

#[test]
fn a_destination_without_a_port_is_no_hint() {
    let batch = parse_event_queue(&finish_batch(0)).unwrap();
    for event in &batch.events {
        assert!(
            crossing_hint(&event.message, &event.body).is_none(),
            "{}",
            event.message
        );
    }
    let mut body = Llsd::new_map();
    body.insert("sim-ip-and-port", "127.0.0.1:0");
    assert!(crossing_hint("EstablishAgentCommunication", &body).is_none());
    body.insert("sim-ip-and-port", "not an address");
    assert!(crossing_hint("EstablishAgentCommunication", &body).is_none());
}

#[test]
fn malformed_event_batches_are_errors() {
    for body in [
        &b"<llsd><array/></llsd>"[..],
        b"<llsd><map><key>events</key><array/></map></llsd>",
        b"<llsd><map><key>id</key><integer>1</integer></map></llsd>",
        b"<llsd><map><key>id</key><integer>1</integer><key>events</key><array><string>x</string></array></map></llsd>",
    ] {
        assert!(parse_event_queue(body).is_err(), "{}", String::from_utf8_lossy(body));
    }
}

async fn serve_once(reply: Vec<u8>) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/cap", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let request = read_http_request(&mut sock).await;
        sock.write_all(&reply).await.unwrap();
        sock.shutdown().await.unwrap();
        request
    });
    (url, task)
}

fn reply(status: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

#[tokio::test]
async fn the_seed_posts_the_names_and_reads_the_csharp_reply() {
    let (url, server) = serve_once(reply("200 OK", &fixture("seed.response.xml"))).await;
    let http = crate::login::http_client().unwrap();
    let caps = request_seed_names(&http, &url, &["SimulatorFeatures".into()])
        .await
        .unwrap();
    assert!(caps.contains_key("EventQueueGet"));
    let request = server.await.unwrap();
    let text = String::from_utf8_lossy(&request);
    assert!(text.starts_with("POST /cap HTTP/1.1"), "{text}");
    assert!(
        text.to_ascii_lowercase()
            .contains("content-type: application/llsd+xml")
    );
    assert!(request.ends_with(&seed_body(&["SimulatorFeatures".into()])));
}

#[tokio::test]
async fn seed_failures_are_typed() {
    let http = crate::login::http_client().unwrap();
    assert!(matches!(
        request_seed(&http, "ftp://127.0.0.1/seed").await,
        Err(CapsError::Url)
    ));
    let (url, server) = serve_once(reply("404 Not Found", b"")).await;
    assert!(matches!(
        request_seed(&http, &url).await,
        Err(CapsError::Status(404))
    ));
    server.await.unwrap();
    let big = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        MAX_SEED_BODY + 1
    );
    let (url, server) = serve_once(big.into_bytes()).await;
    assert!(matches!(
        request_seed(&http, &url).await,
        Err(CapsError::TooLarge { limit, .. }) if limit == MAX_SEED_BODY
    ));
    server.await.unwrap();
    assert!(ferroan_diag::metrics().contains(&refused(BOT_SEED_BODY)));
}

fn refused(limit: &str) -> String {
    format!("limit=\"{limit}\",action=\"refuse\"")
}

/// The `bot.event-body` hits so far. The counter is process-wide, so the
/// test compares it before and after its own polls.
fn event_body_refusals() -> u64 {
    let line = refused(BOT_EVENT_BODY);
    ferroan_diag::metrics()
        .lines()
        .find(|row| row.contains(&line))
        .and_then(|row| row.rsplit(' ').next())
        .map_or(0, |count| count.parse().unwrap())
}

#[tokio::test]
async fn an_event_reply_over_the_limit_ends_the_queue_and_is_reported() {
    let http = crate::login::http_client().unwrap();
    let before = event_body_refusals();

    // A declared length over the limit is refused before the body is read.
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        MAX_EVENT_BODY + 1
    );
    let (url, server) = serve_once(head.into_bytes()).await;
    let result = poll_event_queue(&http, &url, None).await;
    assert!(
        matches!(&result, Err(EqPollError::Fatal(text)) if text.contains(&MAX_EVENT_BODY.to_string())),
        "{result:?}"
    );
    server.await.unwrap();

    // A body with no length, closed by the server, is counted as it arrives.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/cap", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        read_http_request(&mut sock).await;
        let head =
            b"HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nConnection: close\r\n\r\n";
        let body = vec![b' '; MAX_EVENT_BODY + 1];
        // The client stops reading at the limit, so the rest may not go.
        let _ = sock.write_all(head).await;
        let _ = sock.write_all(&body).await;
        let _ = sock.shutdown().await;
    });
    let result = poll_event_queue(&http, &url, None).await;
    assert!(matches!(result, Err(EqPollError::Fatal(_))), "{result:?}");
    server.await.unwrap();

    assert!(event_body_refusals() >= before + 2);

    // The limit is the event reply's own, larger than the seed's.
    let size = MAX_SEED_BODY + 1;
    let mut body = b"<llsd><map><key>id</key><integer>1</integer><key>events</key><array></array></map></llsd>".to_vec();
    body.resize(size, b' ');
    let (url, server) = serve_once(reply("200 OK", &body)).await;
    let batch = poll_event_queue(&http, &url, None).await.unwrap();
    assert!(batch.events.is_empty());
    server.await.unwrap();
}

#[tokio::test]
async fn poll_statuses_follow_event_queue_get_module() {
    let http = crate::login::http_client().unwrap();
    let (url, server) = serve_once(reply("200 OK", &fixture("events.response.xml"))).await;
    let batch = poll_event_queue(&http, &url, Some(13_075_747))
        .await
        .unwrap();
    assert_eq!(batch.events.len(), 2);
    let request = server.await.unwrap();
    assert!(request.ends_with(&fixture("events.request.xml")));

    for (status, expected) in [
        ("502 Bad Gateway", "retry"),
        ("404 Not Found", "stop"),
        ("500 Internal Server Error", "fatal"),
    ] {
        let (url, server) = serve_once(reply(status, b"")).await;
        let result = poll_event_queue(&http, &url, None).await;
        let kind = match result {
            Err(EqPollError::Retry) => "retry",
            Err(EqPollError::Stop) => "stop",
            Err(EqPollError::Fatal(_)) => "fatal",
            Ok(_) => "ok",
        };
        assert_eq!(kind, expected, "{status}");
        let request = server.await.unwrap();
        assert!(request.ends_with(&poll_body(None)));
    }
    // Nothing listening is a transport failure, which is retried.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/cap", closed.local_addr().unwrap());
    drop(closed);
    assert!(matches!(
        poll_event_queue(&http, &url, None).await,
        Err(EqPollError::Retry)
    ));
}

#[tokio::test]
async fn an_event_queue_url_that_can_never_work_ends_the_queue() {
    let http = crate::login::http_client().unwrap();
    for url in ["ftp://127.0.0.1/cap", "not a url", ""] {
        assert!(
            matches!(
                poll_event_queue(&http, url, None).await,
                Err(EqPollError::Fatal(_))
            ),
            "{url:?}"
        );
    }
}

#[test]
fn a_poll_outlasts_the_held_csharp_poll() {
    // EventQueueGetModule holds a poll for (KEEPALIVE - 2) = 58 seconds.
    assert!(POLL_TIMEOUT > Duration::from_secs(60));
}

#[tokio::test]
async fn a_held_poll_outlasts_the_clients_own_timeout() {
    // A client whose own limit is shorter than the hold: the poll's
    // per-request limit must replace it, or the held reply is lost.
    let held = Duration::from_millis(600);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_millis(200))
        .build()
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/cap", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let request = read_http_request(&mut sock).await;
        tokio::time::sleep(held).await;
        sock.write_all(&reply("200 OK", &fixture("events.response.xml")))
            .await
            .unwrap();
        sock.shutdown().await.unwrap();
        request
    });
    let batch = poll_event_queue(&http, &url, Some(13_075_747))
        .await
        .unwrap();
    assert_eq!(batch.events.len(), 2);
    server.await.unwrap();
}

#[tokio::test]
async fn seed_and_poll_exchanges_go_into_the_live_harness_trace() {
    use ferroan_capture::Kind as RecordKind;
    let http = crate::login::http_client().unwrap();
    let trace = crate::trace::HttpTrace::new();
    trace
        .scope(async {
            let (url, server) = serve_once(reply("200 OK", &fixture("seed.response.xml"))).await;
            request_seed(&http, &url).await.unwrap();
            server.await.unwrap();
            let (url, server) = serve_once(reply("502 Bad Gateway", b"")).await;
            assert!(matches!(
                poll_event_queue(&http, &url, None).await,
                Err(EqPollError::Retry)
            ));
            server.await.unwrap();
        })
        .await;
    let records = trace.records();
    let kinds: Vec<_> = records.iter().map(|record| record.kind).collect();
    assert_eq!(
        kinds,
        [
            RecordKind::HttpRequest,
            RecordKind::HttpResponse,
            RecordKind::HttpRequest,
            RecordKind::HttpResponse
        ]
    );
    assert!(records[0].bytes.ends_with(&seed_body(&[])));
    assert!(records[1].bytes.ends_with(&fixture("seed.response.xml")));
    assert!(records[2].bytes.ends_with(&poll_body(None)));
    assert!(records[3].bytes.starts_with(b"HTTP/1.1 502 "));
}

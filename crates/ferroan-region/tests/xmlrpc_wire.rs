// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The row's evidence over a real socket: an inbound post at the module's port
//! becomes the queued request, the reply matches it, and the outbound send
//! carries the body to a test listener through the P4.32 filter.
//!
//! The expected bytes are the ones `tools/xmlrpc-oracle` recorded from the
//! pin's own `XMLRPCModule.cs`, read back from `fixtures/xmlrpc/`. Nothing here
//! compares Ferroan to Ferroan.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ferroan_region::script_http::{Dns, HttpConfig};
use ferroan_region::xmlrpc::{
    OutboundResult, ReplyMatch, XmlRpcConfig, XmlRpcModule, XmlRpcOutcome, XmlRpcReply, parse_call,
    parse_reply_members,
};
use uuid::Uuid;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/xmlrpc/{name}"))
}

fn fixture_text(name: &str) -> String {
    fs::read_to_string(fixture(name)).unwrap_or_else(|error| panic!("read {name}: {error}"))
}

const ITEM: &str = "00000000-0000-4000-8000-000000000001";
const CHANNEL: &str = "00000000-0000-4000-8000-000000000010";

/// One inbound `methodCall`, spelled the way `XmlRpcRequestDeserializer` reads
/// it.
fn request_body() -> String {
    format!(
        "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName>\
         <params><param><value><struct>\
         <member><name>Channel</name><value><string>{CHANNEL}</string></value></member>\
         <member><name>IntValue</name><value><i4>5</i4></value></member>\
         <member><name>StringValue</name><value><string>ping</string></value></member>\
         </struct></value></param></params></methodCall>"
    )
}

fn post(stream: &mut TcpStream, target: &str, body: &[u8]) {
    let head = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\
         Content-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(body))
        .and_then(|()| stream.flush())
        .unwrap_or_else(|error| panic!("write the post: {error}"));
}

/// Read one HTTP request: its target and its body.
fn read_request(stream: &mut TcpStream) -> (String, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let mut buffer = Vec::new();
    let mut split = None;
    while split.is_none() {
        let mut chunk = [0_u8; 4096];
        let read = stream
            .read(&mut chunk)
            .unwrap_or_else(|error| panic!("read: {error}"));
        assert_ne!(read, 0, "the peer closed before the head arrived");
        buffer.extend_from_slice(&chunk[..read]);
        split = buffer
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|at| at + 4);
        assert!(buffer.len() < 65_536, "the request head never ended");
    }
    let split = split.unwrap();
    let head = String::from_utf8(buffer[..split].to_vec()).unwrap();
    let length: usize = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())?
        })
        .expect("no Content-Length");
    let mut body = buffer[split..].to_vec();
    while body.len() < length {
        let mut chunk = [0_u8; 4096];
        let read = stream
            .read(&mut chunk)
            .unwrap_or_else(|error| panic!("read body: {error}"));
        assert_ne!(read, 0, "the body was cut short");
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    let target = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default()
        .to_owned();
    (target, body)
}

/// Read one HTTP response and answer its body.
fn read_response(stream: &mut TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let mut buffer = Vec::new();
    let mut split = None;
    while split.is_none() {
        let mut chunk = [0_u8; 4096];
        let read = stream
            .read(&mut chunk)
            .unwrap_or_else(|error| panic!("read: {error}"));
        assert_ne!(read, 0, "the peer closed before the response head arrived");
        buffer.extend_from_slice(&chunk[..read]);
        split = buffer
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|at| at + 4);
    }
    let split = split.unwrap();
    let head = String::from_utf8(buffer[..split].to_vec()).unwrap();
    let length: usize = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())?
        })
        .unwrap_or(0);
    let mut body = buffer[split..].to_vec();
    while body.len() < length {
        let mut chunk = [0_u8; 4096];
        let read = stream
            .read(&mut chunk)
            .unwrap_or_else(|error| panic!("read body: {error}"));
        assert_ne!(read, 0, "the response body was cut short");
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    body
}

/// The row's inbound evidence, end to end over a socket: a post at the module's
/// port reaches `handle_request`, which queues it; the script side drains the
/// queue and answers; the post's response is the bytes the pin recorded for an
/// answered reply.
#[test]
fn a_post_at_the_module_port_becomes_the_queued_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let port = address.port() as i32;
    let module = std::sync::Arc::new(
        XmlRpcModule::new(XmlRpcConfig::new(port, 0), &Dns::default()).unwrap(),
    );
    module
        .open_channel(
            11,
            Uuid::parse_str(ITEM).unwrap(),
            Uuid::parse_str(CHANNEL).unwrap(),
        )
        .unwrap();

    // The region's script side answers from inside the wait closure below
    // rather than from a pump thread: `handle_request` builds the queue cell
    // under `state()` and releases it before the wait loop, so the closure
    // holds no lock the drain or the reply needs, and a pump thread polling a
    // millisecond raced a handler that gave up after about thirty polls of
    // real time — on a loaded host the pump could be scheduled later and the
    // handler would answer `Script timeout` for a reason unrelated to the
    // socket path this test pins, the race the fourteenth run's disposition
    // removed from the sibling `post_and_answer`. The drained record travels
    // out over this channel.
    let (tx, rx) = mpsc::channel();

    // The listener thread serves the module's port: read the post, hand the
    // body to the module, write the response back.
    let server = {
        let module = std::sync::Arc::clone(&module);
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let (target, body) = read_request(&mut stream);
            let call = parse_call(&body).expect("the post body parses");
            assert_eq!(call.method, "llRemoteData");
            let tx_wait = tx.clone();
            let mut polls = 0_usize;
            let mut answered = false;
            let outcome = module
                .handle_request(&call, &mut |_| {
                    polls += 1;
                    if answered {
                        return;
                    }
                    let Some(request) = module.next_completed_request() else {
                        return;
                    };
                    let matched = module
                        .remote_data_reply(
                            &request.channel.to_string(),
                            &request.message.to_string(),
                            "pong",
                            7,
                        )
                        .unwrap();
                    answered = true;
                    let _ = tx_wait.send((request, matched));
                })
                .unwrap();
            // The loop tests the processed flag before it sleeps, so answering
            // on the first poll ends it there. A loop that ignored the flag
            // polls the full thirty and the count says so, which is why the
            // count is asserted and not only the outcome; it is exact rather
            // than a bound because nothing is racing it now.
            assert_eq!(
                polls, 1,
                "the answered request must stop at the poll that set the flag"
            );
            let XmlRpcOutcome::Reply(XmlRpcReply::Answered {
                string_value,
                int_value,
            }) = outcome
            else {
                panic!("the post did not answer: {outcome:?}");
            };
            assert_eq!(string_value, "pong");
            assert_eq!(int_value, 7);
            let answer = XmlRpcReply::Answered {
                string_value,
                int_value,
            }
            .body();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n",
                answer.len()
            );
            stream
                .write_all(head.as_bytes())
                .and_then(|()| stream.write_all(answer.as_bytes()))
                .and_then(|()| stream.flush())
                .unwrap();
            target
        })
    };

    let body = request_body().into_bytes();
    let mut stream = TcpStream::connect(address).unwrap();
    post(&mut stream, "/xmlrpc", &body);
    let answer = read_response(&mut stream);
    assert_eq!(
        String::from_utf8_lossy(&answer),
        fixture_text("reply-by-message-id.xml"),
        "the post's response is not the bytes the pin recorded"
    );
    let target = server.join().unwrap();
    assert_eq!(target, "/xmlrpc");

    let (drained, matched) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(matched, ReplyMatch::Matched);
    assert_eq!(drained.local, 11);
    assert_eq!(drained.item.to_string(), ITEM);
    assert_eq!(drained.channel.to_string(), CHANNEL);
    assert_eq!(drained.string_value, "ping");
    assert_eq!(drained.int_value, 5);
    assert_ne!(drained.message, Uuid::nil());
    assert!(!module.has_requests(), "the request left the queue");
}

/// The row's outbound evidence over a socket: the body the module assembled
/// reaches a test listener, and the reply it reads back becomes `Sdata` and
/// `Idata`. The listener answers the way a C# region's `llRemoteData` endpoint
/// answers — the array shape, the bytes the pin's handler recorded — and
/// `SendRequest` takes the struct from either reply shape (753-762). The same
/// destination is refused before the filter's exception list allows it, which
/// is the P4.32 port doing the work.
#[test]
fn the_outbound_send_carries_the_body_to_the_test_listener() {
    // The endpoint that records what went out and answers `pong` / 7 with the
    // handler's own recorded array-shape bytes.
    let endpoint = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint_port = endpoint.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = endpoint.accept().unwrap();
        let (target, body) = read_request(&mut stream);
        // The document is one line, so the method name is found in the whole
        // body rather than at the start of a line.
        let document = String::from_utf8_lossy(&body).into_owned();
        let method = document
            .split_once("<methodName>")
            .and_then(|(_, rest)| rest.split_once("</methodName>"))
            .map_or_else(String::new, |(name, _)| name.to_owned());
        let _ = tx.send((target, method, body));
        // The reply the pin's own handler writes for an answered request: an
        // `ArrayList` of one struct, serialized as `<array><data><value>
        // <struct>`. The recorded bytes are the fixture, so what comes back
        // over the socket is the shape a C# peer answers with.
        let answer = fixture_text("reply-by-message-id.xml");
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            answer.len()
        );
        stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(answer.as_bytes()))
            .and_then(|()| stream.flush())
            .unwrap();
    });

    // The default blacklist covers 127.0.0.0/8, so the same destination is
    // refused and nothing is sent.
    let refused = XmlRpcModule::new(XmlRpcConfig::new(9100, 0), &Dns::default()).unwrap();
    let mut attempted = 0usize;
    let id = refused
        .send_remote_data(
            1,
            Uuid::parse_str(ITEM).unwrap(),
            CHANNEL,
            &format!("http://127.0.0.1:{endpoint_port}/rpc"),
            3,
            "ping",
            &Dns::default(),
            &mut |_| {
                attempted += 1;
                OutboundResult::Failed("not sent".to_owned())
            },
        )
        .unwrap();
    assert_eq!(id, Uuid::nil());
    assert_eq!(
        attempted, 0,
        "the filter let a blacklisted destination through"
    );
    assert_eq!(refused.next_completed_send(), None);

    // With the listener on the exception list the same destination is carried.
    let mut outbound = HttpConfig::pin_defaults(0);
    outbound.except = format!("127.0.0.1:{endpoint_port}");
    let module = XmlRpcModule::new(
        XmlRpcConfig {
            port: 9100,
            outbound,
        },
        &Dns::default(),
    )
    .unwrap();
    let dest = format!("http://127.0.0.1:{endpoint_port}/rpc");
    let id = module
        .send_remote_data(
            1,
            Uuid::parse_str(ITEM).unwrap(),
            CHANNEL,
            &dest,
            3,
            "ping",
            &Dns::default(),
            &mut |call| {
                let mut stream = TcpStream::connect(format!("127.0.0.1:{endpoint_port}"))
                    .expect("the endpoint is listening");
                post(&mut stream, "/rpc", call.body.as_bytes());
                let reply = read_response(&mut stream);
                match parse_reply_members(&reply) {
                    Ok(members) => OutboundResult::Members(members),
                    Err(error) => OutboundResult::Failed(error.to_string()),
                }
            },
        )
        .unwrap();
    assert_ne!(id, Uuid::nil());

    let (target, method, body) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(target, "/rpc");
    assert_eq!(method, "llRemoteData");
    // The bytes the listener recorded are the bytes the pin recorded.
    assert_eq!(
        String::from_utf8_lossy(&body),
        fixture_text("sent-allowed.xml"),
        "the body that went out is not the bytes the pin recorded"
    );

    let done = module.next_completed_send().expect("the send finished");
    assert_eq!(done.id, id);
    assert!(done.finished);
    assert_eq!(done.sdata, "pong");
    assert_eq!(done.idata, 7);
    assert_eq!(
        module.next_completed_send(),
        None,
        "it was taken under the lock"
    );
}

/// A reply whose destination nothing listens on: the pin's catch turns the
/// exception into `Sdata` and leaves `Idata` where it was.
#[test]
fn a_destination_nothing_listens_on_leaves_the_exception_in_sdata() {
    let mut outbound = HttpConfig::pin_defaults(0);
    outbound.except = "127.0.0.1:1".to_owned();
    let module = XmlRpcModule::new(
        XmlRpcConfig {
            port: 9100,
            outbound,
        },
        &Dns::default(),
    )
    .unwrap();
    let id = module
        .send_remote_data(
            1,
            Uuid::parse_str(ITEM).unwrap(),
            CHANNEL,
            "http://127.0.0.1:1/rpc",
            3,
            "ping",
            &Dns::default(),
            &mut |call| {
                let mut stream = TcpStream::connect("127.0.0.1:1");
                match stream.as_mut() {
                    Ok(stream) => {
                        post(stream, "/rpc", call.body.as_bytes());
                        OutboundResult::Failed("unexpected reply".to_owned())
                    }
                    Err(_) => OutboundResult::Failed("connection refused".to_owned()),
                }
            },
        )
        .unwrap();
    let done = module.next_completed_send().expect("the send finished");
    assert_eq!(done.id, id);
    assert!(done.finished);
    assert!(!done.sdata.is_empty());
    assert_eq!(done.idata, 3, "Idata is untouched when the reply failed");
}

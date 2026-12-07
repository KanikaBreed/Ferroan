// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! OTLP/HTTP JSON export. Nothing is sent unless `[Monitoring] OtlpEndpoint`
//! is set. Records are dropped when the queue is full so the server never
//! waits on the collector. A host name is looked up for at most [`DNS_WAIT`].
//! A literal address is not looked up. A timed-out lookup is left to finish
//! on its own thread so startup can return.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use ferroan_diag::{self, Kind, OTLP_DNS, OTLP_HOST_BYTES, OTLP_QUEUE};

use crate::LogError;
use crate::timefmt::stamp;

const QUEUE: usize = 256;
const BATCH: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(2);
/// `otlp.dns`. A name that does not resolve in this time refuses the endpoint.
const DNS_WAIT: Duration = Duration::from_secs(2);
/// `otlp.host-bytes`. A DNS name is at most 253 bytes (RFC 1035).
const MAX_HOST_BYTES: usize = 253;

#[derive(Clone)]
pub(crate) struct Exporter {
    tx: SyncSender<Message>,
    records: Arc<AtomicU64>,
}

pub(crate) struct ExporterTask {
    tx: Option<SyncSender<Message>>,
    thread: Option<JoinHandle<()>>,
}

enum Message {
    Log(LogRecord),
    Span(SpanRecord),
    Flush(mpsc::Sender<()>),
    Stop,
}

#[derive(Clone)]
pub(crate) struct LogRecord {
    pub unix_nano: u64,
    pub severity_number: i32,
    pub severity_text: String,
    pub body: String,
    pub target: String,
    pub agent_id: Option<String>,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
}

#[derive(Clone)]
pub(crate) struct SpanRecord {
    pub name: String,
    pub trace_id: String,
    pub span_id: String,
    pub start_nano: u64,
    pub end_nano: u64,
    pub agent_id: Option<String>,
}

pub(crate) struct Endpoint {
    host: String,
    addr: SocketAddr,
    prefix: String,
}

impl Exporter {
    pub(crate) fn start(endpoint: &str, server: &str) -> Result<(Self, ExporterTask), LogError> {
        let endpoint = Endpoint::parse(endpoint)?;
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let records = Arc::new(AtomicU64::new(0));
        let records_thread = Arc::clone(&records);
        let server = server.to_owned();
        let thread = std::thread::Builder::new()
            .name("ferroan-otlp".to_owned())
            .spawn(move || run(rx, endpoint, server, records_thread))
            .map_err(|error| LogError::Export(error.to_string()))?;
        Ok((
            Self {
                tx: tx.clone(),
                records,
            },
            ExporterTask {
                tx: Some(tx),
                thread: Some(thread),
            },
        ))
    }

    pub(crate) fn log(&self, record: LogRecord) {
        self.records.fetch_add(1, Ordering::Relaxed);
        self.submit(Message::Log(record));
    }

    pub(crate) fn span(&self, record: SpanRecord) {
        self.submit(Message::Span(record));
    }

    fn submit(&self, message: Message) {
        match self.tx.try_send(message) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => {
                ferroan_diag::drop_bound(
                    OTLP_QUEUE,
                    Kind::Soft,
                    QUEUE as u64,
                    QUEUE as u64,
                    "otlp",
                );
            }
        }
    }
}

impl Drop for ExporterTask {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let (ack_tx, ack_rx) = mpsc::channel();
            let _ = tx.send(Message::Flush(ack_tx));
            let _ = ack_rx.recv_timeout(Duration::from_secs(3));
            let _ = tx.send(Message::Stop);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(rx: Receiver<Message>, endpoint: Endpoint, server: String, records: Arc<AtomicU64>) {
    let mut logs = Vec::new();
    let mut spans = Vec::new();
    let mut last_error = None;
    loop {
        let message = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut flush = None;
        let mut stop = false;
        match message {
            Some(Message::Log(record)) => logs.push(record),
            Some(Message::Span(record)) => spans.push(record),
            Some(Message::Flush(ack)) => flush = Some(ack),
            Some(Message::Stop) => stop = true,
            None => {}
        }
        while logs.len() < BATCH && spans.len() < BATCH {
            match rx.try_recv() {
                Ok(Message::Log(record)) => logs.push(record),
                Ok(Message::Span(record)) => spans.push(record),
                Ok(Message::Flush(ack)) => flush = Some(ack),
                Ok(Message::Stop) => stop = true,
                Err(_) => break,
            }
        }
        if !logs.is_empty() || !spans.is_empty() || flush.is_some() || stop {
            if let Err(error) = send_batch(
                &endpoint,
                &server,
                &logs,
                &spans,
                records.load(Ordering::Relaxed),
            ) {
                note_error(&mut last_error, &error);
            }
            logs.clear();
            spans.clear();
        }
        if let Some(ack) = flush {
            let _ = ack.send(());
        }
        if stop {
            break;
        }
    }
}

fn note_error(last: &mut Option<Instant>, error: &str) {
    let now = Instant::now();
    if last.is_some_and(|then| now.duration_since(then) < Duration::from_secs(30)) {
        return;
    }
    *last = Some(now);
    eprintln!("ferroan-log: OTLP export failed: {error}");
}

fn send_batch(
    endpoint: &Endpoint,
    server: &str,
    logs: &[LogRecord],
    spans: &[SpanRecord],
    records: u64,
) -> Result<(), String> {
    if !logs.is_empty() {
        post(endpoint, "/v1/logs", &logs_body(server, logs))?;
    }
    if !spans.is_empty() {
        post(endpoint, "/v1/traces", &traces_body(server, spans))?;
    }
    let now = stamp(std::time::SystemTime::now()).unix_nano.to_string();
    post(
        endpoint,
        "/v1/metrics",
        &metrics_body(server, &now, records),
    )
}

fn logs_body(server: &str, logs: &[LogRecord]) -> Value {
    json!({
        "resourceLogs": [{
            "resource": {"attributes": [string_attr("service.name", server)]},
            "scopeLogs": [{
                "scope": {"name": "ferroan-log"},
                "logRecords": logs.iter().map(log_record).collect::<Vec<_>>()
            }]
        }]
    })
}

fn log_record(record: &LogRecord) -> Value {
    let mut value = json!({
        "timeUnixNano": record.unix_nano.to_string(),
        "severityNumber": record.severity_number,
        "severityText": record.severity_text,
        "body": {"stringValue": record.body},
        "attributes": [string_attr("target", &record.target)],
    });
    if let Some(agent) = &record.agent_id {
        push_attr(&mut value, "agent.id", agent);
    }
    if let Some(trace_id) = &record.trace_id {
        value["traceId"] = json!(trace_id);
    }
    if let Some(span_id) = &record.span_id {
        value["spanId"] = json!(span_id);
    }
    value
}

fn traces_body(server: &str, spans: &[SpanRecord]) -> Value {
    json!({
        "resourceSpans": [{
            "resource": {"attributes": [string_attr("service.name", server)]},
            "scopeSpans": [{
                "scope": {"name": "ferroan-log"},
                "spans": spans.iter().map(span_record).collect::<Vec<_>>()
            }]
        }]
    })
}

fn span_record(record: &SpanRecord) -> Value {
    let mut value = json!({
        "traceId": record.trace_id,
        "spanId": record.span_id,
        "name": record.name,
        "kind": 1,
        "startTimeUnixNano": record.start_nano.to_string(),
        "endTimeUnixNano": record.end_nano.to_string(),
    });
    if let Some(agent) = &record.agent_id {
        value["attributes"] = json!([string_attr("agent.id", agent)]);
    }
    value
}

fn metrics_body(server: &str, now: &str, records: u64) -> Value {
    json!({
        "resourceMetrics": [{
            "resource": {"attributes": [string_attr("service.name", server)]},
            "scopeMetrics": [{
                "scope": {"name": "ferroan-log"},
                "metrics": [
                    {
                        "name": "ferroan_process_up",
                        "gauge": {"dataPoints": [{"asInt": "1", "timeUnixNano": now}]}
                    },
                    {
                        "name": "ferroan_log_records_total",
                        "sum": {
                            "aggregationTemporality": 2,
                            "isMonotonic": true,
                            "dataPoints": [{"asInt": records.to_string(), "timeUnixNano": now}]
                        }
                    }
                ]
            }]
        }]
    })
}

fn string_attr(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

fn push_attr(value: &mut Value, key: &str, attr: &str) {
    if let Some(list) = value.get_mut("attributes").and_then(Value::as_array_mut) {
        list.push(string_attr(key, attr));
    }
}

pub(crate) fn post(endpoint: &Endpoint, path: &str, body: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec(body).map_err(|error| error.to_string())?;
    let mut stream = TcpStream::connect_timeout(&endpoint.addr, TIMEOUT)
        .map_err(|error| format!("connect: {error}"))?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(TIMEOUT))
        .map_err(|error| error.to_string())?;
    let target = format!("{}{path}", endpoint.prefix);
    let header = format!(
        "POST {target} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
        host = endpoint.host,
        len = bytes.len(),
    );
    stream
        .write_all(header.as_bytes())
        .map_err(|error| error.to_string())?;
    stream
        .write_all(&bytes)
        .map_err(|error| error.to_string())?;
    let mut buf = [0u8; 80];
    let read = stream.read(&mut buf).unwrap_or(0);
    let text = String::from_utf8_lossy(&buf[..read]);
    let status = text.split_whitespace().nth(1).unwrap_or("");
    match status {
        "200" | "202" | "204" => Ok(()),
        _ => Err(format!("HTTP {status}")),
    }
}

impl Endpoint {
    pub(crate) fn parse(raw: &str) -> Result<Self, LogError> {
        resolve(raw, DNS_WAIT, system_lookup)
    }
}

fn system_lookup(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    Ok((host, port).to_socket_addrs()?.collect())
}

fn resolve(
    raw: &str,
    wait: Duration,
    lookup: impl FnOnce(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + 'static,
) -> Result<Endpoint, LogError> {
    let text = raw.trim().trim_end_matches('/');
    let Some(rest) = text.strip_prefix("http://") else {
        return Err(LogError::Endpoint);
    };
    if rest.contains('@') || rest.is_empty() {
        return Err(LogError::Endpoint);
    }
    let (authority, path) = rest
        .split_once('/')
        .map_or((rest, ""), |(host, path)| (host, path));
    if authority.is_empty() {
        return Err(LogError::Endpoint);
    }
    let (host, port) = if let Some(host) = authority.strip_prefix('[') {
        let (host, port) = host.split_once("]:").ok_or(LogError::Endpoint)?;
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host, port)
    } else {
        (authority, "80")
    };
    if host.is_empty() {
        return Err(LogError::Endpoint);
    }
    if host.len() > MAX_HOST_BYTES {
        let observed = u64::try_from(host.len()).unwrap_or(u64::MAX);
        ferroan_diag::refuse(
            OTLP_HOST_BYTES,
            Kind::Hard,
            MAX_HOST_BYTES as u64,
            observed,
            "otlp",
        );
        return Err(LogError::Host);
    }
    let port: u16 = port.parse().map_err(|_| LogError::Endpoint)?;
    let addr = lookup_addr(host, port, wait, lookup)?;
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("/{path}")
    };
    Ok(Endpoint {
        host: authority.to_owned(),
        addr,
        prefix,
    })
}

fn lookup_addr(
    host: &str,
    port: u16,
    wait: Duration,
    lookup: impl FnOnce(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + 'static,
) -> Result<SocketAddr, LogError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let host = host.to_owned();
    let (tx, rx) = mpsc::channel();
    // Detach the join handle. A resolver that does not return must not keep
    // `parse` on the caller after `wait`.
    std::thread::Builder::new()
        .name("ferroan-otlp-dns".to_owned())
        .spawn(move || {
            let _ = tx.send(lookup(&host, port));
        })
        .map_err(|_| LogError::Endpoint)?;
    match rx.recv_timeout(wait) {
        Ok(Ok(addrs)) => addrs.into_iter().next().ok_or(LogError::Endpoint),
        Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => Err(LogError::Endpoint),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let waited = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
            ferroan_diag::refuse(OTLP_DNS, Kind::Hard, waited, waited, "otlp");
            Err(LogError::Lookup)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_log_and_a_span_are_posted_as_otlp_json() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let saved = Arc::clone(&bodies);
        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(TIMEOUT));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            buf.extend_from_slice(&chunk[..count]);
                            if buf.windows(4).any(|window| window == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head.lines().find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        if name.eq_ignore_ascii_case("content-length") {
                            value.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    });
                    let mut body = body.to_owned();
                    if let Some(length) = length {
                        while body.len() < length {
                            match stream.read(&mut chunk) {
                                Ok(0) | Err(_) => break,
                                Ok(count) => {
                                    body.push_str(&String::from_utf8_lossy(&chunk[..count]))
                                }
                            }
                        }
                        body.truncate(length);
                    }
                    saved.lock().expect("bodies").push(body);
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let (exporter, task) =
            Exporter::start(&format!("http://{addr}"), "ferroan-region").expect("start");
        let trace_id = "0123456789abcdef0123456789abcdef";
        let span_id = "0123456789abcdef";
        exporter.log(LogRecord {
            unix_nano: 1,
            severity_number: 9,
            severity_text: "INFO".to_owned(),
            body: "login accepted".to_owned(),
            target: "ferroan_region".to_owned(),
            agent_id: Some("agent".to_owned()),
            trace_id: Some(trace_id.to_owned()),
            span_id: Some(span_id.to_owned()),
        });
        exporter.span(SpanRecord {
            name: "login".to_owned(),
            trace_id: trace_id.to_owned(),
            span_id: span_id.to_owned(),
            start_nano: 1,
            end_nano: 2,
            agent_id: None,
        });
        drop(exporter);
        drop(task);
        let _ = server.join();
        let joined = bodies.lock().expect("bodies").join("\n");
        assert!(joined.contains("login accepted"), "{joined}");
        assert!(joined.contains(trace_id), "{joined}");
        assert!(joined.contains("ferroan_process_up"), "{joined}");
    }

    #[test]
    fn the_production_lookup_bounds_are_stable() {
        assert_eq!(DNS_WAIT, Duration::from_secs(2));
        assert_eq!(MAX_HOST_BYTES, 253);
    }

    #[test]
    fn a_literal_address_does_not_wait_on_dns() {
        let endpoint =
            resolve("http://127.0.0.1:4318", Duration::from_millis(20), stall).expect("ipv4");
        assert_eq!(endpoint.addr.to_string(), "127.0.0.1:4318");
        assert_eq!(endpoint.host, "127.0.0.1:4318");
        let endpoint =
            resolve("http://[::1]:4318/", Duration::from_millis(20), stall).expect("ipv6");
        assert_eq!(endpoint.addr.to_string(), "[::1]:4318");
        assert_eq!(endpoint.host, "[::1]:4318");
        assert!(endpoint.prefix.is_empty());
    }

    #[test]
    fn a_host_longer_than_a_dns_name_is_refused() {
        let before = refuse_hits("otlp.host-bytes");
        let host = "a".repeat(MAX_HOST_BYTES + 1);
        let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&called);
        let error = resolve(
            &format!("http://{host}/v1"),
            Duration::from_secs(1),
            move |_, _| {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(Vec::new())
            },
        );
        let error = must_err(error);
        assert!(matches!(error, LogError::Host));
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
        assert!(refuse_hits("otlp.host-bytes") > before);
        let host = "a".repeat(MAX_HOST_BYTES);
        let endpoint = resolve(
            &format!("http://{host}:9"),
            Duration::from_secs(1),
            |got, port| {
                assert_eq!(got.len(), MAX_HOST_BYTES);
                assert_eq!(port, 9);
                Ok(vec!["127.0.0.1:9".parse().expect("addr")])
            },
        )
        .expect("name at the cap");
        assert_eq!(endpoint.addr.to_string(), "127.0.0.1:9");
    }

    #[test]
    fn f020_endpoint_parse_hang() {
        let input = finding(&[
            0x68, 0x74, 0x74, 0x70, 0x3a, 0x2f, 0x2f, 0x65, 0x78, 0x61, 0x2d, 0x70, 0x6c, 0x65,
            0x2e, 0x63, 0x6f, 0x6d, 0x2f, 0x70, 0x61, 0x74, 0x68, 0x70, 0x3a, 0x2f, 0x2f, 0x65,
            0x78, 0x61, 0x6d, 0x70, 0x6c, 0x65, 0x2e, 0x63, 0x6f, 0x6d, 0x2f, 0x70, 0x61, 0x74,
            0x68,
        ]);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = std::sync::Arc::clone(&seen);
        let endpoint = resolve(&input, Duration::from_secs(1), move |host, port| {
            *slot.lock().expect("host") = Some((host.to_owned(), port));
            Ok(vec!["127.0.0.1:80".parse().expect("addr")])
        })
        .expect("name");
        assert_eq!(
            seen.lock().expect("host").as_ref(),
            Some(&("exa-ple.com".to_owned(), 80))
        );
        assert_eq!(endpoint.host, "exa-ple.com");
        assert_eq!(endpoint.prefix, "/pathp://example.com/path");
        assert_eq!(endpoint.addr.to_string(), "127.0.0.1:80");
        assert_lookup_stops(&input);
    }

    #[test]
    fn f049_endpoint_parse_hang() {
        let input = finding(&[
            0x68, 0x74, 0x74, 0x70, 0x3a, 0x2f, 0x2f, 0x65, 0x78, 0x61, 0x2d, 0x70, 0x6c, 0x65,
            0x2e, 0x63, 0x6f, 0x6d, 0x3a, 0x38, 0x30,
        ]);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = std::sync::Arc::clone(&seen);
        let endpoint = resolve(&input, Duration::from_secs(1), move |host, port| {
            *slot.lock().expect("host") = Some((host.to_owned(), port));
            Ok(vec!["127.0.0.1:80".parse().expect("addr")])
        })
        .expect("name");
        assert_eq!(
            seen.lock().expect("host").as_ref(),
            Some(&("exa-ple.com".to_owned(), 80))
        );
        assert_eq!(endpoint.host, "exa-ple.com:80");
        assert!(endpoint.prefix.is_empty());
        assert_eq!(endpoint.addr.to_string(), "127.0.0.1:80");
        assert_lookup_stops(&input);
    }

    fn assert_lookup_stops(input: &str) {
        let before = refuse_hits("otlp.dns");
        let started = Instant::now();
        let error = must_err(resolve(input, Duration::from_millis(50), stall));
        assert!(matches!(error, LogError::Lookup));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(refuse_hits("otlp.dns") > before);
    }

    fn must_err(result: Result<Endpoint, LogError>) -> LogError {
        match result {
            Err(error) => error,
            Ok(_) => panic!("endpoint resolved"),
        }
    }

    fn finding(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).expect("finding")
    }

    /// Blocks until the process ends. `recv` does not wake while the sender lives.
    fn stall(_host: &str, _port: u16) -> std::io::Result<Vec<SocketAddr>> {
        let (_held, rx) = mpsc::channel::<()>();
        let _ = rx.recv();
        Ok(Vec::new())
    }

    fn refuse_hits(id: &str) -> u64 {
        let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle))
            .and_then(|rest| rest.trim().parse().ok())
            .unwrap_or(0)
    }
}

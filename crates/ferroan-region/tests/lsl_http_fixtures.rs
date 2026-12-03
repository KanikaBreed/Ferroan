#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Digest and literal lines from `tools/lsl-http-oracle` on .NET 10.0.14.

use std::fs;
use std::path::PathBuf;

use ferroan_region::lsl_http::{
    AllowXss, BODY_BYTE_CAP, Bound, ContentSet, HEADER_COUNT_CAP, HOST_BYTE_CAP, Inbound,
    InboundOutcome, PartView, Poll, QUERY_BYTE_CAP, REQUEST_CAP, Released, Respond, URL_BYTE_CAP,
    URL_CAP, UrlAsk, UrlConfig, UrlModule, UrlOutcome, VALUE_BYTE_CAP, format_fixed6, html_encode,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/lsl-http/{name}"))
}

fn esc(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('|', "\\|")
        .replace(';', "\\;")
}

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn uuid_of(text: &str) -> Uuid {
    Uuid::parse_str(text).unwrap_or_else(|_| panic!("uuid {text}"))
}

fn text<'a>(step: &'a Value, name: &str) -> &'a str {
    step.get(name).and_then(Value::as_str).unwrap_or("")
}

fn guid(step: &Value, name: &str) -> Uuid {
    uuid_of(step[name].as_str().unwrap())
}

fn hdr(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .map(|(name, value)| format!("{}={}", esc(name), esc(value)))
        .collect::<Vec<_>>()
        .join(";")
}

fn module_line(module: &UrlModule) -> String {
    let state = if module.enabled() { "on" } else { "off" };
    let host = esc(module.host());
    let http = module.http_port();
    let https = module.https_port();
    let total = module.total_urls();
    let shard = esc(module.shard());
    let agent = esc(module.user_agent());
    let error = esc(module.error());
    format!(
        "module={state} host={host} http={http} https={https} total={total} shard={shard} agent={agent} error={error}"
    )
}

fn ask(step: &Value) -> UrlAsk {
    let xss = match step.get("xss") {
        None => AllowXss::Absent,
        Some(value) if value.is_null() => AllowXss::Null,
        Some(_) => AllowXss::Set,
    };
    UrlAsk {
        code: guid(step, "code"),
        item: guid(step, "item"),
        host: guid(step, "host"),
        group: guid(step, "group"),
        scene: step.get("scene").and_then(Value::as_bool).unwrap_or(true),
        xss,
    }
}

fn outcome_line(secure: bool, outcome: &UrlOutcome) -> String {
    let word = if secure { "secure" } else { "request" };
    match outcome {
        UrlOutcome::Granted(grant) => {
            let code = grant.code;
            let item = grant.item;
            let free = grant.free;
            let xss = yes(grant.allow_xss);
            let handler = &grant.handler;
            let url = esc(&grant.event_url);
            format!(
                "{word}={code} item={item} result=granted free={free} xss={xss} handler={handler} url={url}"
            )
        }
        UrlOutcome::Denied {
            code,
            item,
            free,
            reason,
        } => {
            let reason = esc(reason);
            format!("{word}={code} item={item} result=denied free={free} reason={reason}")
        }
    }
}

fn release_line(released: &Released) -> String {
    let flag = yes(released.removed);
    let free = released.free;
    let handler = released.handler.as_deref().unwrap_or("-");
    format!("release={flag} free={free} handler={handler}")
}

fn inbound_line(outcome: &InboundOutcome) -> String {
    match outcome {
        InboundOutcome::Accepted(stored) => {
            let raw = esc(&stored.raw);
            let info = esc(&stored.path_info);
            let key = esc(&stored.key);
            let method = esc(&stored.method);
            let body = esc(&stored.body);
            let query = esc(&stored.query);
            let ip = esc(&stored.ip);
            let script = esc(&stored.script_url);
            let headers = hdr(&stored.headers);
            let item = stored.item;
            let posted = stored.request;
            format!(
                "inbound=ok raw={raw} info={info} key={key} method={method} body={body} query={query} ip={ip} script={script} hdr={headers} item={item} posted={posted}"
            )
        }
        InboundOutcome::Status(status) if status.code == 404 => {
            let raw = esc(&status.raw);
            let key = esc(&status.key);
            format!("inbound=404 raw={raw} key={key}")
        }
        InboundOutcome::Status(status) if !status.fault.is_empty() => {
            let fault = status.fault;
            let stored = yes(status.stored);
            let raw = esc(&status.raw);
            format!("inbound=400 fault={fault} stored={stored} raw={raw}")
        }
        InboundOutcome::Status(status) => {
            let raw = esc(&status.raw);
            format!("inbound=400 raw={raw}")
        }
    }
}

fn content_line(set: &ContentSet) -> String {
    match set {
        ContentSet::Missing => "content=missing".to_owned(),
        ContentSet::Set { type_name } => format!("content=set type={}", esc(type_name)),
    }
}

fn respond_line(respond: &Respond) -> String {
    match respond {
        Respond::Missing => "respond=missing".to_owned(),
        Respond::Ignored => "respond=ignored".to_owned(),
        Respond::Sent { body } => format!("respond=sent body={}", esc(body)),
    }
}

fn poll_line(poll: &Poll) -> String {
    match poll {
        Poll::Empty => "events=empty".to_owned(),
        Poll::Timeout => "events=timeout".to_owned(),
        Poll::Ready(ready) => {
            let code = ready.code;
            let body = esc(&ready.body);
            let content_type = esc(&ready.content_type);
            let origin = if ready.origin { "*" } else { "-" };
            let headers = hdr(&ready.headers);
            format!(
                "events=code={code} body={body} type={content_type} keep=no origin={origin} hdr={headers}"
            )
        }
    }
}

fn part_of(step: &Value) -> Option<PartView> {
    let part = step.get("part")?;
    if !part.is_object() {
        return None;
    }
    let floats = |name: &str| -> Vec<f32> {
        part[name]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().parse().unwrap())
            .collect()
    };
    let pos = floats("pos");
    let vel = floats("vel");
    let rot = floats("rot");
    Some(PartView {
        name: part["name"].as_str().unwrap().to_owned(),
        id: guid(part, "id"),
        owner: guid(part, "owner"),
        region: part["region"].as_str().unwrap().to_owned(),
        world_x: part["x"].as_u64().unwrap() as u32,
        world_y: part["y"].as_u64().unwrap() as u32,
        position: [pos[0], pos[1], pos[2]],
        velocity: [vel[0], vel[1], vel[2]],
        rotation: [rot[0], rot[1], rot[2], rot[3]],
    })
}

fn headers_of(step: &Value) -> Vec<(String, String)> {
    step.get("headers")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    let cols = row.as_array().unwrap();
                    (
                        cols[0].as_str().unwrap().to_owned(),
                        cols[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn body_of(step: &Value) -> Vec<u8> {
    if let Some(bytes) = step.get("bytes").and_then(Value::as_array) {
        return bytes
            .iter()
            .map(|value| value.as_u64().unwrap() as u8)
            .collect();
    }
    text(step, "body").as_bytes().to_vec()
}

fn inbound_of(step: &Value) -> Inbound {
    Inbound {
        url: text(step, "url").to_owned(),
        method: text(step, "method").to_owned(),
        remote: text(step, "remote").to_owned(),
        headers: headers_of(step),
        body: body_of(step),
        request: guid(step, "id"),
        tick: step["tick"].as_i64().unwrap() as i32,
        length_fault: text(step, "fault") == "length",
    }
}

struct World {
    module: Option<UrlModule>,
}

impl World {
    fn apply(&mut self, step: &Value) -> String {
        let op = step["op"].as_str().unwrap();
        match op {
            "module" => {
                let module = UrlModule::new(UrlConfig {
                    enabled: step["enabled"].as_bool().unwrap(),
                    error: text(step, "error").to_owned(),
                    host: text(step, "host").to_owned(),
                    http_port: step["http"].as_u64().unwrap() as u32,
                    https_port: step["https"].as_u64().unwrap() as u32,
                    total_urls: step["total"].as_i64().unwrap() as i32,
                    shard: text(step, "shard").to_owned(),
                    user_agent: text(step, "agent").to_owned(),
                })
                .unwrap();
                let line = module_line(&module);
                self.module = Some(module);
                line
            }
            "request" => outcome_line(false, &self.module.as_mut().unwrap().request_url(ask(step))),
            "secure" => outcome_line(
                true,
                &self.module.as_mut().unwrap().request_secure_url(ask(step)),
            ),
            "release" => release_line(
                &self
                    .module
                    .as_mut()
                    .unwrap()
                    .release_url(text(step, "url"))
                    .unwrap(),
            ),
            "inbound" => inbound_line(
                &self
                    .module
                    .as_mut()
                    .unwrap()
                    .inbound(inbound_of(step))
                    .unwrap(),
            ),
            "content" => content_line(
                &self
                    .module
                    .as_mut()
                    .unwrap()
                    .http_content_type(guid(step, "id"), text(step, "type"))
                    .unwrap(),
            ),
            "respond" => respond_line(
                &self
                    .module
                    .as_mut()
                    .unwrap()
                    .http_response(
                        guid(step, "id"),
                        step["status"].as_i64().unwrap() as i32,
                        text(step, "body"),
                    )
                    .unwrap(),
            ),
            "header" => {
                let read = self
                    .module
                    .as_ref()
                    .unwrap()
                    .http_header(guid(step, "id"), text(step, "name"))
                    .unwrap();
                let value = esc(&read.value);
                let found = yes(read.found);
                format!("httpheader={value} found={found}")
            }
            "has" => {
                let flag = yes(self
                    .module
                    .as_ref()
                    .unwrap()
                    .has_events(guid(step, "id"), step["tick"].as_i64().unwrap() as i32));
                format!("has={flag}")
            }
            "none" => match self
                .module
                .as_mut()
                .unwrap()
                .no_events(guid(step, "id"), step["tick"].as_i64().unwrap() as i32)
            {
                Poll::Timeout => "none=timeout".to_owned(),
                _ => "none=empty".to_owned(),
            },
            "events" => {
                let part = part_of(step);
                poll_line(
                    &self
                        .module
                        .as_mut()
                        .unwrap()
                        .get_events(
                            guid(step, "id"),
                            step["tick"].as_i64().unwrap() as i32,
                            part.as_ref(),
                        )
                        .unwrap(),
                )
            }
            "drop" => {
                let flag = yes(self.module.as_mut().unwrap().drop_request(guid(step, "id")));
                format!("drop={flag}")
            }
            "free" => format!("free={}", self.module.as_ref().unwrap().free_urls()),
            "count" => format!(
                "count={}",
                self.module.as_ref().unwrap().url_count(guid(step, "group"))
            ),
            "script" => format!(
                "script={}",
                self.module
                    .as_mut()
                    .unwrap()
                    .script_removed(guid(step, "item"))
            ),
            "object" => format!(
                "object={}",
                self.module
                    .as_mut()
                    .unwrap()
                    .object_removed(guid(step, "host"))
            ),
            "fixed" => {
                let texts = step["bits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|bits| {
                        format_fixed6(f32::from_bits(
                            u32::from_str_radix(bits.as_str().unwrap(), 16).unwrap(),
                        ))
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!("fixed={texts}")
            }
            "encode" => format!("encode={}", esc(&html_encode(text(step, "text")))),
            other => panic!("op {other}"),
        }
    }
}

fn canonical(cases: &Value) -> String {
    let mut text = String::new();
    for case in cases.as_array().unwrap() {
        let mut world = World { module: None };
        let mut parts = Vec::new();
        for step in case["steps"].as_array().unwrap() {
            parts.push(world.apply(step));
        }
        text.push_str(case["id"].as_str().unwrap());
        text.push_str(" | ");
        text.push_str(&parts.join(" | "));
        text.push('\n');
    }
    text
}

#[test]
fn lsl_http_matches_dotnet_digest_and_literals() {
    let cases: Value =
        serde_json::from_str(&fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let digest: Value =
        serde_json::from_str(&fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    let literals: Value =
        serde_json::from_str(&fs::read_to_string(fixture("literals.json")).unwrap()).unwrap();
    let text = canonical(&cases);
    if std::env::var_os("FERROAN_HTTP_CANONICAL").is_some() {
        eprintln!("{text}");
    }
    let hash = Sha256::digest(text.as_bytes());
    let hash = hash
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let mut mismatches = Vec::new();
    for item in literals.as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        let expected = item["line"].as_str().unwrap();
        let actual = text
            .lines()
            .find(|line| line.starts_with(&format!("{id} | ")))
            .unwrap_or("");
        if actual != expected {
            mismatches.push(format!("{id}\n  oracle {expected}\n  rust   {actual}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert_eq!(hash, digest["digest"].as_str().unwrap());
    assert_eq!(
        digest["cases"].as_u64().unwrap(),
        cases.as_array().unwrap().len() as u64
    );
    assert_eq!(digest["runtime"].as_str().unwrap(), "10.0.14");
    assert_eq!(digest["culture"].as_str().unwrap(), "en-US");
    assert_eq!(digest["html"].as_str().unwrap(), "System.Web.HttpUtility");
    assert_eq!(
        digest["pin"].as_str().unwrap(),
        "41f18f983bb2bfc82e033fed410d361ba57d5aa4"
    );
}

#[test]
fn refuses_outside_sizes() {
    let long_host = "h".repeat(HOST_BYTE_CAP + 1);
    assert_eq!(
        UrlModule::new(config(true, &long_host, 4)).err(),
        Some(Bound::Host)
    );

    let mut wide = config(true, "example.test", 4);
    wide.total_urls = URL_CAP + 1;
    assert_eq!(UrlModule::new(wide).err(), Some(Bound::Urls));

    let mut shard = config(true, "example.test", 4);
    shard.shard = "s".repeat(VALUE_BYTE_CAP + 1);
    assert_eq!(UrlModule::new(shard).err(), Some(Bound::Value));

    let mut module = UrlModule::new(config(true, "example.test", 4)).unwrap();
    let code = Uuid::from_u128(1);
    module.request_url(sample(code));
    let url = format!("http://example.test:9000/lslhttp/{code}");
    let long_value = "v".repeat(VALUE_BYTE_CAP + 1);
    let error = module
        .inbound(call(
            &url,
            Uuid::from_u128(20),
            &[(long_value.clone(), "a".to_owned())],
            b"",
        ))
        .unwrap_err();
    assert_eq!(error, Bound::Value);

    let headers = (0..HEADER_COUNT_CAP + 1)
        .map(|index| (format!("H{index}"), "v".to_owned()))
        .collect::<Vec<_>>();
    let error = module
        .inbound(call(&url, Uuid::from_u128(21), &headers, b""))
        .unwrap_err();
    assert_eq!(error, Bound::HeaderCount);

    let error = module
        .inbound(call(
            &url,
            Uuid::from_u128(22),
            &[],
            &vec![b'a'; BODY_BYTE_CAP + 1],
        ))
        .unwrap_err();
    assert_eq!(error, Bound::Body);
    assert!(!module.has_events(Uuid::from_u128(22), 0));

    let long_query = format!("{url}?{}", "a".repeat(QUERY_BYTE_CAP));
    let error = module
        .inbound(call(&long_query, Uuid::from_u128(23), &[], b""))
        .unwrap_err();
    assert_eq!(error, Bound::Query);
    let shaped = format!("{url}?p=%+1&n=%aé");
    module
        .inbound(call(&shaped, Uuid::from_u128(29), &[], b""))
        .unwrap();

    let long_path = format!("http://example.test/{}", "a".repeat(URL_BYTE_CAP + 1));
    let error = module
        .inbound(call(&long_path, Uuid::from_u128(23), &[], b""))
        .unwrap_err();
    assert_eq!(error, Bound::Url);

    module
        .inbound(call(&url, Uuid::from_u128(24), &[], b"ok"))
        .unwrap();
    let error = module
        .http_response(Uuid::from_u128(24), 200, &"b".repeat(BODY_BYTE_CAP + 1))
        .unwrap_err();
    assert_eq!(error, Bound::Body);
    let error = module
        .http_content_type(Uuid::from_u128(24), &long_value)
        .unwrap_err();
    assert_eq!(error, Bound::Value);
    let error = module
        .release_url(&"u".repeat(URL_BYTE_CAP + 1))
        .unwrap_err();
    assert_eq!(error, Bound::Url);

    let mut huge = PartView {
        name: "n".repeat(VALUE_BYTE_CAP + 1),
        id: Uuid::from_u128(5),
        owner: Uuid::from_u128(6),
        region: "Region".to_owned(),
        world_x: 1,
        world_y: 1,
        position: [0.0; 3],
        velocity: [0.0; 3],
        rotation: [0.0; 4],
    };
    let error = module
        .get_events(Uuid::from_u128(24), 0, Some(&huge))
        .unwrap_err();
    assert_eq!(error, Bound::Value);
    huge.name = "Box".to_owned();
    huge.region = "r".repeat(VALUE_BYTE_CAP + 1);
    let error = module
        .get_events(Uuid::from_u128(24), 0, Some(&huge))
        .unwrap_err();
    assert_eq!(error, Bound::Value);

    // Ids 29 and 24 are already stored. The next new id past the cap is refused.
    for index in 0..REQUEST_CAP - 2 {
        let id = Uuid::from_u128(1_000 + index as u128);
        module.inbound(call(&url, id, &[], b"")).unwrap();
    }
    let error = module
        .inbound(call(
            &url,
            Uuid::from_u128(1_000 + REQUEST_CAP as u128),
            &[],
            b"",
        ))
        .unwrap_err();
    assert_eq!(error, Bound::Requests);
}

fn call(url: &str, request: Uuid, headers: &[(String, String)], body: &[u8]) -> Inbound {
    Inbound {
        url: url.to_owned(),
        method: "GET".to_owned(),
        remote: "203.0.113.8".to_owned(),
        headers: headers.to_vec(),
        body: body.to_vec(),
        request,
        tick: 0,
        length_fault: false,
    }
}

fn config(enabled: bool, host: &str, total: i32) -> UrlConfig {
    UrlConfig {
        enabled,
        error: String::new(),
        host: host.to_owned(),
        http_port: 9000,
        https_port: 0,
        total_urls: total,
        shard: "OpenSim".to_owned(),
        user_agent: String::new(),
    }
}

fn sample(code: Uuid) -> UrlAsk {
    UrlAsk {
        code,
        item: Uuid::from_u128(2),
        host: Uuid::from_u128(3),
        group: Uuid::from_u128(4),
        scene: true,
        xss: AllowXss::Absent,
    }
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Digest and literal lines from `tools/script-http-oracle` on .NET 10.0.14.

use std::fs;
use std::path::PathBuf;

use ferroan_region::script_http::{
    Apply, Bound, Connect, Dns, HttpConfig, IpAnswer, ScriptHttp, StartError, StartWho,
    cidr_contains, explain_list, mime_valid, parse_ip_answer,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/script-http/{name}"))
}

fn esc(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('|', "\\|")
}

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn bits(value: Option<f32>) -> String {
    match value {
        Some(value) => format!("{:08x}", value.to_bits()),
        None => "-".to_owned(),
    }
}

fn uuid_str(text: &str) -> Uuid {
    Uuid::parse_str(text).unwrap_or_else(|_| panic!("uuid {text}"))
}

struct World {
    dns: Dns,
    module: Option<ScriptHttp>,
    last: Option<Uuid>,
}

impl World {
    fn apply(&mut self, step: &Value) -> String {
        let op = step["op"].as_str().unwrap();
        if let Some(map) = step.get("dns").filter(|value| value.is_object()) {
            self.dns = read_dns(map);
        }
        if op == "dns" {
            if let Some(map) = step.get("hosts") {
                self.dns = read_dns(map);
            }
            if let Some(now) = step.get("now").and_then(Value::as_i64)
                && let Some(module) = self.module.as_mut()
            {
                module.set_now(now);
            }
            return "dns".to_owned();
        }
        if let Some(now) = step.get("now").and_then(Value::as_i64)
            && let Some(module) = self.module.as_mut()
        {
            module.set_now(now);
        }
        match op {
            "cidr" => cidr_line(step),
            "parse" => self.parse_line(step),
            "module" => self.open(step),
            "allow" => self.allow(step),
            "connect" => self.connect(step),
            "throttle" => self.throttle(step),
            "mime" => format!("mime={}", yes(mime_valid(step["value"].as_str().unwrap()))),
            "start" => self.start(step),
            "send" => self.send(),
            "respond" => self.respond(step),
            "next" => self.next(),
            "stop" => self.stop(step),
            "make" => "make=00000000-0000-0000-0000-000000000000".to_owned(),
            other => panic!("op {other}"),
        }
    }

    fn parse_line(&mut self, step: &Value) -> String {
        if let Some(map) = step.get("dns").filter(|value| value.is_object()) {
            self.dns = read_dns(map);
        }
        let host_names = step.get("hosts").and_then(Value::as_bool).unwrap_or(false);
        let list = explain_list(step["list"].as_str().unwrap(), host_names, &self.dns).unwrap();
        format!(
            "nets={} eps={} hosts={}",
            list.networks.join(","),
            list.endpoints.join(","),
            list.hosts.join(",")
        )
    }

    fn open(&mut self, step: &Value) -> String {
        let mut config =
            HttpConfig::pin_defaults(step.get("now").and_then(Value::as_i64).unwrap_or(0));
        if let Some(timeout) = step.get("timeout").and_then(Value::as_i64) {
            config.timeout_ms = i32::try_from(timeout).unwrap();
        }
        if let Some(threads) = step.get("threads").and_then(Value::as_i64) {
            config.max_threads = i32::try_from(threads).unwrap();
        }
        if let Some(body) = step.get("body_max").and_then(Value::as_i64) {
            config.body_max = i32::try_from(body).unwrap();
        }
        if let Some(value) = step.get("prim_per_sec").and_then(Value::as_f64) {
            config.prim_per_sec = value as f32;
        }
        if let Some(value) = step.get("prim_burst").and_then(Value::as_f64) {
            config.prim_burst = value as f32;
        }
        if let Some(value) = step.get("owner_per_sec").and_then(Value::as_f64) {
            config.owner_per_sec = value as f32;
        }
        if let Some(value) = step.get("owner_burst").and_then(Value::as_f64) {
            config.owner_burst = value as f32;
        }
        if let Some(text) = step.get("blacklist").and_then(Value::as_str) {
            config.blacklist = text.to_owned();
        }
        if let Some(text) = step.get("except").and_then(Value::as_str) {
            config.except = text.to_owned();
        }
        if let Some(refresh) = step.get("refresh_min").and_then(Value::as_i64) {
            config.refresh_minutes = i32::try_from(refresh).unwrap();
        }
        let module = ScriptHttp::new(config, &self.dns).unwrap();
        let settings = module.settings();
        self.module = Some(module);
        format!(
            "timeout={} pool={} body={} buffer={} redirect=no expect=no close=yes",
            settings.timeout_ms,
            settings.max_connections,
            settings.body_max,
            settings.response_buffer
        )
    }

    fn allow(&mut self, step: &Value) -> String {
        let module = self.module.as_mut().unwrap();
        match module.check_allowed(step["url"].as_str().unwrap(), &self.dns) {
            Some(allowed) => format!("allow={}", yes(allowed)),
            None => "allow=invalid".to_owned(),
        }
    }

    fn connect(&mut self, step: &Value) -> String {
        let module = self.module.as_mut().unwrap();
        let via = step.get("via").and_then(Value::as_str);
        let via_port = step
            .get("via_port")
            .and_then(Value::as_u64)
            .map(|port| port as u16);
        match module
            .connect(step["url"].as_str().unwrap(), via, via_port, &self.dns)
            .unwrap()
        {
            Connect::Address(ip) => {
                format!("connect={}", ferroan_region::script_http::format_v4(ip))
            }
            Connect::Proxy => "connect=proxy".to_owned(),
            Connect::Refused(message) => format!("connect=refused:{message}"),
        }
    }

    fn throttle(&mut self, step: &Value) -> String {
        let module = self.module.as_mut().unwrap();
        let local = step["local"].as_u64().unwrap() as u32;
        let owner = uuid_str(step["owner"].as_str().unwrap());
        let at = step["at"].as_f64().unwrap();
        let ret = module.check_throttle(local, owner, at).unwrap();
        format!(
            "ret={} prim={} owner={}",
            yes(ret),
            bits(module.prim_control(local)),
            bits(module.owner_control(owner))
        )
    }

    fn start(&mut self, step: &Value) -> String {
        let module = self.module.as_mut().unwrap();
        let params = strings(step, "params");
        let headers = pairs(step, "headers");
        let body = step.get("body").and_then(Value::as_str).unwrap_or("");
        let id = uuid_str(step["id"].as_str().unwrap());
        match module.start(
            StartWho {
                id,
                local: step["local"].as_u64().unwrap() as u32,
                item: uuid_str(step["item"].as_str().unwrap()),
            },
            step["url"].as_str().unwrap(),
            &params,
            &headers,
            body,
        ) {
            Ok(started) => {
                self.last = Some(id);
                format!(
                    "start=queued method={} mime={} maxlen={} verify={} pragma={}",
                    started.method,
                    started.mime,
                    started.max_len,
                    yes(started.verify),
                    yes(started.pragma)
                )
            }
            Err(StartError::Mime) => "start=mime".to_owned(),
            Err(StartError::Throw) => "start=throw".to_owned(),
            Err(StartError::Bound(bound)) => panic!("bound {bound:?}"),
        }
    }

    fn send(&self) -> String {
        let module = self.module.as_ref().unwrap();
        let assembled = module.assemble(self.last.unwrap()).unwrap();
        let request = assembled
            .request
            .iter()
            .map(|(name, value)| format!("{name}:{value}"))
            .collect::<Vec<_>>()
            .join(",");
        let content = assembled
            .content
            .iter()
            .map(|(name, value)| format!("{name}:{value}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("send=req={request} content={content}")
    }

    fn respond(&mut self, step: &Value) -> String {
        let module = self.module.as_mut().unwrap();
        let body = step.get("body").and_then(Value::as_str).unwrap_or("");
        let location = step.get("location").and_then(Value::as_str);
        let length = step.get("content_length").and_then(Value::as_i64);
        match module
            .apply_response(
                self.last.unwrap(),
                step["status"].as_i64().unwrap() as i32,
                location,
                body,
                length,
                &self.dns,
            )
            .unwrap()
        {
            Apply::Redirect { url, redirects } => format!("redirect={url} n={redirects}"),
            Apply::Done {
                status,
                body,
                times,
            } => {
                format!("status={status} body={} completes={times}", esc(&body))
            }
            Apply::Ignored => "ignored".to_owned(),
        }
    }

    fn next(&mut self) -> String {
        match self.module.as_mut().unwrap().next_completed() {
            None => "next=none".to_owned(),
            Some(item) => format!("next={} body={}", item.status, esc(&item.body)),
        }
    }

    fn stop(&mut self, step: &Value) -> String {
        let module = self.module.as_mut().unwrap();
        let removed = module.stop(
            step["local"].as_u64().unwrap() as u32,
            uuid_str(step["item"].as_str().unwrap()),
            step["at"].as_f64().unwrap(),
        );
        format!(
            "stop=removed={} pending={}",
            yes(removed),
            module.pending_len()
        )
    }
}

fn cidr_line(step: &Value) -> String {
    step["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let cidr = item["cidr"].as_str().unwrap();
            let ip = item["ip"].as_str().unwrap();
            match cidr_contains(cidr, ip) {
                None => format!("invalid {cidr}"),
                Some((network, contains)) => format!("{network} {ip} {}", yes(contains)),
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn read_dns(value: &Value) -> Dns {
    let mut dns = Dns::default();
    for (host, answers) in value.as_object().unwrap() {
        let parsed = answers
            .as_array()
            .unwrap()
            .iter()
            .map(|item| parse_ip_answer(item.as_str().unwrap()).unwrap())
            .collect::<Vec<IpAnswer>>();
        dns.insert(host.clone(), parsed);
    }
    dns
}

fn strings(step: &Value, name: &str) -> Vec<String> {
    step.get(name)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn pairs(step: &Value, name: &str) -> Vec<(String, String)> {
    step.get(name)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    (
                        item[0].as_str().unwrap().to_owned(),
                        item[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn canonical(cases: &Value) -> String {
    let mut text = String::new();
    for case in cases.as_array().unwrap() {
        let mut world = World {
            dns: Dns::default(),
            module: None,
            last: None,
        };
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
fn script_http_matches_dotnet_digest_and_literals() {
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
    assert_eq!(
        digest["pin"].as_str().unwrap(),
        "41f18f983bb2bfc82e033fed410d361ba57d5aa4"
    );
}

#[test]
fn refuses_outside_sizes() {
    let mut module = ScriptHttp::new(HttpConfig::pin_defaults(0), &Dns::default()).unwrap();
    let owner = Uuid::nil();
    let item = Uuid::from_u128(1);
    let url = format!("http://example.test/{}", "a".repeat(8_193));
    let who = |id| StartWho {
        id: Uuid::from_u128(id),
        local: 1,
        item,
    };
    let error = module.start(who(2), &url, &[], &[], "").unwrap_err();
    assert_eq!(error, StartError::Bound(Bound::Url));

    let error = module
        .start(
            who(3),
            "http://example.test/a",
            &[],
            &[],
            &"b".repeat(16_385),
        )
        .unwrap_err();
    assert_eq!(error, StartError::Bound(Bound::Request));

    let headers = (0..65)
        .map(|index| (format!("X-{index}"), "v".to_owned()))
        .collect::<Vec<_>>();
    let error = module
        .start(who(4), "http://example.test/a", &[], &headers, "")
        .unwrap_err();
    assert_eq!(error, StartError::Bound(Bound::HeaderCount));

    let error = module
        .start(
            who(5),
            "http://example.test/a",
            &["a".repeat(8_193)],
            &[],
            "",
        )
        .unwrap_err();
    assert_eq!(error, StartError::Bound(Bound::Value));

    let long_host = "h".repeat(254);
    let mut wide = HttpConfig::pin_defaults(0);
    wide.except = long_host;
    assert_eq!(
        ScriptHttp::new(wide, &Dns::default()).unwrap_err(),
        Bound::Host
    );

    let mut many = HttpConfig::pin_defaults(0);
    many.blacklist = (0..257)
        .map(|index| format!("10.0.0.{}/32", index % 256))
        .collect::<Vec<_>>()
        .join("|");
    // 257 entries: the last index repeats a network, and the count is still 257 strings.
    if many.blacklist.split('|').count() < 257 {
        panic!("entry count");
    }
    // 0..257 produces 257 pieces. Hosts of the form 10.0.0.N/32 with N repeating still count.
    assert_eq!(
        ScriptHttp::new(many, &Dns::default()).unwrap_err(),
        Bound::FilterEntries
    );

    for index in 0..ferroan_region::script_http::THROTTLE_KEY_CAP {
        module.check_throttle(index as u32, owner, 0.0).unwrap();
    }
    let error = module
        .check_throttle(
            ferroan_region::script_http::THROTTLE_KEY_CAP as u32,
            owner,
            0.0,
        )
        .unwrap_err();
    assert_eq!(error, Bound::ThrottleKeys);
    assert!(
        module
            .check_throttle(
                ferroan_region::script_http::THROTTLE_KEY_CAP as u32,
                owner,
                2.0,
            )
            .unwrap()
    );

    let mut wide = HttpConfig::pin_defaults(0);
    wide.prim_burst = 10_000.0;
    wide.owner_burst = 10_000.0;
    wide.owner_per_sec = 1.0;
    let mut owners = ScriptHttp::new(wide, &Dns::default()).unwrap();
    for index in 0..ferroan_region::script_http::THROTTLE_KEY_CAP {
        let id = Uuid::from_u128(index as u128 + 1);
        assert!(owners.check_throttle(7, id, 0.0).unwrap(), "{index}");
    }
    let extra = Uuid::from_u128(ferroan_region::script_http::THROTTLE_KEY_CAP as u128 + 1);
    assert_eq!(
        owners.check_throttle(7, extra, 0.0).unwrap_err(),
        Bound::ThrottleKeys
    );
    assert!(owners.check_throttle(7, extra, 2.0).unwrap());
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Digest and literal lines from `tools/email-oracle` on .NET 10.0.14.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use ferroan_region::email::{
    Bound, Email, EmailConfig, EmailModule, QueueState, SendRequest, inter_object_id,
    mailbox_loose, mailbox_strict,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/email/{name}"))
}

fn uuid_str(text: &str) -> Uuid {
    Uuid::parse_str(text).unwrap_or_else(|_| panic!("uuid {text}"))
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

fn hex(bits: Option<u64>) -> String {
    match bits {
        Some(bits) => format!("{bits:016x}"),
        None => "-".to_owned(),
    }
}

fn queue_word(state: QueueState) -> String {
    match state {
        QueueState::Missing => "missing".to_owned(),
        QueueState::Null => "null".to_owned(),
        QueueState::Count(count) => count.to_string(),
    }
}

fn text<'a>(value: &'a Value, name: &str, fallback: &'a str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or(fallback)
}

fn flag(value: &Value, name: &str, fallback: bool) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(fallback)
}

fn number(value: &Value, name: &str, fallback: f64) -> f64 {
    value.get(name).and_then(Value::as_f64).unwrap_or(fallback)
}

fn whole(value: &Value, name: &str, fallback: i64) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(fallback)
}

fn config_of(case: &Value) -> EmailConfig {
    let from = case.get("smtp_from").and_then(Value::as_str);
    let smtp_from = match from {
        Some(text) if !text.is_empty() => Some(text.to_owned()),
        _ => None,
    };
    EmailConfig {
        enabled: flag(case, "enabled", true),
        host_name: text(case, "host", "example.test").to_owned(),
        inter_object_host: text(case, "inter", "lsl.opensim.local").to_owned(),
        external_objects: flag(case, "external", true),
        smtp: flag(case, "smtp", true),
        owner_per_hour: i32::try_from(whole(case, "owner_per_hour", 500)).unwrap(),
        prim_per_hour: i32::try_from(whole(case, "prim_per_hour", 50)).unwrap(),
        smtp_per_day: i32::try_from(whole(case, "smtp_per_day", 100)).unwrap(),
        smtp_addr_per_hour: i32::try_from(whole(case, "smtp_addr_per_hour", 50)).unwrap(),
        smtp_addr_rate_per_hour: i32::try_from(whole(case, "smtp_rate_per_hour", 50)).unwrap(),
        max_email_size: i32::try_from(whole(case, "max_size", 4096)).unwrap(),
        max_queue: i32::try_from(whole(case, "queue", 50)).unwrap(),
        queue_timeout: number(case, "timeout", 1800.0),
        smtp_from,
        start: number(case, "start", 1000.0),
    }
}

fn local_of(step: &Value) -> BTreeSet<Uuid> {
    step.get("local")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .map(|id| uuid_str(id.as_str().unwrap()))
                .collect()
        })
        .unwrap_or_default()
}

fn dest_queue(module: &EmailModule, address: &str) -> String {
    let trimmed = address.trim();
    let Some(at) = trimmed.find('@') else {
        return "-".to_owned();
    };
    let Some(id) = inter_object_id(&trimmed[..at]) else {
        return "-".to_owned();
    };
    queue_word(module.queue(id))
}

fn send_code(module: &mut EmailModule, step: &Value, local: &BTreeSet<Uuid>) -> &'static str {
    let req = SendRequest {
        object_id: uuid_str(step["object"].as_str().unwrap()),
        owner_id: uuid_str(step["owner"].as_str().unwrap()),
        address: text(step, "address", ""),
        subject: text(step, "subject", "s"),
        body: text(step, "body", "b"),
        name: text(step, "name", "Box"),
        position: text(step, "position", "(1, 2, 3)"),
        region: text(step, "region", "Here (256, 256)"),
        present: flag(step, "present", true),
        now: number(step, "now", 1000.0),
        unix_time: whole(step, "unix", 1_700_000_000),
        local,
    };
    match module.send(req) {
        Ok(code) => code,
        Err(Bound::Address) => "long",
        Err(Bound::Message) => "size",
        Err(Bound::Queue) => "full",
        Err(Bound::ThrottleKeys | Bound::Mailboxes) => "keys",
    }
}

fn mbox_line(step: &Value, strict: bool) -> String {
    let raw = text(step, "address", "");
    let address = if strict { raw } else { raw.trim() };
    let parsed = if strict {
        mailbox_strict(address)
    } else {
        mailbox_loose(address)
    };
    let kind = if strict { "strict" } else { "mbox" };
    match parsed {
        None => format!("{kind} bad text=- addr=-"),
        Some(mail) => format!(
            "{kind} ok text={} addr={}",
            esc(&mail.text),
            esc(&mail.address)
        ),
    }
}

fn run_case(case: &Value) -> String {
    let module =
        EmailModule::new(config_of(case)).unwrap_or_else(|| panic!("config {}", case["id"]));
    let mut module = module;
    let mut parts = Vec::new();
    for step in case["steps"].as_array().unwrap() {
        let op = step["op"].as_str().unwrap();
        let part = match op {
            "mbox" => mbox_line(step, false),
            "strict" => mbox_line(step, true),
            "add" => {
                let id = uuid_str(step["object"].as_str().unwrap());
                module.add_mailbox(id).unwrap();
                format!("add {} queue={}", id, queue_word(module.queue(id)))
            }
            "remove" => {
                let id = uuid_str(step["object"].as_str().unwrap());
                module.remove_mailbox(id);
                format!(
                    "remove {} queue={} last={}",
                    id,
                    queue_word(module.queue(id)),
                    yes(module.last_present(id))
                )
            }
            "ins" => {
                let id = uuid_str(step["object"].as_str().unwrap());
                let email = Email {
                    time: text(step, "time", "1").to_owned(),
                    sender: text(step, "sender", "").to_owned(),
                    subject: text(step, "subject", "").to_owned(),
                    message: text(step, "message", "").to_owned(),
                    num_left: 0,
                };
                let stored = match module.insert_email(id, email, number(step, "now", 1000.0)) {
                    Ok(stored) => stored,
                    Err(Bound::Queue) => false,
                    Err(bound) => panic!("insert {bound:?}"),
                };
                format!(
                    "ins queue={} last={} stored={}",
                    queue_word(module.queue(id)),
                    yes(module.last_present(id)),
                    yes(stored)
                )
            }
            "send" => {
                let local = local_of(step);
                let address = text(step, "address", "");
                let owner = uuid_str(step["owner"].as_str().unwrap());
                let code = send_code(&mut module, step, &local);
                let (from, to, addr, subject, body, task, xowner) = if code == "smtp" {
                    let record = module.last_smtp().unwrap();
                    (
                        esc(&record.from),
                        esc(&record.to),
                        esc(&record.address),
                        esc(&record.subject),
                        esc(&record.body),
                        esc(&record.task_id),
                        esc(&record.owner_id),
                    )
                } else {
                    (
                        "-".to_owned(),
                        "-".to_owned(),
                        "-".to_owned(),
                        "-".to_owned(),
                        "-".to_owned(),
                        "-".to_owned(),
                        "-".to_owned(),
                    )
                };
                format!(
                    "send {code} owner={} smtp={} prim={} sat={} from={from} to={to} addr={addr} subject={subject} body={body} task={task} xowner={xowner} queue={}",
                    hex(module.owner_bits(owner)),
                    hex(Some(module.smtp_bits())),
                    hex(module.prim_bits(address)),
                    hex(module.smtp_addr_bits(address)),
                    dest_queue(&module, address)
                )
            }
            "next" => {
                let id = uuid_str(step["object"].as_str().unwrap());
                let mail = module.get_next(
                    id,
                    text(step, "sender", ""),
                    text(step, "subject", ""),
                    number(step, "now", 1000.0),
                );
                match mail {
                    None => format!(
                        "next none time=- sender=- subject=- num=- message=- queue={} last={} smtp={}",
                        queue_word(module.queue(id)),
                        yes(module.last_present(id)),
                        hex(Some(module.smtp_bits()))
                    ),
                    Some(mail) => format!(
                        "next mail time={} sender={} subject={} num={} message={} queue={} last={} smtp={}",
                        esc(&mail.time),
                        esc(&mail.sender),
                        esc(&mail.subject),
                        mail.num_left,
                        esc(&mail.message),
                        queue_word(module.queue(id)),
                        yes(module.last_present(id)),
                        hex(Some(module.smtp_bits()))
                    ),
                }
            }
            other => panic!("op {other}"),
        };
        parts.push(part);
    }
    format!("{} | {}", case["id"].as_str().unwrap(), parts.join(" | "))
}

#[test]
fn email_matches_dotnet_digest_and_literals() {
    let cases: Value =
        serde_json::from_str(&fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let digest: Value =
        serde_json::from_str(&fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    let literals: Value =
        serde_json::from_str(&fs::read_to_string(fixture("literals.json")).unwrap()).unwrap();
    let mut canonical = String::new();
    let mut lines = Vec::new();
    for case in cases.as_array().unwrap() {
        let line = run_case(case);
        canonical.push_str(&line);
        canonical.push('\n');
        lines.push((case["id"].as_str().unwrap().to_owned(), line));
    }
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    let got = hex_encode(&hasher.finalize());
    if std::env::var_os("FERROAN_EMAIL_CANONICAL").is_some() {
        eprintln!("{canonical}");
    }
    assert_eq!(got, digest["digest"].as_str().unwrap(), "digest");
    assert_eq!(digest["runtime"].as_str(), Some("10.0.14"));
    assert_eq!(digest["culture"].as_str(), Some("en-US"));
    assert_eq!(digest["cases"].as_u64(), Some(lines.len() as u64));
    for row in literals["cases"].as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let line = lines
            .iter()
            .find(|(case_id, _)| case_id == id)
            .unwrap_or_else(|| panic!("literal {id}"));
        assert_eq!(line.1, row["line"].as_str().unwrap(), "{id}");
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

#[test]
fn refuses_outside_sizes() {
    let owner = uuid_str("11111111-1111-1111-1111-111111111111");
    let object = uuid_str("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
    let dest = uuid_str("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
    let mut module = EmailModule::new(sample_config(1)).unwrap();
    let local = BTreeSet::from([dest]);
    let long_address = "x".repeat(321);
    let big = "m".repeat(4097);
    let inter = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb@lsl.opensim.local";
    let base = SendRequest {
        object_id: object,
        owner_id: owner,
        address: &long_address,
        subject: "s",
        body: "b",
        name: "Box",
        position: "(1, 2, 3)",
        region: "Here (256, 256)",
        present: true,
        now: 1000.0,
        unix_time: 1_700_000_000,
        local: &local,
    };
    assert_eq!(module.send(base), Err(Bound::Address));
    assert_eq!(
        module.send(SendRequest {
            address: "a@b.co",
            subject: &big,
            ..base
        }),
        Err(Bound::Message)
    );
    module.add_mailbox(dest).unwrap();
    let queued = SendRequest {
        address: inter,
        subject: "s",
        ..base
    };
    assert_eq!(module.send(queued), Ok("queued"));
    assert_eq!(module.send(queued), Err(Bound::Queue));

    let mut capped = EmailModule::new(sample_config(50)).unwrap();
    let empty = BTreeSet::new();
    let probe = SendRequest {
        local: &empty,
        ..base
    };
    for index in 0..ferroan_region::email::THROTTLE_KEY_CAP {
        let err = capped.send(SendRequest {
            owner_id: Uuid::from_u128(index as u128 + 1),
            address: "a@b.co",
            ..probe
        });
        assert_eq!(err, Ok("smtp"), "{index}");
    }
    let overflow = capped.send(SendRequest {
        owner_id: Uuid::from_u128(ferroan_region::email::THROTTLE_KEY_CAP as u128 + 1),
        address: "a@b.co",
        ..probe
    });
    assert_eq!(overflow, Err(Bound::ThrottleKeys));
    let expired = capped.send(SendRequest {
        owner_id: Uuid::from_u128(ferroan_region::email::THROTTLE_KEY_CAP as u128 + 1),
        address: "a@b.co",
        now: 1000.0 + 3600.0 + 1.0,
        ..probe
    });
    assert_eq!(expired, Ok("smtp"));

    let braced = "{bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb}@lsl.opensim.local";
    assert_eq!(
        module.send(SendRequest {
            address: braced,
            ..queued
        }),
        Ok("nouuid")
    );

    let mut prims = EmailModule::new(EmailConfig {
        owner_per_hour: 100_000,
        ..sample_config(50)
    })
    .unwrap();
    for index in 0..ferroan_region::email::THROTTLE_KEY_CAP {
        let address = format!("k{index}@lsl.opensim.local");
        let err = prims.send(SendRequest {
            address: &address,
            now: 1000.0,
            local: &empty,
            ..base
        });
        assert_eq!(err, Ok("nouuid"), "{index}");
    }
    let extra = format!(
        "k{}@lsl.opensim.local",
        ferroan_region::email::THROTTLE_KEY_CAP
    );
    assert_eq!(
        prims.send(SendRequest {
            address: &extra,
            now: 1000.0,
            local: &empty,
            ..base
        }),
        Err(Bound::ThrottleKeys)
    );
    assert_eq!(
        prims.send(SendRequest {
            address: &extra,
            now: 1000.0 + 3600.0 + 1.0,
            local: &empty,
            ..base
        }),
        Ok("nouuid")
    );
}

fn sample_config(max_queue: i32) -> EmailConfig {
    EmailConfig {
        max_queue,
        ..module_config()
    }
}

fn module_config() -> EmailConfig {
    EmailConfig {
        enabled: true,
        host_name: "example.test".to_owned(),
        inter_object_host: "lsl.opensim.local".to_owned(),
        external_objects: true,
        smtp: true,
        owner_per_hour: 500,
        prim_per_hour: 50,
        smtp_per_day: 100_000,
        smtp_addr_per_hour: 100_000,
        smtp_addr_rate_per_hour: 100_000,
        max_email_size: 4096,
        max_queue: 50,
        queue_timeout: 1800.0,
        smtp_from: None,
        start: 1000.0,
    }
}

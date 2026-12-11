// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `child-teleport`: the already-open-child teleport, both ways.
//!
//! The facts come from the captures, not from the bot. The neighbour's
//! child admission (`CreateAgent` with `child` true) names a caps path
//! before the teleport. Pin9 `EntityTransferModule.cs` 1045–1061 (unchanged
//! at Pin10 `7dbaf74dd6`) takes that child seed for an in-range destination
//! and gives a fresh path only when none exists. The `QUERYACCESS` reply
//! names the negotiated versions; 0.2 and above is `TransferAgent_V2`
//! (1064–1068). Each hop's `CreateAgent` also pins the `children_seeds`
//! dictionary it packed — handle and labelled seed in wire order — so a
//! stale, extra or reordered entry fails the run. The same facts are read
//! for the return hop, whose source is the C# neighbour in both runs. A
//! Ferroan home run must give the facts of the committed C# trace in
//! `fixtures/child-teleport/`.

use std::fs;
use std::path::Path;

use ferroan_bot::scenario::child_teleport::ChildTeleport;
use ferroan_capture::Kind;
use ferroan_protocol::msgs::{
    AgentMovementComplete, CompleteAgentMovement, DisableSimulator, KillObject, LogoutReply,
    TeleportStart, UseCircuitCode,
};
use ferroan_protocol::{Msg, parse_packet};
use serde_json::{Value, json};
use uuid::Uuid;

use super::login_capture::{Message, records};

const OBSERVER: &str = crate::live::ESTATE_OWNER;

/// One region's side of the run.
struct Side {
    label: &'static str,
    region_id: &'static str,
    udp: &'static str,
    http: &'static str,
}

const HOME: Side = Side {
    label: "home",
    region_id: crate::live::REGION_UUID,
    udp: "capture-udp.cap",
    http: "proxy-home.cap",
};

const NEIGHBOUR: Side = Side {
    label: "neighbour",
    region_id: super::NEIGHBOUR_UUID,
    udp: "capture-udp-neighbour.cap",
    http: "proxy-neighbour.cap",
};

/// The caps path a seed URL names: `/CAPS/<uuid>0000/`.
fn seed_id(url: &str) -> Result<Uuid, String> {
    let path = reqwest::Url::parse(url)
        .map_err(|_| "seed capability is not a URL")?
        .path()
        .to_owned();
    let rest = path
        .strip_prefix("/CAPS/")
        .ok_or("seed capability is not under /CAPS/")?
        .trim_end_matches('/');
    let id = rest
        .strip_suffix("0000")
        .ok_or("seed capability does not end in 0000")?;
    Uuid::parse_str(id).map_err(|_| "seed capability path is not a UUID".to_string())
}

/// One `CreateAgent` for the observer on a side, in capture order.
#[derive(Clone)]
struct Create {
    ms: u64,
    child: bool,
    teleport_flags: String,
    caps_path: Uuid,
    source: String,
    /// The `children_seeds` the create packed, in wire order. `None` is a
    /// missing key: the pin nulls the dictionary on an admission POST and
    /// sends none on a login.
    seeds: Option<Vec<(u64, Uuid)>>,
}

/// The packed `children_seeds`: each entry's wire handle and seed. A handle
/// that is not a decimal number or a seed that is not a UUID fails the run —
/// the fixture must not paper over a malformed dictionary.
fn parse_seeds(body: &Value) -> Result<Option<Vec<(u64, Uuid)>>, String> {
    let Some(Value::Array(items)) = body.get("children_seeds") else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for item in items {
        let handle = item
            .get("handle")
            .and_then(Value::as_str)
            .ok_or("a children_seeds entry has no handle")?
            .parse::<u64>()
            .map_err(|_| "a children_seeds handle is not a number")?;
        let seed = Uuid::parse_str(
            item.get("seed")
                .and_then(Value::as_str)
                .ok_or("a children_seeds entry has no seed")?,
        )
        .map_err(|_| "a children_seeds seed is not a UUID")?;
        out.push((handle, seed));
    }
    Ok(Some(out))
}

/// One `QUERYACCESS` reply: the versions it negotiated.
struct Query {
    reply_version: String,
    inbound: String,
    outbound: String,
    success: bool,
}

struct HttpSide {
    /// `my_version` of each `QUERYACCESS` for the observer.
    asked: Vec<String>,
    creates: Vec<Create>,
    queries: Vec<Query>,
    updates: Vec<u64>,
    deletes: Vec<u64>,
}

fn version_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Requests and replies are read apart: the event-queue long polls overlap
/// the transfers, and the capture has no connection ids. A `QUERYACCESS`
/// reply is the JSON object that carries `negotiated_outbound_version`.
fn http_side(run: &Path, side: &Side, start: u64) -> Result<HttpSide, String> {
    let prefix = format!("/agent/{OBSERVER}/");
    let proxy = records(&run.join(side.http))?;
    let mut out = HttpSide {
        asked: Vec::new(),
        creates: Vec::new(),
        queries: Vec::new(),
        updates: Vec::new(),
        deletes: Vec::new(),
    };
    for record in &proxy {
        let ms = record
            .time_ms
            .checked_sub(start)
            .ok_or("proxy clock before capture")?;
        let message = Message::parse(&record.bytes)?;
        if record.kind == Kind::HttpResponse {
            let Ok(text) = message.text() else { continue };
            let Ok(answer) = serde_json::from_str::<Value>(text.trim()) else {
                continue;
            };
            if answer.get("negotiated_outbound_version").is_some() {
                out.queries.push(Query {
                    reply_version: version_text(&answer["version"]),
                    inbound: version_text(&answer["negotiated_inbound_version"]),
                    outbound: version_text(&answer["negotiated_outbound_version"]),
                    success: answer["success"] == true,
                });
            }
            continue;
        }
        if record.kind != Kind::HttpRequest {
            continue;
        }
        let Some(suffix) = message.path.strip_prefix(&prefix) else {
            continue;
        };
        match message.method.as_str() {
            "QUERYACCESS" => {
                let body: Value = serde_json::from_str(&message.text()?)
                    .map_err(|_| format!("{} QueryAccess body is not JSON", side.label))?;
                if !suffix.starts_with(side.region_id) {
                    return Err(format!("{} QueryAccess names another region", side.label));
                }
                out.asked.push(version_text(&body["my_version"]));
            }
            "POST" => {
                let body: Value = serde_json::from_str(&message.text()?)
                    .map_err(|_| format!("{} CreateAgent body is not JSON", side.label))?;
                if body["destination_uuid"] != side.region_id {
                    return Err(format!("{} CreateAgent names another region", side.label));
                }
                let caps_path = body["caps_path"]
                    .as_str()
                    .ok_or_else(|| format!("{} CreateAgent has no caps_path", side.label))
                    .and_then(|text| {
                        Uuid::parse_str(text)
                            .map_err(|_| format!("{} caps_path is not a UUID", side.label))
                    })?;
                out.creates.push(Create {
                    ms,
                    child: body["child"] == true,
                    teleport_flags: version_text(&body["teleport_flags"]),
                    caps_path,
                    source: version_text(&body["source_uuid"]),
                    seeds: parse_seeds(&body)?,
                });
            }
            "PUT" => {
                let body: Value = serde_json::from_str(&message.text()?)
                    .map_err(|_| format!("{} UpdateAgent body is not JSON", side.label))?;
                // Child `AgentPosition` updates follow the walk's timing.
                if body["message_type"] == "AgentData" {
                    out.updates.push(ms);
                }
            }
            "DELETE" => out.deletes.push(ms),
            _ => {}
        }
    }
    Ok(out)
}

/// Seeds the event queues on this side delivered, in order. Every
/// event-queue reply here is the observer's: the resident does not poll.
fn queue_seeds(run: &Path, side: &Side, start: u64) -> Result<Vec<Value>, String> {
    let proxy = records(&run.join(side.http))?;
    let mut out = Vec::new();
    for record in &proxy {
        if record.kind != Kind::HttpResponse {
            continue;
        }
        let reply = Message::parse(&record.bytes)?;
        if reply.status != Some(200) {
            continue;
        }
        let Ok(text) = reply.text() else { continue };
        if !text.contains("<llsd>") || !text.contains("<key>events</key>") {
            continue;
        }
        let Ok(batch) = ferroan_bot::caps::parse_event_queue(text.as_bytes()) else {
            continue;
        };
        let ms = record
            .time_ms
            .checked_sub(start)
            .ok_or("proxy clock before capture")?;
        for event in batch.events {
            let Some(hint) = ferroan_bot::caps::crossing_hint(&event.message, &event.body) else {
                continue;
            };
            let seed = match hint.seed.as_deref() {
                Some(seed) => Some(seed_id(seed)?),
                None => None,
            };
            out.push(json!({
                "ms": ms,
                "message": event.message,
                "handle": hint.handle,
                "seed": seed.map(|id| id.to_string()),
            }));
        }
    }
    Ok(out)
}

/// The observer's UDP on one side: messages that mark the circuit's life.
fn udp_side(run: &Path, side: &Side, start: u64) -> Result<Vec<Value>, String> {
    let observer = OBSERVER.parse::<Uuid>().map_err(|e| e.to_string())?;
    let udp = records(&run.join(side.udp))?;
    let mut circuit: Option<u32> = None;
    let mut session: Option<Uuid> = None;
    let mut out = Vec::new();
    for record in &udp {
        let packet = parse_packet(&record.bytes).map_err(|e| e.to_string())?;
        if packet.resent() {
            continue;
        }
        let ms = record
            .time_ms
            .checked_sub(start)
            .ok_or("UDP clock before capture")?;
        let name = match (record.kind, packet.id) {
            (Kind::UdpIn, UseCircuitCode::ID) => {
                let code = packet
                    .decode::<UseCircuitCode>()
                    .map_err(|e| e.to_string())?
                    .circuit_code;
                if code.id != observer {
                    continue;
                }
                circuit.get_or_insert(code.code);
                session.get_or_insert(code.session_id);
                "UseCircuitCode"
            }
            (Kind::UdpIn, CompleteAgentMovement::ID) => {
                let data = packet
                    .decode::<CompleteAgentMovement>()
                    .map_err(|e| e.to_string())?
                    .agent_data;
                if data.agent_id != observer {
                    continue;
                }
                "CompleteAgentMovement"
            }
            (Kind::UdpOut, AgentMovementComplete::ID) => {
                let data = packet
                    .decode::<AgentMovementComplete>()
                    .map_err(|e| e.to_string())?
                    .agent_data;
                if data.agent_id != observer {
                    continue;
                }
                "AgentMovementComplete"
            }
            (Kind::UdpOut, TeleportStart::ID) => "TeleportStart",
            (Kind::UdpOut, DisableSimulator::ID) => "DisableSimulator",
            (Kind::UdpOut, LogoutReply::ID) => {
                let data = packet
                    .decode::<LogoutReply>()
                    .map_err(|e| e.to_string())?
                    .agent_data;
                if data.agent_id != observer {
                    continue;
                }
                "LogoutReply"
            }
            (Kind::UdpOut, KillObject::ID) => "KillObject",
            _ => continue,
        };
        out.push(json!({"ms": ms, "message": name}));
    }
    Ok(out)
}

fn start_ms(run: &Path) -> Result<u64, String> {
    let mut start = u64::MAX;
    for name in [HOME.udp, NEIGHBOUR.udp, HOME.http, NEIGHBOUR.http] {
        for record in records(&run.join(name))? {
            start = start.min(record.time_ms);
        }
    }
    (start != u64::MAX)
        .then_some(start)
        .ok_or_else(|| "empty UDP capture".to_string())
}

/// The run's facts, with every id, port and time removed. Each channel
/// keeps its capture order: a side's control-plane requests for the
/// observer, its event-queue seeds, and its viewer UDP.
fn facts(run: &Path, seen: &ChildTeleport) -> Result<Value, String> {
    let start = start_ms(run)?;
    let child_seed = seed_id(&seen.observation.seed)?;
    let login_seed = seed_id(&seen.login_seed)?;
    let label = |id: Uuid| -> &'static str {
        if id == child_seed {
            "child seed"
        } else if id == login_seed {
            "login seed"
        } else {
            "fresh"
        }
    };
    let region = |id: &str| -> &'static str {
        if id == HOME.region_id {
            "home"
        } else if id == NEIGHBOUR.region_id {
            "neighbour"
        } else {
            "other"
        }
    };
    let mut sides = serde_json::Map::new();
    let mut versions = serde_json::Map::new();
    for side in [&HOME, &NEIGHBOUR] {
        let http = http_side(run, side, start)?;
        let mut requests: Vec<(u64, String)> = Vec::new();
        for create in &http.creates {
            let mut text = format!(
                "CreateAgent child {} flags {} caps {} source {}",
                create.child,
                create.teleport_flags,
                label(create.caps_path),
                region(&create.source)
            );
            // The packed dictionary pins what the destination stores: a
            // stale, extra or reordered entry would not match.
            if let Some(seeds) = &create.seeds {
                let entries: Vec<String> = seeds
                    .iter()
                    .map(|(handle, seed)| format!("{handle}={}", label(*seed)))
                    .collect();
                text.push_str(&format!(" seeds [{}]", entries.join(", ")));
            }
            requests.push((create.ms, text));
        }
        for ms in &http.updates {
            requests.push((*ms, "UpdateAgent AgentData".to_owned()));
        }
        for ms in &http.deletes {
            requests.push((*ms, "CloseAgent".to_owned()));
        }
        // `asked` has no times of its own; it is in capture order with the
        // rest. Read the proxy again for the request times.
        let mut asked = http.asked.iter();
        for record in records(&run.join(side.http))? {
            if record.kind != Kind::HttpRequest {
                continue;
            }
            let message = Message::parse(&record.bytes)?;
            if message.method == "QUERYACCESS"
                && message.path.starts_with(&format!("/agent/{OBSERVER}/"))
            {
                let version = asked.next().ok_or("QueryAccess count changed")?;
                let ms = record
                    .time_ms
                    .checked_sub(start)
                    .ok_or("proxy clock before capture")?;
                requests.push((ms, format!("QueryAccess my_version {version}")));
            }
        }
        requests.sort_by_key(|(ms, _)| *ms);
        let mut replies: Vec<Value> = http
            .queries
            .iter()
            .map(|query| {
                json!({
                    "version": query.reply_version,
                    "negotiated_inbound_version": query.inbound,
                    "negotiated_outbound_version": query.outbound,
                    "success": query.success,
                })
            })
            .collect();
        replies.sort_by_key(|reply| reply.to_string());
        replies.dedup();
        versions.insert(side.label.to_owned(), Value::Array(replies));
        let events: Vec<String> = queue_seeds(run, side, start)?
            .iter()
            .map(|event| {
                let seed = match event["seed"].as_str().map(Uuid::parse_str) {
                    Some(Ok(id)) => label(id),
                    Some(Err(_)) => "invalid",
                    None => "none",
                };
                format!(
                    "{} seed {seed}",
                    event["message"].as_str().unwrap_or_default()
                )
            })
            .collect();
        let udp: Vec<String> = udp_side(run, side, start)?
            .iter()
            .filter_map(|event| event["message"].as_str())
            // A kill depends on who is still in the region at logout.
            .filter(|name| *name != "KillObject")
            .map(str::to_owned)
            .collect();
        sides.insert(
            side.label.to_owned(),
            json!({
                "http": requests.into_iter().map(|(_, text)| text).collect::<Vec<_>>(),
                "events": events,
                "udp": udp,
            }),
        );
    }
    Ok(json!({
        "bot": {
            "child_reused": seen.child_reused,
            "home_reused": seen.home_reused,
            "away_seed": label(seed_id(&seen.away_seed)?),
            "back_seed": label(seed_id(&seen.back_seed)?),
        },
        "versions": versions,
        "home": sides.remove("home"),
        "neighbour": sides.remove("neighbour"),
    }))
}

/// `TransferAgent_V2` when the negotiated outbound version is 0.2 or more
/// (`EntityTransferModule.cs` 1064–1068).
fn transfer_path(trace: &Value, side: &str) -> Result<String, String> {
    let replies = trace["versions"][side]
        .as_array()
        .ok_or("the trace has no negotiated versions")?;
    let [reply] = replies.as_slice() else {
        return Err(format!(
            "{side} negotiated {} different versions",
            replies.len()
        ));
    };
    let outbound: f32 = reply["negotiated_outbound_version"]
        .as_str()
        .ok_or("no negotiated outbound version")?
        .parse()
        .map_err(|_| "the negotiated outbound version is not a number")?;
    let path = if outbound >= 0.2 {
        "TransferAgent_V2"
    } else {
        "TransferAgent_V1"
    };
    Ok(format!("{path} (outbound {outbound})"))
}

pub(super) fn finish(run: &Path, seen: &ChildTeleport, ferroan: bool) -> Result<String, String> {
    let output = run.join("child-teleport-fixture");
    fs::create_dir_all(&output).map_err(|e| e.to_string())?;
    let trace = facts(run, seen)?;
    fs::write(
        output.join("trace.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&trace).map_err(|e| e.to_string())?
        ),
    )
    .map_err(|e| e.to_string())?;
    let out = transfer_path(&trace, "neighbour")?;
    let back = transfer_path(&trace, "home")?;
    if ferroan {
        let reference: Value =
            serde_json::from_str(include_str!("../../fixtures/child-teleport/trace.json"))
                .map_err(|e| e.to_string())?;
        compare(&trace, &reference)?;
    }
    Ok(format!(
        "child-teleport: out {out} over the open child with its seed, back {back} with the login seed{}\nchild-teleport fixture: {}",
        if ferroan {
            "; every channel matches the C# trace"
        } else {
            ""
        },
        output.display()
    ))
}

/// Field by field, so a failure names the channel and the first difference.
fn compare(live: &Value, reference: &Value) -> Result<(), String> {
    for key in ["bot", "versions"] {
        if live[key] != reference[key] {
            return Err(format!(
                "child-teleport {key}: Ferroan {} C# {}",
                live[key], reference[key]
            ));
        }
    }
    for side in ["home", "neighbour"] {
        for channel in ["http", "events", "udp"] {
            let ours = live[side][channel].as_array().cloned().unwrap_or_default();
            let theirs = reference[side][channel]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if ours != theirs {
                let at = ours
                    .iter()
                    .zip(&theirs)
                    .position(|(left, right)| left != right)
                    .unwrap_or(ours.len().min(theirs.len()));
                return Err(format!(
                    "child-teleport {side} {channel} differs at {at}: Ferroan {:?} C# {:?}",
                    ours.get(at),
                    theirs.get(at)
                ));
            }
        }
    }
    Ok(())
}

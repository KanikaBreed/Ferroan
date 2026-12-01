// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Seated linkset crossing on two Pin9 regions. The published fixture keeps
//! the object POST, the rider's access check and agent transfer, the
//! event-queue `CrossedRegion`, and the filtered viewer datagrams.

use super::{MAX_BODY, MAX_CAPTURE, Message, bounded, paired};
use crate::grid::{HOME_NAME, HOME_X, HOME_Y, NEIGHBOUR_NAME, NEIGHBOUR_X};
use crate::live::{CHAT_USER, ESTATE_OWNER, REGION_UUID};
use ferroan_capture::{Kind, Record, read_capture, write_capture};
use ferroan_protocol::msgs::{
    AgentMovementComplete, AgentRequestSit, AgentSit, AvatarSitResponse, ImprovedTerseObjectUpdate,
    KillObject, MultipleObjectUpdate, ObjectUpdate, UseCircuitCode,
};
use ferroan_protocol::{Msg, parse_packet};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};
use uuid::Uuid;

const ROOT: Uuid = Uuid::from_u128(0x65000000_0000_4000_8000_000000000001);
const CHILD: Uuid = Uuid::from_u128(ROOT.as_u128() + 1);
const RIDER: Uuid = Uuid::from_u128(100);
const OBSERVER: Uuid = Uuid::from_u128(101);
const NIL: &str = "00000000-0000-0000-0000-000000000000";

fn read(path: &Path) -> Result<Vec<Record>, String> {
    read_capture(&bounded(path, MAX_CAPTURE)?).map_err(|e| e.to_string())
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}

struct Secrets {
    sessions: BTreeSet<String>,
    circuits: BTreeSet<String>,
}

fn session_secrets(records: &[Record], into: &mut Secrets) -> Result<(), String> {
    for record in records.iter().filter(|r| r.kind == Kind::UdpIn) {
        let packet = parse_packet(&record.bytes).map_err(|e| e.to_string())?;
        if packet.id != UseCircuitCode::ID {
            continue;
        }
        let circuit = packet
            .decode::<UseCircuitCode>()
            .map_err(|e| e.to_string())?
            .circuit_code;
        if !circuit.session_id.is_nil() {
            into.sessions.insert(circuit.session_id.to_string());
        }
        if circuit.code != 0 {
            into.circuits.insert(circuit.code.to_string());
        }
    }
    Ok(())
}

fn scrub_text(text: &mut String, secrets: &Secrets) {
    if text.contains(ESTATE_OWNER) {
        *text = text.replace(ESTATE_OWNER, &RIDER.to_string());
    }
    if text.contains(CHAT_USER) {
        *text = text.replace(CHAT_USER, &OBSERVER.to_string());
    }
    for session in &secrets.sessions {
        if text.contains(session) {
            *text = text.replace(session, NIL);
        }
    }
    for code in &secrets.circuits {
        if text == code {
            *text = "0".to_string();
        }
    }
    if text.contains("://") {
        *text = "redacted".to_string();
    }
}

fn digest_blob(value: &Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BODY {
        return Err("redacted agent field exceeds the body limit".into());
    }
    Ok(json!({
        "sha256": format!("{:x}", Sha256::digest(&bytes)),
        "bytes": bytes.len(),
    }))
}

fn redact(value: &mut Value, secrets: &Secrets) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                let Some(item) = map.get_mut(&key) else {
                    continue;
                };
                match key.as_str() {
                    "session_id" | "session_uuid" | "secure_session_id" | "service_session_id" => {
                        *item = json!(NIL);
                    }
                    "circuit_code" => *item = json!("0"),
                    "callback_uri" | "cb_uri" | "caps_path" | "agent_home_uri" | "seed" => {
                        *item = json!("redacted");
                    }
                    "client_ip" => *item = json!("192.0.2.2"),
                    "packed_appearance" | "attach_objects" | "children_seeds" | "throttles"
                    | "god_data" | "cfonline" => {
                        redact(item, secrets)?;
                        *item = digest_blob(item)?;
                    }
                    _ => redact(item, secrets)?,
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact(item, secrets)?;
            }
        }
        Value::String(text) => scrub_text(text, secrets),
        _ => {}
    }
    Ok(())
}

fn json_text(message: &Message) -> Result<Value, String> {
    serde_json::from_str(&message.text()?).map_err(|_| "control-plane body is not JSON".to_string())
}

fn success_of(body: &str) -> bool {
    if body.trim().eq_ignore_ascii_case("true") {
        return true;
    }
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    value["success"] == true || value["_Result"]["success"] == true || value["Success"] == true
}

fn object_post(records: &[Record], dest: &str) -> Result<(String, String), String> {
    let object_path = format!("/object/{ROOT}/");
    let mut exchange = None;
    for (index, record) in records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.kind == Kind::HttpRequest)
    {
        let request = Message::parse(&record.bytes)?;
        let path = request.path.split('?').next().unwrap_or_default();
        if !path.starts_with("/object/") {
            continue;
        }
        if exchange.is_some()
            || request.method != "POST"
            || path != object_path
            || path != request.path
        {
            return Err("expected one unadorned object POST per destination".into());
        }
        let response = paired(records, index)?;
        let mut body = request.text()?;
        body = body.replace(ESTATE_OWNER, &RIDER.to_string());
        let fields: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        if fields["destination_name"] != dest
            || response.status != Some(200)
            || response.text()? != "True"
        {
            return Err("wrong destination or unsuccessful object POST".into());
        }
        let saved = format!(
            "POST {path} HTTP/1.1\r\nContent-Type: {}\r\n\r\n{body}",
            request.content_type
        );
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\n\r\n{}",
            response.content_type,
            response.text()?
        );
        exchange = Some((saved, reply));
    }
    exchange.ok_or_else(|| format!("{dest} received no object POST"))
}

fn access_check(records: &[Record], region: &str, before: usize) -> Result<Value, String> {
    let rider_path = format!("/agent/{ESTATE_OWNER}/{region}/");
    let mut chosen = None;
    let mut earlier = 0u32;
    for (index, record) in records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.kind == Kind::HttpRequest)
    {
        let request = Message::parse(&record.bytes)?;
        if request.method != "QUERYACCESS" {
            continue;
        }
        let path = request.path.split('?').next().unwrap_or_default();
        if path != rider_path {
            continue;
        }
        let fields = json_text(&request)?;
        // Login QueryAccess sets viaTeleport true. A border cross passes false,
        // and Pin9's JSON writer omits that false, so the key is absent.
        let teleport = match fields.get("viaTeleport") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("rider access query was marked as a teleport".into()),
        };
        if teleport {
            continue;
        }
        if index > before {
            continue;
        }
        earlier += 1;
        if earlier > 2 {
            return Err("more than two seated access queries before the object POST".into());
        }
        let response = paired(records, index)?;
        let reply = response.text()?;
        if response.status != Some(200) || !success_of(&reply) {
            return Err("seated access query was not successful".into());
        }
        let mut saved = fields;
        redact(&mut saved, &Secrets::default_empty())?;
        chosen = Some(json!({
            "method": "QUERYACCESS",
            "path": format!("/agent/{RIDER}/{region}/"),
            "viaTeleport": saved["viaTeleport"],
            "position": saved["position"],
            "status": 200,
            "success": true,
        }));
    }
    chosen.ok_or_else(|| "missing the rider's seated access query".to_string())
}

impl Secrets {
    fn default_empty() -> Self {
        Self {
            sessions: BTreeSet::new(),
            circuits: BTreeSet::new(),
        }
    }
}

fn agent_transfer(
    records: &[Record],
    dest_name: &str,
    dest_region: &str,
    dest_x: u32,
    secrets: &Secrets,
) -> Result<Value, String> {
    let path = format!("/agent/{ESTATE_OWNER}/");
    let mut chosen = None;
    for (index, record) in records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.kind == Kind::HttpRequest)
    {
        let request = Message::parse(&record.bytes)?;
        if request.method != "PUT" || request.path != path {
            continue;
        }
        let mut fields = json_text(&request)?;
        if fields["message_type"] != "AgentData" {
            continue;
        }
        if chosen.is_some() {
            return Err("expected one AgentData transfer per destination".into());
        }
        let response = paired(records, index)?;
        let reply = response.text()?;
        if response.status != Some(200) || !success_of(&reply) {
            return Err("AgentData transfer was not successful".into());
        }
        redact(&mut fields, secrets)?;
        let flags = fields["crossingflags"]
            .as_i64()
            .ok_or("AgentData transfer has no crossingflags")?;
        if flags & 1 == 0 {
            return Err("AgentData transfer is not marked as a crossing".into());
        }
        let parent = fields["parent_part"]
            .as_str()
            .ok_or("AgentData transfer has no parent_part")?
            .to_string();
        let root = ROOT.to_string();
        if parent != root && parent != NIL {
            return Err(format!("AgentData parent_part is {parent}"));
        }
        let meters_x = dest_x.to_string();
        let meters_y = (HOME_Y * 256).to_string();
        let appearance = fields
            .get("packed_appearance")
            .cloned()
            .unwrap_or(Value::Null);
        chosen = Some(json!({
            "method": "PUT",
            "path": format!("/agent/{RIDER}/"),
            "status": 200,
            "reply": "true",
            "message_type": "AgentData",
            "destination_name": fields["destination_name"],
            "destination_uuid": fields["destination_uuid"],
            "destination_x": fields["destination_x"],
            "destination_y": fields["destination_y"],
            "position": fields["position"],
            "parent_part": parent,
            "sit_offset": fields["sit_offset"],
            "crossingflags": flags,
            "appearance": appearance,
        }));
        if chosen.as_ref().is_some_and(|saved| {
            saved["destination_name"] != dest_name
                || saved["destination_uuid"] != dest_region
                || saved["destination_x"] != meters_x
                || saved["destination_y"] != meters_y
        }) {
            return Err("AgentData transfer destination differs".into());
        }
    }
    chosen.ok_or_else(|| "missing the rider AgentData transfer".to_string())
}

fn login_query(records: &[Record], viewer: &str, region: &str) -> Result<(), String> {
    let path = format!("/agent/{viewer}/{region}/");
    let mut seen = 0u32;
    for record in records.iter().filter(|r| r.kind == Kind::HttpRequest) {
        let request = Message::parse(&record.bytes)?;
        if request.method != "QUERYACCESS" {
            continue;
        }
        let got = request.path.split('?').next().unwrap_or_default();
        if got != path {
            continue;
        }
        let fields = json_text(&request)?;
        if fields["viaTeleport"] != true {
            continue;
        }
        seen += 1;
    }
    if seen == 1 {
        Ok(())
    } else {
        Err(format!(
            "expected one login access query for {viewer}, saw {seen}"
        ))
    }
}

fn object_index(records: &[Record]) -> Result<usize, String> {
    let object_path = format!("/object/{ROOT}/");
    let mut found = None;
    for (index, record) in records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.kind == Kind::HttpRequest)
    {
        let request = Message::parse(&record.bytes)?;
        if request.method == "POST" && request.path == object_path {
            if found.is_some() {
                return Err("expected one object POST per destination".into());
            }
            found = Some(index);
        }
    }
    found.ok_or_else(|| "destination proxy has no object POST".to_string())
}

fn crossed_region(records: &[Record], handle: u64) -> Result<Value, String> {
    let mut found = None;
    for record in records.iter().filter(|r| r.kind == Kind::HttpResponse) {
        let message = Message::parse(&record.bytes)?;
        let Ok(body) = message.text() else {
            continue;
        };
        if !body.contains("CrossedRegion") {
            continue;
        }
        let Ok(batch) = ferroan_bot::caps::parse_event_queue(body.as_bytes()) else {
            continue;
        };
        for event in batch.events {
            if event.message != "CrossedRegion" {
                continue;
            }
            let Some(hint) = ferroan_bot::caps::crossing_hint(&event.message, &event.body) else {
                continue;
            };
            if hint.handle != Some(handle) {
                continue;
            }
            if found.is_some() {
                return Err("more than one CrossedRegion for the destination".into());
            }
            let agent = event.body.get("AgentData").at(0).get("AgentID").as_uuid();
            if agent.to_string() != ESTATE_OWNER {
                return Err("CrossedRegion names a different agent".into());
            }
            let position = event.body.get("Info").at(0).get("Position");
            let position = if position.as_str().is_empty() {
                let vector = position.as_vec3();
                format!("<{}, {}, {}>", vector[0], vector[1], vector[2])
            } else {
                position.as_str().to_string()
            };
            found = Some(json!({
                "message": "CrossedRegion",
                "region_handle": handle.to_string(),
                "position": position,
                "agent_id": RIDER.to_string(),
            }));
        }
    }
    found.ok_or_else(|| format!("missing CrossedRegion for handle {handle}"))
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    write(path, text.as_bytes())
}

struct View {
    agent: Uuid,
    alias: Uuid,
    /// Keep a group-position edit whose x is outside the source region.
    edit_x: Option<f32>,
    require_sit: bool,
}

fn outside_edit(data: &[u8], edit_x: f32) -> bool {
    if data.len() != 12 {
        return false;
    }
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&data[0..4]);
    (f32::from_le_bytes(bytes) - edit_x).abs() < 0.05
}

fn viewer(records: Vec<Record>, view: &View) -> Result<Vec<Record>, String> {
    let mut selected = Vec::new();
    let mut locals = BTreeSet::new();
    let mut session = None;
    let mut pinned = false;
    let version = format!("+{} ", &ferroan_http::REFERENCE_TRANQUILLITY_REVISION[..10]);
    let original_owner: Uuid = ESTATE_OWNER.parse().map_err(|_| "bad harness owner")?;
    for record in records {
        let packet = parse_packet(&record.bytes).map_err(|e| e.to_string())?;
        let bytes = match (record.kind, packet.id) {
            (Kind::UdpIn, UseCircuitCode::ID) => {
                let circuit = packet
                    .decode::<UseCircuitCode>()
                    .map_err(|e| e.to_string())?
                    .circuit_code;
                // The neighbour file holds the observer and the rider's child
                // at the same time. Keep each viewer's own circuit.
                if circuit.id != view.agent {
                    continue;
                }
                if circuit.session_id.is_nil() || session.is_some_and(|id| id != circuit.session_id)
                {
                    return Err("the capture has another viewer circuit".into());
                }
                session = Some(circuit.session_id);
                continue;
            }
            (Kind::UdpOut, AgentMovementComplete::ID) => {
                let arrival = packet
                    .decode::<AgentMovementComplete>()
                    .map_err(|e| e.to_string())?;
                if arrival.agent_data.agent_id != view.agent {
                    continue;
                }
                let channel = std::str::from_utf8(&arrival.sim_data.channel_version)
                    .map_err(|_| "invalid arrival channel")?;
                if Some(arrival.agent_data.session_id) != session
                    || !channel.starts_with("OpenSim-NGC Tranquillity ")
                    || !channel.contains(&version)
                {
                    return Err(
                        "arrival does not identify this viewer and the pinned C# build".into(),
                    );
                }
                pinned = true;
                continue;
            }
            (Kind::UdpOut, ObjectUpdate::ID) => {
                let mut update =
                    super::object_cross::decode_original::<ObjectUpdate>(&packet, &record.bytes)?;
                update.object_data.retain(|block| {
                    // The observer's own avatar is not part of the crossing.
                    // The rider's avatar is, because the sit parents it.
                    matches!(block.full_id, ROOT | CHILD)
                        || (view.alias == RIDER && block.full_id == view.agent)
                });
                if update.object_data.is_empty() {
                    continue;
                }
                for block in &mut update.object_data {
                    locals.insert(block.id);
                    if block.full_id == view.agent {
                        block.full_id = view.alias;
                    }
                    if block.owner_id == original_owner {
                        block.owner_id = RIDER;
                    } else if !block.owner_id.is_nil() && block.owner_id != view.agent {
                        return Err("unexpected owner in viewer capture".into());
                    }
                }
                super::object_cross::project(&packet, &update)
            }
            (Kind::UdpIn, MultipleObjectUpdate::ID) => {
                let Some(edit_x) = view.edit_x else {
                    continue;
                };
                let mut edit = super::object_cross::decode_original::<MultipleObjectUpdate>(
                    &packet,
                    &record.bytes,
                )?;
                if !pinned
                    || Some(edit.agent_data.session_id) != session
                    || edit.agent_data.agent_id != view.agent
                    || edit.object_data.len() != 1
                    || !locals.contains(&edit.object_data[0].object_local_id)
                    || edit.object_data[0].type_ != 9
                    || !outside_edit(&edit.object_data[0].data, edit_x)
                {
                    continue;
                }
                edit.agent_data.agent_id = view.alias;
                edit.agent_data.session_id = Uuid::nil();
                super::object_cross::project(&packet, &edit)
            }
            (Kind::UdpIn, AgentRequestSit::ID) | (Kind::UdpIn, AgentSit::ID) => {
                if !view.require_sit {
                    continue;
                }
                if packet.id == AgentRequestSit::ID {
                    let mut sit = super::object_cross::decode_original::<AgentRequestSit>(
                        &packet,
                        &record.bytes,
                    )?;
                    if sit.agent_data.agent_id != view.agent {
                        continue;
                    }
                    if Some(sit.agent_data.session_id) != session
                        || sit.target_object.target_id != ROOT
                    {
                        return Err("sit request is not the rider on the crossing root".into());
                    }
                    sit.agent_data.agent_id = view.alias;
                    sit.agent_data.session_id = Uuid::nil();
                    super::object_cross::project(&packet, &sit)
                } else {
                    let mut sit =
                        super::object_cross::decode_original::<AgentSit>(&packet, &record.bytes)?;
                    if sit.agent_data.agent_id != view.agent {
                        continue;
                    }
                    if Some(sit.agent_data.session_id) != session {
                        return Err("AgentSit is not the rider".into());
                    }
                    sit.agent_data.agent_id = view.alias;
                    sit.agent_data.session_id = Uuid::nil();
                    super::object_cross::project(&packet, &sit)
                }
            }
            (Kind::UdpOut, AvatarSitResponse::ID) => {
                let response = super::object_cross::decode_original::<AvatarSitResponse>(
                    &packet,
                    &record.bytes,
                )?;
                if response.sit_object.id != ROOT {
                    continue;
                }
                super::object_cross::project(&packet, &response)
            }
            (Kind::UdpOut, ImprovedTerseObjectUpdate::ID) => {
                let mut terse = super::object_cross::decode_original::<ImprovedTerseObjectUpdate>(
                    &packet,
                    &record.bytes,
                )?;
                let mut parts = Vec::new();
                for part in terse.object_data {
                    let id = ferroan_protocol::Reader::new(&part.data)
                        .u32()
                        .map_err(|e| e.to_string())?;
                    if locals.contains(&id) {
                        parts.push(part);
                    }
                }
                if parts.is_empty() {
                    continue;
                }
                terse.object_data = parts;
                super::object_cross::project(&packet, &terse)
            }
            (Kind::UdpOut, KillObject::ID) => {
                let mut kills =
                    super::object_cross::decode_original::<KillObject>(&packet, &record.bytes)?;
                kills.object_data.retain(|block| locals.contains(&block.id));
                if kills.object_data.is_empty() {
                    continue;
                }
                super::object_cross::project(&packet, &kills)
            }
            _ => continue,
        };
        selected.push(Record { bytes, ..record });
    }
    if session.is_none() || !pinned {
        return Err("viewer capture is missing its circuit or pinned arrival".into());
    }
    Ok(selected)
}

pub(in crate::grid) fn extract(run: &Path) -> Result<String, String> {
    let dir = run.join("seated-cross");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let home_udp = read(&run.join("capture-udp.cap"))?;
    let neighbour_udp = read(&run.join("capture-udp-neighbour.cap"))?;
    let mut secrets = Secrets::default_empty();
    session_secrets(&home_udp, &mut secrets)?;
    session_secrets(&neighbour_udp, &mut secrets)?;
    let home_http = read(&run.join("proxy-home.cap"))?;
    let neighbour_http = read(&run.join("proxy-neighbour.cap"))?;
    login_query(&home_http, ESTATE_OWNER, REGION_UUID)?;
    login_query(&neighbour_http, CHAT_USER, crate::grid::NEIGHBOUR_UUID)?;

    for (direction, dest_name, dest_region, dest_x, handle, http, source_http) in [
        (
            "eastbound",
            NEIGHBOUR_NAME,
            crate::grid::NEIGHBOUR_UUID,
            NEIGHBOUR_X * 256,
            ferroan_bot::scenario::region_handle(NEIGHBOUR_X, HOME_Y),
            &neighbour_http,
            &home_http,
        ),
        (
            "westbound",
            HOME_NAME,
            REGION_UUID,
            HOME_X * 256,
            ferroan_bot::scenario::region_handle(HOME_X, HOME_Y),
            &home_http,
            &neighbour_http,
        ),
    ] {
        let post_at = object_index(http)?;
        let (request, response) = object_post(http, dest_name)?;
        let access = access_check(http, dest_region, post_at)?;
        let agent = agent_transfer(http, dest_name, dest_region, dest_x, &secrets)?;
        let crossed = crossed_region(source_http, handle)?;
        write(
            &dir.join(format!("{direction}.request.http")),
            request.as_bytes(),
        )?;
        write(
            &dir.join(format!("{direction}.response.http")),
            response.as_bytes(),
        )?;
        write_json(&dir.join(format!("{direction}.access.json")), &access)?;
        write_json(&dir.join(format!("{direction}.agent.json")), &agent)?;
        write_json(&dir.join(format!("{direction}.crossed.json")), &crossed)?;
    }

    let rider: Uuid = ESTATE_OWNER.parse().map_err(|_| "bad harness owner")?;
    let observer: Uuid = CHAT_USER.parse().map_err(|_| "bad harness observer")?;
    // The rider's child circuit opens while the observer is still connected,
    // so the neighbour file cannot be split on UseCircuitCode. Each viewer
    // keeps its own circuit and the linkset updates.
    let home_cap = viewer(
        home_udp,
        &View {
            agent: rider,
            alias: RIDER,
            edit_x: Some(264.0),
            require_sit: true,
        },
    )?;
    let away_cap = viewer(
        neighbour_udp.clone(),
        &View {
            agent: rider,
            alias: RIDER,
            edit_x: Some(-8.0),
            require_sit: false,
        },
    )?;
    let observer_cap = viewer(
        neighbour_udp,
        &View {
            agent: observer,
            alias: OBSERVER,
            edit_x: None,
            require_sit: false,
        },
    )?;
    write(
        &dir.join("rider-home.cap"),
        &write_capture(&home_cap).map_err(|e| e.to_string())?,
    )?;
    write(
        &dir.join("rider-away.cap"),
        &write_capture(&away_cap).map_err(|e| e.to_string())?,
    )?;
    write(
        &dir.join("observer.cap"),
        &write_capture(&observer_cap).map_err(|e| e.to_string())?,
    )?;
    replay(&dir)?;
    Ok(format!(
        "seated cross: object POST, rider transfer and both viewers; fixture in {}",
        dir.display()
    ))
}

struct SourceLink {
    root: u32,
    child: u32,
    x: f32,
    z: f32,
}

fn field(part: &ferroan_llsd::xml::Element, path: &str) -> Result<String, String> {
    let el = path
        .split('/')
        .try_fold(part, |node, name| node.child(name))
        .ok_or_else(|| format!("missing XML2 field {path}"))?;
    Ok(el.text())
}

fn source_link(xml: &str) -> Result<SourceLink, String> {
    let group = ferroan_llsd::xml::parse(xml.as_bytes()).map_err(|e| e.to_string())?;
    let mut top = group.elements();
    let root = top.next().ok_or("no XML2 root part")?;
    let others = top.next().ok_or("missing OtherParts")?;
    let mut children = others.elements();
    let child = children.next().ok_or("no XML2 child")?;
    if group.name != "SceneObjectGroup"
        || root.name != "SceneObjectPart"
        || others.name != "OtherParts"
        || child.name != "SceneObjectPart"
        || top.next().is_some()
        || children.next().is_some()
    {
        return Err("crossing XML2 must contain exactly one root and one child".into());
    }
    let root_id: u32 = field(root, "LocalId")?
        .parse()
        .map_err(|_| "bad root local ID")?;
    let child_id: u32 = field(child, "LocalId")?
        .parse()
        .map_err(|_| "bad child local ID")?;
    let owner = RIDER.to_string();
    if field(root, "UUID/UUID")? != ROOT.to_string()
        || field(child, "UUID/UUID")? != CHILD.to_string()
        || root_id == 0
        || child_id == 0
        || root_id == child_id
        || field(root, "ParentID")? != "0"
        || field(child, "ParentID")? != root_id.to_string()
        || field(child, "OffsetPosition/X")? != "1"
        || field(child, "OffsetPosition/Y")? != "2"
        || field(child, "OffsetPosition/Z")? != "0.5"
        || field(root, "OwnerID/UUID")? != owner
        || field(child, "OwnerID/UUID")? != owner
    {
        return Err("crossing XML2 identity, relative transform or owner differs".into());
    }
    Ok(SourceLink {
        root: root_id,
        child: child_id,
        x: field(root, "GroupPosition/X")?
            .parse()
            .map_err(|_| "bad source position")?,
        z: field(root, "GroupPosition/Z")?
            .parse()
            .map_err(|_| "bad source height")?,
    })
}

fn replay_post(dir: &Path, direction: &str, dest: &str, x: u32) -> Result<SourceLink, String> {
    let request = Message::parse(&bounded(
        &dir.join(format!("{direction}.request.http")),
        MAX_BODY,
    )?)?;
    let response = Message::parse(&bounded(
        &dir.join(format!("{direction}.response.http")),
        4096,
    )?)?;
    let msg: Value = serde_json::from_str(&request.text()?).map_err(|e| e.to_string())?;
    let xml = msg["sog"].as_str().ok_or("object POST lacks sog")?;
    if request.method != "POST"
        || request.path != format!("/object/{ROOT}/")
        || response.status != Some(200)
        || response.text()? != "True"
    {
        return Err("wrong object POST path, method or reply".into());
    }
    let region_id = if dest == HOME_NAME {
        REGION_UUID
    } else {
        crate::grid::NEIGHBOUR_UUID
    };
    let posted = vec3_text(msg["new_position"].as_str().unwrap_or(""))?;
    let meters_x = x.to_string();
    let meters_y = (HOME_Y * 256).to_string();
    if msg["destination_name"] != dest
        || msg["destination_uuid"] != region_id
        || msg["destination_x"] != meters_x
        || msg["destination_y"] != meters_y
        || (posted[0] - if dest == HOME_NAME { 248.0 } else { 8.0 }).abs() > 0.05
        || (posted[1] - 128.0).abs() > 0.05
        || msg["extra"] != "<ExtraFromItemID>00000000-0000-0000-0000-000000000000</ExtraFromItemID>"
        || msg.get("state").is_some()
        || msg.get("hold_riders").is_some()
        || msg["modified"] != true
    {
        return Err(format!(
            "{direction} object POST has incorrect destination, extra, modified or script state"
        ));
    }
    let source = source_link(xml)?;
    if (source.z - posted[2]).abs() > 0.05 {
        return Err(format!(
            "{direction} arrival height differs from the source"
        ));
    }
    Ok(source)
}

fn vec3_text(text: &str) -> Result<[f32; 3], String> {
    let trimmed = text.trim().trim_start_matches('<').trim_end_matches('>');
    let mut parts = trimmed.split(',');
    let mut number = || {
        parts
            .next()
            .ok_or("bad vector")?
            .trim()
            .parse::<f32>()
            .map_err(|_| "bad vector".to_string())
    };
    let x = number()?;
    let y = number()?;
    let z = number()?;
    if parts.next().is_some() {
        return Err("bad vector".into());
    }
    Ok([x, y, z])
}

fn near(got: [f32; 3], want: [f32; 3]) -> bool {
    got.iter()
        .zip(want)
        .all(|(left, right)| (left - right).abs() < 0.05)
}

/// Full prim updates store an uncompressed position in the first twelve bytes.
fn full_prim_position(data: &[u8]) -> Result<[f32; 3], String> {
    if data.len() != 60 {
        return Err("expected full prim motion data".into());
    }
    ferroan_protocol::Reader::new(data)
        .vec3()
        .map(|position| position.to_array())
        .map_err(|e| e.to_string())
}

fn replay_rider(
    dir: &Path,
    side: &str,
    source: &SourceLink,
    edit_x: f32,
    arrival: Option<f32>,
    require_sit: bool,
    require_source_ids: bool,
) -> Result<(), String> {
    let mut saw_source = false;
    let mut saw_child = false;
    let mut edits = 0u32;
    let mut roots = BTreeSet::new();
    let mut arrived = BTreeSet::new();
    let mut sat = false;
    let mut sit_request = false;
    let mut sit_response = false;
    for record in read(&dir.join(format!("{side}.cap")))? {
        let packet = parse_packet(&record.bytes).map_err(|e| e.to_string())?;
        match (record.kind, packet.id) {
            (Kind::UdpOut, ObjectUpdate::ID) => {
                let update = packet.decode::<ObjectUpdate>().map_err(|e| e.to_string())?;
                for block in update.object_data {
                    if block.full_id == ROOT && block.parent_id == 0 {
                        let pos = full_prim_position(&block.object_data)?;
                        // The source full update is sent before the prim is
                        // lowered. That lower is a terse update, and the posted
                        // height is the one the crossing edit carries.
                        let same_place =
                            (pos[0] - source.x).abs() < 0.05 && (pos[1] - 128.0).abs() < 0.05;
                        if block.id == source.root && same_place {
                            saw_source = true;
                        }
                        if !require_source_ids && near(pos, [source.x, 128.0, source.z]) {
                            saw_source = true;
                        }
                        roots.insert(block.id);
                        if arrival.is_some_and(|x| near(pos, [x, 128.0, source.z])) {
                            arrived.insert(block.id);
                        }
                    } else if block.full_id == CHILD && block.parent_id != 0 {
                        let pos = full_prim_position(&block.object_data)?;
                        let identity = !require_source_ids
                            || (block.id == source.child && block.parent_id == source.root);
                        if identity && near(pos, [1.0, 2.0, 0.5]) {
                            saw_child = true;
                        }
                    } else if block.full_id == RIDER && block.p_code == 47 && block.parent_id != 0 {
                        if !require_source_ids || block.parent_id == source.root {
                            sat = true;
                        }
                    } else if block.full_id != RIDER {
                        return Err(format!("{side}: unexpected object in the viewer capture"));
                    }
                }
            }
            (Kind::UdpIn, MultipleObjectUpdate::ID) => {
                let edit = packet
                    .decode::<MultipleObjectUpdate>()
                    .map_err(|e| e.to_string())?;
                let [block] = edit.object_data.as_slice() else {
                    return Err("expected one root edit".into());
                };
                if block.data.len() != 12 {
                    return Err(format!("{side}: group-position edit differs"));
                }
                let mut got = [0f32; 3];
                for (index, chunk) in block.data.chunks(4).enumerate() {
                    let mut bytes = [0u8; 4];
                    bytes.copy_from_slice(chunk);
                    got[index] = f32::from_le_bytes(bytes);
                }
                if block.type_ != 9
                    || !near(got, [edit_x, 128.0, source.z])
                    || !roots.contains(&block.object_local_id)
                {
                    return Err(format!("{side}: group-position edit differs"));
                }
                edits += 1;
            }
            (Kind::UdpIn, AgentRequestSit::ID) => sit_request = true,
            (Kind::UdpOut, AvatarSitResponse::ID) => sit_response = true,
            (Kind::UdpIn, AgentSit::ID)
            | (Kind::UdpOut, ImprovedTerseObjectUpdate::ID)
            | (Kind::UdpOut, KillObject::ID) => {}
            _ => return Err(format!("{side}: unexpected viewer capture record")),
        }
    }
    if !saw_source || !saw_child || edits == 0 && side != "observer" {
        return Err(format!("{side}: missing the linkset or its crossing edit"));
    }
    if side == "observer" && edits != 0 {
        return Err("observer sent a crossing edit".into());
    }
    if arrival.is_some() && arrived.is_empty() {
        return Err(format!("{side}: missing the return arrival"));
    }
    if require_sit && (!sat || !sit_request || !sit_response) {
        return Err(format!(
            "{side}: missing the sit request, response or parent"
        ));
    }
    if side != "observer" && !sat {
        return Err(format!("{side}: the rider's avatar was not parented"));
    }
    Ok(())
}

fn replay_transfer(
    dir: &Path,
    direction: &str,
    dest: &str,
    region: &str,
    x: u32,
    handle: u64,
) -> Result<(), String> {
    let access: Value = serde_json::from_str(
        &fs::read_to_string(dir.join(format!("{direction}.access.json")))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let agent: Value = serde_json::from_str(
        &fs::read_to_string(dir.join(format!("{direction}.agent.json")))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let crossed: Value = serde_json::from_str(
        &fs::read_to_string(dir.join(format!("{direction}.crossed.json")))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if access["method"] != "QUERYACCESS"
        || !(access["viaTeleport"] == false || access["viaTeleport"].is_null())
        || access["success"] != true
        || access["path"] != format!("/agent/{RIDER}/{region}/")
    {
        return Err(format!("{direction}: seated access query differs"));
    }
    let flags = agent["crossingflags"].as_i64().unwrap_or(0);
    let meters_x = x.to_string();
    let meters_y = (HOME_Y * 256).to_string();
    let handle_text = handle.to_string();
    let root = ROOT.to_string();
    let rider = RIDER.to_string();
    if agent["method"] != "PUT"
        || agent["message_type"] != "AgentData"
        || agent["path"] != format!("/agent/{RIDER}/")
        || agent["destination_name"] != dest
        || agent["destination_uuid"] != region
        || agent["destination_x"] != meters_x
        || agent["destination_y"] != meters_y
        || flags & 1 == 0
        || (agent["parent_part"] != root && agent["parent_part"] != NIL)
    {
        return Err(format!("{direction}: agent transfer differs"));
    }
    if crossed["message"] != "CrossedRegion"
        || crossed["region_handle"] != handle_text
        || crossed["agent_id"] != rider
        || crossed["position"].as_str().unwrap_or("").is_empty()
    {
        return Err(format!("{direction}: CrossedRegion differs"));
    }
    Ok(())
}

fn replay(dir: &Path) -> Result<(), String> {
    let east = replay_post(dir, "eastbound", NEIGHBOUR_NAME, NEIGHBOUR_X * 256)?;
    let west = replay_post(dir, "westbound", HOME_NAME, HOME_X * 256)?;
    if (east.x - 130.0).abs() > 0.05 || (west.x - 8.0).abs() > 0.05 {
        return Err("source position in XML2 differs".into());
    }
    replay_transfer(
        dir,
        "eastbound",
        NEIGHBOUR_NAME,
        crate::grid::NEIGHBOUR_UUID,
        NEIGHBOUR_X * 256,
        ferroan_bot::scenario::region_handle(NEIGHBOUR_X, HOME_Y),
    )?;
    replay_transfer(
        dir,
        "westbound",
        HOME_NAME,
        REGION_UUID,
        HOME_X * 256,
        ferroan_bot::scenario::region_handle(HOME_X, HOME_Y),
    )?;
    replay_rider(dir, "rider-home", &east, 264.0, Some(248.0), true, true)?;
    replay_rider(dir, "rider-away", &west, -8.0, None, false, false)?;
    // The observer sees the eastbound arrival, whose height is the east source height.
    let observed = SourceLink {
        root: 0,
        child: 0,
        x: 8.0,
        z: east.z,
    };
    replay_rider(dir, "observer", &observed, 0.0, None, false, false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: &[&str] = &[
        "eastbound.access.json",
        "eastbound.agent.json",
        "eastbound.crossed.json",
        "eastbound.request.http",
        "eastbound.response.http",
        "observer.cap",
        "rider-away.cap",
        "rider-home.cap",
        "westbound.access.json",
        "westbound.agent.json",
        "westbound.crossed.json",
        "westbound.request.http",
        "westbound.response.http",
    ];

    #[test]
    fn replay_pin9_seated_crossing_both_ways() {
        let dir = crate::repo_root().join("fixtures/seated-cross");
        replay(&dir).expect("seated crossing replay");
        let mut hashes = String::new();
        for name in FILES {
            let bytes = bounded(&dir.join(name), MAX_CAPTURE).unwrap();
            hashes.push_str(&format!("{:x}  {name}\n", Sha256::digest(&bytes)));
        }
        let expected = fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
        assert_eq!(hashes, expected.replace("\r\n", "\n"));
    }

    #[test]
    fn one_byte_in_the_sit_datagram_fails_reencode() {
        let records =
            read(&crate::repo_root().join("fixtures/seated-cross/rider-home.cap")).unwrap();
        let mut record = records
            .iter()
            .find(|r| parse_packet(&r.bytes).unwrap().id == ObjectUpdate::ID)
            .unwrap()
            .clone();
        record.bytes[5] = record.bytes[5].wrapping_add(1);
        record.bytes.insert(6, 42);
        let error = viewer(
            vec![record],
            &View {
                agent: RIDER,
                alias: RIDER,
                edit_x: Some(264.0),
                require_sit: true,
            },
        )
        .unwrap_err();
        assert!(
            error.contains("does not re-encode byte for byte"),
            "{error}"
        );
    }
}

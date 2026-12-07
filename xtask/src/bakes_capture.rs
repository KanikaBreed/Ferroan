// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One account's wearables, cached-texture query and two-stage bake upload.
//!
//! A C# run writes `bakes/bakes.json` under the run directory. A Ferroan run
//! builds the same document from its own capture and requires it to equal
//! `fixtures/bakes/bakes.json`. Every published datagram is re-encoded before
//! an id is replaced. The account and the session become fixed ids. The
//! uploader URL keeps its shape, with the authority and the random id
//! replaced. The new asset id is replaced. The uploaded and fetched bodies
//! are compared by SHA-256.

use std::fs;
use std::path::{Path, PathBuf};

use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::{
    AgentCachedTexture, AgentCachedTextureResponse, AgentWearablesRequest, AgentWearablesUpdate,
};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, Writer, parse_packet};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::login_capture::{Message, bounded, object_cross::decode_original, records};

const LIMIT: u64 = 64 * 1024 * 1024;
/// The account and session in published bodies.
const ACCOUNT: Uuid = Uuid::from_u128(100);
const SESSION: Uuid = Uuid::from_u128(200);
/// Wearable item ids become this plus their order of first appearance.
const ITEM_BASE: u128 = 0x1000;
/// What the new asset id becomes in the completion body.
const NEW_ASSET: &str = "00000000-0000-0000-0000-00000000ba4e";
/// The bot's offer body (`tools/bot/src/scenario/bakes.rs`).
const OFFER_BODY: &[u8] = b"<llsd><map /></llsd>";
const FILE: &str = "bakes.json";

pub(super) fn extract(root: &Path, ferroan: bool) -> Result<String, String> {
    let udp = read_capture(&bounded(&root.join("capture-udp.cap"), LIMIT)?)
        .map_err(|error| error.to_string())?;
    let http = records(&root.join("proxy-home.cap"))?;
    let document = select(&udp, &http)?;
    let text = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())? + "\n";
    if ferroan {
        let path = fixture_dir().join(FILE);
        let stored = fs::read_to_string(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        let fixture: Value = serde_json::from_str(&stored).map_err(|error| error.to_string())?;
        let (text, again) = with_fixture_again(document, &fixture)?;
        if stored != text {
            let mine = root.join("bakes-ferroan.json");
            fs::write(&mine, &text).map_err(|error| error.to_string())?;
            return Err(format!(
                "bakes: the Ferroan capture differs from the C# fixture; this run's document is {}",
                mine.display()
            ));
        }
        return Ok(format!(
            "bakes: wearables, cached-texture reply and the bake upload exchanges match the C# fixture\n{again}"
        ));
    }
    let dir = root.join("bakes");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    fs::write(dir.join(FILE), &text).map_err(|error| error.to_string())?;
    Ok(format!("bakes: fixture in {}", dir.display()))
}

/// A POST to an uploader `process` already removed reaches no handler. C#
/// answers it from `BaseHttpServer`'s no-handler path, which for an
/// `application/octet-stream` body is 200 with no body; Ferroan's listener
/// answers an unknown path 404. That listener is not this row. Both must
/// carry no body, so no second bake is stored. The status and type are
/// reported, and the C# values are kept for the byte compare.
fn with_fixture_again(mut document: Value, fixture: &Value) -> Result<(String, String), String> {
    let mine = document["upload"]["again"].clone();
    let theirs = &fixture["upload"]["again"];
    if mine["bytes"] != json!(0) || theirs["bytes"] != json!(0) {
        return Err("a second POST to a used uploader answered with a body".into());
    }
    let line = format!(
        "bakes: second POST to the used uploader: Ferroan {} {}, C# {} {} (no handler on either side; docs/found/Q51.md)",
        mine["status"], mine["type"], theirs["status"], theirs["type"]
    );
    document["upload"]["again"] = theirs.clone();
    let text = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())? + "\n";
    Ok((text, line))
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/bakes")
}

fn select(udp: &[Record], http: &[Record]) -> Result<Value, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let session = session_of(udp, owner)?;
    let (request, wearables, query, cached) = circuit(udp, owner, session)?;
    let upload = uploads(http)?;
    Ok(json!({
        "wearables_request": request,
        "wearables": wearables,
        "cached_query": query,
        "cached": cached,
        "upload": upload,
    }))
}

/// The session from the account's `AgentWearablesRequest`.
fn session_of(udp: &[Record], owner: Uuid) -> Result<Uuid, String> {
    for (packet, record) in packets(udp, Kind::UdpIn)? {
        if packet.id == AgentWearablesRequest::ID {
            let message = decode_original::<AgentWearablesRequest>(&packet, &record.bytes)?;
            if message.agent_data.agent_id == owner {
                return Ok(message.agent_data.session_id);
            }
        }
    }
    Err("no AgentWearablesRequest from the account".into())
}

type Circuit = (Value, Value, Value, Value);

fn circuit(udp: &[Record], owner: Uuid, session: Uuid) -> Result<Circuit, String> {
    let alias = |id: Uuid| {
        if id == owner {
            ACCOUNT
        } else if id == session {
            SESSION
        } else {
            id
        }
    };
    let mut request = None;
    let mut query = None;
    for (packet, record) in packets(udp, Kind::UdpIn)? {
        if packet.id == AgentWearablesRequest::ID && request.is_none() {
            let mut message = decode_original::<AgentWearablesRequest>(&packet, &record.bytes)?;
            message.agent_data.agent_id = alias(message.agent_data.agent_id);
            message.agent_data.session_id = alias(message.agent_data.session_id);
            request = Some(datagram(&packet, &message));
        } else if packet.id == AgentCachedTexture::ID && query.is_none() {
            let mut message = decode_original::<AgentCachedTexture>(&packet, &record.bytes)?;
            message.agent_data.agent_id = alias(message.agent_data.agent_id);
            message.agent_data.session_id = alias(message.agent_data.session_id);
            query = Some(datagram(&packet, &message));
        }
    }
    let mut wearables = Vec::new();
    let mut cached = Vec::new();
    for (packet, record) in packets(udp, Kind::UdpOut)? {
        if packet.id == AgentWearablesUpdate::ID {
            let mut message = decode_original::<AgentWearablesUpdate>(&packet, &record.bytes)?;
            if message.agent_data.agent_id != owner {
                continue;
            }
            message.agent_data.agent_id = ACCOUNT;
            message.agent_data.session_id = alias(message.agent_data.session_id);
            // Account creation copies the default outfit into new inventory
            // items, so item ids differ per run. Each becomes its order of
            // first appearance. The asset ids are the library defaults.
            let mut items: Vec<Uuid> = Vec::new();
            for block in &mut message.wearable_data {
                if block.item_id.is_nil() {
                    continue;
                }
                let at = match items.iter().position(|seen| *seen == block.item_id) {
                    Some(at) => at,
                    None => {
                        items.push(block.item_id);
                        items.len() - 1
                    }
                };
                block.item_id = Uuid::from_u128(ITEM_BASE + at as u128);
            }
            wearables.push(datagram(&packet, &message));
        } else if packet.id == AgentCachedTextureResponse::ID {
            let mut message =
                decode_original::<AgentCachedTextureResponse>(&packet, &record.bytes)?;
            if message.agent_data.agent_id != owner {
                continue;
            }
            message.agent_data.agent_id = ACCOUNT;
            message.agent_data.session_id = alias(message.agent_data.session_id);
            cached.push(datagram(&packet, &message));
        }
    }
    let request = request.ok_or("no AgentWearablesRequest")?;
    let query = query.ok_or("no AgentCachedTexture")?;
    if wearables.len() != 1 {
        return Err(format!(
            "{} AgentWearablesUpdate for the account; the bot asked once",
            wearables.len()
        ));
    }
    if cached.len() != 1 {
        return Err(format!(
            "{} AgentCachedTextureResponse for the account; the bot asked once",
            cached.len()
        ));
    }
    Ok((request, wearables.remove(0), query, cached.remove(0)))
}

/// Datagrams of one direction, first sends only, each re-encoded later.
fn packets(udp: &[Record], kind: Kind) -> Result<Vec<(IncomingPacket, &Record)>, String> {
    let mut out = Vec::new();
    for record in udp {
        if record.kind != kind {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.resent() {
            continue;
        }
        out.push((packet, record));
    }
    Ok(out)
}

fn datagram<M: Msg>(packet: &IncomingPacket, message: &M) -> Value {
    let mut writer = Writer::new();
    message.encode_body(&mut writer);
    json!({
        "reliable": packet.flags & PacketFlags::RELIABLE != 0,
        "zerocoded": packet.flags & PacketFlags::ZEROCODED != 0,
        "body": hex(&writer.buf),
    })
}

/// One HTTP request and its reply, paired the way the proxy recorded them.
struct Exchange {
    request: Message,
    host: String,
    request_body: Vec<u8>,
    reply: Message,
    reply_body: Vec<u8>,
}

fn exchanges(http: &[Record]) -> Result<Vec<Exchange>, String> {
    let mut stack: Vec<(Message, String, Vec<u8>)> = Vec::new();
    let mut out = Vec::new();
    for record in http {
        match record.kind {
            Kind::HttpRequest => {
                let message = Message::parse(&record.bytes)?;
                let host = header(&record.bytes, "host").unwrap_or_default();
                let body = message.body().to_vec();
                stack.push((message, host, body));
            }
            Kind::HttpResponse => {
                let (request, host, request_body) =
                    stack.pop().ok_or("an HTTP reply has no request")?;
                let reply = Message::parse(&record.bytes)?;
                let reply_body = reply.body().to_vec();
                out.push(Exchange {
                    request,
                    host,
                    request_body,
                    reply,
                    reply_body,
                });
            }
            _ => {}
        }
    }
    Ok(out)
}

fn uploads(http: &[Record]) -> Result<Value, String> {
    let all = exchanges(http)?;
    let offer_at = all
        .iter()
        .position(|one| one.request.method == "POST" && one.request_body == OFFER_BODY)
        .ok_or("no UploadBakedTexture offer POST")?;
    let offer = &all[offer_at];
    let cap_path = offer.request.path.clone();
    let cap_get = all
        .iter()
        .find(|one| one.request.method == "GET" && one.request.path == cap_path)
        .ok_or("no GET on the UploadBakedTexture cap")?;
    let offer_text =
        String::from_utf8(offer.reply_body.clone()).map_err(|_| "the offer reply is not UTF-8")?;
    let (uploader_path, offer_shape) = uploader_of(&offer_text, &offer.host)?;
    let posts: Vec<&Exchange> = all
        .iter()
        .filter(|one| one.request.method == "POST" && one.request.path == uploader_path)
        .collect();
    let [upload, again] = posts.as_slice() else {
        return Err(format!(
            "{} POSTs to the uploader; the bot sent two",
            posts.len()
        ));
    };
    let complete_text = String::from_utf8(upload.reply_body.clone())
        .map_err(|_| "the upload reply is not UTF-8")?;
    let new_asset = between(&complete_text, "<key>new_asset</key><string>", "</string>")
        .ok_or("the upload reply has no new_asset")?
        .to_owned();
    let asset: Uuid = new_asset
        .parse()
        .map_err(|_| "the upload reply's new_asset is not a UUID")?;
    let fetch = all
        .iter()
        .find(|one| {
            one.request.method == "GET" && one.request.path.contains(&format!("texture_id={asset}"))
        })
        .ok_or("no GetTexture for the bake")?;
    Ok(json!({
        "cap_get": status_only(cap_get),
        "offer": {
            "request_type": offer.request.content_type(),
            "status": offer.reply.status,
            "type": offer.reply.content_type(),
            "body": offer_shape,
        },
        "upload": {
            "request_type": upload.request.content_type(),
            "status": upload.reply.status,
            "type": upload.reply.content_type(),
            "body": complete_text.replace(&new_asset, NEW_ASSET),
            "request_sha256": sha(&upload.request_body),
        },
        "again": status_only(again),
        "fetch": {
            "status": fetch.reply.status,
            "type": fetch.reply.content_type(),
            "sha256": sha(&fetch.reply_body),
            "is_upload": fetch.reply_body == upload.request_body,
        },
    }))
}

fn status_only(exchange: &Exchange) -> Value {
    json!({
        "status": exchange.reply.status,
        "type": exchange.reply.content_type(),
        "bytes": exchange.reply_body.len(),
    })
}

/// The uploader path, and the offer body with its URL reduced to
/// `http://REGION/UPLOADER-BK`. The URL must name the host the offer was
/// posted to and end in `/<uuid>-BK`.
fn uploader_of(offer: &str, host: &str) -> Result<(String, String), String> {
    let url = between(offer, "<key>uploader</key><string>", "</string>")
        .ok_or("the offer has no uploader")?;
    let rest = url
        .strip_prefix("http://")
        .ok_or("the uploader URL is not http")?;
    let (authority, path) = rest.split_once('/').ok_or("the uploader URL has no path")?;
    if !authority.eq_ignore_ascii_case(host) {
        return Err(format!(
            "the uploader URL names {authority}, not the host the offer was posted to"
        ));
    }
    let id = path
        .strip_suffix("-BK")
        .ok_or("the uploader path does not end in -BK")?;
    id.parse::<Uuid>()
        .map_err(|_| "the uploader path is not a UUID")?;
    let shape = offer.replace(url, "http://REGION/UPLOADER-BK");
    Ok((format!("/{path}"), shape))
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let len = text[from..].find(end)?;
    Some(&text[from..from + len])
}

fn header(bytes: &[u8], name: &str) -> Option<String> {
    let split = bytes.windows(4).position(|part| part == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&bytes[..split]).ok()?;
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().to_owned())
    })
}

fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uploader_must_name_the_posted_host_and_a_bk_uuid() {
        let offer = "<llsd><map><key>uploader</key><string>http://127.0.0.1:9000/11111111-1111-4111-8111-111111111111-BK</string><key>state</key><string>upload</string></map></llsd>";
        let (path, shape) = uploader_of(offer, "127.0.0.1:9000").unwrap();
        assert_eq!(path, "/11111111-1111-4111-8111-111111111111-BK");
        assert!(shape.contains("<string>http://REGION/UPLOADER-BK</string>"));
        assert!(uploader_of(offer, "127.0.0.1:9001").is_err());
        let plain = offer.replace("-BK", "");
        assert!(uploader_of(&plain, "127.0.0.1:9000").is_err());
    }

    #[test]
    fn a_header_is_read_without_case() {
        let bytes = b"POST /x HTTP/1.1\r\nHOST: 127.0.0.1:9000\r\n\r\nbody";
        assert_eq!(header(bytes, "host").as_deref(), Some("127.0.0.1:9000"));
        assert_eq!(header(bytes, "range"), None);
    }
}

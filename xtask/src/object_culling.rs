// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Distance culling with the viewer object cache off.
//! Each datagram is re-encoded before any identifier is replaced. The
//! published kill is the message body after the id. Each re-entry file is
//! one ObjectData block. Prim and owner ids use the stored-prim aliases.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use ferroan_bot::scenario::PRIM_CAPTURE_COUNT;
use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::{
    KillObject, ObjectUpdate,
    object_update::{ObjectData, RegionData},
};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, Reader, Writer, parse_packet};
use uuid::Uuid;

use super::login_capture::{bounded, object_cross::decode_original};

const LIMIT: u64 = 64 * 1024 * 1024;
const OWNER: &str = crate::live::ESTATE_OWNER;
const ROOTS: [u32; 7] = [1, 3, 4, 5, 6, 7, 8];

struct Aliases {
    local_of: BTreeMap<Uuid, u32>,
    owner: Uuid,
}

struct Captured {
    kill: Vec<u8>,
    kill_ids: Vec<u32>,
    parts: BTreeMap<u32, PartPair>,
}

/// One part's re-entry block for the owner and for the other viewer.
/// `ObjectYouOwner` is the only field that differs.
struct PartPair {
    owner: Vec<u8>,
    other: Vec<u8>,
}

struct StoredKill {
    ids: Vec<u32>,
    body: Vec<u8>,
}

pub(super) fn extract(root: &Path, ferroan: bool) -> Result<String, String> {
    let udp = read_capture(&bounded(&root.join("capture-udp.cap"), LIMIT)?)
        .map_err(|error| error.to_string())?;
    let captured = select(&udp)?;
    if ferroan {
        compare(&fixture_dir(), &captured)?;
        return Ok(
            "object-culling: the kill and the re-entry blocks match the Pin8 fixture".into(),
        );
    }
    let dir = root.join("object-culling");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    write_all(&dir, &captured)?;
    Ok(format!(
        "object-culling: kill ids {:?}, {} parts for the owner and the observer; fixture in {}",
        captured.kill_ids,
        captured.parts.len(),
        dir.display()
    ))
}

fn fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/object-culling")
}

fn select(udp: &[Record]) -> Result<Captured, String> {
    let aliases = aliases()?;
    let mut local_by_full = BTreeMap::<Uuid, u32>::new();
    let mut kills = Vec::<StoredKill>::new();
    let mut parts: BTreeMap<u32, Vec<Vec<u8>>> = BTreeMap::new();
    let mut seen_kill = false;
    for record in udp {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.resent() {
            continue;
        }
        if packet.id == ObjectUpdate::ID {
            read_update(&packet, &aliases, &mut local_by_full, seen_kill, &mut parts)?;
        } else if packet.id == KillObject::ID
            && let Some(kill) = kill_body(&packet, &record.bytes, &local_by_full, &aliases)?
        {
            seen_kill = true;
            kills.push(kill);
        }
    }
    if kills.len() != 2 || kills[0].body != kills[1].body {
        let lists: Vec<Vec<u32>> = kills.iter().map(|kill| kill.ids.clone()).collect();
        return Err(format!(
            "expected two identical stored kills, found {}: {lists:?}",
            kills.len()
        ));
    }
    let StoredKill {
        ids: kill_ids,
        body: kill,
    } = kills.remove(0);
    if kill_ids.len() != ROOTS.len()
        || BTreeSet::from_iter(kill_ids.iter().copied()) != BTreeSet::from(ROOTS)
    {
        return Err(format!(
            "stored KillObject ids {kill_ids:?} are not the seven roots"
        ));
    }
    let mut published = BTreeMap::new();
    for number in 1..=u32::try_from(PRIM_CAPTURE_COUNT).map_err(|_| "part count")? {
        let Some(blocks) = parts.get(&number) else {
            return Err(format!("part {number} did not re-enter"));
        };
        published.insert(number, part_pair(number, blocks)?);
    }
    Ok(Captured {
        kill,
        kill_ids,
        parts: published,
    })
}

fn read_update(
    packet: &IncomingPacket,
    aliases: &Aliases,
    local_by_full: &mut BTreeMap<Uuid, u32>,
    seen_kill: bool,
    parts: &mut BTreeMap<u32, Vec<Vec<u8>>>,
) -> Result<(), String> {
    let mut reader = Reader::new(&packet.body);
    RegionData::decode(&mut reader).map_err(|error| error.to_string())?;
    let count = reader.u8().map_err(|error| error.to_string())?;
    for _ in 0..count {
        let start = packet.body.len() - reader.remaining();
        let mut block = ObjectData::decode(&mut reader).map_err(|error| error.to_string())?;
        let end = packet.body.len() - reader.remaining();
        if block.p_code == 47 {
            continue;
        }
        if !packet.reliable() || packet.flags & PacketFlags::ZEROCODED == 0 {
            return Err("full prim update must be reliable and zero-coded".into());
        }
        let mut writer = Writer::new();
        block.encode(&mut writer);
        if writer.buf != packet.body[start..end] {
            return Err("decoded prim does not reproduce the C# block bytes".into());
        }
        match local_by_full.get(&block.full_id) {
            Some(seen) if *seen != block.id => {
                return Err(format!("stored part {} changed local id", block.full_id));
            }
            Some(_) => {}
            None => {
                local_by_full.insert(block.full_id, block.id);
            }
        }
        if !seen_kill {
            continue;
        }
        let number = alias_of(block.full_id, aliases)?;
        block.id = number;
        block.full_id = Uuid::from_u128(u128::from(number));
        if block.parent_id != 0 {
            block.parent_id = alias_local(block.parent_id, local_by_full, aliases)?;
        }
        if block.owner_id == aliases.owner {
            block.owner_id = Uuid::from_u128(100);
        } else if !block.owner_id.is_nil() {
            return Err(format!(
                "unexpected owner {} in a re-entry block",
                block.owner_id
            ));
        }
        let mut aliased = Writer::new();
        block.encode(&mut aliased);
        parts.entry(number).or_default().push(aliased.buf);
    }
    if reader.remaining() != 0 {
        return Err("trailing ObjectUpdate bytes".into());
    }
    Ok(())
}

fn kill_body(
    packet: &IncomingPacket,
    bytes: &[u8],
    local_by_full: &BTreeMap<Uuid, u32>,
    aliases: &Aliases,
) -> Result<Option<StoredKill>, String> {
    let mut message = proven::<KillObject>(packet, bytes)?;
    let mut ids = Vec::with_capacity(message.object_data.len());
    let mut known = Vec::with_capacity(message.object_data.len());
    for block in &message.object_data {
        match alias_local_optional(block.id, local_by_full, aliases)? {
            Some(alias) => {
                ids.push(alias);
                known.push(true);
            }
            None => known.push(false),
        }
    }
    if known.iter().all(|stored| !stored) {
        return Ok(None);
    }
    if known.iter().any(|stored| !stored) {
        return Err(format!(
            "KillObject mixes stored ids {ids:?} with other local ids"
        ));
    }
    for (block, id) in message.object_data.iter_mut().zip(&ids) {
        block.id = *id;
    }
    Ok(Some(StoredKill {
        ids,
        body: body_bytes(&message),
    }))
}

fn aliases() -> Result<Aliases, String> {
    let map: serde_json::Value =
        serde_json::from_str(include_str!("../../fixtures/prim-updates/map.json"))
            .map_err(|error| error.to_string())?;
    let mut local_of = BTreeMap::new();
    let owner = parse_uuid(OWNER, "harness owner")?;
    for part in map["parts"].as_array().ok_or("missing prim map")? {
        let store = parse_uuid(
            part["store_uuid"].as_str().ok_or("missing store uuid")?,
            "store uuid",
        )?;
        let capture = parse_uuid(
            part["capture_uuid"]
                .as_str()
                .ok_or("missing capture uuid")?,
            "capture uuid",
        )?;
        let number = u32::try_from(capture.as_u128()).map_err(|_| "capture uuid does not fit")?;
        local_of.insert(store, number);
    }
    if local_of.len() != PRIM_CAPTURE_COUNT {
        return Err("prim map does not list the stored parts".into());
    }
    Ok(Aliases { local_of, owner })
}

fn parse_uuid(text: &str, what: &str) -> Result<Uuid, String> {
    text.parse().map_err(|_| format!("{what} is not a uuid"))
}

fn alias_of(full_id: Uuid, aliases: &Aliases) -> Result<u32, String> {
    aliases
        .local_of
        .get(&full_id)
        .copied()
        .ok_or_else(|| format!("part {full_id} is not in the prim map"))
}

fn alias_local(
    local_id: u32,
    local_by_full: &BTreeMap<Uuid, u32>,
    aliases: &Aliases,
) -> Result<u32, String> {
    alias_local_optional(local_id, local_by_full, aliases)?
        .ok_or_else(|| format!("local id {local_id} is not a stored part"))
}

fn alias_local_optional(
    local_id: u32,
    local_by_full: &BTreeMap<Uuid, u32>,
    aliases: &Aliases,
) -> Result<Option<u32>, String> {
    let Some(full_id) = local_by_full
        .iter()
        .find_map(|(full_id, live)| (*live == local_id).then_some(*full_id))
    else {
        return Ok(None);
    };
    alias_of(full_id, aliases).map(Some)
}

fn proven<M: Msg>(packet: &IncomingPacket, bytes: &[u8]) -> Result<M, String> {
    let message = decode_original::<M>(packet, bytes)?;
    if body_bytes(&message) != packet.body {
        return Err(format!(
            "unredacted {} body differs from the captured payload",
            M::NAME
        ));
    }
    Ok(message)
}

fn body_bytes<M: Msg>(message: &M) -> Vec<u8> {
    let mut writer = Writer::new();
    message.encode_body(&mut writer);
    writer.buf
}

/// `PrimFlags.ObjectYouOwner`. The owner block has it and the other viewer does not.
const YOU_OWNER: u32 = 0x20;

fn part_pair(number: u32, blocks: &[Vec<u8>]) -> Result<PartPair, String> {
    if blocks.len() != 2 {
        return Err(format!("part {number} re-entered {} times", blocks.len()));
    }
    let mut owner = None;
    let mut other = None;
    for bytes in blocks {
        let mut reader = Reader::new(bytes);
        let block = ObjectData::decode(&mut reader).map_err(|error| error.to_string())?;
        if block.update_flags & YOU_OWNER != 0 {
            if owner.is_some() {
                return Err(format!("part {number} has two owner re-entry blocks"));
            }
            owner = Some(bytes.clone());
        } else if other.is_some() {
            return Err(format!("part {number} has two observer re-entry blocks"));
        } else {
            other = Some(bytes.clone());
        }
    }
    match (owner, other) {
        (Some(owner), Some(other)) => Ok(PartPair { owner, other }),
        _ => Err(format!(
            "part {number} did not re-enter for both the owner and the observer"
        )),
    }
}

fn write_all(dir: &Path, captured: &Captured) -> Result<(), String> {
    fs::write(dir.join("kill.bin"), &captured.kill).map_err(|error| error.to_string())?;
    for (number, pair) in &captured.parts {
        fs::write(dir.join(format!("part-{number}-owner.bin")), &pair.owner)
            .map_err(|error| error.to_string())?;
        fs::write(dir.join(format!("part-{number}-other.bin")), &pair.other)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn compare(dir: &Path, captured: &Captured) -> Result<(), String> {
    let kill = fs::read(dir.join("kill.bin")).map_err(|error| error.to_string())?;
    if captured.kill != kill {
        return Err(format!(
            "kill body differs from the fixture (ids {:?}, {} bytes, fixture {} bytes)",
            captured.kill_ids,
            captured.kill.len(),
            kill.len()
        ));
    }
    for (number, pair) in &captured.parts {
        for (role, bytes) in [("owner", &pair.owner), ("other", &pair.other)] {
            let path = dir.join(format!("part-{number}-{role}.bin"));
            let fixture = fs::read(&path).map_err(|error| error.to_string())?;
            if bytes != &fixture {
                return Err(format!(
                    "part {number} {role} differs from the fixture ({} bytes, fixture {} bytes)",
                    bytes.len(),
                    fixture.len()
                ));
            }
        }
    }
    Ok(())
}

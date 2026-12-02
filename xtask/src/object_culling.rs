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
use ferroan_protocol::msgs::{KillObject, ObjectUpdate, object_update::ObjectData};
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
    acks: Vec<u32>,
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

/// The range-edge and 160 m captures. Each viewer's kill packets and re-entry
/// part numbers are compared in arrival order.
pub(super) fn extract_edge(root: &Path, ferroan: bool) -> Result<String, String> {
    let udp = read_capture(&bounded(&root.join("capture-udp.cap"), LIMIT)?)
        .map_err(|error| error.to_string())?;
    let orders = edge_orders(&udp)?;
    if ferroan {
        compare_orders(&edge_fixture_dir(), &orders)?;
        return Ok(
            "object-culling-edge: each viewer's kill and re-entry order matches the fixture".into(),
        );
    }
    let dir = root.join("object-culling-edge");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    write_orders(&dir, &orders)?;
    Ok(format!(
        "object-culling-edge: owner kills [{}], observer kills [{}]; fixture in {}",
        orders.owner_kills,
        orders.other_kills,
        dir.display()
    ))
}

fn edge_fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/object-culling-edge")
}

struct Orders {
    owner_kills: String,
    other_kills: String,
    owner_returns: String,
    other_returns: String,
}

/// Owner and observer alternate because the bot finishes one viewer before it
/// moves the other, and a stored wave fits in one `KillObject`. An appended
/// ack of an inbound sequence that belongs to one agent labels that packet.
/// A mix of labeled and unlabeled kills is refused. When nothing is labeled,
/// the alternation stands: the capture records no socket, and a reliable
/// `KillObject` often carries no acks.
fn edge_orders(udp: &[Record]) -> Result<Orders, String> {
    let aliases = aliases()?;
    let walked = walk(udp)?;
    if walked.kills.is_empty() || walked.kills.len() % 2 != 0 {
        let lists: Vec<Vec<u32>> = walked.kills.iter().map(|kill| kill.ids.clone()).collect();
        return Err(format!(
            "expected owner and observer kill waves in pairs, found {}: {lists:?}",
            walked.kills.len()
        ));
    }
    let sequences = inbound_agents(udp);
    let mut labeled = 0usize;
    let mut owner_kills = Vec::new();
    let mut other_kills = Vec::new();
    for (index, kill) in walked.kills.iter().enumerate() {
        let from_ack = kill_viewer(&kill.acks, &sequences, aliases.owner)?;
        let alternate_owner = index % 2 == 0;
        let owner = match from_ack {
            Some(owner) => {
                labeled += 1;
                owner
            }
            None => alternate_owner,
        };
        let line = kill
            .ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        if owner {
            owner_kills.push(line);
        } else {
            other_kills.push(line);
        }
    }
    if labeled != 0 && labeled != walked.kills.len() {
        return Err("some KillObject datagrams carry a viewer ack and some do not".into());
    }
    if walked.owner_returns.is_empty() || walked.other_returns.is_empty() {
        return Err("a viewer did not receive a re-entry".into());
    }
    Ok(Orders {
        owner_kills: owner_kills.join("\n") + "\n",
        other_kills: other_kills.join("\n") + "\n",
        owner_returns: join_ids(&walked.owner_returns),
        other_returns: join_ids(&walked.other_returns),
    })
}

fn join_ids(ids: &[u32]) -> String {
    ids.iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(",")
        + "\n"
}

/// Inbound sequence numbers that carry one agent id. A sequence both viewers
/// have used is left out: an ack of it cannot name a circuit.
fn inbound_agents(udp: &[Record]) -> BTreeMap<u32, Uuid> {
    let mut map = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for record in udp {
        if record.kind != Kind::UdpIn {
            continue;
        }
        let Ok(packet) = parse_packet(&record.bytes) else {
            continue;
        };
        let Some(agent) = inbound_agent(&packet) else {
            continue;
        };
        if ambiguous.contains(&packet.sequence) {
            continue;
        }
        match map.get(&packet.sequence).copied() {
            Some(seen) if seen != agent => {
                map.remove(&packet.sequence);
                ambiguous.insert(packet.sequence);
            }
            Some(_) => {}
            None => {
                map.insert(packet.sequence, agent);
            }
        }
    }
    map
}

fn inbound_agent(packet: &IncomingPacket) -> Option<Uuid> {
    use ferroan_protocol::msgs::{AgentUpdate, TeleportLocationRequest, UseCircuitCode};
    if packet.id == AgentUpdate::ID {
        return packet
            .decode::<AgentUpdate>()
            .ok()
            .map(|message| message.agent_data.agent_id);
    }
    if packet.id == UseCircuitCode::ID {
        return packet
            .decode::<UseCircuitCode>()
            .ok()
            .map(|message| message.circuit_code.id);
    }
    if packet.id == TeleportLocationRequest::ID {
        return packet
            .decode::<TeleportLocationRequest>()
            .ok()
            .map(|message| message.agent_data.agent_id);
    }
    None
}

/// `Some(true)` is the estate owner. `Some(false)` is the other viewer.
/// `None` is an ack list that names nobody.
fn kill_viewer(
    acks: &[u32],
    sequences: &BTreeMap<u32, Uuid>,
    owner: Uuid,
) -> Result<Option<bool>, String> {
    let mut found: Option<Uuid> = None;
    for ack in acks {
        let Some(agent) = sequences.get(ack).copied() else {
            continue;
        };
        match found {
            Some(seen) if seen != agent => {
                return Err(format!(
                    "KillObject acks name two viewers, {seen} and {agent}"
                ));
            }
            Some(_) => {}
            None => found = Some(agent),
        }
    }
    Ok(found.map(|agent| agent == owner))
}

fn write_orders(dir: &Path, orders: &Orders) -> Result<(), String> {
    for (name, text) in [
        ("owner-kills.txt", &orders.owner_kills),
        ("other-kills.txt", &orders.other_kills),
        ("owner-returns.txt", &orders.owner_returns),
        ("other-returns.txt", &orders.other_returns),
    ] {
        fs::write(dir.join(name), text).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn compare_orders(dir: &Path, orders: &Orders) -> Result<(), String> {
    for (name, text) in [
        ("owner-kills.txt", &orders.owner_kills),
        ("other-kills.txt", &orders.other_kills),
        ("owner-returns.txt", &orders.owner_returns),
        ("other-returns.txt", &orders.other_returns),
    ] {
        let path = dir.join(name);
        let fixture = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        let fixture = fixture.replace("\r\n", "\n");
        if fixture != *text {
            return Err(format!(
                "{name} differs from the fixture\ncaptured:\n{text}fixture:\n{fixture}"
            ));
        }
    }
    Ok(())
}

fn select(udp: &[Record]) -> Result<Captured, String> {
    let walked = walk(udp)?;
    let mut kills = walked.kills;
    if walked.owner_returns != walked.other_returns {
        return Err(format!(
            "viewers disagree on re-entry order: owner {:?}, observer {:?}",
            walked.owner_returns, walked.other_returns
        ));
    }
    let parts = walked.parts;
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
        acks: _,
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

struct Walked {
    kills: Vec<StoredKill>,
    owner_returns: Vec<u32>,
    other_returns: Vec<u32>,
    parts: BTreeMap<u32, Vec<Vec<u8>>>,
}

/// Outbound packets in capture order. Re-entry blocks stay in the order each
/// viewer received them. `ObjectYouOwner` tells the viewers apart. A stored
/// kill is attributed later, from appended acks or from the bot's alternation.
fn walk(udp: &[Record]) -> Result<Walked, String> {
    let aliases = aliases()?;
    let mut local_by_full = BTreeMap::<Uuid, u32>::new();
    let mut walked = Walked {
        kills: Vec::new(),
        owner_returns: Vec::new(),
        other_returns: Vec::new(),
        parts: BTreeMap::new(),
    };
    for record in udp {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.resent() {
            continue;
        }
        if packet.id == ObjectUpdate::ID {
            read_update(
                &packet,
                &record.bytes,
                &aliases,
                &mut local_by_full,
                &mut walked,
            )?;
        } else if packet.id == KillObject::ID
            && let Some(kill) = kill_body(&packet, &record.bytes, &local_by_full, &aliases)?
        {
            walked.kills.push(kill);
        }
    }
    Ok(walked)
}

fn read_update(
    packet: &IncomingPacket,
    bytes: &[u8],
    aliases: &Aliases,
    local_by_full: &mut BTreeMap<Uuid, u32>,
    walked: &mut Walked,
) -> Result<(), String> {
    // The whole datagram, as `KillObject` does. A changed header byte fails
    // here, before any alias is applied.
    let message = proven::<ObjectUpdate>(packet, bytes)?;
    for mut block in message.object_data {
        if block.p_code == 47 {
            continue;
        }
        if !packet.reliable() || packet.flags & PacketFlags::ZEROCODED == 0 {
            return Err("full prim update must be reliable and zero-coded".into());
        }
        let you = block.update_flags & YOU_OWNER != 0;
        match local_by_full.get(&block.full_id) {
            Some(seen) if *seen != block.id => {
                return Err(format!("stored part {} changed local id", block.full_id));
            }
            Some(_) => {}
            None => {
                local_by_full.insert(block.full_id, block.id);
            }
        }
        if walked.kills.is_empty() {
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
        walked.parts.entry(number).or_default().push(aliased.buf);
        if you {
            walked.owner_returns.push(number);
        } else {
            walked.other_returns.push(number);
        }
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
        acks: packet.acks.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_protocol::msgs::object_update::RegionData;
    use ferroan_protocol::{build_packet, msgs::AgentUpdate};

    fn store(number: u128) -> Uuid {
        Uuid::from_u128(0x6500_0000_0000_4000_8000_0000_0000_0000 | number)
    }

    fn empty_walk() -> Walked {
        Walked {
            kills: Vec::new(),
            owner_returns: Vec::new(),
            other_returns: Vec::new(),
            parts: BTreeMap::new(),
        }
    }

    fn full_update(local_id: u32, full_id: Uuid, you: bool, sequence: u32) -> Record {
        let message = ObjectUpdate {
            region_data: RegionData {
                region_handle: 0,
                time_dilation: u16::MAX,
            },
            object_data: vec![ObjectData {
                id: local_id,
                full_id,
                p_code: 9,
                update_flags: if you { YOU_OWNER } else { 0 },
                ..ObjectData::default()
            }],
            ..ObjectUpdate::default()
        };
        let mut bytes = Vec::new();
        build_packet(&message, sequence, true, false, &[], &mut bytes);
        Record {
            kind: Kind::UdpOut,
            time_ms: u64::from(sequence),
            bytes,
        }
    }

    #[test]
    fn a_changed_object_update_byte_is_refused() {
        let record = full_update(11, store(1), true, 4);
        let packet = parse_packet(&record.bytes).unwrap();
        let aliases = aliases().unwrap();
        let mut local_by_full = BTreeMap::new();
        let mut walked = empty_walk();
        read_update(
            &packet,
            &record.bytes,
            &aliases,
            &mut local_by_full,
            &mut walked,
        )
        .unwrap();

        let mut changed = record.bytes.clone();
        changed[5] = 1;
        changed.insert(6, 42);
        let packet = parse_packet(&changed).unwrap();
        let error = read_update(
            &packet,
            &changed,
            &aliases,
            &mut BTreeMap::new(),
            &mut empty_walk(),
        )
        .unwrap_err();
        assert!(
            error.contains("does not re-encode byte for byte"),
            "{error}"
        );
    }

    #[test]
    fn reentry_order_follows_each_viewer_and_is_not_sorted() {
        let mut records = vec![
            full_update(80, store(8), true, 1),
            full_update(10, store(1), false, 2),
        ];
        let kill = KillObject {
            object_data: vec![
                ferroan_protocol::msgs::kill_object::ObjectData { id: 80 },
                ferroan_protocol::msgs::kill_object::ObjectData { id: 10 },
            ],
            omitted_trailing_blocks: 0,
        };
        let mut bytes = Vec::new();
        build_packet(&kill, 3, true, false, &[], &mut bytes);
        records.push(Record {
            kind: Kind::UdpOut,
            time_ms: 3,
            bytes: bytes.clone(),
        });
        records.push(Record {
            kind: Kind::UdpOut,
            time_ms: 4,
            bytes,
        });
        // Owner sees 8 then 1. The observer sees 1 then 8. A map keyed by
        // part number would have published 1 then 8 for both.
        records.push(full_update(80, store(8), true, 5));
        records.push(full_update(10, store(1), true, 6));
        records.push(full_update(10, store(1), false, 7));
        records.push(full_update(80, store(8), false, 8));
        let walked = walk(&records).unwrap();
        assert_eq!(walked.owner_returns, vec![8, 1]);
        assert_eq!(walked.other_returns, vec![1, 8]);
        assert_eq!(walked.kills.len(), 2);
        assert_eq!(walked.kills[0].ids, vec![8, 1]);
    }

    #[test]
    fn an_appended_ack_names_the_viewers_kill() {
        let owner = parse_uuid(OWNER, "harness owner").unwrap();
        let other = Uuid::from_u128(9);
        let mut inbound = AgentUpdate::default();
        inbound.agent_data.agent_id = owner;
        let mut bytes = Vec::new();
        build_packet(&inbound, 9, true, false, &[], &mut bytes);
        let mut records = vec![Record {
            kind: Kind::UdpIn,
            time_ms: 1,
            bytes,
        }];
        let mut inbound = AgentUpdate::default();
        inbound.agent_data.agent_id = other;
        let mut bytes = Vec::new();
        build_packet(&inbound, 4, true, false, &[], &mut bytes);
        records.push(Record {
            kind: Kind::UdpIn,
            time_ms: 2,
            bytes,
        });
        let sequences = inbound_agents(&records);
        assert_eq!(kill_viewer(&[9], &sequences, owner).unwrap(), Some(true));
        assert_eq!(kill_viewer(&[4], &sequences, owner).unwrap(), Some(false));
        assert_eq!(kill_viewer(&[1], &sequences, owner).unwrap(), None);
        records.push(Record {
            kind: Kind::UdpIn,
            time_ms: 3,
            bytes: {
                let mut inbound = AgentUpdate::default();
                inbound.agent_data.agent_id = other;
                let mut bytes = Vec::new();
                build_packet(&inbound, 9, true, false, &[], &mut bytes);
                bytes
            },
        });
        let sequences = inbound_agents(&records);
        assert_eq!(kill_viewer(&[9], &sequences, owner).unwrap(), None);
    }
}

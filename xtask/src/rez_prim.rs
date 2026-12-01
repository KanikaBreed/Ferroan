// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pin8 `ObjectAdd` of a default box, then the owner's select replies.
//! Each published datagram is re-encoded before any identifier is replaced.
//! The update files are `ObjectData` blocks. Property files are the message
//! body after the id. The prim uuid, local id, CRC and creation date are aliased.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::{
    ImprovedTerseObjectUpdate, ObjectAdd, ObjectDescription, ObjectDeselect, ObjectName,
    ObjectProperties, ObjectSelect, ObjectUpdate,
    object_update::{ObjectData, RegionData},
};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, Reader, Writer, field_str, parse_packet};
use uuid::Uuid;

use super::login_capture::{Message, bounded, object_cross::decode_original, records};

const LIMIT: u64 = 64 * 1024 * 1024;
const YOU_OWNER: u32 = 0x20;
const CREATE_SELECTED: u32 = 0x2;
/// Two owner blocks, then the observer's rez copies plus the select update.
const OWNER_BLOCKS: usize = 2;
const OWNER_PACKETS: usize = 2;
const OBSERVER_BLOCKS: usize = 3;
const OBSERVER_PACKETS: usize = 3;
/// Owner select, observer select, owner select after the rename.
const OBJECT_REPLIES: usize = 3;
const PHYSICS_EVENTS: usize = 1;
const PLACE: [f32; 3] = [128.0, 130.0, 22.25];
const BOX_NAME: &str = "Ferroan Box";
const BOX_DESCRIPTION: &str = "rez prim";

/// Counts taken before any identical body is dropped.
struct WireCounts {
    owner_blocks: usize,
    owner_packets: usize,
    observer_blocks: usize,
    observer_packets: usize,
    object_replies: usize,
    physics_events: usize,
}

/// Owner and observer full blocks, counted before identical copies are dropped.
struct OwnerWire {
    updates: Vec<Vec<u8>>,
    observer: Vec<Vec<u8>>,
    owner_blocks: usize,
    owner_packets: usize,
    observer_blocks: usize,
    observer_packets: usize,
}

struct Captured {
    updates: Vec<Vec<u8>>,
    /// Distinct observer full blocks, in order. Repeated copies stay one file.
    observer: Vec<Vec<u8>>,
    objects: Vec<Vec<u8>>,
    physics: Vec<Vec<u8>>,
    create_selected: bool,
    counts: WireCounts,
}

pub(super) fn extract(root: &Path, ferroan: bool) -> Result<String, String> {
    let udp = read_capture(&bounded(&root.join("capture-udp.cap"), LIMIT)?)
        .map_err(|error| error.to_string())?;
    let http = records(&root.join("proxy-home.cap"))?;
    let captured = select(&udp, &http)?;
    if ferroan {
        compare(&fixture_dir(), &captured)?;
        return Ok(
            "rez-prim: object updates, properties and the physics event match the Pin8 fixture"
                .into(),
        );
    }
    let dir = root.join("rez-prim");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    write_all(&dir, &captured)?;
    Ok(format!(
        "rez-prim: {} update, {} object, {} physics; create-selected {}; fixture in {}",
        captured.updates.len(),
        captured.objects.len(),
        captured.physics.len(),
        if captured.create_selected {
            "yes"
        } else {
            "no"
        },
        dir.display()
    ))
}

fn fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/rez-prim")
}

fn select(udp: &[Record], http: &[Record]) -> Result<Captured, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let add_at = object_add_at(udp, owner)?;
    let (prim, local_id) = new_prim(udp, add_at)?;
    let wire = owner_blocks(udp, add_at, prim)?;
    let (objects, object_replies) = property_bodies(udp, owner, prim)?;
    expect_edits(udp, owner, local_id)?;
    observer_select_before_properties(udp, local_id, prim)?;
    let (physics, physics_events) = physics_bodies(http, local_id)?;
    let create_selected = wire
        .updates
        .first()
        .is_some_and(|bytes| flags_of(bytes) & CREATE_SELECTED != 0);
    let captured = Captured {
        updates: wire.updates,
        observer: wire.observer,
        objects,
        physics,
        create_selected,
        counts: WireCounts {
            owner_blocks: wire.owner_blocks,
            owner_packets: wire.owner_packets,
            observer_blocks: wire.observer_blocks,
            observer_packets: wire.observer_packets,
            object_replies,
            physics_events,
        },
    };
    expect_pin8_counts(&captured)?;
    Ok(captured)
}

/// The owner still gets two blocks in two packets. The observer gets those
/// two rez copies plus the full update `SelectPrim` sends before properties.
/// Property replies are the owner's first select, the observer's select and
/// the owner's select after the rename. Deduped files hide repeated bodies.
fn expect_pin8_counts(captured: &Captured) -> Result<(), String> {
    let counts = &captured.counts;
    if counts.owner_blocks != OWNER_BLOCKS || counts.owner_packets != OWNER_PACKETS {
        return Err(format!(
            "owner full updates: {} blocks in {} packets; expected {OWNER_BLOCKS} blocks in {OWNER_PACKETS} packets",
            counts.owner_blocks, counts.owner_packets
        ));
    }
    if counts.observer_blocks != OBSERVER_BLOCKS || counts.observer_packets != OBSERVER_PACKETS {
        return Err(format!(
            "observer full updates: {} blocks in {} packets; expected {OBSERVER_BLOCKS} blocks in {OBSERVER_PACKETS} packets",
            counts.observer_blocks, counts.observer_packets
        ));
    }
    if counts.object_replies != OBJECT_REPLIES {
        return Err(format!(
            "property replies: {}; expected {OBJECT_REPLIES}",
            counts.object_replies
        ));
    }
    if counts.physics_events != PHYSICS_EVENTS {
        return Err(format!(
            "physics events: {}; expected {PHYSICS_EVENTS}",
            counts.physics_events
        ));
    }
    Ok(())
}

/// `SelectPrim` sends the non-owner's full update, then `SendPropertiesToClient`.
/// The observer selects once, after the rez follow-up has already been sent.
fn observer_select_before_properties(
    udp: &[Record],
    local_id: u32,
    prim: Uuid,
) -> Result<(), String> {
    let observer: Uuid = crate::live::CHAT_USER
        .parse()
        .map_err(|_| "invalid harness observer")?;
    let mut selects = 0;
    let mut select_at = None;
    for (index, record) in udp.iter().enumerate() {
        if record.kind != Kind::UdpIn {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectSelect::ID || packet.resent() {
            continue;
        }
        let message = decode_original::<ObjectSelect>(&packet, &record.bytes)?;
        if message.agent_data.agent_id != observer {
            continue;
        }
        let block = only_block(&message.object_data, "ObjectSelect")?;
        if block.object_local_id != local_id {
            return Err("observer ObjectSelect is not the new prim".into());
        }
        selects += 1;
        select_at = Some(index);
    }
    if selects != 1 {
        return Err(format!(
            "expected one observer select of the new prim, found {selects}"
        ));
    }
    let select_at = select_at.ok_or("observer select was not recorded")?;
    let mut saw_update = false;
    for record in &udp[select_at + 1..] {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.resent() {
            continue;
        }
        if packet.id == ObjectUpdate::ID {
            let blocks = update_blocks(&packet, &record.bytes)?;
            if blocks
                .iter()
                .any(|block| block.full_id == prim && block.update_flags & YOU_OWNER == 0)
            {
                saw_update = true;
            }
        } else if packet.id == ObjectProperties::ID {
            let message = decode_original::<ObjectProperties>(&packet, &record.bytes)?;
            if message
                .object_data
                .iter()
                .any(|block| block.object_id == prim)
            {
                if !saw_update {
                    return Err(
                        "observer ObjectProperties arrived before the selecting full update".into(),
                    );
                }
                return Ok(());
            }
        }
    }
    Err("observer select produced no ObjectProperties".into())
}

fn object_add_at(udp: &[Record], owner: Uuid) -> Result<usize, String> {
    let mut found = None;
    for (index, record) in udp.iter().enumerate() {
        if record.kind != Kind::UdpIn {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectAdd::ID || packet.resent() {
            continue;
        }
        let message = decode_original::<ObjectAdd>(&packet, &record.bytes)?;
        if message.agent_data.agent_id != owner {
            continue;
        }
        let data = &message.object_data;
        if data.p_code != 9 || data.material != 3 || data.add_flags & CREATE_SELECTED == 0 {
            return Err("ObjectAdd is not a selected wood box".into());
        }
        if !axes_near(
            data.scale.x,
            data.scale.y,
            data.scale.z,
            [0.5, 0.5, 0.5],
            0.001,
        ) || !axes_near(
            data.ray_start.x,
            data.ray_start.y,
            data.ray_start.z,
            [128.0, 130.0, 22.0],
            0.001,
        ) || !axes_near(
            data.ray_end.x,
            data.ray_end.y,
            data.ray_end.z,
            [128.0, 130.0, 22.0],
            0.001,
        ) {
            return Err("ObjectAdd ray is not the default box placement".into());
        }
        if found.is_some() {
            return Err("the owner sent more than one ObjectAdd".into());
        }
        found = Some(index);
    }
    found.ok_or_else(|| "no ObjectAdd from the estate owner".into())
}

/// Full id and local id of the prim that first appears after `ObjectAdd`.
fn new_prim(udp: &[Record], add_at: usize) -> Result<(Uuid, u32), String> {
    let mut earlier = BTreeSet::new();
    for record in &udp[..add_at] {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectUpdate::ID || packet.resent() {
            continue;
        }
        let message = packet
            .decode::<ObjectUpdate>()
            .map_err(|error| error.to_string())?;
        for block in message.object_data {
            if block.p_code != 47 {
                earlier.insert(block.full_id);
            }
        }
    }
    let mut prim = None;
    for record in &udp[add_at + 1..] {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectUpdate::ID || packet.resent() {
            continue;
        }
        let blocks = update_blocks(&packet, &record.bytes)?;
        for block in blocks {
            if block.p_code == 47 || earlier.contains(&block.full_id) {
                continue;
            }
            match prim {
                Some((id, local)) if id == block.full_id && local == block.id => {}
                Some((id, _)) if id == block.full_id => {
                    return Err(format!("new prim {id} changed local id"));
                }
                Some((id, _)) => {
                    return Err(format!(
                        "two new prims after ObjectAdd: {id} and {}",
                        block.full_id
                    ));
                }
                None => {
                    let position = position_of(&block)?;
                    if !near(position, PLACE, 0.05)
                        || !axes_near(block.scale.x, block.scale.y, block.scale.z, [0.5; 3], 0.02)
                    {
                        return Err(format!(
                            "new prim {} is at {position:?} scale {:?}, expected {PLACE:?} scale 0.5",
                            block.full_id, block.scale
                        ));
                    }
                    if block.parent_id != 0 {
                        return Err("new prim has a parent".into());
                    }
                    prim = Some((block.full_id, block.id));
                }
            }
        }
    }
    prim.ok_or_else(|| "no new prim after ObjectAdd".into())
}

fn owner_blocks(udp: &[Record], add_at: usize, prim: Uuid) -> Result<OwnerWire, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let mut updates = Vec::new();
    let mut observer = Vec::new();
    let mut owner_blocks = 0;
    let mut owner_packets = 0;
    let mut observer_blocks = 0;
    let mut observer_packets = 0;
    for record in &udp[add_at + 1..] {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectUpdate::ID || packet.resent() {
            continue;
        }
        let blocks = update_blocks(&packet, &record.bytes)?;
        let mut owner_here = 0;
        let mut observer_here = 0;
        for block in blocks {
            if block.full_id != prim {
                continue;
            }
            let you_owner = block.update_flags & YOU_OWNER != 0;
            let bytes = alias_block(block, owner, prim)?;
            if you_owner {
                owner_here += 1;
                if updates.last() != Some(&bytes) {
                    updates.push(bytes);
                }
            } else {
                observer_here += 1;
                if observer.last() != Some(&bytes) {
                    observer.push(bytes);
                }
            }
        }
        if owner_here > 0 {
            owner_packets += 1;
            owner_blocks += owner_here;
        }
        if observer_here > 0 {
            observer_packets += 1;
            observer_blocks += observer_here;
        }
    }
    if updates.is_empty() {
        return Err("the owner received no full update for the new prim".into());
    }
    if observer.is_empty() {
        return Err("the observer received no full update for the new prim".into());
    }
    Ok(OwnerWire {
        updates,
        observer,
        owner_blocks,
        owner_packets,
        observer_blocks,
        observer_packets,
    })
}

fn property_bodies(
    udp: &[Record],
    owner: Uuid,
    prim: Uuid,
) -> Result<(Vec<Vec<u8>>, usize), String> {
    let mut objects = Vec::new();
    let mut replies = 0;
    for record in udp {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectProperties::ID || packet.resent() {
            continue;
        }
        let message = decode_original::<ObjectProperties>(&packet, &record.bytes)?;
        let ours = message
            .object_data
            .iter()
            .any(|block| block.object_id == prim);
        if !ours {
            continue;
        }
        if message.object_data.len() != 1 {
            return Err("ObjectProperties mixes the new prim with another object".into());
        }
        if body_bytes(&message) != packet.body {
            return Err(
                "unredacted ObjectProperties body differs from the captured payload".into(),
            );
        }
        let bytes = alias_properties(message, owner, prim)?;
        replies += 1;
        // The observer selects while the name is still `Object`. That body
        // matches the owner's first reply, so it is not a second file. A
        // body that differs is published.
        if objects.first() == Some(&bytes) {
            continue;
        }
        if objects.last() != Some(&bytes) {
            objects.push(bytes);
        }
    }
    if objects.len() < 2 {
        return Err(format!(
            "expected the default properties and the renamed properties, found {}",
            objects.len()
        ));
    }
    Ok((objects, replies))
}

fn expect_edits(udp: &[Record], owner: Uuid, local_id: u32) -> Result<(), String> {
    let mut names = 0;
    let mut descriptions = 0;
    let mut selects = 0;
    let mut deselects = 0;
    let mut deselect_at = None;
    for (index, record) in udp.iter().enumerate() {
        if record.kind != Kind::UdpIn {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.resent() {
            continue;
        }
        match packet.id {
            id if id == ObjectName::ID => {
                let message = decode_original::<ObjectName>(&packet, &record.bytes)?;
                if message.agent_data.agent_id != owner {
                    continue;
                }
                let block = only_block(&message.object_data, "ObjectName")?;
                if block.local_id != local_id || field_str(&block.name) != BOX_NAME {
                    return Err("ObjectName is not the new prim".into());
                }
                names += 1;
            }
            id if id == ObjectDescription::ID => {
                let message = decode_original::<ObjectDescription>(&packet, &record.bytes)?;
                if message.agent_data.agent_id != owner {
                    continue;
                }
                let block = only_block(&message.object_data, "ObjectDescription")?;
                if block.local_id != local_id || field_str(&block.description) != BOX_DESCRIPTION {
                    return Err("ObjectDescription is not the new prim".into());
                }
                descriptions += 1;
            }
            id if id == ObjectSelect::ID => {
                let message = decode_original::<ObjectSelect>(&packet, &record.bytes)?;
                if message.agent_data.agent_id != owner {
                    continue;
                }
                let block = only_block(&message.object_data, "ObjectSelect")?;
                if block.object_local_id != local_id {
                    return Err("ObjectSelect is not the new prim".into());
                }
                selects += 1;
            }
            id if id == ObjectDeselect::ID => {
                let message = decode_original::<ObjectDeselect>(&packet, &record.bytes)?;
                if message.agent_data.agent_id != owner {
                    continue;
                }
                let block = only_block(&message.object_data, "ObjectDeselect")?;
                if block.object_local_id != local_id {
                    return Err("ObjectDeselect is not the new prim".into());
                }
                deselects += 1;
                deselect_at = Some(index);
            }
            _ => {}
        }
    }
    if names != 1 || descriptions != 1 || selects != 2 || deselects != 1 {
        return Err(format!(
            "expected one name, one description, two selects and one deselect; found {names}, {descriptions}, {selects}, {deselects}"
        ));
    }
    let deselect_at = deselect_at.ok_or("deselect was not recorded")?;
    refuse_terse_after(udp, deselect_at, local_id)
}

fn refuse_terse_after(udp: &[Record], deselect_at: usize, local_id: u32) -> Result<(), String> {
    for record in &udp[deselect_at + 1..] {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ImprovedTerseObjectUpdate::ID || packet.resent() {
            continue;
        }
        let message = decode_original::<ImprovedTerseObjectUpdate>(&packet, &record.bytes)?;
        for block in message.object_data {
            let Some(raw) = block.data.get(..4) else {
                continue;
            };
            let Ok(bytes) = <[u8; 4]>::try_from(raw) else {
                continue;
            };
            if u32::from_le_bytes(bytes) == local_id {
                return Err("deselect of a still box queued a terse update".into());
            }
        }
    }
    Ok(())
}

fn update_blocks(packet: &IncomingPacket, bytes: &[u8]) -> Result<Vec<ObjectData>, String> {
    let message = decode_original::<ObjectUpdate>(packet, bytes)?;
    let mut reader = Reader::new(&packet.body);
    RegionData::decode(&mut reader).map_err(|error| error.to_string())?;
    let count = reader.u8().map_err(|error| error.to_string())?;
    if usize::from(count) != message.object_data.len() {
        return Err("ObjectUpdate block count changed".into());
    }
    let mut blocks = Vec::new();
    for expected in message.object_data {
        let start = packet.body.len() - reader.remaining();
        let block = ObjectData::decode(&mut reader).map_err(|error| error.to_string())?;
        let end = packet.body.len() - reader.remaining();
        let mut writer = Writer::new();
        block.encode(&mut writer);
        if writer.buf != packet.body[start..end] {
            return Err("decoded prim does not reproduce the C# block bytes".into());
        }
        let mut again = Writer::new();
        expected.encode(&mut again);
        if again.buf != writer.buf {
            return Err("ObjectUpdate block does not match the decoded message".into());
        }
        if block.p_code != 47 && (!packet.reliable() || packet.flags & PacketFlags::ZEROCODED == 0)
        {
            return Err("full prim update must be reliable and zero-coded".into());
        }
        blocks.push(block);
    }
    if reader.remaining() != 0 {
        return Err("trailing ObjectUpdate bytes".into());
    }
    Ok(blocks)
}

fn alias_block(mut block: ObjectData, owner: Uuid, prim: Uuid) -> Result<Vec<u8>, String> {
    block.id = 1;
    block.full_id = Uuid::from_u128(1);
    block.crc = 0;
    block.owner_id = alias_id(block.owner_id, owner, prim, "OwnerID")?;
    let mut writer = Writer::new();
    block.encode(&mut writer);
    Ok(writer.buf)
}

fn alias_properties(
    mut message: ObjectProperties,
    owner: Uuid,
    prim: Uuid,
) -> Result<Vec<u8>, String> {
    let block = &mut message.object_data[0];
    block.object_id = Uuid::from_u128(1);
    block.creation_date = 0;
    block.creator_id = alias_id(block.creator_id, owner, prim, "CreatorID")?;
    block.owner_id = alias_id(block.owner_id, owner, prim, "OwnerID")?;
    block.group_id = alias_id(block.group_id, owner, prim, "GroupID")?;
    block.item_id = alias_id(block.item_id, owner, prim, "ItemID")?;
    block.folder_id = alias_id(block.folder_id, owner, prim, "FolderID")?;
    block.from_task_id = alias_id(block.from_task_id, owner, prim, "FromTaskID")?;
    block.last_owner_id = alias_id(block.last_owner_id, owner, prim, "LastOwnerID")?;
    Ok(body_bytes(&message))
}

fn alias_id(id: Uuid, owner: Uuid, prim: Uuid, field: &str) -> Result<Uuid, String> {
    if id.is_nil() {
        Ok(id)
    } else if id == owner {
        Ok(Uuid::from_u128(100))
    } else if id == prim {
        Ok(Uuid::from_u128(1))
    } else {
        Err(format!(
            "{field} {id} is neither the owner nor the new prim"
        ))
    }
}

fn flags_of(bytes: &[u8]) -> u32 {
    // UpdateFlags sits after the fixed header. A missing flag still reports zero.
    let mut reader = Reader::new(bytes);
    let Ok(block) = ObjectData::decode(&mut reader) else {
        return 0;
    };
    block.update_flags
}

fn position_of(block: &ObjectData) -> Result<[f32; 3], String> {
    let data = &block.object_data;
    if data.len() != 60 {
        return Err(format!(
            "new prim motion is {} bytes, expected the 60-byte full update",
            data.len()
        ));
    }
    let mut position = [0.0; 3];
    for (index, slot) in position.iter_mut().enumerate() {
        let start = index * 4;
        let raw = <[u8; 4]>::try_from(&data[start..start + 4]).map_err(|_| "position")?;
        *slot = f32::from_le_bytes(raw);
    }
    Ok(position)
}

fn only_block<'a, T>(blocks: &'a [T], message: &str) -> Result<&'a T, String> {
    if blocks.len() == 1 {
        Ok(&blocks[0])
    } else {
        Err(format!("{message} has {} blocks", blocks.len()))
    }
}

fn body_bytes<M: Msg>(message: &M) -> Vec<u8> {
    let mut writer = Writer::new();
    message.encode_body(&mut writer);
    writer.buf
}

fn near(value: [f32; 3], expect: [f32; 3], epsilon: f32) -> bool {
    value
        .iter()
        .zip(expect)
        .all(|(left, right)| (left - right).abs() <= epsilon)
}

fn axes_near(x: f32, y: f32, z: f32, expect: [f32; 3], epsilon: f32) -> bool {
    near([x, y, z], expect, epsilon)
}

fn physics_bodies(http: &[Record], local_id: u32) -> Result<(Vec<Vec<u8>>, usize), String> {
    let mut stack = Vec::new();
    let mut bodies = Vec::new();
    let mut events = 0;
    for record in http {
        match record.kind {
            Kind::HttpRequest => {
                let message = Message::parse(&record.bytes)?;
                let poll = message.method == "POST"
                    && message.path.starts_with("/CE/")
                    && !probe(&record.bytes);
                stack.push(poll);
            }
            Kind::HttpResponse => {
                let poll = stack.pop().ok_or("event-queue response has no request")?;
                if !poll {
                    continue;
                }
                let message = Message::parse(&record.bytes)?;
                if message.status != Some(200) {
                    continue;
                }
                let text = message.text()?;
                for element in physics_elements(text.as_bytes())? {
                    let redacted = redact_local_id(element, local_id)?;
                    events += 1;
                    if bodies.last() != Some(&redacted) {
                        bodies.push(redacted);
                    }
                }
            }
            _ => {}
        }
    }
    if bodies.is_empty() {
        return Err("no ObjectPhysicsProperties event for the new prim".into());
    }
    Ok((bodies, events))
}

fn probe(bytes: &[u8]) -> bool {
    let needle = b"x-ferroan-probe";
    bytes
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn physics_elements(body: &[u8]) -> Result<Vec<&[u8]>, String> {
    let needle = b"<string>ObjectPhysicsProperties</string>";
    let mut elements = Vec::new();
    let mut from = 0;
    while let Some(at) = body[from..]
        .windows(needle.len())
        .position(|window| window == needle)
    {
        let start = body[..from + at]
            .windows(5)
            .rposition(|window| window == b"<map>")
            .ok_or("ObjectPhysicsProperties has no opening map")?;
        let end = map_end(body, start)?;
        elements.push(&body[start..end]);
        from = end;
    }
    Ok(elements)
}

fn map_end(body: &[u8], start: usize) -> Result<usize, String> {
    let mut index = start;
    let mut depth = 0i32;
    while index < body.len() {
        if body[index..].starts_with(b"<map>") {
            depth += 1;
            index += 5;
            continue;
        }
        if body[index..].starts_with(b"</map>") {
            depth -= 1;
            index += 6;
            if depth == 0 {
                return Ok(index);
            }
            continue;
        }
        index += 1;
    }
    Err("ObjectPhysicsProperties map does not close".into())
}

fn redact_local_id(xml: &[u8], local_id: u32) -> Result<Vec<u8>, String> {
    let needle = b"<key>LocalID</key>";
    let mut out = Vec::new();
    let mut rest = xml;
    let mut found = false;
    while let Some(at) = rest
        .windows(needle.len())
        .position(|window| window == needle)
    {
        let after = at + needle.len();
        out.extend_from_slice(&rest[..after]);
        rest = &rest[after..];
        let open = b"<integer>";
        let close = b"</integer>";
        if !rest.starts_with(open) {
            return Err("LocalID is not an integer element".into());
        }
        let Some(end) = rest.windows(close.len()).position(|window| window == close) else {
            return Err("LocalID integer does not close".into());
        };
        let digits = std::str::from_utf8(&rest[open.len()..end])
            .map_err(|_| "LocalID is not text")?
            .trim();
        let live: u32 = digits.parse().map_err(|_| "LocalID is not a number")?;
        if live != local_id {
            return Err(format!("physics LocalID {live} is not the new prim"));
        }
        out.extend_from_slice(open);
        out.extend_from_slice(b"1");
        out.extend_from_slice(close);
        rest = &rest[end + close.len()..];
        found = true;
    }
    if !found {
        return Err("ObjectPhysicsProperties has no LocalID".into());
    }
    out.extend_from_slice(rest);
    Ok(out)
}

fn write_all(dir: &Path, captured: &Captured) -> Result<(), String> {
    for (index, bytes) in captured.updates.iter().enumerate() {
        write(dir, &format!("update-{}.bin", index + 1), bytes)?;
    }
    for (index, bytes) in captured.observer.iter().enumerate() {
        write(dir, &format!("observer-{}.bin", index + 1), bytes)?;
    }
    for (index, bytes) in captured.objects.iter().enumerate() {
        write(dir, &format!("object-{}.bin", index + 1), bytes)?;
    }
    for (index, bytes) in captured.physics.iter().enumerate() {
        write(dir, &format!("physics-{}.xml", index + 1), bytes)?;
    }
    Ok(())
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    fs::write(dir.join(name), bytes).map_err(|error| error.to_string())
}

fn compare(dir: &Path, captured: &Captured) -> Result<(), String> {
    expect_pin8_counts(captured)?;
    let pairs = listed(captured);
    let mut expected = BTreeSet::new();
    for (name, bytes) in &pairs {
        let stored = fs::read(dir.join(name)).map_err(|_| format!("missing fixture {name}"))?;
        if stored != **bytes {
            return Err(format!("{name} differs from the Pin8 fixture"));
        }
        expected.insert(name.as_str());
    }
    for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name == "README.md" {
            continue;
        }
        if !expected.contains(name) {
            return Err(format!("fixture has extra {name}"));
        }
    }
    Ok(())
}

fn listed(captured: &Captured) -> Vec<(String, &Vec<u8>)> {
    let mut pairs = Vec::new();
    for (index, bytes) in captured.updates.iter().enumerate() {
        pairs.push((format!("update-{}.bin", index + 1), bytes));
    }
    for (index, bytes) in captured.observer.iter().enumerate() {
        pairs.push((format!("observer-{}.bin", index + 1), bytes));
    }
    for (index, bytes) in captured.objects.iter().enumerate() {
        pairs.push((format!("object-{}.bin", index + 1), bytes));
    }
    for (index, bytes) in captured.physics.iter().enumerate() {
        pairs.push((format!("physics-{}.xml", index + 1), bytes));
    }
    pairs
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pin8 `MultipleObjectUpdate` of a rezzed box: move, rotate, then scale.
//! Each published datagram is re-encoded before any identifier is replaced.
//! The terse file is the 44-byte `Data` field. Full-update files are
//! `ObjectData` blocks. The prim uuid, local id and CRC are aliased.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::improved_terse_object_update::ObjectData as TerseData;
use ferroan_protocol::msgs::object_update::ObjectData;
use ferroan_protocol::msgs::{
    ImprovedTerseObjectUpdate, MultipleObjectUpdate, ObjectAdd, ObjectDeselect, ObjectProperties,
    ObjectUpdate,
};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, Reader, Writer, parse_packet};
use uuid::Uuid;

use super::login_capture::{Message, bounded, object_cross::decode_original, records};

const LIMIT: u64 = 64 * 1024 * 1024;
const YOU_OWNER: u32 = 0x20;
const CREATE_SELECTED: u32 = 0x2;
const PLACE: [f32; 3] = [128.0, 130.0, 22.25];
const MOVED: [f32; 3] = [140.0, 130.0, 22.25];
const SCALED: [f32; 3] = [1.5, 0.5, 2.0];
const PRIM_TERSE_LEN: usize = 44;

struct Bodies {
    distinct: Vec<Vec<u8>>,
    packets: usize,
    /// Sequence-stream ids of the packets counted here. Capture records have no address.
    circuits: Vec<u32>,
}

impl Bodies {
    fn push_packet(&mut self) {
        self.packets += 1;
    }

    fn push_packet_on(&mut self, circuit: u32) {
        self.packets += 1;
        self.circuits.push(circuit);
    }

    fn push_body(&mut self, bytes: Vec<u8>) {
        if self.distinct.last() != Some(&bytes) {
            self.distinct.push(bytes);
        }
    }
}

struct Captured {
    terse: Bodies,
    rotate_owner: Bodies,
    rotate_observer: Bodies,
    scale_owner: Bodies,
    scale_observer: Bodies,
    /// Full updates of the prim between the move and the rotation.
    move_full: usize,
    /// Prim terse packets outside the move window.
    other_terse: usize,
    physics: usize,
    properties: usize,
    /// CRC of every rez full block, before the move. Both blocks share one value.
    rez_crcs: Vec<u32>,
    /// CRC of every rotation full block, before aliasing.
    rotate_crcs: Vec<u32>,
    /// CRC of every scale full block, before aliasing.
    scale_crcs: Vec<u32>,
}

pub(super) fn extract(root: &Path, ferroan: bool) -> Result<String, String> {
    let udp = read_capture(&bounded(&root.join("capture-udp.cap"), LIMIT)?)
        .map_err(|error| error.to_string())?;
    let http = records(&root.join("proxy-home.cap"))?;
    let captured = select(&udp, &http)?;
    if !ferroan {
        let dir = root.join("edit-transform");
        fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        write_all(&dir, &captured)?;
    }
    expect_shape(&captured)?;
    if ferroan {
        compare(&fixture_dir(), &captured)?;
        return Ok("edit-transform: the move, rotation and scale match the Pin8 fixture".into());
    }
    let dir = root.join("edit-transform");
    Ok(format!(
        "edit-transform: {} terse packets, rotate {}/{}, scale {}/{}; physics {}; properties {}; fixture in {}",
        captured.terse.packets,
        captured.rotate_owner.packets,
        captured.rotate_observer.packets,
        captured.scale_owner.packets,
        captured.scale_observer.packets,
        captured.physics,
        captured.properties,
        dir.display()
    ))
}

fn fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/edit-transform")
}

fn select(udp: &[Record], http: &[Record]) -> Result<Captured, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let add_at = object_add_at(udp, owner)?;
    let (prim, local_id) = new_prim(udp, add_at)?;
    let edits = edits_of(udp, owner, local_id)?;
    let deselect_at = deselect_at(udp, owner, local_id)?;
    if deselect_at > edits.position {
        return Err("deselect is after the move".into());
    }
    let mut terse = Bodies {
        distinct: Vec::new(),
        packets: 0,
        circuits: Vec::new(),
    };
    let mut rotate_owner = Bodies {
        distinct: Vec::new(),
        packets: 0,
        circuits: Vec::new(),
    };
    let mut rotate_observer = Bodies {
        distinct: Vec::new(),
        packets: 0,
        circuits: Vec::new(),
    };
    let mut scale_owner = Bodies {
        distinct: Vec::new(),
        packets: 0,
        circuits: Vec::new(),
    };
    let mut scale_observer = Bodies {
        distinct: Vec::new(),
        packets: 0,
        circuits: Vec::new(),
    };
    let mut move_full = 0;
    let mut other_terse = 0;
    let mut rez_crcs = Vec::new();
    let mut rotate_crcs = Vec::new();
    let mut scale_crcs = Vec::new();
    // Both circuits start at sequence 0. A packet joins the stream that expects
    // its sequence. Two streams waiting on the same sequence take the first.
    let mut streams = Vec::new();
    for (index, record) in udp.iter().enumerate() {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.resent() {
            continue;
        }
        let circuit = note_circuit(&mut streams, packet.sequence);
        if packet.id == ImprovedTerseObjectUpdate::ID {
            let Some(bytes) = terse_hit(&packet, &record.bytes, local_id)? else {
                continue;
            };
            if index > edits.position && index < edits.rotation {
                terse.push_packet_on(circuit);
                terse.push_body(bytes);
            } else {
                other_terse += 1;
            }
        } else if packet.id == ObjectUpdate::ID {
            let hits = full_hits(&packet, &record.bytes, prim, owner)?;
            if hits.is_empty() {
                continue;
            }
            if index < edits.position {
                rez_crcs.extend(hits.iter().map(|hit| hit.crc));
            } else if index > edits.position && index < edits.rotation {
                move_full += hits.len();
            } else if index > edits.rotation && index < edits.scale {
                rotate_crcs.extend(hits.iter().map(|hit| hit.crc));
                push_full(&mut rotate_owner, &mut rotate_observer, hits)?;
            } else if index > edits.scale {
                scale_crcs.extend(hits.iter().map(|hit| hit.crc));
                push_full(&mut scale_owner, &mut scale_observer, hits)?;
            }
        }
    }
    if streams.len() != 2 {
        return Err(format!(
            "outbound sequences formed {} circuits",
            streams.len()
        ));
    }
    let physics = physics_count(http, local_id)?;
    let properties = property_count(udp, prim)?;
    Ok(Captured {
        terse,
        rotate_owner,
        rotate_observer,
        scale_owner,
        scale_observer,
        move_full,
        other_terse,
        physics,
        properties,
        rez_crcs,
        rotate_crcs,
        scale_crcs,
    })
}

/// The next sequence each outbound circuit expects. Returns that circuit's index.
fn note_circuit(streams: &mut Vec<u32>, seq: u32) -> u32 {
    let mut waiting = streams
        .iter()
        .enumerate()
        .filter(|(_, next)| **next == seq)
        .map(|(index, _)| index);
    let index = if let Some(first) = waiting.next() {
        // Several streams can expect this sequence. The earliest one takes it.
        first
    } else {
        streams.push(seq);
        streams.len() - 1
    };
    streams[index] = seq.wrapping_add(1);
    u32::try_from(index).unwrap_or(u32::MAX)
}

struct Edits {
    position: usize,
    rotation: usize,
    scale: usize,
}

fn edits_of(udp: &[Record], owner: Uuid, local_id: u32) -> Result<Edits, String> {
    let mut found = Vec::new();
    for (index, record) in udp.iter().enumerate() {
        if record.kind != Kind::UdpIn {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != MultipleObjectUpdate::ID || packet.resent() {
            continue;
        }
        let message = decode_original::<MultipleObjectUpdate>(&packet, &record.bytes)?;
        if message.agent_data.agent_id != owner {
            return Err("another agent sent MultipleObjectUpdate".into());
        }
        if message.object_data.len() != 1 {
            return Err("MultipleObjectUpdate has more than one block".into());
        }
        let block = &message.object_data[0];
        if block.object_local_id != local_id {
            return Err("MultipleObjectUpdate names another prim".into());
        }
        if block.data.len() != 12 {
            return Err(format!(
                "MultipleObjectUpdate type {} has {} data bytes",
                block.type_,
                block.data.len()
            ));
        }
        let value = read_vec3(&block.data, 0)?;
        match block.type_ {
            1 if near(value, MOVED, 0.001) => {}
            2 if near(value, [0.0, 0.0, yaw_z()], 1.0e-6) => {}
            4 if near(value, SCALED, 0.001) => {}
            other => {
                return Err(format!(
                    "MultipleObjectUpdate type {other} value {value:?} is not the move, yaw or scale"
                ));
            }
        }
        found.push((index, block.type_));
    }
    if found.len() != 3 || found[0].1 != 1 || found[1].1 != 2 || found[2].1 != 4 {
        return Err(format!(
            "expected position, rotation and scale; found {found:?}"
        ));
    }
    Ok(Edits {
        position: found[0].0,
        rotation: found[1].0,
        scale: found[2].0,
    })
}

fn deselect_at(udp: &[Record], owner: Uuid, local_id: u32) -> Result<usize, String> {
    let mut found = None;
    for (index, record) in udp.iter().enumerate() {
        if record.kind != Kind::UdpIn {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectDeselect::ID || packet.resent() {
            continue;
        }
        let message = decode_original::<ObjectDeselect>(&packet, &record.bytes)?;
        if message.agent_data.agent_id != owner {
            continue;
        }
        if message.object_data.len() != 1 || message.object_data[0].object_local_id != local_id {
            return Err("ObjectDeselect is not the new prim".into());
        }
        if found.is_some() {
            return Err("the owner deselected the new prim twice".into());
        }
        found = Some(index);
    }
    found.ok_or_else(|| "the owner did not deselect the new prim".into())
}

fn terse_hit(
    packet: &IncomingPacket,
    bytes: &[u8],
    local_id: u32,
) -> Result<Option<Vec<u8>>, String> {
    let message = decode_original::<ImprovedTerseObjectUpdate>(packet, bytes)?;
    let mut reader = Reader::new(&packet.body);
    ferroan_protocol::msgs::improved_terse_object_update::RegionData::decode(&mut reader)
        .map_err(|error| error.to_string())?;
    let count = reader.u8().map_err(|error| error.to_string())?;
    if usize::from(count) != message.object_data.len() {
        return Err("terse block count changed".into());
    }
    let mut found = None;
    for expected in message.object_data {
        let start = packet.body.len() - reader.remaining();
        let block = TerseData::decode(&mut reader).map_err(|error| error.to_string())?;
        let end = packet.body.len() - reader.remaining();
        let mut writer = Writer::new();
        block.encode(&mut writer);
        if writer.buf != packet.body[start..end] {
            return Err("decoded terse block does not reproduce the captured bytes".into());
        }
        let mut again = Writer::new();
        expected.encode(&mut again);
        if again.buf != writer.buf {
            return Err("terse block does not match the decoded message".into());
        }
        let Some(id) = block.data.get(..4) else {
            continue;
        };
        let Ok(raw) = <[u8; 4]>::try_from(id) else {
            continue;
        };
        if u32::from_le_bytes(raw) != local_id {
            continue;
        }
        if block.data.len() != PRIM_TERSE_LEN || !block.texture_entry.is_empty() {
            return Err(format!(
                "prim terse data is {} bytes with {} texture bytes",
                block.data.len(),
                block.texture_entry.len()
            ));
        }
        let mut data = block.data;
        data[..4].copy_from_slice(&1u32.to_le_bytes());
        if found.is_some() {
            return Err("one terse packet lists the prim twice".into());
        }
        found = Some(data);
    }
    if reader.remaining() != 0 {
        return Err("trailing terse bytes".into());
    }
    Ok(found)
}

struct FullHit {
    you_owner: bool,
    bytes: Vec<u8>,
    crc: u32,
}

fn full_hits(
    packet: &IncomingPacket,
    bytes: &[u8],
    prim: Uuid,
    owner: Uuid,
) -> Result<Vec<FullHit>, String> {
    let blocks = update_blocks(packet, bytes)?;
    let mut hits = Vec::new();
    for block in blocks {
        if block.full_id != prim {
            continue;
        }
        let you_owner = block.update_flags & YOU_OWNER != 0;
        let crc = block.crc;
        hits.push(FullHit {
            you_owner,
            crc,
            bytes: alias_block(block, owner, prim)?,
        });
    }
    Ok(hits)
}

fn push_full(owner: &mut Bodies, observer: &mut Bodies, hits: Vec<FullHit>) -> Result<(), String> {
    let mut owner_here = 0;
    let mut observer_here = 0;
    for hit in hits {
        if hit.you_owner {
            owner_here += 1;
            owner.push_body(hit.bytes);
        } else {
            observer_here += 1;
            observer.push_body(hit.bytes);
        }
    }
    if owner_here > 0 {
        owner.push_packet();
    }
    if observer_here > 0 {
        observer.push_packet();
    }
    if owner_here > 1 || observer_here > 1 {
        return Err("one full packet lists the prim twice for the same viewer".into());
    }
    Ok(())
}

fn update_blocks(packet: &IncomingPacket, bytes: &[u8]) -> Result<Vec<ObjectData>, String> {
    let message = decode_original::<ObjectUpdate>(packet, bytes)?;
    let mut reader = Reader::new(&packet.body);
    ferroan_protocol::msgs::object_update::RegionData::decode(&mut reader)
        .map_err(|error| error.to_string())?;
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
            return Err("decoded prim does not reproduce the captured block bytes".into());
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

fn alias_id(id: Uuid, owner: Uuid, prim: Uuid, field: &str) -> Result<Uuid, String> {
    if id.is_nil() {
        Ok(id)
    } else if id == owner {
        Ok(Uuid::from_u128(100))
    } else if id == prim {
        Ok(Uuid::from_u128(1))
    } else {
        Err(format!(
            "{field} {id} is neither nil, the owner nor the new prim"
        ))
    }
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
        if !near(
            [data.scale.x, data.scale.y, data.scale.z],
            [0.5, 0.5, 0.5],
            0.001,
        ) || !near(
            [data.ray_start.x, data.ray_start.y, data.ray_start.z],
            [128.0, 130.0, 22.0],
            0.001,
        ) || !near(
            [data.ray_end.x, data.ray_end.y, data.ray_end.z],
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
                    let position = read_vec3(&block.object_data, 0)?;
                    if block.object_data.len() != 60
                        || !near(position, PLACE, 0.05)
                        || !near(
                            [block.scale.x, block.scale.y, block.scale.z],
                            [0.5; 3],
                            0.02,
                        )
                    {
                        return Err(format!(
                            "new prim {} is at {position:?} scale {:?}",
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

fn property_count(udp: &[Record], prim: Uuid) -> Result<usize, String> {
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
        if message
            .object_data
            .iter()
            .any(|block| block.object_id == prim)
        {
            replies += 1;
        }
    }
    Ok(replies)
}

fn physics_count(http: &[Record], local_id: u32) -> Result<usize, String> {
    let mut stack = Vec::new();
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
                    if local_id_in(element)? == local_id {
                        events += 1;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(events)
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

fn local_id_in(xml: &[u8]) -> Result<u32, String> {
    let needle = b"<key>LocalID</key><integer>";
    let Some(at) = xml
        .windows(needle.len())
        .position(|window| window == needle)
    else {
        return Err("ObjectPhysicsProperties has no LocalID".into());
    };
    let rest = &xml[at + needle.len()..];
    let close = b"</integer>";
    let Some(end) = rest.windows(close.len()).position(|window| window == close) else {
        return Err("LocalID integer does not close".into());
    };
    std::str::from_utf8(&rest[..end])
        .map_err(|_| "LocalID is not text".to_string())?
        .trim()
        .parse()
        .map_err(|_| "LocalID is not a number".to_string())
}

fn expect_shape(captured: &Captured) -> Result<(), String> {
    let mut problems = Vec::new();
    if captured.terse.packets != 2
        || captured.terse.distinct.len() != 1
        || captured.terse.circuits.len() != 2
        || captured.terse.circuits[0] == captured.terse.circuits[1]
    {
        problems.push(format!(
            "move terse: {} packets, {} bodies, circuits {:?}",
            captured.terse.packets,
            captured.terse.distinct.len(),
            captured.terse.circuits
        ));
    } else if let Err(error) = expect_terse(&captured.terse.distinct[0]) {
        problems.push(error);
    }
    expect_crcs(&mut problems, captured);
    expect_full(
        &mut problems,
        "rotate owner",
        &captured.rotate_owner,
        true,
        [0.5; 3],
    );
    expect_full(
        &mut problems,
        "rotate observer",
        &captured.rotate_observer,
        false,
        [0.5; 3],
    );
    expect_full(
        &mut problems,
        "scale owner",
        &captured.scale_owner,
        true,
        SCALED,
    );
    expect_full(
        &mut problems,
        "scale observer",
        &captured.scale_observer,
        false,
        SCALED,
    );
    if captured.move_full != 0 {
        problems.push(format!("move also sent {} full blocks", captured.move_full));
    }
    if captured.other_terse != 0 {
        problems.push(format!(
            "prim terse outside the move window: {}",
            captured.other_terse
        ));
    }
    if captured.physics != 0 || captured.properties != 0 {
        problems.push(format!(
            "physics {} properties {}",
            captured.physics, captured.properties
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

fn expect_crcs(problems: &mut Vec<String>, captured: &Captured) {
    if captured.rez_crcs.is_empty()
        || captured
            .rez_crcs
            .iter()
            .any(|crc| *crc != captured.rez_crcs[0])
    {
        problems.push(format!("rez crc {:?}", captured.rez_crcs));
        return;
    }
    let rez = captured.rez_crcs[0];
    let turn = rez.wrapping_add(2);
    if captured.rotate_crcs.is_empty() || captured.rotate_crcs.iter().any(|crc| *crc != turn) {
        problems.push(format!(
            "rotation crc {:?} expected {turn}",
            captured.rotate_crcs
        ));
    }
    let scale = turn.wrapping_add(1);
    if captured.scale_crcs.is_empty() || captured.scale_crcs.iter().any(|crc| *crc != scale) {
        problems.push(format!(
            "scale crc {:?} expected {scale}",
            captured.scale_crcs
        ));
    }
}

fn expect_terse(data: &[u8]) -> Result<(), String> {
    if data.len() != PRIM_TERSE_LEN || data[..4] != 1u32.to_le_bytes() {
        return Err(format!("aliased terse is {} bytes", data.len()));
    }
    if data[4] != 0 || data[5] != 0 {
        return Err(format!("terse attach {} avatar {}", data[4], data[5]));
    }
    let position = read_vec3(data, 6)?;
    if !near(position, MOVED, 0.05) {
        return Err(format!("terse position {position:?}"));
    }
    Ok(())
}

fn expect_full(
    problems: &mut Vec<String>,
    name: &str,
    bodies: &Bodies,
    owner: bool,
    scale: [f32; 3],
) {
    if bodies.packets != 1 || bodies.distinct.len() != 1 {
        problems.push(format!(
            "{name}: {} packets, {} bodies",
            bodies.packets,
            bodies.distinct.len()
        ));
        return;
    }
    if let Err(error) = expect_block(&bodies.distinct[0], owner, scale) {
        problems.push(format!("{name}: {error}"));
    }
}

fn expect_block(bytes: &[u8], owner: bool, scale: [f32; 3]) -> Result<(), String> {
    let mut reader = Reader::new(bytes);
    let block = ObjectData::decode(&mut reader).map_err(|error| error.to_string())?;
    if reader.remaining() != 0 {
        return Err("aliased block has trailing bytes".into());
    }
    let you_owner = block.update_flags & YOU_OWNER != 0;
    if you_owner != owner || block.update_flags & CREATE_SELECTED != 0 {
        return Err(format!("flags {:#x}", block.update_flags));
    }
    if block.object_data.len() != 60 {
        return Err(format!("motion is {} bytes", block.object_data.len()));
    }
    let position = read_vec3(&block.object_data, 0)?;
    let packed = read_vec3(&block.object_data, 36)?;
    if !near(position, MOVED, 0.05)
        || !near([block.scale.x, block.scale.y, block.scale.z], scale, 0.02)
        || !near(packed, [0.0, 0.0, yaw_z()], 1.0e-3)
    {
        return Err(format!(
            "position {position:?} scale {:?} packed {packed:?}",
            block.scale
        ));
    }
    Ok(())
}

fn write_all(dir: &Path, captured: &Captured) -> Result<(), String> {
    write_one(dir, "move-terse", &captured.terse)?;
    write_one(dir, "rotate-owner", &captured.rotate_owner)?;
    write_one(dir, "rotate-observer", &captured.rotate_observer)?;
    write_one(dir, "scale-owner", &captured.scale_owner)?;
    write_one(dir, "scale-observer", &captured.scale_observer)?;
    Ok(())
}

fn write_one(dir: &Path, name: &str, bodies: &Bodies) -> Result<(), String> {
    if bodies.distinct.len() == 1 {
        return write(dir, &format!("{name}.bin"), &bodies.distinct[0]);
    }
    for (index, bytes) in bodies.distinct.iter().enumerate() {
        write(dir, &format!("{name}-{}.bin", index + 1), bytes)?;
    }
    Ok(())
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    fs::write(dir.join(name), bytes).map_err(|error| error.to_string())
}

fn compare(dir: &Path, captured: &Captured) -> Result<(), String> {
    let pairs = [
        ("move-terse.bin", captured.terse.distinct.first()),
        ("rotate-owner.bin", captured.rotate_owner.distinct.first()),
        (
            "rotate-observer.bin",
            captured.rotate_observer.distinct.first(),
        ),
        ("scale-owner.bin", captured.scale_owner.distinct.first()),
        (
            "scale-observer.bin",
            captured.scale_observer.distinct.first(),
        ),
    ];
    let mut expected = BTreeSet::new();
    for (name, bytes) in pairs {
        let Some(bytes) = bytes else {
            return Err(format!("missing {name}"));
        };
        let stored = fs::read(dir.join(name)).map_err(|_| format!("missing fixture {name}"))?;
        if stored != *bytes {
            return Err(format!("{name} differs from the Pin8 fixture"));
        }
        expected.insert(name);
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

fn yaw_z() -> f32 {
    std::f32::consts::FRAC_PI_4.sin()
}

fn read_vec3(data: &[u8], offset: usize) -> Result<[f32; 3], String> {
    Ok([
        f32_at(data, offset)?,
        f32_at(data, offset + 4)?,
        f32_at(data, offset + 8)?,
    ])
}

fn f32_at(data: &[u8], offset: usize) -> Result<f32, String> {
    let raw = data
        .get(offset..offset + 4)
        .ok_or("short vector in the captured block")?;
    let bytes = <[u8; 4]>::try_from(raw).map_err(|_| "short vector in the captured block")?;
    Ok(f32::from_le_bytes(bytes))
}

fn near(value: [f32; 3], expect: [f32; 3], epsilon: f32) -> bool {
    value
        .iter()
        .zip(expect)
        .all(|(left, right)| (left - right).abs() <= epsilon)
}

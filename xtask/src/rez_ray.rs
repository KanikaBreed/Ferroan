// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A ground ray and a scene-trace ray, each with the owner's two full updates
//! and the observer's block. The coincident anchor is not published. Repeated
//! sends are counted before a repeated body is dropped.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::{
    ObjectAdd, ObjectUpdate,
    object_update::{ObjectData, RegionData},
};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, Reader, Writer, parse_packet};
use uuid::Uuid;

use super::login_capture::{bounded, object_cross::decode_original, records};

const LIMIT: u64 = 64 * 1024 * 1024;
const YOU_OWNER: u32 = 0x20;
const CREATE_SELECTED: u32 = 0x2;
const GROUND_START: [f32; 3] = [210.0, 50.0, 40.0];
const GROUND_END: [f32; 3] = [210.0, 50.0, 22.0];
const GROUND_AT: [f32; 3] = [210.0, 50.0, 22.25];
const ANCHOR_AT: [f32; 3] = [200.0, 40.0, 22.0];
const ANCHOR_PLACED: [f32; 3] = [200.0, 40.0, 22.25];
const TRACE_START: [f32; 3] = [200.0, 40.0, 40.0];
const TRACE_END: [f32; 3] = [200.0, 40.0, 10.0];
const TRACE_AT: [f32; 3] = [200.0, 40.0, 22.5];
const TRACE_TARGET: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);

struct Wire {
    updates: Vec<Vec<u8>>,
    observer: Vec<u8>,
}

struct Captured {
    ground: Wire,
    trace: Wire,
}

pub(super) fn extract(root: &Path, ferroan: bool) -> Result<String, String> {
    let udp = read_capture(&bounded(&root.join("capture-udp.cap"), LIMIT)?)
        .map_err(|error| error.to_string())?;
    let _ = records(&root.join("proxy-home.cap"))?;
    let captured = select(&udp)?;
    if ferroan {
        compare(&fixture_dir(), &captured)?;
        return Ok("rez-ray: the ground ray and the prim hit match the Pin8 fixture".into());
    }
    let dir = root.join("rez-ray");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    write_pair(&dir, "ground", &captured.ground)?;
    write_pair(&dir, "trace", &captured.trace)?;
    Ok(format!(
        "rez-ray: ground {} update, trace {} update; fixture in {}",
        captured.ground.updates.len(),
        captured.trace.updates.len(),
        dir.display()
    ))
}

fn fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/rez-ray")
}

fn select(udp: &[Record]) -> Result<Captured, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let adds = object_adds(udp, owner)?;
    let ground = prim_at(udp, adds.ground, GROUND_AT, "ground")?;
    let _anchor = prim_at(udp, adds.anchor, ANCHOR_PLACED, "anchor")?;
    let trace = prim_at(udp, adds.trace, TRACE_AT, "traced prim")?;
    if ground.0 == trace.0 {
        return Err("the ground prim and the traced prim are the same object".into());
    }
    let ground_wire = blocks_for(udp, adds.ground, ground.0, owner, 1)?;
    let trace_wire = blocks_for(udp, adds.trace, trace.0, owner, 2)?;
    expect_flags(&ground_wire, "ground")?;
    expect_flags(&trace_wire, "traced prim")?;
    Ok(Captured {
        ground: ground_wire,
        trace: trace_wire,
    })
}

struct Adds {
    ground: usize,
    anchor: usize,
    trace: usize,
}

fn object_adds(udp: &[Record], owner: Uuid) -> Result<Adds, String> {
    let mut ground = None;
    let mut anchor = None;
    let mut trace = None;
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
        ) {
            return Err("ObjectAdd scale is not 0.5".into());
        }
        let start = [data.ray_start.x, data.ray_start.y, data.ray_start.z];
        let end = [data.ray_end.x, data.ray_end.y, data.ray_end.z];
        let slot = if data.ray_target_id.is_nil()
            && !near(start, end, 0.001)
            && near(start, GROUND_START, 0.001)
            && near(end, GROUND_END, 0.001)
        {
            &mut ground
        } else if data.ray_target_id.is_nil()
            && near(start, end, 0.001)
            && near(end, ANCHOR_AT, 0.001)
        {
            &mut anchor
        } else if data.ray_target_id == TRACE_TARGET
            && near(start, TRACE_START, 0.001)
            && near(end, TRACE_END, 0.001)
        {
            &mut trace
        } else {
            return Err(format!(
                "ObjectAdd ray {start:?} -> {end:?} target {} is not the ground, the anchor or the trace",
                data.ray_target_id
            ));
        };
        if slot.is_some() {
            return Err("the owner sent two ObjectAdds for the same ray".into());
        }
        *slot = Some(index);
    }
    let (Some(ground), Some(anchor), Some(trace)) = (ground, anchor, trace) else {
        return Err("the owner did not send the ground, anchor and trace ObjectAdd".into());
    };
    if !(ground < anchor && anchor < trace) {
        return Err("ObjectAdd order is not ground, then anchor, then trace".into());
    }
    Ok(Adds {
        ground,
        anchor,
        trace,
    })
}

/// Full id and local id of the new prim that appears at `place` after `add_at`.
fn prim_at(
    udp: &[Record],
    add_at: usize,
    place: [f32; 3],
    label: &str,
) -> Result<(Uuid, u32), String> {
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
        for block in update_blocks(&packet, &record.bytes)? {
            if block.p_code == 47 || earlier.contains(&block.full_id) {
                continue;
            }
            let position = position_of(&block)?;
            if !near(position, place, 0.02)
                || !axes_near(block.scale.x, block.scale.y, block.scale.z, [0.5; 3], 0.02)
            {
                continue;
            }
            if block.parent_id != 0 {
                return Err(format!("the {label} has a parent"));
            }
            match prim {
                Some((id, local)) if id == block.full_id && local == block.id => {}
                Some((id, _)) if id == block.full_id => {
                    return Err(format!("the {label} {id} changed local id"));
                }
                Some((id, _)) => {
                    return Err(format!(
                        "two prims at the {label}: {id} and {}",
                        block.full_id
                    ));
                }
                None => prim = Some((block.full_id, block.id)),
            }
        }
    }
    prim.ok_or_else(|| format!("no {label} prim at {place:?}"))
}

fn blocks_for(
    udp: &[Record],
    add_at: usize,
    prim: Uuid,
    owner: Uuid,
    published: u128,
) -> Result<Wire, String> {
    let mut updates = Vec::new();
    let mut observer_body = None;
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
        let mut owner_here = 0;
        let mut observer_here = 0;
        for block in update_blocks(&packet, &record.bytes)? {
            if block.full_id != prim {
                continue;
            }
            let you_owner = block.update_flags & YOU_OWNER != 0;
            let bytes = alias_block(block, owner, prim, published)?;
            if you_owner {
                owner_here += 1;
                if updates.last() != Some(&bytes) {
                    updates.push(bytes);
                }
            } else {
                observer_here += 1;
                match &observer_body {
                    Some(existing) if existing != &bytes => {
                        return Err("observer full updates for one prim differ".into());
                    }
                    Some(_) => {}
                    None => observer_body = Some(bytes),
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
    if owner_blocks != 2 || owner_packets != 2 {
        return Err(format!(
            "owner full updates: {owner_blocks} blocks in {owner_packets} packets; Pin8 sends 2 blocks in 2 packets"
        ));
    }
    if observer_blocks != 2 || observer_packets != 2 {
        return Err(format!(
            "observer full updates: {observer_blocks} blocks in {observer_packets} packets; Pin8 sends 2 blocks in 2 packets"
        ));
    }
    let Some(observer) = observer_body else {
        return Err("the observer received no full update".into());
    };
    Ok(Wire { updates, observer })
}

fn expect_flags(wire: &Wire, label: &str) -> Result<(), String> {
    if wire.updates.len() != 2 {
        return Err(format!(
            "the {label} published {} owner bodies; the two sends differ by CreateSelected",
            wire.updates.len()
        ));
    }
    if flags_of(&wire.updates[0]) & CREATE_SELECTED == 0 {
        return Err(format!(
            "the {label} owner's first block has no CreateSelected"
        ));
    }
    if flags_of(&wire.updates[1]) & CREATE_SELECTED != 0 {
        return Err(format!(
            "the {label} owner's second block still has CreateSelected"
        ));
    }
    let observer = flags_of(&wire.observer);
    if observer & (CREATE_SELECTED | YOU_OWNER) != 0 {
        return Err(format!(
            "the {label} observer block carries YouOwner or CreateSelected"
        ));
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

fn alias_block(
    mut block: ObjectData,
    owner: Uuid,
    prim: Uuid,
    published: u128,
) -> Result<Vec<u8>, String> {
    block.id = 1;
    block.full_id = Uuid::from_u128(published);
    block.crc = 0;
    block.owner_id = alias_id(block.owner_id, owner, prim, published)?;
    let mut writer = Writer::new();
    block.encode(&mut writer);
    Ok(writer.buf)
}

fn alias_id(id: Uuid, owner: Uuid, prim: Uuid, published: u128) -> Result<Uuid, String> {
    if id.is_nil() {
        Ok(id)
    } else if id == owner {
        Ok(Uuid::from_u128(100))
    } else if id == prim {
        Ok(Uuid::from_u128(published))
    } else {
        Err(format!("{id} is neither the owner nor this prim"))
    }
}

fn flags_of(bytes: &[u8]) -> u32 {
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
            "prim motion is {} bytes, expected the 60-byte full update",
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

fn near(value: [f32; 3], expect: [f32; 3], epsilon: f32) -> bool {
    value
        .iter()
        .zip(expect)
        .all(|(left, right)| (left - right).abs() <= epsilon)
}

fn axes_near(x: f32, y: f32, z: f32, expect: [f32; 3], epsilon: f32) -> bool {
    near([x, y, z], expect, epsilon)
}

fn write_pair(dir: &Path, name: &str, wire: &Wire) -> Result<(), String> {
    for (index, bytes) in wire.updates.iter().enumerate() {
        write(dir, &format!("{name}-update-{}.bin", index + 1), bytes)?;
    }
    write(dir, &format!("{name}-observer-1.bin"), &wire.observer)
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    fs::write(dir.join(name), bytes).map_err(|error| error.to_string())
}

fn compare(dir: &Path, captured: &Captured) -> Result<(), String> {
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
    for (name, wire) in [("ground", &captured.ground), ("trace", &captured.trace)] {
        for (index, bytes) in wire.updates.iter().enumerate() {
            pairs.push((format!("{name}-update-{}.bin", index + 1), bytes));
        }
        pairs.push((format!("{name}-observer-1.bin"), &wire.observer));
    }
    pairs
}

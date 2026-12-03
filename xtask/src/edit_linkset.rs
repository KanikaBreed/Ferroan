// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pin9 edits of the stored two-part linkset. Each published datagram is
//! re-encoded before any identifier is replaced. Terse files are the 44-byte
//! `Data` field. Scale files are `ObjectData` blocks. Local ids, the part
//! uuids, the parent id and the CRC are aliased.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::improved_terse_object_update::ObjectData as TerseData;
use ferroan_protocol::msgs::object_update::ObjectData;
use ferroan_protocol::msgs::{ImprovedTerseObjectUpdate, MultipleObjectUpdate, ObjectUpdate};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, Reader, Writer, parse_packet};
use uuid::Uuid;

use super::login_capture::{bounded, object_cross::decode_original};

const LIMIT: u64 = 64 * 1024 * 1024;
const YOU_OWNER: u32 = 0x20;
const PRIM_TERSE_LEN: usize = 44;
const ROOT_UUID: &str = "65000000-0000-4000-8000-000000000001";
const CHILD_UUID: &str = "65000000-0000-4000-8000-000000000002";
const CHILD_MOVED: [f32; 3] = [3.0, 2.0, 0.5];
const GROUP_MOVED: [f32; 3] = [140.0, 128.0, 40.0];
const GROUP_SCALE: [f32; 3] = [1.0, 1.0, 1.0];
const CHILD_SCALED: [f32; 3] = [1.5, 1.5, 1.5];
const CHILD_OFFSET_SCALED: [f32; 3] = [6.0, 4.0, 1.0];

struct Shot {
    bodies: Vec<Vec<u8>>,
    packets: usize,
    circuits: Vec<u32>,
}

impl Shot {
    fn new() -> Self {
        Self {
            bodies: Vec::new(),
            packets: 0,
            circuits: Vec::new(),
        }
    }

    fn packet(&mut self, circuit: u32) {
        self.packets += 1;
        self.circuits.push(circuit);
    }

    fn body(&mut self, bytes: Vec<u8>) {
        if !self.bodies.iter().any(|have| have == &bytes) {
            self.bodies.push(bytes);
        }
    }

    fn one(&self) -> Option<&Vec<u8>> {
        if self.bodies.len() == 1 {
            self.bodies.first()
        } else {
            None
        }
    }
}

struct Window {
    terse_root: Shot,
    terse_child: Shot,
    full_root_owner: Shot,
    full_root_observer: Shot,
    full_child_owner: Shot,
    full_child_observer: Shot,
}

impl Window {
    fn new() -> Self {
        Self {
            terse_root: Shot::new(),
            terse_child: Shot::new(),
            full_root_owner: Shot::new(),
            full_root_observer: Shot::new(),
            full_child_owner: Shot::new(),
            full_child_observer: Shot::new(),
        }
    }
}

struct Captured {
    child_position: Window,
    child_rotation: Window,
    group_move: Window,
    group_rotation: Window,
    group_scale: Window,
}

struct Parts {
    root_id: Uuid,
    child_id: Uuid,
    root_local: u32,
    child_local: u32,
}

struct Edits {
    child_position: usize,
    child_rotation: usize,
    group_move: usize,
    group_rotation: usize,
    group_scale: usize,
}

pub(super) fn extract(root: &Path, ferroan: bool) -> Result<String, String> {
    let udp = read_capture(&bounded(&root.join("capture-udp.cap"), LIMIT)?)
        .map_err(|error| error.to_string())?;
    let captured = select(&udp)?;
    expect_shape(&captured)?;
    if !ferroan {
        let dir = root.join("edit-linkset");
        fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        write_all(&dir, &captured)?;
        return Ok(format!(
            "edit-linkset: child terse, group terse and scale full updates; scale child terse {}; fixture in {}",
            captured.group_scale.terse_child.packets,
            dir.display()
        ));
    }
    compare(&fixture_dir(), &captured)?;
    Ok("edit-linkset: the child and group edits match the Pin9 fixture".into())
}

fn fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/edit-linkset")
}

fn select(udp: &[Record]) -> Result<Captured, String> {
    let parts = parts_of(udp)?;
    let edits = edits_of(udp, &parts)?;
    let mut child_position = Window::new();
    let mut child_rotation = Window::new();
    let mut group_move = Window::new();
    let mut group_rotation = Window::new();
    let mut group_scale = Window::new();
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
        let window = if index > edits.child_position && index < edits.child_rotation {
            &mut child_position
        } else if index > edits.child_rotation && index < edits.group_move {
            &mut child_rotation
        } else if index > edits.group_move && index < edits.group_rotation {
            &mut group_move
        } else if index > edits.group_rotation && index < edits.group_scale {
            &mut group_rotation
        } else if index > edits.group_scale {
            &mut group_scale
        } else {
            continue;
        };
        if packet.id == ImprovedTerseObjectUpdate::ID {
            take_terse(window, &packet, &record.bytes, &parts, circuit)?;
        } else if packet.id == ObjectUpdate::ID {
            take_full(window, &packet, &record.bytes, &parts)?;
        }
    }
    if streams.len() != 2 {
        return Err(format!(
            "outbound sequences formed {} circuits",
            streams.len()
        ));
    }
    Ok(Captured {
        child_position,
        child_rotation,
        group_move,
        group_rotation,
        group_scale,
    })
}

fn note_circuit(streams: &mut Vec<u32>, seq: u32) -> u32 {
    let mut waiting = streams
        .iter()
        .enumerate()
        .filter(|(_, next)| **next == seq)
        .map(|(index, _)| index);
    let index = if let Some(first) = waiting.next() {
        first
    } else {
        streams.push(seq);
        streams.len() - 1
    };
    streams[index] = seq.wrapping_add(1);
    u32::try_from(index).unwrap_or(u32::MAX)
}

fn parts_of(udp: &[Record]) -> Result<Parts, String> {
    let root_id = parse_id(ROOT_UUID)?;
    let child_id = parse_id(CHILD_UUID)?;
    let root_local = local_of(udp, root_id)?;
    let child_local = local_of(udp, child_id)?;
    if root_local == child_local {
        return Err("the root and the child share a local id".into());
    }
    Ok(Parts {
        root_id,
        child_id,
        root_local,
        child_local,
    })
}

fn local_of(udp: &[Record], part: Uuid) -> Result<u32, String> {
    let mut found = None;
    for record in udp {
        if record.kind != Kind::UdpOut {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if packet.id != ObjectUpdate::ID || packet.resent() {
            continue;
        }
        let message = decode_original::<ObjectUpdate>(&packet, &record.bytes)?;
        for block in message.object_data {
            if block.full_id != part {
                continue;
            }
            match found {
                Some(id) if id == block.id => {}
                Some(id) => {
                    return Err(format!(
                        "part {part} changed local id from {id} to {}",
                        block.id
                    ));
                }
                None => found = Some(block.id),
            }
        }
    }
    found.ok_or_else(|| format!("part {part} was not in an ObjectUpdate"))
}

fn edits_of(udp: &[Record], parts: &Parts) -> Result<Edits, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let yaw = yaw_z();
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
        if block.data.len() != 12 {
            return Err(format!(
                "MultipleObjectUpdate type {} has {} data bytes",
                block.type_,
                block.data.len()
            ));
        }
        let value = read_vec3(&block.data, 0)?;
        let expect = match (block.object_local_id, block.type_) {
            (id, 1) if id == parts.child_local && near(value, CHILD_MOVED, 0.001) => 1u8,
            (id, 2) if id == parts.child_local && near(value, [0.0, 0.0, yaw], 1.0e-6) => 2,
            (id, 9) if id == parts.root_local && near(value, GROUP_MOVED, 0.001) => 9,
            (id, 0x0A) if id == parts.root_local && near(value, [0.0, 0.0, yaw], 1.0e-6) => 0x0A,
            (id, 0x1C) if id == parts.root_local && near(value, GROUP_SCALE, 0.001) => 0x1C,
            _ => {
                return Err(format!(
                    "MultipleObjectUpdate local {} type {} value {value:?} is not one of the five edits",
                    block.object_local_id, block.type_
                ));
            }
        };
        found.push((index, expect));
    }
    if found.len() != 5
        || found[0].1 != 1
        || found[1].1 != 2
        || found[2].1 != 9
        || found[3].1 != 0x0A
        || found[4].1 != 0x1C
    {
        return Err(format!("expected the five linkset edits; found {found:?}"));
    }
    Ok(Edits {
        child_position: found[0].0,
        child_rotation: found[1].0,
        group_move: found[2].0,
        group_rotation: found[3].0,
        group_scale: found[4].0,
    })
}

fn take_terse(
    window: &mut Window,
    packet: &IncomingPacket,
    bytes: &[u8],
    parts: &Parts,
    circuit: u32,
) -> Result<(), String> {
    let message = decode_original::<ImprovedTerseObjectUpdate>(packet, bytes)?;
    let mut reader = Reader::new(&packet.body);
    ferroan_protocol::msgs::improved_terse_object_update::RegionData::decode(&mut reader)
        .map_err(|error| error.to_string())?;
    let count = reader.u8().map_err(|error| error.to_string())?;
    if usize::from(count) != message.object_data.len() {
        return Err("terse block count changed".into());
    }
    let mut root = false;
    let mut child = false;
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
        let local = u32::from_le_bytes(raw);
        let alias = if local == parts.root_local {
            1u32
        } else if local == parts.child_local {
            2
        } else {
            continue;
        };
        if block.data.len() != PRIM_TERSE_LEN || !block.texture_entry.is_empty() {
            return Err(format!(
                "linkset terse data is {} bytes with {} texture bytes",
                block.data.len(),
                block.texture_entry.len()
            ));
        }
        let mut data = block.data;
        data[..4].copy_from_slice(&alias.to_le_bytes());
        if alias == 1 {
            root = true;
            window.terse_root.body(data);
        } else {
            child = true;
            window.terse_child.body(data);
        }
    }
    if reader.remaining() != 0 {
        return Err("trailing terse bytes".into());
    }
    if root {
        window.terse_root.packet(circuit);
    }
    if child {
        window.terse_child.packet(circuit);
    }
    Ok(())
}

fn take_full(
    window: &mut Window,
    packet: &IncomingPacket,
    bytes: &[u8],
    parts: &Parts,
) -> Result<(), String> {
    let message = decode_original::<ObjectUpdate>(packet, bytes)?;
    let mut reader = Reader::new(&packet.body);
    ferroan_protocol::msgs::object_update::RegionData::decode(&mut reader)
        .map_err(|error| error.to_string())?;
    let count = reader.u8().map_err(|error| error.to_string())?;
    if usize::from(count) != message.object_data.len() {
        return Err("ObjectUpdate block count changed".into());
    }
    let mut root_owner = false;
    let mut root_observer = false;
    let mut child_owner = false;
    let mut child_observer = false;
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
        if block.full_id != parts.root_id && block.full_id != parts.child_id {
            continue;
        }
        if !packet.reliable() || packet.flags & PacketFlags::ZEROCODED == 0 {
            return Err("full linkset update must be reliable and zero-coded".into());
        }
        let root = block.full_id == parts.root_id;
        let you_owner = block.update_flags & YOU_OWNER != 0;
        let bytes = alias_block(block, parts, root)?;
        if root && you_owner {
            root_owner = true;
            window.full_root_owner.body(bytes);
        } else if root {
            root_observer = true;
            window.full_root_observer.body(bytes);
        } else if you_owner {
            child_owner = true;
            window.full_child_owner.body(bytes);
        } else {
            child_observer = true;
            window.full_child_observer.body(bytes);
        }
    }
    if reader.remaining() != 0 {
        return Err("trailing ObjectUpdate bytes".into());
    }
    if root_owner {
        window.full_root_owner.packet(0);
    }
    if root_observer {
        window.full_root_observer.packet(0);
    }
    if child_owner {
        window.full_child_owner.packet(0);
    }
    if child_observer {
        window.full_child_observer.packet(0);
    }
    Ok(())
}

fn alias_block(mut block: ObjectData, parts: &Parts, root: bool) -> Result<Vec<u8>, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    block.id = if root { 1 } else { 2 };
    block.full_id = Uuid::from_u128(block.id.into());
    block.crc = 0;
    if block.parent_id == 0 {
        if !root {
            return Err("the child full update has no parent".into());
        }
    } else if block.parent_id == parts.root_local {
        block.parent_id = 1;
    } else {
        return Err(format!(
            "parent {} is neither zero nor the root",
            block.parent_id
        ));
    }
    block.owner_id = alias_id(block.owner_id, owner, parts)?;
    let mut writer = Writer::new();
    block.encode(&mut writer);
    Ok(writer.buf)
}

fn alias_id(id: Uuid, owner: Uuid, parts: &Parts) -> Result<Uuid, String> {
    if id.is_nil() {
        Ok(id)
    } else if id == owner {
        Ok(Uuid::from_u128(100))
    } else if id == parts.root_id {
        Ok(Uuid::from_u128(1))
    } else if id == parts.child_id {
        Ok(Uuid::from_u128(2))
    } else {
        Err(format!(
            "OwnerID {id} is neither nil, the owner nor a linkset part"
        ))
    }
}

fn expect_shape(captured: &Captured) -> Result<(), String> {
    let mut problems = Vec::new();
    expect_terse(
        &mut problems,
        "child position",
        &captured.child_position.terse_child,
        2,
        CHILD_MOVED,
        false,
    );
    expect_quiet(
        &mut problems,
        "child position",
        &captured.child_position,
        false,
    );
    expect_terse(
        &mut problems,
        "child rotation",
        &captured.child_rotation.terse_child,
        2,
        CHILD_MOVED,
        true,
    );
    expect_quiet(
        &mut problems,
        "child rotation",
        &captured.child_rotation,
        false,
    );
    expect_terse(
        &mut problems,
        "group move root",
        &captured.group_move.terse_root,
        1,
        GROUP_MOVED,
        false,
    );
    expect_terse(
        &mut problems,
        "group move child",
        &captured.group_move.terse_child,
        2,
        CHILD_MOVED,
        true,
    );
    expect_quiet(&mut problems, "group move", &captured.group_move, true);
    expect_terse(
        &mut problems,
        "group rotation",
        &captured.group_rotation.terse_root,
        1,
        GROUP_MOVED,
        true,
    );
    expect_quiet(
        &mut problems,
        "group rotation",
        &captured.group_rotation,
        false,
    );
    if captured.group_rotation.terse_child.packets != 0 {
        problems.push(format!(
            "group rotation also sent {} child terse packets",
            captured.group_rotation.terse_child.packets
        ));
    }
    expect_scale(
        &mut problems,
        "scale root owner",
        &captured.group_scale.full_root_owner,
        true,
        true,
    );
    expect_scale(
        &mut problems,
        "scale root observer",
        &captured.group_scale.full_root_observer,
        false,
        true,
    );
    expect_scale(
        &mut problems,
        "scale child owner",
        &captured.group_scale.full_child_owner,
        true,
        false,
    );
    expect_scale(
        &mut problems,
        "scale child observer",
        &captured.group_scale.full_child_observer,
        false,
        false,
    );
    if captured.group_scale.terse_root.packets != 0 {
        problems.push(format!(
            "group scale also sent {} root terse packets",
            captured.group_scale.terse_root.packets
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// A terse-only window has no full update of either part. `keep_child` leaves
/// the child terse for a separate check.
fn expect_quiet(problems: &mut Vec<String>, name: &str, window: &Window, keep_child: bool) {
    let fulls = window.full_root_owner.packets
        + window.full_root_observer.packets
        + window.full_child_owner.packets
        + window.full_child_observer.packets;
    if fulls != 0 {
        problems.push(format!("{name} also sent {fulls} full blocks"));
    }
    if !keep_child && window.terse_root.packets != 0 && name.starts_with("child") {
        problems.push(format!(
            "{name} also sent {} root terse packets",
            window.terse_root.packets
        ));
    }
    if !keep_child && name.starts_with("child") {
        return;
    }
    if !keep_child && window.terse_child.packets != 0 {
        problems.push(format!(
            "{name} also sent {} child terse packets",
            window.terse_child.packets
        ));
    }
}

fn expect_terse(
    problems: &mut Vec<String>,
    name: &str,
    shot: &Shot,
    alias: u32,
    position: [f32; 3],
    turned: bool,
) {
    if shot.bodies.len() != 1 || shot.packets < 2 || distinct_circuits(&shot.circuits) != 2 {
        problems.push(format!(
            "{name}: {} bodies, {} packets, circuits {:?}",
            shot.bodies.len(),
            shot.packets,
            shot.circuits
        ));
        return;
    }
    let Some(data) = shot.one() else {
        return;
    };
    if let Err(error) = check_terse(data, alias, position, turned) {
        problems.push(format!("{name}: {error}"));
    }
}

fn check_terse(data: &[u8], alias: u32, position: [f32; 3], turned: bool) -> Result<(), String> {
    if data.len() != PRIM_TERSE_LEN || data[..4] != alias.to_le_bytes() {
        return Err(format!("aliased terse is {} bytes", data.len()));
    }
    if data[4] != 0 || data[5] != 0 {
        return Err(format!("terse attach {} avatar {}", data[4], data[5]));
    }
    let place = read_vec3(data, 6)?;
    if !near(place, position, 0.05) {
        return Err(format!("terse position {place:?}"));
    }
    let rotation = terse_rotation(data)?;
    let yaw = yaw_z();
    let turned_ok = near(rotation, [0.0, 0.0, yaw], 0.01);
    if turned != turned_ok {
        return Err(format!("terse rotation {rotation:?}"));
    }
    Ok(())
}

fn expect_scale(problems: &mut Vec<String>, name: &str, shot: &Shot, owner: bool, root: bool) {
    if shot.bodies.len() != 1 || shot.packets == 0 {
        problems.push(format!(
            "{name}: {} bodies, {} packets",
            shot.bodies.len(),
            shot.packets
        ));
        return;
    }
    let Some(bytes) = shot.one() else {
        return;
    };
    if let Err(error) = check_scale(bytes, owner, root) {
        problems.push(format!("{name}: {error}"));
    }
}

fn check_scale(bytes: &[u8], owner: bool, root: bool) -> Result<(), String> {
    let mut reader = Reader::new(bytes);
    let block = ObjectData::decode(&mut reader).map_err(|error| error.to_string())?;
    if reader.remaining() != 0 {
        return Err("aliased block has trailing bytes".into());
    }
    let you_owner = block.update_flags & YOU_OWNER != 0;
    if you_owner != owner {
        return Err(format!("flags {:#x}", block.update_flags));
    }
    if block.object_data.len() != 60 {
        return Err(format!("motion is {} bytes", block.object_data.len()));
    }
    let position = read_vec3(&block.object_data, 0)?;
    let packed = read_vec3(&block.object_data, 36)?;
    let scale = [block.scale.x, block.scale.y, block.scale.z];
    let (expect_pos, expect_scale, parent) = if root {
        (GROUP_MOVED, GROUP_SCALE, 0)
    } else {
        (CHILD_OFFSET_SCALED, CHILD_SCALED, 1)
    };
    if !near(position, expect_pos, 0.05)
        || !near(scale, expect_scale, 0.02)
        || !near(packed, [0.0, 0.0, yaw_z()], 1.0e-3)
        || block.parent_id != parent
        || block.id != if root { 1 } else { 2 }
    {
        return Err(format!(
            "position {position:?} scale {scale:?} packed {packed:?} parent {} id {}",
            block.parent_id, block.id
        ));
    }
    Ok(())
}

fn distinct_circuits(circuits: &[u32]) -> usize {
    let mut seen = BTreeSet::new();
    for circuit in circuits {
        seen.insert(*circuit);
    }
    seen.len()
}

fn write_all(dir: &Path, captured: &Captured) -> Result<(), String> {
    write(
        dir,
        "child-position.bin",
        captured.child_position.terse_child.one(),
    )?;
    write(
        dir,
        "child-rotation.bin",
        captured.child_rotation.terse_child.one(),
    )?;
    write(
        dir,
        "group-move-root.bin",
        captured.group_move.terse_root.one(),
    )?;
    write(
        dir,
        "group-move-child.bin",
        captured.group_move.terse_child.one(),
    )?;
    write(
        dir,
        "group-rotation.bin",
        captured.group_rotation.terse_root.one(),
    )?;
    write(
        dir,
        "scale-root-owner.bin",
        captured.group_scale.full_root_owner.one(),
    )?;
    write(
        dir,
        "scale-root-observer.bin",
        captured.group_scale.full_root_observer.one(),
    )?;
    write(
        dir,
        "scale-child-owner.bin",
        captured.group_scale.full_child_owner.one(),
    )?;
    write(
        dir,
        "scale-child-observer.bin",
        captured.group_scale.full_child_observer.one(),
    )?;
    Ok(())
}

fn write(dir: &Path, name: &str, bytes: Option<&Vec<u8>>) -> Result<(), String> {
    let Some(bytes) = bytes else {
        return Err(format!("missing {name}"));
    };
    fs::write(dir.join(name), bytes).map_err(|error| error.to_string())
}

fn compare(dir: &Path, captured: &Captured) -> Result<(), String> {
    let pairs = [
        (
            "child-position.bin",
            captured.child_position.terse_child.one(),
        ),
        (
            "child-rotation.bin",
            captured.child_rotation.terse_child.one(),
        ),
        ("group-move-root.bin", captured.group_move.terse_root.one()),
        (
            "group-move-child.bin",
            captured.group_move.terse_child.one(),
        ),
        (
            "group-rotation.bin",
            captured.group_rotation.terse_root.one(),
        ),
        (
            "scale-root-owner.bin",
            captured.group_scale.full_root_owner.one(),
        ),
        (
            "scale-root-observer.bin",
            captured.group_scale.full_root_observer.one(),
        ),
        (
            "scale-child-owner.bin",
            captured.group_scale.full_child_owner.one(),
        ),
        (
            "scale-child-observer.bin",
            captured.group_scale.full_child_observer.one(),
        ),
    ];
    let mut expected = BTreeSet::new();
    for (name, bytes) in pairs {
        let Some(bytes) = bytes else {
            return Err(format!("missing {name}"));
        };
        let stored = fs::read(dir.join(name)).map_err(|_| format!("missing fixture {name}"))?;
        if stored != *bytes {
            return Err(format!("{name} differs from the Pin9 fixture"));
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

fn terse_rotation(data: &[u8]) -> Result<[f32; 3], String> {
    Ok([
        unit_u16(data, 30)?,
        unit_u16(data, 32)?,
        unit_u16(data, 34)?,
    ])
}

fn unit_u16(data: &[u8], offset: usize) -> Result<f32, String> {
    let raw = data.get(offset..offset + 2).ok_or("short terse rotation")?;
    let bytes = <[u8; 2]>::try_from(raw).map_err(|_| "short terse rotation")?;
    let encoded = u16::from_le_bytes(bytes);
    Ok(((f64::from(encoded) - 32767.0) / 32767.5) as f32)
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

fn parse_id(text: &str) -> Result<Uuid, String> {
    Uuid::parse_str(text).map_err(|_| format!("stored uuid {text}"))
}

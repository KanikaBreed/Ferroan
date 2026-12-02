// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Compressed `ObjectData` blocks from Pin8 `CreateCompressedUpdateBlockZC`.
//! Re-encode each captured block before replacing identifiers. Full
//! `ObjectUpdate` prims stay in the identity check and are not published.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use ferroan_bot::scenario::COMPRESSED_STORE_PARTS;
use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::{
    ObjectUpdate, ObjectUpdateCompressed, object_update::ObjectData as FullObjectData,
    object_update_compressed::ObjectData,
};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, Reader, Writer, parse_packet};
use serde_json::json;
use uuid::Uuid;

const HAS_PARENT: u32 = 0x20;
const HAS_ANGULAR_VELOCITY: u32 = 0x80;
const GRASS: u8 = 95;
const NEW_TREE: u8 = 111;
const TREE: u8 = 255;

pub(super) enum Captured {
    Full(Box<FullObjectData>),
    Compressed(ObjectData),
}

pub(super) fn extract(run: &Path, ferroan: bool) -> Result<String, String> {
    let bytes = super::login_capture::bounded(&run.join("capture-udp.cap"), 64 * 1024 * 1024)?;
    let records = read_capture(&bytes).map_err(|e| e.to_string())?;
    let parts = captured_blocks(&records, COMPRESSED_STORE_PARTS)?;
    let roots = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(super::prim_capture::stored_roots(
            &run.join("home/OpenSim.db"),
        ))?;
    if roots.len() != COMPRESSED_STORE_PARTS {
        return Err(format!(
            "expected {COMPRESSED_STORE_PARTS} stored parts, found {}",
            roots.len()
        ));
    }
    if ferroan {
        compare_fixture(parts, &roots)
    } else {
        write_fixture(&run.join("prim-compressed"), parts, &roots)
    }
}

pub(super) fn captured_blocks(
    records: &[Record],
    limit: usize,
) -> Result<BTreeMap<Uuid, Captured>, String> {
    let mut parts = BTreeMap::<Uuid, Captured>::new();
    for record in records.iter().filter(|record| record.kind == Kind::UdpOut) {
        let packet = parse_packet(&record.bytes).map_err(|e| e.to_string())?;
        if packet.id == ObjectUpdateCompressed::ID {
            read_compressed(&packet, &mut parts, limit)?;
        } else if packet.id == ObjectUpdate::ID {
            read_full(&packet, &mut parts, limit)?;
        }
    }
    if !parts
        .values()
        .any(|part| matches!(part, Captured::Compressed(_)))
    {
        return Err("capture contains no compressed prim updates".into());
    }
    Ok(parts)
}

fn read_compressed(
    packet: &IncomingPacket,
    parts: &mut BTreeMap<Uuid, Captured>,
    limit: usize,
) -> Result<(), String> {
    require_reliable_zerocoded(packet, "compressed prim update")?;
    let mut reader = Reader::new(&packet.body);
    ferroan_protocol::msgs::object_update_compressed::RegionData::decode(&mut reader)
        .map_err(|e| e.to_string())?;
    let count = reader.u8().map_err(|e| e.to_string())?;
    for _ in 0..count {
        let start = packet.body.len() - reader.remaining();
        let block = ObjectData::decode(&mut reader).map_err(|e| e.to_string())?;
        let end = packet.body.len() - reader.remaining();
        let mut writer = Writer::new();
        block.encode(&mut writer);
        if writer.buf != packet.body[start..end] {
            return Err("decoded compressed prim does not reproduce the C# block bytes".into());
        }
        let id = uuid_at(&block.data, 0)?;
        match parts.get(&id) {
            Some(Captured::Compressed(previous)) => {
                let mut first = Writer::new();
                previous.encode(&mut first);
                if first.buf != writer.buf {
                    return Err(format!("different compressed blocks for {id}"));
                }
            }
            Some(Captured::Full(_)) => {
                return Err(format!("prim {id} arrived as both full and compressed"));
            }
            None => {
                if parts.len() == limit {
                    return Err("capture contains unexpected prims".into());
                }
                parts.insert(id, Captured::Compressed(block));
            }
        }
    }
    if reader.remaining() != 0 {
        return Err("trailing ObjectUpdateCompressed bytes".into());
    }
    Ok(())
}

fn read_full(
    packet: &IncomingPacket,
    parts: &mut BTreeMap<Uuid, Captured>,
    limit: usize,
) -> Result<(), String> {
    let mut reader = Reader::new(&packet.body);
    ferroan_protocol::msgs::object_update::RegionData::decode(&mut reader)
        .map_err(|e| e.to_string())?;
    let count = reader.u8().map_err(|e| e.to_string())?;
    let mut saw_prim = false;
    for _ in 0..count {
        let start = packet.body.len() - reader.remaining();
        let block = FullObjectData::decode(&mut reader).map_err(|e| e.to_string())?;
        let end = packet.body.len() - reader.remaining();
        if block.p_code == 47 {
            continue;
        }
        saw_prim = true;
        let mut writer = Writer::new();
        block.encode(&mut writer);
        if writer.buf != packet.body[start..end] {
            return Err("decoded full prim does not reproduce the C# block bytes".into());
        }
        let id = block.full_id;
        match parts.get(&id) {
            Some(Captured::Full(previous)) => {
                let mut first = Writer::new();
                previous.encode(&mut first);
                if first.buf != writer.buf {
                    return Err(format!("different full blocks for {id}"));
                }
            }
            Some(Captured::Compressed(_)) => {
                return Err(format!("prim {id} arrived as both full and compressed"));
            }
            None => {
                if parts.len() == limit {
                    return Err("capture contains unexpected prims".into());
                }
                parts.insert(id, Captured::Full(Box::new(block)));
            }
        }
    }
    if saw_prim {
        require_reliable_zerocoded(packet, "full prim update")?;
    }
    if reader.remaining() != 0 {
        return Err("trailing ObjectUpdate bytes".into());
    }
    Ok(())
}

fn require_reliable_zerocoded(packet: &IncomingPacket, name: &str) -> Result<(), String> {
    if !packet.reliable() || packet.flags & PacketFlags::ZEROCODED == 0 {
        return Err(format!("{name} must be reliable and zero-coded"));
    }
    Ok(())
}

fn check_identity(
    parts: &BTreeMap<Uuid, Captured>,
    roots: &BTreeMap<Uuid, Uuid>,
) -> Result<(), String> {
    if roots.is_empty() || !parts.keys().eq(roots.keys()) {
        return Err("captured prim UUIDs differ from the stored prims".into());
    }
    let mut locals = BTreeMap::new();
    for (uuid, part) in parts {
        let (local_id, parent_id) = match part {
            Captured::Full(block) => (block.id, block.parent_id),
            Captured::Compressed(block) => (read_local(&block.data)?, read_parent(&block.data)?),
        };
        if local_id == 0 || locals.insert(local_id, *uuid).is_some() {
            return Err(format!("zero or repeated local ID for {uuid}"));
        }
        let root = roots[uuid];
        let expected = if root == *uuid {
            0
        } else {
            match &parts[&root] {
                Captured::Full(block) => block.id,
                Captured::Compressed(block) => read_local(&block.data)?,
            }
        };
        if parent_id != expected {
            return Err(format!("incorrect parent local ID for {uuid}"));
        }
    }
    Ok(())
}

pub(super) fn aliases_of(parts: &BTreeMap<Uuid, Captured>) -> BTreeMap<Uuid, u32> {
    parts
        .keys()
        .enumerate()
        .map(|(index, id)| (*id, index as u32 + 1))
        .collect()
}

pub(super) fn compare_fixture(
    parts: BTreeMap<Uuid, Captured>,
    roots: &BTreeMap<Uuid, Uuid>,
) -> Result<String, String> {
    check_identity(&parts, roots)?;
    let aliases = aliases_of(&parts);
    let fixture = crate::repo_root().join("fixtures/prim-compressed");
    let map: serde_json::Value = serde_json::from_slice(
        &fs::read(fixture.join("map.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let mut expected = BTreeMap::new();
    for entry in map["parts"].as_array().ok_or("fixture map has no parts")? {
        let store: Uuid = entry["store_uuid"]
            .as_str()
            .ok_or("fixture part has no store uuid")?
            .parse()
            .map_err(|error: uuid::Error| error.to_string())?;
        let file = entry["block"]
            .as_str()
            .ok_or("fixture part has no block")?
            .to_string();
        expected.insert(store, file);
    }
    let mut compressed = 0usize;
    for (uuid, part) in &parts {
        let Captured::Compressed(block) = part else {
            continue;
        };
        compressed += 1;
        let file = expected
            .remove(uuid)
            .ok_or_else(|| format!("no fixture block for {uuid}"))?;
        let parent_alias = if read_parent(&block.data)? == 0 {
            0
        } else {
            aliases[&roots[uuid]]
        };
        let mut data = block.data.clone();
        redact(&mut data, aliases[uuid], parent_alias, owner)?;
        let redacted = ObjectData {
            update_flags: block.update_flags,
            data,
        };
        let mut writer = Writer::new();
        redacted.encode(&mut writer);
        let stored = fs::read(fixture.join(&file)).map_err(|error| error.to_string())?;
        if writer.buf != stored {
            return Err(format!("compressed block for {uuid} differs from {file}"));
        }
    }
    if !expected.is_empty() {
        return Err(format!(
            "fixture blocks were not in the capture: {}",
            expected.len()
        ));
    }
    let full = parts.len() - compressed;
    Ok(format!(
        "prim-compressed: {compressed} compressed blocks and {full} full blocks match the Pin8 fixture"
    ))
}

fn write_fixture(
    dir: &Path,
    parts: BTreeMap<Uuid, Captured>,
    roots: &BTreeMap<Uuid, Uuid>,
) -> Result<String, String> {
    check_identity(&parts, roots)?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let aliases = aliases_of(&parts);
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let mut map = Vec::new();
    let mut compressed = 0usize;
    for (uuid, part) in &parts {
        let Captured::Compressed(block) = part else {
            continue;
        };
        compressed += 1;
        let alias = aliases[uuid];
        let mut data = block.data.clone();
        let parent_alias = if read_parent(&data)? == 0 {
            0
        } else {
            aliases[&roots[uuid]]
        };
        redact(&mut data, alias, parent_alias, owner)?;
        let redacted = ObjectData {
            update_flags: block.update_flags,
            data,
        };
        let file = format!("part-{alias}.bin");
        let mut writer = Writer::new();
        redacted.encode(&mut writer);
        fs::write(dir.join(&file), &writer.buf).map_err(|e| e.to_string())?;
        map.push(json!({
            "store_uuid": uuid.to_string(),
            "store_root_uuid": roots[uuid].to_string(),
            "capture_uuid": Uuid::from_u128(u128::from(alias)).to_string(),
            "block": file,
        }));
    }
    let map = json!({
        "owner": {"store_uuid": owner.to_string(), "capture_uuid": Uuid::from_u128(100).to_string()},
        "parts": map,
    });
    let json = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
    fs::write(dir.join("map.json"), format!("{json}\n")).map_err(|e| e.to_string())?;
    let full = parts.len() - compressed;
    Ok(format!(
        "prim-compressed: {compressed} C# compressed blocks and {full} full blocks, unique local IDs and matching parent links; fixture in {}",
        dir.display()
    ))
}

fn uuid_at(data: &[u8], at: usize) -> Result<Uuid, String> {
    let bytes = data
        .get(at..at + 16)
        .ok_or("compressed block is shorter than a UUID")?;
    Uuid::from_slice(bytes).map_err(|error| error.to_string())
}

fn read_local(data: &[u8]) -> Result<u32, String> {
    read_u32(data, 16)
}

fn read_parent(data: &[u8]) -> Result<u32, String> {
    let flags = read_u32(data, 64)?;
    if flags & HAS_PARENT == 0 {
        return Ok(0);
    }
    let mut at = 84;
    if flags & HAS_ANGULAR_VELOCITY != 0 {
        at += 12;
    }
    read_u32(data, at)
}

fn read_u32(data: &[u8], at: usize) -> Result<u32, String> {
    let bytes: [u8; 4] = data
        .get(at..at + 4)
        .ok_or("compressed block is shorter than a field")?
        .try_into()
        .map_err(|_| "compressed block is shorter than a field")?;
    Ok(u32::from_le_bytes(bytes))
}

fn redact(data: &mut [u8], alias: u32, parent_alias: u32, owner: Uuid) -> Result<(), String> {
    let pcode = *data
        .get(20)
        .ok_or("compressed block is shorter than its pcode")?;
    data.get_mut(..16)
        .ok_or("compressed block is shorter than its UUID")?
        .copy_from_slice(Uuid::from_u128(u128::from(alias)).as_bytes());
    data.get_mut(16..20)
        .ok_or("compressed block is shorter than its local ID")?
        .copy_from_slice(&alias.to_le_bytes());
    if matches!(pcode, GRASS | NEW_TREE | TREE) {
        if data.len() != 113 {
            return Err(format!(
                "vegetation compressed block is {} bytes",
                data.len()
            ));
        }
        return Ok(());
    }
    let found = uuid_at(data, 68)?;
    if found == owner {
        data.get_mut(68..84)
            .ok_or("compressed block is shorter than its owner")?
            .copy_from_slice(Uuid::from_u128(100).as_bytes());
    } else if !found.is_nil() {
        return Err("unexpected owner in the compressed capture".into());
    }
    if read_parent(data)? != 0 {
        let mut at = 84;
        if read_u32(data, 64)? & HAS_ANGULAR_VELOCITY != 0 {
            at += 12;
        }
        data.get_mut(at..at + 4)
            .ok_or("compressed block is shorter than its parent")?
            .copy_from_slice(&parent_alias.to_le_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn published_blocks_round_trip_and_keep_alias_order() {
        let fixture = crate::repo_root().join("fixtures/prim-compressed");
        let map: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("map.json")).unwrap()).unwrap();
        assert_eq!(map["owner"]["store_uuid"], crate::live::ESTATE_OWNER);
        assert_eq!(
            map["owner"]["capture_uuid"],
            Uuid::from_u128(100).to_string()
        );
        let parts = map["parts"].as_array().unwrap();
        // The animated mesh root stays a full update and is not published.
        assert_eq!(parts.len(), COMPRESSED_STORE_PARTS - 1);
        let mut locals = BTreeSet::new();
        for entry in parts {
            let alias: Uuid = entry["capture_uuid"].as_str().unwrap().parse().unwrap();
            let bytes = fs::read(fixture.join(entry["block"].as_str().unwrap())).unwrap();
            let mut reader = Reader::new(&bytes);
            let block = ObjectData::decode(&mut reader).unwrap();
            assert_eq!(reader.remaining(), 0);
            let mut writer = Writer::new();
            block.encode(&mut writer);
            assert_eq!(writer.buf, bytes);
            assert_eq!(Uuid::from_slice(&block.data[..16]).unwrap(), alias);
            let local = u32::from_le_bytes(block.data[16..20].try_into().unwrap());
            assert_eq!(u128::from(local), alias.as_u128());
            assert!(locals.insert(local));
            let pcode = block.data[20];
            if matches!(pcode, GRASS | NEW_TREE | TREE) {
                assert_eq!(block.data.len(), 113);
            }
        }
    }
}

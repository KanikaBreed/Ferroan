// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ObjectUpdateCached` probes and the `RequestMultipleObjects` miss path.
//! A probe's CRC is the CRC inside that part's compressed reply. The replies
//! are the blocks already published for `CreateCompressedUpdateBlockZC`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use ferroan_bot::scenario::{COMPRESSED_STORE_PARTS, PROBE_STORE_PARTS};
use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::{
    ObjectUpdate, ObjectUpdateCached, ObjectUpdateCompressed, RequestMultipleObjects,
    object_update::ObjectData as FullObjectData, object_update_cached,
};
use ferroan_protocol::{Msg, PacketFlags, Reader, Writer, parse_packet};
use ferroan_scene::{ObjectStoreKind, open_objects};
use serde_json::json;
use uuid::Uuid;

use super::prim_compressed::{Captured, captured_blocks, compare_fixture};

/// `PrimFlags.Physics` at Pin9. `UsesPhysics` is this bit on the root.
const PHYSICS: u32 = 1;
/// One probe record is the local id, the CRC and the client flags.
const PROBE_RECORD_LEN: usize = 12;
/// Disposable part inserted by `fixtures/prim-probes/physical.sql`.
const PHYSICAL_ROOT: &str = "65000000-0000-4000-8000-00000000000c";

struct Seen {
    raw: [u8; PROBE_RECORD_LEN],
    crc: u32,
    at: usize,
}

struct StoredPart {
    root: Uuid,
    flags: u32,
}

struct Traffic {
    probes: BTreeMap<u32, Seen>,
    requests: BTreeMap<u32, usize>,
    compressed: BTreeMap<u32, usize>,
    full: BTreeMap<u32, usize>,
}

pub(super) fn extract(run: &Path, ferroan: bool) -> Result<String, String> {
    let bytes = super::login_capture::bounded(&run.join("capture-udp.cap"), 64 * 1024 * 1024)?;
    let records = read_capture(&bytes).map_err(|error| error.to_string())?;
    let traffic = read_traffic(&records)?;
    let parts = captured_blocks(&records, PROBE_STORE_PARTS)?;
    let stored = stored_parts(&run.join("home/OpenSim.db"))?;
    if stored.len() != PROBE_STORE_PARTS {
        return Err(format!(
            "expected {PROBE_STORE_PARTS} stored parts, found {}",
            stored.len()
        ));
    }
    let roots: BTreeMap<Uuid, Uuid> = stored.iter().map(|(id, part)| (*id, part.root)).collect();
    let locals = local_ids(&parts)?;
    check_traffic(&traffic, &parts, &locals)?;
    let aliases = aliases_of_locals(&locals);
    let physical = redacted_physical(&stored, &parts, &traffic, &locals, &aliases)?;
    let compressed = compare_fixture(parts, &roots)?;
    let probes = if ferroan {
        compare_probes(&traffic, &locals, &roots, &aliases)?
    } else {
        write_probes(
            &run.join("prim-probes"),
            &traffic,
            &locals,
            &roots,
            &aliases,
        )?
    };
    let physical = if ferroan {
        compare_physical(&physical)?
    } else {
        let alias = *aliases
            .get(&physical_uuid()?)
            .ok_or("the physical root has no alias")?;
        write_physical(&run.join("prim-probes"), &physical, alias)?
    };
    Ok(format!("{probes}\n{physical}\n{compressed}"))
}

fn stored_parts(db: &Path) -> Result<BTreeMap<Uuid, StoredPart>, String> {
    let region = crate::live::REGION_UUID
        .parse()
        .map_err(|_| "invalid harness region")?;
    let groups = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(open_objects(
            &format!("Data Source={};Version=3", db.display()),
            region,
            ObjectStoreKind::Sqlite,
        ))
        .map_err(|error| error.to_string())?;
    let mut roots = BTreeMap::new();
    for group in groups {
        let root = group.parts.first().ok_or("empty linkset")?.uuid;
        for part in group.parts {
            roots.insert(
                part.uuid,
                StoredPart {
                    root,
                    flags: part.flags,
                },
            );
        }
    }
    Ok(roots)
}

fn local_ids(parts: &BTreeMap<Uuid, Captured>) -> Result<BTreeMap<u32, Uuid>, String> {
    let mut locals = BTreeMap::new();
    for (uuid, part) in parts {
        let id = match part {
            Captured::Full(block) => block.id,
            Captured::Compressed(block) => local_id(&block.data)?,
        };
        if id == 0 || locals.insert(id, *uuid).is_some() {
            return Err(format!("zero or repeated local id for {uuid}"));
        }
    }
    Ok(locals)
}

fn local_id(data: &[u8]) -> Result<u32, String> {
    let bytes = data
        .get(16..20)
        .ok_or("compressed block is shorter than its local id")?;
    Ok(u32::from_le_bytes(bytes.try_into().map_err(
        |_| "compressed block is shorter than its local id",
    )?))
}

fn aliases_of_locals(locals: &BTreeMap<u32, Uuid>) -> BTreeMap<Uuid, u32> {
    let mut parts = BTreeMap::new();
    for uuid in locals.values() {
        parts.insert(*uuid, ());
    }
    parts
        .keys()
        .enumerate()
        .map(|(index, id)| (*id, index as u32 + 1))
        .collect()
}

fn compressed_crc(data: &[u8]) -> Result<u32, String> {
    let bytes = data
        .get(22..26)
        .ok_or("compressed block is shorter than its crc")?;
    Ok(u32::from_le_bytes(
        bytes
            .try_into()
            .map_err(|_| "compressed block is shorter than its crc")?,
    ))
}

fn check_traffic(
    traffic: &Traffic,
    parts: &BTreeMap<Uuid, Captured>,
    locals: &BTreeMap<u32, Uuid>,
) -> Result<(), String> {
    let expected = COMPRESSED_STORE_PARTS - 1;
    if traffic.probes.len() != expected {
        return Err(format!(
            "expected {expected} probes, found {}",
            traffic.probes.len()
        ));
    }
    let full_count = PROBE_STORE_PARTS - expected;
    if traffic.full.len() != full_count {
        return Err(format!(
            "expected {full_count} full prims, found {}",
            traffic.full.len()
        ));
    }
    if traffic.probes.len() != traffic.compressed.len() {
        return Err("probe local ids differ from the compressed replies".into());
    }
    for (id, probe) in &traffic.probes {
        let uuid = locals
            .get(id)
            .ok_or_else(|| format!("probe {id} is not a stored part"))?;
        let Some(Captured::Compressed(block)) = parts.get(uuid) else {
            return Err(format!("probed part {uuid} did not return compressed"));
        };
        if probe.crc != compressed_crc(&block.data)? {
            return Err(format!(
                "probe {id} crc {} differs from its compressed block",
                probe.crc
            ));
        }
        let request = traffic
            .requests
            .get(id)
            .ok_or_else(|| format!("probe {id} was not requested"))?;
        let compressed = traffic
            .compressed
            .get(id)
            .ok_or_else(|| format!("probe {id} has no compressed reply"))?;
        if !(probe.at < *request && *request < *compressed) {
            return Err(format!(
                "probe {id} compressed reply is not after the request (probe {}, request {request}, compressed {compressed})",
                probe.at
            ));
        }
    }
    for full_id in traffic.full.keys() {
        if traffic.probes.contains_key(full_id) {
            return Err(format!("full prim {full_id} was also probed"));
        }
        let full_uuid = locals
            .get(full_id)
            .ok_or("a full prim is not a stored part")?;
        if !matches!(parts.get(full_uuid), Some(Captured::Full(_))) {
            return Err(format!("full prim {full_id} did not stay a full update"));
        }
    }
    Ok(())
}

fn read_traffic(records: &[Record]) -> Result<Traffic, String> {
    let mut traffic = Traffic {
        probes: BTreeMap::new(),
        requests: BTreeMap::new(),
        compressed: BTreeMap::new(),
        full: BTreeMap::new(),
    };
    for (at, record) in records.iter().enumerate() {
        let packet = parse_packet(&record.bytes).map_err(|error| error.to_string())?;
        if record.kind == Kind::UdpIn && packet.id == RequestMultipleObjects::ID {
            let request = packet
                .decode::<RequestMultipleObjects>()
                .map_err(|error| error.to_string())?;
            for block in request.object_data {
                if block.cache_miss_type != 0 {
                    return Err(format!(
                        "cache miss type {} is not a full object request",
                        block.cache_miss_type
                    ));
                }
                traffic.requests.entry(block.id).or_insert(at);
            }
        }
        if record.kind != Kind::UdpOut {
            continue;
        }
        if packet.id == ObjectUpdateCached::ID {
            if !packet.reliable() || packet.flags & PacketFlags::ZEROCODED != 0 {
                return Err("ObjectUpdateCached must be reliable and not zero-coded".into());
            }
            let mut reader = Reader::new(&packet.body);
            object_update_cached::RegionData::decode(&mut reader)
                .map_err(|error| error.to_string())?;
            let count = reader.u8().map_err(|error| error.to_string())?;
            for _ in 0..count {
                let start = packet.body.len() - reader.remaining();
                let block = object_update_cached::ObjectData::decode(&mut reader)
                    .map_err(|error| error.to_string())?;
                let end = packet.body.len() - reader.remaining();
                let slice = packet
                    .body
                    .get(start..end)
                    .ok_or("probe record is outside the packet")?;
                let raw = require_probe_record(slice, &block)?;
                match traffic.probes.get(&block.id) {
                    Some(previous) if previous.raw != raw => {
                        return Err(format!("different probes for local id {}", block.id));
                    }
                    Some(_) => {}
                    None => {
                        traffic.probes.insert(
                            block.id,
                            Seen {
                                raw,
                                crc: block.crc,
                                at,
                            },
                        );
                    }
                }
            }
            if reader.remaining() != 0 {
                return Err("trailing ObjectUpdateCached bytes".into());
            }
        } else if packet.id == ObjectUpdateCompressed::ID {
            let update = packet
                .decode::<ObjectUpdateCompressed>()
                .map_err(|error| error.to_string())?;
            for block in update.object_data {
                // A root's permission pass can send the block before the miss.
                // The reply is the last copy, and it has to follow the request.
                traffic.compressed.insert(local_id(&block.data)?, at);
            }
        } else if packet.id == ObjectUpdate::ID {
            let update = packet
                .decode::<ObjectUpdate>()
                .map_err(|error| error.to_string())?;
            for block in update.object_data {
                if block.p_code != 47 {
                    traffic.full.entry(block.id).or_insert(at);
                }
            }
        }
    }
    Ok(traffic)
}

/// The captured record must be the 12 bytes `ObjectData` encodes. A later
/// alias copies those bytes and rewrites only the local id.
fn require_probe_record(
    slice: &[u8],
    block: &object_update_cached::ObjectData,
) -> Result<[u8; PROBE_RECORD_LEN], String> {
    if slice.len() != PROBE_RECORD_LEN {
        return Err(format!(
            "probe record is {} bytes, not {PROBE_RECORD_LEN}",
            slice.len()
        ));
    }
    let mut writer = Writer::new();
    block.encode(&mut writer);
    if writer.buf.as_slice() != slice {
        return Err("decoded probe does not reproduce the captured record".into());
    }
    let mut raw = [0u8; PROBE_RECORD_LEN];
    raw.copy_from_slice(slice);
    Ok(raw)
}

fn redacted(probe: &Seen, alias: u32) -> Vec<u8> {
    let mut bytes = probe.raw.to_vec();
    bytes[..4].copy_from_slice(&alias.to_le_bytes());
    bytes
}

fn physical_uuid() -> Result<Uuid, String> {
    PHYSICAL_ROOT
        .parse()
        .map_err(|error: uuid::Error| error.to_string())
}

fn redacted_physical(
    stored: &BTreeMap<Uuid, StoredPart>,
    parts: &BTreeMap<Uuid, Captured>,
    traffic: &Traffic,
    locals: &BTreeMap<u32, Uuid>,
    aliases: &BTreeMap<Uuid, u32>,
) -> Result<Vec<u8>, String> {
    let uuid = physical_uuid()?;
    let part = stored
        .get(&uuid)
        .ok_or("the physical root is not in the store")?;
    if part.root != uuid || part.flags & PHYSICS == 0 {
        return Err("the stored physical part is not a physical root".into());
    }
    let local = locals
        .iter()
        .find(|(_, id)| **id == uuid)
        .map(|(local, _)| *local)
        .ok_or("the physical root was not in the capture")?;
    if traffic.probes.contains_key(&local) {
        return Err("the physical root was probed".into());
    }
    if !traffic.full.contains_key(&local) {
        return Err("the physical root did not arrive as a full update".into());
    }
    let Captured::Full(block) = parts
        .get(&uuid)
        .ok_or("the physical root did not stay a full update")?
    else {
        return Err("the physical root did not stay a full update".into());
    };
    let alias = *aliases.get(&uuid).ok_or("the physical root has no alias")?;
    redact_full(block, alias)
}

fn redact_full(block: &FullObjectData, alias: u32) -> Result<Vec<u8>, String> {
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let mut part = block.clone();
    if part.parent_id != 0 {
        return Err("the physical root names a parent".into());
    }
    part.id = alias;
    part.full_id = Uuid::from_u128(u128::from(alias));
    if part.owner_id == owner {
        part.owner_id = Uuid::from_u128(100);
    } else if !part.owner_id.is_nil() {
        return Err("unexpected owner on the physical root".into());
    }
    let mut writer = Writer::new();
    part.encode(&mut writer);
    Ok(writer.buf)
}

fn write_physical(dir: &Path, bytes: &[u8], alias: u32) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    fs::write(dir.join("physical.bin"), bytes).map_err(|error| error.to_string())?;
    let uuid = physical_uuid()?;
    let map = json!({
        "store_uuid": uuid.to_string(),
        "store_root_uuid": uuid.to_string(),
        "capture_uuid": Uuid::from_u128(u128::from(alias)).to_string(),
        "block": "physical.bin",
        "object_flags": PHYSICS,
    });
    let json = serde_json::to_string_pretty(&map).map_err(|error| error.to_string())?;
    fs::write(dir.join("physical.json"), format!("{json}\n")).map_err(|error| error.to_string())?;
    Ok(format!(
        "prim-probes: physical root stayed a full update; fixture in {}",
        dir.display()
    ))
}

fn compare_physical(bytes: &[u8]) -> Result<String, String> {
    let fixture = crate::repo_root().join("fixtures/prim-probes");
    let stored = fs::read(fixture.join("physical.bin")).map_err(|error| error.to_string())?;
    if bytes != stored {
        return Err("physical root full update differs from physical.bin".into());
    }
    let map: serde_json::Value = serde_json::from_slice(
        &fs::read(fixture.join("physical.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let uuid = physical_uuid()?;
    if map["store_uuid"] != uuid.to_string()
        || map["store_root_uuid"] != uuid.to_string()
        || map["block"] != "physical.bin"
        || map["object_flags"] != json!(PHYSICS)
    {
        return Err("physical.json does not name the physical root".into());
    }
    Ok("prim-probes: the physical root's full update matches the Pin9 fixture".into())
}

fn compare_probes(
    traffic: &Traffic,
    locals: &BTreeMap<u32, Uuid>,
    roots: &BTreeMap<Uuid, Uuid>,
    aliases: &BTreeMap<Uuid, u32>,
) -> Result<String, String> {
    let fixture = crate::repo_root().join("fixtures/prim-probes");
    let map: serde_json::Value = serde_json::from_slice(
        &fs::read(fixture.join("map.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let mut expected = BTreeMap::new();
    for entry in map["parts"].as_array().ok_or("fixture map has no parts")? {
        let store: Uuid = entry["store_uuid"]
            .as_str()
            .ok_or("fixture part has no store uuid")?
            .parse()
            .map_err(|error: uuid::Error| error.to_string())?;
        let root: Uuid = entry["store_root_uuid"]
            .as_str()
            .ok_or("fixture part has no root")?
            .parse()
            .map_err(|error: uuid::Error| error.to_string())?;
        let file = entry["block"]
            .as_str()
            .ok_or("fixture part has no block")?
            .to_string();
        expected.insert(store, (file, root));
    }
    for (id, probe) in &traffic.probes {
        let uuid = locals[id];
        let (file, root) = expected
            .remove(&uuid)
            .ok_or_else(|| format!("no probe fixture for {uuid}"))?;
        if roots.get(&uuid) != Some(&root) {
            return Err(format!(
                "probe fixture root for {uuid} does not match the store"
            ));
        }
        let bytes = redacted(probe, aliases[&uuid]);
        let stored = fs::read(fixture.join(&file)).map_err(|error| error.to_string())?;
        if bytes != stored {
            return Err(format!("probe for {uuid} differs from {file}"));
        }
    }
    if !expected.is_empty() {
        return Err(format!(
            "probe fixture blocks were not in the capture: {}",
            expected.len()
        ));
    }
    Ok(format!(
        "prim-probes: {} probes match the Pin8 fixture",
        traffic.probes.len()
    ))
}

fn write_probes(
    dir: &Path,
    traffic: &Traffic,
    locals: &BTreeMap<u32, Uuid>,
    roots: &BTreeMap<Uuid, Uuid>,
    aliases: &BTreeMap<Uuid, u32>,
) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let owner: Uuid = crate::live::ESTATE_OWNER
        .parse()
        .map_err(|_| "invalid harness owner")?;
    let mut map = Vec::new();
    let mut ids: Vec<u32> = traffic.probes.keys().copied().collect();
    ids.sort_by_key(|id| aliases[&locals[id]]);
    for id in ids {
        let uuid = locals[&id];
        let alias = aliases[&uuid];
        let file = format!("probe-{alias}.bin");
        fs::write(dir.join(&file), redacted(&traffic.probes[&id], alias))
            .map_err(|error| error.to_string())?;
        map.push(json!({
            "store_uuid": uuid.to_string(),
            "store_root_uuid": roots[&uuid].to_string(),
            "capture_uuid": Uuid::from_u128(u128::from(alias)).to_string(),
            "block": file,
        }));
    }
    let map = json!({
        "owner": {
            "store_uuid": owner.to_string(),
            "capture_uuid": Uuid::from_u128(100).to_string(),
        },
        "parts": map,
    });
    let json = serde_json::to_string_pretty(&map).map_err(|error| error.to_string())?;
    fs::write(dir.join("map.json"), format!("{json}\n")).map_err(|error| error.to_string())?;
    Ok(format!(
        "prim-probes: {} C# probes and compressed replies; fixture in {}",
        traffic.probes.len(),
        dir.display()
    ))
}

#[cfg(test)]
mod tests {
    use ferroan_protocol::build_packet;

    use super::*;

    #[test]
    fn a_probe_packet_must_be_reliable_and_not_zero_coded() {
        let mut message = ObjectUpdateCached::default();
        message.region_data.time_dilation = u16::MAX;
        message.object_data.push(object_update_cached::ObjectData {
            id: 4,
            crc: 6509,
            update_flags: 0x1002_093c,
        });
        let mut bytes = Vec::new();
        build_packet(&message, 1, true, false, &[], &mut bytes);
        let record = Record {
            kind: Kind::UdpOut,
            time_ms: 0,
            bytes: bytes.clone(),
        };
        let traffic = read_traffic(std::slice::from_ref(&record)).unwrap();
        let seen = &traffic.probes[&4];
        assert_eq!(seen.crc, 6509);
        assert_eq!(
            u32::from_le_bytes(seen.raw[8..12].try_into().unwrap()),
            0x1002_093c
        );
        assert_eq!(&seen.raw[..4], &4u32.to_le_bytes());
        let published = redacted(seen, 9);
        assert_eq!(&published[..4], &9u32.to_le_bytes());
        assert_eq!(&published[4..], &seen.raw[4..]);
        bytes[0] |= PacketFlags::ZEROCODED;
        let coded = Record {
            kind: Kind::UdpOut,
            time_ms: 0,
            bytes: bytes.clone(),
        };
        assert!(read_traffic(&[coded]).is_err());
        bytes[0] &= !PacketFlags::ZEROCODED;
        bytes[0] &= !PacketFlags::RELIABLE;
        let plain = Record {
            kind: Kind::UdpOut,
            time_ms: 0,
            bytes,
        };
        assert!(read_traffic(&[plain]).is_err());
    }

    #[test]
    fn a_probe_record_that_does_not_match_its_encoding_is_refused() {
        let block = object_update_cached::ObjectData {
            id: 1,
            crc: 2,
            update_flags: 3,
        };
        let mut writer = Writer::new();
        block.encode(&mut writer);
        assert_eq!(writer.buf.len(), PROBE_RECORD_LEN);
        assert!(require_probe_record(&writer.buf, &block).is_ok());
        writer.buf[4] ^= 0xff;
        assert!(require_probe_record(&writer.buf, &block).is_err());
        let short = &writer.buf[..PROBE_RECORD_LEN - 1];
        assert!(require_probe_record(short, &block).is_err());
    }

    #[test]
    fn published_probes_round_trip_and_keep_alias_order() {
        let fixture = crate::repo_root().join("fixtures/prim-probes");
        let map: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("map.json")).unwrap()).unwrap();
        assert_eq!(map["owner"]["store_uuid"], crate::live::ESTATE_OWNER);
        assert_eq!(
            map["owner"]["capture_uuid"],
            Uuid::from_u128(100).to_string()
        );
        let parts = map["parts"].as_array().unwrap();
        assert_eq!(parts.len(), COMPRESSED_STORE_PARTS - 1);
        let expected = [
            (1, 6502),
            (2, 6502),
            (3, 6504),
            (4, 6505),
            (5, 6506),
            (6, 6507),
            (7, 6508),
            (9, 6509),
            (10, 6511),
            (11, 6512),
        ];
        for (entry, (alias, crc)) in parts.iter().zip(expected) {
            let capture: Uuid = entry["capture_uuid"].as_str().unwrap().parse().unwrap();
            assert_eq!(capture, Uuid::from_u128(u128::from(alias)));
            let bytes = fs::read(fixture.join(entry["block"].as_str().unwrap())).unwrap();
            let mut reader = ferroan_protocol::Reader::new(&bytes);
            let block = object_update_cached::ObjectData::decode(&mut reader).unwrap();
            assert_eq!(reader.remaining(), 0);
            let mut writer = ferroan_protocol::Writer::new();
            block.encode(&mut writer);
            assert_eq!(writer.buf, bytes);
            assert_eq!(block.id, alias);
            assert_eq!(block.crc, crc);
            assert_eq!(block.update_flags, 0x1002_093c);
        }
    }

    #[test]
    fn the_physical_root_block_round_trips_and_names_alias_12() {
        let fixture = crate::repo_root().join("fixtures/prim-probes");
        let map: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("physical.json")).unwrap()).unwrap();
        assert_eq!(map["store_uuid"], PHYSICAL_ROOT);
        assert_eq!(map["store_root_uuid"], PHYSICAL_ROOT);
        assert_eq!(map["object_flags"], json!(PHYSICS));
        assert_eq!(map["block"], "physical.bin");
        let alias: Uuid = map["capture_uuid"].as_str().unwrap().parse().unwrap();
        assert_eq!(alias, Uuid::from_u128(12));
        let bytes = fs::read(fixture.join("physical.bin")).unwrap();
        let mut reader = Reader::new(&bytes);
        let block = FullObjectData::decode(&mut reader).unwrap();
        assert_eq!(reader.remaining(), 0);
        let mut writer = Writer::new();
        block.encode(&mut writer);
        assert_eq!(writer.buf, bytes);
        assert_eq!(block.id, 12);
        assert_eq!(block.full_id, alias);
        assert_eq!(block.parent_id, 0);
        assert_eq!(block.owner_id, Uuid::from_u128(100));
        assert_ne!(block.p_code, 47);
    }
}

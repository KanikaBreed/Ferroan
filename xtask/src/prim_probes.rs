// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ObjectUpdateCached` probes and the `RequestMultipleObjects` miss path.
//! A probe's CRC is the CRC inside that part's compressed reply. The replies
//! are the blocks already published for `CreateCompressedUpdateBlockZC`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use ferroan_bot::scenario::COMPRESSED_STORE_PARTS;
use ferroan_capture::{Kind, Record, read_capture};
use ferroan_protocol::msgs::{
    ObjectUpdate, ObjectUpdateCached, ObjectUpdateCompressed, RequestMultipleObjects,
    object_update_cached,
};
use ferroan_protocol::{Msg, PacketFlags, parse_packet};
use ferroan_scene::{ObjectStoreKind, open_objects};
use serde_json::json;
use uuid::Uuid;

use super::prim_compressed::{Captured, captured_blocks, compare_fixture};

struct Seen {
    crc: u32,
    update_flags: u32,
    at: usize,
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
    let parts = captured_blocks(&records)?;
    let roots = stored_parts(&run.join("home/OpenSim.db"))?;
    if roots.len() != COMPRESSED_STORE_PARTS {
        return Err(format!(
            "expected {COMPRESSED_STORE_PARTS} stored parts, found {}",
            roots.len()
        ));
    }
    let locals = local_ids(&parts)?;
    check_traffic(&traffic, &parts, &locals)?;
    let compressed = compare_fixture(parts, &roots)?;
    let probes = if ferroan {
        compare_probes(&traffic, &locals, &roots, &aliases_of_locals(&locals))?
    } else {
        write_probes(
            &run.join("prim-probes"),
            &traffic,
            &locals,
            &roots,
            &aliases_of_locals(&locals),
        )?
    };
    Ok(format!("{probes}\n{compressed}"))
}

fn stored_parts(db: &Path) -> Result<BTreeMap<Uuid, Uuid>, String> {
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
            roots.insert(part.uuid, root);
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
    if traffic.full.len() != 1 {
        return Err(format!(
            "expected one full prim, found {}",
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
    let full_id = *traffic.full.keys().next().ok_or("missing full prim")?;
    if traffic.probes.contains_key(&full_id) {
        return Err("the full prim was also probed".into());
    }
    let full_uuid = locals
        .get(&full_id)
        .ok_or("the full prim is not a stored part")?;
    if !matches!(parts.get(full_uuid), Some(Captured::Full(_))) {
        return Err("the unprobed part did not stay a full update".into());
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
            let update = packet
                .decode::<ObjectUpdateCached>()
                .map_err(|error| error.to_string())?;
            for block in update.object_data {
                match traffic.probes.get(&block.id) {
                    Some(previous)
                        if previous.crc != block.crc
                            || previous.update_flags != block.update_flags =>
                    {
                        return Err(format!("different probes for local id {}", block.id));
                    }
                    Some(_) => {}
                    None => {
                        traffic.probes.insert(
                            block.id,
                            Seen {
                                crc: block.crc,
                                update_flags: block.update_flags,
                                at,
                            },
                        );
                    }
                }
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

fn redacted(probe: &Seen, alias: u32) -> Vec<u8> {
    let block = object_update_cached::ObjectData {
        id: alias,
        crc: probe.crc,
        update_flags: probe.update_flags,
    };
    let mut writer = ferroan_protocol::Writer::new();
    block.encode(&mut writer);
    writer.buf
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
        assert_eq!(traffic.probes[&4].crc, 6509);
        assert_eq!(traffic.probes[&4].update_flags, 0x1002_093c);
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
}

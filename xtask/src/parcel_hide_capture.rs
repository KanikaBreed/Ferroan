// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The two avatars' packets from a Ferroan `parcel-hide` run against the C#
//! capture in `fixtures/parcel-hide/parcel-hide.cap`: full `ObjectUpdate`,
//! `AvatarAppearance`, `KillObject` and `AvatarAnimation`.
//!
//! Both captures must re-encode as they are before anything is read from
//! them. The capture does not record which viewer a datagram went to. The
//! hidden avatar is the east account. Each avatar still has two full
//! updates (its own viewer, and the other one: the hide sends the full
//! update and then the kill). The west avatar's appearance and `STAND`
//! sequence 1 go to both viewers. The east avatar's appearance and `STAND`
//! go to its own viewer only. Ferroan sends two kills of the east local id
//! (the hide, then the logout). C# can also send that kill to the leaving
//! viewer (TB87), so its count may be higher. The bodies match with the
//! local ids zeroed. A kill of the west avatar fails the Ferroan side.

use std::path::Path;

use ferroan_capture::{Kind, Record, check_udp, redact_records};
use ferroan_protocol::msgs::{AvatarAnimation, AvatarAppearance, KillObject, ObjectUpdate};
use ferroan_protocol::{Msg, PacketFlags, Writer, parse_packet, str_field};
use uuid::Uuid;

/// `PCode.Avatar`.
const PCODE_AVATAR: u8 = 47;
/// Collision plane and Z inside the 76-byte avatar block.
const PLANE: std::ops::Range<usize> = 0..16;
const Z: std::ops::Range<usize> = 24..28;
/// `Vector4.UnitW`, as the stand-in leaves it.
const UNIT_W: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0x3f];
const RELIABLE_ZERO: u8 = PacketFlags::RELIABLE | PacketFlags::ZEROCODED;
const RELIABLE: u8 = PacketFlags::RELIABLE;

const FULLS: usize = 2;
const WEST_APPEARANCES: usize = 2;
const EAST_APPEARANCES: usize = 1;
const WEST_ANIMATIONS: usize = 2;
const EAST_ANIMATIONS: usize = 1;
const FERROAN_KILLS: usize = 2;

struct Seen {
    flags: u8,
    extra: usize,
    message_body: Vec<u8>,
}

struct Avatar {
    local_id: u32,
    fulls: Vec<Seen>,
    names: Vec<Vec<u8>>,
    planes: Vec<Vec<u8>>,
    appearances: Vec<Seen>,
    animations: Vec<Seen>,
    lists: Vec<Vec<(Uuid, i32)>>,
}

struct Tally {
    west: Avatar,
    east: Avatar,
    /// Kills whose blocks are only the east local id, local ids zeroed.
    east_kills: Vec<Seen>,
    west_kills: usize,
}

fn body<M: Msg>(message: &M) -> Vec<u8> {
    let mut writer = Writer::new();
    message.encode_body(&mut writer);
    writer.buf
}

fn name_value(first: &str, last: &str) -> Vec<u8> {
    str_field(&format!(
        "FirstName STRING RW SV {first}\nLastName STRING RW SV {last}\nTitle STRING RW SV "
    ))
}

fn masked_full(update: &ObjectUpdate) -> Result<Vec<u8>, String> {
    if update.object_data.len() != 1 {
        return Err("an avatar ObjectUpdate does not carry one block".into());
    }
    let mut update = update.clone();
    // `Scene.TimeDilation` is the physics scene's. The C# capture ran
    // BasicPhysics, which stays at 1. The Ferroan region writes the Jolt
    // window (`JoltScene.NoteDilationSample`), whose ratio drops below 1
    // whenever a heartbeat runs late. It is a timing value, so fold it.
    update.region_data.time_dilation = u16::MAX;
    let block = &mut update.object_data[0];
    if block.object_data.len() != 76 {
        return Err(format!(
            "an avatar ObjectUpdate block is {} bytes, not 76",
            block.object_data.len()
        ));
    }
    block.id = 0;
    block.object_data[PLANE].copy_from_slice(&UNIT_W);
    block.object_data[Z].fill(0);
    Ok(body(&update))
}

/// Move every animation sequence number but 1 by one offset for the capture.
/// C# starts the others from a clock. A new set's 1 stays 1.
fn animation_base(records: &[Record], agents: &[Uuid]) -> i32 {
    let mut base = None;
    for record in records.iter().filter(|record| record.kind == Kind::UdpOut) {
        let Ok(packet) = parse_packet(&record.bytes) else {
            continue;
        };
        if packet.id != AvatarAnimation::ID || packet.flags & PacketFlags::RESENT != 0 {
            continue;
        }
        let Ok(message) = packet.decode::<AvatarAnimation>() else {
            continue;
        };
        if !agents.contains(&message.sender.id) {
            continue;
        }
        for block in &message.animation_list {
            if block.anim_sequence_id != 1 {
                base = Some(base.unwrap_or(i32::MAX).min(block.anim_sequence_id));
            }
        }
    }
    base.unwrap_or(0)
}

fn tally(records: &[Record], west_id: Uuid, east_id: Uuid) -> Result<Tally, String> {
    let agents = [west_id, east_id];
    let base = animation_base(records, &agents);
    let mut west_fulls = Vec::new();
    let mut east_fulls = Vec::new();
    let mut west_looks = Vec::new();
    let mut east_looks = Vec::new();
    let mut west_anims = Vec::new();
    let mut east_anims = Vec::new();
    let mut kills = Vec::new();
    for record in records.iter().filter(|record| record.kind == Kind::UdpOut) {
        let Ok(packet) = parse_packet(&record.bytes) else {
            continue;
        };
        if packet.flags & PacketFlags::RESENT != 0 {
            continue;
        }
        if packet.id == ObjectUpdate::ID {
            let message = packet
                .decode::<ObjectUpdate>()
                .map_err(|_| "an ObjectUpdate did not decode".to_string())?;
            if message.object_data.len() != 1 || message.object_data[0].p_code != PCODE_AVATAR {
                continue;
            }
            let id = message.object_data[0].full_id;
            let seen = Seen {
                flags: packet.flags,
                extra: packet.extra.len(),
                message_body: masked_full(&message)?,
            };
            let name = message.object_data[0].name_value.clone();
            let plane = message.object_data[0]
                .object_data
                .get(PLANE)
                .unwrap_or_default()
                .to_vec();
            let local_id = message.object_data[0].id;
            if id == west_id {
                west_fulls.push((seen, name, plane, local_id));
            } else if id == east_id {
                east_fulls.push((seen, name, plane, local_id));
            }
        } else if packet.id == AvatarAppearance::ID {
            let message = packet
                .decode::<AvatarAppearance>()
                .map_err(|_| "an AvatarAppearance did not decode".to_string())?;
            let seen = Seen {
                flags: packet.flags,
                extra: packet.extra.len(),
                message_body: body(&message),
            };
            if message.sender.id == west_id {
                west_looks.push(seen);
            } else if message.sender.id == east_id {
                east_looks.push(seen);
            }
        } else if packet.id == AvatarAnimation::ID {
            let mut message = packet
                .decode::<AvatarAnimation>()
                .map_err(|_| "an AvatarAnimation did not decode".to_string())?;
            if !agents.contains(&message.sender.id) {
                continue;
            }
            for block in &mut message.animation_list {
                if block.anim_sequence_id != 1 {
                    block.anim_sequence_id =
                        block.anim_sequence_id.wrapping_sub(base).wrapping_add(2);
                }
            }
            let list = message
                .animation_list
                .iter()
                .map(|block| (block.anim_id, block.anim_sequence_id))
                .collect();
            let seen = Seen {
                flags: packet.flags,
                extra: packet.extra.len(),
                message_body: body(&message),
            };
            if message.sender.id == west_id {
                west_anims.push((seen, list));
            } else {
                east_anims.push((seen, list));
            }
        } else if packet.id == KillObject::ID {
            let message = packet
                .decode::<KillObject>()
                .map_err(|_| "a KillObject did not decode".to_string())?;
            kills.push((packet.flags, message));
        }
    }
    let west = avatar("west", west_fulls, west_looks, west_anims)?;
    let east = avatar("east", east_fulls, east_looks, east_anims)?;
    if west.local_id == east.local_id {
        return Err("the two avatars share a local id".into());
    }
    let mut east_kills = Vec::new();
    let mut west_kills = 0;
    for (flags, mut message) in kills {
        let ids: Vec<u32> = message.object_data.iter().map(|block| block.id).collect();
        if ids.contains(&west.local_id) {
            west_kills += 1;
        }
        if ids.contains(&east.local_id) {
            for block in &mut message.object_data {
                block.id = 0;
            }
            east_kills.push(Seen {
                flags,
                extra: 0,
                message_body: body(&message),
            });
        }
    }
    Ok(Tally {
        west,
        east,
        east_kills,
        west_kills,
    })
}

fn avatar(
    side: &str,
    fulls: Vec<(Seen, Vec<u8>, Vec<u8>, u32)>,
    appearances: Vec<Seen>,
    animations: Vec<(Seen, Vec<(Uuid, i32)>)>,
) -> Result<Avatar, String> {
    if fulls.is_empty() {
        return Err(format!(
            "the capture has no full update for the {side} avatar"
        ));
    }
    let local_id = fulls[0].3;
    if fulls.iter().any(|(_, _, _, id)| *id != local_id) {
        return Err(format!(
            "the {side} avatar's full updates carry different local ids"
        ));
    }
    let mut names = Vec::new();
    let mut planes = Vec::new();
    let mut kept = Vec::new();
    for (seen, name, plane, _) in fulls {
        names.push(name);
        planes.push(plane);
        kept.push(seen);
    }
    let (animations, lists): (Vec<_>, Vec<_>) = animations.into_iter().unzip();
    Ok(Avatar {
        local_id,
        fulls: kept,
        names,
        planes,
        appearances,
        animations,
        lists,
    })
}

/// Every packet on both sides equals the first C# body. A capture does not
/// record which viewer it went to, and these packets are the same bytes to
/// either viewer once the local id, Z, the collision plane and the time
/// dilation are masked.
fn same_bodies(label: &str, live: &[Seen], reference: &[Seen]) -> Result<(), String> {
    if live.len() != reference.len() || reference.is_empty() {
        return Err(format!(
            "{label}: Ferroan sent {}, the C# capture has {}",
            live.len(),
            reference.len()
        ));
    }
    let flags = reference[0].flags & 0xc0;
    let body = &reference[0].message_body;
    if reference
        .iter()
        .any(|seen| seen.flags & 0xc0 != flags || &seen.message_body != body)
    {
        return Err(format!("the C# capture has more than one {label} body"));
    }
    if live
        .iter()
        .any(|seen| seen.flags & 0xc0 != flags || &seen.message_body != body)
    {
        return Err(format!("{label} differs from the C# capture"));
    }
    Ok(())
}

fn require_header(label: &str, seen: &[Seen], flags: u8) -> Result<(), String> {
    if let Some(seen) = seen.iter().find(|seen| seen.flags & 0xc0 != flags) {
        return Err(format!(
            "{label} header is {:#04x}, not {flags:#04x}",
            seen.flags & 0xc0
        ));
    }
    Ok(())
}

/// Ferroan's packets for the two harness avatars against the C# capture.
pub(super) fn compare(directory: &Path) -> Result<String, String> {
    let live = super::login_capture::records(&directory.join("capture-udp.cap"))?;
    check_udp(&live).map_err(|error| format!("the Ferroan capture: {error}"))?;
    let fixture = super::login_capture::records(
        &crate::repo_root().join("fixtures/parcel-hide/parcel-hide.cap"),
    )?;
    check_udp(&fixture).map_err(|error| format!("the C# capture: {error}"))?;
    let west_id = Uuid::parse_str(crate::live::ESTATE_OWNER)
        .map_err(|_| "estate owner is not a uuid".to_string())?;
    let east_id = Uuid::parse_str(crate::live::CHAT_USER)
        .map_err(|_| "chat user is not a uuid".to_string())?;
    let raw = tally(&live, west_id, east_id)?;
    let redacted = redact_records(&live).map_err(|error| error.to_string())?;
    let redacted = tally(&redacted, west_id, east_id)?;
    let csharp = tally(&fixture, west_id, east_id)?;
    if redacted.west.fulls.len() != raw.west.fulls.len()
        || redacted.east.fulls.len() != raw.east.fulls.len()
    {
        return Err("redaction changed which avatar updates the run holds".into());
    }
    for (side, avatar, names) in [
        ("west", &raw.west, ("Test", "User")),
        ("east", &raw.east, ("Chat", "Bot")),
    ] {
        let want = name_value(names.0, names.1);
        if avatar.names.iter().any(|name| name != &want) {
            return Err(format!(
                "an avatar ObjectUpdate does not name the {side} harness account"
            ));
        }
        if avatar.planes.iter().any(|plane| plane.as_slice() != UNIT_W) {
            return Err(format!(
                "the {side} avatar's ObjectUpdate carries a collision plane"
            ));
        }
    }
    require_header(
        "an avatar ObjectUpdate",
        &redacted.west.fulls,
        RELIABLE_ZERO,
    )?;
    require_header(
        "an avatar ObjectUpdate",
        &redacted.east.fulls,
        RELIABLE_ZERO,
    )?;
    require_header(
        "an AvatarAppearance",
        &redacted.west.appearances,
        RELIABLE_ZERO,
    )?;
    require_header(
        "an AvatarAppearance",
        &redacted.east.appearances,
        RELIABLE_ZERO,
    )?;
    require_header("a KillObject", &redacted.east_kills, RELIABLE)?;
    if redacted
        .west
        .animations
        .iter()
        .chain(&redacted.east.animations)
        .any(|seen| seen.flags & 0xf0 != RELIABLE || seen.extra != 0)
    {
        return Err("an AvatarAnimation header is not reliable, unencoded and plain".into());
    }
    same_bodies(
        "west full updates",
        &redacted.west.fulls,
        &csharp.west.fulls,
    )?;
    same_bodies(
        "east full updates",
        &redacted.east.fulls,
        &csharp.east.fulls,
    )?;
    same_bodies(
        "west appearances",
        &redacted.west.appearances,
        &csharp.west.appearances,
    )?;
    same_bodies(
        "east appearances",
        &redacted.east.appearances,
        &csharp.east.appearances,
    )?;
    same_bodies(
        "west AvatarAnimation",
        &redacted.west.animations,
        &csharp.west.animations,
    )?;
    same_bodies(
        "east AvatarAnimation",
        &redacted.east.animations,
        &csharp.east.animations,
    )?;
    if redacted.west.fulls.len() != FULLS || redacted.east.fulls.len() != FULLS {
        return Err(format!(
            "full updates are west {} and east {}, not {FULLS} each",
            redacted.west.fulls.len(),
            redacted.east.fulls.len()
        ));
    }
    if redacted.west.appearances.len() != WEST_APPEARANCES
        || redacted.east.appearances.len() != EAST_APPEARANCES
    {
        return Err(format!(
            "appearances are west {} and east {}, not {WEST_APPEARANCES} and {EAST_APPEARANCES}",
            redacted.west.appearances.len(),
            redacted.east.appearances.len()
        ));
    }
    if redacted.west.animations.len() != WEST_ANIMATIONS
        || redacted.east.animations.len() != EAST_ANIMATIONS
    {
        return Err(format!(
            "AvatarAnimation counts are west {} and east {}, not {WEST_ANIMATIONS} and {EAST_ANIMATIONS}",
            redacted.west.animations.len(),
            redacted.east.animations.len()
        ));
    }
    let stand = vec![(Uuid::from_u128(0x2408fe9e_df1d_1d7d_f4ff_1384fa7b350f), 1)];
    if redacted.west.lists.iter().any(|list| list != &stand)
        || redacted.east.lists.iter().any(|list| list != &stand)
    {
        return Err(format!(
            "an AvatarAnimation is not STAND 1 (west {:?}, east {:?})",
            redacted.west.lists, redacted.east.lists
        ));
    }
    if redacted.east_kills.len() != FERROAN_KILLS {
        return Err(format!(
            "Ferroan sent {} KillObject(s) for the east avatar, not {FERROAN_KILLS}",
            redacted.east_kills.len()
        ));
    }
    if csharp.east_kills.len() < FERROAN_KILLS {
        return Err(format!(
            "the C# capture has {} KillObject(s) for the east avatar",
            csharp.east_kills.len()
        ));
    }
    let reference = &csharp.east_kills[0];
    for kill in &redacted.east_kills {
        if kill.flags & 0xc0 != reference.flags & 0xc0
            || kill.message_body != reference.message_body
        {
            return Err("a KillObject differs from the C# capture past the local id".into());
        }
    }
    if csharp.east_kills.iter().any(|kill| {
        kill.flags & 0xc0 != reference.flags & 0xc0 || kill.message_body != reference.message_body
    }) {
        return Err("the C# capture's east kills are not the same body".into());
    }
    if redacted.west_kills != 0 {
        return Err(format!(
            "Ferroan killed the west avatar {} time(s)",
            redacted.west_kills
        ));
    }
    Ok(format!(
        "parcel-hide bytes: {FULLS} full ObjectUpdate for each avatar, {WEST_APPEARANCES} AvatarAppearance and {WEST_ANIMATIONS} AvatarAnimation (STAND 1) for the west avatar, {EAST_APPEARANCES} and {EAST_ANIMATIONS} for the east avatar, and {FERROAN_KILLS} KillObject for the east avatar match the C# capture with local ids, Z, the collision plane and the region's time dilation masked (the Jolt window's ratio follows heartbeat timing); known differences: C# can also send the kill to the leaving viewer (TB87, {} kill(s) in the C# capture)",
        csharp.east_kills.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The committed C# run: both viewers get each full update, the west
    /// avatar is shown, and the east avatar is hidden.
    #[test]
    fn the_csharp_capture_hides_the_east_avatar() {
        let records = super::super::login_capture::records(
            &crate::repo_root().join("fixtures/parcel-hide/parcel-hide.cap"),
        )
        .unwrap();
        check_udp(&records).unwrap();
        let west_id = Uuid::parse_str(crate::live::ESTATE_OWNER).unwrap();
        let east_id = Uuid::parse_str(crate::live::CHAT_USER).unwrap();
        let found = tally(&records, west_id, east_id).unwrap();
        assert_eq!(
            (found.west.fulls.len(), found.east.fulls.len()),
            (FULLS, FULLS)
        );
        assert_eq!(
            (found.west.appearances.len(), found.east.appearances.len()),
            (WEST_APPEARANCES, EAST_APPEARANCES)
        );
        assert_eq!(
            (found.west.animations.len(), found.east.animations.len()),
            (WEST_ANIMATIONS, EAST_ANIMATIONS)
        );
        assert!(found.east_kills.len() >= FERROAN_KILLS);
        for seen in found
            .west
            .fulls
            .iter()
            .chain(&found.east.fulls)
            .chain(&found.west.appearances)
            .chain(&found.east.appearances)
        {
            assert_eq!(seen.flags & 0xc0, RELIABLE_ZERO);
        }
        for seen in found.west.animations.iter().chain(&found.east.animations) {
            assert_eq!((seen.flags & 0xf0, seen.extra), (RELIABLE, 0));
        }
        for seen in &found.east_kills {
            assert_eq!(seen.flags & 0xc0, RELIABLE);
            assert_eq!(seen.message_body, found.east_kills[0].message_body);
        }
        let stand = [(Uuid::from_u128(0x2408fe9e_df1d_1d7d_f4ff_1384fa7b350f), 1)];
        assert!(found.west.lists.iter().all(|list| list.as_slice() == stand));
        assert!(found.east.lists.iter().all(|list| list.as_slice() == stand));
    }

    /// A late heartbeat moves the Jolt ratio off 1. The masked body is the
    /// same, and a change past the masked fields still shows.
    #[test]
    fn the_time_dilation_word_is_folded() {
        use ferroan_protocol::msgs::object_update::{ObjectData, RegionData};
        let update = |time_dilation: u16, crc: u32| ObjectUpdate {
            region_data: RegionData {
                region_handle: 7,
                time_dilation,
            },
            object_data: vec![ObjectData {
                id: 9,
                crc,
                p_code: PCODE_AVATAR,
                object_data: vec![1; 76],
                ..ObjectData::default()
            }],
            ..ObjectUpdate::default()
        };
        let full = masked_full(&update(u16::MAX, 1)).unwrap();
        assert_eq!(masked_full(&update(0xfff0, 1)).unwrap(), full);
        assert_eq!(masked_full(&update(0, 1)).unwrap(), full);
        assert_ne!(masked_full(&update(0xfff0, 2)).unwrap(), full);
    }
}

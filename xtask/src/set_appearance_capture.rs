// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The walker's `AgentSetAppearance` post and the region's rebroadcast
//! `AvatarAppearance` from a Ferroan `set-appearance` run, against the
//! `set_appearance` section of `fixtures/viewer-bakes/cases.json`: the wire
//! entry the pinned viewer's bake pass sends (`incoming_hex`, 142 bytes) and
//! the `GetBakesBytes` look the pin's appearance path stores and rebroadcasts
//! (`bakes_hex`, 136 bytes).
//!
//! Every captured datagram is read with the re-encode discipline — one that
//! does not re-encode byte for byte is refused — and retransmissions are
//! skipped, as each circuit's own. The post is the owner's one inbound
//! `AgentSetAppearance`; the rebroadcasts are the owner's outbound
//! `AvatarAppearance` at or after the post, and each must carry the recorded
//! entry. The arrival look, which precedes the post, is not one. A C# run
//! finishes the capture without this comparison; the live run itself is
//! pending (no grid authorization), and this module is the check it will be
//! held to.

use std::path::Path;

use ferroan_capture::{Kind, Record, check_udp};
use ferroan_protocol::msgs::{AgentSetAppearance, AvatarAppearance};
use ferroan_protocol::{Msg, PacketFlags, parse_packet};
use uuid::Uuid;

use super::login_capture::object_cross::decode_original;
use super::login_capture::records;

/// The fixture the run is compared against, compiled in.
const FIXTURE: &str = include_str!("../../fixtures/viewer-bakes/cases.json");

/// One captured appearance packet: its time and the texture entry it carried.
#[derive(Debug)]
struct Seen {
    time_ms: u64,
    texture: Vec<u8>,
}

/// The fixture's recorded wire entry and bakes entry, decoded.
fn fixture_entries() -> Result<(Vec<u8>, Vec<u8>), String> {
    let section = serde_json::from_str::<serde_json::Value>(FIXTURE)
        .map_err(|error| format!("the viewer-bakes fixture does not parse: {error}"))?
        .get("set_appearance")
        .cloned()
        .ok_or_else(|| "the viewer-bakes fixture has no set_appearance section".to_string())?;
    let entry = |key: &str| {
        section[key]
            .as_str()
            .ok_or_else(|| format!("the fixture's {key} is not a hex string"))
            .and_then(unhex)
    };
    Ok((entry("incoming_hex")?, entry("bakes_hex")?))
}

fn unhex(text: &str) -> Result<Vec<u8>, String> {
    if !text.len().is_multiple_of(2) {
        return Err("a fixture hex string has an odd length".to_string());
    }
    (0..text.len() / 2)
        .map(|index| {
            u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .map_err(|error| format!("a fixture hex string is not hex: {error}"))
        })
        .collect()
}

/// The owner's posts and rebroadcasts, unresent, in capture order. A packet
/// that does not parse is skipped — `check_udp` has already held the capture
/// to its format — but one that parses and does not re-encode is refused.
fn scan(records: &[Record], owner: Uuid) -> Result<(Vec<Seen>, Vec<Seen>), String> {
    let mut posts = Vec::new();
    let mut backs = Vec::new();
    for record in records {
        let Ok(packet) = parse_packet(&record.bytes) else {
            continue;
        };
        if packet.flags & PacketFlags::RESENT != 0 {
            continue;
        }
        match (record.kind, packet.id) {
            (Kind::UdpIn, id) if id == AgentSetAppearance::ID => {
                let message = decode_original::<AgentSetAppearance>(&packet, &record.bytes)?;
                if message.agent_data.agent_id == owner {
                    posts.push(Seen {
                        time_ms: record.time_ms,
                        texture: message.object_data.texture_entry,
                    });
                }
            }
            (Kind::UdpOut, id) if id == AvatarAppearance::ID => {
                let message = decode_original::<AvatarAppearance>(&packet, &record.bytes)?;
                if message.sender.id == owner {
                    backs.push(Seen {
                        time_ms: record.time_ms,
                        texture: message.object_data.texture_entry,
                    });
                }
            }
            _ => {}
        }
    }
    Ok((posts, backs))
}

/// The judgment the run is held to: one post carrying the fixture's wire
/// entry, and at least one rebroadcast at or after it, each carrying the
/// fixture's `GetBakesBytes` entry.
fn judge(posts: &[Seen], backs: &[Seen], incoming: &[u8], bakes: &[u8]) -> Result<String, String> {
    let [post, ..] = posts else {
        return Err(format!(
            "the capture has {} AgentSetAppearance posts from the owner, not 1",
            posts.len()
        ));
    };
    if post.texture != incoming {
        return Err(format!(
            "the owner's post carries {} texture entry bytes, not the fixture's {}-byte wire entry",
            post.texture.len(),
            incoming.len()
        ));
    }
    let after: Vec<&Seen> = backs
        .iter()
        .filter(|seen| seen.time_ms >= post.time_ms)
        .collect();
    if after.is_empty() {
        return Err("the owner's post drew no AvatarAppearance rebroadcast".to_string());
    }
    for seen in &after {
        if seen.texture != bakes {
            return Err(format!(
                "a rebroadcast carries {} texture entry bytes, not the fixture's {}-byte GetBakesBytes entry",
                seen.texture.len(),
                bakes.len()
            ));
        }
    }
    Ok(format!(
        "set-appearance bytes: the post carries the fixture's {}-byte wire entry and {} rebroadcast(s) after it carry the {}-byte GetBakesBytes entry the pinned C# records",
        incoming.len(),
        after.len(),
        bakes.len()
    ))
}

/// A Ferroan `set-appearance` run's capture against the fixture.
pub(super) fn compare(directory: &Path) -> Result<String, String> {
    let live = records(&directory.join("capture-udp.cap"))?;
    check_udp(&live).map_err(|error| format!("the Ferroan capture: {error}"))?;
    let owner = Uuid::parse_str(crate::live::ESTATE_OWNER)
        .map_err(|_| "estate owner is not a uuid".to_string())?;
    let (incoming, bakes) = fixture_entries()?;
    let (posts, backs) = scan(&live, owner)?;
    judge(&posts, &backs, &incoming, &bakes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_protocol::build_packet;
    use ferroan_protocol::msgs::{agent_set_appearance, avatar_appearance};

    fn owner() -> Uuid {
        Uuid::parse_str(crate::live::ESTATE_OWNER).unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn record(kind: Kind, message: &impl Msg, time_ms: u64) -> Record {
        let mut bytes = Vec::new();
        build_packet(message, 1, true, false, &[], &mut bytes);
        Record {
            kind,
            time_ms,
            bytes,
        }
    }

    fn post(texture: Vec<u8>) -> AgentSetAppearance {
        AgentSetAppearance {
            agent_data: agent_set_appearance::AgentData {
                agent_id: owner(),
                session_id: Uuid::from_u128(2),
                serial_num: 1,
                size: [0.45, 0.6, 1.95].into(),
            },
            wearable_data: Vec::new(),
            object_data: agent_set_appearance::ObjectData {
                texture_entry: texture,
            },
            visual_param: Vec::new(),
            ..Default::default()
        }
    }

    fn appearance(sender: Uuid, texture: Vec<u8>) -> AvatarAppearance {
        AvatarAppearance {
            sender: avatar_appearance::Sender {
                id: sender,
                is_trial: false,
            },
            object_data: avatar_appearance::ObjectData {
                texture_entry: texture,
            },
            ..Default::default()
        }
    }

    #[test]
    fn the_fixture_entries_are_the_recorded_hex() {
        let (incoming, bakes) = fixture_entries().unwrap();
        let section = serde_json::from_str::<serde_json::Value>(FIXTURE).unwrap();
        let section = &section["set_appearance"];
        assert_eq!(hex(&incoming), section["incoming_hex"].as_str().unwrap());
        assert_eq!(hex(&bakes), section["bakes_hex"].as_str().unwrap());
    }

    #[test]
    fn the_post_and_rebroadcast_pass() {
        let (incoming, bakes) = fixture_entries().unwrap();
        let records = [
            record(Kind::UdpOut, &appearance(owner(), vec![0; 64]), 50),
            record(Kind::UdpIn, &post(incoming.clone()), 100),
            record(Kind::UdpOut, &appearance(owner(), bakes.clone()), 2100),
        ];
        let (posts, backs) = scan(&records, owner()).unwrap();
        let line = judge(&posts, &backs, &incoming, &bakes).unwrap();
        assert!(line.contains("1 rebroadcast"), "{line}");
        // The arrival look precedes the post and is not judged.
        assert_eq!(backs.len(), 2);
    }

    #[test]
    fn a_missing_post_a_wrong_entry_or_a_missing_rebroadcast_fails() {
        let (incoming, bakes) = fixture_entries().unwrap();
        let good = record(Kind::UdpIn, &post(incoming.clone()), 100);
        let back = record(Kind::UdpOut, &appearance(owner(), bakes.clone()), 2100);

        // No post at all.
        let (_, backs) = scan(std::slice::from_ref(&back), owner()).unwrap();
        let (incoming2, bakes2) = fixture_entries().unwrap();
        assert!(judge(&[], &backs, &incoming2, &bakes2).is_err());

        // The post carries another entry.
        let wrong = record(Kind::UdpIn, &post(vec![0; 141]), 100);
        let (posts, backs) = scan(&[wrong, back.clone()], owner()).unwrap();
        assert!(judge(&posts, &backs, &incoming, &bakes).is_err());

        // The post is right but draws no rebroadcast.
        let (posts, backs) = scan(std::slice::from_ref(&good), owner()).unwrap();
        assert!(judge(&posts, &backs, &incoming, &bakes).is_err());

        // A rebroadcast that is not the recorded entry.
        let wrong_back = record(Kind::UdpOut, &appearance(owner(), vec![0; 136]), 2100);
        let (posts, backs) = scan(&[good.clone(), wrong_back], owner()).unwrap();
        assert!(judge(&posts, &backs, &incoming, &bakes).is_err());

        // Another agent's appearance is not the walker's.
        let other = record(
            Kind::UdpOut,
            &appearance(Uuid::from_u128(77), bakes.clone()),
            2100,
        );
        let (posts, backs) = scan(&[good, other], owner()).unwrap();
        assert!(judge(&posts, &backs, &incoming, &bakes).is_err());
    }
}

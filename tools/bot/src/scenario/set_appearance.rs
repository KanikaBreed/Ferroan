// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `set-appearance`: the first bot posts one `AgentSetAppearance` carrying
//! the viewer's baked entry from `fixtures/viewer-bakes/cases.json`, and the
//! second bot watches the region store and rebroadcast the look. The pin's
//! appearance path stores and sends `TextureEntry.GetBakesBytes` — the
//! fixture records it as `bakes_hex`, 136 bytes for the fixture's entry, the
//! one shape where the pin's two serializers coincide — so the rebroadcast
//! must carry those bytes and the post must carry the fixture's wire entry
//! (`incoming_hex`, 142 bytes). The broadcast lands two seconds after the
//! edit (`HandleAppearanceUpdateTimer`), reaches every other open viewer and
//! not the setter (`SendAppearanceToAllOtherAgents`), and carries the look's
//! visual parameters with it.
//!
//! **The live run is pending.** No grid authorization exists for this test
//! (AGENTS.md §4), so no run has been recorded. The constants below are the
//! fixture's, pinned by the unit tests at the bottom of this file — including
//! a rebuild of the exact packet `packet_hex` records from the pinned C# —
//! and the capture comparison in `xtask/src/set_appearance_capture.rs` checks
//! a run's wire bytes against the same fixture when someone performs it.

use std::time::{Duration, Instant};

use ferroan_protocol::msgs::{AgentSetAppearance, AvatarAppearance, agent_set_appearance};
use uuid::Uuid;

use super::observer::ObserverSession;
use super::{Harness, enter_observed_pair, finish_observed_walk};

/// The fixture's wire entry (`incoming_hex`): what a viewer's bake pass
/// sends, 142 bytes. The post carries it verbatim.
const INCOMING_HEX: &str = "c228d1cf4b5d4ba884f4899a0796aa979000aaaaaaaa00004000800000000000000b8800aaaaaaaa00004000800000000000000a8400aaaaaaaa0000400080000000000000098200aaaaaaaa0000400080000000000000080000000000000000803f820000002040000000803f000000000000000000000000000000000000000000000000000000000000000000";
/// The fixture's `bakes_hex`: the conversion's `GetBakesBytes`, 136 bytes —
/// the stored look the rebroadcast must carry byte for byte.
const BAKES_HEX: &str = "c228d1cf4b5d4ba884f4899a0796aa979000aaaaaaaa00004000800000000000000b8800aaaaaaaa00004000800000000000000a8400aaaaaaaa0000400080000000000000098200aaaaaaaa0000400080000000000000080000000000000000803f000000803f000000000000000000000000000000000000000000000000000000000000000000";
/// The four baked faces the post's wearable list names, in the fixture's
/// order: cache id and texture index. The region does not read them (it keeps
/// no wearable cache), and a viewer's post carries them.
const BAKED_FACES: [(Uuid, u8); 4] = [
    (
        Uuid::from_u128(0xaaaa_aaaa_0000_4000_8000_0000_0000_0008),
        8,
    ),
    (
        Uuid::from_u128(0xaaaa_aaaa_0000_4000_8000_0000_0000_0009),
        9,
    ),
    (
        Uuid::from_u128(0xaaaa_aaaa_0000_4000_8000_0000_0000_000a),
        10,
    ),
    (
        Uuid::from_u128(0xaaaa_aaaa_0000_4000_8000_0000_0000_000b),
        11,
    ),
];
/// The posted size and visual parameters: the fixture's `size` and
/// `visual_params`.
const SIZE: [f32; 3] = [0.45, 0.6, 1.95];
const VISUAL_PARAMS: [u8; 3] = [9, 8, 7];

/// How long each wait gets: the arrival exchange and the appearance timer's
/// two-second broadcast, login settle included.
const STEP_WAIT: Duration = Duration::from_secs(15);

pub(super) async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (mut owner, mut watcher) =
        enter_observed_pair(http, harness, &harness.owner, &harness.chat).await?;
    let driven = drive(&mut owner, &mut watcher).await;
    let (seen, _) = finish_observed_walk(
        harness,
        watcher,
        &harness.chat,
        owner,
        &harness.owner,
        driven,
        false,
    )
    .await?;
    let count = checked(&seen.appearances)?;
    Ok(format!(
        "set-appearance: pass (the observer saw {count} rebroadcast(s) of the {}-byte GetBakesBytes entry with visual params {VISUAL_PARAMS:?})",
        BAKES_HEX.len() / 2
    ))
}

/// Wait for the watcher to know the walker, post the edit, then wait for the
/// rebroadcast. Both circuits are driven throughout.
async fn drive(owner: &mut ObserverSession, watcher: &mut ObserverSession) -> Result<(), String> {
    // The departure check needs the watcher's local id for the walker, which
    // the arrival's full update carries. The arrival appearances themselves
    // carry a different entry, so they cannot be mistaken for the
    // rebroadcast.
    let deadline = Instant::now() + STEP_WAIT;
    while watcher.seen.local_id.is_none() {
        owner.step().await?;
        watcher.step().await?;
        if Instant::now() >= deadline {
            return Err("the observer never saw the walker's full update".into());
        }
    }
    let agent = owner.session.agent();
    let message = post(agent.agent_id, agent.session_id)?;
    owner
        .session
        .send(&message, true)
        .await
        .map_err(|e| e.to_string())?;
    let before = watcher.seen.appearances.len();
    let expected = unhex(BAKES_HEX)?;
    let deadline = Instant::now() + STEP_WAIT;
    loop {
        owner.step().await?;
        watcher.step().await?;
        let seen = &watcher.seen.appearances;
        if seen.len() > before
            && seen
                .iter()
                .any(|message| message.object_data.texture_entry == expected)
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the observer's {} appearances for the walker never carried the {}-byte bakes entry",
                seen.len(),
                expected.len()
            ));
        }
    }
}

/// The post a viewer's bake pass sends: the fixture's wire entry, its four
/// baked faces in the wearable list, its size and visual parameters, and a
/// serial number that is not zero (the template comment: a value of 0
/// resets). The oracle builds the same packet — `Program.cs` sets the same
/// fields, and the round-trip test below rebuilds its recorded datagram.
fn post(agent_id: Uuid, session_id: Uuid) -> Result<AgentSetAppearance, String> {
    Ok(AgentSetAppearance {
        agent_data: agent_set_appearance::AgentData {
            agent_id,
            session_id,
            serial_num: 1,
            size: SIZE.into(),
        },
        wearable_data: BAKED_FACES
            .iter()
            .map(
                |(cache_id, texture_index)| agent_set_appearance::WearableData {
                    cache_id: *cache_id,
                    texture_index: *texture_index,
                },
            )
            .collect(),
        object_data: agent_set_appearance::ObjectData {
            texture_entry: unhex(INCOMING_HEX)?,
        },
        visual_param: VISUAL_PARAMS
            .iter()
            .map(|param_value| agent_set_appearance::VisualParam {
                param_value: *param_value,
            })
            .collect(),
        ..Default::default()
    })
}

/// The rebroadcasts that carry the recorded bakes entry: at least one, and
/// each one carrying the posted visual parameters — the look the region
/// stored is the look the region sends.
fn checked(appearances: &[AvatarAppearance]) -> Result<usize, String> {
    let expected = unhex(BAKES_HEX)?;
    let matched: Vec<&AvatarAppearance> = appearances
        .iter()
        .filter(|message| message.object_data.texture_entry == expected)
        .collect();
    if matched.is_empty() {
        return Err(format!(
            "the observer saw {} appearances for the walker, none carrying the {}-byte bakes entry",
            appearances.len(),
            expected.len()
        ));
    }
    for message in &matched {
        let seen: Vec<u8> = message
            .visual_param
            .iter()
            .map(|param| param.param_value)
            .collect();
        if seen != VISUAL_PARAMS {
            return Err(format!(
                "a rebroadcast carried visual params {seen:?}, not the posted {VISUAL_PARAMS:?}"
            ));
        }
    }
    Ok(matched.len())
}

/// The constants are the fixture's own, pinned by
/// `the_constants_match_the_fixture` and the packet rebuild test, so a
/// malformed one surfaces as an error rather than a wrong look.
fn unhex(text: &str) -> Result<Vec<u8>, String> {
    if !text.len().is_multiple_of(2) {
        return Err("a fixture constant has an odd hex length".to_string());
    }
    (0..text.len() / 2)
        .map(|index| {
            u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .map_err(|error| format!("a fixture constant is not hex: {error}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_protocol::build_packet;

    /// The fixture the constants are pinned to, compiled in.
    const FIXTURE: &str = include_str!("../../../../fixtures/viewer-bakes/cases.json");

    fn section() -> serde_json::Value {
        serde_json::from_str::<serde_json::Value>(FIXTURE)
            .unwrap()
            .get("set_appearance")
            .cloned()
            .unwrap_or_default()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The oracle's fixed ids (`Program.cs`: Agent …01, Session …02), so the
    /// rebuild test produces the exact packet `packet_hex` records.
    const ORACLE_AGENT: Uuid = Uuid::from_u128(1);
    const ORACLE_SESSION: Uuid = Uuid::from_u128(2);

    #[test]
    fn the_constants_match_the_fixture() {
        let section = section();
        assert_eq!(INCOMING_HEX, section["incoming_hex"].as_str().unwrap());
        assert_eq!(BAKES_HEX, section["bakes_hex"].as_str().unwrap());
        let size = section["size"].as_array().unwrap();
        assert_eq!(size.len(), SIZE.len());
        for (index, axis) in size.iter().enumerate() {
            assert_eq!(
                axis.as_f64().unwrap() as f32,
                SIZE[index],
                "size axis {index}"
            );
        }
        let params = section["visual_params"].as_array().unwrap();
        assert_eq!(params.len(), VISUAL_PARAMS.len());
        for (index, param) in params.iter().enumerate() {
            assert_eq!(
                param.as_u64(),
                Some(VISUAL_PARAMS[index] as u64),
                "param {index}"
            );
        }
        let faces = section["baked_faces"].as_array().unwrap();
        assert_eq!(faces.len(), BAKED_FACES.len());
        for ((id, texture_index), recorded) in BAKED_FACES.iter().zip(faces.iter()) {
            assert_eq!(recorded["index"].as_u64(), Some(*texture_index as u64));
            assert_eq!(recorded["id"].as_str(), Some(id.to_string().as_str()));
        }
    }

    /// The rebuilt packet is the datagram the pinned C# records, header and
    /// zero-coding included: the constants land in the fields the region
    /// reads, in the wire order the pin writes.
    #[test]
    fn the_post_rebuilds_the_recorded_packet() {
        let message = post(ORACLE_AGENT, ORACLE_SESSION).unwrap();
        let mut bytes = Vec::new();
        build_packet(&message, 1, true, false, &[], &mut bytes);
        assert_eq!(
            hex(&bytes),
            section()["packet_hex"].as_str().unwrap(),
            "the rebuilt AgentSetAppearance differs from the pinned C# datagram"
        );
    }

    /// `checked` accepts the recorded rebroadcast, rejects a missing entry,
    /// a wrong entry and wrong parameters.
    #[test]
    fn the_check_rejects_a_missing_or_wrong_rebroadcast() {
        let appearance = |texture: Vec<u8>, params: Vec<u8>| AvatarAppearance {
            sender: ferroan_protocol::msgs::avatar_appearance::Sender {
                id: Uuid::from_u128(9),
                is_trial: false,
            },
            object_data: ferroan_protocol::msgs::avatar_appearance::ObjectData {
                texture_entry: texture,
            },
            visual_param: params
                .into_iter()
                .map(
                    |param_value| ferroan_protocol::msgs::avatar_appearance::VisualParam {
                        param_value,
                    },
                )
                .collect(),
            ..Default::default()
        };
        let bakes = unhex(BAKES_HEX).unwrap();
        let params = VISUAL_PARAMS.to_vec();
        assert_eq!(
            checked(&[appearance(bakes.clone(), params.clone())]).unwrap(),
            1
        );
        // The arrival look is a different entry and never satisfies the check.
        assert!(checked(&[appearance(vec![0; 64], params.clone())]).is_err());
        assert!(checked(&[]).is_err());
        // A rebroadcast with other parameters fails even with the right entry.
        assert!(checked(&[appearance(bakes, vec![1, 2, 3])]).is_err());
    }
}

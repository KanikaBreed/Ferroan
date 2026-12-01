// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/Avatar/AvatarFactory/AvatarFactoryModule.cs
//     (Client_OnRequestWearables, ValidateBakedTextureCache)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (SendWearables, HandleAgentTextureCached)
//   Source/OpenSim.Framework/WearableCacheItem.cs
//   Source/OpenSim.Framework/AvatarWearable.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Viewer bake replies on the circuit, and the pure baked-texture cache check.
//!
//! Wearables wait [`WEARABLES_DELAY`] and then list the seated appearance.
//! The cached-texture reply follows `HandleAgentTextureCached`. The cache
//! check is the pure form of `ValidateBakedTextureCache`. Arrival does not
//! call it.

#![cfg_attr(not(test), allow(dead_code))]

use ferroan_protocol::msgs::{
    AgentCachedTextureResponse, AgentWearablesUpdate, agent_cached_texture_response,
    agent_wearables_update,
};
use ferroan_protocol::{Msg, Writer};
use std::time::Duration;
use uuid::Uuid;

/// `AvatarAppearance.TEXTURE_COUNT`.
pub const TEXTURE_COUNT: usize = 45;
/// `AvatarAppearance.BAKES_COUNT_PV7`. The fs-junk rule starts at this loop index.
pub const BAKES_COUNT_PV7: usize = 6;
/// `AvatarAppearance.BAKE_INDICES`.
pub const BAKE_INDICES: [usize; 11] = [8, 9, 10, 11, 19, 20, 40, 41, 42, 43, 44];
/// `AvatarWearable.LEGACY_VERSION_MAX_WEARABLES`.
pub const LEGACY_SLOTS: usize = 15;
/// `Client_OnRequestWearables` sleeps this long before `SendWearables`.
pub const WEARABLES_DELAY: Duration = Duration::from_secs(4);
/// Pending wearable replies kept for one circuit. A newer request past this is dropped.
pub const MAX_PENDING_WEARABLES: usize = 8;

/// One worn item in a slot. `Add` keeps at most five, in the order they were added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WornLayer {
    pub item: Uuid,
    pub asset: Uuid,
}

/// One wearable-cache entry. `TextureIndex` is the vector position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheItem {
    pub cache_id: Uuid,
    pub texture_id: Uuid,
}

/// Appearance the circuit answers with. `cache` is `WearableCacheItems`, absent when null.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BakeSnapshot {
    pub serial: i32,
    pub slots: Vec<Vec<WornLayer>>,
    pub cache: Option<Vec<CacheItem>>,
}

impl BakeSnapshot {
    /// `AvatarWearable.DefaultWearables` and a null wearable cache. Serial starts at 0.
    pub fn constructor() -> Self {
        let mut slots = vec![Vec::new(); LEGACY_SLOTS];
        let layers = [
            (0, BODY_ITEM, BODY_ASSET),
            (1, SKIN_ITEM, SKIN_ASSET),
            (2, HAIR_ITEM, HAIR_ASSET),
            (3, EYES_ITEM, EYES_ASSET),
            (4, SHIRT_ITEM, SHIRT_ASSET),
            (5, PANTS_ITEM, PANTS_ASSET),
        ];
        for (slot, item, asset) in layers {
            slots[slot].push(WornLayer {
                item: Uuid::from_bytes(item),
                asset: Uuid::from_bytes(asset),
            });
        }
        Self {
            serial: 0,
            slots,
            cache: None,
        }
    }
}

const BODY_ITEM: [u8; 16] = [
    0x66, 0xc4, 0x1e, 0x39, 0x38, 0xf9, 0xf7, 0x5a, 0x02, 0x4e, 0x58, 0x59, 0x89, 0xbf, 0xab, 0xa9,
];
const BODY_ASSET: [u8; 16] = [
    0x66, 0xc4, 0x1e, 0x39, 0x38, 0xf9, 0xf7, 0x5a, 0x02, 0x4e, 0x58, 0x59, 0x89, 0xbf, 0xab, 0x73,
];
const SKIN_ITEM: [u8; 16] = [
    0x77, 0xc4, 0x1e, 0x39, 0x38, 0xf9, 0xf7, 0x5a, 0x02, 0x4e, 0x58, 0x59, 0x89, 0xbf, 0xab, 0xc9,
];
const SKIN_ASSET: [u8; 16] = [
    0x77, 0xc4, 0x1e, 0x39, 0x38, 0xf9, 0xf7, 0x5a, 0x02, 0x4e, 0x58, 0x59, 0x89, 0xbb, 0xab, 0xbb,
];
const HAIR_ITEM: [u8; 16] = [
    0xd3, 0x42, 0xe6, 0xc1, 0xb9, 0xd2, 0x11, 0xdc, 0x95, 0xff, 0x08, 0x00, 0x20, 0x0c, 0x9a, 0x66,
];
const HAIR_ASSET: [u8; 16] = [
    0xd3, 0x42, 0xe6, 0xc0, 0xb9, 0xd2, 0x11, 0xdc, 0x95, 0xff, 0x08, 0x00, 0x20, 0x0c, 0x9a, 0x66,
];
const EYES_ITEM: [u8; 16] = [
    0xcd, 0xc3, 0x10, 0x54, 0xee, 0xd8, 0x40, 0x21, 0x99, 0x4f, 0x4e, 0x0c, 0x6e, 0x86, 0x1b, 0x50,
];
const EYES_ASSET: [u8; 16] = [
    0x4b, 0xb6, 0xfa, 0x4d, 0x1c, 0xd2, 0x49, 0x8a, 0xa8, 0x4c, 0x95, 0xc1, 0xa0, 0xe7, 0x45, 0xa7,
];
const SHIRT_ITEM: [u8; 16] = [
    0x77, 0xc4, 0x1e, 0x39, 0x38, 0xf9, 0xf7, 0x5a, 0x00, 0x00, 0x58, 0x59, 0x89, 0xbf, 0x00, 0x00,
];
const SHIRT_ASSET: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x38, 0xf9, 0x11, 0x11, 0x02, 0x4e, 0x22, 0x22, 0x22, 0x11, 0x11, 0x10,
];
const PANTS_ITEM: [u8; 16] = [
    0x77, 0xc4, 0x1e, 0x39, 0x38, 0xf9, 0xf7, 0x5a, 0x00, 0x00, 0x58, 0x59, 0x89, 0x2f, 0x11, 0x11,
];
const PANTS_ASSET: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x38, 0xf9, 0x11, 0x11, 0x02, 0x4e, 0x22, 0x22, 0x22, 0x11, 0x11, 0x20,
];

pub fn default_texture() -> Uuid {
    Uuid::from_bytes(crate::DEFAULT_AVATAR_TEXTURE)
}

/// `SendWearables`. Slot order, then layer order. The serial is cast to `uint`.
pub fn wearables_update(
    agent: Uuid,
    session: Uuid,
    snapshot: &BakeSnapshot,
) -> AgentWearablesUpdate {
    let mut message = AgentWearablesUpdate::default();
    message.agent_data.agent_id = agent;
    message.agent_data.session_id = session;
    message.agent_data.serial_num = snapshot.serial as u32;
    for (slot, layers) in snapshot.slots.iter().enumerate() {
        let Ok(kind) = u8::try_from(slot) else {
            break;
        };
        for layer in layers {
            message
                .wearable_data
                .push(agent_wearables_update::WearableData {
                    item_id: layer.item,
                    asset_id: layer.asset,
                    wearable_type: kind,
                });
        }
    }
    message
}

/// `HandleAgentTextureCached` once a presence exists. A null cache answers zeros.
pub fn cached_texture_response(
    agent: Uuid,
    session: Uuid,
    serial: i32,
    cache: Option<&[CacheItem]>,
    queries: &[(Uuid, u8)],
) -> AgentCachedTextureResponse {
    let mut message = AgentCachedTextureResponse::default();
    message.agent_data.agent_id = agent;
    message.agent_data.session_id = session;
    message.agent_data.serial_num = serial;
    for (id, index) in queries {
        let texture_id = match cache {
            None => Uuid::nil(),
            Some(items) => {
                let idx = usize::from(*index);
                if idx < items.len() && items[idx].cache_id == *id {
                    items[idx].texture_id
                } else {
                    Uuid::nil()
                }
            }
        };
        message
            .wearable_data
            .push(agent_cached_texture_response::WearableData {
                texture_id,
                texture_index: *index,
                host_name: Vec::new(),
            });
    }
    message
}

/// Encode the message number and body. The caller frames it.
pub fn message_bytes<M: Msg>(message: &M) -> Vec<u8> {
    let mut writer = Writer::new();
    M::ID.encode(&mut writer.buf);
    message.encode_body(&mut writer);
    writer.buf
}

/// Frame `payload` as a reliable sequence-1 datagram. `zerocoded` follows
/// `SendPacketData`: the coded form is kept only when it is not larger.
pub fn framed(payload: &[u8], zerocoded: bool) -> Vec<u8> {
    let mut out = Vec::new();
    ferroan_protocol::packet::build_raw(payload, zerocoded, 1, true, false, &[], &mut out);
    out
}

/// One bake the external module returned. `has_asset` is `TextureAsset != null`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalBake {
    pub index: usize,
    pub texture_id: Uuid,
    pub cache_id: Uuid,
    pub has_asset: bool,
}

/// Inputs of `ValidateBakedTextureCache`. Lengths other than [`TEXTURE_COUNT`]
/// stay unchanged and count as invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidateInput {
    pub npc: bool,
    pub region_bakes: bool,
    pub has_cache: bool,
    pub cached_assets: Vec<Uuid>,
    pub wearable_cache: Option<Vec<CacheItem>>,
    pub faces: Vec<Option<Uuid>>,
    pub external: Option<Vec<ExternalBake>>,
}

/// Faces, wearable cache and assets `Cache` stored, after the check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidateOutput {
    pub valid: bool,
    pub faces: Vec<Option<Uuid>>,
    pub wearable_cache: Option<Vec<CacheItem>>,
    pub stored: Vec<Uuid>,
}

/// `AvatarFactoryModule.ValidateBakedTextureCache` without a scene.
///
/// An NPC returns first. A region that bakes for the agent returns next.
/// A missing asset cache returns invalid and changes nothing. A null wearable
/// cache becomes the default zero items and does not run the hit loop.
pub fn validate_baked_texture_cache(mut input: ValidateInput) -> ValidateOutput {
    if input.npc || input.region_bakes || !input.has_cache {
        return ValidateOutput {
            valid: input.npc || input.region_bakes,
            faces: input.faces,
            wearable_cache: input.wearable_cache,
            stored: Vec::new(),
        };
    }
    if input.faces.len() != TEXTURE_COUNT {
        return unchanged(input);
    }
    let cache_was_null = input.wearable_cache.is_none();
    let mut items = match input.wearable_cache.take() {
        None => vec![CacheItem::default(); TEXTURE_COUNT],
        Some(items) if items.len() == TEXTURE_COUNT => items,
        Some(items) => {
            input.wearable_cache = Some(items);
            return unchanged(input);
        }
    };
    let mut faces = input.faces;
    let mut hits = 0usize;
    let mut wearable_cache_valid = !cache_was_null;
    if !cache_was_null {
        let default_texture = default_texture();
        for (step, index) in BAKE_INDICES.iter().copied().enumerate() {
            let face = faces[index];
            if face.is_none() || face == Some(default_texture) {
                items[index].cache_id = Uuid::nil();
                items[index].texture_id = default_texture;
                hits += 1;
                continue;
            }
            if let Some(texture) = face.filter(|texture| !texture.is_nil()) {
                if step >= BAKES_COUNT_PV7 && items[index].cache_id.is_nil() {
                    faces[index] = None;
                    items[index].cache_id = Uuid::nil();
                    items[index].texture_id = default_texture;
                    hits += 1;
                    continue;
                }
                if texture == items[index].texture_id && input.cached_assets.contains(&texture) {
                    hits += 1;
                    continue;
                }
            }
            items[index].cache_id = Uuid::nil();
            items[index].texture_id = default_texture;
            wearable_cache_valid = false;
        }
    }
    let mut stored = Vec::new();
    if !wearable_cache_valid && let Some(external) = input.external {
        apply_external(&mut faces, &mut items, &external, &mut stored, &mut hits);
    }
    ValidateOutput {
        valid: hits >= BAKE_INDICES.len(),
        faces,
        wearable_cache: Some(items),
        stored,
    }
}

fn unchanged(input: ValidateInput) -> ValidateOutput {
    ValidateOutput {
        valid: false,
        faces: input.faces,
        wearable_cache: input.wearable_cache,
        stored: Vec::new(),
    }
}

fn apply_external(
    faces: &mut [Option<Uuid>],
    items: &mut [CacheItem],
    external: &[ExternalBake],
    stored: &mut Vec<Uuid>,
    hits: &mut usize,
) {
    let mut has_asset = [false; TEXTURE_COUNT];
    for bake in external {
        if bake.index < TEXTURE_COUNT && bake.has_asset {
            items[bake.index].texture_id = bake.texture_id;
            items[bake.index].cache_id = bake.cache_id;
            stored.push(bake.texture_id);
            has_asset[bake.index] = true;
        }
    }
    *hits = 0;
    let default_texture = default_texture();
    for index in BAKE_INDICES {
        if !has_asset[index] {
            if index == 19 || faces[index].is_none() || faces[index] == Some(default_texture) {
                *hits += 1;
            }
            items[index].texture_id = default_texture;
            items[index].cache_id = Uuid::nil();
            continue;
        }
        faces[index] = Some(items[index].texture_id);
        *hits += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> serde_json::Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/viewer-bakes/cases.json"
        );
        let text = std::fs::read_to_string(path).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn uuid(text: &str) -> Uuid {
        Uuid::parse_str(text).unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            out.push(DIGITS[(byte >> 4) as usize] as char);
            out.push(DIGITS[(byte & 0xf) as usize] as char);
        }
        out
    }

    #[test]
    fn constructor_matches_the_default_wearables_case() {
        let document = fixture();
        let case = document["wearables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "defaults")
            .unwrap();
        let snapshot = BakeSnapshot::constructor();
        let mut layers = Vec::new();
        for (slot, worn) in snapshot.slots.iter().enumerate() {
            for layer in worn {
                layers.push((slot, layer.item, layer.asset));
            }
        }
        let expected: Vec<(usize, Uuid, Uuid)> = case["layers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|layer| {
                (
                    layer["type"].as_u64().unwrap() as usize,
                    uuid(layer["item"].as_str().unwrap()),
                    uuid(layer["asset"].as_str().unwrap()),
                )
            })
            .collect();
        assert_eq!(layers, expected);
        assert_eq!(snapshot.serial, 0);
        assert!(snapshot.cache.is_none());
        assert_eq!(
            default_texture(),
            uuid(document["default_texture"].as_str().unwrap())
        );
    }

    #[test]
    fn wearables_datagrams_match_the_pinned_packets() {
        let document = fixture();
        for case in document["wearables"].as_array().unwrap() {
            let mut slots = vec![Vec::new(); LEGACY_SLOTS];
            for layer in case["layers"].as_array().unwrap() {
                let slot = layer["type"].as_u64().unwrap() as usize;
                slots[slot].push(WornLayer {
                    item: uuid(layer["item"].as_str().unwrap()),
                    asset: uuid(layer["asset"].as_str().unwrap()),
                });
            }
            let snapshot = BakeSnapshot {
                serial: case["serial"].as_i64().unwrap() as i32,
                slots,
                cache: None,
            };
            let message = wearables_update(
                uuid(case["agent"].as_str().unwrap()),
                uuid(case["session"].as_str().unwrap()),
                &snapshot,
            );
            let framed = framed(&message_bytes(&message), true);
            assert_eq!(
                hex(&framed),
                case["datagram"].as_str().unwrap(),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn cached_texture_datagrams_match_the_pinned_packets() {
        let document = fixture();
        for case in document["cached"].as_array().unwrap() {
            if !case["present"].as_bool().unwrap() {
                assert!(case["datagram"].is_null(), "{}", case["name"]);
                continue;
            }
            let cache = case.get("cache_len").map(|length| {
                let mut items = vec![CacheItem::default(); length.as_u64().unwrap() as usize];
                for item in case["cache_items"].as_array().unwrap() {
                    let index = item["index"].as_u64().unwrap() as usize;
                    items[index] = CacheItem {
                        cache_id: uuid(item["cache_id"].as_str().unwrap()),
                        texture_id: uuid(item["texture_id"].as_str().unwrap()),
                    };
                }
                items
            });
            let queries: Vec<(Uuid, u8)> = case["queries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|query| {
                    (
                        uuid(query["id"].as_str().unwrap()),
                        query["index"].as_u64().unwrap() as u8,
                    )
                })
                .collect();
            let message = cached_texture_response(
                uuid(case["agent"].as_str().unwrap()),
                uuid(case["session"].as_str().unwrap()),
                case["serial"].as_i64().unwrap() as i32,
                cache.as_deref(),
                &queries,
            );
            let framed = framed(&message_bytes(&message), true);
            assert_eq!(
                hex(&framed),
                case["datagram"].as_str().unwrap(),
                "{}",
                case["name"]
            );
        }
    }

    fn uuid_list(value: &serde_json::Value) -> Vec<Uuid> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|item| uuid(item.as_str().unwrap()))
            .collect()
    }

    fn faces_of(value: &serde_json::Value) -> Vec<Option<Uuid>> {
        let mut faces = vec![None; TEXTURE_COUNT];
        for (index, texture) in value.as_object().unwrap() {
            let index: usize = index.parse().unwrap();
            faces[index] = Some(uuid(texture.as_str().unwrap()));
        }
        faces
    }

    fn faces_after(value: &serde_json::Value) -> Vec<Option<Uuid>> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().map(uuid))
            .collect()
    }

    fn cache_after(value: &serde_json::Value) -> Option<Vec<CacheItem>> {
        if value.is_null() {
            return None;
        }
        Some(
            value
                .as_array()
                .unwrap()
                .iter()
                .map(|item| CacheItem {
                    cache_id: uuid(item["cache_id"].as_str().unwrap()),
                    texture_id: uuid(item["texture_id"].as_str().unwrap()),
                })
                .collect(),
        )
    }

    #[test]
    fn validate_matches_the_pinned_scene() {
        let document = fixture();
        for case in document["validate"].as_array().unwrap() {
            let wearable_cache = if case["wearable_cache"].is_null() {
                None
            } else {
                let mut items = vec![CacheItem::default(); TEXTURE_COUNT];
                for item in case["cache_items"].as_array().unwrap() {
                    let index = item["index"].as_u64().unwrap() as usize;
                    items[index] = CacheItem {
                        cache_id: uuid(item["cache_id"].as_str().unwrap()),
                        texture_id: uuid(item["texture_id"].as_str().unwrap()),
                    };
                }
                Some(items)
            };
            let external = if case["external"].is_null() {
                None
            } else {
                Some(
                    case["external"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|item| ExternalBake {
                            index: item["index"].as_u64().unwrap() as usize,
                            texture_id: uuid(item["texture_id"].as_str().unwrap()),
                            cache_id: uuid(item["cache_id"].as_str().unwrap()),
                            has_asset: item["has_asset"].as_bool().unwrap(),
                        })
                        .collect(),
                )
            };
            let output = validate_baked_texture_cache(ValidateInput {
                npc: case["npc"].as_bool().unwrap(),
                region_bakes: case["region_bakes"].as_bool().unwrap(),
                has_cache: case["has_cache"].as_bool().unwrap(),
                cached_assets: uuid_list(&case["cached_assets"]),
                wearable_cache,
                faces: faces_of(&case["faces"]),
                external,
            });
            assert_eq!(
                output.valid,
                case["result"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
            assert_eq!(
                output.faces,
                faces_after(&case["faces_after"]),
                "{}",
                case["name"]
            );
            assert_eq!(
                output.wearable_cache,
                cache_after(&case["cache_after"]),
                "{}",
                case["name"]
            );
            assert_eq!(
                output.stored,
                uuid_list(&case["stored"]),
                "{}",
                case["name"]
            );
        }
    }
}

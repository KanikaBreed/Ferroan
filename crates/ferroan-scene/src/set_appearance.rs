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
//     (SetAppearance 201 and 221, QueueAppearanceSave 387, QueueAppearanceSend
//      377, HandleAppearanceUpdateTimer 830, SaveAppearance 884,
//      FlushAppearanceSaveOnClose 132)
//   Source/OpenSim.Framework/AvatarAppearance.cs (SetVisualParams 421,
//     SetTextureEntries 378, SetSize 488)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (HandlerAgentSetAppearance 9332, SendAppearance 4605)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (SendAppearanceToAllOtherAgents 4529, SendAppearanceToAgentNF 4560)
//   OpenMetaverse/Primitives/TextureEntry.cs (GetBakesBytes, which equals
//     GetBytes here) at OpenSim-NGC/libopenmetaverse
//     a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//     (AvatarFactoryModule.cs is identical at Pin10 7dbaf74dd6)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `AgentSetAppearance`: apply the viewer's visual parameters, baked texture
//! entry and size to the presence, then queue the deferred save and send.
//!
//! `AvatarFactoryModule.SetAppearance` runs under one lock: `SetVisualParams`
//! and `SetTextureEntries` each report whether anything changed, an NPC sends
//! and skips the save, and a change queues `QueueAppearanceSave` (`DelayBefore
//! AppearanceSave`, 5 s) while `QueueAppearanceSend` (`DelayBeforeAppearance
//! Send`, 2 s) is always queued. The update timer fires the send first (the
//! appearance to every other viewer) and then the save (the avatar row through
//! `setavatar`), and `FlushAppearanceSaveOnClose` writes a pending save before
//! the presence is removed.
//!
//! The pure parts of that are here. The frame owns the deadlines, the look and
//! the channel; this module is the arithmetic and the job shapes.

use ferroan_types::{TextureEntry, TextureFaceSet, WireError};
use uuid::Uuid;

/// `AppearanceManager.DEFAULT_AVATAR_TEXTURE`, RFC byte order. A face whose id
/// is this is absent for `SetTextureEntries`, and `converted` is seeded with it.
pub const DEFAULT_AVATAR_TEXTURE: Uuid = Uuid::from_bytes([
    0xc2, 0x28, 0xd1, 0xcf, 0x4b, 0x5d, 0x4b, 0xa8, 0x84, 0xf4, 0x89, 0x9a, 0x07, 0x96, 0xaa, 0x97,
]);

/// `AvatarAppearance.TEXTURE_COUNT`.
const TEXTURE_COUNT: usize = ferroan_types::MAX_FACES;

/// One `AgentSetAppearance` as `HandlerAgentSetAppearance` reads it. The
/// texture entry is the packet's payload (the `Variable 2` field without its
/// length prefix), empty when the viewer sent none of more than one byte.
#[derive(Clone, Debug, PartialEq)]
pub struct SetAppearanceInput {
    /// `AgentData.Size`, the avatar size the viewer asks for.
    pub size: [f32; 3],
    /// `VisualParam[].ParamValue`, in order.
    pub visual_params: Vec<u8>,
    /// `ObjectData.TextureEntry`, the baked texture entry bytes, or empty.
    pub texture_entry: Vec<u8>,
}

/// `SetVisualParams` (AvatarAppearance.cs 421). A different length is a change
/// and replaces the list; otherwise any differing byte is a change. The pinned
/// code does not recompute the height here (`SetHeight` is commented out).
pub fn apply_visual_params(current: &[u8], incoming: &[u8]) -> (Vec<u8>, bool) {
    if current.len() != incoming.len() {
        return (incoming.to_vec(), true);
    }
    if current == incoming {
        return (current.to_vec(), false);
    }
    (incoming.to_vec(), true)
}

/// What `SetTextureEntries` (AvatarAppearance.cs 378) produced.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureApply {
    /// `GetBakesBytes` of the new texture when it changed, else the current
    /// bytes unchanged.
    pub texture: Vec<u8>,
    /// True when a face id was copied or a non-default face was cleared.
    pub changed: bool,
}

/// `SetTextureEntries` plus `GetBakesBytes`.
///
/// `converted` starts as `new TextureEntry(DEFAULT_AVATAR_TEXTURE)` and takes
/// only the `TextureID` of each incoming face that is not the default, so the
/// result keeps the default entry's other attributes. A face the viewer sends
/// as the default clears a current non-default face (it is left out of
/// `converted`, and `changed` is set). The current entry is read back from its
/// `GetBakesBytes`, which round-trips.
///
/// `current` is the look's texture bytes; `incoming` is the packet payload,
/// already bounded by `texture.bytes` inside `TextureEntry::from_bytes`.
pub fn apply_texture_entries(current: &[u8], incoming: &[u8]) -> Result<TextureApply, WireError> {
    let incoming_entry = TextureEntry::from_bytes(incoming)?;
    let current_entry = TextureEntry::from_bytes(current)?;
    let mut converted = TextureEntry::new(DEFAULT_AVATAR_TEXTURE);
    let mut changed = false;
    for index in 0..TEXTURE_COUNT {
        // `GetFace(i)` on an absent face reads the default id, so an absent
        // incoming face is the default and is not copied.
        let new_id = incoming_entry
            .face_view(index)
            .map_or(DEFAULT_AVATAR_TEXTURE, |face| face.texture_id);
        let cur = current_entry.face_view(index);
        if new_id == DEFAULT_AVATAR_TEXTURE {
            if let Some(cur) = cur
                && cur.texture_id != DEFAULT_AVATAR_TEXTURE
            {
                changed = true;
            }
            continue;
        }
        converted.apply_face(
            index,
            &TextureFaceSet {
                texture_id: Some(new_id),
                ..TextureFaceSet::default()
            },
        )?;
        match cur {
            None => changed = true,
            Some(cur) if cur.texture_id != new_id => changed = true,
            Some(_) => {}
        }
    }
    Ok(TextureApply {
        texture: if changed {
            converted.to_bytes()
        } else {
            current.to_vec()
        },
        changed,
    })
}

/// `SetSize` (AvatarAppearance.cs 488). Each axis is clamped to 0.1..=32 by
/// the two comparisons the pinned code uses, so a NaN stays NaN (neither
/// comparison is true, and `f32::clamp` returns a NaN argument unchanged); the
/// height is the Z of the clamped size and `AvatarHeight` is that height.
pub fn apply_size(size: [f32; 3]) -> ([f32; 3], f32) {
    let clamped = size.map(|axis| axis.clamp(0.1, 32.0));
    (clamped, clamped[2])
}

/// A job the frame hands the region's save worker: `SaveAppearance` for one
/// agent. The worker re-reads the stored row (`getavatar`), replaces its visual
/// parameters and height with these — the look's values when the save is due,
/// as C# resolves the presence when the timer fires — and writes it back
/// through `setavatar`. The frame keeps no stored record, so a departure needs
/// no cleanup job: the row outlives the presence and the worker reads it then.
#[derive(Clone, Debug, PartialEq)]
pub struct AppearanceSave {
    pub agent: Uuid,
    pub visual_params: Vec<u8>,
    pub height: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default entry has no faces, so `GetBakesBytes` is the 64-byte
    /// default bake and nothing changed.
    #[test]
    fn a_default_entry_clears_nothing_and_changes_nothing() {
        let current = default_bake();
        let apply = apply_texture_entries(&current, &default_bake()).unwrap();
        assert!(!apply.changed);
        assert_eq!(apply.texture, current);
    }

    /// Faces 8..=11 carrying baked ids, as a viewer's bake entry serialises.
    /// The C# run of `HandlerAgentSetAppearance` over these bytes produces the
    /// 136-byte entry the fixtures record (`viewer_bakes` oracle).
    #[test]
    fn baked_faces_are_copied_onto_the_default_entry() {
        let baked = [
            "aaaaaaaa-0000-4000-8000-000000000008",
            "aaaaaaaa-0000-4000-8000-000000000009",
            "aaaaaaaa-0000-4000-8000-00000000000a",
            "aaaaaaaa-0000-4000-8000-00000000000b",
        ];
        let mut incoming = TextureEntry::new(DEFAULT_AVATAR_TEXTURE);
        for (offset, id) in baked.iter().enumerate() {
            incoming
                .apply_face(
                    8 + offset,
                    &TextureFaceSet {
                        texture_id: Some(id.parse().unwrap()),
                        ..TextureFaceSet::default()
                    },
                )
                .unwrap();
        }
        let bytes = incoming.to_bytes();
        let apply = apply_texture_entries(&default_bake(), &bytes).unwrap();
        assert!(apply.changed);
        assert_eq!(apply.texture.len(), 136);
        // Byte-for-byte the `GetBakesBytes` of the same entry, captured from a
        // C# run of the pinned OpenMetaverse `TextureEntry` (faces 8..=11
        // baked). The input entry is Ferroan-encoded, so the match also pins
        // the port's `from_bytes`/`to_bytes` round trip against those bytes.
        const CS: &str = "c228d1cf4b5d4ba884f4899a0796aa979000aaaaaaaa00004000800000000000000b8800aaaaaaaa00004000800000000000000a8400aaaaaaaa0000400080000000000000098200aaaaaaaa0000400080000000000000080000000000000000803f000000803f000000000000000000000000000000000000000000000000000000000000000000";
        let hex: String = apply.texture.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, CS, "bakes bytes differ from the pinned C#");
        // The four ids appear, highest face first, each after its bitfield.
        for id in baked.iter().rev() {
            let parsed = id.parse::<Uuid>().unwrap();
            let at = apply
                .texture
                .windows(16)
                .position(|w| w == parsed.as_bytes())
                .unwrap_or_else(|| panic!("{id} missing"));
            assert!(at >= 16, "{id} too early");
        }
        // Idempotent: applying the same entry again changes nothing.
        let again = apply_texture_entries(&apply.texture, &bytes).unwrap();
        assert!(!again.changed);
        assert_eq!(again.texture, apply.texture);
    }

    /// A face the viewer sends as the default clears a current non-default
    /// face: `changed` is set and the id is gone from the new bytes.
    #[test]
    fn a_default_face_clears_a_current_bake() {
        let id = Uuid::parse_str("aaaaaaaa-0000-4000-8000-000000000008").unwrap();
        let mut current = TextureEntry::new(DEFAULT_AVATAR_TEXTURE);
        current
            .apply_face(
                8,
                &TextureFaceSet {
                    texture_id: Some(id),
                    ..TextureFaceSet::default()
                },
            )
            .unwrap();
        // The viewer now sends face 8 as the default (an absent face reads the
        // default id), clearing it.
        let apply = apply_texture_entries(&current.to_bytes(), &default_bake()).unwrap();
        assert!(apply.changed);
        assert!(
            !apply
                .texture
                .windows(16)
                .any(|window| window == id.as_bytes())
        );
    }

    #[test]
    fn visual_params_compare_by_length_then_by_byte() {
        assert_eq!(
            apply_visual_params(b"[1,2,3]", b"[1,2,3]"),
            (b"[1,2,3]".to_vec(), false)
        );
        assert_eq!(
            apply_visual_params(b"[1,2,3]", b"[1,9,3]"),
            (b"[1,9,3]".to_vec(), true)
        );
        assert_eq!(
            apply_visual_params(b"[1,2,3]", b"[1,2]"),
            (b"[1,2]".to_vec(), true)
        );
        assert_eq!(apply_visual_params(b"", b"[7]"), (b"[7]".to_vec(), true));
    }

    #[test]
    fn size_clamps_like_the_pinned_comparisons() {
        let (size, height) = apply_size([0.45, 0.6, 1.9]);
        assert_eq!((size, height), ([0.45, 0.6, 1.9], 1.9));
        let (size, height) = apply_size([0.0, 40.0, 100.0]);
        assert_eq!((size, height), ([0.1, 32.0, 32.0], 32.0));
        // A NaN survives both comparisons, as C#'s does.
        let (size, _) = apply_size([f32::NAN, 0.6, 1.9]);
        assert!(size[0].is_nan());
    }

    fn default_bake() -> Vec<u8> {
        let mut out = vec![0u8; 64];
        out[..16].copy_from_slice(DEFAULT_AVATAR_TEXTURE.as_bytes());
        let one = 1.0f32.to_le_bytes();
        out[22..26].copy_from_slice(&one);
        out[27..31].copy_from_slice(&one);
        out
    }
}

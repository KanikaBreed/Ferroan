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
//   OpenMetaverse/Primitives/TextureEntry.cs (GetBakesBytes and the baked
//     index sets — the serialisation the pin's appearance path writes, packs
//     as `te8` and re-decodes when it copies an appearance, and the form the
//     look is stored and broadcast in here; ported in
//     crates/ferroan-types/src/texture.rs, measured in docs/found/Q52.md) at
//     OpenSim-NGC/libopenmetaverse
//     a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//     (AvatarFactoryModule.cs and AvatarAppearance.cs are byte-identical at
//      Pin10 7dbaf74dd6, verified 9 December 2026 — the SetTextureEntries
//      and GetBakesBytes bytes the fixture carries come from that code;
//      LLClientView.cs and ScenePresence.cs differ at Pin10, and their
//      cited lines were read at Pin9)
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
/// Where C#'s decoder reads an absent variable entirely as `null` and the
/// `NullReferenceException` its handler catches skips the whole update, this
/// empty list applies the size and visual parameters with no texture change
/// (D171).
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
    /// Ferroan's encoder of the new texture when it changed —
    /// `GetBakesBytes`, the serialisation the pin's appearance path writes,
    /// packs as `te8` and re-decodes when it copies an appearance
    /// (`AvatarAppearance.cs` 276, 834, 909; `ScenePresence.cs` 4587, 4615);
    /// else the current bytes unchanged — or the default entry's bytes when
    /// the current bytes were unreadable and nothing changed (`fell_back`), so
    /// the look heals instead of keeping bytes no reader can take. The stored
    /// form is the encoder's fixed point: decoding the stored bytes and
    /// encoding them again gives the same bytes, and only the baked faces
    /// survive the round trip, as they do in the pin's copy constructor.
    pub texture: Vec<u8>,
    /// True when a face id was copied or a non-default face was cleared.
    pub changed: bool,
    /// True when the current bytes could not be read and the conversion
    /// started from the default entry instead. C#'s current entry is a live
    /// object and cannot fail to parse; the flag says Ferroan substituted the
    /// state a presence has before its first bake.
    pub fell_back: bool,
}

/// `SetTextureEntries` plus Ferroan's encoder of the result: the pin's
/// `GetBakesBytes`, which the appearance path reads at every site and no
/// other encoder reproduces — on an entry whose faces mostly share one id the
/// two disagree (287 bytes against `GetBytes`'s 141 for `absent_default`),
/// and the receiver decodes the unwritten faces as the default.
///
/// `converted` starts as `new TextureEntry(DEFAULT_AVATAR_TEXTURE)` and takes
/// only the `TextureID` of each incoming face that is not the default, so the
/// result keeps the default entry's other attributes. A face the viewer sends
/// as the default clears a current non-default face (it is left out of
/// `converted`, and `changed` is set). The current entry is decoded from its
/// stored bytes with `TextureEntry::from_bytes` and written back with
/// `to_bakes_bytes`, whose bytes are a fixed point of that round trip.
///
/// The stored form keeps only the baked faces, so a second application of the
/// same entry reports a change on the faces the wire entry never carried —
/// the state the pin's copy constructor re-decodes to (`AvatarAppearance.cs`
/// 276-277), which the fixture's `changed_again` and `bakes_hex_again` record,
/// rather than the live converted entry a second run would not change.
///
/// An absent incoming face is not "the default": `GetFace` builds it from the
/// incoming entry's own default texture, so its id is that default's, or
/// `Uuid::nil()` when the entry decoded from fewer than 16 bytes and has no
/// default face. Both differ from `DEFAULT_AVATAR_TEXTURE` and are copied.
///
/// `current` is the look's texture bytes; `incoming` is the packet payload,
/// already bounded by `texture.bytes` inside `TextureEntry::from_bytes`.
///
/// An `Err` is the incoming entry failing `TextureEntry::from_bytes`:
/// `HandlerAgentSetAppearance` (LLClientView.cs 9332) parses the packet's
/// entry inside the circuit handler, and a refusal throws out of the handler
/// before `OnSetAppearance`, so the caller skips the whole update and logs it.
/// A current entry that fails to parse is not an error: C#'s `m_texture` is a
/// live `TextureEntry` and is never re-parsed here, and the closest C# state
/// to unreadable stored bytes is the default entry a presence has before its
/// first bake (`SetDefaultTexture`), so the conversion starts from that and
/// `fell_back` says so. A valid incoming bake is then applied, not dropped.
pub fn apply_texture_entries(current: &[u8], incoming: &[u8]) -> Result<TextureApply, WireError> {
    let incoming_entry = TextureEntry::from_bytes(incoming)?;
    let (current_entry, fell_back) = match TextureEntry::from_bytes(current) {
        Ok(entry) => (entry, false),
        Err(_) => (TextureEntry::new(DEFAULT_AVATAR_TEXTURE), true),
    };
    let mut converted = TextureEntry::new(DEFAULT_AVATAR_TEXTURE);
    let mut changed = false;
    for index in 0..TEXTURE_COUNT {
        // `GetFace(i)` does not report an absent face: it creates one from the
        // entry's own `DefaultTexture`, so its `TextureID` is that default's id,
        // which is `DEFAULT_AVATAR_TEXTURE` only while the entry's default is.
        // A viewer that packs the default from its last face (a BOM avatar's
        // `TEX_AUX3_BAKED`) therefore sends an entry whose absent faces carry a
        // real bake id, and C# copies that id onto all of them. An entry decoded
        // from fewer than 16 bytes has no default face at all; C# then builds
        // the face from a null default and its `TextureID` is `UUID.Zero`, which
        // is not the default either, so all 45 faces are written and `changed`
        // is set.
        let new_id = incoming_entry
            .face_view(index)
            .or_else(|| incoming_entry.default_view())
            .map_or(Uuid::nil(), |face| face.texture_id);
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
            converted.to_bakes_bytes()
        } else if fell_back {
            // The look keeps the default entry rather than the unreadable
            // bytes; C#'s `m_texture` would be the default object. The two
            // encoders agree on an entry without faces.
            current_entry.to_bakes_bytes()
        } else {
            current.to_vec()
        },
        changed,
        fell_back,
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

    /// The viewer-bakes fixture: the pinned C# oracle (`tools/viewer-bakes-oracle`,
    /// `cargo xtask viewer-bakes generate`) ran `AvatarAppearance.SetTextureEntries`
    /// and `TextureEntry.GetBakesBytes` at the Pin10 revision and recorded the
    /// bake entry, its conversion and the two `AgentSetAppearance` datagrams.
    fn fixture() -> serde_json::Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/viewer-bakes/cases.json"
        );
        let text = std::fs::read_to_string(path).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect()
    }

    /// The default entry has no faces, so `GetBakesBytes` is the 64-byte
    /// default bake and nothing changed.
    #[test]
    fn a_default_entry_clears_nothing_and_changes_nothing() {
        let current = default_bake();
        let apply = apply_texture_entries(&current, &default_bake()).unwrap();
        assert!(!apply.changed);
        assert!(!apply.fell_back);
        assert_eq!(apply.texture, current);
    }

    /// Faces 8..=11 carrying baked ids, as a viewer's bake entry serialises.
    /// The conversion and the default entry are pinned byte-for-byte against
    /// the fixture the viewer-bakes oracle recorded from the pinned C#: the
    /// C# wire entry feeds this port's `from_bytes`, Ferroan's own encoder is
    /// compared against the C# wire bytes, and the result is compared against
    /// the C# `GetBakesBytes` of the converted entry.
    #[test]
    fn baked_faces_are_copied_onto_the_default_entry() {
        let section = &fixture()["set_appearance"];
        let default_hex = section["default_hex"].as_str().unwrap();
        let incoming_hex = section["incoming_hex"].as_str().unwrap();
        let bakes_hex = section["bakes_hex"].as_str().unwrap();

        // The bake Ferroan seeds the look with is the C# default entry.
        assert_eq!(hex(&default_bake()), default_hex);

        // Ferroan's encoder writes the same wire bytes C# wrote, repeat and
        // all: face 8 carries the repeat the conversion later drops.
        let mut encoded = TextureEntry::new(DEFAULT_AVATAR_TEXTURE);
        for face in section["baked_faces"].as_array().unwrap() {
            let index = face["index"].as_u64().unwrap() as usize;
            let id = Uuid::parse_str(face["id"].as_str().unwrap()).unwrap();
            encoded
                .apply_face(
                    index,
                    &TextureFaceSet {
                        texture_id: Some(id),
                        repeat_u: face["repeat_u"].as_f64().map(|value| value as f32),
                        ..TextureFaceSet::default()
                    },
                )
                .unwrap();
        }
        assert_eq!(hex(&encoded.to_bytes()), incoming_hex);
        // The wire entry and the conversion are not the same bytes, so a
        // pass-through of the incoming entry would not match either.
        assert_ne!(incoming_hex, bakes_hex);

        // The C# wire entry converts onto the default entry to the recorded
        // `GetBakesBytes`, and the recorded `changed` holds.
        let incoming = unhex(incoming_hex);
        let apply = apply_texture_entries(&default_bake(), &incoming).unwrap();
        assert_eq!(section["changed"].as_bool(), Some(apply.changed));
        assert!(!apply.fell_back);
        assert_eq!(apply.texture.len(), 136);
        assert_eq!(
            hex(&apply.texture),
            bakes_hex,
            "bakes bytes differ from the pinned C#"
        );
        // The four ids appear, highest face first, each after its bitfield.
        for face in section["baked_faces"].as_array().unwrap().iter().rev() {
            let id = Uuid::parse_str(face["id"].as_str().unwrap()).unwrap();
            let at = apply
                .texture
                .windows(16)
                .position(|w| w == id.as_bytes())
                .unwrap_or_else(|| panic!("{} missing", face["id"]));
            assert!(at >= 16, "{} too early", face["id"]);
        }
        // Idempotent: applying the same entry again changes nothing, as the
        // C# run recorded for its second pass.
        let again = apply_texture_entries(&apply.texture, &incoming).unwrap();
        assert_eq!(section["changed_again"].as_bool(), Some(again.changed));
        assert_eq!(
            hex(&again.texture),
            section["bakes_hex_again"].as_str().unwrap()
        );
        assert_eq!(again.texture, apply.texture);
    }

    /// An absent incoming face is the **incoming entry's** default face, not
    /// `DEFAULT_AVATAR_TEXTURE`. `TextureEntry.GetFace(i)` does not report an
    /// absent face: it creates one from the entry's own `DefaultTexture`, so
    /// the id the loop reads is that default's, and `SetTextureEntries` copies
    /// it onto every absent face. Two recorded cases pin it, both measured by
    /// `AbsentFaceFacts` in `tools/viewer-bakes-oracle` on the pinned C#:
    ///
    /// * `absent_default` — a viewer that packs the default from its last face
    ///   (a BOM avatar's last face is `TEX_AUX3_BAKED`) sends an entry whose
    ///   default is a real bake id. All 45 faces are copied and `changed` is
    ///   true, so a look that had the default bake is rewritten.
    /// * `short_stub` — an entry of 2 to 15 bytes leaves `DefaultTexture` null,
    ///   so every face is built from a null default and its `TextureID` is
    ///   `UUID.Zero`, which is not the default either: all 45 faces are copied
    ///   with the null id and `changed` is true.
    ///
    /// Reading either as the global default changes nothing and writes nothing,
    /// which is what this port did before; the recorded id, the recorded face
    /// count and the recorded `changed` are the evidence that it did.
    ///
    /// The comparison is the pinned C# bytes. The conversion's
    /// `GetBakesBytes` is 287 bytes for both cases — every baked face differs
    /// from the default, so all eleven are written, each on its own — and the
    /// stored look is compared against it byte for byte, face by face against
    /// the recorded re-decode (only the baked faces survive, as they do in the
    /// pin's copy constructor), and a second application of the same entry
    /// against the recorded copied-state `changed_again` and
    /// `bakes_hex_again`. A `GetBytes` encoder writes 141 and 87 bytes with
    /// every face present, and none of these assertions would hold;
    /// `docs/found/Q52.md` carries the measurement and the pin's five call
    /// sites.
    #[test]
    fn an_absent_face_takes_the_incoming_default_face() {
        let section = &fixture()["set_appearance"];

        for name in ["absent_default", "short_stub"] {
            let case = &section[name];
            let incoming = unhex(case["incoming_hex"].as_str().unwrap());
            assert_eq!(
                case["bytes"].as_u64(),
                Some(incoming.len() as u64),
                "{name}: the recorded length is the recorded bytes"
            );

            // The entry decodes to the default face C# found, or to none.
            let entry = TextureEntry::from_bytes(&incoming).unwrap();
            assert_eq!(
                entry.default_view().is_some(),
                case["has_default_face"].as_bool().unwrap(),
                "{name}: a default face exists exactly where C# has one"
            );
            match case["default_face_id"].as_str() {
                Some(id) => assert_eq!(
                    entry.default_view().map(|face| face.texture_id),
                    Some(Uuid::parse_str(id).unwrap()),
                    "{name}: the decoded default face is the id C# recorded"
                ),
                None => assert!(
                    case["default_face_id"].is_null(),
                    "{name}: no default id is recorded"
                ),
            }

            // Face 0 is one the viewer never sent, so the id the port reads for
            // it is the one C#'s `GetFace(0)` reported.
            assert!(
                entry.face_view(0).is_none(),
                "{name}: face 0 is absent in the entry"
            );
            let absent = Uuid::parse_str(case["absent_face_id"].as_str().unwrap()).unwrap();
            assert_eq!(
                entry
                    .default_view()
                    .map_or(Uuid::nil(), |face| face.texture_id),
                absent,
                "{name}: an absent face reads the id C# recorded, not the global default"
            );
            if name == "absent_default" {
                assert_ne!(
                    absent, DEFAULT_AVATAR_TEXTURE,
                    "this case only bites while the entry's default is not the global one"
                );
            } else {
                assert_eq!(
                    absent,
                    Uuid::nil(),
                    "a stub's faces are built from a null default, which reads as zero"
                );
            }

            // The conversion reports C#'s change; the 45 faces it copied are
            // evidence in the bytes below, not in the stored form.
            let apply = apply_texture_entries(&default_bake(), &incoming).unwrap();
            assert!(!apply.fell_back, "{name}: the default look is readable");
            assert_eq!(
                case["changed"].as_bool(),
                Some(apply.changed),
                "{name}: the recorded changed holds"
            );
            assert!(
                apply.changed,
                "{name}: copying absent faces is a change, so the look is rewritten"
            );
            // The stored look is the pinned `GetBakesBytes` of the conversion,
            // byte for byte: every baked face differs from the default here, so
            // all eleven are written and no other face is.
            assert_eq!(
                hex(&apply.texture),
                case["bakes_hex"].as_str().unwrap(),
                "{name}: the look differs from the pinned C#"
            );
            assert_ne!(
                apply.texture,
                default_bake(),
                "{name}: the look is not left as the default entry"
            );

            // The stored form keeps only the baked faces, under the default
            // face the conversion seeded, exactly as the copy constructor's
            // re-decode does: the recorded face count, order and ids.
            let stored = TextureEntry::from_bytes(&apply.texture).unwrap();
            let recorded_default =
                Uuid::parse_str(case["stored_default_face_id"].as_str().unwrap()).unwrap();
            assert_eq!(
                stored.default_view().map(|face| face.texture_id),
                Some(recorded_default),
                "{name}: the stored default face is the id C# recorded"
            );
            let kept: Vec<usize> = (0..ferroan_types::MAX_FACES)
                .filter(|index| stored.has_face(*index))
                .collect();
            let recorded = case["stored_faces"].as_array().unwrap();
            assert_eq!(
                kept.len(),
                recorded.len(),
                "{name}: the stored form keeps the faces C# kept"
            );
            for (slot, entry_record) in kept.iter().zip(recorded.iter()) {
                assert_eq!(
                    *slot as u64,
                    entry_record["index"].as_u64().unwrap(),
                    "{name}: the stored face order"
                );
                assert_eq!(
                    stored.face_view(*slot).unwrap().texture_id,
                    Uuid::parse_str(entry_record["id"].as_str().unwrap()).unwrap(),
                    "{name}: the stored face {slot} carries the id C# recorded"
                );
            }
            // The conversion copied all 45 faces (`copied_faces`, which the
            // stored form does not expose — the encoding is its evidence);
            // the stored form keeps the baked ones, which is the review's
            // FIX: the look is stored the way C# holds a copied appearance.
            assert!(
                kept.len() < 45,
                "{name}: the stored form is not the 45-face GetBytes form"
            );

            // A second application of the same entry runs on that stored form
            // and reports what the pinned copy constructor's second run does:
            // a change on the faces the wire entry never carried, and the same
            // bytes written back.
            let again = apply_texture_entries(&apply.texture, &incoming).unwrap();
            assert_eq!(
                case["changed_again"].as_bool(),
                Some(again.changed),
                "{name}: the copied-state second run reports C#'s change"
            );
            assert_eq!(
                hex(&again.texture),
                case["bakes_hex_again"].as_str().unwrap(),
                "{name}: the second run writes the recorded bytes"
            );
        }
    }

    /// The attribute-bit fallback on a *present* face. The wire carries no id
    /// for face 8 when the viewer set only its colour, and C#'s `TextureID`
    /// getter reads the entry's default face through the fallback
    /// (`TextureEntry.cs` 525-529), so the recorded `present_face_id` is the id
    /// the port must read for the face. A raw read answers zero instead, which
    /// flips the conversion's first comparison: the global-default case would
    /// copy a zero id onto face 8 and rewrite a look the pin leaves alone, and
    /// the bake case would write zero where the pin writes the entry's default.
    #[test]
    fn a_present_face_without_the_id_bit_reads_the_entry_default() {
        let section = &fixture()["set_appearance"];
        let cases = &section["attribute_bits"];

        for name in ["default_default", "default_bake"] {
            let case = &cases[name];
            let incoming = unhex(case["incoming_hex"].as_str().unwrap());
            assert_eq!(
                case["bytes"].as_u64(),
                Some(incoming.len() as u64),
                "{name}: the recorded length is the recorded bytes"
            );

            // Face 8 is present with no id on the wire, and it reads the id
            // C#'s getter recorded: the entry's default face's.
            let entry = TextureEntry::from_bytes(&incoming).unwrap();
            assert!(entry.has_face(8), "{name}: face 8 is present");
            let present = Uuid::parse_str(case["present_face_id"].as_str().unwrap()).unwrap();
            assert_eq!(
                entry.face_view(8).map(|face| face.texture_id),
                Some(present),
                "{name}: the present face reads the id C#'s getter recorded"
            );
            assert!(
                case["has_default_face"].as_bool().unwrap(),
                "{name}: the entry carries a default face"
            );
            match case["default_face_id"].as_str() {
                Some(id) => assert_eq!(
                    entry.default_view().map(|face| face.texture_id),
                    Some(Uuid::parse_str(id).unwrap()),
                    "{name}: the decoded default face is the id C# recorded"
                ),
                None => assert!(
                    case["default_face_id"].is_null(),
                    "{name}: no default id is recorded"
                ),
            }

            // The conversion reports C#'s change and stores its bytes.
            let apply = apply_texture_entries(&default_bake(), &incoming).unwrap();
            assert!(!apply.fell_back, "{name}: the default look is readable");
            assert_eq!(
                case["changed"].as_bool(),
                Some(apply.changed),
                "{name}: the recorded changed holds"
            );
            assert_eq!(
                hex(&apply.texture),
                case["bakes_hex"].as_str().unwrap(),
                "{name}: the look differs from the pinned C#"
            );
            if name == "default_default" {
                assert!(
                    !apply.changed,
                    "{name}: a face that reads the global default is no bake"
                );
                assert_eq!(
                    apply.texture,
                    default_bake(),
                    "{name}: the unchanged look stays the default entry"
                );
            } else {
                assert!(
                    apply.changed,
                    "{name}: the entry's default is a real bake id, so every face is copied"
                );
            }

            // The second application on the stored form, as the copy
            // constructor's re-decode runs it.
            let again = apply_texture_entries(&apply.texture, &incoming).unwrap();
            assert_eq!(
                case["changed_again"].as_bool(),
                Some(again.changed),
                "{name}: the copied-state second run reports C#'s change"
            );
            assert_eq!(
                hex(&again.texture),
                case["bakes_hex_again"].as_str().unwrap(),
                "{name}: the second run writes the recorded bytes"
            );
        }
    }

    /// Bytes `TextureEntry::from_bytes` refuses: the recorded wire entry,
    /// truncated, so a valid length and bitfield run into an early end
    /// (`WireError::Short`). A stub under 16 bytes is not that case — the
    /// decoder reads those as an empty entry, as C# reads a stub.
    fn unreadable(bytes: &[u8]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        out.truncate(out.len() / 2);
        assert!(TextureEntry::from_bytes(&out).is_err());
        out
    }

    /// Stored bytes that cannot be read are not a refusal: C#'s current entry
    /// is a live object and the closest state to unreadable bytes is the
    /// default entry a presence has before its first bake, so a valid
    /// incoming entry still converts onto it.
    #[test]
    fn an_unreadable_current_still_takes_a_valid_bake() {
        let section = &fixture()["set_appearance"];
        let incoming = unhex(section["incoming_hex"].as_str().unwrap());
        let apply = apply_texture_entries(&unreadable(&incoming), &incoming).unwrap();
        assert!(apply.fell_back);
        assert!(apply.changed);
        assert_eq!(hex(&apply.texture), section["bakes_hex"].as_str().unwrap());
    }

    /// An unreadable current with an all-default incoming changes nothing and
    /// leaves the default entry behind, not the unreadable bytes.
    #[test]
    fn an_unreadable_current_with_a_default_incoming_heals_to_the_default() {
        let section = &fixture()["set_appearance"];
        let default_hex = section["default_hex"].as_str().unwrap();
        let incoming = unhex(section["incoming_hex"].as_str().unwrap());
        let apply = apply_texture_entries(&unreadable(&incoming), &unhex(default_hex)).unwrap();
        assert!(apply.fell_back);
        assert!(!apply.changed);
        assert_eq!(hex(&apply.texture), default_hex);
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

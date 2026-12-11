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
// The privacy reads below — `InventoryName`, `IsFullPerm`,
// `AssetKeyIfFullPerm`, `ConditionalTextureNameOrUUID` and
// `ConditionalMaterialNameOrUUID` — are ported from
// Source/Phlox.ScriptEngine/LSLSystemAPI.cs, which carries a second notice:
//
// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
// Copyright (c) 2015, InWorldz Halcyon Developers
//
// under the same BSD-3-Clause terms (see licenses/Halcyon.txt and
// licenses/OpenSimulator-BSD-3-Clause.txt).
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/GltfMaterialOverride.cs
//     (the whole file: the override, its LLSD codec, Get/Put,
//      GetRenderMaterial, SetRenderMaterial, Edit and the schedule)
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//     (InventoryName, IsFullPerm, AssetKeyIfFullPerm,
//      ConditionalTextureNameOrUUID, ConditionalMaterialNameOrUUID,
//      RenderMaterialAsSeen and the eight G12.8 function bodies the frame
//      handlers cite)
//   OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b (UUID.TryParse)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The faces' glTF render materials and overrides (Q505, row P4.G12.8).
//!
//! A face carries two things here, and the pin keeps them on one
//! `Primitive.RenderMaterials`: the *render material* — the material asset on
//! the face, a UUID — and the *GLTF override* — the compact LLSD text the
//! viewer reads and `MaterialsModule` writes. Tranquillity serialises the two
//! apart, and so does the store: the entries ride the shape's `0x80`
//! MaterialsEP extra-parameter block ([`crate::xml::material_entries`]) and
//! the overrides ride the `MatOvrd` column
//! ([`crate::payloads::RenderMaterials`]). [`set_render_material`] and
//! [`edit`] move both, the way `SetRenderMaterialFace` and `EditFace` do, and
//! a materials object once created is never dropped — `MatOvrd` stays `[0]`
//! so an outdated viewer cache updates and `RequestPrim` keeps sending the
//! `MaterialOvr` bit.
//!
//! The override codec is [`GltfOverride::from_data`] and
//! [`GltfOverride::to_data`], byte-for-byte the pin's `FromData` and
//! `ToData`: the same keys in the same order, the same `Math.Round` to even,
//! the same LLSD notation. The privacy reads answer a material key as its
//! inventory name, its key on a full-perm object, or `NULL_KEY`.

use uuid::Uuid;

use ferroan_llsd::{Llsd, Map, from_notation, to_notation};
use ferroan_types::{PERM_COPY, PERM_MODIFY, PERM_TRANSFER};

use crate::objects::{InventoryItem, ObjectPart, omv_uuid};
use crate::payloads::{MaterialOverride, RenderMaterials};
use crate::prim_appearance::number_of_sides;
use crate::xml::{material_entries, set_material_entries};

// ── The override's slots, alpha modes and the null texture (GltfMaterialOverride.cs) ──

/// LLGLTFMaterial::TextureInfo order.
pub const SLOT_BASE_COLOR: usize = 0;
pub const SLOT_NORMAL: usize = 1;
pub const SLOT_METALLIC_ROUGHNESS: usize = 2;
pub const SLOT_EMISSIVE: usize = 3;
pub const SLOT_COUNT: usize = 4;

pub const ALPHA_MODE_OPAQUE: i32 = 0;
pub const ALPHA_MODE_MASK: i32 = 2;
// The pin also declares ALPHA_MODE_BLEND = 1 (GltfMaterialOverride.cs 62) and
// the viewer's GLTF_OVERRIDE_NULL_UUID (69); neither is reachable from the
// eight G12.8 functions — the blend value only sits inside the OPAQUE..MASK
// range the alpha-mode guard checks, and the null-uuid texture override is the
// PRIM_GLTF_TEXTURE path's — so neither is ported here (docs/found/Q505.md).

/// The `OVERRIDE_GLTF_*` constants `llSetLinkGLTFOverrides` pairs a value with
/// (LSL_Constants.cs; the pin's switch at LSLSystemAPI.cs 19821-19850).
pub const OVERRIDE_GLTF_BASE_COLOR_FACTOR: i32 = 1;
pub const OVERRIDE_GLTF_BASE_ALPHA: i32 = 2;
pub const OVERRIDE_GLTF_BASE_ALPHA_MODE: i32 = 3;
pub const OVERRIDE_GLTF_BASE_ALPHA_MASK: i32 = 4;
pub const OVERRIDE_GLTF_BASE_DOUBLE_SIDED: i32 = 5;
pub const OVERRIDE_GLTF_METALLIC_FACTOR: i32 = 6;
pub const OVERRIDE_GLTF_ROUGHNESS_FACTOR: i32 = 7;
pub const OVERRIDE_GLTF_EMISSIVE_FACTOR: i32 = 8;

/// `AssetType.Material` — the inventory type `RenderMaterialKeyOrName` and the
/// texture reads match a name against (Enums.cs).
pub const ASSET_TYPE_MATERIAL: i32 = 57;

/// `UUID.Zero` rendered the way the pin answers it.
fn nil_key() -> String {
    Uuid::nil().to_string()
}

// ── The override (GltfMaterialOverride.cs) ──────────────────────────────────

/// One face's glTF material override, held in the compact LLSD form the viewer
/// reads and `MaterialsModule` writes. Every accessor answers `None` when the
/// value is not overridden, which is what a script reads back as the empty
/// string; setting a value to `None` clears that one override.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GltfOverride {
    texture: [Option<Uuid>; SLOT_COUNT],
    offset: [Option<[f32; 2]>; SLOT_COUNT],
    scale: [Option<[f32; 2]>; SLOT_COUNT],
    rotation: [Option<f32>; SLOT_COUNT],
    pub base_color: Option<[f32; 3]>,
    pub base_alpha: Option<f32>,
    pub emissive_color: Option<[f32; 3]>,
    pub metallic_factor: Option<f32>,
    pub roughness_factor: Option<f32>,
    pub alpha_cutoff: Option<f32>,
    pub alpha_mode: Option<i32>,
    pub double_sided: Option<bool>,
}

impl GltfOverride {
    /// `SetTexture`: a zero UUID stores nothing, as the viewer's "no texture"
    /// override is the null texture, not a zero key.
    fn set_texture(&mut self, slot: usize, id: Option<Uuid>) {
        self.texture[slot] = id.filter(|id| !id.is_nil());
    }

    /// Whether any texture transform (offset, scale or rotation) is set on any
    /// slot. These are "always overrides": a face with no render material keeps
    /// them when its overrides are otherwise cleared.
    fn has_transforms(&self) -> bool {
        (0..SLOT_COUNT).any(|i| {
            self.offset[i].is_some() || self.scale[i].is_some() || self.rotation[i].is_some()
        })
    }

    /// Whether nothing at all is overridden.
    fn is_empty(&self) -> bool {
        if self.has_transforms() {
            return false;
        }
        if self.texture.iter().any(Option::is_some) {
            return false;
        }
        self.base_color.is_none()
            && self.base_alpha.is_none()
            && self.emissive_color.is_none()
            && self.metallic_factor.is_none()
            && self.roughness_factor.is_none()
            && self.alpha_cutoff.is_none()
            && self.alpha_mode.is_none()
            && self.double_sided.is_none()
    }

    /// Drop everything but the texture transforms. SL does this when a face's
    /// render material changes, and to any override set on a face that has no
    /// render material.
    fn clear_all_but_transforms(&mut self) {
        self.texture = [None, None, None, None];
        self.base_color = None;
        self.base_alpha = None;
        self.emissive_color = None;
        self.metallic_factor = None;
        self.roughness_factor = None;
        self.alpha_cutoff = None;
        self.alpha_mode = None;
        self.double_sided = None;
    }

    // ── Serialization (FromData / ToData) ────────────────────────────────

    /// Read stored override data. Unreadable data gives an empty override.
    /// Data written by earlier Phlox builds (keys `tex`/`rep`/`off`/`rot`,
    /// `ntex`/..., `mrtex`/..., `etex`/... as plain values) is read into the
    /// slots it meant, so rewriting it repairs it.
    fn from_data(data: &str) -> Self {
        let mut ovr = Self::default();
        if data.trim().is_empty() {
            return ovr;
        }
        // `Llsd::get` answers Undef for a missing key and for a value that is
        // not a map, which is the pin's `TryGetValue` plus its `map is null`
        // guard in one lookup.
        let Ok(parsed) = from_notation(data.as_bytes()) else {
            return ovr;
        };
        if !matches!(parsed, Llsd::Map(_)) {
            return ovr;
        }

        if let Llsd::Array(tex) = parsed.get("tex") {
            for (i, item) in tex.iter().enumerate().take(SLOT_COUNT) {
                if !item.is_undef() {
                    ovr.set_texture(i, Some(item.as_uuid()));
                }
            }
        }
        if let Llsd::Array(ti) = parsed.get("ti") {
            for (i, item) in ti.iter().enumerate().take(SLOT_COUNT) {
                if !matches!(item, Llsd::Map(_)) {
                    continue;
                }
                if let Some(v) = try_vector2(item.get("o")) {
                    ovr.offset[i] = Some(v);
                }
                if let Some(v) = try_vector2(item.get("s")) {
                    ovr.scale[i] = Some(v);
                }
                if is_number(item.get("r")) {
                    ovr.rotation[i] = Some(item.get("r").as_f64() as f32);
                }
            }
        }
        if let Llsd::Array(bc) = parsed.get("bc")
            && bc.len() >= 3
        {
            ovr.base_color = Some([
                bc[0].as_f64() as f32,
                bc[1].as_f64() as f32,
                bc[2].as_f64() as f32,
            ]);
            ovr.base_alpha = Some(if bc.len() >= 4 {
                bc[3].as_f64() as f32
            } else {
                1.0
            });
        }
        if let Llsd::Array(ec) = parsed.get("ec")
            && ec.len() >= 3
        {
            ovr.emissive_color = Some([
                ec[0].as_f64() as f32,
                ec[1].as_f64() as f32,
                ec[2].as_f64() as f32,
            ]);
        }
        if is_number(parsed.get("mf")) {
            ovr.metallic_factor = Some(parsed.get("mf").as_f64() as f32);
        }
        if is_number(parsed.get("rf")) {
            ovr.roughness_factor = Some(parsed.get("rf").as_f64() as f32);
        }
        if is_number(parsed.get("ac")) {
            ovr.alpha_cutoff = Some(parsed.get("ac").as_f64() as f32);
        }
        if is_number(parsed.get("am")) {
            ovr.alpha_mode = Some(parsed.get("am").as_i32());
        }
        if !parsed.get("ds").is_undef() {
            ovr.double_sided = Some(parsed.get("ds").as_bool());
        }

        read_legacy_phlox_slot(
            &parsed,
            &mut ovr,
            SLOT_BASE_COLOR,
            "tex",
            "rep",
            "off",
            "rot",
        );
        read_legacy_phlox_slot(
            &parsed,
            &mut ovr,
            SLOT_NORMAL,
            "ntex",
            "nrep",
            "noff",
            "nrot",
        );
        read_legacy_phlox_slot(
            &parsed,
            &mut ovr,
            SLOT_METALLIC_ROUGHNESS,
            "mrtex",
            "mrrep",
            "mroff",
            "mrrot",
        );
        read_legacy_phlox_slot(
            &parsed,
            &mut ovr,
            SLOT_EMISSIVE,
            "etex",
            "erep",
            "eoff",
            "erot",
        );

        ovr
    }

    /// The stored form, or `None` when nothing is overridden. The keys go in
    /// the pin's order — `tex`, `ti`, `bc`, `ec`, `mf`, `rf`, `am`, `ac`, `ds`
    /// — and the notation is the pin's `SerializeLLSDNotation`, byte for byte.
    fn to_data(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut map: Map = Map::new();

        let last_tex = (0..SLOT_COUNT).rev().find(|&i| self.texture[i].is_some());
        if let Some(last) = last_tex {
            let mut tex = Vec::with_capacity(last + 1);
            for slot in self.texture.iter().take(last + 1) {
                tex.push(match slot {
                    Some(id) => Llsd::Uuid(*id),
                    None => Llsd::Undef,
                });
            }
            map.insert("tex".to_owned(), Llsd::Array(tex));
        }

        let last_ti = (0..SLOT_COUNT).rev().find(|&i| {
            self.offset[i].is_some() || self.scale[i].is_some() || self.rotation[i].is_some()
        });
        if let Some(last) = last_ti {
            let mut ti = Vec::with_capacity(last + 1);
            for i in 0..=last {
                if self.offset[i].is_none() && self.scale[i].is_none() && self.rotation[i].is_none()
                {
                    ti.push(Llsd::Undef);
                    continue;
                }
                let mut slot: Map = Map::new();
                if let Some([x, y]) = self.offset[i] {
                    slot.insert(
                        "o".to_owned(),
                        Llsd::Array(vec![
                            Llsd::Real(round_even(x, 3)),
                            Llsd::Real(round_even(y, 3)),
                        ]),
                    );
                }
                if let Some([x, y]) = self.scale[i] {
                    slot.insert(
                        "s".to_owned(),
                        Llsd::Array(vec![
                            Llsd::Real(round_even(x, 3)),
                            Llsd::Real(round_even(y, 3)),
                        ]),
                    );
                }
                if let Some(r) = self.rotation[i] {
                    slot.insert("r".to_owned(), Llsd::Real(round_even(r, 6)));
                }
                ti.push(Llsd::Map(slot));
            }
            map.insert("ti".to_owned(), Llsd::Array(ti));
        }

        // The viewer keeps color and alpha in one LLColor4: an override of
        // either overrides both.
        if self.base_color.is_some() || self.base_alpha.is_some() {
            let c = self.base_color.unwrap_or([1.0, 1.0, 1.0]);
            map.insert(
                "bc".to_owned(),
                Llsd::Array(vec![
                    Llsd::Real(round_even(c[0], 4)),
                    Llsd::Real(round_even(c[1], 4)),
                    Llsd::Real(round_even(c[2], 4)),
                    Llsd::Real(round_even(self.base_alpha.unwrap_or(1.0), 4)),
                ]),
            );
        }
        if let Some(e) = self.emissive_color {
            map.insert(
                "ec".to_owned(),
                Llsd::Array(vec![
                    Llsd::Real(round_even(e[0], 4)),
                    Llsd::Real(round_even(e[1], 4)),
                    Llsd::Real(round_even(e[2], 4)),
                ]),
            );
        }
        if let Some(mf) = self.metallic_factor {
            map.insert("mf".to_owned(), Llsd::Real(round_even(mf, 3)));
        }
        if let Some(rf) = self.roughness_factor {
            map.insert("rf".to_owned(), Llsd::Real(round_even(rf, 3)));
        }
        if let Some(am) = self.alpha_mode {
            map.insert("am".to_owned(), Llsd::Integer(am));
        }
        if let Some(ac) = self.alpha_cutoff {
            map.insert("ac".to_owned(), Llsd::Real(round_even(ac, 3)));
        }
        if let Some(ds) = self.double_sided {
            map.insert("ds".to_owned(), Llsd::Boolean(ds));
        }

        Some(to_notation(&Llsd::Map(map)))
    }
}

/// `Math.Round((double)v, digits)`: the midpoint to even. The scale is exact
/// for the dyadic values the bindings write, where ties-to-even is the only
/// rounding that happens; a NaN or an infinity rides through, as `Math.Round`
/// leaves it.
fn round_even(v: f32, digits: u32) -> f64 {
    let v = f64::from(v);
    if !v.is_finite() {
        return v;
    }
    let scale = 10f64.powi(digits as i32);
    (v * scale).round_ties_even() / scale
}

/// `IsNumber`: a real or an integer.
fn is_number(value: &Llsd) -> bool {
    matches!(value, Llsd::Real(_) | Llsd::Integer(_))
}

/// `TryVector2`: an array of at least two numbers.
fn try_vector2(value: &Llsd) -> Option<[f32; 2]> {
    let Llsd::Array(items) = value else {
        return None;
    };
    if items.len() >= 2 && is_number(&items[0]) && is_number(&items[1]) {
        return Some([items[0].as_f64() as f32, items[1].as_f64() as f32]);
    }
    None
}

/// `ReadLegacyPhloxSlot`: the plain-value keys earlier Phlox builds wrote, read
/// into the slots they meant so rewriting repairs them.
fn read_legacy_phlox_slot(
    map: &Llsd,
    ovr: &mut GltfOverride,
    slot: usize,
    tex_key: &str,
    rep_key: &str,
    off_key: &str,
    rot_key: &str,
) {
    let tex = map.get(tex_key);
    if !tex.is_array()
        && let Some(id) = omv_try_uuid(tex.as_str())
    {
        ovr.set_texture(slot, Some(id));
    }
    if let Some(v) = try_vector2(map.get(rep_key)) {
        ovr.scale[slot] = Some(v);
    }
    if let Some(v) = try_vector2(map.get(off_key)) {
        ovr.offset[slot] = Some(v);
    }
    if is_number(map.get(rot_key)) {
        ovr.rotation[slot] = Some(map.get(rot_key).as_f64() as f32);
    }
}

/// `UUID.TryParse` as an `Option`, so a zero key is told apart from one that
/// did not parse (`omv_uuid` answers nil for both).
fn omv_try_uuid(text: &str) -> Option<Uuid> {
    let trimmed = text.trim_matches(' ');
    if matches!(trimmed.len(), 32 | 36)
        && let Ok(id) = Uuid::parse_str(trimmed)
    {
        return Some(id);
    }
    None
}

// ── The prim storage (Get / Put / GetRenderMaterial / SetRenderMaterial / Edit) ──

/// The render material on a face, `UUID.Zero` for none —
/// `GltfMaterialOverride.GetRenderMaterial`. The entries are the `0x80`
/// MaterialsEP block, not the overrides.
pub fn get_render_material(part: &ObjectPart, face: i32) -> Uuid {
    for (te_index, id) in material_entries(&part.shape.extra_params) {
        if i32::from(te_index) == face {
            return id;
        }
    }
    Uuid::nil()
}

/// The override stored for a face; empty (never `None`) when the face has none
/// — `GltfMaterialOverride.Get`.
fn get_override(part: &ObjectPart, face: i32) -> GltfOverride {
    if let Some(overrides) = part
        .shape
        .materials
        .as_ref()
        .and_then(|materials| materials.overrides.as_ref())
    {
        for entry in overrides {
            if i32::from(entry.te_index) == face {
                return GltfOverride::from_data(&entry.data);
            }
        }
    }
    GltfOverride::default()
}

/// Store a face's override, removing the face's entry when nothing is
/// overridden. `true` when the stored data changed. The materials object is
/// left in place once it exists — `Put`'s `RenderMaterials ??= new` — so
/// viewers are told the face's overrides went away.
fn put_override(part: &mut ObjectPart, face: i32, ovr: &GltfOverride) -> bool {
    let data = ovr.to_data();

    let overrides_null = part
        .shape
        .materials
        .as_ref()
        .and_then(|materials| materials.overrides.as_ref())
        .is_none();
    if data.is_none() && overrides_null {
        return false;
    }

    let materials = part
        .shape
        .materials
        .get_or_insert(RenderMaterials { overrides: None });
    let indx = materials.overrides.as_ref().and_then(|overrides| {
        overrides
            .iter()
            .position(|entry| i32::from(entry.te_index) == face)
    });

    let Some(data) = data else {
        // Removing: a face with no entry is not a change, and the last entry
        // leaving sets the list to null, as the pin does.
        let Some(index) = indx else {
            return false;
        };
        let last = materials
            .overrides
            .as_ref()
            .is_some_and(|overrides| overrides.len() == 1);
        if last {
            materials.overrides = None;
        } else if let Some(overrides) = materials.overrides.as_mut() {
            overrides.remove(index);
        }
        return true;
    };

    if let Some(index) = indx {
        // `indx` was read from the list, so it is there; the borrow is the
        // shape's defense, and a list that vanished under it changes nothing.
        let Some(overrides) = materials.overrides.as_mut() else {
            return false;
        };
        if overrides[index].data == data {
            return false;
        }
        overrides[index].data = data;
        return true;
    }

    materials
        .overrides
        .get_or_insert_with(Vec::new)
        .push(MaterialOverride {
            te_index: face as u8,
            data,
        });
    true
}

/// `SetRenderMaterial`: set the render material of one face, or of every face
/// for a negative `face` (ALL_SIDES); `UUID.Zero` removes it. Like SL
/// `llSetRenderMaterial` this clears the face's overrides except its texture
/// transforms. A face that does not exist changes nothing. `true` when
/// anything changed; the caller schedules the viewer update.
pub fn set_render_material(part: &mut ObjectPart, face: i32, material: Uuid) -> bool {
    let nsides = number_of_sides(&part.shape);
    let mut changed = false;
    if face < 0 {
        for f in 0..nsides {
            changed |= set_render_material_face(part, f, material);
        }
    } else if face < nsides {
        changed = set_render_material_face(part, face, material);
    }
    changed
}

/// `SetRenderMaterialFace`: the entry moves, then the face's overrides are
/// cleared but their texture transforms and put back.
fn set_render_material_face(part: &mut ObjectPart, face: i32, material: Uuid) -> bool {
    let mut changed = false;
    let mut entries = material_entries(&part.shape.extra_params);
    let indx = entries
        .iter()
        .position(|(te_index, _)| i32::from(*te_index) == face);

    if material.is_nil() {
        if let Some(index) = indx {
            entries.remove(index);
            changed = true;
        }
    } else if let Some(index) = indx {
        if entries[index].1 != material {
            entries[index].1 = material;
            changed = true;
        }
    } else {
        // The append creates the materials object, as the pin's
        // `shape.RenderMaterials ??= new` does, so `MatOvrd` stays present.
        part.shape
            .materials
            .get_or_insert(RenderMaterials { overrides: None });
        entries.push((face as u8, material));
        changed = true;
    }

    if changed {
        // A bound past `MAX_EXTRA_BYTES` leaves the block as it was, as a
        // refused appearance write does — and the entry and the override
        // clear are one write in the pin, so a refused entry refuses the
        // face too: the part stays as it was and the face's overrides
        // survive. The refusal reports through `extra.bytes` where its
        // error is built. The branch is defensive today — a parsed block
        // re-encodes under the cap by construction, the materials count
        // being the wire's single byte and every other block fixed-size,
        // as `the_material_rewrite_stays_under_the_extra_bound` pins.
        let Ok(next) = set_material_entries(&part.shape.extra_params, &entries) else {
            return false;
        };
        part.shape.extra_params = next;
    }

    let mut ovr = get_override(part, face);
    ovr.clear_all_but_transforms();
    changed |= put_override(part, face, &ovr);
    changed
}

/// One override field `llSetLinkGLTFOverrides` sets. The pin builds these as
/// `Action<GltfMaterialOverride>` closures; the enum is the same edit without
/// the closure, so the frame handler can carry the list it decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverrideEdit {
    BaseColor(Option<[f32; 3]>),
    BaseAlpha(Option<f32>),
    AlphaMode(Option<i32>),
    AlphaCutoff(Option<f32>),
    DoubleSided(Option<bool>),
    MetallicFactor(Option<f32>),
    RoughnessFactor(Option<f32>),
    EmissiveColor(Option<[f32; 3]>),
}

impl OverrideEdit {
    fn apply(self, ovr: &mut GltfOverride) {
        match self {
            Self::BaseColor(v) => ovr.base_color = v,
            Self::BaseAlpha(v) => ovr.base_alpha = v,
            Self::AlphaMode(v) => ovr.alpha_mode = v,
            Self::AlphaCutoff(v) => ovr.alpha_cutoff = v,
            Self::DoubleSided(v) => ovr.double_sided = v,
            Self::MetallicFactor(v) => ovr.metallic_factor = v,
            Self::RoughnessFactor(v) => ovr.roughness_factor = v,
            Self::EmissiveColor(v) => ovr.emissive_color = v,
        }
    }
}

/// `Edit`: change the overrides of one face, or of every face for a negative
/// `face` (ALL_SIDES). A face that does not exist changes nothing. On a face
/// with no render material only the texture transforms are kept, as SL does.
/// `true` when anything changed; the caller schedules the viewer update.
pub fn edit(part: &mut ObjectPart, face: i32, edits: &[OverrideEdit]) -> bool {
    let nsides = number_of_sides(&part.shape);
    let mut changed = false;
    if face < 0 {
        for f in 0..nsides {
            changed |= edit_face(part, f, edits);
        }
    } else if face < nsides {
        changed = edit_face(part, face, edits);
    }
    changed
}

/// `EditFace`: read the face's override, apply the edits, clear everything but
/// the transforms when the face has no render material, and put it back.
fn edit_face(part: &mut ObjectPart, face: i32, edits: &[OverrideEdit]) -> bool {
    let mut ovr = get_override(part, face);
    for edit in edits {
        edit.apply(&mut ovr);
    }
    if get_render_material(part, face).is_nil() {
        ovr.clear_all_but_transforms();
    }
    put_override(part, face, &ovr)
}

// ── The privacy reads (LSLSystemAPI.cs) ─────────────────────────────────────

/// `InventoryName`: the name of the first task-inventory item whose asset id is
/// `asset_id`, empty when the prim has none.
fn inventory_name(items: &[InventoryItem], asset_id: Uuid) -> String {
    if asset_id.is_nil() {
        return String::new();
    }
    items
        .iter()
        .find(|item| item.asset_id == asset_id)
        .map(|item| item.name.clone())
        .unwrap_or_default()
}

/// `IsFullPerm`: the mask carries modify, copy and transfer together.
fn is_full_perm(owner_mask: u32) -> bool {
    const FULL: u32 = PERM_MODIFY | PERM_COPY | PERM_TRANSFER;
    owner_mask & FULL == FULL
}

/// `AssetKeyIfFullPerm`: the key shows only when the owner's permissions on the
/// object are copy, modify and transfer; otherwise `NULL_KEY`.
fn asset_key_if_full_perm(asset_id: Uuid, owner_mask: u32) -> String {
    if !asset_id.is_nil() && is_full_perm(owner_mask) {
        asset_id.to_string()
    } else {
        nil_key()
    }
}

/// `ConditionalTextureNameOrUUID` with `namesFrom` the part itself: its name
/// when the asset is in the prim's inventory, else its key on a full-perm
/// object, else `NULL_KEY`.
fn conditional_texture_name_or_uuid(part: &ObjectPart, asset_id: Uuid) -> String {
    if asset_id.is_nil() {
        return nil_key();
    }
    let name = inventory_name(&part.items, asset_id);
    if !name.is_empty() {
        return name;
    }
    asset_key_if_full_perm(asset_id, part.owner_mask)
}

/// `ConditionalMaterialNameOrUUID`: a stored material key as a script may see
/// it. A key that parses to a non-zero UUID reads as its name, its key on a
/// full-perm object, or `NULL_KEY`; anything else reads as stored.
fn conditional_material_name_or_uuid(part: &ObjectPart, stored: &str) -> String {
    let id = omv_uuid(stored);
    if !id.is_nil() {
        conditional_texture_name_or_uuid(part, id)
    } else {
        stored.to_owned()
    }
}

/// `RenderMaterialAsSeen`: a face's render material as a script reads it — its
/// name, its key, or `NULL_KEY`.
pub fn render_material_as_seen(part: &ObjectPart, face: i32) -> String {
    let material = get_render_material(part, face);
    if material.is_nil() {
        nil_key()
    } else {
        conditional_material_name_or_uuid(part, &material.to_string())
    }
}

/// `RenderMaterialKeyOrName` (`LSLSystemAPI.cs` 19866-19878): the material a
/// render-material call names — a material item in the part's inventory, matched
/// by name and `AssetType.Material`, else a key (`NULL_KEY` removes). `None`
/// when neither resolves: the pin shouts `material "<name>" not found` on
/// DEBUG_CHANNEL and sets nothing, and the bridge has no shout channel, so the
/// handler answers without a write (docs/found/Q505.md).
pub fn resolve_render_material(part: &ObjectPart, name: &str) -> Option<Uuid> {
    if name.is_empty() {
        return None;
    }
    let from_inventory = part
        .items
        .iter()
        .find(|item| item.asset_type == ASSET_TYPE_MATERIAL && item.name == name)
        .map(|item| item.asset_id);
    if let Some(id) = from_inventory
        && !id.is_nil()
    {
        return Some(id);
    }
    // `UUID.TryParse(name, out material)`: a key resolves even to the zero key.
    omv_try_uuid(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_override_serializes_to_nothing() {
        assert!(GltfOverride::default().to_data().is_none());
        assert!(GltfOverride::default().is_empty());
    }

    #[test]
    fn the_color_and_alpha_ride_one_key() {
        let ovr = GltfOverride {
            base_color: Some([0.5, 0.25, 0.75]),
            ..Default::default()
        };
        // An override of either overrides both: the alpha defaults to 1.
        let data = ovr.to_data().expect("a color is stored");
        assert!(data.contains("bc"), "{data}");
        let ovr = GltfOverride {
            base_color: Some([0.5, 0.25, 0.75]),
            base_alpha: Some(0.5),
            ..Default::default()
        };
        let data = ovr.to_data().expect("a color is stored");
        assert!(data.contains("bc"), "{data}");
    }

    #[test]
    fn round_is_the_midpoint_to_even() {
        // 0.0625 at three digits is the exact midpoint 62.5: to even, 0.062,
        // where half-up would answer 0.063.
        assert_eq!(round_even(0.0625, 3), 0.062);
        assert_eq!(round_even(0.5, 0), 0.0);
        assert_eq!(round_even(1.5, 0), 2.0);
        assert_eq!(round_even(2.5, 0), 2.0);
    }

    #[test]
    fn a_written_override_reads_back_the_same() {
        let ovr = GltfOverride {
            metallic_factor: Some(0.5),
            roughness_factor: Some(0.25),
            alpha_mode: Some(ALPHA_MODE_MASK),
            double_sided: Some(true),
            base_color: Some([1.0, 0.5, 0.25]),
            base_alpha: Some(0.75),
            ..Default::default()
        };
        let data = ovr.to_data().expect("the override is stored");
        let read = GltfOverride::from_data(&data);
        assert_eq!(read, ovr, "the round trip is exact");
    }

    #[test]
    fn unreadable_data_is_an_empty_override() {
        assert_eq!(GltfOverride::from_data(""), GltfOverride::default());
        assert_eq!(GltfOverride::from_data("   "), GltfOverride::default());
        assert_eq!(
            GltfOverride::from_data("not llsd at all"),
            GltfOverride::default()
        );
        assert_eq!(GltfOverride::from_data("[1,2,3]"), GltfOverride::default());
        // Parses to a list, not a map — the codec's own non-map guard, the
        // pin's `map is null` on the same path.
        assert_eq!(
            GltfOverride::from_data("[i1,i2,i3]"),
            GltfOverride::default()
        );
    }

    // The refusal branch in `set_render_material_face` is defensive: the
    // largest block the reader accepts re-encodes under the cap by
    // construction — the materials count is the wire's single byte, at most
    // 255 entries of 17 bytes, and every other block is fixed-size — so
    // `MAX_EXTRA_BYTES` cannot refuse a material rewrite. This pins that
    // premise on the full-size blob: it parses to 255 entries, rewrites to
    // the same bytes under the cap and reads back whole. A change that
    // lets a block grow past the bound turns this red instead of leaving
    // the defensive branch quietly wrong.
    #[test]
    fn the_material_rewrite_stays_under_the_extra_bound() {
        // One materials block at its wire maximum: 255 entries of face and
        // id, behind the count byte and the 4-byte size the pin writes.
        let mut blob = vec![1u8];
        blob.extend([0x80, 0x00]);
        blob.extend((1u32 + 17 * 255).to_le_bytes());
        blob.push(255);
        for face in 0u8..255 {
            blob.push(face);
            blob.resize(blob.len() + 16, 0xab);
        }
        let entries = material_entries(&blob);
        assert_eq!(entries.len(), 255, "the full-size block does not parse");
        let rewritten =
            set_material_entries(&blob, &entries).expect("the re-encode stays under the bound");
        assert_eq!(rewritten, blob, "the full-size block round-trips");
        assert!(rewritten.len() < ferroan_types::MAX_EXTRA_BYTES);
        assert_eq!(material_entries(&rewritten).len(), 255);
    }

    /// The 256th entry — TB324's wrap, pinned. The pin's `SetRenderMaterialFace`
    /// appends without bound (`new RenderMaterialEntry[len + 1]`,
    /// GltfMaterialOverride.cs 522) and its writer casts the count to the
    /// wire's single byte (`(byte)RenderMaterials.entries.Length`,
    /// PrimitiveBaseShape.cs 1072) while the loop writes every entry (1074),
    /// so a block at the reader's 255 maximum plus one more entry serializes
    /// a count of 0 over 256 entries' bytes: a reload reads the block empty
    /// and every stored material is gone. The maximum is reachable only from
    /// stored data — the reader validates neither duplicate faces nor faces
    /// past the side count, while neither side's own writes can build the
    /// maximum: the guard (`face < nsides`, 462-470) keeps faces within the
    /// sides, and the side count never passes 9 on any shape (TB317's
    /// enumeration reaches both ends, −4 and 9), so a part's own writes
    /// leave at most nine entries. The test drives the reachable shape of
    /// it through the public guarded path: a stored block of 255 entries
    /// whose faces miss one writable face, and the write that appends the
    /// 256th. Ferroan truncates the same way, byte for byte —
    /// `set_render_material_face` appends without bound and
    /// `extra_materials` pushes the length `as u8` over every entry — and a
    /// bound added on either side alone, with its own limit id, would
    /// diverge from the pin's observable behavior and turn this red instead
    /// (the fix shape is not the pin's to guess; TB324's row).
    #[test]
    fn the_full_block_plus_one_wraps_the_count_as_the_pins_writer_does() {
        // The reader's maximum, in the shape only stored data carries: 255
        // entries of faces 1..255 — distinct, five of them within the
        // blank part's six sides and the rest past them, which the reader
        // takes as stored — and face 0, the one writable face they miss.
        let mut blob = vec![1u8];
        blob.extend([0x80, 0x00]);
        blob.extend((1u32 + 17 * 255).to_le_bytes());
        blob.push(255);
        for face in 1u8..=255 {
            blob.push(face);
            blob.resize(blob.len() + 16, 0xab);
        }
        let mut part = crate::xml::blank_part();
        part.shape.extra_params = blob;
        let material = Uuid::from_u128(0x5050_00a1);
        // The public guarded path: face 0 is within the six sides, absent
        // from the stored entries, so the append arm takes it.
        let changed = set_render_material(&mut part, 0, material);
        assert!(changed, "the new face's write did not change the part");

        // The wrapped block the pin's writer produces: the count 256 wraps
        // to, then every entry in stored order — the 255 and the new one.
        let mut wrapped = vec![1u8];
        wrapped.extend([0x80, 0x00]);
        wrapped.extend((1u32 + 17 * 256).to_le_bytes());
        wrapped.push(0);
        for face in 1u8..=255 {
            wrapped.push(face);
            wrapped.resize(wrapped.len() + 16, 0xab);
        }
        wrapped.push(0);
        wrapped.extend(material.as_bytes());
        assert_eq!(
            part.shape.extra_params, wrapped,
            "the 256th entry did not wrap the count as the pin's writer does"
        );
        // The corruption itself: a reload reads the count byte, finds 0, and
        // every stored material is gone.
        assert_eq!(
            material_entries(&part.shape.extra_params).len(),
            0,
            "the wrapped block should read back empty"
        );
    }
}

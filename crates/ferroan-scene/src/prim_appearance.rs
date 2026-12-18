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
// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (GetNumberOfSides, GetPrimType, UpdateTextureEntry, UpdateShape,
//      the Material setter, and Q499's SetFaceColorAlpha 3970-4025)
//   Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs
//     (UpdatePrimTexture, UpdatePrimShape, UpdateExtraParam, PrimClickAction,
//      PrimMaterial)
//   Source/OpenSim.Region.Framework/Scenes/SOPMaterial.cs
//   Source/OpenSim.Framework/PrimitiveBaseShape.cs (ReadInUpdateExtraParam)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (HandleObjectShape, HandleObjectExtraParams, HandleObjectImage,
//      HandleObjectClickAction, HandleObjectMaterial)
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//     (Q499's ColorOf 9488-9513, GetAlpha 7306-7321, SetColor 7254-7263 and
//      SetAlpha 7266-7299)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//     Q499 read LSLSystemAPI.cs and SceneObjectPart.cs at this second
//     revision, the pin this row uses. Both files are byte-identical at
//     the two, so the two readings are one reading:
//       LSLSystemAPI.cs    ce9e43c791c4fede9d427156f26c87bc73c94d85
//       SceneObjectPart.cs 58a7cbc5d4a0d086e633450d63a7d361e09877d4
//     LSLSystemAPI.cs carries the InWorldz Halcyon BSD notice reproduced
//     above, beside the OpenSimulator one this file has kept since Q210.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Texture, shape, extra parameters, click action and material.
//!
//! A texture that does not change a compared face is left as it was.
//! `MaterialID` is not one of those fields. One-sided prims store face 0's
//! effective values as the default face. A child shape edit restarts the
//! root's rez clock. Click action is stored and does not schedule a full
//! update. Material also rewrites friction and restitution and asks for a
//! physics-properties send. Dynamics stay on the later physics row.

use ferroan_diag::TEXTURE_BYTES;
use ferroan_types::{
    Color4, MAX_TEXTURE_BYTES, TextureEntry, TextureFaceSet, TextureFaceView, WireError,
};
use uuid::Uuid;

use crate::objects::{ObjectPart, ObjectShape};
use crate::xml::apply_extra_param;

/// `Util.BLANK_TEXTURE_UUID`.
const BLANK_TEXTURE: Uuid = Uuid::from_u128(0x5748_decc_f629_461c_9a36_a35a_221f_e21f);

const PROFILE_CIRCLE: u8 = 0;
const PROFILE_SQUARE: u8 = 1;
const PROFILE_EQUILATERAL: u8 = 3;
const PROFILE_HALF: u8 = 5;
const HOLLOW_TRIANGLE: u8 = 48;
const PATH_STRAIGHT: u8 = 16;
const PATH_CURVE1: u8 = 32;
const PATH_CURVE2: u8 = 48;
const PATH_FLEXIBLE: u8 = 128;
const SCULPT_MESH: u8 = 5;
const MAX_MATERIAL: u8 = 7;

/// Friction and bounce from `SOPMaterialData`, stone through the old light value.
const MATERIAL_SURFACE: [(f32, f32); 8] = [
    (0.8, 0.4),
    (0.3, 0.4),
    (0.2, 0.7),
    (0.6, 0.5),
    (0.9, 0.3),
    (0.4, 0.7),
    (0.9, 0.9),
    (0.6, 0.5),
];

/// The eighteen `ObjectShape` fields `UpdateShape` copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapeFields {
    pub path_begin: u16,
    pub path_end: u16,
    pub path_scale_x: u8,
    pub path_scale_y: u8,
    pub path_shear_x: u8,
    pub path_shear_y: u8,
    pub path_skew: i8,
    pub profile_begin: u16,
    pub profile_end: u16,
    pub path_curve: u8,
    pub profile_curve: u8,
    pub profile_hollow: u16,
    pub path_radius_offset: i8,
    pub path_revolutions: u8,
    pub path_taper_x: i8,
    pub path_taper_y: i8,
    pub path_twist: i8,
    pub path_twist_begin: i8,
}

/// One appearance block after the circuit has decoded the packet.
#[derive(Clone, Debug)]
pub enum AppearanceEdit {
    Texture {
        local_id: u32,
        bytes: Vec<u8>,
    },
    Shape {
        local_id: u32,
        fields: ShapeFields,
    },
    Extra {
        local_id: u32,
        kind: u16,
        in_use: bool,
        data: Vec<u8>,
    },
    Click {
        local_id: u32,
        action: u8,
    },
    Material {
        local_id: u32,
        material: u8,
    },
}

/// What applying one edit did to the stored part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AppearanceEffect {
    /// The part bytes or the click/material fields were written.
    pub stored: bool,
    /// `ScheduleFullUpdate` or `ScheduleUpdate(Textures)`.
    pub full: bool,
    /// `ScheduleFullAnimUpdate` kept `FullUpdatewithAnim`.
    pub anim: bool,
    /// `SendPartPhysicsProprieties` for the editing client.
    pub physics: bool,
    /// A non-root shape edit. The caller stamps the root rez clock.
    pub child_shape: bool,
}

impl AppearanceEffect {
    const fn untouched() -> Self {
        Self {
            stored: false,
            full: false,
            anim: false,
            physics: false,
            child_shape: false,
        }
    }
}

/// `ScheduleFullAnimUpdate` (`SceneObjectPart.cs` 3416–3428).
/// The full update carries animations only when this part has an animation
/// collection and the root shape has the mesh-flags entry.
pub(crate) fn extra_full_with_anim(part_has_animations: bool, root_mesh_flags: bool) -> bool {
    part_has_animations && root_mesh_flags
}

/// `GetNumberOfSides`. A sculpt that is not a mesh is one side. A mesh whose
/// hollow nibble is not a triangle is eight. Otherwise the geometric type.
pub(crate) fn number_of_sides(shape: &ObjectShape) -> i32 {
    if let Some(sculpt) = crate::xml::extra_sculpt(&shape.extra_params) {
        if sculpt != SCULPT_MESH {
            return 1;
        }
        if shape.profile_curve & 0xf0 != HOLLOW_TRIANGLE {
            return 8;
        }
    }
    let mut sides = match prim_type(shape) {
        PrimKind::Box => cut_box(6, shape.profile_begin, shape.profile_end),
        PrimKind::Prism => cut_prism(5, shape.profile_begin, shape.profile_end),
        PrimKind::Cylinder => {
            let mut sides = 3;
            if shape.profile_begin > 0 || shape.profile_end > 0 {
                sides += 2;
            }
            sides
        }
        PrimKind::Sphere => {
            let mut sides = 1;
            if shape.path_begin > 0
                || shape.path_end > 0
                || shape.path_skew != 0
                || shape.path_twist_begin != shape.path_twist
            {
                sides += 2;
            }
            if shape.profile_begin > 0 || shape.profile_end > 0 || shape.profile_hollow > 0 {
                sides += 2;
            }
            sides
        }
        PrimKind::Torus => {
            let mut sides = 1;
            if path_opened(shape) {
                sides += 2;
            }
            if shape.profile_begin > 0 || shape.profile_end > 0 {
                sides += 2;
            }
            sides
        }
        PrimKind::Tube => {
            let mut sides = 4;
            if path_opened(shape) {
                sides += 2;
            }
            if shape.profile_begin > 0 || shape.profile_end > 0 {
                sides = cut_box(sides, shape.profile_begin, shape.profile_end);
            }
            sides
        }
        PrimKind::Ring => {
            let mut sides = 3;
            if path_opened(shape) {
                sides += 2;
            }
            if shape.profile_begin > 0 || shape.profile_end > 0 {
                sides = cut_prism(sides, shape.profile_begin, shape.profile_end);
            }
            sides
        }
    };
    if shape.profile_hollow > 0 {
        sides += 1;
    }
    sides
}

fn path_opened(shape: &ObjectShape) -> bool {
    shape.path_begin > 0
        || shape.path_end > 0
        || shape.path_skew != 0
        || shape.path_taper_x != 0
        || shape.path_taper_y != 0
        || shape.path_revolutions > 0
        || shape.path_radius_offset != 0
        || shape.path_twist_begin != shape.path_twist
}

fn cut_box(start: i32, begin: u16, end: u16) -> i32 {
    if begin == 0 && end == 0 {
        return start;
    }
    let mut sides = start;
    if begin > 0 {
        sides -= i32::from(begin) / 12_500;
    }
    if end > 0 {
        sides -= i32::from(end) / 12_500;
    }
    sides + 2
}

fn cut_prism(start: i32, begin: u16, end: u16) -> i32 {
    if begin == 0 && end == 0 {
        return start;
    }
    let mut sides = start;
    for cut in [begin, end] {
        if cut >= 16_667 {
            sides -= 1;
        }
        if cut >= 33_333 {
            sides -= 1;
        }
    }
    sides + 2
}

#[derive(Clone, Copy)]
enum PrimKind {
    Box,
    Prism,
    Cylinder,
    Sphere,
    Torus,
    Tube,
    Ring,
}

/// `GetPrimType(true)`. Sculpt is ignored. Anything else is a box.
fn prim_type(shape: &ObjectShape) -> PrimKind {
    let profile = shape.profile_curve & 0x07;
    let path = shape.path_curve;
    if profile == PROFILE_SQUARE {
        if path == PATH_STRAIGHT || path == PATH_FLEXIBLE {
            return PrimKind::Box;
        }
        if path == PATH_CURVE1 {
            return PrimKind::Tube;
        }
    } else if profile == PROFILE_CIRCLE {
        if path == PATH_STRAIGHT || path == PATH_FLEXIBLE {
            return PrimKind::Cylinder;
        }
        if path == PATH_CURVE1 {
            return PrimKind::Torus;
        }
    } else if profile == PROFILE_HALF {
        if path == PATH_CURVE1 || path == PATH_CURVE2 {
            return PrimKind::Sphere;
        }
    } else if profile == PROFILE_EQUILATERAL {
        if path == PATH_STRAIGHT || path == PATH_FLEXIBLE {
            return PrimKind::Prism;
        }
        if path == PATH_CURVE1 {
            return PrimKind::Ring;
        }
    }
    PrimKind::Box
}

/// `UpdateTextureEntry(byte[])`. `None` means the stored bytes stay.
/// A payload past `texture.bytes` is refused and the part is unchanged.
pub(crate) fn update_texture(
    shape: &ObjectShape,
    incoming: &[u8],
) -> Result<Option<Vec<u8>>, WireError> {
    if incoming.len() > MAX_TEXTURE_BYTES {
        return Err(too_big(TEXTURE_BYTES, MAX_TEXTURE_BYTES, incoming.len()));
    }
    let mut new_tex = parsed_entry(incoming);
    let mut old_tex = parsed_entry(&shape.texture);
    ensure_default(&mut new_tex);
    ensure_default(&mut old_tex);
    let sides = number_of_sides(shape);
    if !texture_changed(&old_tex, &new_tex, sides) {
        return Ok(None);
    }
    let stored = if sides == 1 && new_tex.has_face(0) {
        compact_face0(&new_tex)
    } else {
        new_tex
    };
    let limit = if sides <= 0 { 0 } else { sides as usize };
    Ok(Some(stored.to_bytes_max(limit)))
}

pub(crate) fn parsed_entry(data: &[u8]) -> TextureEntry {
    // A short buffer is `new TextureEntry(bytes, 0, length)` with a zero
    // texture, not a null default face. A null default is still `BLANK_TEXTURE`.
    // Bytes that do not parse become `new TextureEntry(UUID.Zero)`, as
    // `Shape.Textures` does.
    match TextureEntry::from_bytes(data) {
        Ok(entry) if entry.default_view().is_none() && data.len() < 16 => {
            TextureEntry::new(Uuid::nil())
        }
        Ok(entry) => entry,
        Err(_) => TextureEntry::new(Uuid::nil()),
    }
}

fn ensure_default(entry: &mut TextureEntry) {
    if entry.default_view().is_none() {
        *entry = TextureEntry::new(BLANK_TEXTURE);
    }
}

fn texture_changed(old_tex: &TextureEntry, new_tex: &TextureEntry, sides: i32) -> bool {
    if sides <= 0 {
        return false;
    }
    let mut texture = false;
    let mut color = false;
    for index in 0..sides as usize {
        let Some(old_face) = effective_face(old_tex, index) else {
            continue;
        };
        let Some(new_face) = effective_face(new_tex, index) else {
            continue;
        };
        if old_face.texture_id != new_face.texture_id {
            texture = true;
        }
        if old_face.rgba != new_face.rgba {
            color = true;
        }
        if texture && color {
            return true;
        }
        if other_face_field(&old_face, &new_face) {
            texture = true;
        }
    }
    texture || color
}

fn effective_face(entry: &TextureEntry, index: usize) -> Option<TextureFaceView> {
    entry.face_view(index).or_else(|| entry.default_view())
}

/// `TextureEntry.GetFace(i).MediaFlags` as `MoapModule.HandleObjectMediaRequest`
/// reads it (`MoapModule.cs` 309–313 at Pin10). `GetFace` never answers null for
/// an ordinary texture entry, so a face the wire leaves out reads the default
/// face's bit, which is what [`effective_face`] gives.
pub(crate) fn face_media_flags(entry: &TextureEntry, index: usize) -> bool {
    effective_face(entry, index).is_some_and(|view| view.media_flags)
}

fn other_face_field(old_face: &TextureFaceView, new_face: &TextureFaceView) -> bool {
    old_face.bump != new_face.bump
        || old_face.fullbright != new_face.fullbright
        || old_face.glow != new_face.glow
        || old_face.media_flags != new_face.media_flags
        || old_face.offset_u != new_face.offset_u
        || old_face.offset_v != new_face.offset_v
        || old_face.repeat_u != new_face.repeat_u
        || old_face.repeat_v != new_face.repeat_v
        || old_face.rotation != new_face.rotation
        || old_face.shiny != new_face.shiny
        || old_face.mapping != new_face.mapping
}

fn compact_face0(entry: &TextureEntry) -> TextureEntry {
    let Some(view) = entry.face_view(0) else {
        return entry.clone();
    };
    let mut fresh = TextureEntry::new(Uuid::nil());
    fresh.apply_default(&TextureFaceSet {
        texture_id: Some(view.texture_id),
        rgba: Some(view.rgba),
        repeat_u: Some(view.repeat_u),
        repeat_v: Some(view.repeat_v),
        offset_u: Some(view.offset_u),
        offset_v: Some(view.offset_v),
        rotation: Some(view.rotation),
        glow: Some(view.glow),
        bump: Some(view.bump),
        shiny: Some(view.shiny),
        fullbright: Some(view.fullbright),
        media_flags: Some(view.media_flags),
        mapping: Some(view.mapping),
        material_id: Some(view.material_id),
    });
    fresh
}

// ── The colour and alpha rules of the G12.5 row (Q499) ───────────────────────
//
// The pin's four bodies and their helpers, over one parsed texture entry and
// the part's own side count: `ColorOf` (`LSLSystemAPI.cs` 9488-9513 at Pin10
// 7dbaf74dd6, the read `llGetColor` makes at 9485), `GetAlpha` (7306-7321, the
// read `llGetAlpha` makes at 9520), `SetColor`'s
// `SetFaceColorAlpha(face, colour, null)` (7254-7263 into
// `SceneObjectPart.cs` 3970-4025, the write `llSetColor` makes at
// 9480-9483) and `SetAlpha` (7266-7299, the write `llSetAlpha` makes at
// 9515-9518). The two link forms (`llSetLinkColor` 9634-9638,
// `llSetLinkAlpha` 9628-9632) run the same two per part their link number
// selects, so the walk is the frame's and these stay per part.
//
// Every face a read here answers is the effective one: `TextureEntry.GetFace`
// never answers null for an ordinary entry, so a face the wire leaves out
// reads the default face, as [`effective_face`] already gives for the media
// row's bit.

/// `SceneObjectPart.ALL_SIDES`, the LSL constant of the same name
/// (`SceneObjectPart.cs` 99 and `LSL_Constants.cs` 362 at Pin10). The two are
/// one value, so a face argument of -1 names every face.
const ALL_SIDES: i32 = -1;

/// The component clamp `SetColor` applies before `SetFaceColorAlpha`
/// (`LSLSystemAPI.cs` 7257-7259, `Math.Max(0f, Math.Min(1f, value))`).
/// `f32::clamp` bounds every finite component and answers NaN for a NaN input
/// exactly as .NET's two calls do, so `SetFaceColorAlpha`'s own
/// `Vector3.Clamp(colour, 0, 1)` is the identity on what reaches it and is not
/// ported. This row's recording carries no NaN component, so the port claims
/// nothing of one.
fn clamp_unit(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

/// The effective RGB of one face, zero when the entry carries neither that
/// face nor a default face to inherit from. [`parsed_entry`] always answers an
/// entry with a default, so the zero is the degenerate shape only.
fn effective_rgb(entry: &TextureEntry, index: usize) -> (f32, f32, f32) {
    effective_face(entry, index).map_or((0.0, 0.0, 0.0), |view| {
        (view.rgba.r, view.rgba.g, view.rgba.b)
    })
}

/// The effective alpha of one face, zero as [`effective_rgb`]'s is.
fn effective_alpha(entry: &TextureEntry, index: usize) -> f32 {
    effective_face(entry, index).map_or(0.0, |view| view.rgba.a)
}

/// One face's RGBA written back through the entry's own setters, so a face the
/// wire leaves out is created (`CreateFace`) and the attribute bit is set only
/// where the value differs from the inherited one, as `TextureEntryFace.RGBA`
/// does. [`TextureEntry::apply_face`] refuses an index at or past `MAX_FACES`,
/// and reports that refusal through `texture.faces` before it answers the
/// `Err`, so the `let _` below keeps the readout and drops only the value. No
/// caller here reaches the refusal: every one bounds the index by the part's
/// own side count, and [`number_of_sides`] answers at most nine. Were a bound
/// to lose that, the write would take no face and leave the diagnostic behind —
/// which the recording's read-backs compare — rather than panic on a shape the
/// part itself carries and a script can ask for.
fn write_face_rgba(entry: &mut TextureEntry, index: usize, rgba: (f32, f32, f32, f32)) {
    let _ = entry.apply_face(
        index,
        &TextureFaceSet {
            rgba: Some(Color4::from_floats(rgba.0, rgba.1, rgba.2, rgba.3)),
            ..TextureFaceSet::default()
        },
    );
}

/// The default texture's RGBA written back through its own setter. The caller
/// has read the entry's default face first, so an entry with no default face
/// has nothing to write: `SetAlpha` tests `DefaultTexture != null` here while
/// `SetFaceColorAlpha`'s ALL_SIDES loop does not and would answer null on such
/// an entry, which [`parsed_entry`] never produces.
fn write_default_rgba(entry: &mut TextureEntry, rgba: (f32, f32, f32, f32)) {
    // No `let _` here, unlike `write_face_rgba` above: `apply_default` answers
    // `()`, and a `let` binding on a unit value is `clippy::let_unit_value`,
    // which `-D warnings` turns into an error. `apply_face` answers a `Result`,
    // so its binding is the one that has to be there.
    entry.apply_default(&TextureFaceSet {
        rgba: Some(Color4::from_floats(rgba.0, rgba.1, rgba.2, rgba.3)),
        ..TextureFaceSet::default()
    });
}

/// `ColorOf` (`LSLSystemAPI.cs` 9488-9513 at Pin10): the RGB `llGetColor`
/// answers. A null part and a null entry are the caller's to answer and answer
/// zero here as well. ALL_SIDES averages every face's RGB over the side count
/// in float accumulation order, and answers zero when the count is not
/// positive; a face inside [0, sides) answers that face's RGB; any other face
/// answers zero.
pub(crate) fn colour_of(entry: &TextureEntry, sides: i32, face: i32) -> [f32; 3] {
    if face == ALL_SIDES {
        if sides <= 0 {
            return [0.0; 3];
        }
        let count = sides as usize;
        let mut sum = [0.0f32; 3];
        for index in 0..count {
            let (r, g, b) = effective_rgb(entry, index);
            sum[0] += r;
            sum[1] += g;
            sum[2] += b;
        }
        let total = count as f32;
        [sum[0] / total, sum[1] / total, sum[2] / total]
    } else if face >= 0 && face < sides {
        let (r, g, b) = effective_rgb(entry, face as usize);
        [r, g, b]
    } else {
        [0.0; 3]
    }
}

/// `GetAlpha` (`LSLSystemAPI.cs` 7306-7321 at Pin10): the alpha `llGetAlpha`
/// answers. ALL_SIDES sums every face's alpha in a `double` and casts the sum
/// to a float once — which is why the pin's comment says scripts compare it
/// with `llGetNumberOfSides` — and a face inside [0, sides) answers that
/// face's alpha; any other face answers zero. The pin has no `sides <= 0`
/// guard here: the loop simply does not run and the sum stays zero.
pub(crate) fn alpha_of(entry: &TextureEntry, sides: i32, face: i32) -> f32 {
    if face == ALL_SIDES {
        let mut sum = 0.0f64;
        for index in 0..sides.max(0) as usize {
            sum += f64::from(effective_alpha(entry, index));
        }
        sum as f32
    } else if face >= 0 && face < sides {
        effective_alpha(entry, face as usize)
    } else {
        0.0
    }
}

/// `SetFaceColorAlpha(face, colour, null)` as `SetColor` calls it
/// (`SceneObjectPart.cs` 3970-4025 at Pin10, reached from `LSLSystemAPI.cs`
/// 7254-7263): the RGB of every face the argument names, each face's alpha
/// left alone while the alpha is null. A face inside [0, sides) is created and
/// written; ALL_SIDES writes every face that exists and the default texture's,
/// in the pin's own order (the face first, then the default, once per face —
/// the default's write is idempotent from the second face on); any other face
/// writes nothing and leaves the entry as it was.
pub(crate) fn set_face_colour(entry: &mut TextureEntry, sides: i32, face: i32, colour: [f32; 3]) {
    let clipped = [
        clamp_unit(colour[0]),
        clamp_unit(colour[1]),
        clamp_unit(colour[2]),
    ];
    if face >= 0 && face < sides {
        let alpha = effective_alpha(entry, face as usize);
        write_face_rgba(
            entry,
            face as usize,
            (clipped[0], clipped[1], clipped[2], alpha),
        );
    } else if face == ALL_SIDES {
        for index in 0..sides.max(0) as usize {
            // The pin tests `FaceTextures[i] != null` here and leaves a face
            // the wire never created alone; the default texture takes the
            // colour whether or not the face exists, and it is written once
            // per face as the loop does, which from the second face on is the
            // value it already holds.
            if entry.has_face(index) {
                let alpha = effective_alpha(entry, index);
                write_face_rgba(entry, index, (clipped[0], clipped[1], clipped[2], alpha));
            }
            if let Some(alpha) = entry.default_view().map(|view| view.rgba.a) {
                write_default_rgba(entry, (clipped[0], clipped[1], clipped[2], alpha));
            }
        }
    }
}

/// `SetAlpha` (`LSLSystemAPI.cs` 7266-7299 at Pin10): the alpha
/// `llSetAlpha` writes, clamped into [0, 1] and keeping each face's RGB. A
/// face inside [0, sides) is created and written; ALL_SIDES creates and writes
/// every face below the count and then the default texture's, when the entry
/// has one (the pin's null check; [`parsed_entry`] always answers an entry
/// with a default); any other face writes nothing. Unlike `SetColor` this
/// body sends no full update of its own — the entry's dirty flags are what
/// `UpdateTextureEntry` (`SceneObjectPart.cs` 5390-5413) schedules.
pub(crate) fn set_face_alpha(entry: &mut TextureEntry, sides: i32, face: i32, alpha: f32) {
    let alpha = clamp_unit(alpha);
    if face >= 0 && face < sides {
        let (r, g, b) = effective_rgb(entry, face as usize);
        write_face_rgba(entry, face as usize, (r, g, b, alpha));
    } else if face == ALL_SIDES {
        for index in 0..sides.max(0) as usize {
            let (r, g, b) = effective_rgb(entry, index);
            write_face_rgba(entry, index, (r, g, b, alpha));
        }
        if let Some(view) = entry.default_view() {
            let (r, g, b) = (view.rgba.r, view.rgba.g, view.rgba.b);
            write_default_rgba(entry, (r, g, b, alpha));
        }
    }
}

/// `UpdateShape`. Scale, texture and extra parameters stay.
pub(crate) fn apply_shape(shape: &mut ObjectShape, fields: &ShapeFields) {
    shape.path_begin = fields.path_begin;
    shape.path_end = fields.path_end;
    shape.path_scale_x = fields.path_scale_x;
    shape.path_scale_y = fields.path_scale_y;
    shape.path_shear_x = fields.path_shear_x;
    shape.path_shear_y = fields.path_shear_y;
    shape.path_skew = fields.path_skew;
    shape.profile_begin = fields.profile_begin;
    shape.profile_end = fields.profile_end;
    shape.path_curve = fields.path_curve;
    shape.profile_curve = fields.profile_curve;
    shape.profile_hollow = fields.profile_hollow;
    shape.path_radius_offset = fields.path_radius_offset;
    shape.path_revolutions = fields.path_revolutions;
    shape.path_taper_x = fields.path_taper_x;
    shape.path_taper_y = fields.path_taper_y;
    shape.path_twist = fields.path_twist;
    shape.path_twist_begin = fields.path_twist_begin;
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn shape_fields(shape: &ObjectShape) -> ShapeFields {
    ShapeFields {
        path_begin: shape.path_begin,
        path_end: shape.path_end,
        path_scale_x: shape.path_scale_x,
        path_scale_y: shape.path_scale_y,
        path_shear_x: shape.path_shear_x,
        path_shear_y: shape.path_shear_y,
        path_skew: shape.path_skew,
        profile_begin: shape.profile_begin,
        profile_end: shape.profile_end,
        path_curve: shape.path_curve,
        profile_curve: shape.profile_curve,
        profile_hollow: shape.profile_hollow,
        path_radius_offset: shape.path_radius_offset,
        path_revolutions: shape.path_revolutions,
        path_taper_x: shape.path_taper_x,
        path_taper_y: shape.path_taper_y,
        path_twist: shape.path_twist,
        path_twist_begin: shape.path_twist_begin,
    }
}

/// `ReadInUpdateExtraParam` followed by `ExtraParams`. A blob past
/// `extra.bytes` is refused.
pub(crate) fn apply_extra(
    existing: &[u8],
    kind: u16,
    in_use: bool,
    data: &[u8],
) -> Result<Vec<u8>, WireError> {
    apply_extra_param(existing, kind, in_use, data)
}

/// The `Material` setter. `None` is a value above `MaxMaterial`: the fields stay.
/// `Some` is the stored material, friction and restitution, changed or not.
pub(crate) fn apply_material(
    material: u8,
    friction: f32,
    restitution: f32,
    next: u8,
) -> Option<(u8, f32, f32)> {
    if next > MAX_MATERIAL {
        return None;
    }
    let (next_friction, next_bounce) = MATERIAL_SURFACE[usize::from(next)];
    let material = if material == next { material } else { next };
    let friction = if friction == next_friction {
        friction
    } else {
        next_friction
    };
    let restitution = if restitution == next_bounce {
        restitution
    } else {
        next_bounce
    };
    Some((material, friction, restitution))
}

/// Apply one edit to a part already checked for `CanEditObject`.
pub(crate) fn apply_edit(part: &mut ObjectPart, edit: &AppearanceEdit) -> AppearanceEffect {
    match edit {
        AppearanceEdit::Texture { bytes, .. } => match update_texture(&part.shape, bytes) {
            Ok(Some(next)) => {
                part.shape.texture = next;
                AppearanceEffect {
                    stored: true,
                    full: true,
                    anim: false,
                    physics: false,
                    child_shape: false,
                }
            }
            _ => AppearanceEffect::untouched(),
        },
        AppearanceEdit::Shape { fields, .. } => {
            apply_shape(&mut part.shape, fields);
            AppearanceEffect {
                stored: true,
                full: true,
                anim: false,
                physics: false,
                child_shape: true,
            }
        }
        AppearanceEdit::Extra {
            kind, in_use, data, ..
        } => match apply_extra(&part.shape.extra_params, *kind, *in_use, data) {
            Ok(next) => {
                part.shape.extra_params = next;
                // The caller sets `anim` from the root mesh-flags entry.
                AppearanceEffect {
                    stored: true,
                    full: true,
                    anim: false,
                    physics: false,
                    child_shape: false,
                }
            }
            Err(_) => AppearanceEffect::untouched(),
        },
        AppearanceEdit::Click { action, .. } => {
            part.click_action = *action;
            AppearanceEffect {
                stored: true,
                full: false,
                anim: false,
                physics: false,
                child_shape: false,
            }
        }
        AppearanceEdit::Material { material, .. } => {
            let Some((next, friction, restitution)) =
                apply_material(part.material, part.friction, part.restitution, *material)
            else {
                return AppearanceEffect {
                    stored: true,
                    full: false,
                    anim: false,
                    physics: true,
                    child_shape: false,
                };
            };
            let changed = part.material != next
                || part.friction != friction
                || part.restitution != restitution;
            part.material = next;
            part.friction = friction;
            part.restitution = restitution;
            AppearanceEffect {
                stored: true,
                full: changed,
                anim: false,
                physics: true,
                child_shape: false,
            }
        }
    }
}

fn too_big(id: &'static str, limit: usize, got: usize) -> WireError {
    ferroan_diag::refuse(
        id,
        ferroan_diag::Kind::Hard,
        limit as u64,
        got as u64,
        "prim appearance",
    );
    WireError::Limit { limit, got }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_shape() -> ObjectShape {
        ObjectShape {
            default_box: true,
            scale: [0.5, 0.5, 0.5],
            pcode: 9,
            path_begin: 0,
            path_end: 0,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_skew: 0,
            path_curve: PATH_STRAIGHT,
            path_radius_offset: 0,
            path_revolutions: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            profile_begin: 0,
            profile_end: 0,
            profile_curve: PROFILE_SQUARE,
            profile_hollow: 0,
            state: 0,
            last_attach_point: 0,
            texture: Vec::new(),
            extra_params: vec![0],
            media_entries: None,
            materials: None,
        }
    }

    #[test]
    fn a_box_has_six_sides_and_a_hollow_adds_one() {
        let mut shape = box_shape();
        assert_eq!(number_of_sides(&shape), 6);
        shape.profile_hollow = 1;
        assert_eq!(number_of_sides(&shape), 7);
    }

    #[test]
    fn a_non_mesh_sculpt_is_one_side_and_a_mesh_is_eight() {
        let mut shape = box_shape();
        let mut payload = [0u8; 17];
        payload[16] = 1;
        shape.extra_params = apply_extra(&[0], 0x30, true, &payload).expect("sculpt");
        assert_eq!(number_of_sides(&shape), 1);
        payload[16] = SCULPT_MESH;
        shape.extra_params = apply_extra(&[0], 0x30, true, &payload).expect("mesh");
        assert_eq!(number_of_sides(&shape), 8);
        shape.profile_curve = PROFILE_SQUARE | HOLLOW_TRIANGLE;
        assert_eq!(number_of_sides(&shape), 6);
    }

    /// The side count `StoredScene::media_facts` loops and allocates with is
    /// computed from the shape rather than read as a count, and this enumerates
    /// every equivalence class of the inputs `number_of_sides` reads: the
    /// profile and path nibbles that pick the seven prim types and the two the
    /// pin does not name, which fall back to a box; the hollow face; the path
    /// opened or not; the cut values the two cut arithmetic paths can tell
    /// apart; and the three sculpt classes. A stored row or an archive therefore
    /// cannot push the count past the bound, which is why
    /// `region.object-media-llsd` carries no separate id for it.
    #[test]
    fn the_side_count_is_bounded() {
        // Zero, the six quotients a `u16` cut divides to by 12 500, the two
        // prism thresholds and the widest `u16`: every value the cut arithmetic
        // can tell apart.
        const CUTS: [u16; 9] = [0, 1, 12_500, 16_667, 25_000, 33_333, 50_000, 62_500, 65_535];
        let mut payload = [0u8; 17];
        payload[16] = 1;
        let sculpt = apply_extra(&[0], 0x30, true, &payload).expect("sculpt extras");
        payload[16] = SCULPT_MESH;
        let mesh = apply_extra(&[0], 0x30, true, &payload).expect("mesh extras");
        let classes = [("none", vec![0u8]), ("sculpt", sculpt), ("mesh", mesh)];
        let mut widest = i32::MIN;
        let mut narrowest = i32::MAX;
        let mut counted = 0usize;
        for (class, extras) in &classes {
            for profile in [
                PROFILE_SQUARE,
                PROFILE_CIRCLE,
                PROFILE_EQUILATERAL,
                PROFILE_HALF,
                2,
                7,
            ] {
                for path in [PATH_STRAIGHT, PATH_FLEXIBLE, PATH_CURVE1, PATH_CURVE2, 0] {
                    for hollow in [0u16, 1, 27_500] {
                        for opened in [false, true] {
                            // The high nibble decides whether a mesh falls
                            // through to the geometric arithmetic (8) or takes
                            // its fixed eight.
                            for nibble in [0u8, HOLLOW_TRIANGLE] {
                                for begin in CUTS {
                                    for end in CUTS {
                                        let mut shape = box_shape();
                                        shape.profile_curve = profile | nibble;
                                        shape.path_curve = path;
                                        shape.profile_hollow = hollow;
                                        shape.path_begin = u16::from(opened);
                                        shape.path_end = u16::from(opened);
                                        shape.path_skew = i8::from(opened);
                                        shape.path_taper_x = i8::from(opened);
                                        shape.path_taper_y = i8::from(opened);
                                        shape.path_revolutions = u8::from(opened);
                                        shape.path_radius_offset = i8::from(opened);
                                        shape.path_twist_begin = i8::from(opened);
                                        shape.profile_begin = begin;
                                        shape.profile_end = end;
                                        shape.extra_params = extras.clone();
                                        let sides = number_of_sides(&shape);
                                        assert!(
                                            (-4..=9).contains(&sides),
                                            "{class}: profile {profile:#04x} path {path:#04x} \
                                             hollow {hollow} opened {opened} nibble {nibble:#04x} \
                                             cuts {begin}/{end}: {sides}"
                                        );
                                        widest = widest.max(sides);
                                        narrowest = narrowest.min(sides);
                                        counted += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        // Neither end is vacuous: the enumeration reaches both, so a count that
        // grew past nine is caught and the negative guard in `media_facts` is
        // not dead code. Nine is a box or an opened tube with both cuts and the
        // hollow face; −4 is a closed tube whose two cuts each divide to five,
        // which the pin answers the same way (`SceneObjectPart.GetNumberOfSides`
        // 4117–4139, then `new MediaEntry[nsides]` at `MoapModule.cs` 323).
        assert_eq!(widest, 9);
        assert_eq!(narrowest, -4);
        assert_eq!(counted, 3 * 6 * 5 * 3 * 2 * 2 * CUTS.len() * CUTS.len());
    }

    // ── The colour and alpha rules of the G12.5 row (Q499) ───────────────────
    //
    // The four bodies over one entry, each proven against the value a wrong
    // rule answers: an average where the pin sums, a sum where it averages, a
    // face created where the pin leaves it alone, an alpha dropped where the
    // pin keeps it, and a clamp taken to a different bound. The entry is built
    // through the codec's own setters and never sent through `to_bytes`, so
    // every value below is the exact float the rule sees and not its 1/255
    // quantum — the wire's quantization is the recording's subject, and
    // `frame/tests/colour_replay.rs` compares it against the pin's.

    /// One face's RGBA through the effective read `TextureEntry.GetFace` gives:
    /// the face itself when the wire created it, else the default face's.
    fn rgba_at(entry: &TextureEntry, index: usize) -> [f32; 4] {
        effective_face(entry, index).map_or([0.0, 0.0, 0.0, 0.0], |view| {
            [view.rgba.r, view.rgba.g, view.rgba.b, view.rgba.a]
        })
    }

    fn face_set(rgba: (f32, f32, f32, f32)) -> TextureFaceSet {
        TextureFaceSet {
            rgba: Some(Color4::from_floats(rgba.0, rgba.1, rgba.2, rgba.3)),
            ..TextureFaceSet::default()
        }
    }

    /// An entry whose first `count` faces carry `rgba` and whose default face
    /// is white and opaque, as `TextureEntry::new` leaves it. The faces at or
    /// past `count` are absent, as a wire entry leaves them.
    fn painted(count: usize, rgba: (f32, f32, f32, f32)) -> TextureEntry {
        let mut entry = TextureEntry::new(Uuid::nil());
        for index in 0..count {
            entry
                .apply_face(index, &face_set(rgba))
                .expect("an index below MAX_FACES");
        }
        entry
    }

    /// The four faces the average is over: one of each primary and black, so
    /// the sum over four sides is (1, 1, 1) and over six — the two absent ones
    /// reading the default face's white — (3, 3, 3). Both answers are exact,
    /// and they differ, so a loop that stopped at the painted faces or one
    /// that read past the side count answers different text.
    fn primaries() -> TextureEntry {
        let mut entry = TextureEntry::new(Uuid::nil());
        for (index, rgba) in [
            (1.0, 0.0, 0.0, 1.0),
            (0.0, 1.0, 0.0, 1.0),
            (0.0, 0.0, 1.0, 1.0),
            (0.0, 0.0, 0.0, 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            entry
                .apply_face(index, &face_set(rgba))
                .expect("an index below MAX_FACES");
        }
        entry
    }

    #[test]
    fn colour_of_reads_one_face_and_averages_over_the_side_count() {
        let entry = primaries();
        // One face at a time: the face itself, and an absent one the default.
        assert_eq!(colour_of(&entry, 6, 0), [1.0, 0.0, 0.0]);
        assert_eq!(colour_of(&entry, 6, 2), [0.0, 0.0, 1.0]);
        assert_eq!(colour_of(&entry, 6, 3), [0.0, 0.0, 0.0]);
        assert_eq!(colour_of(&entry, 6, 5), [1.0, 1.0, 1.0]);
        // ALL_SIDES: (1,1,1)/4 over the four painted faces and (3,3,3)/6 once
        // the two absent ones read the default face.
        assert_eq!(colour_of(&entry, 4, -1), [0.25, 0.25, 0.25]);
        assert_eq!(colour_of(&entry, 6, -1), [0.5, 0.5, 0.5]);
        // A face outside [0, sides) answers zero, past the count and negative
        // and not ALL_SIDES alike, and a non-positive side count answers zero
        // for ALL_SIDES as the pin's own guard does.
        assert_eq!(colour_of(&entry, 4, 6), [0.0, 0.0, 0.0]);
        assert_eq!(colour_of(&entry, 4, 45), [0.0, 0.0, 0.0]);
        assert_eq!(colour_of(&entry, 4, -2), [0.0, 0.0, 0.0]);
        assert_eq!(colour_of(&entry, 0, -1), [0.0, 0.0, 0.0]);
        assert_eq!(colour_of(&entry, -4, -1), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn alpha_of_sums_where_colour_of_averages() {
        // The pin's GetAlpha sums in a double and casts once, and its comment
        // gives scripts the comparison with llGetNumberOfSides. Four faces at
        // 0.25 over six sides, the two absent ones reading the default face's
        // 1, sum to 3 and average to 0.5; over the four painted faces they sum
        // to 1. A rule that averaged, or that skipped the absent faces, answers
        // different text.
        let entry = painted(4, (1.0, 1.0, 1.0, 0.25));
        assert_eq!(alpha_of(&entry, 6, -1), 3.0);
        assert_eq!(alpha_of(&entry, 4, -1), 1.0);
        assert_eq!(alpha_of(&entry, 6, 2), 0.25);
        assert_eq!(alpha_of(&entry, 6, 5), 1.0);
        assert_eq!(alpha_of(&entry, 6, 6), 0.0);
        assert_eq!(alpha_of(&entry, 6, -2), 0.0);
        assert_eq!(alpha_of(&entry, 0, -1), 0.0);
        assert_eq!(alpha_of(&entry, -4, -1), 0.0);
    }

    #[test]
    fn set_face_colour_writes_one_face_and_keeps_the_alpha_and_the_rest() {
        let mut entry = painted(3, (1.0, 1.0, 1.0, 0.5));
        set_face_colour(&mut entry, 6, 1, [0.0, 1.0, 0.0]);
        // The written face takes the colour and keeps its alpha; the faces
        // beside it are untouched; nothing past the side count was created.
        assert_eq!(rgba_at(&entry, 0), [1.0, 1.0, 1.0, 0.5]);
        assert_eq!(rgba_at(&entry, 1), [0.0, 1.0, 0.0, 0.5]);
        assert_eq!(rgba_at(&entry, 2), [1.0, 1.0, 1.0, 0.5]);
        // A face the wire never created reads the default face, and the paint
        // above did not touch it: `TextureEntry::new` leaves the default white
        // and opaque, so its alpha is 1 and not the painted faces' 0.5.
        assert_eq!(rgba_at(&entry, 4), [1.0, 1.0, 1.0, 1.0]);
        assert!(!entry.has_face(6), "a face past the count was created");
        // A face inside the count that the wire never created is created here,
        // at the alpha it inherits, as `CreateFace(face).RGBA` does.
        set_face_colour(&mut entry, 6, 4, [1.0, 0.0, 0.0]);
        assert_eq!(rgba_at(&entry, 4), [1.0, 0.0, 0.0, 1.0]);
        assert!(entry.has_face(4));
    }

    #[test]
    fn set_face_colour_all_sides_writes_the_faces_the_wire_has_and_the_default() {
        let mut entry = painted(2, (1.0, 1.0, 1.0, 0.5));
        set_face_colour(&mut entry, 6, -1, [0.0, 0.0, 1.0]);
        // The pin tests `FaceTextures[i] != null` in this loop, so a face the
        // wire never created stays absent; the default texture takes the colour
        // whether or not a face exists, and keeps its alpha.
        assert_eq!(rgba_at(&entry, 0), [0.0, 0.0, 1.0, 0.5]);
        assert_eq!(rgba_at(&entry, 1), [0.0, 0.0, 1.0, 0.5]);
        assert!(!entry.has_face(2), "an absent face was created");
        assert!(!entry.has_face(5), "an absent face was created");
        // The absent faces read the default, which took the colour and kept
        // the alpha it already had.
        assert_eq!(rgba_at(&entry, 5), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(
            entry.default_view().map(|view| view.rgba),
            Some(Color4::from_floats(0.0, 0.0, 1.0, 1.0))
        );
    }

    #[test]
    fn set_face_colour_clamps_and_writes_nothing_it_must_not_write() {
        let mut entry = painted(1, (1.0, 1.0, 1.0, 1.0));
        // A face past the count and a negative one that is not ALL_SIDES both
        // write nothing and create nothing: the pin's body has no branch for
        // either and returns without `UpdateTextureEntry`.
        set_face_colour(&mut entry, 6, 6, [0.0, 1.0, 0.0]);
        set_face_colour(&mut entry, 6, -2, [0.0, 1.0, 0.0]);
        set_face_colour(&mut entry, 6, -3, [0.0, 1.0, 0.0]);
        assert_eq!(rgba_at(&entry, 0), [1.0, 1.0, 1.0, 1.0]);
        assert!(!entry.has_face(6), "a face past the count was created");
        // The clamp is per component and into [0, 1], as `SetColor`'s two
        // `Math.Max`/`Math.Min` calls and `Vector3.Clamp` together are.
        set_face_colour(&mut entry, 6, 0, [2.0, -1.0, 0.5]);
        assert_eq!(rgba_at(&entry, 0), [1.0, 0.0, 0.5, 1.0]);
        set_face_colour(&mut entry, 6, 0, [-1.0, 2.0, 0.25]);
        assert_eq!(rgba_at(&entry, 0), [0.0, 1.0, 0.25, 1.0]);
    }

    #[test]
    fn set_face_alpha_creates_every_face_and_keeps_each_faces_colour() {
        let mut entry = painted(2, (1.0, 0.5, 0.25, 1.0));
        set_face_alpha(&mut entry, 6, -1, 0.25);
        // Unlike `SetFaceColorAlpha` this body calls `CreateFace` on every face
        // below the count, so the absent ones are created here at the colour
        // they inherit, and the default texture takes the alpha last.
        // The two painted faces keep their colour; the four the wire never
        // created are created at the colour they inherit from the default
        // face, which is white, and every face takes the new alpha.
        for index in 0..2 {
            assert_eq!(
                rgba_at(&entry, index),
                [1.0, 0.5, 0.25, 0.25],
                "face {index}"
            );
        }
        for index in 2..6 {
            assert_eq!(
                rgba_at(&entry, index),
                [1.0, 1.0, 1.0, 0.25],
                "face {index}"
            );
        }
        assert!(entry.has_face(5), "an absent face was not created");
        assert_eq!(
            entry.default_view().map(|view| view.rgba),
            Some(Color4::from_floats(1.0, 1.0, 1.0, 0.25))
        );
        // One face at a time keeps its colour and changes only the alpha.
        set_face_alpha(&mut entry, 6, 2, 0.75);
        assert_eq!(rgba_at(&entry, 2), [1.0, 1.0, 1.0, 0.75]);
        assert_eq!(rgba_at(&entry, 3), [1.0, 1.0, 1.0, 0.25]);
    }

    #[test]
    fn set_face_alpha_clamps_and_writes_nothing_past_the_count() {
        let mut entry = painted(1, (1.0, 1.0, 1.0, 1.0));
        set_face_alpha(&mut entry, 6, 6, 0.5);
        set_face_alpha(&mut entry, 6, -2, 0.5);
        assert_eq!(rgba_at(&entry, 0), [1.0, 1.0, 1.0, 1.0]);
        assert!(!entry.has_face(6), "a face past the count was created");
        // Low first, so the clamp's own bound is what the assert sees and not
        // the value the entry already held.
        set_face_alpha(&mut entry, 6, 0, -1.0);
        assert_eq!(rgba_at(&entry, 0), [1.0, 1.0, 1.0, 0.0]);
        set_face_alpha(&mut entry, 6, 0, 2.0);
        assert_eq!(rgba_at(&entry, 0), [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn set_face_colour_and_alpha_keep_the_faces_texture_id() {
        // The pin's SetFaceColorAlpha reads the face's RGBA, changes only the
        // colour components, and writes RGBA back; the face's texture_id and
        // every other attribute survive. The first-pass review flagged that the
        // recording and unit tests never exercised a face with a texture_id, so
        // a port that cleared the face's other attributes would pass. This test
        // proves the texture_id is preserved on both the single-face and
        // ALL_SIDES paths, for both llSetColor and llSetAlpha.
        let default_id = Uuid::from_u128(0xAAAA_AAAA_AAAA_AAAA_AAAA_AAAA_AAAA_AAAA);
        let face_id = Uuid::from_u128(0xBBBB_BBBB_BBBB_BBBB_BBBB_BBBB_BBBB_BBBB);

        // Build an entry whose face 0 carries a texture_id distinct from the
        // default, then write colour and alpha and check the id survives.
        let mut entry = TextureEntry::new(default_id);
        entry
            .apply_face(
                0,
                &TextureFaceSet {
                    texture_id: Some(face_id),
                    rgba: Some(Color4::from_floats(1.0, 1.0, 1.0, 1.0)),
                    ..TextureFaceSet::default()
                },
            )
            .expect("face 0");

        // llSetColor on face 0: the texture_id must not change.
        set_face_colour(&mut entry, 6, 0, [0.0, 1.0, 0.0]);
        assert_eq!(
            entry.face_view(0).map(|v| v.texture_id),
            Some(face_id),
            "llSetColor on face 0 cleared the texture_id"
        );
        assert_eq!(rgba_at(&entry, 0), [0.0, 1.0, 0.0, 1.0]);

        // llSetAlpha on face 0: the texture_id must not change.
        set_face_alpha(&mut entry, 6, 0, 0.25);
        assert_eq!(
            entry.face_view(0).map(|v| v.texture_id),
            Some(face_id),
            "llSetAlpha on face 0 cleared the texture_id"
        );
        assert_eq!(rgba_at(&entry, 0), [0.0, 1.0, 0.0, 0.25]);

        // ALL_SIDES: the pin's loop writes only RGBA on each face that exists,
        // so the texture_id on face 0 must survive the ALL_SIDES write.
        set_face_colour(&mut entry, 6, -1, [1.0, 0.0, 0.0]);
        assert_eq!(
            entry.face_view(0).map(|v| v.texture_id),
            Some(face_id),
            "llSetColor ALL_SIDES cleared face 0's texture_id"
        );

        set_face_alpha(&mut entry, 6, -1, 0.5);
        assert_eq!(
            entry.face_view(0).map(|v| v.texture_id),
            Some(face_id),
            "llSetAlpha ALL_SIDES cleared face 0's texture_id"
        );
        assert_eq!(rgba_at(&entry, 0), [1.0, 0.0, 0.0, 0.5]);
    }

    #[test]
    fn wood_to_stone_rewrites_friction_and_an_unknown_material_does_not() {
        let stone = apply_material(3, 0.6, 0.5, 0).expect("stone");
        assert_eq!(stone.0, 0);
        assert_eq!(stone.1.to_bits(), 0.8f32.to_bits());
        assert_eq!(stone.2.to_bits(), 0.4f32.to_bits());
        assert!(apply_material(3, 0.6, 0.5, 8).is_none());
    }

    #[test]
    fn the_prim_edit_fixture_matches_pin9() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/prim-edit/cases.json"
        );
        let text = std::fs::read_to_string(path).expect("prim-edit fixture");
        let digest = sha256_hex(text.as_bytes());
        let recorded = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/prim-edit/digest.txt"
        ))
        .expect("digest")
        .trim()
        .to_owned();
        assert_eq!(digest, recorded, "prim-edit digest");
        let cases: serde_json::Value = serde_json::from_str(&text).expect("json");
        let list = cases.as_array().expect("cases");
        assert!(
            list.len() < 40,
            "fixture stays a digest plus representative cases"
        );
        for case in list {
            let name = case["name"].as_str().unwrap_or("case");
            match case["kind"].as_str() {
                Some("texture") => check_texture(name, case),
                Some("shape") => check_shape(name, case),
                Some("extra") => check_extra(name, case),
                Some("click") => check_click(name, case),
                Some("material") => check_material(name, case),
                other => panic!("{name}: unexpected kind {other:?}"),
            }
        }
    }

    fn check_texture(name: &str, case: &serde_json::Value) {
        let mut shape = shape_from(case);
        shape.texture = hex_bytes(&case["before"]);
        shape.extra_params = hex_bytes(&case["extra"]);
        assert_eq!(
            number_of_sides(&shape),
            json_i32(&case["sides"]),
            "{name} sides"
        );
        let packet = hex_bytes(&case["packet"]);
        let got = update_texture(&shape, &packet).unwrap_or_else(|error| {
            panic!("{name}: {error}");
        });
        let expect = case["after"].as_str().map(decode_hex);
        assert_eq!(got, expect, "{name}");
    }

    fn check_shape(name: &str, case: &serde_json::Value) {
        let mut shape = shape_from(&case["before"]);
        let fields = fields_from(&case["packet"]);
        apply_shape(&mut shape, &fields);
        assert_eq!(shape_fields(&shape), fields_from(&case["after"]), "{name}");
    }

    fn check_extra(name: &str, case: &serde_json::Value) {
        let before = hex_bytes(&case["before"]);
        let data = hex_bytes(&case["data"]);
        let kind = json_u16(&case["type"]);
        let in_use = case["in_use"].as_bool().unwrap_or(false);
        let got = apply_extra(&before, kind, in_use, &data).unwrap_or_else(|error| {
            panic!("{name}: {error}");
        });
        assert_eq!(
            got,
            decode_hex(case["after"].as_str().unwrap_or("")),
            "{name}"
        );
    }

    fn check_click(name: &str, case: &serde_json::Value) {
        let mut part = bare_part();
        part.click_action = json_u8(&case["before"]);
        let edit = AppearanceEdit::Click {
            local_id: 1,
            action: json_u8(&case["action"]),
        };
        let effect = apply_edit(&mut part, &edit);
        assert!(effect.stored && !effect.full, "{name}");
        assert_eq!(part.click_action, json_u8(&case["after"]), "{name}");
    }

    fn check_material(name: &str, case: &serde_json::Value) {
        let mut part = bare_part();
        part.material = json_u8(&case["before_material"]);
        part.friction = f32::from_bits(json_u32(&case["before_friction_bits"]));
        part.restitution = f32::from_bits(json_u32(&case["before_restitution_bits"]));
        let edit = AppearanceEdit::Material {
            local_id: 1,
            material: json_u8(&case["next"]),
        };
        let effect = apply_edit(&mut part, &edit);
        assert!(effect.physics, "{name}");
        assert_eq!(part.material, json_u8(&case["after_material"]), "{name}");
        assert_eq!(
            part.friction.to_bits(),
            json_u32(&case["after_friction_bits"]),
            "{name} friction"
        );
        assert_eq!(
            part.restitution.to_bits(),
            json_u32(&case["after_restitution_bits"]),
            "{name} restitution"
        );
        assert_eq!(
            effect.full,
            case["full"].as_bool().unwrap_or(false),
            "{name} full"
        );
    }

    fn bare_part() -> ObjectPart {
        crate::xml::blank_part()
    }

    fn shape_from(value: &serde_json::Value) -> ObjectShape {
        let mut shape = box_shape();
        let fields = fields_from(value);
        apply_shape(&mut shape, &fields);
        shape
    }

    fn fields_from(value: &serde_json::Value) -> ShapeFields {
        ShapeFields {
            path_begin: json_u16(&value["path_begin"]),
            path_end: json_u16(&value["path_end"]),
            path_scale_x: json_u8(&value["path_scale_x"]),
            path_scale_y: json_u8(&value["path_scale_y"]),
            path_shear_x: json_u8(&value["path_shear_x"]),
            path_shear_y: json_u8(&value["path_shear_y"]),
            path_skew: json_i8(&value["path_skew"]),
            profile_begin: json_u16(&value["profile_begin"]),
            profile_end: json_u16(&value["profile_end"]),
            path_curve: json_u8(&value["path_curve"]),
            profile_curve: json_u8(&value["profile_curve"]),
            profile_hollow: json_u16(&value["profile_hollow"]),
            path_radius_offset: json_i8(&value["path_radius_offset"]),
            path_revolutions: json_u8(&value["path_revolutions"]),
            path_taper_x: json_i8(&value["path_taper_x"]),
            path_taper_y: json_i8(&value["path_taper_y"]),
            path_twist: json_i8(&value["path_twist"]),
            path_twist_begin: json_i8(&value["path_twist_begin"]),
        }
    }

    fn json_u8(value: &serde_json::Value) -> u8 {
        value.as_u64().unwrap_or(0) as u8
    }

    fn json_u16(value: &serde_json::Value) -> u16 {
        value.as_u64().unwrap_or(0) as u16
    }

    fn json_i8(value: &serde_json::Value) -> i8 {
        value.as_i64().unwrap_or(0) as i8
    }

    fn json_i32(value: &serde_json::Value) -> i32 {
        value.as_i64().unwrap_or(0) as i32
    }

    fn json_u32(value: &serde_json::Value) -> u32 {
        value.as_u64().unwrap_or(0) as u32
    }

    fn hex_bytes(value: &serde_json::Value) -> Vec<u8> {
        decode_hex(value.as_str().unwrap_or(""))
    }

    fn decode_hex(text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() / 2);
        let bytes = text.as_bytes();
        let mut index = 0;
        while index + 1 < bytes.len() {
            let high = hex_nibble(bytes[index]);
            let low = hex_nibble(bytes[index + 1]);
            out.push((high << 4) | low);
            index += 2;
        }
        out
    }

    fn hex_nibble(byte: u8) -> u8 {
        match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => 0,
        }
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(bytes);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

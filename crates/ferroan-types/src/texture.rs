/*
 * Copyright (c) 2006-2016, openmetaverse.co
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 * All rights reserved.
 *
 * - Redistribution and use in source and binary forms, with or without
 *   modification, are permitted provided that the following conditions are met:
 *
 * - Redistributions of source code must retain the above copyright notice, this
 *   list of conditions and the following disclaimer.
 * - Neither the name of the openmetaverse.co nor the names
 *   of its contributors may be used to endorse or promote products derived from
 *   this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

// Ferroan port of the texture entry. It follows these C# sources:
//   OpenMetaverse/Primitives/TextureEntry.cs: TextureAttributes,
//     TextureEntryFace (fields, constructor, property getters and setters),
//     TextureEntry (MAX_FACES, WHITE_TEXTURE, the constructors, CreateFace,
//     FromBytes, GetBytes, GetBakesBytes, AllBakedIndexes, LegacyBakedIndexes,
//     ReadFaceBitfield, WriteFaceBitfieldBytes)
//   OpenMetaverse/Helpers.cs: TEOffsetShort, TEOffsetFloat, TERotationShort,
//     TERotationFloat, TEGlowByte, TEGlowFloat
//   OpenMetaverse.Types/Utils.cs: Clamp(float, float, float)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// It was rewritten for the MIT relicense (Q407) from those C# sources and the
// C# oracle fixtures under fixtures/oracle. It contains no Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `Primitive.TextureEntry` bytes.
//!
//! Each face keeps the raw wire values (offsets and rotation as shorts, glow,
//! material and media as bytes) and an attribute mask, as
//! `TextureEntryFace` does. A face without an attribute bit reads that value
//! from the default face. `TERotationShort(TERotationFloat(s))` is not the
//! identity, so the encoder writes the stored short and never quantizes the
//! public float again.
//!
//! `GetBytes` walks the faces from the highest present one down. For each
//! attribute it writes the default value, then one group per distinct value
//! that differs from the default: a 7-bit face bitfield and the value. Faces
//! without the attribute bit, and missing faces, are left out. Colours are
//! written inverted. Each attribute ends with a zero byte.
//!
//! `GetBakesBytes` is the appearance path's encoder — the form the pin's
//! `AvatarAppearance` broadcasts, packs as `te8` and re-decodes when it copies
//! an appearance. It writes the default face and then the baked indexes
//! `{44, 43, 42, 41, 40, 20, 19, 11, 10, 9, 8}`, or the legacy six
//! `{20, 19, 11, 10, 9, 8}` when `maxfaces` is 21 or less, each present face
//! whose value differs from the default's on its own, in that order, with a
//! one-face bitfield and never grouped. Faces outside the set are never
//! written, so a receiver decodes them as the default. The texture, colour
//! and repeat sections read the C# property getters, so a face without the
//! attribute bit reads the default's value and is skipped; the sections from
//! OffsetU down read the face's stored field. A null default face encodes as
//! an empty buffer, as `GetBytes` does.
//!
//! The setters on [`TextureFaceSet`] behave as the C# properties do. A value
//! equal to the inherited one does not set the attribute bit. Bump, shiny and
//! fullbright share the material byte, and media and mapping share the media
//! byte. Their setters compare the new byte with the face's own stored byte,
//! not with the inherited one, so a face can keep inheriting a value it was
//! set to.
//!
//! OpenMetaverse does not cap a texture entry. A blob over
//! [`MAX_TEXTURE_BYTES`] is refused (`texture.bytes`), a face bitfield is
//! limited to eight 7-bit groups (`texture.bitfield`; a 45-face mask fits in
//! seven), and a face index of 45 or more is refused (`texture.faces`). C#
//! throws for that index in the repeat-V and offset-V attributes and in
//! `CreateFace`; the other attributes clamp the bitfield to 45 faces first,
//! and so does this decoder. Where C# reads past the array without a check,
//! this decoder returns [`WireError::Short`].

use uuid::Uuid;

use crate::shape::dotnet_int;
use crate::wire::{
    Color4, WireError, layout_ok, read_color4, read_f32, read_i16, read_uuid, refuse_limit,
    write_color4,
};

/// `TextureEntry.MAX_FACES`.
pub const MAX_FACES: usize = 45;

/// Ferroan refuses a texture entry larger than this. The C# reader does not.
pub const MAX_TEXTURE_BYTES: usize = 64 * 1024;

/// `TextureEntry.WHITE_TEXTURE`, `5748decc-f629-461c-9a36-a35a221fe21f`.
pub const WHITE_TEXTURE: Uuid = Uuid::from_bytes([
    0x57, 0x48, 0xde, 0xcc, 0xf6, 0x29, 0x46, 0x1c, 0x9a, 0x36, 0xa3, 0x5a, 0x22, 0x1f, 0xe2, 0x1f,
]);

/// Groups of seven face bits read before the bitfield is refused.
const MAX_BITFIELD_GROUPS: usize = 8;

/// `GetBakesBytes`'s baked face indexes: `AllBakedIndexes` and
/// `LegacyBakedIndexes`. C# picks the set by `maxfaces` (more than 21 takes
/// the full set) and writes the faces of the set it took in this order, 44
/// first.
const ALL_BAKED_INDEXES: [usize; 11] = [44, 43, 42, 41, 40, 20, 19, 11, 10, 9, 8];
const LEGACY_BAKED_INDEXES: [usize; 6] = [20, 19, 11, 10, 9, 8];

// `TextureAttributes`.
const ATTR_TEXTURE_ID: u32 = 1 << 0;
const ATTR_RGBA: u32 = 1 << 1;
const ATTR_REPEAT_U: u32 = 1 << 2;
const ATTR_REPEAT_V: u32 = 1 << 3;
const ATTR_OFFSET_U: u32 = 1 << 4;
const ATTR_OFFSET_V: u32 = 1 << 5;
const ATTR_ROTATION: u32 = 1 << 6;
const ATTR_MATERIAL: u32 = 1 << 7;
const ATTR_MEDIA: u32 = 1 << 8;
const ATTR_GLOW: u32 = 1 << 9;
const ATTR_MATERIAL_ID: u32 = 1 << 10;
const ATTR_ALL: u32 = u32::MAX;

// The material byte is SSFBBBBB (shiny, fullbright, bump). The media byte is
// .....TTM (mapping, media flag).
const BUMP_MASK: u8 = 0x1f;
const FULLBRIGHT_MASK: u8 = 0x20;
const SHINY_MASK: u8 = 0xc0;
const MEDIA_MASK: u8 = 0x01;
const TEX_MAP_MASK: u8 = 0x06;

// `Helpers` constants. C# folds these in single precision. Its `6.2831853f`
// is the same float as `TAU` (bits 0x40c90fdb).
const TWO_PI: f32 = std::f32::consts::TAU;
const ROTATION_TO_SHORT: f32 = 32768.0 / TWO_PI;
const SHORT_TO_ROTATION: f32 = TWO_PI / 32768.0;
const SHORT_TO_OFFSET: f32 = 1.0 / 32767.0;
const BYTE_TO_GLOW: f32 = 1.0 / 255.0;

/// Values passed to the public setters. Absent fields are left alone.
/// Setters run in the order the fields are declared here.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextureFaceSet {
    pub texture_id: Option<Uuid>,
    pub rgba: Option<Color4>,
    pub repeat_u: Option<f32>,
    pub repeat_v: Option<f32>,
    pub offset_u: Option<f32>,
    pub offset_v: Option<f32>,
    pub rotation: Option<f32>,
    pub glow: Option<f32>,
    pub bump: Option<u8>,
    pub shiny: Option<u8>,
    pub fullbright: Option<bool>,
    pub media_flags: Option<bool>,
    pub mapping: Option<u8>,
    pub material_id: Option<Uuid>,
}

/// What the public getters return. Unset attributes inherit the default face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextureFaceView {
    pub texture_id: Uuid,
    pub material_id: Uuid,
    pub rgba: Color4,
    pub repeat_u: f32,
    pub repeat_v: f32,
    pub offset_u: f32,
    pub offset_v: f32,
    pub rotation: f32,
    pub glow: f32,
    pub bump: u8,
    pub shiny: u8,
    pub fullbright: bool,
    pub media_flags: bool,
    pub mapping: u8,
}

/// `TextureEntryFace`: the stored values and the attribute mask.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Face {
    texture_id: Uuid,
    material_id: Uuid,
    rgba: Color4,
    repeat_u: f32,
    repeat_v: f32,
    offset_u: i16,
    offset_v: i16,
    rotation: i16,
    glow: u8,
    material: u8,
    media: u8,
    attributes: u32,
}

impl Face {
    /// `new TextureEntryFace(defaultTexture)`. A face made without a default
    /// face has every attribute bit; that is how the default face is made.
    fn new(has_default: bool) -> Self {
        Self {
            texture_id: Uuid::nil(),
            material_id: Uuid::nil(),
            rgba: Color4::from_floats(1.0, 1.0, 1.0, 1.0),
            repeat_u: 1.0,
            repeat_v: 1.0,
            offset_u: 0,
            offset_v: 0,
            rotation: 0,
            glow: 0,
            material: 0,
            media: 0,
            attributes: if has_default { 0 } else { ATTR_ALL },
        }
    }

    fn has(&self, bit: u32) -> bool {
        self.attributes & bit != 0
    }
}

/// The face a getter reads `bit` from: the face itself when it has the bit,
/// else the default face.
fn source<'a>(face: &'a Face, default: Option<&'a Face>, bit: u32) -> &'a Face {
    match default {
        Some(default) if !face.has(bit) => default,
        _ => face,
    }
}

fn view_of(face: &Face, default: Option<&Face>) -> TextureFaceView {
    let from = |bit| source(face, default, bit);
    let material = from(ATTR_MATERIAL).material;
    let media = from(ATTR_MEDIA).media;
    TextureFaceView {
        texture_id: from(ATTR_TEXTURE_ID).texture_id,
        material_id: from(ATTR_MATERIAL_ID).material_id,
        rgba: from(ATTR_RGBA).rgba,
        repeat_u: from(ATTR_REPEAT_U).repeat_u,
        repeat_v: from(ATTR_REPEAT_V).repeat_v,
        offset_u: te_offset_float(from(ATTR_OFFSET_U).offset_u),
        offset_v: te_offset_float(from(ATTR_OFFSET_V).offset_v),
        rotation: te_rotation_float(from(ATTR_ROTATION).rotation),
        glow: te_glow_float(from(ATTR_GLOW).glow),
        bump: material & BUMP_MASK,
        shiny: material & SHINY_MASK,
        fullbright: material & FULLBRIGHT_MASK != 0,
        media_flags: media & MEDIA_MASK != 0,
        mapping: media & TEX_MAP_MASK,
    }
}

/// A face being changed through its C# property setters.
struct FaceSetter<'a> {
    face: &'a mut Face,
    default: Option<&'a Face>,
}

impl FaceSetter<'_> {
    /// The setter of a plain value: compare with the inherited value, and on
    /// a difference store it and set the attribute bit.
    fn value<T: PartialEq + Copy>(&mut self, bit: u32, value: T, field: fn(&mut Face) -> &mut T) {
        let current = match self.default {
            Some(default) if !self.face.has(bit) => *field(&mut { *default }),
            _ => *field(self.face),
        };
        if current != value {
            *field(self.face) = value;
            self.face.attributes |= bit;
        }
    }

    /// The setter of part of a packed byte. C# keeps the face's own byte for
    /// the comparison, copies the inherited byte in when the attribute is
    /// unset, edits that, and sets the bit only when the result differs from
    /// the kept byte.
    fn packed(&mut self, bit: u32, field: fn(&mut Face) -> &mut u8, edit: impl FnOnce(u8) -> u8) {
        let before = *field(self.face);
        if !self.face.has(bit)
            && let Some(default) = self.default
        {
            *field(self.face) = *field(&mut { *default });
        }
        let after = edit(*field(self.face));
        if before != after {
            *field(self.face) = after;
            self.face.attributes |= bit;
        }
    }

    /// The public setters, in [`TextureFaceSet`] order.
    fn apply(&mut self, set: &TextureFaceSet) {
        if let Some(id) = set.texture_id {
            self.value(ATTR_TEXTURE_ID, id, |f| &mut f.texture_id);
        }
        if let Some(rgba) = set.rgba {
            self.value(ATTR_RGBA, rgba, |f| &mut f.rgba);
        }
        if let Some(repeat) = set.repeat_u {
            self.value(ATTR_REPEAT_U, repeat, |f| &mut f.repeat_u);
        }
        if let Some(repeat) = set.repeat_v {
            self.value(ATTR_REPEAT_V, repeat, |f| &mut f.repeat_v);
        }
        if let Some(offset) = set.offset_u {
            self.value(ATTR_OFFSET_U, te_offset_short(offset), |f| &mut f.offset_u);
        }
        if let Some(offset) = set.offset_v {
            self.value(ATTR_OFFSET_V, te_offset_short(offset), |f| &mut f.offset_v);
        }
        if let Some(rotation) = set.rotation {
            self.value(ATTR_ROTATION, te_rotation_short(rotation), |f| {
                &mut f.rotation
            });
        }
        if let Some(glow) = set.glow {
            self.value(ATTR_GLOW, te_glow_byte(glow), |f| &mut f.glow);
        }
        if let Some(bump) = set.bump {
            self.packed(ATTR_MATERIAL, |f| &mut f.material, |m| (m & 0xe0) | bump);
        }
        if let Some(shiny) = set.shiny {
            self.packed(ATTR_MATERIAL, |f| &mut f.material, |m| (m & 0x3f) | shiny);
        }
        if let Some(fullbright) = set.fullbright {
            let bit = if fullbright { FULLBRIGHT_MASK } else { 0 };
            self.packed(ATTR_MATERIAL, |f| &mut f.material, |m| (m & 0xdf) | bit);
        }
        if let Some(media) = set.media_flags {
            let bit = if media { MEDIA_MASK } else { 0 };
            self.packed(ATTR_MEDIA, |f| &mut f.media, |m| (m & 0xfe) | bit);
        }
        if let Some(mapping) = set.mapping {
            self.packed(ATTR_MEDIA, |f| &mut f.media, |m| (m & 0xf9) | mapping);
        }
        if let Some(id) = set.material_id {
            self.value(ATTR_MATERIAL_ID, id, |f| &mut f.material_id);
        }
    }
}

/// `Primitive.TextureEntry`. `faces[i]` is `None` when that face was never
/// created. Getters on a missing face are the default face; the wire form
/// omits it.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureEntry {
    default: Option<Face>,
    faces: [Option<Face>; MAX_FACES],
}

/// The read cursor of `FromBytes`.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], WireError> {
        let end = self.pos + len;
        let bytes = self.data.get(self.pos..end).ok_or(WireError::Short {
            need: end,
            got: self.data.len(),
        })?;
        self.pos = end;
        Ok(bytes)
    }

    fn byte(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }

    fn uuid(&mut self) -> Result<Uuid, WireError> {
        read_uuid(self.take(16)?)
    }

    fn color(&mut self) -> Result<Color4, WireError> {
        read_color4(self.take(4)?, true)
    }

    fn float(&mut self) -> Result<f32, WireError> {
        Ok(read_f32(self.take(4)?))
    }

    fn short(&mut self) -> Result<i16, WireError> {
        Ok(read_i16(self.take(2)?))
    }

    /// `ReadFaceBitfield`: `None` at the end of the data or at a zero byte
    /// (which is consumed). Otherwise the face bits and the number of faces
    /// they cover, seven per byte, most significant group first.
    fn bitfield(&mut self) -> Result<Option<(u64, usize)>, WireError> {
        if self.pos >= self.data.len() {
            return Ok(None);
        }
        let mut byte = self.byte()?;
        if byte == 0 {
            return Ok(None);
        }
        let mut bits = u64::from(byte & 0x7f);
        let mut groups = 1;
        while byte & 0x80 != 0 {
            if groups == MAX_BITFIELD_GROUPS {
                return Err(refuse_limit(
                    ferroan_diag::TEXTURE_BITFIELD,
                    MAX_BITFIELD_GROUPS,
                    groups + 1,
                ));
            }
            byte = self.byte()?;
            bits = (bits << 7) | u64::from(byte & 0x7f);
            groups += 1;
        }
        Ok(Some((bits, groups * 7)))
    }
}

/// `WriteFaceBitfieldBytes`: seven bits per byte, most significant group
/// first, the high bit set on every byte but the last. Zero writes nothing.
fn write_bitfield(out: &mut Vec<u8>, bits: u64) {
    if bits == 0 {
        return;
    }
    let mut groups = 1;
    while groups < 9 && bits >> (7 * groups) != 0 {
        groups += 1;
    }
    for group in (1..groups).rev() {
        out.push(((bits >> (7 * group)) as u8) | 0x80);
    }
    out.push((bits & 0x7f) as u8);
}

/// One `GetBakesBytes` section: the default face's value, then, in the baked
/// index order, each present face whose value differs from the default's,
/// written with its own one-face bitfield and never grouped. `read` is the
/// C# property getter for the texture, colour and repeat sections, so a face
/// without the attribute bit reads the default face's value and is skipped;
/// the sections from OffsetU down read the face's stored field, as C#'s `m_`
/// fields do. Values compare as C# `==` does, so a NaN is never skipped as
/// equal.
fn baked_section<T: PartialEq + Copy>(
    out: &mut Vec<u8>,
    faces: &[Option<Face>; MAX_FACES],
    default: &Face,
    baked: &[usize],
    read: impl Fn(&Face, &Face) -> T,
    write: impl Fn(&mut Vec<u8>, T),
) {
    let inherited = read(default, default);
    write(out, inherited);
    for &index in baked {
        let Some(face) = faces[index].as_ref() else {
            continue;
        };
        let own = read(face, default);
        if own == inherited {
            continue;
        }
        write_bitfield(out, 1u64 << index);
        write(out, own);
    }
    out.push(0);
}

/// The state `GetBytes` carries from one attribute to the next.
struct Encoder<'a> {
    faces: &'a [Option<Face>; MAX_FACES],
    default: &'a Face,
    /// The highest present face below `maxfaces`, if any.
    top: Option<usize>,
    /// The missing faces below `maxfaces`, one bit each.
    missing: u64,
    out: Vec<u8>,
}

impl Encoder<'_> {
    /// One attribute of `GetBytes`: the default value, then, from the top
    /// face down, each face that has the attribute and a value other than the
    /// default, grouped with every lower face that has the same value. The
    /// values compare as C# `==` does, so a NaN is never grouped.
    fn attribute(
        &mut self,
        bit: u32,
        write: impl Fn(&mut Vec<u8>, &Face),
        same: impl Fn(&Face, &Face) -> bool,
    ) {
        write(&mut self.out, self.default);
        let mut done = self.missing;
        if let Some(top) = self.top {
            for index in (0..=top).rev() {
                let mut group = 1u64 << index;
                if done & group != 0 {
                    continue;
                }
                let Some(face) = self.faces[index].as_ref() else {
                    continue;
                };
                if !face.has(bit) || same(face, self.default) {
                    continue;
                }
                for lower in (0..index).rev() {
                    let mask = 1u64 << lower;
                    if done & mask != 0 {
                        continue;
                    }
                    let Some(other) = self.faces[lower].as_ref() else {
                        continue;
                    };
                    if other.has(bit) && same(other, face) {
                        done |= mask;
                        group |= mask;
                    }
                }
                write_bitfield(&mut self.out, group);
                write(&mut self.out, face);
            }
        }
        self.out.push(0);
    }
}

fn face_limit(index: usize) -> WireError {
    refuse_limit(ferroan_diag::TEXTURE_FACES, MAX_FACES, index)
}

impl TextureEntry {
    /// `new TextureEntry(defaultTextureID)`.
    pub fn new(default_texture: Uuid) -> Self {
        let mut default = Face::new(false);
        default.texture_id = default_texture;
        Self {
            default: Some(default),
            faces: [None; MAX_FACES],
        }
    }

    /// Setters on the default face. The default face starts with every
    /// attribute bit set, which is what `new TextureEntryFace(null)` does.
    /// An entry decoded from fewer than 16 bytes has no default face; C#
    /// throws there, and this does nothing.
    pub fn apply_default(&mut self, set: &TextureFaceSet) {
        if let Some(face) = self.default.as_mut() {
            FaceSetter {
                face,
                default: None,
            }
            .apply(set);
        }
    }

    /// `CreateFace` followed by the public setters, in [`TextureFaceSet`] order.
    /// An index of [`MAX_FACES`] or more is [`WireError::Limit`].
    pub fn apply_face(&mut self, index: usize, set: &TextureFaceSet) -> Result<(), WireError> {
        let has_default = self.default.is_some();
        let slot = self.faces.get_mut(index).ok_or_else(|| face_limit(index))?;
        let face = slot.get_or_insert_with(|| Face::new(has_default));
        FaceSetter {
            face,
            default: self.default.as_ref(),
        }
        .apply(set);
        Ok(())
    }

    /// The default face's getters, or `None` when the entry has no default
    /// face (it was decoded from fewer than 16 bytes).
    pub fn default_view(&self) -> Option<TextureFaceView> {
        self.default.as_ref().map(|face| view_of(face, None))
    }

    /// `FaceTextures[index] != null`. A missing face still inherits the default
    /// on the wire; this is the face object itself.
    pub fn has_face(&self, index: usize) -> bool {
        matches!(self.faces.get(index), Some(Some(_)))
    }

    /// `None` when `FaceTextures[index]` is null. A missing face still inherits
    /// the default on the wire; this is the face object itself.
    pub fn face_view(&self, index: usize) -> Option<TextureFaceView> {
        let face = self.faces.get(index)?.as_ref()?;
        Some(view_of(face, self.default.as_ref()))
    }

    /// `GetBytes()` with `maxfaces` 45.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.to_bytes_max(MAX_FACES)
    }

    /// `GetBytes(maxfaces)`. Faces at or above `max_faces` are left out.
    /// A null default face encodes as an empty buffer.
    pub fn to_bytes_max(&self, max_faces: usize) -> Vec<u8> {
        let Some(default) = self.default.as_ref() else {
            return Vec::new();
        };
        // C# finds the missing faces and the highest present face while it
        // writes the texture attribute, and every later attribute starts from
        // them. Finding them first gives the same texture bytes as well: a
        // missing face is skipped either way.
        let limit = max_faces.min(MAX_FACES);
        let mut missing = 0u64;
        let mut top = None;
        for index in (0..limit).rev() {
            match self.faces[index] {
                None => missing |= 1 << index,
                Some(_) if top.is_none() => top = Some(index),
                Some(_) => {}
            }
        }
        let mut encoder = Encoder {
            faces: &self.faces,
            default,
            top,
            missing,
            out: Vec::with_capacity(256),
        };
        encoder.attribute(
            ATTR_TEXTURE_ID,
            |out, f| out.extend_from_slice(f.texture_id.as_bytes()),
            |a, b| a.texture_id == b.texture_id,
        );
        encoder.attribute(
            ATTR_RGBA,
            |out, f| {
                let mut bytes = [0u8; 4];
                layout_ok(write_color4(f.rgba, true, &mut bytes));
                out.extend_from_slice(&bytes);
            },
            |a, b| a.rgba == b.rgba,
        );
        encoder.attribute(
            ATTR_REPEAT_U,
            |out, f| out.extend_from_slice(&f.repeat_u.to_le_bytes()),
            |a, b| a.repeat_u == b.repeat_u,
        );
        encoder.attribute(
            ATTR_REPEAT_V,
            |out, f| out.extend_from_slice(&f.repeat_v.to_le_bytes()),
            |a, b| a.repeat_v == b.repeat_v,
        );
        encoder.attribute(
            ATTR_OFFSET_U,
            |out, f| out.extend_from_slice(&f.offset_u.to_le_bytes()),
            |a, b| a.offset_u == b.offset_u,
        );
        encoder.attribute(
            ATTR_OFFSET_V,
            |out, f| out.extend_from_slice(&f.offset_v.to_le_bytes()),
            |a, b| a.offset_v == b.offset_v,
        );
        encoder.attribute(
            ATTR_ROTATION,
            |out, f| out.extend_from_slice(&f.rotation.to_le_bytes()),
            |a, b| a.rotation == b.rotation,
        );
        encoder.attribute(
            ATTR_MATERIAL,
            |out, f| out.push(f.material),
            |a, b| a.material == b.material,
        );
        encoder.attribute(
            ATTR_MEDIA,
            |out, f| out.push(f.media),
            |a, b| a.media == b.media,
        );
        encoder.attribute(
            ATTR_GLOW,
            |out, f| out.push(f.glow),
            |a, b| a.glow == b.glow,
        );
        encoder.attribute(
            ATTR_MATERIAL_ID,
            |out, f| out.extend_from_slice(f.material_id.as_bytes()),
            |a, b| a.material_id == b.material_id,
        );
        encoder.out
    }

    /// `GetBakesBytes()`: the appearance path's encoder. The pin's
    /// `AvatarAppearance` broadcasts it, packs it as `te8` and re-decodes it
    /// when it copies an appearance, and the viewer's bake entry arrives in
    /// this form.
    pub fn to_bakes_bytes(&self) -> Vec<u8> {
        self.to_bakes_bytes_max(MAX_FACES)
    }

    /// `GetBakesBytes(maxfaces)`. `maxfaces` only picks the index set: C#
    /// takes the full baked set above 21 and the legacy six at or below it,
    /// and then writes the faces of the set it took even at indexes past
    /// `maxfaces`, because `FaceTextures` is always 45 long. A null default
    /// face encodes as an empty buffer.
    pub fn to_bakes_bytes_max(&self, max_faces: usize) -> Vec<u8> {
        let Some(default) = self.default.as_ref() else {
            return Vec::new();
        };
        let baked = if max_faces.min(MAX_FACES) > 21 {
            ALL_BAKED_INDEXES.as_slice()
        } else {
            LEGACY_BAKED_INDEXES.as_slice()
        };
        let mut out = Vec::with_capacity(320);
        // The texture, colour and repeat sections read the C# property
        // getters, through `source`; the sections from OffsetU down read the
        // face's stored field. Colours are written inverted, as `GetBytes`
        // writes them, and the offsets, rotation and glow stay as the stored
        // short or byte.
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, default| source(face, Some(default), ATTR_TEXTURE_ID).texture_id,
            |out, id| out.extend_from_slice(id.as_bytes()),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, default| source(face, Some(default), ATTR_RGBA).rgba,
            |out, rgba| {
                let mut bytes = [0u8; 4];
                layout_ok(write_color4(rgba, true, &mut bytes));
                out.extend_from_slice(&bytes);
            },
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, default| source(face, Some(default), ATTR_REPEAT_U).repeat_u,
            |out, repeat| out.extend_from_slice(&repeat.to_le_bytes()),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, default| source(face, Some(default), ATTR_REPEAT_V).repeat_v,
            |out, repeat| out.extend_from_slice(&repeat.to_le_bytes()),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, _| face.offset_u,
            |out, offset| out.extend_from_slice(&offset.to_le_bytes()),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, _| face.offset_v,
            |out, offset| out.extend_from_slice(&offset.to_le_bytes()),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, _| face.rotation,
            |out, rotation| out.extend_from_slice(&rotation.to_le_bytes()),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, _| face.material,
            |out, material| out.push(material),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, _| face.media,
            |out, media| out.push(media),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, _| face.glow,
            |out, glow| out.push(glow),
        );
        baked_section(
            &mut out,
            &self.faces,
            default,
            baked,
            |face, _| face.material_id,
            |out, id| out.extend_from_slice(id.as_bytes()),
        );
        out
    }

    /// `new TextureEntry(data, 0, data.Length)`. Fewer than 16 bytes is an
    /// entry with no default face and no faces.
    pub fn from_bytes(data: &[u8]) -> Result<Self, WireError> {
        if data.len() > MAX_TEXTURE_BYTES {
            return Err(refuse_limit(
                ferroan_diag::TEXTURE_BYTES,
                MAX_TEXTURE_BYTES,
                data.len(),
            ));
        }
        if data.len() < 16 {
            return Ok(Self {
                default: None,
                faces: [None; MAX_FACES],
            });
        }
        let mut entry = Self::new(Uuid::nil());
        let mut reader = Reader { data, pos: 0 };
        entry.read_attribute(&mut reader, ATTR_TEXTURE_ID, true, Reader::uuid, |f, v| {
            f.texture_id = v;
        })?;
        entry.read_attribute(&mut reader, ATTR_RGBA, true, Reader::color, |f, v| {
            f.rgba = v
        })?;
        entry.read_attribute(&mut reader, ATTR_REPEAT_U, true, Reader::float, |f, v| {
            f.repeat_u = v;
        })?;
        // C# does not clamp the repeat-V and offset-V bitfields to 45 faces.
        entry.read_attribute(&mut reader, ATTR_REPEAT_V, false, Reader::float, |f, v| {
            f.repeat_v = v;
        })?;
        entry.read_attribute(&mut reader, ATTR_OFFSET_U, true, Reader::short, |f, v| {
            f.offset_u = v;
        })?;
        entry.read_attribute(&mut reader, ATTR_OFFSET_V, false, Reader::short, |f, v| {
            f.offset_v = v;
        })?;
        entry.read_attribute(&mut reader, ATTR_ROTATION, true, Reader::short, |f, v| {
            f.rotation = v;
        })?;
        entry.read_attribute(&mut reader, ATTR_MATERIAL, true, Reader::byte, |f, v| {
            f.material = v;
        })?;
        entry.read_attribute(&mut reader, ATTR_MEDIA, true, Reader::byte, |f, v| {
            f.media = v
        })?;
        entry.read_attribute(&mut reader, ATTR_GLOW, true, Reader::byte, |f, v| {
            f.glow = v
        })?;
        // The material ids are optional: C# reads them only while 16 bytes
        // remain before each bitfield.
        if reader.pos + 16 <= data.len() {
            let id = reader.uuid()?;
            if let Some(default) = entry.default.as_mut() {
                default.material_id = id;
            }
            while reader.pos + 16 <= data.len() {
                let Some((bits, size)) = reader.bitfield()? else {
                    break;
                };
                let id = reader.uuid()?;
                entry.set_faces(bits, size.min(MAX_FACES), ATTR_MATERIAL_ID, |f| {
                    f.material_id = id;
                })?;
            }
        }
        Ok(entry)
    }

    /// One attribute of `FromBytes`: the default value, then each bitfield
    /// and its value until a zero byte or the end of the data.
    fn read_attribute<'d, T: Copy>(
        &mut self,
        reader: &mut Reader<'d>,
        bit: u32,
        clamp: bool,
        read: fn(&mut Reader<'d>) -> Result<T, WireError>,
        store: fn(&mut Face, T),
    ) -> Result<(), WireError> {
        let value = read(reader)?;
        if let Some(default) = self.default.as_mut() {
            store(default, value);
        }
        while let Some((bits, size)) = reader.bitfield()? {
            let size = if clamp { size.min(MAX_FACES) } else { size };
            let value = read(reader)?;
            self.set_faces(bits, size, bit, |f| store(f, value))?;
        }
        Ok(())
    }

    /// `CreateFace(face)` for each set bit below `size`, then the value and
    /// the attribute bit.
    fn set_faces(
        &mut self,
        bits: u64,
        size: usize,
        bit: u32,
        store: impl Fn(&mut Face),
    ) -> Result<(), WireError> {
        let has_default = self.default.is_some();
        for index in (0..size).filter(|index| bits & (1u64 << index) != 0) {
            let slot = self.faces.get_mut(index).ok_or_else(|| face_limit(index))?;
            let face = slot.get_or_insert_with(|| Face::new(has_default));
            store(face);
            face.attributes |= bit;
        }
        Ok(())
    }
}

/// `Utils.Clamp(float, float, float)`. NaN clamps to `max`.
fn clamp(value: f32, min: f32, max: f32) -> f32 {
    if value < max {
        if value > min { value } else { min }
    } else {
        max
    }
}

/// `Helpers.TEOffsetShort`.
fn te_offset_short(offset: f32) -> i16 {
    let scaled = clamp(offset, -1.0, 1.0) * 32767.0;
    let rounded = if scaled >= 0.0 {
        scaled + 0.5
    } else {
        scaled - 0.5
    };
    dotnet_int(rounded) as i16
}

/// `Helpers.TEOffsetFloat(short)`.
fn te_offset_float(offset: i16) -> f32 {
    f32::from(offset) * SHORT_TO_OFFSET
}

/// `Helpers.TERotationShort`: the IEEE remainder by two pi in double
/// precision, then scaled and rounded half away from zero.
fn te_rotation_short(rotation: f32) -> i16 {
    let reduced = remainder_two_pi(f64::from(rotation)) as f32;
    let scaled = reduced * ROTATION_TO_SHORT;
    let rounded = if scaled >= 0.0 {
        scaled + 0.5
    } else {
        scaled - 0.5
    };
    dotnet_int(rounded) as i16
}

/// `Helpers.TERotationFloat(short)`.
fn te_rotation_float(rotation: i16) -> f32 {
    f32::from(rotation) * SHORT_TO_ROTATION
}

/// `Helpers.TEGlowByte`.
fn te_glow_byte(glow: f32) -> u8 {
    dotnet_int(glow * 255.0) as u8
}

/// `Helpers.TEGlowFloat(byte)`.
fn te_glow_float(glow: u8) -> f32 {
    f32::from(glow) * BYTE_TO_GLOW
}

/// `Math.IEEERemainder(x, TWO_PI)`: `x - n * TWO_PI`, with `n` the integer
/// nearest to `x / TWO_PI` and a tie going to the even `n`. The result keeps
/// the sign of `x` when it is zero. Infinity and NaN give NaN.
fn remainder_two_pi(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    let period = f64::from(TWO_PI);
    let half = period * 0.5;
    // The remainder by twice the period keeps the parity of the quotient, and
    // each subtraction below is exact.
    let mut r = x.abs() % (2.0 * period);
    if r > half {
        r -= period;
        if r >= half {
            r -= period;
        }
    }
    if x.is_sign_negative() { -r } else { r }
}

#[cfg(test)]
#[path = "texture_tests.rs"]
mod tests;

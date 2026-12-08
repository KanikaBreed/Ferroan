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

// Ferroan port of the extra-parameter blocks. It follows these C# sources:
//   OpenMetaverse/Primitives/Primitive.cs: FlexibleData, LightData, LightImage,
//     SculptData (their byte constructors and GetBytes), GetExtraParamsBytes,
//     SetExtraParamsFromBytes
//   OpenMetaverse.Types/EnumsPrimitive.cs: ExtraParamType, SculptType
//   OpenMetaverse.Types/UtilsConversions.cs: BytesToUInt16, BytesToUInt
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// It was rewritten for the MIT relicense (Q407) from those C# sources and the
// C# oracle fixtures under fixtures/oracle. It contains no Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Extra parameters on an object update: flexible, light, light image, sculpt.
//!
//! `GetExtraParamsBytes` writes only those four, in that order. A sculpt whose
//! low three type bits say mesh is written as the mesh type (`0x60`). The
//! viewer's extended mesh (`0x70`), render material (`0x80`) and reflection
//! probe (`0x90`) blocks are skipped by their declared length on decode and
//! are not written again.
//!
//! The decoder follows `SetExtraParamsFromBytes` read by read:
//!
//! - The type word is read without a bounds check in C#. Here a type word past
//!   the end is [`WireError::Short`].
//! - `BytesToUInt` returns 0 when fewer than four bytes remain, so a cut-off
//!   length field reads as 0.
//! - The flexible and sculpt readers test the length of the whole buffer, not
//!   what is left at the read position; the light and light-image readers test
//!   what is left. A block that fails its test is present with zero values
//!   (black for a light). A block that passes but runs past the end reads past
//!   the array in C#; here it is [`WireError::Short`].
//! - The cursor moves by the declared length as a C# `int`, so a length of
//!   2^31 or more moves it backwards. A later read before the start is
//!   [`WireError::Short`].
//! - A later block of the same type replaces an earlier one.
//!
//! A light keeps its intensity in the colour's alpha byte and sets `Color.A`
//! to 1 on decode. Flexible tension, drag, gravity and wind are written as
//! `(byte)(value * 10.01f)` and read back as `byte / 10`.

use glam::Vec3;
use uuid::Uuid;

use crate::shape::dotnet_int;
use crate::wire::{
    Color4, WireError, layout_ok, read_color4, read_f32, read_uuid, read_vec3, refuse_limit,
    write_color4, write_uuid, write_vec3,
};

/// OpenMetaverse does not cap an extra-parameter blob. Ferroan refuses a blob
/// larger than this (limit id `extra.bytes`).
pub const MAX_EXTRA_BYTES: usize = 64 * 1024;

const TYPE_FLEXIBLE: u16 = 0x10;
const TYPE_LIGHT: u16 = 0x20;
const TYPE_SCULPT: u16 = 0x30;
const TYPE_LIGHT_IMAGE: u16 = 0x40;
const TYPE_MESH: u16 = 0x60;

const SCULPT_TYPE_MASK: u8 = 7;
const SCULPT_MESH: u8 = 5;
const SCULPT_INVERT: u8 = 64;
const SCULPT_MIRROR: u8 = 128;

const FLEXIBLE_LEN: usize = 16;
const LIGHT_LEN: usize = 16;
const LIGHT_IMAGE_LEN: usize = 28;
const SCULPT_LEN: usize = 17;

/// `Primitive.FlexibleData`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlexibleData {
    pub softness: i32,
    pub gravity: f32,
    pub drag: f32,
    pub wind: f32,
    pub tension: f32,
    pub force: Vec3,
}

/// `Primitive.LightData`. After a decode, `color.a` is 1 and `intensity` holds
/// the alpha byte that was on the wire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightData {
    pub color: Color4,
    pub intensity: f32,
    pub radius: f32,
    pub cutoff: f32,
    pub falloff: f32,
}

/// `Primitive.LightImage`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightImage {
    pub texture: Uuid,
    pub params: Vec3,
}

/// `Primitive.SculptData`. `type_byte` is the raw byte, invert and mirror
/// included. OpenMetaverse's `Type` getter is only the low three bits, and
/// its setter replaces the whole byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SculptData {
    pub texture: Uuid,
    pub type_byte: u8,
}

/// The four extra-parameter blocks `GetExtraParamsBytes` emits, in that order.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ExtraParams {
    pub flexible: Option<FlexibleData>,
    pub light: Option<LightData>,
    pub light_image: Option<LightImage>,
    pub sculpt: Option<SculptData>,
}

impl SculptData {
    /// `SculptData.Type`, which masks with 7.
    pub fn sculpt_type(self) -> u8 {
        self.type_byte & SCULPT_TYPE_MASK
    }

    /// `SculptData.Invert`: bit 64 of the raw byte.
    pub fn invert(self) -> bool {
        self.type_byte & SCULPT_INVERT != 0
    }

    /// `SculptData.Mirror`: bit 128 of the raw byte.
    pub fn mirror(self) -> bool {
        self.type_byte & SCULPT_MIRROR != 0
    }
}

/// C# `(byte)` of a float, as .NET 9 and later convert it.
fn dotnet_byte(value: f32) -> u8 {
    dotnet_int(value) as u8
}

impl FlexibleData {
    /// `FlexibleData.GetBytes`. Softness bit 1 is the top bit of the tension
    /// byte and bit 0 the top bit of the drag byte.
    fn to_bytes(self) -> [u8; FLEXIBLE_LEN] {
        let mut out = [0u8; FLEXIBLE_LEN];
        out[0] = (((self.softness & 2) << 6) as u8) | (dotnet_byte(self.tension * 10.01) & 0x7f);
        out[1] = (((self.softness & 1) << 7) as u8) | (dotnet_byte(self.drag * 10.01) & 0x7f);
        out[2] = dotnet_byte((self.gravity + 10.0) * 10.01);
        out[3] = dotnet_byte(self.wind * 10.01);
        layout_ok(write_vec3(self.force, &mut out[4..]));
        out
    }

    /// `new FlexibleData(data, pos)`, with `data` the whole buffer.
    fn read(data: &[u8], at: usize) -> Result<Self, WireError> {
        if data.len() < 5 {
            return Ok(Self {
                softness: 0,
                gravity: 0.0,
                drag: 0.0,
                wind: 0.0,
                tension: 0.0,
                force: Vec3::ZERO,
            });
        }
        let block = span(data, at, FLEXIBLE_LEN)?;
        Ok(Self {
            softness: i32::from(((block[0] & 0x80) >> 6) | ((block[1] & 0x80) >> 7)),
            tension: f32::from(block[0] & 0x7f) / 10.0,
            drag: f32::from(block[1] & 0x7f) / 10.0,
            gravity: f32::from(block[2]) / 10.0 - 10.0,
            wind: f32::from(block[3]) / 10.0,
            force: read_vec3(&block[4..])?,
        })
    }
}

impl LightData {
    /// `LightData.GetBytes`: the colour with `A` replaced by the intensity,
    /// then radius, cutoff and falloff.
    fn to_bytes(self) -> [u8; LIGHT_LEN] {
        let mut out = [0u8; LIGHT_LEN];
        let color = Color4 {
            a: self.intensity,
            ..self.color
        };
        layout_ok(write_color4(color, false, &mut out[..4]));
        out[4..8].copy_from_slice(&self.radius.to_le_bytes());
        out[8..12].copy_from_slice(&self.cutoff.to_le_bytes());
        out[12..16].copy_from_slice(&self.falloff.to_le_bytes());
        out
    }

    /// `new LightData(data, pos)`.
    fn read(data: &[u8], at: usize) -> Result<Self, WireError> {
        if remaining(data, at) < LIGHT_LEN {
            return Ok(Self {
                color: Color4::from_floats(0.0, 0.0, 0.0, 1.0),
                intensity: 0.0,
                radius: 0.0,
                cutoff: 0.0,
                falloff: 0.0,
            });
        }
        let block = span(data, at, LIGHT_LEN)?;
        let wire = read_color4(&block[..4], false)?;
        Ok(Self {
            color: Color4 { a: 1.0, ..wire },
            intensity: wire.a,
            radius: read_f32(&block[4..8]),
            cutoff: read_f32(&block[8..12]),
            falloff: read_f32(&block[12..16]),
        })
    }
}

impl LightImage {
    /// `LightImage.GetBytes`.
    fn to_bytes(self) -> [u8; LIGHT_IMAGE_LEN] {
        let mut out = [0u8; LIGHT_IMAGE_LEN];
        layout_ok(write_uuid(&self.texture, &mut out[..16]));
        layout_ok(write_vec3(self.params, &mut out[16..]));
        out
    }

    /// `new LightImage(data, pos)`.
    fn read(data: &[u8], at: usize) -> Result<Self, WireError> {
        if remaining(data, at) < LIGHT_IMAGE_LEN {
            return Ok(Self {
                texture: Uuid::nil(),
                params: Vec3::ZERO,
            });
        }
        let block = span(data, at, LIGHT_IMAGE_LEN)?;
        Ok(Self {
            texture: read_uuid(block)?,
            params: read_vec3(&block[16..])?,
        })
    }
}

impl SculptData {
    /// `SculptData.GetBytes`.
    fn to_bytes(self) -> [u8; SCULPT_LEN] {
        let mut out = [0u8; SCULPT_LEN];
        layout_ok(write_uuid(&self.texture, &mut out[..16]));
        out[16] = self.type_byte;
        out
    }

    /// `new SculptData(data, pos)`, with `data` the whole buffer.
    fn read(data: &[u8], at: usize) -> Result<Self, WireError> {
        if data.len() < SCULPT_LEN {
            return Ok(Self {
                texture: Uuid::nil(),
                type_byte: 0,
            });
        }
        let block = span(data, at, SCULPT_LEN)?;
        Ok(Self {
            texture: read_uuid(block)?,
            type_byte: block[16],
        })
    }
}

/// Bytes left from `at`; none when `at` is past the end.
fn remaining(data: &[u8], at: usize) -> usize {
    data.len().saturating_sub(at)
}

/// `len` bytes from `at`, or [`WireError::Short`] where C# would read past the
/// array.
fn span(data: &[u8], at: usize, len: usize) -> Result<&[u8], WireError> {
    let end = at.saturating_add(len);
    data.get(at..end).ok_or(WireError::Short {
        need: end,
        got: data.len(),
    })
}

fn push_block(out: &mut Vec<u8>, kind: u16, payload: &[u8]) {
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

impl ExtraParams {
    /// `Primitive.GetExtraParamsBytes`. An empty prim is a single zero count.
    pub fn to_bytes(self) -> Vec<u8> {
        let count = [
            self.flexible.is_some(),
            self.light.is_some(),
            self.light_image.is_some(),
            self.sculpt.is_some(),
        ]
        .into_iter()
        .filter(|present| *present)
        .count();
        let mut out =
            Vec::with_capacity(1 + 4 * 6 + FLEXIBLE_LEN + LIGHT_LEN + LIGHT_IMAGE_LEN + SCULPT_LEN);
        out.push(count as u8);
        if let Some(flexible) = self.flexible {
            push_block(&mut out, TYPE_FLEXIBLE, &flexible.to_bytes());
        }
        if let Some(light) = self.light {
            push_block(&mut out, TYPE_LIGHT, &light.to_bytes());
        }
        if let Some(image) = self.light_image {
            push_block(&mut out, TYPE_LIGHT_IMAGE, &image.to_bytes());
        }
        if let Some(sculpt) = self.sculpt {
            let kind = if sculpt.sculpt_type() == SCULPT_MESH {
                TYPE_MESH
            } else {
                TYPE_SCULPT
            };
            push_block(&mut out, kind, &sculpt.to_bytes());
        }
        out
    }

    /// `Primitive.SetExtraParamsFromBytes(data, 0)` on a fresh prim. Unknown
    /// types are skipped by their declared length. A blob over
    /// [`MAX_EXTRA_BYTES`] is [`WireError::Limit`].
    pub fn from_bytes(data: &[u8]) -> Result<Self, WireError> {
        if data.len() > MAX_EXTRA_BYTES {
            return Err(refuse_limit(
                ferroan_diag::EXTRA_BYTES,
                MAX_EXTRA_BYTES,
                data.len(),
            ));
        }
        let mut params = Self::default();
        let Some(&count) = data.first() else {
            return Ok(params);
        };
        // The C# cursor is an `int`. It starts after the count byte.
        let mut cursor: i32 = 1;
        for _ in 0..count {
            let at = usize::try_from(cursor).map_err(|_| WireError::Short {
                need: 2,
                got: data.len(),
            })?;
            let kind_bytes = span(data, at, 2)?;
            let kind = u16::from_le_bytes([kind_bytes[0], kind_bytes[1]]);
            let length_at = at + 2;
            let length = match data.get(length_at..length_at + 4) {
                Some(word) => u32::from_le_bytes([word[0], word[1], word[2], word[3]]),
                None => 0,
            };
            let payload_at = length_at + 4;
            match kind {
                TYPE_FLEXIBLE => params.flexible = Some(FlexibleData::read(data, payload_at)?),
                TYPE_LIGHT => params.light = Some(LightData::read(data, payload_at)?),
                TYPE_LIGHT_IMAGE => {
                    params.light_image = Some(LightImage::read(data, payload_at)?);
                }
                TYPE_SCULPT | TYPE_MESH => {
                    params.sculpt = Some(SculptData::read(data, payload_at)?)
                }
                _ => {}
            }
            // `i += 6` then `i += (int)paramLength`, unchecked. `payload_at` is
            // under 64 KiB plus 6, so it fits in an `int`.
            cursor = (payload_at as i32).wrapping_add(length as i32);
        }
        Ok(params)
    }
}

#[cfg(test)]
#[path = "extra_tests.rs"]
mod tests;

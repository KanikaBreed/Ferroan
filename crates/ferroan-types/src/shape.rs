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

// Ferroan port of the prim shape fields. It follows these C# sources:
//   OpenMetaverse/Primitives/Primitive.cs: the CUT/SCALE/SHEAR/TAPER/REV/HOLLOW
//     quanta, PackBeginCut, PackEndCut, PackPathScale, PackPathShear,
//     PackPathTwist, PackPathTaper, PackPathRevolutions, PackProfileHollow, the
//     matching Unpack* methods, and the ConstructionData ProfileCurve and
//     ProfileHole accessors
//   OpenMetaverse.Types/UtilsConversions.cs: SwapNibbles
//   OpenMetaverse.Types/EnumsPrimitive.cs: PathCurve, ProfileCurve, HoleType
//   data/message_template.msg: the ObjectAdd ObjectData field order
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// It was rewritten for the MIT relicense (Q407) from those C# sources and the
// C# oracle fixtures under fixtures/oracle. It contains no Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prim shape fields from an `ObjectAdd` or `ObjectShape` object block.
//!
//! Each `Pack*` method in C# is `MathF.Round` of a scaled float, followed by
//! a cast to a small integer. `MathF.Round` sends a midpoint to the even
//! integer. On .NET 9 and later the cast first converts to `int` with
//! saturation (NaN becomes 0) and then keeps the low bits, so `(byte)260f`
//! is 4. [`dotnet_int`] is that first step; the `as` narrowing that follows
//! in each function is the second.
//!
//! Unpacking a packed field does not always give back the float that was
//! packed. The fixtures keep both directions apart: the source floats must
//! encode to the file, and the unpacked floats must pack to `again_hex`.

use crate::wire::{WireError, need, put_u16, read_u16};

/// Bytes of the shape fields in `ObjectAdd`'s `ObjectData` block, from
/// `PathCurve` through `ProfileHollow`.
pub const SHAPE_LEN: usize = 23;

/// `PathCurve.Line`. A new box uses this.
pub const PATH_LINE: u8 = 0x10;
/// `PathCurve.Circle`.
pub const PATH_CIRCLE: u8 = 0x20;
/// `ProfileCurve.Square`.
pub const PROFILE_SQUARE: u8 = 0x01;
/// `HoleType.Triangle`.
pub const HOLE_TRIANGLE: u8 = 0x30;

const PROFILE_MASK: u8 = 0x0f;
const HOLE_MASK: u8 = 0xf0;

// The quanta are single-precision constants in C#, and so are their inverses.
const CUT_QUANTA: f32 = 0.00002;
const CUT_QUANTA_INV: f32 = 1.0 / CUT_QUANTA;
const SCALE_QUANTA: f32 = 0.01;
const SCALE_QUANTA_INV: f32 = 1.0 / SCALE_QUANTA;
const SHEAR_QUANTA: f32 = 0.01;
const SHEAR_QUANTA_INV: f32 = 1.0 / SHEAR_QUANTA;
const TAPER_QUANTA: f32 = 0.01;
const TAPER_QUANTA_INV: f32 = 1.0 / TAPER_QUANTA;
const REV_QUANTA: f32 = 0.015;
const REV_QUANTA_INV: f32 = 1.0 / REV_QUANTA;
const HOLLOW_QUANTA: f32 = 0.00002;
const HOLLOW_QUANTA_INV: f32 = 1.0 / HOLLOW_QUANTA;

/// The first step of a C# `(byte)`, `(sbyte)`, `(short)` or `(ushort)` cast
/// of a float on .NET 9 and later: convert to `int`, saturating, with NaN as
/// 0. Rust's `as` gives the same result. The caller narrows the `int`.
pub(crate) fn dotnet_int(value: f32) -> i32 {
    value as i32
}

/// `MathF.Round(value)`: nearest integer, a midpoint to the even one.
fn round_even(value: f32) -> i32 {
    dotnet_int(value.round_ties_even())
}

/// Float shape parameters. `to_bytes` quantizes them. `from_bytes` stores the
/// unpacked floats, which are not always the floats that were packed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeParams {
    pub path_curve: u8,
    pub profile_curve: u8,
    pub path_begin: f32,
    pub path_end: f32,
    pub path_scale_x: f32,
    pub path_scale_y: f32,
    pub path_shear_x: f32,
    pub path_shear_y: f32,
    pub path_twist: f32,
    pub path_twist_begin: f32,
    pub path_radius_offset: f32,
    pub path_taper_x: f32,
    pub path_taper_y: f32,
    pub path_revolutions: f32,
    pub path_skew: f32,
    pub profile_begin: f32,
    pub profile_end: f32,
    pub profile_hollow: f32,
}

impl ShapeParams {
    /// `Primitive.Pack*` of these floats, in `ObjectAdd` field order.
    pub fn to_bytes(self) -> [u8; SHAPE_LEN] {
        let mut out = [0u8; SHAPE_LEN];
        out[0] = self.path_curve;
        out[1] = self.profile_curve;
        put_u16(&mut out[2..4], pack_begin_cut(self.path_begin));
        put_u16(&mut out[4..6], pack_end_cut(self.path_end));
        out[6] = pack_path_scale(self.path_scale_x);
        out[7] = pack_path_scale(self.path_scale_y);
        out[8] = pack_path_shear(self.path_shear_x) as u8;
        out[9] = pack_path_shear(self.path_shear_y) as u8;
        out[10] = pack_path_twist(self.path_twist) as u8;
        out[11] = pack_path_twist(self.path_twist_begin) as u8;
        out[12] = pack_path_twist(self.path_radius_offset) as u8;
        out[13] = pack_path_taper(self.path_taper_x) as u8;
        out[14] = pack_path_taper(self.path_taper_y) as u8;
        out[15] = pack_path_revolutions(self.path_revolutions);
        out[16] = pack_path_twist(self.path_skew) as u8;
        put_u16(&mut out[17..19], pack_begin_cut(self.profile_begin));
        put_u16(&mut out[19..21], pack_end_cut(self.profile_end));
        put_u16(&mut out[21..23], pack_profile_hollow(self.profile_hollow));
        out
    }

    /// `Primitive.Unpack*` of a 23-byte shape block. Bytes after the block
    /// are not read; a shorter slice is [`WireError::Short`].
    pub fn from_bytes(data: &[u8]) -> Result<Self, WireError> {
        need(data, SHAPE_LEN)?;
        let word = |at: usize| read_u16(&data[at..at + 2]);
        let signed = |at: usize| data[at] as i8;
        Ok(Self {
            path_curve: data[0],
            profile_curve: data[1],
            path_begin: unpack_begin_cut(word(2)),
            path_end: unpack_end_cut(word(4)),
            path_scale_x: unpack_path_scale(data[6]),
            path_scale_y: unpack_path_scale(data[7]),
            path_shear_x: unpack_path_shear(signed(8)),
            path_shear_y: unpack_path_shear(signed(9)),
            path_twist: unpack_path_twist(signed(10)),
            path_twist_begin: unpack_path_twist(signed(11)),
            path_radius_offset: unpack_path_twist(signed(12)),
            path_taper_x: unpack_path_taper(signed(13)),
            path_taper_y: unpack_path_taper(signed(14)),
            path_revolutions: unpack_path_revolutions(data[15]),
            path_skew: unpack_path_twist(signed(16)),
            profile_begin: unpack_begin_cut(word(17)),
            profile_end: unpack_end_cut(word(19)),
            profile_hollow: unpack_profile_hollow(word(21)),
        })
    }
}

/// Low nibble of `ConstructionData.profileCurve`.
pub fn profile_curve(profile: u8) -> u8 {
    profile & PROFILE_MASK
}

/// High nibble of `ConstructionData.profileCurve` (`HoleType` already shifted).
pub fn profile_hole(profile: u8) -> u8 {
    profile & HOLE_MASK
}

/// `ConstructionData.ProfileCurve` setter. The hole nibble is kept and the
/// value is ORed in unmasked, as C# does.
pub fn set_profile_curve(profile: u8, curve: u8) -> u8 {
    (profile & HOLE_MASK) | curve
}

/// `ConstructionData.ProfileHole` setter. The curve nibble is kept and the
/// value is ORed in unmasked, as C# does.
pub fn set_profile_hole(profile: u8, hole: u8) -> u8 {
    (profile & PROFILE_MASK) | hole
}

/// `Utils.SwapNibbles`. `AttachmentPoint` is stored in `State` this way.
pub fn swap_nibbles(value: u8) -> u8 {
    value.rotate_left(4)
}

/// `Primitive.PackBeginCut`.
pub fn pack_begin_cut(begin_cut: f32) -> u16 {
    round_even(begin_cut * CUT_QUANTA_INV) as u16
}

/// `Primitive.PackEndCut`: `50000` minus the rounded cut, both as `ushort`.
pub fn pack_end_cut(end_cut: f32) -> u16 {
    let cut = round_even(end_cut * CUT_QUANTA_INV) as u16;
    (50000 - i32::from(cut)) as u16
}

/// `Primitive.PackPathScale`: `200` minus the rounded scale, both as `byte`.
pub fn pack_path_scale(path_scale: f32) -> u8 {
    let scale = round_even(path_scale * SCALE_QUANTA_INV) as u8;
    (200 - i32::from(scale)) as u8
}

/// `Primitive.PackPathShear`.
pub fn pack_path_shear(path_shear: f32) -> i8 {
    round_even(path_shear * SHEAR_QUANTA_INV) as i8
}

/// `Primitive.PackPathTwist`, which uses the scale quantum. C# also packs
/// twist-begin, radius offset and skew with it.
pub fn pack_path_twist(path_twist: f32) -> i8 {
    round_even(path_twist * SCALE_QUANTA_INV) as i8
}

/// `Primitive.PackPathTaper`.
pub fn pack_path_taper(path_taper: f32) -> i8 {
    round_even(path_taper * TAPER_QUANTA_INV) as i8
}

/// `Primitive.PackPathRevolutions`: one revolution is 0.
pub fn pack_path_revolutions(path_revolutions: f32) -> u8 {
    round_even((path_revolutions - 1.0) * REV_QUANTA_INV) as u8
}

/// `Primitive.PackProfileHollow`.
pub fn pack_profile_hollow(profile_hollow: f32) -> u16 {
    round_even(profile_hollow * HOLLOW_QUANTA_INV) as u16
}

/// `Primitive.UnpackBeginCut`.
pub fn unpack_begin_cut(begin_cut: u16) -> f32 {
    f32::from(begin_cut) * CUT_QUANTA
}

/// `Primitive.UnpackEndCut`. A word above 50000 gives a negative cut.
pub fn unpack_end_cut(end_cut: u16) -> f32 {
    (50000 - i32::from(end_cut)) as f32 * CUT_QUANTA
}

/// `Primitive.UnpackPathScale`. A byte above 200 gives a negative scale.
pub fn unpack_path_scale(path_scale: u8) -> f32 {
    f32::from(200 - i16::from(path_scale)) * SCALE_QUANTA
}

/// `Primitive.UnpackPathShear`.
pub fn unpack_path_shear(path_shear: i8) -> f32 {
    f32::from(path_shear) * SHEAR_QUANTA
}

/// `Primitive.UnpackPathTwist`, with the scale quantum.
pub fn unpack_path_twist(path_twist: i8) -> f32 {
    f32::from(path_twist) * SCALE_QUANTA
}

/// `Primitive.UnpackPathTaper`.
pub fn unpack_path_taper(path_taper: i8) -> f32 {
    f32::from(path_taper) * TAPER_QUANTA
}

/// `Primitive.UnpackPathRevolutions`: a multiply, then `+ 1`, rounded after
/// each step (no fused multiply-add).
pub fn unpack_path_revolutions(path_revolutions: u8) -> f32 {
    f32::from(path_revolutions) * REV_QUANTA + 1.0
}

/// `Primitive.UnpackProfileHollow`.
pub fn unpack_profile_hollow(profile_hollow: u16) -> f32 {
    f32::from(profile_hollow) * HOLLOW_QUANTA
}

#[cfg(test)]
#[path = "shape_tests.rs"]
mod tests;

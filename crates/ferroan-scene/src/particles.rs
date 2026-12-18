// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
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
//   * Redistributions in binary form must reproduce the above copyright
//     notice, this list of conditions and the following disclaimer in the
//     documentation and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   OpenMetaverse/Primitives/ParticleSystem.cs (the ParticleSystem struct and
//     its enums, GetBytes, PackSystemBytes, PackLegacyData, IsLegacyCompatible,
//     HasGlow, HasBlendFunc, the block sizes)
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 9919-10122 (llParticleSystem,
//     llLinkParticleSystem, the PSYS_* helper constants, LimitFloat,
//     LimitScaleForByteEncoding, GetNewParticleSystemWithSLDefaultValues,
//     PrimParticleSystem, ParseFloat, ParseVector)
//   libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Following, not copied (docs/NOTICE.md names them):
//   Source/InWorldz.Phlox/Types/LSLList.cs 414-435 (GetLSLIntegerItem),
//     Apache-2.0, from HalcyonGrid/phlox
//   Source/InWorldz.Phlox/Util/LslConvert.cs 20-28 (FloatToInteger), MPL-2.0
//   Source/InWorldz.Phlox/Util/Encoding.cs 45-90 (CastToInt), Apache-2.0
//   Source/Phlox.ScriptEngine/SlConst.cs 310-336 (the PSYS_* values)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (AddNewParticleSystem, RemoveParticleSystem, the ParticleSystem getter)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The particle-system blob Q506's `llParticleSystem` and
//! `llLinkParticleSystem` store on a part: the pin's rule engine over the
//! script's list, and the libopenmetaverse serialization of the system it
//! builds. `particle_system_bytes` is the whole of the non-empty branch of
//! `PrimParticleSystem` (LSLSystemAPI.cs 9961-10094); the empty-list branch
//! (`RemoveParticleSystem`) and the part-state writes belong to the scene.
//!
//! The conversions the rules reach for are ports of the pin's own, each
//! cited at its function: `ParseFloat` and `ParseVector` reuse the
//! NumberStyles.Float and UUID.TryParse ports Q362 checked against the
//! pin's recordings (`ferroan_scripting::try_parse_float_component` and
//! `uuid_try_parse`); `GetLSLIntegerItem`, `FloatToInteger`, `CastToInt` and
//! `KeyOrName` are re-implemented here at their cited lines. The two
//! divergences the re-implementation carries — `KeyOrName`'s inventory-name
//! branch, which has no task inventory to search in Ferroan's scene, and
//! `CastToInt`'s uncaught `FormatException` on a leading-space hex string —
//! are in docs/found/Q506.md.
//!
//! The byte layout, for the offsets the tests below quote: the system block
//! is 68 bytes (CRC and PartFlags as little-endian u32s, Pattern as a byte,
//! eight unsigned 8+8 fixed values of two bytes each, the four angle and
//! rate fields around them, BurstPartCount, six signed 8+7 fixed values of
//! two bytes each, then the two UUIDs in the `BitPack::pack_uuid` order);
//! the legacy data block is 18 bytes (PartDataFlags, PartMaxAge, the two
//! colors, the four scales). A legacy-compatible system packs 86 bytes; a
//! glow or blend deviation adds the two size ints and its two bytes, to 96
//! or 98.

use crate::bits::BitPack;
use ferroan_scripting::{ListValue, try_parse_float_component, uuid_try_parse};
use uuid::Uuid;

/// The rule ids (SlConst.cs 310-336). The ids run 0 through 27 with 14
/// unused; the pin's switch matches nothing else, and a rule id that is not
/// an integer (`rule_id`'s -1) matches nothing either.
const PSYS_PART_FLAGS: i32 = 0;
const PSYS_PART_START_COLOR: i32 = 1;
const PSYS_PART_START_ALPHA: i32 = 2;
const PSYS_PART_END_COLOR: i32 = 3;
const PSYS_PART_END_ALPHA: i32 = 4;
const PSYS_PART_START_SCALE: i32 = 5;
const PSYS_PART_END_SCALE: i32 = 6;
const PSYS_PART_MAX_AGE: i32 = 7;
const PSYS_SRC_ACCEL: i32 = 8;
const PSYS_SRC_PATTERN: i32 = 9;
const PSYS_SRC_INNERANGLE: i32 = 10;
const PSYS_SRC_OUTERANGLE: i32 = 11;
const PSYS_SRC_TEXTURE: i32 = 12;
const PSYS_SRC_BURST_RATE: i32 = 13;
const PSYS_SRC_BURST_PART_COUNT: i32 = 15;
const PSYS_SRC_BURST_RADIUS: i32 = 16;
const PSYS_SRC_BURST_SPEED_MIN: i32 = 17;
const PSYS_SRC_BURST_SPEED_MAX: i32 = 18;
const PSYS_SRC_MAX_AGE: i32 = 19;
const PSYS_SRC_TARGET_KEY: i32 = 20;
const PSYS_SRC_OMEGA: i32 = 21;
const PSYS_SRC_ANGLE_BEGIN: i32 = 22;
const PSYS_SRC_ANGLE_END: i32 = 23;
const PSYS_PART_BLEND_FUNC_SOURCE: i32 = 24;
const PSYS_PART_BLEND_FUNC_DEST: i32 = 25;
const PSYS_PART_START_GLOW: i32 = 26;
const PSYS_PART_END_GLOW: i32 = 27;

/// The blend-function defaults the SL-default system carries: the pin casts
/// `BlendFunc.SourceAlpha` and `BlendFunc.OneMinusSourceAlpha`
/// (ParticleSystem.cs 235-236), and the enum numbers those members 7 and 9
/// (114-126 — `OneMinusDestAlpha` 8 sits between them, so the pair is not
/// adjacent); `LSL_Constants.cs` 155-156 (`PSYS_PART_BF_SOURCE_ALPHA` 7,
/// `PSYS_PART_BF_ONE_MINUS_SOURCE_ALPHA` 9) and builtins.txt 1261-1266
/// agree. These are the values a system must deviate from for the blend
/// bytes to ride the blob.
const BLEND_FUNC_SOURCE_ALPHA: u8 = 7;
const BLEND_FUNC_DEST_ONE_MINUS_SOURCE_ALPHA: u8 = 9;

/// The data flags the packer adds when the glow or the blend functions
/// deviate (ParticleSystem.cs's `ParticleDataFlags`).
const DATA_GLOW: u32 = 0x0001_0000;
const DATA_BLEND: u32 = 0x0002_0000;

/// `PartFlags` bit 1: the "correct" angle parameters (ParticleSystem.cs's
/// `ParticleFlags::UseNewAngle`). `SRC_INNERANGLE`/`SRC_OUTERANGLE` clear
/// it, `SRC_ANGLE_BEGIN`/`SRC_ANGLE_END` set it — the same two fields under
/// opposite flag treatment, per the pin's switch.
const PART_FLAG_USE_NEW_ANGLE: u32 = 0x0000_0002;

/// The helper constants (LSLSystemAPI.cs 9926-9928 and the limits inside
/// the switch): the byte-encoding scale ceiling `7.96875 = 0x7F/16`, the
/// burst-rate floor, the 30-second part-max-age cap, the 100 m/s signed
/// acceleration cap, the 50 m burst radius.
const MAX_SRC_SCALE: f32 = 7.96875;
const MIN_SRC_BURST_RATE: f32 = 0.05;
const PART_MAX_AGE_LIMIT: f32 = 30.0;
const ACCEL_LIMIT: f32 = 100.0;
const BURST_RADIUS_LIMIT: f32 = 50.0;

/// The block sizes (ParticleSystem.cs).
const SYS_DATA_SIZE: u32 = 68;
const PART_DATA_SIZE: u32 = 18;
#[cfg(test)]
const LEGACY_DATA_BLOCK_SIZE: usize = 86;
#[cfg(test)]
const MAX_DATA_BLOCK_SIZE: usize = 98;

/// One particle system, as the pin's `Primitive.ParticleSystem` carries it:
/// the fields `GetNewParticleSystemWithSLDefaultValues` starts from SL's
/// defaults, the rules over the script's list, and `get_bytes`'s layout.
#[derive(Clone, Debug)]
struct ParticleSystem {
    crc: u32,
    part_flags: u32,
    pattern: u8,
    max_age: f32,
    start_age: f32,
    inner_angle: f32,
    outer_angle: f32,
    burst_rate: f32,
    burst_radius: f32,
    burst_speed_min: f32,
    burst_speed_max: f32,
    burst_part_count: u8,
    angular_velocity: [f32; 3],
    part_acceleration: [f32; 3],
    texture: Uuid,
    target: Uuid,
    part_data_flags: u32,
    part_max_age: f32,
    part_start_color: [f32; 4],
    part_end_color: [f32; 4],
    part_start_scale_x: f32,
    part_start_scale_y: f32,
    part_end_scale_x: f32,
    part_end_scale_y: f32,
    part_start_glow: f32,
    part_end_glow: f32,
    blend_func_source: u8,
    blend_func_dest: u8,
}

impl ParticleSystem {
    /// `GetNewParticleSystemWithSLDefaultValues` (LSLSystemAPI.cs
    /// 9940-9959): the SL defaults over the zeroed struct. Everything not
    /// set here stays at the struct default — notably `MaxAge`, the emitter
    /// age `AddNewParticleSystem` would expire on, which the LSL path always
    /// packs with `expire: false` and never reads.
    fn sl_default_values() -> Self {
        Self {
            crc: 0,
            part_flags: 0,
            pattern: 0,
            max_age: 0.0,
            start_age: 0.0,
            inner_angle: 0.0,
            outer_angle: 0.0,
            burst_rate: 0.1,
            burst_radius: 0.0,
            burst_speed_min: 1.0,
            burst_speed_max: 1.0,
            burst_part_count: 1,
            angular_velocity: [0.0; 3],
            part_acceleration: [0.0; 3],
            texture: Uuid::nil(),
            target: Uuid::nil(),
            part_data_flags: 0,
            part_max_age: 10.0,
            part_start_color: [1.0; 4],
            part_end_color: [1.0; 4],
            part_start_scale_x: 1.0,
            part_start_scale_y: 1.0,
            part_end_scale_x: 1.0,
            part_end_scale_y: 1.0,
            part_start_glow: 0.0,
            part_end_glow: 0.0,
            blend_func_source: BLEND_FUNC_SOURCE_ALPHA,
            blend_func_dest: BLEND_FUNC_DEST_ONE_MINUS_SOURCE_ALPHA,
        }
    }

    /// One switch case of `PrimParticleSystem` (LSLSystemAPI.cs 9979-10087).
    /// `rule` is the pair's coerced id; an id the switch names nothing for
    /// does nothing. `host_uuid` is the part the rules apply to, the
    /// `SRC_TARGET_KEY` fallback.
    fn apply_rule(&mut self, rule: i32, value: &ListValue, host_uuid: Uuid) {
        match rule {
            PSYS_PART_FLAGS => {
                self.part_data_flags = get_lsl_integer_item(value) as u32;
            }
            PSYS_PART_START_COLOR => {
                let vector = parse_vector(value);
                self.part_start_color[..3].copy_from_slice(&vector);
            }
            PSYS_PART_START_ALPHA => {
                self.part_start_color[3] = parse_float(value);
            }
            PSYS_PART_END_COLOR => {
                let vector = parse_vector(value);
                self.part_end_color[..3].copy_from_slice(&vector);
            }
            PSYS_PART_END_ALPHA => {
                self.part_end_color[3] = parse_float(value);
            }
            PSYS_PART_START_SCALE => {
                let vector = parse_vector(value);
                self.part_start_scale_x = limit_scale_for_byte_encoding(vector[0]);
                self.part_start_scale_y = limit_scale_for_byte_encoding(vector[1]);
            }
            PSYS_PART_END_SCALE => {
                let vector = parse_vector(value);
                self.part_end_scale_x = limit_scale_for_byte_encoding(vector[0]);
                self.part_end_scale_y = limit_scale_for_byte_encoding(vector[1]);
            }
            PSYS_PART_MAX_AGE => {
                self.part_max_age = limit_float(parse_float(value), PART_MAX_AGE_LIMIT, false);
            }
            PSYS_SRC_ACCEL => {
                let vector = parse_vector(value);
                for (slot, component) in self.part_acceleration.iter_mut().enumerate() {
                    *component = limit_float(vector[slot], ACCEL_LIMIT, true);
                }
            }
            PSYS_SRC_PATTERN => {
                // The enum cast is the int's low byte, as C#'s unchecked
                // (byte) is.
                self.pattern = get_lsl_integer_item(value) as u8;
            }
            PSYS_SRC_INNERANGLE => {
                self.inner_angle = parse_float(value);
                self.part_flags &= !PART_FLAG_USE_NEW_ANGLE;
            }
            PSYS_SRC_OUTERANGLE => {
                self.outer_angle = parse_float(value);
                self.part_flags &= !PART_FLAG_USE_NEW_ANGLE;
            }
            PSYS_SRC_TEXTURE => {
                self.texture = key_or_name(&to_csharp_string(value));
            }
            PSYS_SRC_BURST_RATE => {
                let rate = parse_float(value);
                // The floor is an `if`, not a clamp: a NaN passes through.
                self.burst_rate = if rate < MIN_SRC_BURST_RATE {
                    MIN_SRC_BURST_RATE
                } else {
                    rate
                };
            }
            PSYS_SRC_BURST_PART_COUNT => {
                self.burst_part_count = get_lsl_integer_item(value) as u8;
            }
            PSYS_SRC_BURST_RADIUS => {
                self.burst_radius = limit_float(parse_float(value), BURST_RADIUS_LIMIT, false);
            }
            PSYS_SRC_BURST_SPEED_MIN => {
                self.burst_speed_min = parse_float(value);
            }
            PSYS_SRC_BURST_SPEED_MAX => {
                self.burst_speed_max = parse_float(value);
            }
            PSYS_SRC_MAX_AGE => {
                // Unbounded, unlike PART_MAX_AGE: the field the pin's expiry
                // would read, and the one the 16-bit fixed pack wraps at.
                self.max_age = parse_float(value);
            }
            PSYS_SRC_TARGET_KEY => {
                self.target = target_uuid(&to_csharp_string(value)).unwrap_or(host_uuid);
            }
            PSYS_SRC_OMEGA => {
                self.angular_velocity = parse_vector(value);
            }
            PSYS_SRC_ANGLE_BEGIN => {
                self.inner_angle = parse_float(value);
                self.part_flags |= PART_FLAG_USE_NEW_ANGLE;
            }
            PSYS_SRC_ANGLE_END => {
                self.outer_angle = parse_float(value);
                self.part_flags |= PART_FLAG_USE_NEW_ANGLE;
            }
            PSYS_PART_BLEND_FUNC_SOURCE => {
                self.blend_func_source = get_lsl_integer_item(value) as u8;
            }
            PSYS_PART_BLEND_FUNC_DEST => {
                self.blend_func_dest = get_lsl_integer_item(value) as u8;
            }
            PSYS_PART_START_GLOW => {
                self.part_start_glow = parse_float(value);
            }
            PSYS_PART_END_GLOW => {
                self.part_end_glow = parse_float(value);
            }
            _ => {}
        }
    }

    /// `IsLegacyCompatible` (ParticleSystem.cs): no glow and no blend
    /// deviation packs the legacy 86-byte layout.
    fn is_legacy_compatible(&self) -> bool {
        !self.has_glow() && !self.has_blend_func()
    }

    /// `HasGlow`: a glow strictly past zero, either end.
    fn has_glow(&self) -> bool {
        self.part_start_glow > 0.0 || self.part_end_glow > 0.0
    }

    /// `HasBlendFunc`: a blend function off the two SL defaults.
    fn has_blend_func(&self) -> bool {
        self.blend_func_source != BLEND_FUNC_SOURCE_ALPHA
            || self.blend_func_dest != BLEND_FUNC_DEST_ONE_MINUS_SOURCE_ALPHA
    }

    /// `GetBytes` (ParticleSystem.cs 334-380). The pin ORs the glow and
    /// blend data flags into the `PartDataFlags` field itself before packing
    /// them; the field write is invisible in the stored blob — `AddNew
    /// ParticleSystem` runs once per call and stores the bytes — so this
    /// port carries the flags in a local and leaves the field alone. The
    /// pin pre-allocates the size it computes; the packer grows to the same
    /// length, and the size assertions in the tests below hold it to it.
    fn get_bytes(&self) -> Vec<u8> {
        let has_glow = self.has_glow();
        let has_blend = self.has_blend_func();
        let mut pack = BitPack::new();
        if self.is_legacy_compatible() {
            self.pack_system(&mut pack);
            self.pack_legacy_data(&mut pack, self.part_data_flags);
        } else {
            let mut part_data_flags = self.part_data_flags;
            if has_glow {
                part_data_flags |= DATA_GLOW;
            }
            if has_blend {
                part_data_flags |= DATA_BLEND;
            }
            pack.pack_bits_from_uint(SYS_DATA_SIZE);
            self.pack_system(&mut pack);
            let mut part_size = PART_DATA_SIZE;
            if has_glow {
                part_size += 2;
            }
            if has_blend {
                part_size += 2;
            }
            pack.pack_bits_from_uint(part_size);
            self.pack_legacy_data(&mut pack, part_data_flags);
            if has_glow {
                // The pin's raw glow bytes: an unchecked C# `(byte)` cast of
                // the float product (ParticleSystem.cs 364-365), which the
                // .NET 10 probe — 33 values across the truncation, the wraps
                // past 255, the negative wraps, NaN, both infinities and the
                // products past int32's range — answers as the saturating
                // float-to-i32 cast (NaN to zero, the infinities to the
                // bounds, past-range clamped) and then the low byte. Rust's
                // `as i32` is that saturating cast and `as u8` the low byte,
                // so the pair reproduces the pin's answer exactly; a bare
                // `as u8` saturates instead of wrapping and diverged on 15
                // of the probe's 33 values, and an `as i64` detour diverged
                // on 2 more, at the products past int32's range.
                pack.pack_byte(((self.part_start_glow * 255.0) as i32) as u8);
                pack.pack_byte(((self.part_end_glow * 255.0) as i32) as u8);
            }
            if has_blend {
                pack.pack_byte(self.blend_func_source);
                pack.pack_byte(self.blend_func_dest);
            }
        }
        pack.bytes().to_vec()
    }

    /// `PackSystemBytes` (ParticleSystem.cs 382-407): 68 bytes.
    fn pack_system(&self, pack: &mut BitPack) {
        pack.pack_bits_from_uint(self.crc);
        pack.pack_bits_from_uint(self.part_flags);
        pack.pack_byte(self.pattern);
        pack.pack_fixed(self.max_age, false, 8, 8);
        pack.pack_fixed(self.start_age, false, 8, 8);
        pack.pack_fixed(self.inner_angle, false, 3, 5);
        pack.pack_fixed(self.outer_angle, false, 3, 5);
        pack.pack_fixed(self.burst_rate, false, 8, 8);
        pack.pack_fixed(self.burst_radius, false, 8, 8);
        pack.pack_fixed(self.burst_speed_min, false, 8, 8);
        pack.pack_fixed(self.burst_speed_max, false, 8, 8);
        pack.pack_byte(self.burst_part_count);
        for component in self.angular_velocity {
            pack.pack_fixed(component, true, 8, 7);
        }
        for component in self.part_acceleration {
            pack.pack_fixed(component, true, 8, 7);
        }
        pack.pack_uuid(self.texture.as_bytes());
        pack.pack_uuid(self.target.as_bytes());
    }

    /// `PackLegacyData` (ParticleSystem.cs 409-420): 18 bytes.
    /// `part_data_flags` is the field, or the field with the glow and blend
    /// bits the packer added (the pin's mutation, carried as a value).
    fn pack_legacy_data(&self, pack: &mut BitPack, part_data_flags: u32) {
        pack.pack_bits_from_uint(part_data_flags);
        pack.pack_fixed(self.part_max_age, false, 8, 8);
        let start = self.part_start_color;
        pack.pack_color(start[0], start[1], start[2], start[3]);
        let end = self.part_end_color;
        pack.pack_color(end[0], end[1], end[2], end[3]);
        pack.pack_fixed(self.part_start_scale_x, false, 3, 5);
        pack.pack_fixed(self.part_start_scale_y, false, 3, 5);
        pack.pack_fixed(self.part_end_scale_x, false, 3, 5);
        pack.pack_fixed(self.part_end_scale_y, false, 3, 5);
    }
}

/// The non-empty branch of `PrimParticleSystem` (LSLSystemAPI.cs
/// 9968-10092): the SL-default system, the rules applied in pairs, the CRC
/// set to 1, the bytes `AddNewParticleSystem(prules, false)` would store.
/// The loop is `for (i = 0; i + 1 < rules.Length; i += 2)` — a trailing odd
/// element is silently ignored. The empty-list branch (`RemoveParticleSystem`
/// and the group-changed mark) is the caller's.
pub(crate) fn particle_system_bytes(rules: &[ListValue], host_uuid: Uuid) -> Vec<u8> {
    let mut system = ParticleSystem::sl_default_values();
    let mut index = 0;
    while index + 1 < rules.len() {
        let rule = rule_id(&rules[index]);
        system.apply_rule(rule, &rules[index + 1], host_uuid);
        index += 2;
    }
    system.crc = 1;
    system.get_bytes()
}

/// The rule-id coercion (LSLSystemAPI.cs 9976-9977): an int element is
/// itself; anything else goes through `int.TryParse(ToString())`, whose
/// failure is -1, an id the switch names nothing for. A float answers its
/// [`float_to_csharp`] rendering — `2.0f` renders "2" and parses — so an
/// integer-valued float is a rule id and `2.5` is not; the rendering's
/// scientific form (a position past the switch) answers -1 as the pin's
/// `int.TryParse` does. The pin would throw a null reference on a null
/// element's `ToString()`; LSL lists carry no nulls, and this port answers
/// -1 for the null, list, vector and rotation renderings, none of which
/// parse as an integer.
fn rule_id(value: &ListValue) -> i32 {
    match value {
        ListValue::Int(int) => *int,
        ListValue::Float(float) => csharp_int_parse(&float_to_csharp(*float)).unwrap_or(-1),
        ListValue::Text(bytes) | ListValue::Key(bytes) => {
            csharp_int_parse(&String::from_utf8_lossy(bytes)).unwrap_or(-1)
        }
        _ => -1,
    }
}

/// `int.TryParse(text, out _)`'s default style: NumberStyles.Integer —
/// leading and trailing white, an optional sign, digits — with the range
/// check that answers `None` on overflow rather than throwing. The digits
/// are ASCII: .NET's parse also reads Unicode decimal digits, and the port
/// does not — docs/found/Q506.md records the divergence, which no LSL
/// integer literal or float rendering can reach.
fn csharp_int_parse(text: &str) -> Option<i32> {
    let trimmed = text.trim();
    let (negative, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    if digits.is_empty() {
        return None;
    }
    let mut value: i64 = 0;
    for character in digits.chars() {
        if !character.is_ascii_digit() {
            return None;
        }
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(character as u8 - b'0'));
        if value > 4_294_967_296 {
            // Past any i32 magnitude; further digits only grow it.
            return None;
        }
    }
    let value = if negative { -value } else { value };
    i32::try_from(value).ok()
}

/// `ParseFloat` (LSLSystemAPI.cs 10096-10104): a float element is itself,
/// an int widens, and any other element answers its rendering to a
/// NumberStyles.Float parse — the component parse Q362 ported — failing to
/// zero. The vector, rotation, list and null renderings never parse.
fn parse_float(value: &ListValue) -> f32 {
    match value {
        ListValue::Int(int) => *int as f32,
        ListValue::Float(float) => *float,
        ListValue::Text(bytes) | ListValue::Key(bytes) => {
            try_parse_float_component(&String::from_utf8_lossy(bytes)).unwrap_or(0.0)
        }
        _ => 0.0,
    }
}

/// `ParseVector` (LSLSystemAPI.cs 10106-10122): a vector element is itself;
/// a text or key element trims the angle brackets and spaces, splits on
/// commas and parses the first three parts, failing to zero. Every other
/// element's rendering fails the three-part parse, and answers zero.
fn parse_vector(value: &ListValue) -> [f32; 3] {
    match value {
        ListValue::Vector(vector) => *vector,
        ListValue::Text(bytes) | ListValue::Key(bytes) => {
            parse_vector_text(&String::from_utf8_lossy(bytes))
        }
        _ => [0.0; 3],
    }
}

fn parse_vector_text(text: &str) -> [f32; 3] {
    // `s.Trim('<', '>', ' ')`, then the split; the part parse trims as the
    // pin's `parts[i].Trim()` does.
    let trimmed = text.trim_matches(|c| c == '<' || c == '>' || c == ' ');
    let parts: Vec<&str> = trimmed.split(',').collect();
    if parts.len() < 3 {
        return [0.0; 3];
    }
    let mut parsed = [0.0f32; 3];
    for (slot, part) in parsed.iter_mut().zip(parts.iter()) {
        match try_parse_float_component(part) {
            Some(value) => *slot = value,
            None => return [0.0; 3],
        }
    }
    parsed
}

/// `LimitFloat` (LSLSystemAPI.cs 9930-9936): the upper bound first, then the
/// signed or unsigned lower bound. A NaN compares past all three tests and
/// passes through, as in the pin.
fn limit_float(value: f32, limit: f32, allow_negative: bool) -> f32 {
    let mut value = value;
    if value > limit {
        value = limit;
    }
    if allow_negative {
        if value < -limit {
            value = -limit;
        }
    } else if value < 0.0 {
        value = 0.0;
    }
    value
}

/// `LimitScaleForByteEncoding` (LSLSystemAPI.cs 9938).
fn limit_scale_for_byte_encoding(value: f32) -> f32 {
    limit_float(value, MAX_SRC_SCALE, false)
}

/// `GetLSLIntegerItem` (LSLList.cs 414-435): an int element is itself, a
/// float goes through [`float_to_integer`], a text or key element through
/// [`cast_to_int`], and every other element answers 0. (The pin's index
/// guard has no counterpart here: the loop reads paired slots only.)
fn get_lsl_integer_item(value: &ListValue) -> i32 {
    match value {
        ListValue::Int(int) => *int,
        ListValue::Float(float) => float_to_integer(f64::from(*float)),
        ListValue::Text(bytes) | ListValue::Key(bytes) => {
            cast_to_int(&String::from_utf8_lossy(bytes))
        }
        _ => 0,
    }
}

/// `Util.LslConvert.FloatToInteger` (LslConvert.cs 20-28): NaN and out of
/// range answer `i32::MIN` — the guard, not the .NET 9 saturating cast, is
/// the contract — and an in-range value truncates toward zero. The
/// parameter is a double the callers widen the float into.
fn float_to_integer(value: f64) -> i32 {
    if value.is_nan() || value >= 2147483648.0 || value <= -2147483649.0 {
        i32::MIN
    } else {
        value as i32
    }
}

/// `Util.Encoding.CastToInt` (Encoding.cs 45-90), re-implemented from the
/// regex it runs: a leading '+' is stripped first (Mantis 522), then the
/// pattern `(^[ ]*0[xX][0-9A-Fa-f][0-9A-Fa-f]*)|(^[ ]*-?[0-9][0-9]*)`
/// matches at the start — spaces, then "0x" and at least one hex digit;
/// else spaces, an optional '-' and at least one digit — and the match's
/// text, trailing junk outside it ignored, parses as hex or decimal with an
/// overflow answering -1. No match answers 0.
///
/// The pin's own quirk is not carried: it slices two characters off the
/// match (`Substring(2)`), so a leading space before "0x" lands the slice on
/// the 'x' and `int.Parse` throws a `FormatException` the catch (overflow
/// only) does not take — the script dies. docs/found/Q506.md records the
/// divergence; this port slices the "0x" the match names and answers its
/// value.
pub(crate) fn cast_to_int(text: &str) -> i32 {
    let text = text.strip_prefix('+').unwrap_or(text);
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index] == b' ' {
        index += 1;
    }
    if bytes.get(index) == Some(&b'0')
        && matches!(bytes.get(index + 1), Some(&b'x') | Some(&b'X'))
        && bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        let mut end = index + 2;
        while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
            end += 1;
        }
        return match u64::from_str_radix(&text[index + 2..end], 16) {
            Ok(value) if value <= i32::MAX as u64 => value as i32,
            _ => -1,
        };
    }
    let negative = bytes.get(index) == Some(&b'-');
    let start = usize::from(negative) + index;
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == start {
        // The empty match: the pin answers 0.
        return 0;
    }
    // `int.Parse(v, NumberStyles.Integer)`: the match may carry its leading
    // spaces, which the style allows, and the overflow answers -1. The
    // magnitude fits a u64 for every digit string the range check can pass.
    let magnitude = match text[start..end].parse::<u64>() {
        Ok(magnitude) => magnitude,
        Err(_) => return -1,
    };
    match (negative, magnitude) {
        (false, magnitude) if magnitude <= i32::MAX as u64 => magnitude as i32,
        (true, magnitude) if magnitude <= i32::MAX as u64 => -(magnitude as i32),
        (true, 2147483648) => i32::MIN,
        _ => -1,
    }
}

/// A float element's C# `float.ToString()` rendering. Rust's `Display`
/// answers the same shortest-round-trip digits — the .NET 10 probe the unit
/// cases below carry matched them on every value — but never switches to
/// scientific notation, and the pin's rendering does: at the leading
/// digit's position, scientific when the position is 9 or above or -5 or
/// below (`1e8` stays "100000000" and `1e9` answers "1E+09"; `0.0001`
/// stays "0.0001" and `1e-5` answers "1E-05"), the exponent signed and at
/// least two digits, and `NaN`, `Infinity`, `-Infinity` and `-0` spelled as
/// C# spells them. Without the switch a float in `[1e31, 1e32)` answers a
/// 32-digit decimal string that [`uuid_try_parse`] takes for the bare
/// compact UUID — where the pin's "1E+31" fails `UUID.TryParse` and the
/// texture answers `UUID.Zero` and the target the host fallback
/// (LSLSystemAPI.cs 10033, 10055-10060). The finding was the first-pass
/// review's on this file; the probe's values are the unit cases.
fn float_to_csharp(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_owned()
        } else {
            "Infinity".to_owned()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    // The plain shortest-round-trip decimal, split into the whole and
    // fraction parts and the leading digit's position: at or above 1 the
    // whole part carries no leading zero and the position is its length
    // minus one; below 1 the fraction's leading zeros push the first
    // significant digit left of the point.
    let plain = value.to_string();
    let negative = plain.starts_with('-');
    let body = if negative { &plain[1..] } else { &plain };
    let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
    let (digits, position): (String, i32) = if whole.starts_with('0') {
        let zeros = fraction.bytes().take_while(|&byte| byte == b'0').count();
        (fraction[zeros..].to_owned(), -((zeros as i32) + 1))
    } else {
        (format!("{whole}{fraction}"), whole.len() as i32 - 1)
    };
    if !(position >= 9 || position <= -5) {
        return plain;
    }
    // C#'s scientific form: the first digit, the rest without the magnitude
    // zeros, then the signed exponent of at least two digits.
    let mantissa = digits.trim_end_matches('0');
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(&mantissa[..1]);
    if mantissa.len() > 1 {
        out.push('.');
        out.push_str(&mantissa[1..]);
    }
    out.push('E');
    if position < 0 {
        out.push('-');
        out.push_str(&format!("{:02}", -position));
    } else {
        out.push('+');
        out.push_str(&format!("{:02}", position));
    }
    out
}

/// The element's `ToString()` for the two rules that render it
/// (`SRC_TEXTURE`'s `KeyOrName` and `SRC_TARGET_KEY`'s `UUID.TryParse`).
/// The float rendering is [`float_to_csharp`], C#'s own; the vector and
/// rotation renderings only ever reach parsers that refuse them; the list
/// and null renderings answer empty, which those parsers also refuse (the
/// pin would throw on a null element's `ToString()`; LSL lists carry no
/// nulls).
fn to_csharp_string(value: &ListValue) -> String {
    match value {
        ListValue::Text(bytes) | ListValue::Key(bytes) => {
            String::from_utf8_lossy(bytes).into_owned()
        }
        ListValue::Int(int) => int.to_string(),
        ListValue::Float(float) => float_to_csharp(*float),
        ListValue::Vector(components) => {
            format!("<{}, {}, {}>", components[0], components[1], components[2])
        }
        ListValue::Rotation(components) => format!(
            "<{}, {}, {}, {}>",
            components[0], components[1], components[2], components[3]
        ),
        ListValue::List(_) | ListValue::Null => String::new(),
    }
}

/// `KeyOrName` (LSLSystemAPI.cs 7132-7146) minus its inventory branch: the
/// empty name and the unparseable text answer the zero key, and a text that
/// parses answers its UUID. The pin searches the part's task inventory for
/// a matching item name first; Ferroan's scene carries no per-part task
/// inventory, so a name lookup has nothing to search — docs/found/Q506.md
/// records the divergence, and the recording carries no inventory names.
fn key_or_name(text: &str) -> Uuid {
    if text.is_empty() {
        return Uuid::nil();
    }
    target_uuid(text).unwrap_or(Uuid::nil())
}

/// `UUID.TryParse`'s answer as a `Uuid`, through the port Q362 checked
/// against the pin's recordings: the dashed or the bare 32-hex form,
/// leading and trailing spaces allowed. The canonical text the port answers
/// re-parses to the same bytes the pin's `UUID` would hold.
fn target_uuid(text: &str) -> Option<Uuid> {
    uuid_try_parse(text).and_then(|canonical| Uuid::try_parse(&canonical).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host UUID the target fallback answers.
    fn host() -> Uuid {
        Uuid::from_bytes([
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
            0x0f, 0x10,
        ])
    }

    fn text(value: &str) -> ListValue {
        ListValue::Text(value.as_bytes().to_vec())
    }

    /// The default system's legacy blob, byte for byte: the layout the
    /// offsets below quote, with the quirks a wrong port trips — the signed
    /// zero velocities packing as the 256 offset's mid-scale `0x8000`, the
    /// 0.1 burst rate truncating to 25, the scales at 32.
    #[test]
    fn the_default_system_packs_the_legacy_86_bytes() {
        let blob = ParticleSystem::sl_default_values().get_bytes();
        assert_eq!(blob.len(), LEGACY_DATA_BLOCK_SIZE);
        let mut want = vec![0u8; blob.len()];
        // BurstRate 0.1: 0.1 * 256 = 25.6 truncates to 25.
        want[15..17].copy_from_slice(&[0x19, 0x00]);
        // The speeds at 1.0: 256 little-endian.
        want[19..21].copy_from_slice(&[0x00, 0x01]);
        want[21..23].copy_from_slice(&[0x00, 0x01]);
        want[23] = 1;
        // The zero velocities and accelerations: (0 + 256) * 128 = 32768.
        want[24..30].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x80]);
        want[30..36].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x80]);
        // PartMaxAge 10: 2560.
        want[72..74].copy_from_slice(&[0x00, 0x0A]);
        // The white colors.
        want[74..78].copy_from_slice(&[0xFF; 4]);
        want[78..82].copy_from_slice(&[0xFF; 4]);
        // The scales at 1.0: 32.
        want[82..86].copy_from_slice(&[0x20; 4]);
        assert_eq!(blob, want, "the default blob");
    }

    /// A glow deviation: the two size ints, the data flag bit, the 20-byte
    /// part size, and the raw glow bytes — `0.5 * 255` truncates to 127.
    #[test]
    fn a_glow_system_packs_the_96_byte_layout() {
        let mut system = ParticleSystem::sl_default_values();
        system.part_start_glow = 0.5;
        let blob = system.get_bytes();
        assert_eq!(blob.len(), 96);
        assert_eq!(&blob[0..4], &68u32.to_le_bytes());
        assert_eq!(&blob[72..76], &20u32.to_le_bytes());
        // PartDataFlags carries the glow bit.
        assert_eq!(&blob[76..80], &(DATA_GLOW).to_le_bytes());
        // The glow byte is the probe's answer for the in-range product:
        // 0.5 * 255 is 127.5 and truncates to 127 under every candidate's
        // semantics — the literal, not a recomputed cast, is the assertion.
        assert_eq!(blob[94], 127);
        assert_eq!(blob[95], 0);
    }

    /// A blend deviation alone: the same 96 bytes, the blend bit, and the
    /// two function bytes at the end.
    #[test]
    fn a_blend_system_packs_the_96_byte_layout() {
        let mut system = ParticleSystem::sl_default_values();
        system.blend_func_source = 0;
        let blob = system.get_bytes();
        assert_eq!(blob.len(), 96);
        assert_eq!(&blob[72..76], &20u32.to_le_bytes());
        assert_eq!(&blob[76..80], &(DATA_BLEND).to_le_bytes());
        assert_eq!(blob[94], 0);
        assert_eq!(blob[95], 9, "the untouched default dest");
    }

    /// The two blend defaults pinned as literals from the reference, the way
    /// a script's rule list carries them: `PSYS_PART_BF_SOURCE_ALPHA` is 7
    /// and `PSYS_PART_BF_ONE_MINUS_SOURCE_ALPHA` is 9 (LSL_Constants.cs
    /// 155-156; the pin's `BlendFunc` enum numbers the same members 7 and 9,
    /// ParticleSystem.cs 114-126 — `OneMinusDestAlpha` 8 sits between them,
    /// so the pair is not adjacent — and the pin's SL-default constructor
    /// casts those members for the defaults (ParticleSystem.cs 235-236);
    /// builtins.txt 1261-1266 agrees). A script that writes either default
    /// deviates from nothing and the blob stays the legacy 86 bytes; a value
    /// one off either deviates and rides the two bytes at 94..96. The
    /// literals, not the port's constants, are the assertion: a constant
    /// that drifts reddens this test.
    #[test]
    fn a_blend_function_written_at_its_own_default_keeps_the_legacy_blob() {
        // The default source written back: no deviation.
        let mut system = ParticleSystem::sl_default_values();
        system.apply_rule(PSYS_PART_BLEND_FUNC_SOURCE, &ListValue::Int(7), host());
        let blob = system.get_bytes();
        assert_eq!(
            blob.len(),
            LEGACY_DATA_BLOCK_SIZE,
            "PSYS_PART_BF_SOURCE_ALPHA is 7 at the pin"
        );
        // The default dest written back: no deviation.
        let mut system = ParticleSystem::sl_default_values();
        system.apply_rule(PSYS_PART_BLEND_FUNC_DEST, &ListValue::Int(9), host());
        let blob = system.get_bytes();
        assert_eq!(
            blob.len(),
            LEGACY_DATA_BLOCK_SIZE,
            "PSYS_PART_BF_ONE_MINUS_SOURCE_ALPHA is 9 at the pin"
        );
        // The controls: one off either default deviates, and the pair rides
        // the blob — the written value where it moved, the untouched default
        // where it did not.
        let mut system = ParticleSystem::sl_default_values();
        system.apply_rule(PSYS_PART_BLEND_FUNC_SOURCE, &ListValue::Int(8), host());
        let blob = system.get_bytes();
        assert_eq!(blob.len(), 96);
        assert_eq!(&blob[94..96], &[8, 9]);
        let mut system = ParticleSystem::sl_default_values();
        system.apply_rule(PSYS_PART_BLEND_FUNC_DEST, &ListValue::Int(10), host());
        let blob = system.get_bytes();
        assert_eq!(blob.len(), 96);
        assert_eq!(&blob[94..96], &[7, 10]);
    }

    /// Both deviations: the 98-byte maximum, both flag bits, glow then
    /// blend bytes.
    #[test]
    fn glow_and_blend_together_pack_the_98_byte_maximum() {
        let mut system = ParticleSystem::sl_default_values();
        system.part_end_glow = 1.0;
        system.blend_func_dest = 1;
        let blob = system.get_bytes();
        assert_eq!(blob.len(), MAX_DATA_BLOCK_SIZE);
        assert_eq!(&blob[72..76], &22u32.to_le_bytes());
        assert_eq!(&blob[76..80], &(DATA_GLOW | DATA_BLEND).to_le_bytes());
        assert_eq!(blob[94], 0);
        assert_eq!(blob[95], 255);
        assert_eq!(blob[96], 7);
        assert_eq!(blob[97], 1);
    }

    /// The raw glow bytes follow C#'s unchecked `(byte)` cast of the float
    /// product, not Rust's saturating float cast: the .NET 10 probe's
    /// answers at the in-range truncation, the wraps past 255, the negative
    /// wraps, both infinities, NaN and the products past int32's range,
    /// each row through the rule loop the way a script's list carries it.
    /// The rows are the probe's and the expected bytes its `cs=` column
    /// measured; the recording's glow (0.75 and 0.25 in `particles-full`)
    /// truncates identically under every candidate, so no recording moves.
    #[test]
    fn the_glow_bytes_wrap_as_the_csharp_cast_does() {
        // (start glow, end glow, the start byte, the end byte)
        let cases: [(f32, f32, u8, u8); 10] = [
            (0.5, 1.0, 127, 255),
            (1.004, 0.0, 0, 0),
            (1.5, 0.0, 126, 0),
            (2.0, 0.0, 254, 0),
            (300.0, 0.0, 212, 0),
            (1e15, 0.0, 255, 0),
            (f32::INFINITY, 0.0, 255, 0),
            (-1.0, 1.0, 1, 255),
            (-f32::INFINITY, 1.0, 0, 255),
            (f32::NAN, 1.0, 0, 255),
        ];
        for (start, end, want_start, want_end) in cases {
            let mut system = ParticleSystem::sl_default_values();
            system.apply_rule(PSYS_PART_START_GLOW, &ListValue::Float(start), host());
            system.apply_rule(PSYS_PART_END_GLOW, &ListValue::Float(end), host());
            let blob = system.get_bytes();
            assert_eq!(blob.len(), 96, "the glow-only layout for glow {start}");
            assert_eq!(blob[94], want_start, "the start glow byte for glow {start}");
            assert_eq!(blob[95], want_end, "the end glow byte for glow {end}");
        }
    }

    /// The driver: the rules applied in pairs, the CRC at 1, a trailing odd
    /// element ignored, and the flag order the two angle rule families
    /// leave (`ANGLE_BEGIN` sets bit 1, `INNERANGLE` clears it — last wins).
    #[test]
    fn the_rules_apply_in_pairs_and_set_the_crc() {
        let rules = vec![
            ListValue::Int(PSYS_PART_FLAGS),
            ListValue::Int(0x1_0005),
            ListValue::Int(PSYS_SRC_ANGLE_BEGIN),
            ListValue::Float(0.5),
            ListValue::Int(PSYS_SRC_INNERANGLE),
            ListValue::Float(1.5),
            ListValue::Int(PSYS_SRC_TEXTURE),
            text("not-a-key"),
            ListValue::Int(999),
        ];
        let blob = particle_system_bytes(&rules, host());
        assert_eq!(&blob[0..4], &1u32.to_le_bytes(), "the CRC is set to 1");
        // PART_FLAGS: the int's low 32 bits.
        assert_eq!(&blob[68..72], &0x0001_0005u32.to_le_bytes());
        // ANGLE_BEGIN set bit 1, then INNERANGLE cleared it: last wins.
        assert_eq!(&blob[4..8], &0u32.to_le_bytes());
        // The invalid texture key answers the zero UUID.
        assert_eq!(&blob[36..52], &[0u8; 16]);
        // The trailing odd element changed nothing past its pair.
        assert_eq!(blob.len(), LEGACY_DATA_BLOCK_SIZE);
        let flipped = particle_system_bytes(
            &[
                ListValue::Int(PSYS_SRC_INNERANGLE),
                ListValue::Float(1.5),
                ListValue::Int(PSYS_SRC_ANGLE_BEGIN),
                ListValue::Float(0.5),
            ],
            host(),
        );
        assert_eq!(&flipped[4..8], &PART_FLAG_USE_NEW_ANGLE.to_le_bytes());
    }

    /// The rule-id coercion: an int is itself, an integer-valued float
    /// renders and parses, a fractional float does not, and a text id parses
    /// as `int.TryParse` would — decimal only, no hex.
    #[test]
    fn the_rule_id_coercion_follows_the_parse_chain() {
        assert_eq!(rule_id(&ListValue::Int(7)), 7);
        assert_eq!(rule_id(&ListValue::Float(2.0)), 2);
        assert_eq!(rule_id(&ListValue::Float(-3.0)), -3);
        assert_eq!(rule_id(&ListValue::Float(2.5)), -1);
        assert_eq!(rule_id(&ListValue::Float(f32::NAN)), -1);
        assert_eq!(rule_id(&text("7")), 7);
        assert_eq!(rule_id(&text("0x7")), -1);
        assert_eq!(rule_id(&text("abc")), -1);
        assert_eq!(rule_id(&ListValue::Vector([1.0, 2.0, 3.0])), -1);
        assert_eq!(rule_id(&ListValue::Null), -1);
        // Past the rendering's switch the float answers C#'s scientific
        // form, which `int.TryParse` refuses as it does the pin's: 1e9
        // renders "1E+09" and 1e-5 "1E-05".
        assert_eq!(rule_id(&ListValue::Float(f32::from_bits(0x4e6e6b28))), -1);
        assert_eq!(rule_id(&ListValue::Float(f32::from_bits(0x3727c5ac))), -1);
    }

    #[test]
    fn the_float_parse_follows_the_pin_chain() {
        assert_eq!(parse_float(&ListValue::Int(3)), 3.0);
        assert_eq!(parse_float(&ListValue::Float(1.5)), 1.5);
        assert_eq!(parse_float(&text("1.5")), 1.5);
        assert_eq!(parse_float(&text(" 2 ")), 2.0);
        assert_eq!(parse_float(&text("abc")), 0.0);
        assert_eq!(parse_float(&ListValue::Vector([1.0, 2.0, 3.0])), 0.0);
        assert_eq!(parse_float(&ListValue::Null), 0.0);
    }

    #[test]
    fn the_vector_parse_takes_the_first_three_parts() {
        assert_eq!(
            parse_vector(&ListValue::Vector([1.0, 2.0, 3.0])),
            [1.0, 2.0, 3.0]
        );
        assert_eq!(parse_vector(&text("<1,2,3>")), [1.0, 2.0, 3.0]);
        assert_eq!(parse_vector(&text("<1,2,3,4>")), [1.0, 2.0, 3.0]);
        assert_eq!(parse_vector(&text("< 1 , 2 , 3 >")), [1.0, 2.0, 3.0]);
        assert_eq!(parse_vector(&text("<1,2>")), [0.0; 3]);
        assert_eq!(parse_vector(&text("junk")), [0.0; 3]);
        assert_eq!(parse_vector(&ListValue::Int(5)), [0.0; 3]);
    }

    #[test]
    fn the_limits_clamp_in_the_pin_s_order() {
        // Upper bound first, then the lower: 200 past the 100 cap clamps to
        // 100, -200 to -100, and a NaN passes all three tests.
        assert_eq!(limit_float(200.0, 100.0, true), 100.0);
        assert_eq!(limit_float(-200.0, 100.0, true), -100.0);
        assert_eq!(limit_float(50.0, 100.0, true), 50.0);
        assert_eq!(limit_float(-5.0, 100.0, false), 0.0);
        assert_eq!(limit_float(100.0, 100.0, false), 100.0);
        assert!(limit_float(f32::NAN, 100.0, true).is_nan());
        // The scale ceiling: 7.96875 is the byte-encoding maximum.
        assert_eq!(limit_scale_for_byte_encoding(100.0), 7.96875);
        assert_eq!(limit_scale_for_byte_encoding(-1.0), 0.0);
    }

    #[test]
    fn the_integer_item_follows_the_type_chain() {
        assert_eq!(get_lsl_integer_item(&ListValue::Int(-5)), -5);
        assert_eq!(get_lsl_integer_item(&ListValue::Float(2.9)), 2);
        assert_eq!(get_lsl_integer_item(&ListValue::Float(f32::NAN)), i32::MIN);
        assert_eq!(get_lsl_integer_item(&ListValue::Float(3e9)), i32::MIN);
        assert_eq!(get_lsl_integer_item(&ListValue::Float(-3e9)), i32::MIN);
        // The largest f32 below 2^31 — 2147483647.0 is not an f32, it rounds
        // to 2^31 exactly as the pin's float literal does, and the guard
        // takes it.
        assert_eq!(
            get_lsl_integer_item(&ListValue::Float(2147483520.0)),
            2147483520
        );
        assert_eq!(
            get_lsl_integer_item(&ListValue::Float(2147483647.0)),
            i32::MIN
        );
        assert_eq!(get_lsl_integer_item(&text("12abc")), 12);
        assert_eq!(get_lsl_integer_item(&text("+5")), 5);
        assert_eq!(get_lsl_integer_item(&text(" 5")), 5);
        assert_eq!(get_lsl_integer_item(&text("0x1F")), 31);
        assert_eq!(get_lsl_integer_item(&text("0X1f")), 31);
        assert_eq!(get_lsl_integer_item(&text("0xFFFFFFFF")), -1);
        assert_eq!(get_lsl_integer_item(&text("99999999999999")), -1);
        assert_eq!(get_lsl_integer_item(&text("")), 0);
        assert_eq!(get_lsl_integer_item(&text("abc")), 0);
        assert_eq!(get_lsl_integer_item(&text("-0")), 0);
        assert_eq!(get_lsl_integer_item(&ListValue::Vector([1.0, 2.0, 3.0])), 0);
        // The port's leading-space hex: the pin's FormatException death is
        // recorded as a divergence, and the value answers here.
        assert_eq!(get_lsl_integer_item(&text(" 0x1F")), 31);
    }

    #[test]
    fn the_float_to_integer_guard_is_the_pin_s() {
        assert_eq!(float_to_integer(f64::NAN), i32::MIN);
        assert_eq!(float_to_integer(2147483648.0), i32::MIN);
        assert_eq!(float_to_integer(-2147483649.0), i32::MIN);
        assert_eq!(float_to_integer(2147483647.9), i32::MAX);
        assert_eq!(float_to_integer(-2147483648.5), i32::MIN);
        assert_eq!(float_to_integer(0.0), 0);
        assert_eq!(float_to_integer(-0.0), 0);
    }

    #[test]
    fn the_csharp_int_parse_carries_the_integer_style() {
        assert_eq!(csharp_int_parse("7"), Some(7));
        assert_eq!(csharp_int_parse(" +7 "), Some(7));
        assert_eq!(csharp_int_parse("-7"), Some(-7));
        assert_eq!(csharp_int_parse("2147483647"), Some(i32::MAX));
        assert_eq!(csharp_int_parse("-2147483648"), Some(i32::MIN));
        assert_eq!(csharp_int_parse("2147483648"), None);
        assert_eq!(csharp_int_parse("-2147483649"), None);
        assert_eq!(csharp_int_parse("7.5"), None);
        assert_eq!(csharp_int_parse(""), None);
        assert_eq!(csharp_int_parse("-"), None);
        // The ASCII-only digit set: .NET's parse reads Unicode decimal
        // digits too, and the recorded divergence answers None here.
        assert_eq!(csharp_int_parse("\u{0667}"), None);
    }

    #[test]
    fn the_uuid_paths_answer_the_pin_s_parse() {
        let dashed = "11f8aa9c-b071-4242-836b-13b7abe0d489";
        let parsed = target_uuid(dashed).expect("the dashed form parses");
        assert_eq!(parsed.as_bytes()[0], 0x11);
        assert_eq!(parsed.as_bytes()[15], 0x89);
        assert!(target_uuid("11f8aa9cb0714242836b13b7abe0d489").is_some());
        assert!(target_uuid(&format!("  {dashed}  ")).is_some());
        assert!(target_uuid("not-a-key").is_none());
        assert!(target_uuid("").is_none());
        assert_eq!(key_or_name("not-a-key"), Uuid::nil());
        assert_eq!(key_or_name(""), Uuid::nil());
        assert_eq!(key_or_name(dashed), parsed);
    }

    /// The float rendering is C#'s `float.ToString()`, every value the .NET
    /// 10 probe carried as (bits, rendering) pairs: the plain forms below
    /// the switch, the scientific forms at and past it in both directions,
    /// the signed exponent of at least two digits, and the sign, zero, NaN
    /// and the two infinities as C# spells them. Rust's `Display` answers
    /// the plain forms and never the scientific ones, so without the
    /// switch the `[1e31, 1e32)` rows are the 32-digit decimal strings
    /// `uuid_try_parse` takes for the bare compact UUID.
    #[test]
    fn the_float_rendering_follows_the_csharp_tostring() {
        let cases: [(u32, &str); 42] = [
            (0x49742400, "1000000"),
            (0x497423f0, "999999"),
            (0x4b18967f, "9999999"),
            (0x4b189680, "10000000"),
            (0x4b3c614e, "12345678"),
            (0x4b64e1c0, "15000000"),
            (0x4cbebc20, "100000000"),
            (0x4e6e6b28, "1E+09"),
            (0x5037f707, "1.2345679E+10"),
            (0x58635fa9, "1E+15"),
            (0x60ad78ec, "1E+20"),
            (0x7149f2ca, "1E+30"),
            (0x72fc6f7c, "1E+31"),
            (0x733d539d, "1.5E+31"),
            (0x749c31c8, "9.9E+31"),
            (0x749dc5ae, "1E+32"),
            (0x7f7fc99e, "3.4E+38"),
            (0x7f7fffff, "3.4028235E+38"),
            (0x3dcccccd, "0.1"),
            (0x3fc00000, "1.5"),
            (0x40000000, "2"),
            (0x40200000, "2.5"),
            (0x4996b43e, "1234567.8"),
            (0x4b800000, "16777216"),
            (0x38d1b717, "0.0001"),
            (0x3727c5ac, "1E-05"),
            (0x377ba882, "1.5E-05"),
            (0x358637bd, "1E-06"),
            (0x33d6bf95, "1E-07"),
            (0xff7fffff, "-3.4028235E+38"),
            (0xcb189680, "-10000000"),
            (0xf2fc6f7c, "-1E+31"),
            (0x80000000, "-0"),
            (0xffc00000, "NaN"),
            (0x7f800000, "Infinity"),
            (0x00000001, "1E-45"),
            (0x00000000, "0"),
            (0x006ce3ee, "1E-38"),
            (0x00800000, "1.1754944E-38"),
            (0xff800000, "-Infinity"),
            (0x4e932c06, "1.234568E+09"),
            (0x38d1b1b9, "9.999E-05"),
        ];
        for (bits, want) in cases {
            assert_eq!(
                float_to_csharp(f32::from_bits(bits)),
                want,
                "the rendering of {bits:08x}"
            );
        }
    }

    /// The rules that write packed fields, end to end through the blob: the
    /// distinctive values the recording carries, at the offsets the layout
    /// names.
    #[test]
    fn the_packed_fields_carry_the_rule_values() {
        let rules = vec![
            ListValue::Int(PSYS_PART_START_COLOR),
            ListValue::Vector([0.25, 0.5, 0.75]),
            ListValue::Int(PSYS_PART_START_ALPHA),
            ListValue::Float(0.5),
            ListValue::Int(PSYS_PART_START_SCALE),
            ListValue::Vector([100.0, -5.0, 0.0]),
            ListValue::Int(PSYS_SRC_ACCEL),
            ListValue::Vector([200.0, -200.0, 0.0]),
            ListValue::Int(PSYS_SRC_BURST_RATE),
            ListValue::Float(0.01),
            ListValue::Int(PSYS_SRC_BURST_RADIUS),
            ListValue::Float(1000.0),
            ListValue::Int(PSYS_PART_MAX_AGE),
            ListValue::Float(100.0),
            ListValue::Int(PSYS_SRC_MAX_AGE),
            ListValue::Float(100.0),
            ListValue::Int(PSYS_SRC_PATTERN),
            ListValue::Int(4),
            ListValue::Int(PSYS_SRC_BURST_PART_COUNT),
            ListValue::Int(300),
        ];
        let mut system = ParticleSystem::sl_default_values();
        let mut index = 0;
        while index + 1 < rules.len() {
            system.apply_rule(rule_id(&rules[index]), &rules[index + 1], host());
            index += 2;
        }
        let blob = system.get_bytes();
        // The start color: 0.25 -> 63, 0.5 -> 127, 0.75 -> 191, alpha 0.5 ->
        // 127, at the legacy block's color offsets.
        assert_eq!(&blob[74..78], &[63, 127, 191, 127]);
        // The start scale: 100 clamps to the 7.96875 ceiling (255 packed),
        // -5 to zero.
        assert_eq!(&blob[82..84], &[0xFF, 0x00]);
        // The acceleration: 100 -> (100 + 256) * 128 = 45568, -100 -> 19968,
        // 0 -> 32768.
        assert_eq!(&blob[30..36], &[0x00, 0xB2, 0x00, 0x4E, 0x00, 0x80]);
        // The burst rate: 0.01 floors to 0.05, 0.05 * 256 = 12.8 -> 12.
        assert_eq!(&blob[15..17], &[0x0C, 0x00]);
        // The burst radius: 1000 clamps to 50, 50 * 256 = 12800.
        assert_eq!(&blob[17..19], &[0x00, 0x32]);
        // The part max age: 100 clamps to 30, 30 * 256 = 7680.
        assert_eq!(&blob[72..74], &[0x00, 0x1E]);
        // The emitter max age is unbounded: 100 * 256 = 25600.
        assert_eq!(&blob[9..11], &[0x00, 0x64]);
        // The pattern and the truncated part count: 300's low byte.
        assert_eq!(blob[8], 4);
        assert_eq!(blob[23], 300i32 as u8);
    }

    /// The unbounded emitter age wraps at the 16-bit fixed pack's ceiling:
    /// 256.0 clamps to the maximum, 256 * 256 needs 17 bits, and the two
    /// packed bytes carry the low 16 — zero. The recording carries this.
    #[test]
    fn the_emitter_age_wraps_at_the_pack_ceiling() {
        let mut system = ParticleSystem::sl_default_values();
        system.apply_rule(PSYS_SRC_MAX_AGE, &ListValue::Float(256.0), host());
        assert_eq!(system.max_age, 256.0);
        let blob = system.get_bytes();
        assert_eq!(&blob[9..11], &[0x00, 0x00]);
    }

    /// The target and texture keys: a parsed key rides its UUID in the
    /// packer's order, an unparsed target falls back to the host, and an
    /// unparsed texture answers zero.
    #[test]
    fn the_key_rules_write_the_pack_uuid_order() {
        let dashed = "11f8aa9c-b071-4242-836b-13b7abe0d489";
        let rules = vec![
            ListValue::Int(PSYS_SRC_TARGET_KEY),
            text("not-a-key"),
            ListValue::Int(PSYS_SRC_TEXTURE),
            text(dashed),
        ];
        let blob = particle_system_bytes(&rules, host());
        // The failed target answers the host UUID and the texture parses to
        // its own — both in text order, the order the probe of the pin's
        // compiled `PackUUID` measured. The expectations are the probe's
        // literals, not a permutation of the port's own bytes: the pin
        // writes "11f8aa9c-b071-4242-836b-13b7abe0d489" as its own bytes,
        // and the host fixture is 01 through 10 in order.
        assert_eq!(
            &blob[52..68],
            &[
                0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
                0x0f, 0x10,
            ]
        );
        assert_eq!(
            &blob[36..52],
            &[
                0x11, 0xf8, 0xaa, 0x9c, 0xb0, 0x71, 0x42, 0x42, 0x83, 0x6b, 0x13, 0xb7, 0xab, 0xe0,
                0xd4, 0x89,
            ]
        );
    }

    /// The key rules refuse the scientific rendering end to end: the pin's
    /// `KeyOrName("1E+31")` and `UUID.TryParse("1E+31")` (10033,
    /// 10055-10060) both fail, so the texture answers the zero key and the
    /// target the host fallback — where a plain `Display` rendering of the
    /// same float (1e31, bits 72fc6f7c) is the 32-digit string the bare
    /// compact UUID form accepts, which is the divergence the review found.
    #[test]
    fn the_key_rules_refuse_the_scientific_rendering() {
        let rules = vec![
            ListValue::Int(PSYS_SRC_TEXTURE),
            ListValue::Float(f32::from_bits(0x72fc6f7c)),
            ListValue::Int(PSYS_SRC_TARGET_KEY),
            ListValue::Float(f32::from_bits(0x72fc6f7c)),
        ];
        let blob = particle_system_bytes(&rules, host());
        // The texture: the zero key, all sixteen bytes.
        assert_eq!(&blob[36..52], &[0u8; 16]);
        // The target: the failed parse answers the host UUID, in text order
        // — the host fixture's own bytes 01 through 10, the order the probe
        // of the pin's compiled `PackUUID` measured (the key-rules test
        // beside this one carries the probe's UUID literals).
        assert_eq!(
            &blob[52..68],
            &[
                0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
                0x0f, 0x10,
            ]
        );
    }
}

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
// The quotations from http://wiki.secondlife.com/wiki/Linden_Vehicle_Tutorial
// are Copyright (c) 2009 Linden Research, Inc and are used under their license
// of Creative Commons Attribution-Share Alike 3.0
// (http://creativecommons.org/licenses/by-sa/3.0/).
// Those quotations are not copied. The documented numbers below are the code
// in VehicleController.SetDocumentedDefaults.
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
// Cite VehicleController.cs 1-65 and HalcyonVehicleLaws.cs 1-33. The wind
// clamp is HalcyonVehicleLaws.MaxWindEfficiency. The full Halcyon terms are
// also in licenses/Halcyon.txt. The OpenSimulator terms are in
// licenses/OpenSimulator-BSD-3-Clause.txt.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleController.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleProperties.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleParamCodes.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleSettings.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleLimits.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/HalcyonVehicleLaws.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! Vehicle type, preset and parameter mutation. No body is stepped.
//!
//! `ProcessTypeChange` (`VehicleController.cs` 462–505) maps the script type
//! and installs that type's defaults. `ProcessFloatVehicleParam`,
//! `ProcessVectorVehicleParam` and `ProcessRotationVehicleParam` (513–766)
//! clamp and store. `ProcessVehicleFlags` (799–849) adds or removes flags.
//! A motor direction is stored. The motor step that would follow it is
//! P3.20a. The region defaults are `VehiclePresetSet.Documented`,
//! `VehicleBehaviour.InWorldz` and ground gravity factor 1. Both behaviours
//! are accepted. A new controller already holds the None preset. Clamps are
//! the region's `VehicleSettings`, which P3.2c resolves into `JoltConfig`.

use crate::jolt_config::{JoltConfig, VehicleBehaviour, VehiclePresetSet};

/// `VehicleLimits.MaxTimescale`. An unset InWorldz decay cap uses this
/// constant, not the configured `MaxTimescale`.
const LIMIT_MAX_TIMESCALE: f32 = 1000.0;
const MAX_WIND: f32 = 10.0;

/// Clamps from `VehicleSettings`. Defaults are the property initializers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleLimits {
    pub max_linear_speed: f32,
    pub max_angular_speed: f32,
    pub min_timescale: f32,
    pub max_timescale: f32,
    pub max_decay_timescale: f32,
    pub max_decay_timescale_set: bool,
    pub max_hover_timescale: f32,
    pub max_attract_timescale: f32,
    pub max_motor_offset: f32,
    pub min_hover_height: f32,
    pub max_hover_height: f32,
}

impl Default for VehicleLimits {
    fn default() -> Self {
        Self {
            max_linear_speed: 200.0,
            max_angular_speed: (std::f64::consts::PI * 4.0) as f32,
            min_timescale: 0.0156,
            max_timescale: LIMIT_MAX_TIMESCALE,
            max_decay_timescale: 120.0,
            max_decay_timescale_set: false,
            max_hover_timescale: 300.0,
            max_attract_timescale: 500.0,
            max_motor_offset: 100.0,
            min_hover_height: -128.0,
            max_hover_height: 10_000.0,
        }
    }
}

impl VehicleLimits {
    /// `JoltConfig.ToVehicleSettings` for the clamps this store applies.
    #[must_use]
    pub fn from_config(config: &JoltConfig) -> Self {
        Self {
            max_linear_speed: config.vehicle_max_linear_speed,
            max_angular_speed: config.vehicle_max_angular_speed,
            min_timescale: config.vehicle_min_timescale,
            max_timescale: config.vehicle_max_timescale,
            max_decay_timescale: config.vehicle_max_decay_timescale,
            max_decay_timescale_set: config.vehicle_max_decay_timescale_set,
            max_hover_timescale: config.vehicle_max_hover_timescale,
            max_attract_timescale: config.vehicle_max_attract_timescale,
            max_motor_offset: config.vehicle_max_motor_offset,
            min_hover_height: config.vehicle_min_hover_height,
            max_hover_height: config.vehicle_max_hover_height,
        }
    }
}

// The float and vector parameter indices follow the VehFloatParam and
// VehVectorParam declaration order; the step (P3.20a) reads them through
// `float_at` and `vector_at`.
pub(crate) const F_ANG_DEF_EFF: usize = 0;
pub(crate) const F_ANG_DEF_TS: usize = 1;
pub(crate) const F_BANK_EFF: usize = 2;
pub(crate) const F_BANK_MIX: usize = 3;
pub(crate) const F_BANK_TS: usize = 4;
pub(crate) const F_BUOY: usize = 5;
pub(crate) const F_HOVER_EFF: usize = 6;
pub(crate) const F_HOVER_H: usize = 7;
pub(crate) const F_HOVER_TS: usize = 8;
pub(crate) const F_LIN_DEF_EFF: usize = 9;
pub(crate) const F_LIN_DEF_TS: usize = 10;
pub(crate) const F_ATTR_EFF: usize = 11;
pub(crate) const F_ATTR_TS: usize = 12;
pub(crate) const F_INV_BANK: usize = 13;
pub(crate) const F_MOUSE_ALT: usize = 14;
pub(crate) const F_MOUSE_AZ: usize = 15;
pub(crate) const F_BANK_AZ: usize = 16;
pub(crate) const F_DISABLE_ABOVE: usize = 17;
pub(crate) const F_DISABLE_AFTER: usize = 18;
pub(crate) const FLOATS: usize = 19;

pub(crate) const V_LIN_FRIC: usize = 0;
pub(crate) const V_ANG_FRIC: usize = 1;
pub(crate) const V_LIN_DIR: usize = 2;
pub(crate) const V_ANG_DIR: usize = 3;
pub(crate) const V_LIN_OFF: usize = 4;
pub(crate) const V_LIN_TS: usize = 5;
pub(crate) const V_ANG_TS: usize = 6;
pub(crate) const V_LIN_DECAY: usize = 7;
pub(crate) const V_ANG_DECAY: usize = 8;
pub(crate) const V_LIN_WIND: usize = 9;
pub(crate) const V_ANG_WIND: usize = 10;
pub(crate) const VECS: usize = 11;

// The engine's flag bits (ExtendedVehicleFlags, VehicleProperties.cs).
pub(crate) const NO_DEFLECTION_UP: i32 = 1;
pub(crate) const LIMIT_ROLL_ONLY: i32 = 2;
pub(crate) const HOVER_WATER_ONLY: i32 = 4;
pub(crate) const HOVER_TERRAIN_ONLY: i32 = 8;
pub(crate) const HOVER_GLOBAL_HEIGHT: i32 = 16;
pub(crate) const HOVER_UP_ONLY: i32 = 32;
pub(crate) const LIMIT_MOTOR_UP: i32 = 64;
pub(crate) const MOUSELOOK_STEER: i32 = 128;
pub(crate) const MOUSELOOK_BANK: i32 = 256;
pub(crate) const LIMIT_MOTOR_DOWN: i32 = 1 << 16;
pub(crate) const TORQUE_WORLD_Z: i32 = 1 << 17;
pub(crate) const MOUSE_POINT_STEER: i32 = 1 << 18;
pub(crate) const MOUSE_POINT_BANK: i32 = 1 << 19;
pub(crate) const REACT_TO_WIND: i32 = 1 << 20;
pub(crate) const REACT_TO_CURRENTS: i32 = 1 << 21;

const P_LINEAR_FRICTION: i32 = 16;
const P_ANGULAR_FRICTION: i32 = 17;
pub(crate) const P_LINEAR_MOTOR: i32 = 18;
pub(crate) const P_ANGULAR_MOTOR: i32 = 19;
const P_LINEAR_OFFSET: i32 = 20;
const P_HOVER_HEIGHT: i32 = 24;
const P_HOVER_EFFICIENCY: i32 = 25;
const P_HOVER_TIMESCALE: i32 = 26;
const P_BUOYANCY: i32 = 27;
const P_LINEAR_DEFLECTION_EFFICIENCY: i32 = 28;
const P_LINEAR_DEFLECTION_TIMESCALE: i32 = 29;
const P_LINEAR_MOTOR_TIMESCALE: i32 = 30;
const P_LINEAR_MOTOR_DECAY: i32 = 31;
const P_ANGULAR_DEFLECTION_EFFICIENCY: i32 = 32;
const P_ANGULAR_DEFLECTION_TIMESCALE: i32 = 33;
const P_ANGULAR_MOTOR_TIMESCALE: i32 = 34;
const P_ANGULAR_MOTOR_DECAY: i32 = 35;
const P_ATTRACTION_EFFICIENCY: i32 = 36;
const P_ATTRACTION_TIMESCALE: i32 = 37;
const P_BANKING_EFFICIENCY: i32 = 38;
const P_BANKING_MIX: i32 = 39;
const P_BANKING_TIMESCALE: i32 = 40;
const P_REFERENCE_FRAME: i32 = 44;
const P_MOUSELOOK_AZIMUTH: i32 = 11_001;
const P_MOUSELOOK_ALTITUDE: i32 = 11_002;
const P_BANKING_AZIMUTH: i32 = 11_003;
const P_DISABLE_ABOVE: i32 = 11_004;
const P_DISABLE_AFTER: i32 = 11_005;
const P_INVERTED_BANKING: i32 = 11_006;
const P_LINEAR_WIND: i32 = 12_001;
const P_ANGULAR_WIND: i32 = 12_002;

/// The vehicle type, as the module's own enum numbers it
/// (`VehicleType`, VehicleProperties.cs 139-151).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    None,
    Sled,
    Car,
    Boat,
    Airplane,
    Balloon,
    Motorcycle,
    Sailboat,
}

/// Stored vehicle parameters. The arrays follow `VehFloatParam` and
/// `VehVectorParam` declaration order.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleParams {
    behaviour: VehicleBehaviour,
    presets: VehiclePresetSet,
    ground_gravity_factor: f32,
    type_code: i32,
    flags: i32,
    limits: VehicleLimits,
    floats: [f32; FLOATS],
    vecs: [[f32; 3]; VECS],
    reference: [f32; 4],
}

struct Legacy {
    linear_friction: [f32; 3],
    angular_friction: [f32; 3],
    linear_offset: [f32; 3],
    linear_timescale: [f32; 3],
    angular_timescale: [f32; 3],
    linear_decay: [f32; 3],
    angular_decay: [f32; 3],
    linear_wind: [f32; 3],
    angular_wind: [f32; 3],
    hover_height: f32,
    hover_efficiency: f32,
    hover_timescale: f32,
    buoyancy: f32,
    linear_deflection_efficiency: f32,
    linear_deflection_timescale: f32,
    angular_deflection_efficiency: f32,
    angular_deflection_timescale: f32,
    attraction_efficiency: f32,
    attraction_timescale: f32,
    banking_efficiency: f32,
    inverted_banking: f32,
    banking_mix: f32,
    banking_timescale: f32,
    disable_above: f32,
    disable_after: f32,
    flags: i32,
}

struct Documented {
    linear_friction: [f32; 3],
    angular_friction: [f32; 3],
    linear_motor_timescale: f32,
    linear_motor_decay: f32,
    angular_motor_timescale: f32,
    angular_motor_decay: f32,
    hover_height: f32,
    hover_efficiency: f32,
    hover_timescale: f32,
    buoyancy: f32,
    linear_deflection_efficiency: f32,
    linear_deflection_timescale: f32,
    angular_deflection_efficiency: f32,
    angular_deflection_timescale: f32,
    attraction_efficiency: f32,
    attraction_timescale: f32,
    banking_efficiency: f32,
    banking_mix: f32,
    banking_timescale: f32,
    flags: i32,
}

impl VehicleParams {
    /// A constructed controller. The constructor installs the None preset
    /// before the host replaces `Settings`. Ground gravity is the host's
    /// `GroundGravityFactor`. `limits` are the region's `VehicleSettings`.
    #[must_use]
    pub fn new(
        presets: VehiclePresetSet,
        behaviour: VehicleBehaviour,
        ground_gravity_factor: f32,
        limits: VehicleLimits,
    ) -> Self {
        let mut store = Self {
            behaviour,
            presets,
            ground_gravity_factor,
            type_code: 0,
            flags: 0,
            limits,
            floats: [0.0; FLOATS],
            vecs: [[0.0; 3]; VECS],
            reference: [0.0, 0.0, 0.0, 1.0],
        };
        store.set_type(0);
        store
    }

    pub fn type_code(&self) -> i32 {
        self.type_code
    }

    pub fn flags(&self) -> i32 {
        self.flags
    }

    pub fn ground_gravity_factor(&self) -> f32 {
        self.ground_gravity_factor
    }

    pub fn reference_frame(&self) -> [f32; 4] {
        self.reference
    }

    #[must_use]
    pub fn float_at(&self, index: usize) -> f32 {
        self.floats.get(index).copied().unwrap_or(0.0)
    }

    #[must_use]
    pub fn vector_at(&self, index: usize) -> [f32; 3] {
        self.vecs.get(index).copied().unwrap_or([0.0; 3])
    }

    /// `ProcessTypeChange`. An unknown code becomes none.
    pub fn set_type(&mut self, code: i32) {
        let kind = kind_of(code);
        self.type_code = code_of(kind);
        self.apply_legacy(self.legacy_row(kind));
        if self.presets == VehiclePresetSet::Documented
            && let Some(row) = documented_row(kind)
        {
            self.apply_documented(row);
        }
        if self.inworldz() && kind == Kind::Balloon {
            self.flags |= REACT_TO_WIND;
        }
    }

    /// `ProcessFloatVehicleParam`. A non-finite value is ignored.
    pub fn set_float(&mut self, param: i32, value: f32) {
        if !value.is_finite() {
            return;
        }
        let hover_was_on = self.inworldz() && self.hover_commanded();
        match param {
            P_ANGULAR_DEFLECTION_EFFICIENCY => {
                self.floats[F_ANG_DEF_EFF] = clamp_f(value, 0.0, 1.0);
            }
            P_ANGULAR_DEFLECTION_TIMESCALE => {
                self.floats[F_ANG_DEF_TS] =
                    clamp_f(value, self.limits.min_timescale, self.limits.max_timescale);
            }
            P_ANGULAR_MOTOR_DECAY => {
                let held = clamp_f(value, self.limits.min_timescale, self.effective_max_decay());
                self.vecs[V_ANG_DECAY] = [held, held, held];
            }
            P_ANGULAR_MOTOR_TIMESCALE => {
                let held = clamp_f(value, self.limits.min_timescale, self.limits.max_timescale);
                self.vecs[V_ANG_TS] = [held, held, held];
            }
            P_BANKING_EFFICIENCY => self.floats[F_BANK_EFF] = clamp_f(value, -1.0, 1.0),
            P_BANKING_MIX => self.floats[F_BANK_MIX] = clamp_f(value, 0.0, 1.0),
            P_BANKING_TIMESCALE => {
                self.floats[F_BANK_TS] =
                    clamp_f(value, self.limits.min_timescale, self.limits.max_timescale);
            }
            P_BUOYANCY => {
                self.floats[F_BUOY] = if self.inworldz() {
                    clamp_f(value, -2.0, 30.0)
                } else {
                    clamp_f(value, -1.0, 1.0)
                };
            }
            P_MOUSELOOK_AZIMUTH => {
                self.floats[F_MOUSE_AZ] = clamp_f(value, threshold_mouselook(), pi_f());
            }
            P_MOUSELOOK_ALTITUDE => {
                self.floats[F_MOUSE_ALT] = clamp_f(value, threshold_mouselook(), pi_f());
            }
            P_BANKING_AZIMUTH => {
                self.floats[F_BANK_AZ] = clamp_f(value, threshold_bank(), pi_f());
            }
            P_DISABLE_ABOVE => self.floats[F_DISABLE_ABOVE] = value,
            P_DISABLE_AFTER => self.floats[F_DISABLE_AFTER] = value,
            P_INVERTED_BANKING => self.floats[F_INV_BANK] = clamp_f(value, -10.0, 10.0),
            P_HOVER_EFFICIENCY => self.floats[F_HOVER_EFF] = clamp_f(value, 0.0, 1.0),
            P_HOVER_HEIGHT => {
                self.floats[F_HOVER_H] = clamp_f(
                    value,
                    self.limits.min_hover_height,
                    self.limits.max_hover_height,
                );
            }
            P_HOVER_TIMESCALE => {
                self.floats[F_HOVER_TS] = clamp_f(
                    value,
                    self.limits.min_timescale,
                    self.limits.max_hover_timescale,
                );
            }
            P_LINEAR_DEFLECTION_EFFICIENCY => {
                self.floats[F_LIN_DEF_EFF] = clamp_f(value, 0.0, 1.0);
            }
            P_LINEAR_DEFLECTION_TIMESCALE => {
                self.floats[F_LIN_DEF_TS] =
                    clamp_f(value, self.limits.min_timescale, self.limits.max_timescale);
            }
            P_LINEAR_MOTOR_DECAY => {
                let held = clamp_f(value, self.limits.min_timescale, self.effective_max_decay());
                self.vecs[V_LIN_DECAY] = [held, held, held];
            }
            P_LINEAR_MOTOR_TIMESCALE => {
                let held = clamp_f(value, self.limits.min_timescale, self.limits.max_timescale);
                self.vecs[V_LIN_TS] = [held, held, held];
            }
            P_ATTRACTION_EFFICIENCY => self.floats[F_ATTR_EFF] = clamp_f(value, 0.0, 1.0),
            P_ATTRACTION_TIMESCALE => {
                self.floats[F_ATTR_TS] = clamp_f(
                    value,
                    self.limits.min_timescale,
                    self.limits.max_attract_timescale,
                );
            }
            P_ANGULAR_FRICTION => {
                let held = clamp_f(value, self.limits.min_timescale, self.limits.max_timescale);
                self.vecs[V_ANG_FRIC] = [held, held, held];
            }
            P_ANGULAR_MOTOR => {
                let held = held_angular(
                    self.inworldz(),
                    [value, value, value],
                    self.limits.max_angular_speed,
                );
                self.vecs[V_ANG_DIR] = held;
            }
            P_LINEAR_FRICTION => {
                let held = clamp_f(value, self.limits.min_timescale, self.limits.max_timescale);
                self.vecs[V_LIN_FRIC] = [held, held, held];
            }
            P_LINEAR_MOTOR => {
                let held = clamp_f(
                    value,
                    -self.limits.max_linear_speed,
                    self.limits.max_linear_speed,
                );
                self.vecs[V_LIN_DIR] = [held, held, held];
            }
            P_LINEAR_OFFSET => {
                let held = clamp_f(
                    value,
                    -self.limits.max_motor_offset,
                    self.limits.max_motor_offset,
                );
                self.vecs[V_LIN_OFF] = [held, held, held];
            }
            _ => {}
        }
        if hover_was_on && self.hover_off_by_legacy() {
            self.floats[F_HOVER_TS] = self.limits.max_hover_timescale;
        }
    }

    /// `ProcessVectorVehicleParam`. A non-finite component is ignored.
    /// Per-axis motor times and wind apply only under InWorldz.
    pub fn set_vector(&mut self, param: i32, mut value: [f32; 3]) {
        if !value[0].is_finite() || !value[1].is_finite() || !value[2].is_finite() {
            return;
        }
        match param {
            P_ANGULAR_FRICTION => {
                self.vecs[V_ANG_FRIC] =
                    held_times(value, self.limits.min_timescale, self.limits.max_timescale);
            }
            P_ANGULAR_MOTOR => {
                value = held_angular(self.inworldz(), value, self.limits.max_angular_speed);
                self.vecs[V_ANG_DIR] = value;
            }
            P_LINEAR_FRICTION => {
                self.vecs[V_LIN_FRIC] =
                    held_times(value, self.limits.min_timescale, self.limits.max_timescale);
            }
            P_LINEAR_MOTOR => {
                self.vecs[V_LIN_DIR] = held_linear(value, self.limits.max_linear_speed);
            }
            P_LINEAR_OFFSET => {
                let cap = self.limits.max_motor_offset;
                self.vecs[V_LIN_OFF] = [
                    clamp_f(value[0], -cap, cap),
                    clamp_f(value[1], -cap, cap),
                    clamp_f(value[2], -cap, cap),
                ];
            }
            P_LINEAR_MOTOR_TIMESCALE if self.inworldz() => {
                self.vecs[V_LIN_TS] =
                    held_times(value, self.limits.min_timescale, self.limits.max_timescale);
            }
            P_ANGULAR_MOTOR_TIMESCALE if self.inworldz() => {
                self.vecs[V_ANG_TS] =
                    held_times(value, self.limits.min_timescale, self.limits.max_timescale);
            }
            P_LINEAR_MOTOR_DECAY if self.inworldz() => {
                self.vecs[V_LIN_DECAY] =
                    held_times(value, self.limits.min_timescale, self.effective_max_decay());
            }
            P_ANGULAR_MOTOR_DECAY if self.inworldz() => {
                self.vecs[V_ANG_DECAY] =
                    held_times(value, self.limits.min_timescale, self.effective_max_decay());
            }
            P_LINEAR_WIND if self.inworldz() => {
                self.vecs[V_LIN_WIND] = held_wind(value);
            }
            P_ANGULAR_WIND if self.inworldz() => {
                self.vecs[V_ANG_WIND] = held_wind(value);
            }
            _ => {}
        }
    }

    /// `ProcessRotationVehicleParam`. A non-finite component keeps the frame.
    /// `ROLL_FRAME` is ignored.
    pub fn set_rotation(&mut self, param: i32, value: [f32; 4]) {
        if param != P_REFERENCE_FRAME {
            return;
        }
        if !value.iter().all(|word| word.is_finite()) {
            return;
        }
        self.reference = normalize_quat(value);
    }

    /// `ProcessVehicleFlags`. `remove` clears the mapped bits. `-1` is every bit.
    pub fn set_flags(&mut self, script: i32, remove: bool) {
        let record = from_script_flags(script);
        if remove {
            self.flags &= !record;
        } else {
            self.flags |= record;
        }
    }

    /// `RestoreFlagsCore`: a saved vehicle's flags, in place of every flag it has.
    pub(crate) fn restore_flags(&mut self, script: i32) {
        self.flags = from_script_flags(script);
    }

    /// `RestoreFlagsOverPresetCore`: a saved record's flags over the flags its
    /// type's preset gave it. Each flag where the record differs from the
    /// record's own preset takes the record's value; every other flag keeps what
    /// the controller's preset set.
    pub(crate) fn restore_flags_over_preset(&mut self, script: i32, preset: i32) {
        let record = from_script_flags(script);
        let changed = record ^ from_script_flags(preset);
        self.flags = (self.flags & !changed) | (record & changed);
    }

    fn inworldz(&self) -> bool {
        self.behaviour == VehicleBehaviour::InWorldz
    }

    fn effective_max_decay(&self) -> f32 {
        // VehicleSettings.EffectiveMaxDecayTimescale. An unset InWorldz cap is
        // VehicleLimits.MaxTimescale, not the configured MaxTimescale.
        if self.limits.max_decay_timescale_set || !self.inworldz() {
            self.limits.max_decay_timescale
        } else {
            LIMIT_MAX_TIMESCALE
        }
    }

    fn hover_commanded(&self) -> bool {
        self.floats[F_HOVER_TS] < self.limits.max_hover_timescale && !self.hover_off_by_legacy()
    }

    pub(crate) fn hover_off_by_legacy(&self) -> bool {
        self.floats[F_HOVER_H] <= 0.0 && self.floats[F_HOVER_EFF] == 0.0
    }

    fn apply_legacy(&mut self, row: Legacy) {
        self.vecs[V_LIN_FRIC] = row.linear_friction;
        self.vecs[V_ANG_FRIC] = row.angular_friction;
        self.vecs[V_LIN_DIR] = [0.0; 3];
        self.vecs[V_ANG_DIR] = [0.0; 3];
        self.vecs[V_LIN_OFF] = row.linear_offset;
        self.vecs[V_LIN_TS] = row.linear_timescale;
        self.vecs[V_ANG_TS] = row.angular_timescale;
        self.vecs[V_LIN_DECAY] = row.linear_decay;
        self.vecs[V_ANG_DECAY] = row.angular_decay;
        self.vecs[V_LIN_WIND] = row.linear_wind;
        self.vecs[V_ANG_WIND] = row.angular_wind;
        self.floats[F_HOVER_H] = row.hover_height;
        self.floats[F_HOVER_EFF] = row.hover_efficiency;
        self.floats[F_HOVER_TS] = row.hover_timescale;
        self.floats[F_BUOY] = row.buoyancy;
        self.floats[F_LIN_DEF_EFF] = row.linear_deflection_efficiency;
        self.floats[F_LIN_DEF_TS] = row.linear_deflection_timescale;
        self.floats[F_ANG_DEF_EFF] = row.angular_deflection_efficiency;
        self.floats[F_ANG_DEF_TS] = row.angular_deflection_timescale;
        self.floats[F_ATTR_EFF] = row.attraction_efficiency;
        self.floats[F_ATTR_TS] = row.attraction_timescale;
        self.floats[F_BANK_EFF] = row.banking_efficiency;
        self.floats[F_INV_BANK] = row.inverted_banking;
        self.floats[F_BANK_MIX] = row.banking_mix;
        self.floats[F_BANK_TS] = row.banking_timescale;
        self.floats[F_MOUSE_ALT] = pi_f() / 4.0;
        self.floats[F_MOUSE_AZ] = pi_f() / 4.0;
        self.floats[F_BANK_AZ] = pi_f() / 2.0;
        self.floats[F_DISABLE_ABOVE] = row.disable_above;
        self.floats[F_DISABLE_AFTER] = row.disable_after;
        self.reference = [0.0, 0.0, 0.0, 1.0];
        self.flags = row.flags;
    }

    fn apply_documented(&mut self, row: Documented) {
        self.vecs[V_LIN_FRIC] = row.linear_friction;
        self.vecs[V_ANG_FRIC] = row.angular_friction;
        self.vecs[V_LIN_DIR] = [0.0; 3];
        self.vecs[V_ANG_DIR] = [0.0; 3];
        self.vecs[V_LIN_OFF] = [0.0; 3];
        self.vecs[V_LIN_TS] = [row.linear_motor_timescale; 3];
        self.vecs[V_LIN_DECAY] = [row.linear_motor_decay; 3];
        self.vecs[V_ANG_TS] = [row.angular_motor_timescale; 3];
        self.vecs[V_ANG_DECAY] = [row.angular_motor_decay; 3];
        self.floats[F_HOVER_H] = row.hover_height;
        self.floats[F_HOVER_EFF] = row.hover_efficiency;
        self.floats[F_HOVER_TS] = row.hover_timescale;
        self.floats[F_BUOY] = row.buoyancy;
        self.floats[F_LIN_DEF_EFF] = row.linear_deflection_efficiency;
        self.floats[F_LIN_DEF_TS] = row.linear_deflection_timescale;
        self.floats[F_ANG_DEF_EFF] = row.angular_deflection_efficiency;
        self.floats[F_ANG_DEF_TS] = row.angular_deflection_timescale;
        self.floats[F_ATTR_EFF] = row.attraction_efficiency;
        self.floats[F_ATTR_TS] = row.attraction_timescale;
        self.floats[F_BANK_EFF] = row.banking_efficiency;
        self.floats[F_BANK_MIX] = row.banking_mix;
        self.floats[F_BANK_TS] = row.banking_timescale;
        self.reference = [0.0, 0.0, 0.0, 1.0];
        self.flags = row.flags;
    }

    fn legacy_row(&self, kind: Kind) -> Legacy {
        let z = [0.0; 3];
        let same = |value: f32| [value, value, value];
        match kind {
            Kind::None => Legacy {
                linear_friction: z,
                angular_friction: z,
                linear_offset: z,
                linear_timescale: same(1000.0),
                angular_timescale: same(1000.0),
                linear_decay: z,
                angular_decay: z,
                linear_wind: z,
                angular_wind: z,
                hover_height: 0.0,
                hover_efficiency: 0.0,
                hover_timescale: 1000.0,
                buoyancy: 0.0,
                linear_deflection_efficiency: 0.0,
                linear_deflection_timescale: 1000.0,
                angular_deflection_efficiency: 0.0,
                angular_deflection_timescale: 1000.0,
                attraction_efficiency: 0.0,
                attraction_timescale: 1000.0,
                banking_efficiency: 0.0,
                inverted_banking: 1.0,
                banking_mix: 0.0,
                banking_timescale: 1000.0,
                disable_above: 0.0,
                disable_after: 0.0,
                flags: 0,
            },
            Kind::Sled => Legacy {
                linear_friction: [1000.0, 1.0, 1000.0],
                angular_friction: same(1000.0),
                linear_offset: [0.0, 0.0, -0.1],
                linear_timescale: same(1000.0),
                angular_timescale: same(1000.0),
                linear_decay: same(120.0),
                angular_decay: same(120.0),
                linear_wind: z,
                angular_wind: z,
                hover_height: 0.0,
                hover_efficiency: 0.0,
                hover_timescale: 1000.0,
                buoyancy: 0.0,
                linear_deflection_efficiency: 1.0,
                linear_deflection_timescale: 0.3,
                angular_deflection_efficiency: 1.0,
                angular_deflection_timescale: 1.0,
                attraction_efficiency: 0.1,
                attraction_timescale: 10.0,
                banking_efficiency: 0.0,
                inverted_banking: 1.0,
                banking_mix: 1.0,
                banking_timescale: 10.0,
                disable_above: 0.0,
                disable_after: 0.0,
                flags: NO_DEFLECTION_UP | LIMIT_ROLL_ONLY | LIMIT_MOTOR_UP,
            },
            Kind::Car => Legacy {
                linear_friction: [100.0, 0.1, 10.0],
                angular_friction: [100.0, 100.0, 0.3],
                linear_offset: z,
                linear_timescale: [0.5, 1.0, 1.0],
                angular_timescale: [0.2, 0.2, 0.05],
                linear_decay: [10.0, 2.0, 2.0],
                angular_decay: [0.3, 0.3, 0.1],
                linear_wind: z,
                angular_wind: z,
                hover_height: 0.0,
                hover_efficiency: 0.0,
                hover_timescale: 1000.0,
                buoyancy: 0.0,
                linear_deflection_efficiency: 1.0,
                linear_deflection_timescale: 2.0,
                angular_deflection_efficiency: 0.5,
                angular_deflection_timescale: 2.0,
                attraction_efficiency: 0.6,
                attraction_timescale: 2.0,
                banking_efficiency: -0.2,
                inverted_banking: 1.0,
                banking_mix: 1.0,
                banking_timescale: 1.0,
                disable_above: 0.75,
                disable_after: 2.5,
                flags: NO_DEFLECTION_UP | LIMIT_ROLL_ONLY | HOVER_UP_ONLY | LIMIT_MOTOR_UP,
            },
            Kind::Motorcycle => Legacy {
                linear_friction: [100.0, 0.1, 10.0],
                angular_friction: [3.0, 0.2, 10.0],
                linear_offset: [0.0, 0.0, -0.1],
                linear_timescale: [0.5, 1.0, 1.0],
                angular_timescale: [0.1, 0.1, 0.05],
                linear_decay: [10.0, 1.0, 1.0],
                angular_decay: [0.2, 0.8, 0.1],
                linear_wind: z,
                angular_wind: z,
                hover_height: 0.0,
                hover_efficiency: 0.0,
                hover_timescale: 1000.0,
                buoyancy: 0.0,
                linear_deflection_efficiency: 1.0,
                linear_deflection_timescale: 2.0,
                angular_deflection_efficiency: 0.8,
                angular_deflection_timescale: 2.0,
                attraction_efficiency: 1.0,
                attraction_timescale: 1.0,
                banking_efficiency: 0.95,
                inverted_banking: -0.5,
                banking_mix: 0.5,
                banking_timescale: 0.1,
                disable_above: 1.5,
                disable_after: 2.5,
                flags: NO_DEFLECTION_UP
                    | HOVER_UP_ONLY
                    | LIMIT_MOTOR_UP
                    | LIMIT_MOTOR_DOWN
                    | LIMIT_ROLL_ONLY
                    | TORQUE_WORLD_Z,
            },
            Kind::Sailboat => Legacy {
                linear_friction: [200.0, 0.5, 3.0],
                angular_friction: [10.0, 1.0, 0.2],
                linear_offset: z,
                linear_timescale: [1.0, 5.0, 5.0],
                angular_timescale: [2.0, 2.0, 0.1],
                linear_decay: [1.0, 10.0, 10.0],
                angular_decay: [0.3, 0.3, 0.1],
                linear_wind: [0.02, 0.001, 0.0],
                angular_wind: [0.1, 0.01, 0.0],
                hover_height: 0.0001,
                hover_efficiency: 0.8,
                hover_timescale: 0.5,
                buoyancy: if self.inworldz() { 0.0 } else { 1.0 },
                linear_deflection_efficiency: 0.5,
                linear_deflection_timescale: 3.0,
                angular_deflection_efficiency: 0.5,
                angular_deflection_timescale: 5.0,
                attraction_efficiency: 0.5,
                attraction_timescale: 0.3,
                banking_efficiency: 0.8,
                inverted_banking: -0.2,
                banking_mix: 0.5,
                banking_timescale: 0.5,
                disable_above: 0.0,
                disable_after: 0.0,
                flags: NO_DEFLECTION_UP
                    | HOVER_WATER_ONLY
                    | LIMIT_MOTOR_UP
                    | LIMIT_MOTOR_DOWN
                    | REACT_TO_WIND
                    | REACT_TO_CURRENTS
                    | TORQUE_WORLD_Z,
            },
            Kind::Boat => Legacy {
                linear_friction: [200.0, 0.5, 3.0],
                angular_friction: [10.0, 1.0, 0.1],
                linear_offset: z,
                linear_timescale: [1.0, 5.0, 5.0],
                angular_timescale: [0.2, 2.0, 0.1],
                linear_decay: [1.0, 10.0, 10.0],
                angular_decay: [0.3, 0.3, 0.1],
                linear_wind: z,
                angular_wind: z,
                hover_height: 0.5,
                hover_efficiency: 0.8,
                hover_timescale: 0.2,
                buoyancy: 1.0,
                linear_deflection_efficiency: 0.5,
                linear_deflection_timescale: 3.0,
                angular_deflection_efficiency: 0.5,
                angular_deflection_timescale: 5.0,
                attraction_efficiency: 0.5,
                attraction_timescale: 0.2,
                banking_efficiency: 1.0,
                inverted_banking: 1.0,
                banking_mix: 0.5,
                banking_timescale: 0.2,
                disable_above: 0.0,
                disable_after: 0.0,
                flags: NO_DEFLECTION_UP
                    | HOVER_WATER_ONLY
                    | LIMIT_MOTOR_UP
                    | LIMIT_MOTOR_DOWN
                    | TORQUE_WORLD_Z,
            },
            Kind::Airplane => Legacy {
                linear_friction: [200.0, 10.0, 5.0],
                angular_friction: [1.0, 0.1, 0.5],
                linear_offset: z,
                linear_timescale: same(2.0),
                angular_timescale: [1.0, 2.0, 1.0],
                linear_decay: same(60.0),
                angular_decay: same(8.0),
                linear_wind: [0.1, 0.0, 0.0],
                angular_wind: [0.05, 0.0, 0.0],
                hover_height: 0.0,
                hover_efficiency: 0.5,
                hover_timescale: 1000.0,
                buoyancy: 0.0,
                linear_deflection_efficiency: 0.5,
                linear_deflection_timescale: 0.5,
                angular_deflection_efficiency: 1.0,
                angular_deflection_timescale: 2.0,
                attraction_efficiency: 0.9,
                attraction_timescale: 2.0,
                banking_efficiency: 1.0,
                inverted_banking: 1.0,
                banking_mix: 0.7,
                banking_timescale: 1.0,
                disable_above: 0.0,
                disable_after: 0.0,
                flags: TORQUE_WORLD_Z | LIMIT_ROLL_ONLY,
            },
            Kind::Balloon => Legacy {
                linear_friction: [1.0, 1.0, 5.0],
                angular_friction: [2.0, 0.5, 1.0],
                linear_offset: z,
                linear_timescale: [1.0, 5.0, 5.0],
                angular_timescale: [2.0, 2.0, 0.3],
                linear_decay: same(60.0),
                angular_decay: [0.3, 0.3, 1.0],
                linear_wind: [0.1, 0.1, 0.1],
                angular_wind: [0.01, 0.01, 0.0],
                hover_height: 5.0,
                hover_efficiency: 0.8,
                hover_timescale: 10.0,
                buoyancy: 1.0,
                linear_deflection_efficiency: 0.0,
                linear_deflection_timescale: 5.0,
                angular_deflection_efficiency: 0.0,
                angular_deflection_timescale: 5.0,
                attraction_efficiency: 0.5,
                attraction_timescale: 4.0,
                banking_efficiency: 0.05,
                inverted_banking: 1.0,
                banking_mix: 0.5,
                banking_timescale: 5.0,
                disable_above: 0.0,
                disable_after: 0.0,
                flags: 0,
            },
        }
    }

    #[cfg(test)]
    fn state_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + 4 + 4 + 4 + FLOATS * 4 + VECS * 12 + 16);
        out.push(u8::from(self.behaviour == VehicleBehaviour::InWorldz));
        out.push(u8::from(self.presets == VehiclePresetSet::Legacy));
        out.extend_from_slice(&self.type_code.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&self.ground_gravity_factor.to_le_bytes());
        for word in self.floats {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for row in self.vecs {
            for word in row {
                out.extend_from_slice(&word.to_le_bytes());
            }
        }
        for word in self.reference {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out
    }
}

fn documented_row(kind: Kind) -> Option<Documented> {
    let same = |value: f32| [value, value, value];
    let row = match kind {
        Kind::Sled => Documented {
            linear_friction: [30.0, 1.0, 1000.0],
            angular_friction: same(1000.0),
            linear_motor_timescale: 1000.0,
            linear_motor_decay: 120.0,
            angular_motor_timescale: 1000.0,
            angular_motor_decay: 120.0,
            hover_height: 0.0,
            hover_efficiency: 1.0,
            hover_timescale: 1000.0,
            buoyancy: 0.0,
            linear_deflection_efficiency: 1.0,
            linear_deflection_timescale: 1.0,
            angular_deflection_efficiency: 0.0,
            angular_deflection_timescale: 10.0,
            attraction_efficiency: 1.0,
            attraction_timescale: 1000.0,
            banking_efficiency: 0.0,
            banking_mix: 1.0,
            banking_timescale: 10.0,
            flags: NO_DEFLECTION_UP | LIMIT_ROLL_ONLY | LIMIT_MOTOR_UP,
        },
        Kind::Car => Documented {
            linear_friction: [100.0, 2.0, 1000.0],
            angular_friction: same(1000.0),
            linear_motor_timescale: 1.0,
            linear_motor_decay: 60.0,
            angular_motor_timescale: 1.0,
            angular_motor_decay: 0.8,
            hover_height: 0.0,
            hover_efficiency: 0.0,
            hover_timescale: 1000.0,
            buoyancy: 0.0,
            linear_deflection_efficiency: 1.0,
            linear_deflection_timescale: 2.0,
            angular_deflection_efficiency: 0.0,
            angular_deflection_timescale: 10.0,
            attraction_efficiency: 1.0,
            attraction_timescale: 10.0,
            banking_efficiency: -0.2,
            banking_mix: 1.0,
            banking_timescale: 1.0,
            flags: NO_DEFLECTION_UP | LIMIT_ROLL_ONLY | HOVER_UP_ONLY | LIMIT_MOTOR_UP,
        },
        Kind::Boat => Documented {
            linear_friction: [10.0, 3.0, 2.0],
            angular_friction: same(10.0),
            linear_motor_timescale: 5.0,
            linear_motor_decay: 60.0,
            angular_motor_timescale: 4.0,
            angular_motor_decay: 4.0,
            hover_height: 0.0,
            hover_efficiency: 0.5,
            hover_timescale: 2.0,
            buoyancy: 1.0,
            linear_deflection_efficiency: 0.5,
            linear_deflection_timescale: 3.0,
            angular_deflection_efficiency: 0.5,
            angular_deflection_timescale: 5.0,
            attraction_efficiency: 0.5,
            attraction_timescale: 5.0,
            banking_efficiency: -0.3,
            banking_mix: 0.8,
            banking_timescale: 1.0,
            flags: NO_DEFLECTION_UP | HOVER_WATER_ONLY | HOVER_UP_ONLY | LIMIT_MOTOR_UP,
        },
        Kind::Airplane => Documented {
            linear_friction: [200.0, 10.0, 5.0],
            angular_friction: same(20.0),
            linear_motor_timescale: 2.0,
            linear_motor_decay: 60.0,
            angular_motor_timescale: 4.0,
            angular_motor_decay: 8.0,
            hover_height: 0.0,
            hover_efficiency: 0.5,
            hover_timescale: 1000.0,
            buoyancy: 0.0,
            linear_deflection_efficiency: 0.5,
            linear_deflection_timescale: 0.5,
            angular_deflection_efficiency: 1.0,
            angular_deflection_timescale: 2.0,
            attraction_efficiency: 0.9,
            attraction_timescale: 2.0,
            banking_efficiency: 1.0,
            banking_mix: 0.7,
            banking_timescale: 2.0,
            flags: LIMIT_ROLL_ONLY,
        },
        Kind::Balloon => Documented {
            linear_friction: same(5.0),
            angular_friction: same(10.0),
            linear_motor_timescale: 5.0,
            linear_motor_decay: 60.0,
            angular_motor_timescale: 6.0,
            angular_motor_decay: 10.0,
            hover_height: 5.0,
            hover_efficiency: 0.8,
            hover_timescale: 10.0,
            buoyancy: 1.0,
            linear_deflection_efficiency: 0.0,
            linear_deflection_timescale: 5.0,
            angular_deflection_efficiency: 0.0,
            angular_deflection_timescale: 5.0,
            attraction_efficiency: 1.0,
            attraction_timescale: 1000.0,
            banking_efficiency: 0.0,
            banking_mix: 0.7,
            banking_timescale: 5.0,
            flags: 0,
        },
        Kind::None | Kind::Motorcycle | Kind::Sailboat => return None,
    };
    Some(row)
}

pub(crate) fn kind_of(code: i32) -> Kind {
    match code {
        0 => Kind::None,
        1 => Kind::Sled,
        2 => Kind::Car,
        3 => Kind::Boat,
        4 => Kind::Airplane,
        5 => Kind::Balloon,
        10_001 => Kind::Sailboat,
        10_002 => Kind::Motorcycle,
        _ => Kind::None,
    }
}

pub(crate) fn code_of(kind: Kind) -> i32 {
    match kind {
        Kind::None => 0,
        Kind::Sled => 1,
        Kind::Car => 2,
        Kind::Boat => 3,
        Kind::Airplane => 4,
        Kind::Balloon => 5,
        Kind::Sailboat => 10_001,
        Kind::Motorcycle => 10_002,
    }
}

/// `Math.Max(min, Math.Min(value, max))`. Equal signed zeros take the
/// non-negative zero from `Max` and the negative zero from `Min`.
fn clamp_f(value: f32, min: f32, max: f32) -> f32 {
    dotnet_max(min, dotnet_min(value, max))
}

fn dotnet_min(left: f32, right: f32) -> f32 {
    if left < right {
        left
    } else if right < left {
        right
    } else if left.to_bits() == 0x8000_0000 || right.to_bits() == 0x8000_0000 {
        -0.0
    } else {
        left
    }
}

fn dotnet_max(left: f32, right: f32) -> f32 {
    if left > right {
        left
    } else if right > left {
        right
    } else if left.to_bits() == 0 || right.to_bits() == 0 {
        0.0
    } else {
        left
    }
}

fn held_times(value: [f32; 3], shortest: f32, longest: f32) -> [f32; 3] {
    [
        clamp_f(value[0], shortest, longest),
        clamp_f(value[1], shortest, longest),
        clamp_f(value[2], shortest, longest),
    ]
}

pub(crate) fn held_linear(value: [f32; 3], cap: f32) -> [f32; 3] {
    [
        clamp_f(value[0], -cap, cap),
        clamp_f(value[1], -cap, cap),
        clamp_f(value[2], -cap, cap),
    ]
}

pub(crate) fn held_angular(inworldz: bool, value: [f32; 3], cap: f32) -> [f32; 3] {
    if inworldz {
        return [
            clamp_f(value[0], -cap, cap),
            clamp_f(value[1], -cap, cap),
            clamp_f(value[2], -cap, cap),
        ];
    }
    let length = f64::from(value[0]) * f64::from(value[0])
        + f64::from(value[1]) * f64::from(value[1])
        + f64::from(value[2]) * f64::from(value[2]);
    let length = length.sqrt();
    if length.partial_cmp(&f64::from(cap)) != Some(std::cmp::Ordering::Greater) {
        return value;
    }
    let scale = (f64::from(cap) / length) as f32;
    [value[0] * scale, value[1] * scale, value[2] * scale]
}

fn held_wind(value: [f32; 3]) -> [f32; 3] {
    [
        clamp_f(value[0], -MAX_WIND, MAX_WIND),
        clamp_f(value[1], -MAX_WIND, MAX_WIND),
        clamp_f(value[2], -MAX_WIND, MAX_WIND),
    ]
}

fn from_script_flags(script: i32) -> i32 {
    let mask = 0xFFFF | !0x003F_FFFF;
    let mut flags = script & mask;
    if (script & 0x1_0000) != 0 {
        flags |= REACT_TO_CURRENTS;
    }
    if (script & 0x2_0000) != 0 {
        flags |= REACT_TO_WIND;
    }
    if (script & 0x4_0000) != 0 {
        flags |= LIMIT_MOTOR_DOWN;
    }
    if (script & 0x8_0000) != 0 {
        flags |= TORQUE_WORLD_Z;
    }
    if (script & 0x10_0000) != 0 {
        flags |= MOUSE_POINT_STEER;
    }
    if (script & 0x20_0000) != 0 {
        flags |= MOUSE_POINT_BANK;
    }
    flags
}

fn normalize_quat(value: [f32; 4]) -> [f32; 4] {
    const MAG_THRESHOLD: f32 = 0.0000001;
    let sum = value[0] * value[0] + value[1] * value[1] + value[2] * value[2] + value[3] * value[3];
    let mag = f64::from(sum).sqrt() as f32;
    // Each component is divided by the magnitude. A shared reciprocal differs by one ulp.
    if mag > MAG_THRESHOLD {
        [
            value[0] / mag,
            value[1] / mag,
            value[2] / mag,
            value[3] / mag,
        ]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn pi_f() -> f32 {
    std::f64::consts::PI as f32
}

fn threshold_mouselook() -> f32 {
    (std::f64::consts::PI / 32.0) as f32
}

fn threshold_bank() -> f32 {
    (std::f64::consts::PI / 128.0) as f32
}

#[cfg(test)]
mod tests {
    use super::{
        F_ANG_DEF_EFF, F_BANK_EFF, F_BUOY, F_DISABLE_ABOVE, F_HOVER_EFF, F_HOVER_TS, F_MOUSE_AZ,
        V_ANG_DIR, V_LIN_DECAY, V_LIN_DIR, V_LIN_FRIC, V_LIN_OFF, V_LIN_TS, V_LIN_WIND,
        VehicleLimits, VehicleParams,
    };
    use crate::jolt_config::{VehicleBehaviour, VehiclePresetSet};
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;

    #[test]
    fn vehicle_params_match_the_pinned_controller() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/vehicle/params.txt");
        let text = std::fs::read_to_string(&path).expect("vehicle fixture");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("byte_order little-endian\n"));
        assert!(text.contains("simulated false\n"));
        assert!(text.contains("ground 3F800000\n"));
        assert!(text.contains("source VehicleController.cs"));
        assert!(text.contains("law HalcyonVehicleLaws.MaxWindEfficiency\n"));

        let mut cases = Vec::new();
        let mut shows = Vec::new();
        let mut digest = String::new();
        let mut name = String::new();
        let mut op = String::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("case ") {
                name = rest.to_string();
                op.clear();
            } else if let Some(rest) = line.strip_prefix("op ") {
                op = rest.to_string();
            } else if let Some(rest) = line.strip_prefix("state ") {
                cases.push((name.clone(), op.clone(), rest.to_string()));
            } else if let Some(rest) = line.strip_prefix("show ") {
                shows.push(rest.to_string());
            } else if let Some(rest) = line.strip_prefix("digest ") {
                digest = rest.to_string();
            }
        }
        assert!(cases.len() >= 18, "presets");
        assert!(!digest.is_empty());

        let mut all = Sha256::new();
        for (case_name, operation, state) in &cases {
            let store = apply(operation);
            let bytes = store.state_bytes();
            all.update(&bytes);
            assert_eq!(sha_hex(&bytes), *state, "{case_name}");
            assert_eq!(
                store.ground_gravity_factor().to_bits(),
                0x3F80_0000,
                "{case_name}"
            );
        }
        assert_eq!(hex_bytes(all.finalize().as_slice()), digest);

        for show in &shows {
            let mut parts = show.splitn(3, ' ');
            let case_name = parts.next().expect("show case");
            let field = parts.next().expect("show field");
            let bits = parts.next().expect("show bits");
            let operation = cases
                .iter()
                .find(|(name, _, _)| name == case_name)
                .unwrap_or_else(|| panic!("missing {case_name}"))
                .1
                .as_str();
            assert_eq!(
                field_bits(&apply(operation), field),
                bits,
                "{case_name} {field}"
            );
        }

        let boat = apply("preset documented inworldz 3");
        assert_eq!(bits1(boat.float_at(F_BUOY)), "3F800000");
        assert_eq!(format!("{:08X}", boat.flags()), "00000065");
        assert_eq!(bits1(boat.float_at(F_HOVER_TS)), "40000000");
        let balloon_iw = apply("preset documented inworldz 5");
        assert_eq!(format!("{:08X}", balloon_iw.flags()), "00100000");
        let balloon_sl = apply("preset documented secondlife 5");
        assert_eq!(format!("{:08X}", balloon_sl.flags()), "00000000");
        assert_eq!(
            bits1(apply("preset documented inworldz 10001").float_at(F_BUOY)),
            "00000000"
        );
        assert_eq!(
            bits1(apply("preset documented secondlife 10001").float_at(F_BUOY)),
            "3F800000"
        );
        assert_eq!(
            bits3(apply("preset documented inworldz 2").vector_at(V_LIN_FRIC)),
            "42C80000 40000000 447A0000"
        );
        assert_eq!(
            bits3(apply("preset legacy inworldz 2").vector_at(V_LIN_FRIC)),
            "42C80000 3DCCCCCD 41200000"
        );
        assert_eq!(
            bits1(apply("preset documented inworldz 1").float_at(F_HOVER_TS)),
            "447A0000"
        );
        assert_eq!(
            bits1(apply("preset documented inworldz 4").float_at(F_BANK_EFF)),
            "3F800000"
        );
        assert_eq!(
            format!("{:08X}", apply("preset documented inworldz 4").flags()),
            "00000002"
        );
    }

    fn apply(op: &str) -> VehicleParams {
        let parts: Vec<&str> = op.split_whitespace().collect();
        let presets = match parts[1] {
            "documented" => VehiclePresetSet::Documented,
            "legacy" => VehiclePresetSet::Legacy,
            other => panic!("preset {other}"),
        };
        let behaviour = match parts[2] {
            "inworldz" => VehicleBehaviour::InWorldz,
            "secondlife" => VehicleBehaviour::SecondLife,
            other => panic!("behaviour {other}"),
        };
        let type_code: i32 = parts[3].parse().expect("type");
        let mut store = VehicleParams::new(presets, behaviour, 1.0, VehicleLimits::default());
        match parts[0] {
            "fresh" => {}
            "preset" => store.set_type(type_code),
            "float" => {
                store.set_type(type_code);
                store.set_float(parts[4].parse().expect("param"), word(parts[5]));
            }
            "vector" => {
                store.set_type(type_code);
                store.set_vector(
                    parts[4].parse().expect("param"),
                    [word(parts[5]), word(parts[6]), word(parts[7])],
                );
            }
            "rotation" => {
                store.set_type(type_code);
                store.set_rotation(
                    parts[4].parse().expect("param"),
                    [
                        word(parts[5]),
                        word(parts[6]),
                        word(parts[7]),
                        word(parts[8]),
                    ],
                );
            }
            "flags" => {
                store.set_type(type_code);
                let script: i32 = parts[4].parse().expect("flags");
                store.set_flags(script, parts[5] == "remove");
            }
            "cap" => {
                let mut limits = VehicleLimits::default();
                let mut index = 4;
                while index < parts.len() {
                    match parts[index] {
                        "maxlinear" => {
                            limits.max_linear_speed = parts[index + 1].parse().expect("linear");
                            index += 2;
                        }
                        "maxdecay" => {
                            limits.max_decay_timescale = parts[index + 1].parse().expect("decay");
                            index += 2;
                        }
                        "decayset" => {
                            limits.max_decay_timescale_set = true;
                            index += 1;
                        }
                        "vector" => {
                            store.limits = limits;
                            store.set_type(type_code);
                            store.set_vector(
                                parts[index + 1].parse().expect("param"),
                                [
                                    word(parts[index + 2]),
                                    word(parts[index + 3]),
                                    word(parts[index + 4]),
                                ],
                            );
                            break;
                        }
                        "float" => {
                            store.limits = limits;
                            store.set_type(type_code);
                            store.set_float(
                                parts[index + 1].parse().expect("param"),
                                word(parts[index + 2]),
                            );
                            break;
                        }
                        other => panic!("cap {other}"),
                    }
                }
            }
            other => panic!("op {other}"),
        }
        store
    }

    fn field_bits(store: &VehicleParams, field: &str) -> String {
        match field {
            "type" => store.type_code().to_string(),
            "flags" => format!("{:08X}", store.flags()),
            "buoyancy" => bits1(store.float_at(F_BUOY)),
            "hover_timescale" => bits1(store.float_at(F_HOVER_TS)),
            "hover_efficiency" => bits1(store.float_at(F_HOVER_EFF)),
            "banking_efficiency" => bits1(store.float_at(F_BANK_EFF)),
            "mouselook_azimuth" => bits1(store.float_at(F_MOUSE_AZ)),
            "disable_above" => bits1(store.float_at(F_DISABLE_ABOVE)),
            "linear_friction" => bits3(store.vector_at(V_LIN_FRIC)),
            "linear_decay" => bits3(store.vector_at(V_LIN_DECAY)),
            "angular_motor" => bits3(store.vector_at(V_ANG_DIR)),
            "linear_timescale" => bits3(store.vector_at(V_LIN_TS)),
            "wind" => bits3(store.vector_at(V_LIN_WIND)),
            "linear_offset" => bits3(store.vector_at(V_LIN_OFF)),
            "linear_motor" => bits3(store.vector_at(V_LIN_DIR)),
            "angular_efficiency" => bits1(store.float_at(F_ANG_DEF_EFF)),
            "reference" => bits4(store.reference_frame()),
            other => panic!("field {other}"),
        }
    }

    fn word(bits: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(bits, 16).expect("bits"))
    }

    fn bits1(value: f32) -> String {
        format!("{:08X}", value.to_bits())
    }

    fn bits3(value: [f32; 3]) -> String {
        format!(
            "{} {} {}",
            bits1(value[0]),
            bits1(value[1]),
            bits1(value[2])
        )
    }

    fn bits4(value: [f32; 4]) -> String {
        format!(
            "{} {} {} {}",
            bits1(value[0]),
            bits1(value[1]),
            bits1(value[2]),
            bits1(value[3])
        )
    }

    fn sha_hex(bytes: &[u8]) -> String {
        hex_bytes(Sha256::digest(bytes).as_slice())
    }

    fn hex_bytes(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut text, byte| {
            text.push_str(&format!("{byte:02X}"));
            text
        })
    }
}

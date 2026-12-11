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
// Those quotations are not copied. The documented values below are the code
// in VehicleController.cs and HalcyonVehicleLaws.cs.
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
// Cite VehicleController.cs 1-65 and HalcyonVehicleLaws.cs 1-33. The full
// Halcyon terms are also in licenses/Halcyon.txt. The OpenSimulator terms are
// in licenses/OpenSimulator-BSD-3-Clause.txt.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/HalcyonVehicleLaws.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleLimits.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleSettings.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! The laws of the InWorldz Halcyon vehicle code, the internal limits they
//! read, and the per-region settings that hold a script's parameters.
//!
//! `HalcyonVehicleLaws.cs` is the stepwise motor ramp, the linear motor, the
//! angular motor's clamp against the vertical attractor, the vertical
//! attractor's push and damping, the angular deflection push, the wind laws,
//! the hover law, the banking turn motor, the boat ground-drag probes and the
//! motor-height clock, each a per-step formula. `VehicleLimits.cs` is the
//! constants they and the controller read. `VehicleSettings.cs` is the
//! per-region settings every controller in a region shares.
//!
//! The vehicle type the laws read (`VehicleType`, VehicleProperties.cs
//! 139-151) is `vehicle_params::Kind`, which P3.19 already ports.
//!
//! The port skips the dead helpers the pin never calls:
//! `HalcyonVehicleLaws.UpwardMotorChange` (the controller inlines the same
//! gravity check at VehicleController.cs 2924-2933) and the controller's
//! `QuatToEuler`, `QuatToAngle`, `RotBetween` and `AngleBetween` (the laws
//! carry their own `Rot2Euler`, `RotBetween` and `AngleBetween`).

use crate::jolt_config::{VehicleBehaviour, VehiclePresetSet};
use crate::vehicle_math::{self as om, Quat, Vec3, ZERO};
use crate::vehicle_params::{Kind, VehicleLimits};

/// `VehicleController.HalcyonStep`: Halcyon's physics step, 15 ms, over which
/// its per-step constants were tuned.
pub const HALCYON_STEP: f64 = 0.015;

// ---- VehicleLimits.cs: the internal limits ----

pub const MIN_PHYSICS_TIMESTEP: f32 = 0.0156;
pub const MIN_PHYSICS_FORCE: f32 = 0.001;
pub const THRESHOLD_LINEAR_MOTOR_DELTA_V: f32 = 0.005;
pub const THRESHOLD_ANGULAR_MOTOR_DELTA_V: f32 = (std::f64::consts::PI / 512.0) as f32;
pub const THRESHOLD_DEFLECTION_SPEED: f32 = 0.2;
pub const THRESHOLD_DEFLECTION_ANGLE: f32 = (std::f64::consts::PI / 64.0) as f32;
pub const THRESHOLD_STICTION_FACTOR: f32 = 0.002;
pub const THRESHOLD_ANGULAR_MOTOR_ENGAGED: f32 = 0.9;
pub const THRESHOLD_LINEAR_MOTOR_ENGAGED: f32 = 1.0;
pub const THRESHOLD_LINEAR_MOTOR_UNSTUCK: f32 = 0.025;
pub const THRESHOLD_ATTRACTOR_ANGLE: f32 = (std::f64::consts::PI / 256.0) as f32;
pub const THRESHOLD_OVERTURN_ANGLE: f32 = (std::f64::consts::PI * 0.60) as f32;
pub const THRESHOLD_DELAY_FUBAR: f32 = 0.06;
pub const THRESHOLD_BANK_ANGLE: f32 = (std::f64::consts::PI / 128.0) as f32;
pub const THRESHOLD_MOUSELOOK_ANGLE: f32 = (std::f64::consts::PI / 32.0) as f32;
pub const THRESHOLD_INVERSE_CROSSOVER: f32 = -2.010203;
pub const MAX_LEGACY_LINEAR_VELOCITY: f32 = 30.0;
pub const MAX_LEGACY_ANGULAR_VELOCITY: f32 = std::f64::consts::PI as f32;
pub const MAX_LINEAR_VELOCITY: f32 = 200.0;
pub const MAX_LINEAR_OFFSET: f32 = 100.0;
pub const MAX_ANGULAR_VELOCITY: f32 = (std::f64::consts::PI * 4.0) as f32;
pub const MAX_DECAY_TIMESTEP_SCALE: f32 = 120.0;
pub const MAX_ATTRACT_TIMESTEP_SCALE: f32 = 500.0;
pub const MAX_HOVER_TIMESTEP_SCALE: f32 = 300.0;
pub const MAX_TIMESTEP_SCALE: f32 = 1000.0;
pub const MAX_GROUND_PENETRATION: f32 = -0.5;
pub const MIN_REGION_HEIGHT: f32 = -128.0;
pub const MAX_REGION_HEIGHT: f32 = 10000.0;
pub const MAX_ATTRACT_DORMANCY: f32 = 1.5;
pub const ANGULAR_LIMITER_FLOOR: f32 = 0.1;
pub const ANGULAR_LIMITER_TIMESTEP_BIAS: f32 = 0.001;
pub const ANGULAR_LIMITER_EFFICIENCY_BIAS: f32 = 0.00001;

// ---- HalcyonVehicleLaws.cs: the laws ----

/// Halcyon steps between two down ray casts of the motor-height rule.
pub const MOTOR_HEIGHT_RAY_INTERVAL: i32 = 8;

/// The time between two down ray casts of the motor-height rule: eight of
/// Halcyon's steps, 0.12 s, kept in time rather than counted in frames.
pub const MOTOR_HEIGHT_RAY_SECONDS: f64 = MOTOR_HEIGHT_RAY_INTERVAL as f64 * HALCYON_STEP;

/// A vehicle slower than this (m/s) has the motor-height rule off.
pub const MOTOR_HEIGHT_MIN_SPEED: f32 = 0.5;

/// The smallest hover timescale Halcyon's hover acts at; below it the actor is
/// left alone and its gravity is back on.
pub const HOVER_MIN_TIMESTEP_SCALE: f32 = 0.03;

/// The decay clock that switches a linear motor off.
pub const MOTOR_OFF_CLOCK: f32 = MAX_DECAY_TIMESTEP_SCALE * 10.0;

const AT_HOVER_HEIGHT_TOLERANCE: f32 = 0.05;
const MIN_HOVER_DAMPING_VELOCITY_BEFORE_ZEROING: f32 = 0.01;
const HOVER_DAMPING_MULTIPLIER: f32 = 2.0;
const MIN_PHYSX_FORCE: f32 = 0.001;

/// `VehicleMath.PosNeg`: `-1` if negative, `+1` if zero or positive.
#[must_use]
pub fn pos_neg(value: f32) -> i32 {
    let sign = om::sign(value);
    if sign == 0 { 1 } else { sign }
}

/// The motor-height rule's clock: while the last measured height above what is
/// below the vehicle is more than `limit` the time it has been so grows by
/// `elapsed` times [`MOTOR_HEIGHT_RAY_INTERVAL`], and the motors are off once
/// that reaches `after`; at or under the limit the clock is cleared and the
/// motors are on. As in Halcyon, the clock adds eight steps' time on every
/// step, though the height is measured once in eight steps, so it runs eight
/// times fast.
pub fn motors_off_above_height(
    height: f32,
    limit: f32,
    after: f32,
    elapsed: f32,
    time_above: &mut f32,
) -> bool {
    if height > limit {
        *time_above += elapsed * MOTOR_HEIGHT_RAY_INTERVAL as f32;
        return *time_above >= after;
    }
    *time_above = 0.0;
    false
}

/// The wind's push on a vehicle's linear velocity over one step of `h`
/// seconds, in the vehicle's own frame. On each axis the push stops once the
/// vehicle is moving the way the wind blows faster than the wind; what is left
/// is scaled axis by axis by `efficiency` and, when its length is under
/// [`MIN_PHYSICS_FORCE`], dropped.
#[must_use]
pub fn wind_linear_velocity_change(
    wind_local: Vec3,
    velocity_local: Vec3,
    efficiency: Vec3,
    h: f32,
) -> Vec3 {
    let push = [
        wind_taper(velocity_local[0], wind_local[0]) * efficiency[0],
        wind_taper(velocity_local[1], wind_local[1]) * efficiency[1],
        wind_taper(velocity_local[2], wind_local[2]) * efficiency[2],
    ];
    if om::len(push) >= MIN_PHYSICS_FORCE {
        om::mul(push, h)
    } else {
        ZERO
    }
}

/// The wind's push on a vehicle's angular velocity over one step of `h`
/// seconds, in the vehicle's own frame: a wind blowing along the vehicle's x
/// axis pitches it about y, and one along y rolls it about x. The same taper
/// acts against the vehicle's angular velocity, the push is scaled by
/// `efficiency` on x and y, and there is none about z.
#[must_use]
pub fn wind_angular_velocity_change(
    wind_local: Vec3,
    angular_velocity_local: Vec3,
    efficiency: Vec3,
    h: f32,
) -> Vec3 {
    let push = [
        wind_taper(angular_velocity_local[0], -wind_local[1]) * efficiency[0],
        wind_taper(angular_velocity_local[1], wind_local[0]) * efficiency[1],
        0.0,
    ];
    if om::len(push) >= MIN_PHYSICS_FORCE {
        om::mul(push, h)
    } else {
        ZERO
    }
}

/// The wind on one axis for a vehicle moving at `v` on it: none once the
/// vehicle moves the way the wind blows faster than the wind does. A vehicle
/// that is not moving on the axis is not moving the way the wind blows, so it
/// gets the wind from either side.
fn wind_taper(v: f32, wind: f32) -> f32 {
    if v != 0.0 && v * wind >= 0.0 && pos_neg(v) as f32 * (v - wind) > 0.0 {
        0.0
    } else {
        wind
    }
}

/// The share of a motor's effect left when its decay clock reads `time_index`
/// seconds: 1 while the clock is at or below zero, e^(-t / T) after, and 0
/// once that falls under [`THRESHOLD_STICTION_FACTOR`]. An infinite clock is 0.
#[must_use]
pub fn movement_exp_decay(time_index: f32, timescale: f32) -> f32 {
    if time_index <= 0.0 {
        return 1.0;
    }
    let mut factor = f64::powf(std::f64::consts::E, (-time_index / timescale) as f64) as f32;
    if factor < THRESHOLD_STICTION_FACTOR {
        factor = 0.0;
    }
    factor
}

/// The growth rate of a motor's velocity over one step, an exponential fit
/// between two velocity points in TAU time: from velocity `start_velocity`
/// toward `end_velocity` (the motor's direction) with `steps_per_timescale`
/// steps in the motor timescale, the velocity after the step is start (1 +
/// rate). Same signs: ln(|end| / |start|) / steps. From zero: ln(1 + |end|) /
/// steps. Toward zero: -ln(1 + |start|) / steps. Opposite signs: -ln(1 + |start -
/// end|) / steps while |start| is over 0.3, and below that the sentinel
/// [`THRESHOLD_INVERSE_CROSSOVER`] that makes the velocity cross over to
/// growing the other way.
#[must_use]
pub fn growth_rate(start_velocity: f32, end_velocity: f32, steps_per_timescale: f32) -> f32 {
    let mut svel = start_velocity;
    let mut evel = end_velocity;
    let elog = if svel * evel > 0.0 {
        evel = evel.abs();
        svel = svel.abs();
        ((evel / svel) as f64).ln() as f32
    } else if evel == 0.0 && svel == 0.0 {
        return 0.0;
    } else if evel == 0.0 {
        -((1.0 + f64::from(svel.abs())).ln() as f32)
    } else if svel == 0.0 {
        (1.0 + f64::from(evel.abs())).ln() as f32
    } else if svel.abs() > 0.3 {
        -(((1.0f32 + (svel - evel).abs()) as f64).ln() as f32)
    } else {
        return THRESHOLD_INVERSE_CROSSOVER;
    };
    elog / steps_per_timescale
}

/// InWorldz's linear motor for one step of `step` seconds, in the vehicle's
/// frame. On each axis the motor ramps the velocity toward its direction by
/// [`growth_rate`], from the velocity or the motor's target if that is further
/// along. A ramp that starts under 0.005 m/s starts at eight times that, the
/// speed is held to `max_speed`, and an axis with no direction and no target
/// keeps its velocity. The result is blended with the velocity by the motor's
/// grip, and the grip is dropped on an axis where the velocity is already past
/// the motor's, and on every axis while the motor is stalled against something
/// (`stalled`), which also ends the motor.
///
/// The ramp's timescale is held to at least the step (steps per timescale at
/// least 1). The caller moves the clock on by the step afterwards, and decides
/// what the change of velocity may do (motor limit flags, gravity, hover).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn linear_motor(
    step: f32,
    lastvel: Vec3,
    direction: Vec3,
    motor_timescale: Vec3,
    decay_timescale: Vec3,
    decay_index: &mut f32,
    target_velocity: &mut Vec3,
    max_speed: f32,
    stalled: &mut dyn FnMut() -> bool,
    target_on_undriven_axes: bool,
    driven_axes: Vec3,
) -> Vec3 {
    let last = lastvel;
    let dir = direction;
    let ts = motor_timescale;
    let mut decay = [
        movement_exp_decay(*decay_index, decay_timescale[0]),
        movement_exp_decay(*decay_index, decay_timescale[1]),
        movement_exp_decay(*decay_index, decay_timescale[2]),
    ];
    let mut target = *target_velocity;
    let driven = driven_axes;

    // If the decay hits maximum entropy no further computations are required.
    if decay[0] == 0.0 && decay[1] == 0.0 && decay[2] == 0.0 {
        *target_velocity = lastvel;
        return lastvel;
    }

    let mut newvel = [0.0f32; 3];
    let mut ramp = [0.0f32; 3];
    let share = om::dotnet_min_f(1.0, step / (HALCYON_STEP as f32));
    for i in 0..3 {
        let dirsign = pos_neg(dir[i]) as f32;

        // The target is used where the velocity is lower. Halcyon takes the
        // whole gap once per step of 15 ms on the motor's own axes; on an axis
        // the motor has no direction on a shorter step takes its share of the
        // gap, so the push over a second does not grow with the number of
        // steps.
        let mut adjvel = last[i];
        if dirsign * (target[i] - adjvel) >= 0.0
            && (dir[i] != 0.0 || target_on_undriven_axes || driven[i] != 0.0)
        {
            adjvel = if dir[i] != 0.0 || share >= 1.0 {
                target[i]
            } else {
                adjvel + (target[i] - adjvel) * share
            };
        }

        ramp[i] = growth_rate(adjvel, dir[i], om::dotnet_max_f(ts[i] / step, 1.0));
        newvel[i] = adjvel + adjvel * ramp[i];

        // At the crossover point, flip to indicate the velocity is growing.
        if ramp[i] == THRESHOLD_INVERSE_CROSSOVER {
            ramp[i] = -ramp[i];
        }

        // Avoid zero velocity stiction when the new velocity is increasing.
        if ramp[i] > 0.0 && dir[i] != 0.0 && newvel[i].abs() < THRESHOLD_LINEAR_MOTOR_DELTA_V {
            newvel[i] = dirsign * THRESHOLD_LINEAR_MOTOR_DELTA_V * 8.0;
        }

        // The new target: the new velocity while ramping toward zero, else
        // held to the direction.
        if dir[i] * newvel[i] < 0.0 || ramp[i] < 0.0 {
            target[i] = newvel[i];
        } else {
            target[i] = om::clamp(newvel[i], -dir[i].abs(), dir[i].abs());
        }

        newvel[i] = om::clamp(newvel[i], -max_speed, max_speed);

        // Release the motor when the target and the direction are zero.
        if target[i] == 0.0 && dir[i] == 0.0 {
            newvel[i] = last[i];
        }

        // If the velocity on the axis is already past the motor's (the motor
        // adds no power), use the velocity.
        if ramp[i] >= 0.0 && dirsign * (last[i] - newvel[i]) > 0.0 {
            decay[i] = 0.0;
        }
    }

    *target_velocity = target;

    // Accelerate the decay when stalled.
    if (decay[0] != 0.0 || decay[1] != 0.0 || decay[2] != 0.0) && stalled() {
        decay[0] = 0.0;
        decay[1] = 0.0;
        decay[2] = 0.0;
        *decay_index = MAX_DECAY_TIMESTEP_SCALE * 100.0;
        *target_velocity = ZERO;
    }

    // Apply the decay to each axis.
    [
        newvel[0] * decay[0] + last[0] * (1.0 - decay[0]),
        newvel[1] * decay[1] + last[1] * (1.0 - decay[1]),
        newvel[2] * decay[2] + last[2] * (1.0 - decay[2]),
    ]
}

/// InWorldz's clamp of the angular motor against the vertical attractor: it
/// acts on the roll and pitch velocities the motor is about to set while the
/// attractor is on. Velocities below the clamp point are left alone; above it
/// the excess is cut to the share ln(T + 0.06) / ln(500) of itself. The clamp
/// point is pi x 1.1 for a car or motorcycle, pi x 0.95 for a boat or sailboat,
/// pi x 0.8 for every other type, and it drops in proportion to the timescale
/// below 1 s.
#[must_use]
pub fn attractor_clamp(velocity: f32, kind: Kind, attraction_timescale: f32) -> f32 {
    let mut velclamp = if kind == Kind::Car || kind == Kind::Motorcycle {
        (std::f64::consts::PI as f32) * 1.1
    } else if kind == Kind::Boat || kind == Kind::Sailboat {
        (std::f64::consts::PI as f32) * 0.95
    } else {
        (std::f64::consts::PI as f32) * 0.8
    };

    let mut vtimescale = attraction_timescale;
    if vtimescale < 1.0 {
        velclamp *= vtimescale;
        vtimescale = 1.0;
    }

    let voverthrust =
        ((vtimescale as f64 + 0.06).ln() / f64::from(MAX_ATTRACT_TIMESTEP_SCALE).ln()) as f32;

    let mut vvel = om::clamp(velocity, -velclamp, velclamp);
    if velocity != vvel {
        vvel = vvel + (velocity - vvel) * voverthrust;
    }
    vvel
}

/// The restoring push of InWorldz's vertical attractor over one step: a change
/// of angular velocity about the vehicle's x axis (roll) and y axis (pitch) of
/// (-yAxisZ, xAxisZ) x pi e^(3 efficiency) x strength x h / T, where yAxisZ and
/// xAxisZ are the world z components of the vehicle's y and x axes, T the
/// vertical attraction timescale held to at least the step, and strength the
/// cars' and boats' stronger righting and its escalation. `pitch_share` scales
/// the pitch part.
#[must_use]
pub fn attractor_push(
    y_axis_z: f32,
    x_axis_z: f32,
    efficiency: f32,
    timescale: f32,
    step: f32,
    strength: f32,
    pitch_share: f32,
) -> (f32, f32) {
    let t = om::dotnet_max_f(timescale, step);
    let baseline = ((std::f64::consts::PI * f64::powf(std::f64::consts::E, efficiency as f64 * 3.0))
        as f32)
        * strength
        * step
        / t;
    (-y_axis_z * baseline, x_axis_z * baseline * pitch_share)
}

/// The share of the roll and pitch angular velocity InWorldz's vertical
/// attractor takes away each step: e^(efficiency / e) - 1, held between 0 and 1.
#[must_use]
pub fn attractor_damping_share(efficiency: f32) -> f32 {
    om::clamp(
        (f64::powf(std::f64::consts::E, efficiency as f64 / std::f64::consts::E) - 1.0) as f32,
        0.0,
        1.0,
    )
}

/// The angular deflection push of one step: a change of angular velocity
/// speedShare x pi x (h / T) x efficiency x ln(1 + angle) along the direction
/// of the Euler angles of the rotation from the nose to the velocity, less a
/// damping term, the angular velocity x (h / T) x efficiency x ln(1 + pi -
/// angle) / ln(1 + pi), within pi / 64 of aligned. Zero below the deflection
/// speed, and at a timescale of 1000 s or more (off).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn angular_deflection_push(
    rotation: Quat,
    world_linear_velocity: Vec3,
    local_linear_velocity: Vec3,
    world_angular_velocity: Vec3,
    deflection_timescale: f32,
    efficiency: f32,
    step: f32,
    reference_speed: f32,
) -> Vec3 {
    if world_linear_velocity[0].abs() < THRESHOLD_DEFLECTION_SPEED
        && world_linear_velocity[1].abs() < THRESHOLD_DEFLECTION_SPEED
        && world_linear_velocity[2].abs() < THRESHOLD_DEFLECTION_SPEED
    {
        return ZERO;
    }

    let timescale = om::dotnet_max_f(deflection_timescale, step);
    if timescale >= MAX_TIMESTEP_SCALE {
        return ZERO;
    }

    let timepct = step / timescale;
    let speed = om::clamp(om::len(local_linear_velocity), 0.0, reference_speed);
    let speedpct = speed / reference_speed;

    // The rotation between the end of the vehicle that leads and the direction
    // of motion: the tail leads when the vehicle backs, so the angle is the one
    // InWorldz uses and the rotation turns the tail toward the velocity.
    let mut ahead = om::mul_quat(om::UNIT_X, rotation);
    if local_linear_velocity[0] < 0.0 {
        ahead = om::neg(ahead);
    }
    let tween = rot_between(ahead, om::normalize(world_linear_velocity));
    let angle = angle_between(tween, om::IDENTITY);
    let mut vtwix = rot2_euler(tween);

    let mut v = om::normalize(vtwix);
    v = om::mul(v, speedpct);
    v = om::mul(v, std::f64::consts::PI as f32);
    v = om::mul(v, timepct);
    v = om::mul(v, efficiency);
    v = om::mul(v, ((1.0 + f64::from(angle)).ln()) as f32);
    vtwix = v;

    // Damping: most of it occurs closest to the target angle but releases at
    // the sweet spot.
    let mut remvel = ZERO;
    if angle < THRESHOLD_DEFLECTION_ANGLE {
        let log_share = ((1.0 + std::f64::consts::PI - f64::from(angle)).ln()
            / (1.0 + std::f64::consts::PI).ln()) as f32;
        let mut r = world_angular_velocity;
        r = om::mul(r, timepct);
        r = om::mul(r, efficiency);
        r = om::mul(r, log_share);
        remvel = r;
    }

    om::sub(vtwix, remvel)
}

/// The angle between two rotations.
#[must_use]
pub fn angle_between(a: Quat, b: Quat) -> f32 {
    let aa = f64::from(((a[0] * a[0] + a[1] * a[1]) + a[2] * a[2]) + a[3] * a[3]);
    let bb = f64::from(((b[0] * b[0] + b[1] * b[1]) + b[2] * b[2]) + b[3] * b[3]);
    let aabb = aa * bb;
    if aabb == 0.0 {
        return 0.0;
    }

    let ab = f64::from(((a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]) + a[3] * b[3]);
    let quotient = (ab * ab) / aabb;
    if quotient >= 1.0 {
        return 0.0;
    }

    (2.0 * quotient - 1.0).acos() as f32
}

/// The rotation from one direction to another; the identity where it is
/// undefined.
#[must_use]
pub fn rot_between(a: Vec3, b: Vec3) -> Quat {
    let dot_product = f64::from(om::dot(a, b));
    let cross_product = om::cross(a, b);
    let mag_product = f64::from(om::len(a) * om::len(b));
    let angle = (dot_product / mag_product).acos();
    let axis = om::normalize(cross_product);
    let s = (angle / 2.0).sin();

    let x = f64::from(axis[0]) * s;
    let y = f64::from(axis[1]) * s;
    let z = f64::from(axis[2]) * s;
    let w = (angle / 2.0).cos();

    if x.is_nan() || y.is_nan() || z.is_nan() || w.is_nan() {
        return om::IDENTITY;
    }

    om::quat_normalize([x as f32, y as f32, z as f32, w as f32])
}

/// The Euler angles of a rotation, as llRot2Euler gives them.
#[must_use]
pub fn rot2_euler(r: Quat) -> Vec3 {
    let mut v = om::mul_quat(om::UNIT_Z, r);
    let m = f64::from(om::len(v));
    if m == 0.0 {
        return ZERO;
    }
    let mut x = f64::from(-v[1]).atan2(f64::from(v[2]));
    let sin = f64::from(v[0]) / m;
    if sin < -0.999999 || sin > 0.999999 {
        x = 0.0; // Force X rotation to 0 at the singularities.
    }
    let y = sin.asin();
    // Rotate X axis unit vector by r and unwind the X and Y rotations leaving
    // only the Z rotation.
    let qx = [
        ((-x / 2.0).sin() as f32),
        0.0,
        0.0,
        ((-x / 2.0).cos() as f32),
    ];
    let qy = [
        0.0,
        ((-y / 2.0).sin() as f32),
        0.0,
        ((-y / 2.0).cos() as f32),
    ];
    v = om::mul_quat(om::UNIT_X, om::quat_mul(om::quat_mul(r, qx), qy));
    let z = f64::from(v[1]).atan2(f64::from(v[0]));

    [x as f32, y as f32, z as f32]
}

/// The tilt the InWorldz vertical attractor reads: the rotation angle of the
/// Euler roll and pitch of `rotation` with the yaw set to 0. For a pure roll or
/// a pure pitch it is the angle between the z axis and up; rolled and pitched
/// together it is a little larger.
#[must_use]
pub fn tilt_angle(rotation: Quat) -> f32 {
    let e = rot2_euler(rotation);
    // With the yaw 0 the rotation made of the Euler roll and pitch has w =
    // cos(roll/2) cos(pitch/2).
    let w = (f64::from(e[0]) / 2.0).cos() * (f64::from(e[1]) / 2.0).cos();
    (2.0 * w.clamp(-1.0, 1.0).acos()).abs() as f32
}

/// The change of vertical velocity Halcyon's hover makes in one of its steps.
/// Within 0.05 x efficiency of the height only the damping acts. Elsewhere: a
/// movement away from the target is cancelled; then, unless the hover only
/// pushes up and the vehicle is above its height (`push_down` false), a push of
/// diff / timescale x step and the damping. A force under 0.001 is taken as
/// 0.001 of its sign.
#[must_use]
pub fn hover_velocity_change(
    diff: f32,
    velocity: f32,
    timescale: f32,
    efficiency: f32,
    push_down: bool,
    step: f32,
) -> f32 {
    if diff.abs() < AT_HOVER_HEIGHT_TOLERANCE * efficiency {
        return hover_damping(velocity, efficiency, step);
    }

    let mut dv = 0.0f32;
    let mut zforce = velocity;
    if zforce.abs() < MIN_PHYSX_FORCE {
        zforce = om::sign(zforce) as f32 * MIN_PHYSX_FORCE;
    }
    if om::sign(velocity) != om::sign(diff) {
        dv += if efficiency > 0.75 {
            -zforce
        } else {
            -zforce * step
        };
    }

    if push_down || diff > 0.0 {
        zforce = diff * (1.0 / timescale) * step;
        if zforce.abs() < MIN_PHYSX_FORCE {
            zforce = om::sign(zforce) as f32 * MIN_PHYSX_FORCE;
        }
        dv += zforce;
        dv += hover_damping(velocity, efficiency, step);
    }
    dv
}

fn hover_damping(velocity: f32, efficiency: f32, step: f32) -> f32 {
    if velocity == 0.0 {
        return 0.0;
    }
    if velocity.abs() <= MIN_HOVER_DAMPING_VELOCITY_BEFORE_ZEROING * efficiency {
        return -velocity * efficiency;
    }
    -velocity * step * HOVER_DAMPING_MULTIPLIER * efficiency
}

/// The change of yaw rate (about the world's z) Halcyon's banking turn motor
/// makes in one of its steps: the motor ramps the turn toward `direction` (the
/// rate banking asks for, from the roll) by [`growth_rate`], from
/// `last_velocity`, or from the motor's `target` when that is further along.
/// With the angular motor engaged the turn is held to the legacy angular speed.
/// Where the turn is already faster than the new rate the motor adds nothing,
/// and while the linear motor is stalled it is cleared.
#[must_use]
pub fn banking_turn_change(
    last_velocity: f32,
    direction: f32,
    target: &mut f32,
    steps_per_timescale: f32,
    max_angular_speed: f32,
    angular_motor_engaged: bool,
    stalled: bool,
) -> f32 {
    let dirsign = pos_neg(direction) as f32;
    let mut adjvel = last_velocity;
    if dirsign * (*target - adjvel) > 0.0 {
        adjvel = *target;
    }

    let mut factor = growth_rate(adjvel, direction, steps_per_timescale);
    let mut newvel = adjvel + adjvel * factor;

    if angular_motor_engaged && newvel.abs() > MAX_LEGACY_ANGULAR_VELOCITY {
        newvel = MAX_LEGACY_ANGULAR_VELOCITY * pos_neg(newvel) as f32;
    }

    if factor == THRESHOLD_INVERSE_CROSSOVER {
        factor = -factor;
    }

    if factor > 0.0 && newvel.abs() < THRESHOLD_ANGULAR_MOTOR_DELTA_V {
        newvel = dirsign * THRESHOLD_ANGULAR_MOTOR_DELTA_V * 8.0;
    }

    if direction * newvel < 0.0 || factor < 0.0 {
        *target = newvel;
    } else {
        *target = om::clamp(newvel, -direction.abs(), direction.abs());
    }

    newvel = om::clamp(newvel, -max_angular_speed, max_angular_speed);

    if factor >= 0.0 && dirsign * (last_velocity - newvel) > 0.0 {
        newvel = last_velocity;
    }

    if stalled {
        *target = 0.0;
        newvel = last_velocity;
    }
    newvel - last_velocity
}

/// Whether the corner of a boat's hull that leads its motion is at or under the
/// ground: four probes, 90% of the box's half size out along the vehicle's x or
/// y axis and at 98% of its half height below the box's centre, rotated by the
/// vehicle's rotation; a probe counts when the vehicle moves along its side
/// faster than [`THRESHOLD_LINEAR_MOTOR_DELTA_V`] and the probe's bottom is not
/// above the terrain under the probe.
#[must_use]
pub fn boat_leading_edge_on_ground(
    local_velocity: Vec3,
    position: Vec3,
    rotation: Quat,
    center: Vec3,
    half_size: Vec3,
    ground_at: &dyn Fn(f32, f32) -> f32,
) -> bool {
    const T: f32 = THRESHOLD_LINEAR_MOTOR_DELTA_V;
    let dfwd = om::mul_quat([half_size[0] * 0.9, 0.0, -half_size[2] * 0.98], rotation);
    let dback = om::mul_quat([-half_size[0] * 0.9, 0.0, -half_size[2] * 0.98], rotation);
    let dleft = om::mul_quat([0.0, half_size[1] * 0.9, -half_size[2] * 0.98], rotation);
    let dright = om::mul_quat([0.0, -half_size[1] * 0.9, -half_size[2] * 0.98], rotation);
    let botfwd = position[2] + center[2] + dfwd[2];
    let botback = position[2] + center[2] + dback[2];
    let botleft = position[2] + center[2] + dleft[2];
    let botright = position[2] + center[2] + dright[2];
    (local_velocity[0] > T && botfwd <= ground_at(position[0] + dfwd[0], position[1] + dfwd[1]))
        || (local_velocity[0] < -T
            && botback <= ground_at(position[0] + dback[0], position[1] + dback[1]))
        || (local_velocity[1] > T
            && botleft <= ground_at(position[0] + dleft[0], position[1] + dleft[1]))
        || (local_velocity[1] < -T
            && botright <= ground_at(position[0] + dright[0], position[1] + dright[1]))
}

// ---- VehicleSettings.cs: the per-region settings ----

/// The per-region settings every vehicle controller in a region shares: the
/// preset set and the limits a script's vehicle parameters are held to. The
/// host builds one from its configuration when the region starts. Each default
/// is the value of the matching constant above, except the motor decay cap,
/// which is Second Life's documented 120 s, and the preset set, which is the
/// documented one.
#[derive(Clone, Debug)]
pub struct VehicleSettings {
    pub presets: VehiclePresetSet,
    /// Whose behaviour the vehicle code follows where Second Life's pages and
    /// the InWorldz Halcyon code differ.
    pub behaviour: VehicleBehaviour,
    /// Largest linear motor speed a script can set (m/s, each axis), and the cap
    /// on the motor's result.
    pub max_linear_speed: f32,
    /// The forward speed (m/s) at which dynamic banking and angular deflection
    /// reach full strength; their share is speed / this, at most 1.
    pub reference_speed: f32,
    /// Largest angular motor speed a script can set (rad/s, each axis), and the
    /// cap on the angular result.
    pub max_angular_speed: f32,
    /// The angular rate limiter's floor.
    pub angular_limiter_floor: f32,
    /// Shortest timescale a script can set (s).
    pub min_timescale: f32,
    /// Longest friction, motor or deflection timescale a script can set (s).
    pub max_timescale: f32,
    /// Longest motor decay timescale a script can set (s).
    pub max_decay_timescale: f32,
    /// True when the region's configuration sets `max_decay_timescale` itself.
    pub max_decay_timescale_set: bool,
    /// A hover timescale at or above this turns hover off (s); also the longest
    /// a script can set.
    pub max_hover_timescale: f32,
    /// A vertical attraction or banking timescale at or above this turns them
    /// off (s).
    pub max_attract_timescale: f32,
    /// Largest linear motor offset a script can set (m, each axis).
    pub max_motor_offset: f32,
    /// The range a script's hover height is held to (m).
    pub min_hover_height: f32,
    pub max_hover_height: f32,
    /// The sled's slope assist at full declination, as a share of gravity.
    pub sled_assist: f32,
    /// An override for the contact friction of every part of a vehicle body;
    /// None leaves each part its own material's friction.
    pub contact_friction: Option<f32>,
    /// The contact friction of every part of a sled. 0 by default.
    pub sled_contact_friction: f32,
    /// The rest speed (m/s) of the rest rule; 0 turns the rule off.
    pub rest_speed: f32,
    /// Under InWorldz, whether the linear motor's target rule also acts on an
    /// axis the motor has never had a direction on.
    pub motor_target_on_undriven_axes: bool,
    /// Whether a vehicle's step cuts the velocity spikes the engine's contacts
    /// put into it; None follows the behaviour.
    pub spike_mitigation: Option<bool>,
    // Enablement switches, useful for debugging specific features. All are true
    // by default.
    pub do_angular_deflection: bool,
    pub do_linear_deflection: bool,
    pub do_motors: bool,
    pub do_angular_friction: bool,
    pub do_linear_friction: bool,
    pub do_vertical_attractor: bool,
    pub do_banking: bool,
    // Debugging switches: all false by default. Stored for the region; no
    // vehicle code reads one.
    pub debug_print_params: bool,
    pub debug_timestep: bool,
    pub debug_spike_detection: bool,
    pub debug_vehicle_change: bool,
    pub debug_angular: bool,
    pub debug_banking: bool,
    pub debug_blended_z: bool,
    pub debug_linear: bool,
    pub debug_attractor: bool,
    pub debug_ray_cast: bool,
    pub debug_wind: bool,
    pub debug_angular_friction: bool,
    pub debug_linear_friction: bool,
    pub debug_angular_motor: bool,
    pub debug_linear_motor: bool,
    pub debug_deflection: bool,
    pub debug_region_change: bool,
}

impl Default for VehicleSettings {
    fn default() -> Self {
        Self {
            presets: VehiclePresetSet::Documented,
            behaviour: VehicleBehaviour::SecondLife,
            max_linear_speed: MAX_LINEAR_VELOCITY,
            reference_speed: MAX_LEGACY_LINEAR_VELOCITY,
            max_angular_speed: MAX_ANGULAR_VELOCITY,
            angular_limiter_floor: ANGULAR_LIMITER_FLOOR,
            min_timescale: MIN_PHYSICS_TIMESTEP,
            max_timescale: MAX_TIMESTEP_SCALE,
            max_decay_timescale: MAX_DECAY_TIMESTEP_SCALE,
            max_decay_timescale_set: false,
            max_hover_timescale: MAX_HOVER_TIMESTEP_SCALE,
            max_attract_timescale: MAX_ATTRACT_TIMESTEP_SCALE,
            max_motor_offset: MAX_LINEAR_OFFSET,
            min_hover_height: MIN_REGION_HEIGHT,
            max_hover_height: MAX_REGION_HEIGHT,
            sled_assist: DEFAULT_SLED_ASSIST,
            contact_friction: None,
            sled_contact_friction: 0.0,
            rest_speed: DEFAULT_REST_SPEED,
            motor_target_on_undriven_axes: false,
            spike_mitigation: None,
            do_angular_deflection: true,
            do_linear_deflection: true,
            do_motors: true,
            do_angular_friction: true,
            do_linear_friction: true,
            do_vertical_attractor: true,
            do_banking: true,
            debug_print_params: false,
            debug_timestep: false,
            debug_spike_detection: false,
            debug_vehicle_change: false,
            debug_angular: false,
            debug_banking: false,
            debug_blended_z: false,
            debug_linear: false,
            debug_attractor: false,
            debug_ray_cast: false,
            debug_wind: false,
            debug_angular_friction: false,
            debug_linear_friction: false,
            debug_angular_motor: false,
            debug_linear_motor: false,
            debug_deflection: false,
            debug_region_change: false,
        }
    }
}

pub const DEFAULT_SLED_ASSIST: f32 = 0.045;
pub const DEFAULT_REST_SPEED: f32 = 0.1;

impl VehicleSettings {
    /// The longest motor decay timescale a script can set under this region's
    /// behaviour: `max_decay_timescale` where the configuration set it, else
    /// 120 s under Second Life's behaviour and 1000 s under InWorldz's.
    #[must_use]
    pub fn effective_max_decay_timescale(&self) -> f32 {
        if self.max_decay_timescale_set || self.behaviour != VehicleBehaviour::InWorldz {
            self.max_decay_timescale
        } else {
            MAX_TIMESTEP_SCALE
        }
    }

    /// True when the spike cut acts in this region's vehicles.
    #[must_use]
    pub fn spike_mitigation_on(&self) -> bool {
        self.spike_mitigation
            .unwrap_or(self.behaviour == VehicleBehaviour::InWorldz)
    }

    /// True under InWorldz's vehicle behaviour.
    #[must_use]
    pub fn inworldz(&self) -> bool {
        self.behaviour == VehicleBehaviour::InWorldz
    }

    /// The clamps the parameter store applies, as [`VehicleLimits`]. The
    /// controller holds the settings and gives the store these, so a script's
    /// parameters and the steps read the same region limits.
    #[must_use]
    pub fn to_limits(&self) -> VehicleLimits {
        VehicleLimits {
            max_linear_speed: self.max_linear_speed,
            max_angular_speed: self.max_angular_speed,
            min_timescale: self.min_timescale,
            max_timescale: self.max_timescale,
            max_decay_timescale: self.max_decay_timescale,
            max_decay_timescale_set: self.max_decay_timescale_set,
            max_hover_timescale: self.max_hover_timescale,
            max_attract_timescale: self.max_attract_timescale,
            max_motor_offset: self.max_motor_offset,
            min_hover_height: self.min_hover_height,
            max_hover_height: self.max_hover_height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pos_neg_reads_zero_as_positive() {
        assert_eq!(pos_neg(0.0), 1);
        assert_eq!(pos_neg(-0.0), 1);
        assert_eq!(pos_neg(-2.5), -1);
        assert_eq!(pos_neg(3.0), 1);
    }

    #[test]
    fn movement_exp_decay_is_one_at_the_clock_and_grips_after() {
        assert_eq!(movement_exp_decay(0.0, 1.0), 1.0);
        assert_eq!(movement_exp_decay(-1.0, 1.0), 1.0);
        // e^(-ln(2)) = 1/2.
        let half = movement_exp_decay(std::f64::consts::LN_2 as f32, 1.0);
        assert!((half - 0.5).abs() < 1e-6);
        // An infinite clock is 0, and a decay under the stiction factor is 0.
        assert_eq!(movement_exp_decay(f32::INFINITY, 1.0), 0.0);
        assert_eq!(movement_exp_decay(10.0, 1.0), 0.0);
    }

    #[test]
    fn growth_rate_takes_the_log_of_the_ratio() {
        // Same signs: ln(|end| / |start|) / steps.
        let rate = growth_rate(1.0, std::f64::consts::E as f32, 1.0);
        assert!((rate - 1.0).abs() < 1e-6);
        // From zero: ln(1 + |end|).
        let from_zero = growth_rate(0.0, 1.0, 1.0);
        assert!((from_zero - std::f64::consts::LN_2 as f32).abs() < 1e-6);
        // Opposite signs under 0.3: the sentinel.
        assert_eq!(growth_rate(0.1, -0.1, 1.0), THRESHOLD_INVERSE_CROSSOVER);
        // Both zero: 0.
        assert_eq!(growth_rate(0.0, 0.0, 1.0), 0.0);
    }

    #[test]
    fn tilt_angle_of_a_pure_roll_is_the_roll() {
        // A 30 degree roll about x: the tilt is the angle between up and the
        // rotated z axis, 30 degrees.
        let angle = 30.0f32.to_radians();
        let q = [0.0f32, (angle / 2.0).sin(), 0.0, (angle / 2.0).cos()];
        let tilt = tilt_angle(q);
        assert!((tilt - angle).abs() < 1e-5, "tilt = {tilt}");
    }

    #[test]
    fn banking_turn_change_ramps_toward_the_direction() {
        let mut target = 0.0f32;
        // From rest toward 1 rad/s with a long timescale: the first step is the
        // stiction start, eight times pi / 512.
        let change = banking_turn_change(0.0, 1.0, &mut target, 1000.0, 12.566, false, false);
        assert!(change > 0.0);
        assert!(target > 0.0);
        // Stalled: the target is cleared and the rate is kept.
        let mut target = 0.5f32;
        let change = banking_turn_change(0.5, 1.0, &mut target, 10.0, 12.566, false, true);
        assert_eq!(change, 0.0);
        assert_eq!(target, 0.0);
    }

    #[test]
    fn motor_height_clock_runs_eight_times_fast() {
        let mut time_above = 0.0f32;
        // A step of 0.12 s above the limit adds 0.96 s to the clock.
        let off = motors_off_above_height(2.0, 1.0, 2.5, 0.12, &mut time_above);
        assert!(!off);
        assert!((time_above - 0.96).abs() < 1e-5);
        // Under the limit clears it.
        let off = motors_off_above_height(0.5, 1.0, 2.5, 0.12, &mut time_above);
        assert!(!off);
        assert_eq!(time_above, 0.0);
    }

    #[test]
    fn settings_defaults_are_the_documented_ones() {
        let s = VehicleSettings::default();
        assert_eq!(s.presets, VehiclePresetSet::Documented);
        assert_eq!(s.behaviour, VehicleBehaviour::SecondLife);
        assert_eq!(s.max_linear_speed, 200.0);
        assert_eq!(s.reference_speed, 30.0);
        assert!(!s.spike_mitigation_on());
        // An unset InWorldz decay cap is 1000 s.
        let iw = VehicleSettings {
            behaviour: VehicleBehaviour::InWorldz,
            ..VehicleSettings::default()
        };
        assert!(iw.spike_mitigation_on());
        assert_eq!(iw.effective_max_decay_timescale(), 1000.0);
        assert_eq!(iw.effective_max_decay_timescale(), 1000.0);
        let iw_set = VehicleSettings {
            behaviour: VehicleBehaviour::InWorldz,
            max_decay_timescale_set: true,
            ..VehicleSettings::default()
        };
        assert_eq!(iw_set.effective_max_decay_timescale(), 120.0);
    }
}

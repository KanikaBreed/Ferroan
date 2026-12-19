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
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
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
// Those quotations are not copied. The documented values below are the code in
// VehicleController.cs.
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
// Cite VehicleController.cs 1-65. The full Halcyon terms are also in
// licenses/Halcyon.txt. The OpenSimulator terms are in
// licenses/OpenSimulator-BSD-3-Clause.txt.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleController.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleDynamicsState.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! The vehicle controller: the per-frame and per-step terms of a vehicle, and
//! the running state the motors, hover and attractor carry between steps.
//!
//! This is [`VehicleController`](https://github.com/KanikaBreed/OpenSim-Tranquillity)
//! of the pinned reference, the backend-agnostic controller: Second Life's
//! documented vehicle behaviours and the sled's slope assist from the Halcyon
//! sled movement. The host owns one per vehicle body. A host with no collision
//! steps calls [`VehicleController::step`] before the physics step; a host whose
//! engine splits a step into collision steps (Jolt's) calls
//! [`VehicleController::begin_update`] before the Update and
//! [`VehicleController::step_once`] before each collision step.
//!
//! # How the body is reached
//!
//! The C# controller holds the body in two fields, `_hostBody` (the host's body,
//! which the Update-rate work, `Rest`, `Hold` and the script-facing calls use)
//! and `_body` (the body the code in front of it reads and writes: the host's,
//! except inside `StepOnce`, where it is swapped for the step view the host hands
//! in and put back in a `finally`). Rust has no equivalent: a method cannot
//! reborrow a body held in a field of `self` and pass it to another `&mut self`
//! method (the borrow checker rejects it, E0499), so the controller here holds no
//! body at all. Every method that reads or writes the body takes it as a
//! parameter instead: `body: &mut dyn VehicleBody` where the body is written,
//! `&dyn VehicleBody` where it is only read. The caller passes the host's body
//! for the Update-rate, question and script calls and the step view for
//! `step_once`, exactly as the C# `_body` swap does. The read and write sequence,
//! and so the recorded access log, is the C#'s.
//!
//! # Where this deviates from the C#
//!
//! - `VehicleDynamicsState`'s constructor and `Reset` stamp `LastAccessTOD` from
//!   `DateTime.Now`. Here [`Dynamics::new`] and [`Dynamics::reset`] take the
//!   stamp from the injected clock. It is unobservable: the first
//!   `process_type_change` runs `reset_running_state`, which restamps it from the
//!   clock before anything reads it.
//! - The C# takes `_propsGate` and `_pendingGate` locks so a script thread's
//!   parameter calls and the physics thread's steps do not race. This controller
//!   takes no lock: one is run from one thread at a time, and the host serialises
//!   the calls. The `DeferStateChanges` pending set is kept as logic (a motor set
//!   or type change waits for the next `begin_update`), not as thread safety.
//! - `StepOnce`'s `_body` swap is the `body` parameter of [`step_once`]; there is
//!   no field to swap.
//! - The dead helpers the pin never calls are skipped: the controller's
//!   `QuatToEuler`, `QuatToAngle`, `RotBetween` and `AngleBetween` (the laws carry
//!   their own `rot2_euler`, `rot_between` and `angle_between`) and
//!   `HalcyonVehicleLaws.UpwardMotorChange` (the controller inlines the same
//!   gravity check). The C# step-tick statistics are not ported.
//!
//! The motors and friction are solved by [`crate::vehicle_solver`], hover and the
//! vertical attractor by its spring, each as the exact solution over the step the
//! engine takes. The laws are [`crate::vehicle_laws`]; the parameter store is
//! [`crate::vehicle_params`]; the body seam and the step provider are
//! [`crate::vehicle_body`].

use std::sync::Arc;

use ferroan_diag::{Kind as LimitKind, PHYSICS_VEHICLE_HALCYON_STEPS, drop_bound};

use crate::vehicle_body::{MotorRunningState, VehicleBody};
use crate::vehicle_laws::{self as laws, MIN_PHYSICS_TIMESTEP, VehicleSettings};
use crate::vehicle_math::{self as om, Quat, Vec3, ZERO};
use crate::vehicle_params::{self as params, Kind, VehicleParams, kind_of};
use crate::vehicle_solver as solver;

// The ground lift that brings a vehicle found under the ground back up: m/s, m/s
// per metre under the ground, and the most.
const GROUND_LIFT_BASE: f32 = 1.0;
const GROUND_LIFT_PER_METRE: f32 = 3.0;
const GROUND_LIFT_MAX: f32 = 10.0;

// The spike cut's history and limits (an acceleration over the last 15.6 ms).
const SPIKE_HISTORY: usize = 16;
const SPIKE_LINEAR_LIMIT: f32 = 50.0;
const SPIKE_ANGULAR_LIMIT: f32 = 100.0;

const STALL_SMOOTHING: f32 = 0.07;
const MIN_TURN_SINE: f32 = 1e-6;
const SLED_UPHILL_SHARE: f32 = 0.1;
const MIN_DEFLECTION_HEADING: f32 = 0.1;
const UP_ONLY_CROSSING_ITERATIONS: i32 = 40;
const MIN_ROLL_REAXIS: f32 = 1e-6;
const MIN_CAMERA_AXIS: f32 = 1e-6;

const ATTRACTOR_IDLE_ANGLE: f64 = 0.002;
const HOVER_IDLE_HEIGHT: f32 = 0.01;
const IDLE_MOTOR_SPEED: f32 = 0.01;
const MOTOR_DECAY_DELAY_BELOW: f32 = 0.9;
const LEGACY_FLOAT_BUOYANCY: f32 = 0.977;
const ROLL_ONLY_PITCH_SHARE: f64 = 0.1;
const ESCALATION_GROWTH: f64 = 1.3;
const ESCALATION_FALL: f64 = 1.1;
const MAX_ATTRACTOR_ESCALATION: f32 = 10.0;
const HOVER_MODERATION_SECONDS: f32 = 10.0;

/// A friction timescale that is no friction on that axis.
const FRICTION_OFF: Vec3 = [1000.0; 3];

/// What the vehicle knows of its driver's camera: the world direction it looks
/// along, and whether the driver is in mouselook (the viewer's
/// AGENT_CONTROL_MOUSELOOK control flag, as the simulator's CameraData.MouseLook).
#[derive(Clone, Copy, Debug)]
pub struct DriverView {
    pub at: Vec3,
    pub in_mouselook: bool,
}

/// The internal dynamics values the controller feeds forward between steps: the
/// motors' running state, the carries, and the last step's velocities and
/// position. `VehicleDynamicsState` of the pinned reference.
///
/// The C# stamps `LastAccessTOD` from `DateTime.Now` in its constructor and
/// `Reset`; here the stamp comes from the host's clock (see the module doc).
#[derive(Clone, Debug)]
pub struct Dynamics {
    pub local_linear_velocity: Vec3,
    pub local_angular_velocity: Vec3,
    pub linear_target_velocity: Vec3,
    pub linear_decay_index: f32,
    pub angular_target_velocity: Vec3,
    pub angular_decay_index: f32,
    /// The clock reading (ticks) of the last motor access.
    pub last_access_tod: i64,
    pub angular_direction: Vec3,
    pub linear_direction: Vec3,
    pub last_position: Vec3,
    pub short_term_position_delta: Vec3,
    pub last_vertical_angle: f32,
    pub vertical_force_adjust: f32,
    pub target_angular_delta: Vec3,
    pub target_linear_delta: Vec3,
    pub timestep: f32,
    pub banking_direction: f32,
    pub banking_target_velocity: f32,
    pub last_vertical_frame_number: u32,
    /// Seconds since the vehicle's tilt last changed by the attractor's threshold
    /// (InWorldz's attractor dormancy); infinite until it first does.
    pub attractor_quiet_time: f32,
    pub wind_direction: Vec3,
    pub water_direction: Vec3,
}

impl Dynamics {
    /// A fresh dynamics state. `last_access_tod` is the host clock's reading.
    #[must_use]
    pub fn new(last_access_tod: i64) -> Self {
        Self {
            local_linear_velocity: ZERO,
            local_angular_velocity: ZERO,
            linear_target_velocity: ZERO,
            linear_decay_index: 0.0,
            angular_target_velocity: ZERO,
            angular_decay_index: 0.0,
            last_access_tod,
            angular_direction: ZERO,
            linear_direction: ZERO,
            last_position: ZERO,
            short_term_position_delta: ZERO,
            last_vertical_angle: 0.0,
            vertical_force_adjust: 1.0,
            target_angular_delta: ZERO,
            target_linear_delta: ZERO,
            timestep: MIN_PHYSICS_TIMESTEP,
            banking_direction: 0.0,
            banking_target_velocity: 0.0,
            last_vertical_frame_number: 0,
            attractor_quiet_time: f32::INFINITY,
            wind_direction: ZERO,
            water_direction: ZERO,
        }
    }

    /// `VehicleDynamicsState.Reset`: back to the start on a type change or motor
    /// reset. As in the C#, this leaves `last_position` alone (only the
    /// constructor zeroes it); `ResetRunningState` restamps `last_access_tod`
    /// from the clock right after.
    pub fn reset(&mut self, last_access_tod: i64) {
        self.local_linear_velocity = ZERO;
        self.local_angular_velocity = ZERO;
        self.linear_target_velocity = ZERO;
        self.linear_decay_index = 0.0;
        self.angular_target_velocity = ZERO;
        self.angular_decay_index = 0.0;
        self.last_access_tod = last_access_tod;
        self.angular_direction = ZERO;
        self.linear_direction = ZERO;
        self.short_term_position_delta = ZERO;
        self.last_vertical_angle = 0.0;
        self.vertical_force_adjust = 1.0;
        self.target_angular_delta = ZERO;
        self.target_linear_delta = ZERO;
        self.timestep = MIN_PHYSICS_TIMESTEP;
        self.banking_direction = 0.0;
        self.banking_target_velocity = 0.0;
        self.last_vertical_frame_number = 0;
        self.attractor_quiet_time = f32::INFINITY;
        self.wind_direction = ZERO;
        self.water_direction = ZERO;
    }
}

/// The vehicle controller. See the module doc for how the body is reached and
/// where this deviates from the C#.
pub struct VehicleController {
    // The live parameters, as the script calls set them, and the snapshot the
    // steps read: taken when begin_update (or a question put to the vehicle) last
    // ran. A script changes the live set at any time and never the snapshot, so
    // what a collision step reads does not change while the engine steps.
    live: VehicleParams,
    snap: VehicleParams,
    // The motors' running state, shared by the live set and the snapshot (the C#
    // `_props.Dynamics` and `_sp.Dynamics` are the one object).
    dynamics: Dynamics,

    // The region's vehicle settings. Set at construction; the parameter store
    // holds the same clamps (settings.to_limits()), so changing a setting here
    // after a type is set does not re-clamp what is stored.
    settings: VehicleSettings,
    ground_gravity_factor: f32,
    // The clock the motor reset and the spike checks read. Q161 (P3.20b): an
    // `Arc` and `Send + Sync`, because a vehicle's step force provider runs
    // `step_once` inside the engine's collision steps, on a worker thread
    // (`native.rs`'s `VehicleStepForceProvider`), so the controller it holds
    // must cross threads. The closure only reads the host's clock.
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    // The driver's camera, for VEHICLE_FLAG_MOUSELOOK_STEER and _BANK; None when
    // no driver's camera is known. `Send + Sync` for the same reason as
    // `clock`: it is read inside a collision step.
    pub driver_camera: Option<Box<dyn Fn() -> Option<DriverView> + Send + Sync>>,

    // Whether a call that changes the motors' running state waits for the next
    // begin_update (or question) instead of acting at once.
    pub defer_state_changes: bool,
    pending_linear: Vec3,
    pending_angular: Vec3,
    has_pending_linear: bool,
    has_pending_angular: bool,
    pending_type_reset: bool,
    pending_stop: bool,
    pending_resume: bool,
    pending_run_linear: Option<MotorRunningState>,
    pending_run_angular: Option<MotorRunningState>,
    has_pending_state: bool,
    params_dirty: bool,

    // The body's mass as begin_update read it, and the frame counter.
    pub body_mass: f32,
    frame_num: u32,

    // The ground-penetration lift.
    ground_lifting: bool,

    // The ephemeral per-frame computed values.
    vframe: Quat,
    rotation: Quat,
    world_angular_vel: Vec3,
    world_linear_vel: Vec3,
    local_angular_vel: Vec3,
    local_linear_vel: Vec3,
    raw_world_angular_vel: Vec3,
    raw_world_linear_vel: Vec3,
    raw_local_linear_vel: Vec3,

    // Stall detection.
    linear_motor_stalled: bool,
    linear_motor_stall_checked: bool,

    // The torque accumulator (Halcyon pattern: accumulate per frame, apply once).
    accum_torque_vel_change: Vec3,
    accum_torque_impulse: Vec3,
    // The angular motor's and angular friction's change this step, applied whole
    // in torque_fini.
    motor_torque_vel_change: Vec3,

    // The length of the step being run, and the spike cut.
    step_seconds: f32,
    pub mitigate_physx_spikes: bool,
    spike_seconds: [f32; SPIKE_HISTORY],
    spike_dvz: [f32; SPIKE_HISTORY],
    spike_dwy: [f32; SPIKE_HISTORY],
    spike_newest: i32,
    spike_count: i32,
    spike_left_linear: Vec3,
    spike_left_angular: Vec3,
    spike_left_valid: bool,
    pub spike_angular_cuts: i32,
    pub spike_linear_cuts: i32,

    // Angular deflection's last-step rate.
    angular_deflection_rate: Vec3,

    // Hover and the vertical attractor's carries.
    hover_step_carry: f64,
    hover_carry: Option<f64>,
    owns_roll: bool,
    owned_roll: f32,
    owned_roll_axis: Vec3,
    attractor_change: Vec3,
    attractor_carry: Option<Vec3>,

    // Banking, and the motors' Halcyon-step carries.
    banking_air_time: f64,
    linear_motor_carry: f64,
    angular_motor_carry: f64,
    linear_axes_driven: Vec3,

    // The wind sample for the step.
    pub wind_sample: Vec3,

    // The motor-height rule.
    height_above: f32,
    time_above_height: f32,
    pub motors_off_by_height: bool,
    height_ray_clock: f64,
}

impl VehicleController {
    /// A controller for one vehicle body. The C# takes the body here; this
    /// controller holds no body (see the module doc), so the body is passed to
    /// each method that reaches it. `settings` are the region's vehicle settings
    /// and `ground_gravity_factor` BulletSim's VehicleGroundGravityFudge (1
    /// leaves gravity whole); `clock` is the host's clock, in ticks.
    pub fn new(
        settings: VehicleSettings,
        ground_gravity_factor: f32,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        let live = VehicleParams::new(
            settings.presets,
            settings.behaviour,
            ground_gravity_factor,
            settings.to_limits(),
        );
        // The C# constructor runs RefreshSnapshot, which at construction has
        // nothing pending and so only copies the snapshot (and clears the dirty
        // flag). Done here; the Dynamics takes the clock's first reading.
        let dynamics = Dynamics::new((clock)());
        let snap = live.clone();
        Self {
            live,
            snap,
            dynamics,
            settings,
            ground_gravity_factor,
            clock,
            driver_camera: None,
            defer_state_changes: false,
            pending_linear: ZERO,
            pending_angular: ZERO,
            has_pending_linear: false,
            has_pending_angular: false,
            pending_type_reset: false,
            pending_stop: false,
            pending_resume: false,
            pending_run_linear: None,
            pending_run_angular: None,
            has_pending_state: false,
            params_dirty: false,
            body_mass: 0.0,
            frame_num: 0,
            ground_lifting: false,
            vframe: om::IDENTITY,
            rotation: om::IDENTITY,
            world_angular_vel: ZERO,
            world_linear_vel: ZERO,
            local_angular_vel: ZERO,
            local_linear_vel: ZERO,
            raw_world_angular_vel: ZERO,
            raw_world_linear_vel: ZERO,
            raw_local_linear_vel: ZERO,
            linear_motor_stalled: false,
            linear_motor_stall_checked: false,
            accum_torque_vel_change: ZERO,
            accum_torque_impulse: ZERO,
            motor_torque_vel_change: ZERO,
            step_seconds: MIN_PHYSICS_TIMESTEP,
            mitigate_physx_spikes: true,
            spike_seconds: [0.0; SPIKE_HISTORY],
            spike_dvz: [0.0; SPIKE_HISTORY],
            spike_dwy: [0.0; SPIKE_HISTORY],
            spike_newest: 0,
            spike_count: 0,
            spike_left_linear: ZERO,
            spike_left_angular: ZERO,
            spike_left_valid: false,
            spike_angular_cuts: 0,
            spike_linear_cuts: 0,
            angular_deflection_rate: ZERO,
            hover_step_carry: 0.0,
            hover_carry: None,
            owns_roll: false,
            owned_roll: 0.0,
            owned_roll_axis: ZERO,
            attractor_change: ZERO,
            attractor_carry: None,
            banking_air_time: 0.0,
            linear_motor_carry: 0.0,
            angular_motor_carry: 0.0,
            linear_axes_driven: ZERO,
            wind_sample: ZERO,
            height_above: 0.0,
            time_above_height: 0.0,
            motors_off_by_height: false,
            height_ray_clock: 0.0,
        }
    }

    /// True once a script has set a vehicle type. (The host only steps an active
    /// controller while the body is physical.)
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.live.type_code() != 0
    }

    /// True once a script has set the linear motor, until the motors are reset. A
    /// type change or StopMotors that waits for the next Update already counts:
    /// the motors are reported as they will be once it has landed. A motor set
    /// that waits is not counted until it lands.
    #[must_use]
    pub fn linear_motor_set(&self) -> bool {
        !(self.pending_type_reset || self.pending_stop)
            && self.dynamics.linear_decay_index != f32::INFINITY
    }

    /// As [`Self::linear_motor_set`], for the angular motor.
    #[must_use]
    pub fn angular_motor_set(&self) -> bool {
        !(self.pending_type_reset || self.pending_stop)
            && self.dynamics.angular_decay_index != f32::INFINITY
    }

    /// True for a car, motorcycle or sled (the live type). A motorcycle is a car
    /// where InWorldz tells the two apart.
    #[must_use]
    pub fn is_ground_vehicle(&self) -> bool {
        matches!(
            kind_of(self.live.type_code()),
            Kind::Car | Kind::Motorcycle | Kind::Sled
        )
    }

    /// The same, for the step: the type as of the last snapshot.
    fn ground_vehicle(&self) -> bool {
        matches!(
            kind_of(self.snap.type_code()),
            Kind::Car | Kind::Motorcycle | Kind::Sled
        )
    }

    /// The current vehicle type.
    #[must_use]
    pub fn vehicle_type(&self) -> Kind {
        kind_of(self.live.type_code())
    }

    /// Read a current float vehicle param (preset default + any override).
    #[must_use]
    pub fn get_float_param(&self, index: usize) -> f32 {
        self.live.float_at(index)
    }

    /// Read a current vector vehicle param.
    #[must_use]
    pub fn get_vec_param(&self, index: usize) -> Vec3 {
        self.live.vector_at(index)
    }

    /// The current vehicle flags (preset + any set or removed).
    #[must_use]
    pub fn flags(&self) -> i32 {
        self.live.flags()
    }

    /// The current reference frame (llSetVehicleRotationParam).
    #[must_use]
    pub fn reference_frame(&self) -> Quat {
        self.live.reference_frame()
    }

    /// The seconds since the linear motor was set, as its decay clock reads
    /// (negative while a short motor's decay is held back under InWorldz).
    #[must_use]
    pub fn linear_motor_age(&self) -> f32 {
        self.dynamics.linear_decay_index
    }

    /// As [`Self::linear_motor_age`], for the angular motor.
    #[must_use]
    pub fn angular_motor_age(&self) -> f32 {
        self.dynamics.angular_decay_index
    }

    /// The factor the attractor's strength has grown to while the vehicle is
    /// overturned (InWorldz's behaviour; 1 otherwise).
    #[must_use]
    pub fn attractor_escalation(&self) -> f32 {
        self.dynamics.vertical_force_adjust
    }

    /// The angular motor direction the motor works on: the script's, after the
    /// angular rate limiter.
    #[must_use]
    pub fn angular_motor_direction_in_effect(&self) -> Vec3 {
        self.dynamics.angular_direction
    }

    /// True under InWorldz's vehicle behaviour.
    fn inworldz(&self) -> bool {
        self.settings.inworldz()
    }

    // =====================================================================
    // Vehicle parameter setting: routes from the LSL vehicle wire codes
    // =====================================================================

    /// The vehicle type was changed by a script. A motor set made before the
    /// type change is dropped by it. The running state is cleared now, or at the
    /// start of the next `begin_update` when the host defers it; the type and the
    /// presets are live properties and reach the steps through the snapshot, at
    /// the same boundary. No motor runs until a script sets one.
    pub fn process_type_change(&mut self, code: i32) {
        self.has_pending_linear = false;
        self.has_pending_angular = false;
        if self.defer_state_changes {
            self.pending_type_reset = true;
            self.pending_stop = false;
            self.pending_resume = false;
            self.has_pending_state = true;
        }
        self.live.set_type(code);
        if !self.defer_state_changes {
            self.reset_running_state();
        }
        self.params_dirty = true;
    }

    /// `ProcessFloatVehicleParam`. A non-finite value is ignored; the stored
    /// param is unchanged. A motor direction set routes to the motor (or waits
    /// for the next `begin_update` when the host defers it); the setting itself
    /// is stored at once.
    pub fn process_float_param(&mut self, param: i32, value: f32, body: &mut dyn VehicleBody) {
        if value.is_finite() {
            self.live.set_float(param, value);
            if param == params::P_LINEAR_MOTOR {
                let direction = self.live.vector_at(params::V_LIN_DIR);
                self.set_linear_motor(direction, body);
            } else if param == params::P_ANGULAR_MOTOR && !self.script_motor_ignored() {
                let direction = self.live.vector_at(params::V_ANG_DIR);
                self.set_angular_motor(direction, body);
            }
        }
        self.params_dirty = true;
    }

    /// `ProcessVectorVehicleParam`. A non-finite component is ignored. A motor
    /// direction set routes to the motor as [`Self::process_float_param`] does.
    pub fn process_vector_param(&mut self, param: i32, value: Vec3, body: &mut dyn VehicleBody) {
        if value[0].is_finite() && value[1].is_finite() && value[2].is_finite() {
            self.live.set_vector(param, value);
            if param == params::P_LINEAR_MOTOR {
                let direction = self.live.vector_at(params::V_LIN_DIR);
                self.set_linear_motor(direction, body);
            } else if param == params::P_ANGULAR_MOTOR && !self.script_motor_ignored() {
                let direction = self.live.vector_at(params::V_ANG_DIR);
                self.set_angular_motor(direction, body);
            }
        }
        self.params_dirty = true;
    }

    /// `ProcessRotationVehicleParam`. A non-finite component keeps the frame.
    pub fn process_rotation_param(&mut self, param: i32, value: Quat) {
        self.live.set_rotation(param, value);
        self.params_dirty = true;
    }

    /// `ProcessVehicleFlags`. `remove` clears the mapped bits; `-1` is every bit.
    pub fn process_vehicle_flags(&mut self, script: i32, remove: bool) {
        self.live.set_flags(script, remove);
        self.params_dirty = true;
    }

    /// A saved vehicle's flags, in place of every flag it has
    /// (`RestoreFlagsCore`, VehicleController.cs 822-874). The script-level word is
    /// mapped to the engine's bits as [`Self::process_vehicle_flags`] maps it. The
    /// fixture case `restore-flags-replace` pins the word against the oracle; the
    /// host that hands a saved record back is P3.24b (`JoltPrim.SetVehicle`).
    pub fn restore_flags(&mut self, flags: i32) {
        self.live.restore_flags(flags);
        self.params_dirty = true;
    }

    /// A saved vehicle's flags over the flags its type's preset gave it
    /// (`RestoreFlagsOverPresetCore`, VehicleController.cs 822-874): each flag where
    /// the record differs from the record's own preset takes the record's value;
    /// every other flag keeps what the controller's preset set. The fixture case
    /// `restore-flags-over-preset` pins the merge against the oracle; the host that
    /// hands a saved record back is P3.24b (`JoltPrim.SetVehicle`).
    pub fn restore_flags_over_preset(&mut self, flags: i32, preset_flags: i32) {
        self.live.restore_flags_over_preset(flags, preset_flags);
        self.params_dirty = true;
    }

    /// Both motors and the banking turn off, their directions kept as settings: a
    /// failed region crossing, so a vehicle put back inside the edge does not
    /// drive out again until a script sets a motor.
    pub fn stop_motors(&mut self) {
        self.has_pending_linear = false;
        self.has_pending_angular = false;
        if self.defer_state_changes {
            self.pending_stop = true;
            self.has_pending_state = true;
            return;
        }
        self.stop_motors_now();
    }

    fn stop_motors_now(&mut self) {
        self.dynamics.linear_decay_index = f32::INFINITY;
        self.dynamics.angular_decay_index = f32::INFINITY;
        self.dynamics.linear_target_velocity = ZERO;
        self.dynamics.angular_target_velocity = ZERO;
        self.dynamics.banking_direction = 0.0;
        self.dynamics.banking_target_velocity = 0.0;
    }

    /// The vehicle was held still on purpose and is let go. Its motors, their
    /// decay and its hover go on from where they were.
    pub fn resume_after_hold(&mut self) {
        if !self.defer_state_changes {
            self.dynamics.last_access_tod = (self.clock)();
            return;
        }
        self.pending_resume = true;
        self.has_pending_state = true;
    }

    /// A saved vehicle's motor directions, held to the region's limits as a
    /// script's are, kept as its settings without starting either motor.
    pub fn restore_motor_directions(&mut self, linear: Vec3, angular: Vec3) {
        // Each set_vector applies its own finite guard and holds the direction.
        self.live.set_vector(params::P_LINEAR_MOTOR, linear);
        self.live.set_vector(params::P_ANGULAR_MOTOR, angular);
        self.params_dirty = true;
    }

    /// The motors' running state, to carry with the vehicle across a region
    /// border. A motor that is off (its clock at or past
    /// [`laws::MOTOR_OFF_CLOCK`]) gives `None`. A motor set just before the call,
    /// not yet taken into the running state, is counted as set at its start.
    #[must_use]
    pub fn get_running_motors(&self) -> (Option<MotorRunningState>, Option<MotorRunningState>) {
        let d = &self.dynamics;
        let linear = if self.has_pending_linear {
            Some(MotorRunningState::new(
                self.motor_decay_start(params::V_LIN_TS),
                self.pending_linear,
                d.linear_target_velocity,
            ))
        } else if d.linear_decay_index < laws::MOTOR_OFF_CLOCK {
            Some(MotorRunningState::new(
                d.linear_decay_index,
                d.linear_direction,
                d.linear_target_velocity,
            ))
        } else {
            None
        };
        let angular = if self.has_pending_angular {
            Some(MotorRunningState::new(
                self.motor_decay_start(params::V_ANG_TS),
                self.pending_angular,
                d.angular_target_velocity,
            ))
        } else if d.angular_decay_index < laws::MOTOR_OFF_CLOCK {
            Some(MotorRunningState::new(
                d.angular_decay_index,
                d.angular_direction,
                d.angular_target_velocity,
            ))
        } else {
            None
        };
        (linear, angular)
    }

    /// A vehicle that arrived over a region border takes up its motors where they
    /// were. Called after the motor directions are restored, which leave the
    /// motors off.
    pub fn restore_running_motors(
        &mut self,
        linear: Option<MotorRunningState>,
        angular: Option<MotorRunningState>,
        body: &mut dyn VehicleBody,
    ) {
        if linear.is_none() && angular.is_none() {
            return;
        }
        if !self.defer_state_changes {
            self.apply_running_motors(linear, angular, body);
            return;
        }
        if let Some(l) = linear {
            self.pending_run_linear = Some(l);
        }
        if let Some(a) = angular {
            self.pending_run_angular = Some(a);
        }
        self.has_pending_state = true;
    }

    fn apply_running_motors(
        &mut self,
        linear: Option<MotorRunningState>,
        angular: Option<MotorRunningState>,
        body: &mut dyn VehicleBody,
    ) {
        if let Some(l) = linear
            && is_finite_running(&l)
            && l.age < laws::MOTOR_OFF_CLOCK
        {
            let cap = self.settings.max_linear_speed;
            self.dynamics.linear_direction = params::held_linear(l.direction, cap);
            self.dynamics.linear_target_velocity = params::held_linear(l.target, cap);
            // An axis with a direction or a target running down has been driven.
            let dir = self.dynamics.linear_direction;
            let target = self.dynamics.linear_target_velocity;
            self.linear_axes_driven = [
                if dir[0] != 0.0 || target[0] != 0.0 {
                    1.0
                } else {
                    0.0
                },
                if dir[1] != 0.0 || target[1] != 0.0 {
                    1.0
                } else {
                    0.0
                },
                if dir[2] != 0.0 || target[2] != 0.0 {
                    1.0
                } else {
                    0.0
                },
            ];
            self.dynamics.linear_decay_index = l.age;
            self.dynamics.target_linear_delta = ZERO;
        }
        if let Some(a) = angular
            && is_finite_running(&a)
            && a.age < laws::MOTOR_OFF_CLOCK
        {
            let inworldz = self.inworldz();
            let cap = self.settings.max_angular_speed;
            self.dynamics.angular_direction = params::held_angular(inworldz, a.direction, cap);
            self.dynamics.angular_target_velocity = params::held_angular(inworldz, a.target, cap);
            self.dynamics.angular_decay_index = a.age;
            self.dynamics.target_angular_delta = ZERO;
        }
        self.dynamics.last_access_tod = (self.clock)();
        body.keep_awake();
    }

    // =====================================================================
    // Motor entry points (called when LSL sets a motor direction)
    // =====================================================================

    fn set_linear_motor(&mut self, direction: Vec3, body: &mut dyn VehicleBody) {
        if !self.defer_state_changes {
            self.move_linear(direction, body);
            return;
        }
        self.pending_linear = direction;
        self.has_pending_linear = true;
    }

    fn set_angular_motor(&mut self, direction: Vec3, body: &mut dyn VehicleBody) {
        if !self.defer_state_changes {
            self.move_angular(direction, body);
            return;
        }
        self.pending_angular = direction;
        self.has_pending_angular = true;
    }

    /// `VehicleLinearMotorDirection` was set. The decay restarts as Second Life
    /// documents it.
    fn move_linear(&mut self, direction: Vec3, body: &mut dyn VehicleBody) {
        if self.live.type_code() == 0 {
            return;
        }
        self.dynamics.last_access_tod = (self.clock)();
        // InWorldz: "Scale the target if the motor has been decaying".
        if self.inworldz()
            && self.dynamics.linear_decay_index > laws::THRESHOLD_LINEAR_MOTOR_ENGAGED
        {
            let decay_ts = self.live.vector_at(params::V_LIN_DECAY);
            let index = self.dynamics.linear_decay_index;
            let target = self.dynamics.linear_target_velocity;
            self.dynamics.linear_target_velocity = [
                target[0] * laws::movement_exp_decay(index, decay_ts[0]),
                target[1] * laws::movement_exp_decay(index, decay_ts[1]),
                target[2] * laws::movement_exp_decay(index, decay_ts[2]),
            ];
        }
        // The motor's grip restarts at full on every set and decays from here (s = 0).
        self.dynamics.linear_decay_index = self.motor_decay_start(params::V_LIN_TS);
        self.dynamics.target_linear_delta = om::sub(direction, self.dynamics.linear_direction);
        self.dynamics.linear_direction = direction;
        body.keep_awake();
    }

    /// `VehicleAngularMotorDirection` was set. The decay restarts as Second Life
    /// documents it.
    fn move_angular(&mut self, direction: Vec3, body: &mut dyn VehicleBody) {
        if self.live.type_code() == 0 {
            return;
        }
        self.dynamics.last_access_tod = (self.clock)();
        // InWorldz: the velocity the ramp works from is the target it reached,
        // less the decay since.
        if self.inworldz()
            && self.dynamics.angular_decay_index > laws::THRESHOLD_ANGULAR_MOTOR_ENGAGED
        {
            let decay_ts = self.live.vector_at(params::V_ANG_DECAY);
            let index = self.dynamics.angular_decay_index;
            let target = self.dynamics.angular_target_velocity;
            self.dynamics.angular_target_velocity = [
                target[0] * laws::movement_exp_decay(index, decay_ts[0]),
                target[1] * laws::movement_exp_decay(index, decay_ts[1]),
                target[2] * laws::movement_exp_decay(index, decay_ts[2]),
            ];
        }
        self.dynamics.angular_decay_index = self.motor_decay_start(params::V_ANG_TS);
        let direction = self.limited_angular_rate(direction);
        self.dynamics.target_angular_delta = om::sub(direction, self.dynamics.angular_direction);
        self.dynamics.angular_direction = direction;
        body.keep_awake();
    }

    /// The angular rate limiter: InWorldz scales the angular motor direction by
    /// `(deflection timescale + 0.001) / (deflection efficiency + 0.00001)` when
    /// that is below 1, but by no less than the region's floor.
    fn limited_angular_rate(&self, direction: Vec3) -> Vec3 {
        let timescale = self.live.float_at(params::F_ANG_DEF_TS);
        let efficiency = self.live.float_at(params::F_ANG_DEF_EFF);
        let scale = (timescale + laws::ANGULAR_LIMITER_TIMESTEP_BIAS)
            / (efficiency + laws::ANGULAR_LIMITER_EFFICIENCY_BIAS);
        if scale < 1.0 {
            om::mul(
                direction,
                om::dotnet_max_f(scale, self.settings.angular_limiter_floor),
            )
        } else {
            direction
        }
    }

    /// InWorldz holds the decay of a quick motor back by a few hundredths of a
    /// second, so a short decay does not prevent motor ramp-up altogether. A
    /// motor whose timescale vector is shorter than 0.9 starts its decay clock at
    /// `0.0156 (1 - f) - 0.06 f`, `f = 1 - length`; any other motor starts it at
    /// 0.0156 s. Second Life's decay starts at the set.
    fn motor_decay_start(&self, motor_timescale: usize) -> f32 {
        if !self.inworldz() {
            return 0.0;
        }
        let length = om::len(self.live.vector_at(motor_timescale));
        let f = if length < MOTOR_DECAY_DELAY_BELOW {
            1.0 - length
        } else {
            0.0
        };
        MIN_PHYSICS_TIMESTEP * (1.0 - f) - laws::THRESHOLD_DELAY_FUBAR * f
    }

    // =====================================================================
    // The snapshot, and the running state
    // =====================================================================

    /// Takes the live properties and the pending motor sets into the snapshot. On
    /// the host's thread, between engine steps.
    fn refresh_snapshot(&mut self, body: &mut dyn VehicleBody) {
        if self.has_pending_linear || self.has_pending_angular || self.has_pending_state {
            let run_linear = self.pending_run_linear;
            let run_angular = self.pending_run_angular;
            self.pending_run_linear = None;
            self.pending_run_angular = None;
            let linear = self.pending_linear;
            let angular = self.pending_angular;
            let has_linear = self.has_pending_linear;
            let has_angular = self.has_pending_angular;
            let type_reset = self.pending_type_reset;
            let stop = self.pending_stop;
            let resume = self.pending_resume;
            self.has_pending_linear = false;
            self.has_pending_angular = false;
            self.pending_type_reset = false;
            self.pending_stop = false;
            self.pending_resume = false;
            self.has_pending_state = false;

            if type_reset {
                self.reset_running_state();
            }
            if stop {
                self.stop_motors_now();
            }
            if resume {
                self.dynamics.last_access_tod = (self.clock)();
            }
            if run_linear.is_some() || run_angular.is_some() {
                self.apply_running_motors(run_linear, run_angular, body);
            }
            if has_linear {
                self.move_linear(linear, body);
            }
            if has_angular {
                self.move_angular(angular, body);
            }
        }
        if !self.params_dirty {
            return;
        }
        self.copy_snapshot();
    }

    fn copy_snapshot(&mut self) {
        self.params_dirty = false;
        // The Dynamics is the live one (the steps advance it), shared rather than
        // copied; the parameters are copied whole.
        self.snap = self.live.clone();
    }

    /// A type change clears the running state: the motors off until a script sets
    /// one, the clocks and carries back to their start.
    fn reset_running_state(&mut self) {
        self.dynamics.reset((self.clock)());
        self.dynamics.linear_decay_index = f32::INFINITY;
        self.dynamics.angular_decay_index = f32::INFINITY;
        self.dynamics.last_access_tod = (self.clock)();
        self.banking_air_time = 0.0;
    }

    /// Reset all dynamics state: a motor's grip decays from its set in real time,
    /// but the decay clock advances only while the controller is stepped; after a
    /// gap of over a second (physics off, or just rezzed) the motors are released
    /// rather than resumed at the grip they had when stepping stopped. Returns the
    /// actual elapsed time, or the step's length when the motors were reset.
    fn check_reset_motors(&mut self, time_step: f32, body: &mut dyn VehicleBody) -> f32 {
        let now = (self.clock)();
        let elapsed = ((now - self.dynamics.last_access_tod) as f64 / 1e7) as f32;
        self.dynamics.last_access_tod = now;
        if elapsed > 1.0 {
            // Reset motors: the vehicle was idle or just rezzed.
            self.reset_dynamics(body);
            body.keep_awake();
            return time_step;
        }
        elapsed
    }

    fn reset_dynamics(&mut self, body: &dyn VehicleBody) {
        self.dynamics.last_access_tod = (self.clock)();
        self.dynamics.last_position = body.position();
        self.dynamics.local_linear_velocity = self.local_linear_vel;
        self.dynamics.local_angular_velocity = self.local_angular_vel;
        self.dynamics.last_vertical_angle = 0.0;
        self.dynamics.vertical_force_adjust = 1.0;
        self.owns_roll = false;
        self.height_above = 0.0;
        self.time_above_height = 0.0;
        self.motors_off_by_height = false;
        // Motors off: no set to decay from, no axis driven, no time carried
        // toward a step of Halcyon's.
        self.linear_axes_driven = ZERO;
        self.linear_motor_carry = 0.0;
        self.angular_motor_carry = 0.0;
        self.hover_step_carry = 0.0;
        self.dynamics.linear_decay_index = f32::INFINITY;
        self.dynamics.angular_decay_index = f32::INFINITY;
        self.dynamics.linear_target_velocity = ZERO;
        self.dynamics.angular_target_velocity = ZERO;
        // Bank/turn motor off.
        self.dynamics.banking_direction = 0.0;
        self.dynamics.banking_target_velocity = 0.0;
        // Deltas zero.
        self.dynamics.target_linear_delta = ZERO;
        self.dynamics.target_angular_delta = ZERO;
    }
}

/// A carried motor's state is finite: its age, direction and target.
fn is_finite_running(s: &MotorRunningState) -> bool {
    s.age.is_finite()
        && s.direction[0].is_finite()
        && s.direction[1].is_finite()
        && s.direction[2].is_finite()
        && s.target[0].is_finite()
        && s.target[1].is_finite()
        && s.target[2].is_finite()
}

impl VehicleController {
    // =====================================================================
    // Step: the main simulation entry points
    // =====================================================================

    /// One whole step for a host that has no collision steps inside its engine
    /// step: `begin_update` and then `step_once` over the same time, in the place
    /// of Halcyon's VehicleDynamics.Simulate. The body is the host's, for both.
    pub fn step(&mut self, p_timestep: f32, body: &mut dyn VehicleBody) {
        if !self.is_active() {
            return;
        }
        self.begin_update(p_timestep, body);
        self.step_once(p_timestep, body);
    }

    /// The part of a step that runs once per engine step (Update), on the host's
    /// thread, before the engine step: the terms that are events or read the world
    /// (the stale-motor reset, the camera steering, the ground-penetration fix, the
    /// stall check, the motor-height rays). They write the body's velocity and the
    /// state `step_once` reads, and do not move while the engine steps.
    pub fn begin_update(&mut self, p_timestep: f32, body: &mut dyn VehicleBody) {
        if !self.is_active() {
            return;
        }
        self.refresh_snapshot(body);
        let linear_before = body.linear_velocity();
        let angular_before = body.angular_velocity();

        self.frame_num += 1;
        self.body_mass = body.mass();
        self.step_seconds = p_timestep;

        // The Halcyon code smoothed the step 0.8/0.2 per step, and filtered a
        // velocity whose sign flipped since the last step; both made the result
        // depend on the step rate, and at a steady rate the smoothed step is the
        // step.
        let time_step = p_timestep;

        self.read_state(body);

        // Reset motors if stale (more than 1 second since last access).
        self.check_reset_motors(time_step, body);

        // Initialize torque accumulator and stall detection.
        self.torque_init();
        self.clear_linear_motor_stalled();

        self.dynamics.timestep = time_step;

        // InWorldz's camera steering sets the angular motor from the driver's
        // camera before the motors act.
        if self.inworldz() {
            self.simulate_mouselook_input(body);
        }

        // Ground penetration fix: a vehicle whose centre is more than 0.5 m under
        // the ground is lifted back, a bounded speed that goes on until the centre
        // is at the ground, where it ends and takes the vertical speed it gave back
        // off. A vehicle already rising faster than the lift speed is left as it is.
        let ground_height = body.get_terrain_height(body.position());
        let above_ground = body.position()[2] - ground_height;
        if above_ground < laws::MAX_GROUND_PENETRATION {
            self.ground_lifting = true;
        }
        if self.ground_lifting {
            let rising = body.linear_velocity()[2];
            if above_ground >= 0.0 {
                self.ground_lifting = false;
                if rising > 0.0 {
                    self.apply_linear_velocity_change(body, [0.0, 0.0, -rising]);
                }
            } else {
                let lift_speed = om::dotnet_min_f(
                    GROUND_LIFT_BASE + GROUND_LIFT_PER_METRE * -above_ground,
                    GROUND_LIFT_MAX,
                );
                if rising < lift_speed {
                    self.apply_linear_velocity_change(body, [0.0, 0.0, lift_speed - rising]);
                }
            }
        }

        // InWorldz: a boat that runs its leading hull edge onto the ground loses
        // its linear motor.
        if self.inworldz() {
            self.simulate_boat_ground_drag(body);
        }

        // The stall check reads the position change over the step, which is noise
        // inside a collision step: it is made here, once, and the steps read its
        // result. Only the sled's slope assist and InWorldz's motors ask for it.
        if self.inworldz() || kind_of(self.snap.type_code()) == Kind::Sled {
            self.is_linear_motor_stalled(body);
        }

        // InWorldz's motor-height rule: the down rays, and the clock that switches
        // the motors off.
        self.simulate_motor_height(p_timestep, body);

        // The wind is not read here: it is sampled and applied in every collision
        // step (step_core).

        // Any torque added so far is applied now: step_once starts its own
        // accumulator.
        self.torque_fini(body);

        // Save state for next frame.
        self.dynamics.last_position = body.position();
        self.dynamics.timestep = time_step;
        // What this method changed is not the engine's: the engine's last step
        // stays in the difference.
        let linear_now = body.linear_velocity();
        let angular_now = body.angular_velocity();
        self.spike_left_linear =
            om::add(self.spike_left_linear, om::sub(linear_now, linear_before));
        self.spike_left_angular = om::add(
            self.spike_left_angular,
            om::sub(angular_now, angular_before),
        );
    }

    /// The part of a step that runs once per collision step of the engine (Jolt's
    /// step listener) or, for a host with none, once per step after
    /// `begin_update`: the terms that integrate over time. `body` is the host's
    /// view of the body for this step (the C# `_body` swap); its velocity writes are
    /// what the step is.
    pub fn step_once(&mut self, h: f32, body: &mut dyn VehicleBody) {
        if !self.is_active() {
            return;
        }
        self.step_core(h, body);
    }

    /// The share of a per-Halcyon-step constant that a step of the current length
    /// takes.
    fn halcyon_step_share(&self) -> f32 {
        (self.step_seconds as f64 / laws::HALCYON_STEP) as f32
    }

    /// The body's state at the start of a step, in the frames the terms work in.
    /// The C# reads the orientation, the angular velocity and the linear velocity,
    /// in that order.
    fn read_state(&mut self, body: &dyn VehicleBody) {
        self.vframe = self.snap.reference_frame();
        self.rotation = om::quat_mul(body.orientation(), self.vframe);

        let phys_ang_vel = body.angular_velocity();
        let phys_lin_vel = body.linear_velocity();
        self.world_angular_vel = phys_ang_vel;
        self.world_linear_vel = phys_lin_vel;

        // Convert to local coordinates.
        let inv_rotation = om::quat_inverse(self.rotation);
        self.local_angular_vel = om::mul_quat(self.world_angular_vel, inv_rotation);
        self.local_linear_vel = om::mul_quat(self.world_linear_vel, inv_rotation);
        self.raw_world_angular_vel = phys_ang_vel;
        self.raw_world_linear_vel = phys_lin_vel;
        self.raw_local_linear_vel = om::mul_quat(phys_lin_vel, inv_rotation);
    }

    fn step_core(&mut self, h: f32, body: &mut dyn VehicleBody) {
        self.step_seconds = h;

        // Read current state from the physics engine.
        self.read_state(body);

        // Halcyon's cut of a spike the engine's contacts put into the vehicle's
        // velocity.
        if self.settings.spike_mitigation_on()
            && self.mitigate_physx_spikes
            && self.mitigate_physx_spiking(h, body)
        {
            self.read_state(body);
        }

        self.torque_init();

        // Deflection + sled run in the order Angular -> Linear -> Sled, BEFORE
        // hover.
        if self.settings.do_angular_deflection {
            self.simulate_angular_deflection(h, body);
        }
        if self.settings.do_linear_deflection {
            self.simulate_linear_deflection(h, body);
        }
        // (The sled's slope assist is an acceleration inside the linear motor and
        // friction step.)

        // Hover: maintain target height above terrain/water/global.
        self.simulate_hover(h, body);

        // Vertical attractor and banking.
        self.attractor_change = ZERO;
        let mut tilt = 0.0f32;
        if self.settings.do_vertical_attractor {
            tilt = self.simulate_vertical_attractor(h);
            // InWorldz: with the attractor off its tilt is 0, which banking reads.
            if self.inworldz()
                && self.snap.float_at(params::F_ATTR_TS) >= self.settings.max_attract_timescale
            {
                tilt = 0.0;
            }
        }

        // InWorldz: the wind, or the water's current, at the vehicle's position
        // pushes it (before the motors), sampled and applied in every collision
        // step with the step's own length.
        self.simulate_wind(h, body);

        // Motors and friction, linear and angular, then the banking turn motor.
        self.simulate_linear_motor_and_friction(
            h,
            self.settings.do_motors,
            self.settings.do_linear_friction,
            body,
        );
        // InWorldz: the rate banking asks for is set before the angular motor.
        if self.inworldz() {
            self.simulate_banking(h, tilt, self.settings.do_vertical_attractor, body);
        }
        let angularz = self.simulate_angular_motor_and_friction(
            h,
            self.settings.do_motors,
            self.settings.do_angular_friction,
            body,
        );
        let banking = if !self.inworldz() && self.settings.do_vertical_attractor {
            self.simulate_banking(h, tilt, true, body)
        } else {
            0.0
        };
        self.motor_torque_vel_change =
            om::add(self.motor_torque_vel_change, [0.0, 0.0, angularz + banking]);

        // Apply gravity manually (the engine spreads it over the step).
        self.apply_gravity(body);

        // Apply the accumulated torque.
        self.torque_fini(body);

        // Save state for next frame.
        self.dynamics.local_linear_velocity = self.local_linear_vel;
        self.dynamics.local_angular_velocity = self.local_angular_vel;
        self.remember_velocities_for_spike_check(body);
    }

    fn remember_velocities_for_spike_check(&mut self, body: &dyn VehicleBody) {
        self.spike_left_linear = body.linear_velocity();
        self.spike_left_angular = body.angular_velocity();
        self.spike_left_valid = true;
    }

    /// True if it changed the body's velocities (the caller reads the state again).
    /// It compares the vehicle's velocity with the one it left the previous step
    /// with, over the engine's changes in the last 15.6 ms.
    fn mitigate_physx_spiking(&mut self, h: f32, body: &mut dyn VehicleBody) -> bool {
        if !self.spike_left_valid || h <= 0.0 {
            return false;
        }
        let inverse = om::quat_inverse(self.rotation);
        let engine_linear = om::mul_quat(
            om::sub(self.world_linear_vel, self.spike_left_linear),
            inverse,
        );
        let engine_angular = om::mul_quat(
            om::sub(self.world_angular_vel, self.spike_left_angular),
            inverse,
        );

        self.spike_newest = (self.spike_newest + 1) % SPIKE_HISTORY as i32;
        self.spike_seconds[self.spike_newest as usize] = h;
        self.spike_dvz[self.spike_newest as usize] = engine_linear[2];
        self.spike_dwy[self.spike_newest as usize] = engine_angular[1];
        if self.spike_count < SPIKE_HISTORY as i32 {
            self.spike_count += 1;
        }

        // The engine's change over the last 15.6 ms (at least the newest step).
        let mut span = 0.0f32;
        let mut dvz = 0.0f32;
        let mut dwy = 0.0f32;
        let mut i = 0i32;
        while i < self.spike_count && span < laws::MIN_PHYSICS_TIMESTEP {
            let k =
                ((self.spike_newest - i + SPIKE_HISTORY as i32) % SPIKE_HISTORY as i32) as usize;
            span += self.spike_seconds[k];
            dvz += self.spike_dvz[k];
            dwy += self.spike_dwy[k];
            i += 1;
        }

        // How far the vehicle has tipped from level: the angle between its up axis
        // and the world's.
        let up_z = om::math_clamp_f(om::mul_quat(om::UNIT_Z, self.rotation)[2], -1.0, 1.0);
        let tilt = f64::from(up_z).acos() as f32;
        let angular_accel =
            dwy / span * ((std::f64::consts::PI - f64::from(tilt)) / std::f64::consts::PI) as f32;
        let linear_accel = dvz / span;

        let mut changed = false;
        if angular_accel.abs() > SPIKE_ANGULAR_LIMIT {
            let mut local = om::mul_quat(self.world_angular_vel, inverse);
            local[2] = 0.0;
            let current = body.angular_velocity();
            body.set_angular_velocity(om::sub(current, om::mul_quat(local, self.rotation)));
            self.spike_angular_cuts += 1;
            changed = true;
        }
        if linear_accel > SPIKE_LINEAR_LIMIT {
            let mut local = om::mul_quat(self.world_linear_vel, inverse);
            local[0] = 0.0;
            local[1] *= 0.5;
            let current = body.linear_velocity();
            body.set_linear_velocity(om::sub(current, om::mul_quat(local, self.rotation)));
            self.spike_linear_cuts += 1;
            changed = true;
        }
        if changed {
            self.spike_count = 0; // the history spoke of a velocity that is gone
        }
        changed
    }

    // =====================================================================
    // Torque accumulator (Halcyon pattern)
    // =====================================================================

    fn torque_init(&mut self) {
        self.accum_torque_vel_change = ZERO;
        self.accum_torque_impulse = ZERO;
        self.motor_torque_vel_change = ZERO;
    }

    /// Add torque as a velocity change (mass-independent, instant).
    pub fn add_torque_velocity_change(&mut self, torque: Vec3) {
        self.accum_torque_vel_change = om::add(self.accum_torque_vel_change, torque);
    }

    /// Add a torque (mass-dependent), which the step turns into the change of
    /// angular velocity it makes over the step. It is never handed to the engine as
    /// a torque: the engine applies an accumulated torque in every collision step
    /// and clears it only after the last, so a torque added from inside a collision
    /// step would turn the body again in each later step.
    pub fn add_torque_impulse(&mut self, torque: Vec3) {
        self.accum_torque_impulse = om::add(self.accum_torque_impulse, torque);
    }

    /// Apply all accumulated torques at the end of the step.
    fn torque_fini(&mut self, body: &mut dyn VehicleBody) {
        // Clean up near-zero values (a change per Halcyon step: a step takes its
        // share of the limit).
        let tiny = laws::MIN_PHYSICS_FORCE * self.halcyon_step_share();
        if self.accum_torque_vel_change[0].abs() < tiny {
            self.accum_torque_vel_change[0] = 0.0;
        }
        if self.accum_torque_vel_change[1].abs() < tiny {
            self.accum_torque_vel_change[1] = 0.0;
        }
        if self.accum_torque_vel_change[2].abs() < tiny {
            self.accum_torque_vel_change[2] = 0.0;
        }
        if self.accum_torque_impulse[0].abs() < laws::MIN_PHYSICS_FORCE {
            self.accum_torque_impulse[0] = 0.0;
        }
        if self.accum_torque_impulse[1].abs() < laws::MIN_PHYSICS_FORCE {
            self.accum_torque_impulse[1] = 0.0;
        }
        if self.accum_torque_impulse[2].abs() < laws::MIN_PHYSICS_FORCE {
            self.accum_torque_impulse[2] = 0.0;
        }

        // Apply velocity change torques (direct angular velocity modification).
        let vel_change = om::add(self.accum_torque_vel_change, self.motor_torque_vel_change);
        if vel_change != ZERO {
            let current = body.angular_velocity();
            body.set_angular_velocity(om::add(current, vel_change));
        }

        // Apply torques as the angular velocity change they make over the step
        // (mass-scaled). The C# reads the angular velocity before the change it
        // works out (which reads the orientation and the inertia), so the reads go
        // in that order here.
        if self.accum_torque_impulse != ZERO {
            let scaled = om::mul(self.accum_torque_impulse, self.step_seconds);
            let current = body.angular_velocity();
            let change = self.angular_change_of(scaled, body);
            body.set_angular_velocity(om::add(current, change));
        }
    }

    /// The change of angular velocity an angular impulse makes: to the body's axes,
    /// through the inverse of its principal moments, and back to the world.
    fn angular_change_of(&self, angular_impulse: Vec3, body: &dyn VehicleBody) -> Vec3 {
        let body_rotation = body.orientation();
        let mut local = om::mul_quat(angular_impulse, om::quat_inverse(body_rotation));
        let inertia = body.inertia_diagonal();
        local = [
            if inertia[0] > 0.0 {
                local[0] / inertia[0]
            } else {
                0.0
            },
            if inertia[1] > 0.0 {
                local[1] / inertia[1]
            } else {
                0.0
            },
            if inertia[2] > 0.0 {
                local[2] / inertia[2]
            } else {
                0.0
            },
        ];
        om::mul_quat(local, body_rotation)
    }

    /// Apply an instant linear velocity change (mass-independent, central).
    fn apply_linear_velocity_change(&mut self, body: &mut dyn VehicleBody, delta_v: Vec3) {
        // The linear motor's offset turn is applied separately (motor_offset_turn);
        // the velocity change is central.
        let current = body.linear_velocity();
        body.set_linear_velocity(om::add(current, delta_v));
    }

    // =====================================================================
    // Stall detection
    // =====================================================================

    fn clear_linear_motor_stalled(&mut self) {
        self.linear_motor_stalled = false;
        self.linear_motor_stall_checked = false;
    }

    /// Detect if the vehicle is jammed against an obstacle. The position's rate of
    /// change is smoothed with a time constant, the same smoothing over a span of
    /// time whatever the step; a motor starting fresh is assumed not stalled.
    fn is_linear_motor_stalled(&mut self, body: &dyn VehicleBody) -> bool {
        stall_check(
            &mut self.linear_motor_stalled,
            &mut self.linear_motor_stall_checked,
            &mut self.dynamics.short_term_position_delta,
            body,
            self.dynamics.last_position,
            self.dynamics.timestep,
            self.world_linear_vel,
            self.dynamics.angular_decay_index,
            self.dynamics.linear_decay_index,
        )
    }
}

/// The stall check's state and the context it reads, so the Halcyon linear motor's
/// step loop can run it through a closure without borrowing the controller (the
/// loop writes the controller's dynamics as it goes). The loop keeps this beside
/// the controller's own stall state and writes it back when it is done.
struct MotorStallProbe {
    stalled: bool,
    checked: bool,
    stpd: Vec3,
    /// The linear decay clock as the stall check reads it (the controller's field,
    /// mirrored while the loop runs).
    clock: f32,
    last_position: Vec3,
    time_step: f32,
    world_linear_vel: Vec3,
    angular_decay_index: f32,
}

impl MotorStallProbe {
    fn check(&mut self, body: &dyn VehicleBody) -> bool {
        stall_check(
            &mut self.stalled,
            &mut self.checked,
            &mut self.stpd,
            body,
            self.last_position,
            self.time_step,
            self.world_linear_vel,
            self.angular_decay_index,
            self.clock,
        )
    }
}

/// The stall check itself: the position's rate of change smoothed with a time
/// constant, and a motor starting fresh (both decay clocks past "engaged") assumed
/// not stalled. Shared by the controller's own check and the Halcyon motor's probe.
#[allow(clippy::too_many_arguments)]
fn stall_check(
    stalled: &mut bool,
    checked: &mut bool,
    stpd: &mut Vec3,
    body: &dyn VehicleBody,
    last_position: Vec3,
    time_step: f32,
    world_linear_vel: Vec3,
    angular_decay_index: f32,
    linear_decay_index: f32,
) -> bool {
    let currpos = body.position();
    let posdelta = om::sub(currpos, last_position);
    let currspeed = om::len(world_linear_vel);

    if !*checked {
        // 1 - e^(-timeStep / StallSmoothing), the time constant form of the old
        // per-step 0.8 / 0.2.
        let share = 1.0 - (f64::from(-time_step / STALL_SMOOTHING).exp() as f32);
        let rate = om::div_scalar(posdelta, time_step);
        let diff = om::sub(rate, *stpd);
        *stpd = om::add(*stpd, om::mul(diff, share));
        *checked = true;

        // If either motor is starting fresh, assume not stalled.
        if linear_decay_index > laws::THRESHOLD_LINEAR_MOTOR_ENGAGED
            && angular_decay_index > laws::THRESHOLD_ANGULAR_MOTOR_ENGAGED
        {
            let stspeed = om::len(*stpd);
            if stspeed < currspeed * 0.5 && currspeed >= laws::THRESHOLD_LINEAR_MOTOR_UNSTUCK {
                *stalled = true;
            }
        }
    }
    *stalled
}

/// The motor step on one axis. Where the decay clock reads negative (InWorldz's
/// delay) the motor holds its whole grip until the clock reaches zero and decays
/// from there; everywhere else it is [`solver::step`].
#[allow(clippy::too_many_arguments)]
fn motor_step(
    v0: f64,
    motor: f64,
    motor_timescale: f64,
    decay_timescale: f64,
    age: f64,
    friction_timescale: f64,
    h: f64,
    accel: f64,
) -> f64 {
    if age < 0.0 {
        let delay = -age;
        if h <= delay {
            return solver::step_full_grip(
                v0,
                motor,
                motor_timescale,
                friction_timescale,
                h,
                accel,
            );
        }
        let v =
            solver::step_full_grip(v0, motor, motor_timescale, friction_timescale, delay, accel);
        return solver::step(
            v,
            motor,
            motor_timescale,
            decay_timescale,
            0.0,
            friction_timescale,
            h - delay,
            accel,
        );
    }
    solver::step(
        v0,
        motor,
        motor_timescale,
        decay_timescale,
        age,
        friction_timescale,
        h,
        accel,
    )
}

impl VehicleController {
    // =====================================================================
    // The questions a host asks between steps, and the rest / hold steps
    // =====================================================================

    /// True when nothing in the vehicle would move a vehicle at rest: no motor
    /// pulling, hover and the attractor done. A host may then let the body sleep
    /// and call [`Self::rest`] instead of [`Self::step`]. A vehicle with a
    /// mouselook steer or bank flag (or, under InWorldz, a mouse-point or
    /// react-to-wind/currents flag) is never idle.
    pub fn is_idle(&mut self, body: &mut dyn VehicleBody) -> bool {
        self.refreshed(body)
            && (self.snap.flags() & (params::MOUSELOOK_STEER | params::MOUSELOOK_BANK)) == 0
            && !(self.inworldz()
                && (self.snap.flags()
                    & (params::MOUSE_POINT_STEER
                        | params::MOUSE_POINT_BANK
                        | params::REACT_TO_WIND
                        | params::REACT_TO_CURRENTS))
                    != 0)
            && motor_idle(
                self.dynamics.linear_direction,
                self.snap.vector_at(params::V_LIN_DECAY),
                self.dynamics.linear_decay_index,
            )
            && motor_idle(
                self.dynamics.angular_direction,
                self.snap.vector_at(params::V_ANG_DECAY),
                self.dynamics.angular_decay_index,
            )
            && self.hover_idle(body)
            && self.attractor_idle(body)
    }

    /// The rest rule: true when the vehicle rests on something, is idle, moves
    /// slower than the rest speed, and the steady speed the motor-and-friction
    /// equation gives on each axis is also below it.
    pub fn holds_at_rest(&mut self, body: &mut dyn VehicleBody) -> bool {
        self.refresh_snapshot(body);
        let rest = self.settings.rest_speed;
        // A vehicle in the air is not at rest.
        if rest <= 0.0 || !self.is_active() || !body.has_collision() || !self.is_idle(body) {
            return false;
        }
        if om::len(body.linear_velocity()) >= rest || om::len(body.angular_velocity()) >= rest {
            return false;
        }
        om::len(self.steady_speed(body)) < rest
    }

    /// The steady velocity, on each vehicle axis, that the linear motor and
    /// friction equation settles at from the vehicle's present pose and motor
    /// grip, with gravity along the axis the vehicle rests on taken by the
    /// support.
    fn steady_speed(&mut self, body: &mut dyn VehicleBody) -> Vec3 {
        self.refresh_snapshot(body);
        self.rotation = om::quat_mul(body.orientation(), self.snap.reference_frame());
        let inv_rotation = om::quat_inverse(self.rotation);
        let gravity = body.gravity();
        let share = self.gravity_share(body);
        let sled = self.sled_assist(body);
        let mut accel = om::add(om::mul_quat(om::mul(gravity, share), inv_rotation), sled);
        if body.has_collision() {
            // What it rests on takes the gravity along the axis nearest the
            // vertical: the largest share of world up along it.
            let up = om::mul_quat(om::UNIT_Z, inv_rotation);
            let ax = up[0].abs();
            let ay = up[1].abs();
            let az = up[2].abs();
            if az >= ax && az >= ay {
                accel[2] = 0.0;
            } else if ay >= ax {
                accel[1] = 0.0;
            } else {
                accel[0] = 0.0;
            }
        }
        let motor = self.dynamics.linear_direction;
        let motor_ts = self.snap.vector_at(params::V_LIN_TS);
        let decay_ts = self.snap.vector_at(params::V_LIN_DECAY);
        let friction_ts = if self.settings.do_linear_friction {
            self.snap.vector_at(params::V_LIN_FRIC)
        } else {
            FRICTION_OFF
        };
        let age = f64::from(self.dynamics.linear_decay_index);
        [
            steady_on_axis(
                f64::from(accel[0]),
                f64::from(motor[0]),
                f64::from(motor_ts[0]),
                f64::from(decay_ts[0]),
                age,
                f64::from(friction_ts[0]),
            ) as f32,
            steady_on_axis(
                f64::from(accel[1]),
                f64::from(motor[1]),
                f64::from(motor_ts[1]),
                f64::from(decay_ts[1]),
                age,
                f64::from(friction_ts[1]),
            ) as f32,
            steady_on_axis(
                f64::from(accel[2]),
                f64::from(motor[2]),
                f64::from(motor_ts[2]),
                f64::from(decay_ts[2]),
                age,
                f64::from(friction_ts[2]),
            ) as f32,
        ]
    }

    fn refreshed(&mut self, body: &mut dyn VehicleBody) -> bool {
        self.refresh_snapshot(body);
        true
    }

    /// The attractor has nothing left to do when it is off, the vehicle is upright
    /// to within [`ATTRACTOR_IDLE_ANGLE`], or it rests on something that holds its
    /// tilt.
    fn attractor_idle(&self, body: &dyn VehicleBody) -> bool {
        if self.snap.float_at(params::F_ATTR_TS) >= self.settings.max_attract_timescale
            || body.has_collision()
        {
            return true;
        }
        let rotation = om::quat_mul(body.orientation(), self.snap.reference_frame());
        f64::from(om::mul_quat(om::UNIT_Z, rotation)[2]) >= ATTRACTOR_IDLE_ANGLE.cos()
    }

    /// A vehicle this close to its hover height has nothing left for hover to do.
    fn hover_idle(&self, body: &dyn VehicleBody) -> bool {
        let Some((target_z, up_only)) = self.hover_target(body) else {
            return true;
        };
        let error = target_z - body.position()[2];
        error.abs() < HOVER_IDLE_HEIGHT || (up_only && error <= 0.0)
    }

    /// A step in which the body is asleep and the vehicle idle: time passes for the
    /// motors' decay, and the body is left alone.
    pub fn rest(&mut self, p_timestep: f32, body: &mut dyn VehicleBody) {
        if !self.is_active() {
            return;
        }
        self.refresh_snapshot(body);
        self.dynamics.last_access_tod = (self.clock)();
        self.dynamics.linear_decay_index += p_timestep;
        self.dynamics.angular_decay_index += p_timestep;
        self.hover_carry = None;
        self.attractor_carry = None;
        self.owns_roll = false;
        self.angular_deflection_rate = ZERO;
    }

    /// A step in which the rest rule holds: time passes as in [`Self::rest`], the
    /// vehicle's gravity stays on the body, and its velocity is set to zero, so the
    /// engine can let it sleep.
    pub fn hold(&mut self, p_timestep: f32, body: &mut dyn VehicleBody) {
        if !self.is_active() {
            return;
        }
        self.refresh_snapshot(body);
        self.rest(p_timestep, body);
        self.apply_gravity(body);
        body.set_linear_velocity(ZERO);
        body.set_angular_velocity(ZERO);
    }

    // =====================================================================
    // Gravity and buoyancy
    // =====================================================================

    /// The buoyancy the vehicle has: its VEHICLE_BUOYANCY, except that InWorldz
    /// makes a value from 0.977 up to (not including) 1 into 1 ("Legacy grid
    /// hack"), constrained to the gravity multiplier extent.
    fn buoyancy(&self, body: &dyn VehicleBody) -> f32 {
        let buoyancy = self.snap.float_at(params::F_BUOY);
        if !self.inworldz() {
            return buoyancy;
        }
        let mut extent = body.gravity_multiplier().abs();
        if extent == 0.0 {
            extent = 1.0;
        }
        let buoyancy = om::clamp(buoyancy, -extent, extent);
        if (LEGACY_FLOAT_BUOYANCY..1.0).contains(&buoyancy) {
            return 1.0;
        }
        buoyancy
    }

    /// The vehicle's weight in units of the region's gravity before the ground
    /// factor: 1 - buoyancy; under InWorldz the gravity multiplier less the
    /// buoyancy. Second Life's vehicles ignore the multiplier.
    fn gravity_base(&self, buoyancy: f32, body: &dyn VehicleBody) -> f32 {
        let multiplier = if self.inworldz() {
            body.gravity_multiplier()
        } else {
            1.0
        };
        multiplier - buoyancy
    }

    /// The share of the world's gravity the vehicle feels: 1 - buoyancy, times the
    /// ground factor for a ground vehicle touching something. With hover on and
    /// HOVER_UP_ONLY, buoyancy vanishes above the hover height.
    fn gravity_share(&self, body: &dyn VehicleBody) -> f32 {
        if self.hover_turns_gravity_off(body) {
            return 0.0;
        }
        let mut buoyancy = self.buoyancy(body);
        if let Some((target_z, up_only)) = self.hover_target(body)
            && up_only
            && !self.inworldz()
            && body.position()[2] > target_z
        {
            buoyancy = 0.0;
        }
        let mut share = self.gravity_base(buoyancy, body);
        if self.ground_vehicle() && body.has_collision() {
            share *= self.ground_gravity_factor;
        }
        share
    }

    /// The vehicle's gravity: the engine applies its share over the step, spread
    /// over the step as for any body.
    fn apply_gravity(&self, body: &mut dyn VehicleBody) {
        let share = self.gravity_share(body);
        body.set_gravity_factor(share);
    }

    /// The gravity share under the hover height: 1 - buoyancy, times the ground
    /// factor for a ground vehicle touching.
    fn gravity_share_below(&self, body: &dyn VehicleBody) -> f32 {
        if self.hover_turns_gravity_off(body) {
            return 0.0;
        }
        let mut share = self.gravity_base(self.buoyancy(body), body);
        if self.ground_vehicle() && body.has_collision() {
            share *= self.ground_gravity_factor;
        }
        share
    }

    /// The gravity share over the hover height with HOVER_UP_ONLY, where buoyancy
    /// vanishes.
    fn gravity_share_above(&self, body: &dyn VehicleBody) -> f32 {
        if self.inworldz() {
            // Buoyancy does not vanish above the height under InWorldz.
            return self.gravity_share_below(body);
        }
        let mut share = 1.0;
        if self.ground_vehicle() && body.has_collision() {
            share *= self.ground_gravity_factor;
        }
        share
    }

    /// InWorldz: while hover acts the vehicle has no gravity, whatever its
    /// buoyancy.
    fn hover_turns_gravity_off(&self, body: &dyn VehicleBody) -> bool {
        self.inworldz() && self.hover_target(body).is_some()
    }

    /// Hover hands the body back its true vertical velocity (what the last move
    /// left out) when it stops acting.
    fn let_go_of_hover(&mut self, body: &mut dyn VehicleBody) {
        if let Some(carry) = self.hover_carry
            && carry != 0.0
        {
            self.apply_linear_velocity_change(body, [0.0, 0.0, carry as f32]);
        }
        self.hover_carry = None;
    }

    /// The height hover holds the vehicle at, and whether it only pushes up.
    /// `None` when hover is off (its timescale at the "off" value, or the legacy
    /// rule). The C# reads the position, then the water and terrain heights (the
    /// higher of the two unless a flag picks one).
    fn hover_target(&self, body: &dyn VehicleBody) -> Option<(f32, bool)> {
        let hover_height = self.snap.float_at(params::F_HOVER_H);
        let hover_timescale = self.snap.float_at(params::F_HOVER_TS);
        let mut up_only = (self.snap.flags() & params::HOVER_UP_ONLY) != 0;

        // InWorldz: a buoyant up-only hover is a plain hover (it pushes the
        // vehicle down to its height like an ordinary hover).
        if up_only && self.inworldz() && self.buoyancy(body) > 0.0 {
            up_only = false;
        }

        // If timescale is effectively disabled, skip.
        if hover_timescale >= self.settings.max_hover_timescale {
            return None;
        }
        // InWorldz: a height of zero or below with efficiency zero is no hover.
        if self.inworldz() && self.snap.hover_off_by_legacy() {
            return None;
        }

        let pos = body.position();
        let flags = self.snap.flags();
        let target_base = if (flags & params::HOVER_GLOBAL_HEIGHT) != 0 {
            // Global = absolute height, hover height is the target.
            0.0
        } else if (flags & params::HOVER_WATER_ONLY) != 0
            && (flags & params::HOVER_TERRAIN_ONLY) == 0
        {
            body.get_water_level(pos)
        } else if (flags & params::HOVER_TERRAIN_ONLY) != 0
            && (flags & params::HOVER_WATER_ONLY) == 0
        {
            body.get_terrain_height(pos)
        } else {
            // Neither flag, or both: the higher of terrain and water.
            om::dotnet_max_f(body.get_terrain_height(pos), body.get_water_level(pos))
        };
        Some((target_base + hover_height, up_only))
    }
}

/// A motor pull below [`IDLE_MOTOR_SPEED`] on every axis cannot move a vehicle at
/// rest.
fn motor_idle(direction: Vec3, decay_ts: Vec3, age: f32) -> bool {
    let age = f64::from(age);
    solver::grip(
        age,
        f64::from(om::dotnet_max_f(decay_ts[0], laws::MIN_PHYSICS_TIMESTEP)),
    ) * f64::from(direction[0].abs())
        < f64::from(IDLE_MOTOR_SPEED)
        && solver::grip(
            age,
            f64::from(om::dotnet_max_f(decay_ts[1], laws::MIN_PHYSICS_TIMESTEP)),
        ) * f64::from(direction[1].abs())
            < f64::from(IDLE_MOTOR_SPEED)
        && solver::grip(
            age,
            f64::from(om::dotnet_max_f(decay_ts[2], laws::MIN_PHYSICS_TIMESTEP)),
        ) * f64::from(direction[2].abs())
            < f64::from(IDLE_MOTOR_SPEED)
}

/// The size of the steady speed of the motor-and-friction equation on one axis.
#[allow(clippy::too_many_arguments)]
fn steady_on_axis(
    accel: f64,
    motor: f64,
    motor_ts: f64,
    decay_ts: f64,
    age: f64,
    friction_ts: f64,
) -> f64 {
    let grip = solver::grip(age, decay_ts.max(solver::MIN_TIMESTEP_SCALE));
    let pull = grip / motor_ts.max(solver::MIN_TIMESTEP_SCALE);
    let rate = pull + solver::friction_rate(friction_ts.max(solver::MIN_TIMESTEP_SCALE));
    let drive = pull * motor + accel;
    if rate <= 0.0 {
        return if drive == 0.0 { 0.0 } else { f64::INFINITY };
    }
    (drive / rate).abs()
}

/// When, within a step of `h`, a spring from `e0 < 0` that ends above zero first
/// reaches zero (by bisection: the spring is monotonic up to its first crossing).
fn up_only_crossing(e0: f64, v0: f64, timescale: f64, efficiency: f64, h: f64) -> f64 {
    let mut lo = 0.0;
    let mut hi = h;
    for _ in 0..UP_ONLY_CROSSING_ITERATIONS {
        let mid = 0.5 * (lo + hi);
        if solver::spring_step(e0, v0, timescale, efficiency, mid).0 < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

impl VehicleController {
    // =====================================================================
    // Deflection and the sled's slope assist
    // =====================================================================

    /// Angular deflection (weathervane): the nose turns toward the velocity's
    /// direction. The rate it asks for replaces the last step's, so it is a rate,
    /// not a push that builds up. Under InWorldz, Halcyon's push law acts instead
    /// ([`Self::simulate_angular_deflection_inworldz`]).
    fn simulate_angular_deflection(&mut self, h: f32, body: &dyn VehicleBody) {
        if self.inworldz() {
            self.simulate_angular_deflection_inworldz(h, body);
            return;
        }
        let mut rate = ZERO;
        let timescale = self.snap.float_at(params::F_ANG_DEF_TS);
        let efficiency = self.snap.float_at(params::F_ANG_DEF_EFF);
        let speed = om::len(self.raw_world_linear_vel);
        if timescale < laws::MAX_TIMESTEP_SCALE
            && efficiency > 0.0
            && speed >= laws::THRESHOLD_DEFLECTION_SPEED
        {
            let forward = om::mul_quat(om::UNIT_X, self.rotation);
            let mut heading = om::div_scalar(self.raw_world_linear_vel, speed);
            if om::dot(forward, heading) < 0.0 {
                heading = om::neg(heading);
            }
            let axis = om::cross(forward, heading);
            let sin = om::len(axis);
            if sin > MIN_TURN_SINE {
                // A vehicle moving backwards turns its tail, not its nose, toward
                // its velocity (the heading above is flipped for that).
                let angle = f64::from(sin).atan2(f64::from(om::dot(forward, heading)));
                let speed_share = f64::from(om::dotnet_min_f(speed, self.settings.reference_speed))
                    / f64::from(self.settings.reference_speed);
                let exp_arg =
                    -f64::from(efficiency) * speed_share * f64::from(h) / f64::from(timescale);
                let turn = angle * (1.0 - exp_arg.exp());
                rate = om::mul(om::div_scalar(axis, sin), (turn / f64::from(h)) as f32);
            }
        }
        self.motor_torque_vel_change = om::add(
            self.motor_torque_vel_change,
            om::sub(rate, self.angular_deflection_rate),
        );
        self.angular_deflection_rate = rate;
    }

    /// InWorldz's angular deflection: Halcyon's push of angular velocity each step
    /// (not a share of the remaining angle but a speed-scaled log of the angle),
    /// zero while the linear motor is stalled, and applied only when one of its
    /// components is at least pi / 512. It is a push, so nothing of the last step
    /// is taken back.
    fn simulate_angular_deflection_inworldz(&mut self, h: f32, body: &dyn VehicleBody) {
        let timescale = self.snap.float_at(params::F_ANG_DEF_TS);
        let efficiency = self.snap.float_at(params::F_ANG_DEF_EFF);
        let push = laws::angular_deflection_push(
            self.rotation,
            self.world_linear_vel,
            self.local_linear_vel,
            self.world_angular_vel,
            timescale,
            efficiency,
            h,
            self.settings.reference_speed,
        );
        if push == ZERO {
            return;
        }
        if self.is_linear_motor_stalled(body) {
            return;
        }
        // pi / 512 per Halcyon step.
        let least = laws::THRESHOLD_ANGULAR_MOTOR_DELTA_V * self.halcyon_step_share();
        if push[0].abs() >= least || push[1].abs() >= least || push[2].abs() >= least {
            self.add_torque_velocity_change(push);
        }
    }

    /// Linear deflection: the velocity rotates toward the vehicle's x axis, keeping
    /// its speed, the timescale the time constant of the exponential decay toward
    /// full deflection. With NO_DEFLECTION_UP only the horizontal part turns (and
    /// under InWorldz the upward part of the change is dropped, a downward part
    /// still deflecting).
    fn simulate_linear_deflection(&mut self, h: f32, body: &mut dyn VehicleBody) {
        let timescale = self.snap.float_at(params::F_LIN_DEF_TS);
        let efficiency = self.snap.float_at(params::F_LIN_DEF_EFF);
        if timescale >= laws::MAX_TIMESTEP_SCALE || efficiency <= 0.0 {
            return;
        }
        let share = 1.0 - (f64::from(-efficiency * h / timescale).exp() as f32);
        let forward = om::mul_quat(om::UNIT_X, self.rotation);
        // A vehicle backing along its nose axis is turned toward the end of the
        // axis it is travelling toward, not the nose (turned toward the nose it
        // would be an unstable balance).
        let horizontal_only =
            !self.inworldz() && (self.snap.flags() & params::NO_DEFLECTION_UP) != 0;
        let heading = if horizontal_only {
            [
                self.raw_world_linear_vel[0],
                self.raw_world_linear_vel[1],
                0.0,
            ]
        } else {
            self.raw_world_linear_vel
        };
        let along = if horizontal_only {
            [forward[0], forward[1], 0.0]
        } else {
            forward
        };
        let toward = if om::dot(heading, along) < 0.0 {
            om::neg(forward)
        } else {
            forward
        };
        let mut change;
        if (self.snap.flags() & params::NO_DEFLECTION_UP) == 0 {
            change = deflection(self.raw_world_linear_vel, toward, share);
        } else if self.inworldz() {
            // "Stop any upward deflection": the upward part of the change only is
            // zeroed, so a downward part still deflects.
            change = deflection(self.raw_world_linear_vel, toward, share);
            if change[2] > 0.0 {
                change[2] = 0.0;
            }
        } else {
            change = horizontal_deflection(self.raw_world_linear_vel, toward, share);
        }
        // InWorldz applies the push only if some part of it is more than 0.005 m/s
        // in a step, which keeps a vehicle at rest from being pushed about by a nose
        // a fraction of a degree off its velocity. The 0.005 is per 15 ms step, so a
        // step of h seconds takes h / 15 ms of it.
        let least =
            laws::THRESHOLD_LINEAR_MOTOR_DELTA_V * (f64::from(h) / laws::HALCYON_STEP) as f32;
        if self.inworldz()
            && change[0].abs() <= least
            && change[1].abs() <= least
            && change[2].abs() <= least
        {
            change = ZERO;
        }
        if change != ZERO {
            self.apply_linear_velocity_change(body, change);
            // InWorldz applies the deflection through the motor's offset, like every
            // linear force.
            if self.inworldz() {
                let turn = self.motor_offset_turn(change, body);
                self.motor_torque_vel_change = om::add(self.motor_torque_vel_change, turn);
            }
        }
    }

    /// InWorldz's boat ground drag: a boat or sailboat with HOVER_WATER_ONLY (and
    /// not HOVER_TERRAIN_ONLY) that moves faster than 0.005 m/s and has the hull
    /// edge that leads its motion at or under the terrain has its linear motor
    /// killed, its decay clock put on the "off" clock and its target on zero.
    fn simulate_boat_ground_drag(&mut self, body: &dyn VehicleBody) {
        let kind = kind_of(self.snap.type_code());
        if (kind != Kind::Boat && kind != Kind::Sailboat)
            || (self.snap.flags() & params::HOVER_WATER_ONLY) == 0
            || (self.snap.flags() & params::HOVER_TERRAIN_ONLY) != 0
            || om::len(self.local_linear_vel) <= laws::THRESHOLD_LINEAR_MOTOR_DELTA_V
        {
            return;
        }
        let Some((center, half)) = body.try_get_bounds() else {
            return;
        };
        if laws::boat_leading_edge_on_ground(
            self.local_linear_vel,
            body.position(),
            self.rotation,
            center,
            half,
            &|x, y| body.get_terrain_height([x, y, 0.0]),
        ) {
            self.dynamics.linear_decay_index = laws::MOTOR_OFF_CLOCK;
            self.dynamics.linear_target_velocity = ZERO;
        }
    }

    /// The sled's slope assist: an acceleration along the sled's nose of
    /// `k g sqrt(|sin pitch|)` (nose down; nose up, a tenth of it, still pushing
    /// down the slope), zero under the deflection angle or while stalled.
    fn sled_assist(&mut self, body: &dyn VehicleBody) -> Vec3 {
        if kind_of(self.snap.type_code()) != Kind::Sled {
            return ZERO;
        }
        // Sin of the pitch, nose down positive.
        let nose_down = -om::mul_quat(om::UNIT_X, self.rotation)[2];
        if nose_down.abs() <= laws::THRESHOLD_DEFLECTION_ANGLE || self.is_linear_motor_stalled(body)
        {
            return ZERO;
        }
        let mut accel = self.settings.sled_assist
            * body.gravity()[2].abs()
            * (f64::from(nose_down.abs()).sqrt() as f32);
        if nose_down < 0.0 {
            accel *= -SLED_UPHILL_SHARE;
        }
        [accel, 0.0, 0.0]
    }

    // =====================================================================
    // Hover
    // =====================================================================

    /// Hover: the vehicle springs toward its hover height over terrain, water or
    /// the global height. HOVER_UP_ONLY: hover does not push down; above its height
    /// it does nothing (and buoyancy vanishes there). Under InWorldz, Halcyon's
    /// hover law acts instead.
    fn simulate_hover(&mut self, h: f32, body: &mut dyn VehicleBody) {
        let Some((target_z, up_only)) = self.hover_target(body) else {
            self.let_go_of_hover(body);
            return;
        };
        let timescale = self.snap.float_at(params::F_HOVER_TS);
        let efficiency = self.snap.float_at(params::F_HOVER_EFF);
        if self.inworldz() {
            self.simulate_hover_inworldz(h, target_z, up_only, timescale, efficiency, body);
            return;
        }
        let e0 = f64::from(body.position()[2] - target_z);
        if up_only && e0 >= 0.0 {
            // Above the height with HOVER_UP_ONLY hover does nothing, unless the
            // vehicle falls back through the height inside this step.
            if !self.hover_from_above(e0, timescale, efficiency, h, body) {
                self.let_go_of_hover(body);
            }
            return;
        }

        // The spring's own vertical velocity: the body's, plus what the last step's
        // move left out of it.
        let read = f64::from(self.raw_world_linear_vel[2]);
        let v0 = read + self.hover_carry.unwrap_or(0.0);
        let (mut move_, mut carry) = solver::move_over(
            e0,
            v0,
            f64::from(timescale),
            f64::from(efficiency),
            f64::from(h),
        );
        let crosses = up_only
            && solver::spring_step(
                e0,
                v0,
                f64::from(timescale),
                f64::from(efficiency),
                f64::from(h),
            )
            .0 > 0.0;
        if crosses {
            // Up only: the spring lets go where the vehicle passes its height inside
            // the step, and it coasts on from there at the speed it had, with the
            // gravity that buoyancy no longer cancels above the height.
            let at = up_only_crossing(
                e0,
                v0,
                f64::from(timescale),
                f64::from(efficiency),
                f64::from(h),
            );
            let through =
                solver::spring_step(e0, v0, f64::from(timescale), f64::from(efficiency), at).1;
            let coast = f64::from(h) - at;
            let extra_fall = f64::from(
                body.gravity()[2] * (self.gravity_share_above(body) - self.gravity_share(body)),
            );
            move_ = (through * coast + 0.5 * extra_fall * coast * coast - e0) / f64::from(h);
            carry = through + extra_fall * coast - move_;
        }
        let mut change = move_ - read;
        // Up only: the spring itself never pushes down (the fall after a crossing is
        // gravity's, not hover's).
        if up_only && !crosses && change < 0.0 {
            change = 0.0;
            carry = 0.0;
        }
        self.hover_carry = Some(carry);
        self.apply_linear_velocity_change(body, [0.0, 0.0, change as f32]);
    }

    /// InWorldz: Halcyon's hover force law, a change of vertical velocity per step
    /// of 15 ms, so a collision step runs the steps of Halcyon's that fall due in
    /// it. A timescale under two physics steps leaves the vehicle alone.
    fn simulate_hover_inworldz(
        &mut self,
        h: f32,
        target_z: f32,
        up_only: bool,
        timescale: f32,
        efficiency: f32,
        body: &mut dyn VehicleBody,
    ) {
        if timescale < laws::HOVER_MIN_TIMESTEP_SCALE {
            return;
        }
        let due = steps_due(&mut self.hover_step_carry, f64::from(h), "hover");
        if due == 0 {
            return;
        }
        let read = self.raw_world_linear_vel[2];
        let mut velocity = read;
        let mut z = body.position()[2];
        for _ in 0..due {
            let diff = target_z - z;
            velocity += laws::hover_velocity_change(
                diff,
                velocity,
                timescale,
                efficiency,
                !up_only,
                laws::HALCYON_STEP as f32,
            );
            z += velocity * (laws::HALCYON_STEP as f32);
        }
        self.apply_linear_velocity_change(body, [0.0, 0.0, velocity - read]);
    }

    /// HOVER_UP_ONLY, a step that starts above the height: the vehicle falls freely
    /// (with the gravity buoyancy no longer cancels above the height) and, if it
    /// reaches the height inside the step, the spring acts from that moment. False
    /// (nothing done) when the vehicle stays above the height for the whole step.
    fn hover_from_above(
        &mut self,
        e0: f64,
        timescale: f32,
        efficiency: f32,
        h: f32,
        body: &mut dyn VehicleBody,
    ) -> bool {
        let read = f64::from(self.raw_world_linear_vel[2]);
        let v0 = read + self.hover_carry.unwrap_or(0.0);
        let g_above = f64::from(body.gravity()[2] * self.gravity_share(body));
        if e0 + v0 * f64::from(h) + 0.5 * g_above * f64::from(h) * f64::from(h) >= 0.0 {
            return false;
        }

        // The fall reaches the height at tc (by bisection: the fall is past its top
        // or falling, so e(t) crosses zero once in the step).
        let mut lo = 0.0;
        let mut hi = f64::from(h);
        for _ in 0..UP_ONLY_CROSSING_ITERATIONS {
            let mid = 0.5 * (lo + hi);
            if e0 + v0 * mid + 0.5 * g_above * mid * mid > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let tc = 0.5 * (lo + hi);
        let rest = f64::from(h) - tc;

        // From the height: the spring, with the gravity of below the height
        // alongside it as in any step there.
        let (mut e1, mut v1) = solver::spring_step(
            0.0,
            v0 + g_above * tc,
            f64::from(timescale),
            f64::from(efficiency),
            rest,
        );
        let g_below = f64::from(body.gravity()[2] * self.gravity_share_below(body));
        e1 += 0.5 * g_below * rest * rest;
        v1 += g_below * rest;

        // Less what the engine's gravity (this step's share) adds over the whole
        // step.
        let move_ = (e1 - 0.5 * g_above * f64::from(h) * f64::from(h) - e0) / f64::from(h);
        self.hover_carry = Some(v1 - g_above * f64::from(h) - move_);
        self.apply_linear_velocity_change(body, [0.0, 0.0, (move_ - read) as f32]);
        true
    }

    // =====================================================================
    // The vertical attractor
    // =====================================================================

    /// The vertical attractor: a spring that brings the vehicle's local z axis to
    /// the world's up, acting on its roll and pitch. Gives the tilt from up (the
    /// angle), for banking. Under InWorldz, Halcyon's attractor acts instead.
    fn simulate_vertical_attractor(&mut self, h: f32) -> f32 {
        let timescale = self.snap.float_at(params::F_ATTR_TS);
        let efficiency = self.snap.float_at(params::F_ATTR_EFF);
        let x = om::mul_quat(om::UNIT_X, self.rotation);
        let y = om::mul_quat(om::UNIT_Y, self.rotation);
        let z = om::mul_quat(om::UNIT_Z, self.rotation);
        // InWorldz measures the tilt as the angle of the rotation that keeps the
        // roll and pitch and drops the yaw; the documented attractor uses the angle
        // between the z axis and up.
        let angle = if self.inworldz() {
            laws::tilt_angle(self.rotation)
        } else {
            f64::from(om::clamp(z[2], -1.0, 1.0)).acos() as f32
        };
        if timescale >= self.settings.max_attract_timescale {
            self.let_go_of_attractor(x, y);
            return angle;
        }

        // InWorldz: the attractor goes dormant once the tilt has stopped changing.
        if self.inworldz() && self.attractor_dormant(angle, h) {
            self.let_go_of_attractor(x, y);
            return angle;
        }

        let roll_only = (self.snap.flags() & params::LIMIT_ROLL_ONLY) != 0;

        // The roll rate the attractor set last step turns with the vehicle: it is
        // put back on the axis the roll is now about.
        let world_rate = self.reaxis_owned_roll(x);

        if self.inworldz() {
            self.simulate_halcyon_vertical_attractor(
                h, x, y, angle, timescale, efficiency, roll_only, world_rate,
            );
            return angle;
        }

        let roll = f64::from(y[2]).atan2(f64::from(z[2]));
        let pitch = f64::from(om::clamp(-x[2], -1.0, 1.0)).asin();
        let stiffness = 1.0 / (f64::from(timescale) * f64::from(timescale));
        let damping = f64::from(efficiency) / f64::from(timescale);

        // With LIMIT_ROLL_ONLY the pitch is left alone.
        let roll_rate = f64::from(om::dot(world_rate, x));
        let pitch_rate = f64::from(om::dot(world_rate, y));
        let (roll_turn, roll_carry) = solver::move_over_general(
            roll,
            roll_rate + self.attractor_carry.map_or(0.0, |c| f64::from(c[0])),
            stiffness,
            damping,
            f64::from(h),
        );
        // With LIMIT_ROLL_ONLY the pitch is left alone: no spring and no damping on
        // it (any rate the last step's pitch turn left out is handed back).
        let mut pitch_turn = pitch_rate + self.attractor_carry.map_or(0.0, |c| f64::from(c[1]));
        let mut pitch_carry = 0.0;
        if !roll_only {
            let (pt, pc) =
                solver::move_over_general(pitch, pitch_turn, stiffness, damping, f64::from(h));
            pitch_turn = pt;
            pitch_carry = pc;
        }
        self.attractor_carry = Some([roll_carry as f32, pitch_carry as f32, 0.0]);

        // Applied whole with the motors' change (TorqueFini's per-step clean-up
        // would stop it short).
        self.attractor_change = om::add(
            om::mul(x, (roll_turn - roll_rate) as f32),
            om::mul(y, (pitch_turn - pitch_rate) as f32),
        );
        self.motor_torque_vel_change = om::add(self.motor_torque_vel_change, self.attractor_change);
        let rate_after = om::add(world_rate, self.attractor_change);
        self.own_roll(x, rate_after);
        angle
    }

    /// The roll rate the attractor owns is the part of the angular velocity it has
    /// just set that is about the roll axis and is not the world's vertical turn.
    fn own_roll(&mut self, axis: Vec3, world_rate_after: Vec3) {
        self.owns_roll = true;
        self.owned_roll = om::dot(world_rate_after, axis) - world_rate_after[2] * axis[2];
        self.owned_roll_axis = axis;
    }

    /// Moves the roll rate the attractor set last step from the axis it was set
    /// about to the vehicle's roll axis now, and gives the world angular velocity
    /// with that done.
    fn reaxis_owned_roll(&mut self, x: Vec3) -> Vec3 {
        if !self.owns_roll {
            return self.raw_world_angular_vel;
        }
        let move_ = om::mul(om::sub(x, self.owned_roll_axis), self.owned_roll);
        if om::len_squared(move_) < MIN_ROLL_REAXIS * MIN_ROLL_REAXIS {
            return self.raw_world_angular_vel;
        }
        self.motor_torque_vel_change = om::add(self.motor_torque_vel_change, move_);
        om::add(self.raw_world_angular_vel, move_)
    }

    /// The attractor hands the body back its true roll and pitch rates when it stops
    /// acting.
    fn let_go_of_attractor(&mut self, x: Vec3, y: Vec3) {
        if let Some(c) = self.attractor_carry {
            let change = om::add(om::mul(x, c[0]), om::mul(y, c[1]));
            self.motor_torque_vel_change = om::add(self.motor_torque_vel_change, change);
        }
        self.attractor_carry = None;
        self.owns_roll = false;
    }

    /// InWorldz's attractor dormancy: the attractor acts while the tilt has changed
    /// by at least the threshold between two steps, or while the tilt is at least
    /// the overturn angle. An airplane is measured from the nearer of upright and
    /// inverted.
    fn attractor_dormant(&mut self, tilt: f32, h: f32) -> bool {
        let was_dormant = self.dynamics.attractor_quiet_time >= laws::MAX_ATTRACT_DORMANCY;
        self.dynamics.attractor_quiet_time += h;
        let threshold = f64::from(laws::THRESHOLD_ATTRACTOR_ANGLE)
            * if was_dormant {
                1.0
            } else {
                f64::from(h) / laws::HALCYON_STEP
            };
        if f64::from((self.dynamics.last_vertical_angle - tilt).abs()) >= threshold {
            self.dynamics.attractor_quiet_time = 0.0;
        }
        let measured = if kind_of(self.snap.type_code()) == Kind::Airplane
            && f64::from(tilt) > std::f64::consts::PI / 2.0
        {
            std::f64::consts::PI as f32 - tilt
        } else {
            tilt
        };
        measured < laws::THRESHOLD_OVERTURN_ANGLE
            && self.dynamics.attractor_quiet_time >= laws::MAX_ATTRACT_DORMANCY
    }

    /// InWorldz's strength factor for a tilt: 1 + (1 + tilt / pi)^4, times the
    /// escalation the cars' and boats' stronger righting carries while overturned.
    fn attractor_strength(&mut self, tilt: f32, h: f32) -> f32 {
        let last = self.dynamics.last_vertical_angle;
        self.dynamics.last_vertical_angle = tilt;
        if kind_of(self.snap.type_code()) == Kind::Airplane {
            return 1.0;
        }
        let steps = f64::from(h) / laws::HALCYON_STEP;
        if tilt >= laws::THRESHOLD_OVERTURN_ANGLE && tilt >= last {
            self.dynamics.vertical_force_adjust = om::dotnet_min_f(
                self.dynamics.vertical_force_adjust * (f64::powf(ESCALATION_GROWTH, steps) as f32),
                MAX_ATTRACTOR_ESCALATION,
            );
        } else {
            self.dynamics.vertical_force_adjust = om::dotnet_max_f(
                self.dynamics.vertical_force_adjust / (f64::powf(ESCALATION_FALL, steps) as f32),
                1.0,
            );
        }
        inworldz_attractor_boost(tilt) * self.dynamics.vertical_force_adjust
    }

    /// InWorldz's vertical attractor: Halcyon's push on the roll and pitch angular
    /// velocity toward upright, scaled by the strength, less a share of the roll and
    /// pitch rate. With LIMIT_ROLL_ONLY the pitch push of an airplane or balloon is
    /// zero and that of any other vehicle a tenth.
    #[allow(clippy::too_many_arguments)]
    fn simulate_halcyon_vertical_attractor(
        &mut self,
        h: f32,
        x: Vec3,
        y: Vec3,
        tilt: f32,
        timescale: f32,
        efficiency: f32,
        roll_only: bool,
        world_angular_vel: Vec3,
    ) {
        let strength = self.attractor_strength(tilt, h);
        let mut pitch_share = 1.0;
        if roll_only {
            let kind = kind_of(self.snap.type_code());
            pitch_share = if kind == Kind::Airplane || kind == Kind::Balloon {
                0.0
            } else {
                ROLL_ONLY_PITCH_SHARE as f32
            };
        }
        let (roll_push, pitch_push) =
            laws::attractor_push(y[2], x[2], efficiency, timescale, h, strength, pitch_share);
        // The share is Halcyon's per step of its 15 ms; a step of h seconds takes it
        // h / 15 ms times over, compounded.
        let mut damping = laws::attractor_damping_share(efficiency);
        damping =
            1.0 - (f64::powf(1.0 - f64::from(damping), f64::from(h) / laws::HALCYON_STEP) as f32);
        let roll_rate = om::dot(world_angular_vel, x);
        let pitch_rate = om::dot(world_angular_vel, y);

        self.attractor_carry = None;
        self.attractor_change = om::add(
            om::mul(x, roll_push - damping * roll_rate),
            om::mul(y, pitch_push - damping * pitch_rate),
        );
        self.motor_torque_vel_change = om::add(self.motor_torque_vel_change, self.attractor_change);
        let rate_after = om::add(world_angular_vel, self.attractor_change);
        self.own_roll(x, rate_after);
    }

    // =====================================================================
    // Banking
    // =====================================================================

    /// Banking: a roll about the vehicle's roll axis gives it an angular velocity
    /// about the yaw axis, so it turns; positive efficiency leans into the turn.
    /// Returns the change to the angular velocity about world z. Under InWorldz the
    /// turn is Halcyon's: this only works out the rate banking asks for from the
    /// roll and returns 0.
    fn simulate_banking(
        &mut self,
        h: f32,
        tilt: f32,
        region_allows_banking: bool,
        body: &dyn VehicleBody,
    ) -> f32 {
        // The time in the air at the start of this step, for LIMIT_MOTOR_UP's fade;
        // kept whether banking acts or not.
        let air_time = self.banking_air_time;
        self.banking_air_time = if body.has_collision() {
            0.0
        } else {
            self.banking_air_time + f64::from(h)
        };
        if self.inworldz() {
            self.dynamics.banking_direction = 0.0;
        }
        if !region_allows_banking {
            return 0.0;
        }

        let timescale = self.snap.float_at(params::F_BANK_TS);
        let efficiency = self.snap.float_at(params::F_BANK_EFF);
        // Second Life runs banking only while the vertical attractor is switched
        // on (the Linden vehicle tutorial's rule, paraphrased). InWorldz banks
        // whenever the banking timescale allows, with no attractor.
        if !self.settings.do_banking
            || efficiency == 0.0
            || timescale >= self.settings.max_attract_timescale
            || (!self.inworldz()
                && self.snap.float_at(params::F_ATTR_TS) >= self.settings.max_attract_timescale)
        {
            return 0.0;
        }

        let mix = self.snap.float_at(params::F_BANK_MIX);
        let forward_speed = self.raw_local_linear_vel[0].abs();
        let speed_share = om::clamp(forward_speed, 0.0, self.settings.reference_speed)
            / self.settings.reference_speed;

        // The roll: the angle about the x axis that would bring the y axis level
        // (the attractor's roll), upside down measured from the nearer side.
        let half_pi = (std::f64::consts::PI / 2.0) as f32;
        let roll = if self.inworldz() {
            // InWorldz measures the roll as the rise of the y axis, the sine of the
            // roll, scaled to the banking range a script may set and held to -1..1.
            let range = self.snap.float_at(params::F_BANK_AZ);
            om::clamp(
                om::mul_quat(om::UNIT_Y, self.rotation)[2] * half_pi / range,
                -1.0,
                1.0,
            )
        } else {
            let mut angle = f64::from(om::mul_quat(om::UNIT_Y, self.rotation)[2])
                .atan2(f64::from(om::mul_quat(om::UNIT_Z, self.rotation)[2]))
                as f32;
            if angle > half_pi {
                angle = std::f64::consts::PI as f32 - angle;
            } else if angle < -half_pi {
                angle = -(std::f64::consts::PI as f32) - angle;
            }
            // Second Life's roll range is the whole pi / 2.
            om::clamp(angle * half_pi / half_pi, -half_pi, half_pi)
        };
        if roll.abs() <= laws::THRESHOLD_BANK_ANGLE {
            return 0.0;
        }
        let attitude = if f64::from(tilt) > std::f64::consts::PI / 2.0 {
            -1.0
        } else {
            1.0
        };
        let mut efficiency = efficiency;
        // InWorldz: an airplane flying inverted banks by the inverted banking
        // modifier.
        if self.inworldz()
            && kind_of(self.snap.type_code()) == Kind::Airplane
            && f64::from(tilt) > std::f64::consts::PI / 2.0
        {
            efficiency *= self.snap.float_at(params::F_INV_BANK);
        }

        let mut target = -roll
            * attitude
            * efficiency
            * (std::f64::consts::PI as f32)
            * ((1.0 - mix) + mix * speed_share);
        if self.inworldz() {
            // The legacy speed limit with the angular motor engaged and the angular
            // speed limit are Halcyon's turn motor's. LIMIT_MOTOR_UP's fade in the
            // air stays, as a share of the rate asked for.
            let strength =
                if (self.snap.flags() & params::LIMIT_MOTOR_UP) != 0 && !body.has_collision() {
                    (-air_time / f64::from(timescale)).exp() as f32
                } else {
                    1.0
                };
            self.dynamics.banking_direction = target * strength;
            return 0.0;
        }
        // With the angular motor engaged, banking turns no faster than the legacy
        // angular speed.
        if self.dynamics.angular_decay_index < laws::THRESHOLD_ANGULAR_MOTOR_ENGAGED {
            target = om::clamp(
                target,
                -laws::MAX_LEGACY_ANGULAR_VELOCITY,
                laws::MAX_LEGACY_ANGULAR_VELOCITY,
            );
        }
        target = om::clamp(
            target,
            -self.settings.max_angular_speed,
            self.settings.max_angular_speed,
        );

        let w0 = self.raw_world_angular_vel[2];
        let e2 = f64::from(-h / timescale).exp();
        let w1 = if (self.snap.flags() & params::LIMIT_MOTOR_UP) != 0 && !body.has_collision() {
            // With s fading over the step the equation's exact step is
            // w(h) = (w0 + s0 target h / T) e^(-h / T), s0 its strength at the
            // step's start.
            let e1 = (-air_time / f64::from(timescale)).exp();
            let t1 = f64::from(target) * e1 * f64::from(h) / f64::from(timescale);
            let s1 = f64::from(w0) + t1;
            (s1 * e2) as f32
        } else {
            target + (w0 - target) * (e2 as f32)
        };
        w1 - w0
    }
}

/// The velocity change that turns a velocity toward a direction by the given share
/// of the angle between them, keeping its speed. Zero when the velocity is under
/// the deflection speed or already along the direction; exactly opposed, there is
/// no one way to turn, and it is left for this step.
fn deflection(velocity: Vec3, toward: Vec3, share: f32) -> Vec3 {
    let speed = om::len(velocity);
    if speed < laws::THRESHOLD_DEFLECTION_SPEED || om::len(toward) < MIN_DEFLECTION_HEADING {
        return ZERO;
    }
    let u = om::div_scalar(velocity, speed);
    let d = om::normalize(toward);
    let mut axis = om::cross(u, d);
    let sin = om::len(axis);
    if sin < MIN_TURN_SINE {
        return ZERO;
    }
    axis = om::div_scalar(axis, sin);
    let turn = f64::from(sin).atan2(f64::from(om::dot(u, d))) * f64::from(share);
    // Rodrigues' rotation of u about an axis perpendicular to it.
    let turned = om::add(
        om::mul(u, turn.cos() as f32),
        om::mul(om::cross(axis, u), turn.sin() as f32),
    );
    om::sub(om::mul(turned, speed), velocity)
}

/// The velocity change that turns the horizontal part of a velocity toward the
/// horizontal heading of the nose by the given share of the angle between them,
/// keeping the horizontal speed; the vertical part is untouched.
fn horizontal_deflection(velocity: Vec3, forward: Vec3, share: f32) -> Vec3 {
    deflection(
        [velocity[0], velocity[1], 0.0],
        [forward[0], forward[1], 0.0],
        share,
    )
}

/// InWorldz's strength factor for a tilt of `tilt` radians: 1 + (1 + tilt / pi)^4.
fn inworldz_attractor_boost(tilt: f32) -> f32 {
    1.0 + (f64::powf(1.0 + f64::from(tilt) / std::f64::consts::PI, 4.0) as f32)
}

impl VehicleController {
    // =====================================================================
    // The linear motor and friction
    // =====================================================================

    /// The linear motor, linear friction and the vehicle's gravity over one step.
    /// On each axis of the vehicle frame the velocity after the step is the exact
    /// solution of the motor-and-friction equation over it. The engine applies the
    /// gravity itself over the step, so the change written here is the exact
    /// solution less that gravity. Under InWorldz the motor is Halcyon's instead
    /// ([`Self::halcyon_linear_motor_on_its_clock`]), a change on top of friction's.
    fn simulate_linear_motor_and_friction(
        &mut self,
        h: f32,
        motor_on: bool,
        friction_on: bool,
        body: &mut dyn VehicleBody,
    ) {
        let v0 = self.raw_local_linear_vel;
        let gravity_world = om::mul(body.gravity(), self.gravity_share(body));
        // The constant accelerations along the vehicle's axes: its gravity, and a
        // sled's slope assist.
        let gravity = om::add(
            om::mul_quat(gravity_world, om::quat_inverse(self.rotation)),
            self.sled_assist(body),
        );
        let motor = self.dynamics.linear_direction;
        let motor_ts = self.snap.vector_at(params::V_LIN_TS);
        let decay_ts = self.snap.vector_at(params::V_LIN_DECAY);
        let friction_ts = if friction_on {
            self.snap.vector_at(params::V_LIN_FRIC)
        } else {
            FRICTION_OFF
        };

        if !motor_on {
            self.dynamics.linear_decay_index = f32::INFINITY;
        }
        let age = f64::from(self.dynamics.linear_decay_index);

        // Friction and gravity alone over the step, and the motor with them.
        let friction_only = friction_step_vec(v0, friction_ts, h, gravity);
        let mut motor_change;
        if self.inworldz() {
            motor_change =
                self.halcyon_linear_motor_on_its_clock(h, v0, motor, motor_ts, decay_ts, body);
        } else {
            let mut v1 = [
                motor_step(
                    f64::from(v0[0]),
                    f64::from(motor[0]),
                    f64::from(motor_ts[0]),
                    f64::from(decay_ts[0]),
                    age,
                    f64::from(friction_ts[0]),
                    f64::from(h),
                    f64::from(gravity[0]),
                ) as f32,
                motor_step(
                    f64::from(v0[1]),
                    f64::from(motor[1]),
                    f64::from(motor_ts[1]),
                    f64::from(decay_ts[1]),
                    age,
                    f64::from(friction_ts[1]),
                    f64::from(h),
                    f64::from(gravity[1]),
                ) as f32,
                motor_step(
                    f64::from(v0[2]),
                    f64::from(motor[2]),
                    f64::from(motor_ts[2]),
                    f64::from(decay_ts[2]),
                    age,
                    f64::from(friction_ts[2]),
                    f64::from(h),
                    f64::from(gravity[2]),
                ) as f32,
            ];
            v1[0] = om::clamp(
                v1[0],
                -self.settings.max_linear_speed,
                self.settings.max_linear_speed,
            );
            v1[1] = om::clamp(
                v1[1],
                -self.settings.max_linear_speed,
                self.settings.max_linear_speed,
            );
            v1[2] = om::clamp(
                v1[2],
                -self.settings.max_linear_speed,
                self.settings.max_linear_speed,
            );
            motor_change = om::mul_quat(om::sub(v1, friction_only), self.rotation);
        }

        // The step's change in world coordinates: friction's share (with gravity's,
        // less the g h the engine adds), and the motor's share on top of it.
        let mut friction_change = om::sub(
            om::mul_quat(om::sub(friction_only, v0), self.rotation),
            om::mul(gravity_world, h),
        );

        // InWorldz: "Cheat: Do not fight gravity." Friction that would push the
        // vehicle up in world z is dropped, so a falling vehicle is not slowed by
        // its friction and one rising is.
        if self.inworldz() {
            let friction_up = om::mul_quat(
                om::sub(friction_only, om::add(v0, om::mul(gravity, h))),
                self.rotation,
            )[2];
            if friction_up > 0.0 {
                friction_change[2] -= friction_up;
            }
        }

        // VEHICLE_FLAG_LIMIT_MOTOR_UP / LIMIT_MOTOR_DOWN: the motor does not push up
        // (down) in world terms. Friction's share is left whole. Under InWorldz each
        // of Halcyon's motor steps has these applied to its own change.
        if !self.inworldz() {
            if (self.snap.flags() & params::LIMIT_MOTOR_UP) != 0 && motor_change[2] > 0.0 {
                motor_change[2] = 0.0;
            }
            if (self.snap.flags() & params::LIMIT_MOTOR_DOWN) != 0 && motor_change[2] < 0.0 {
                motor_change[2] = 0.0;
            }
        }

        self.dynamics.linear_decay_index += h;

        // InWorldz's motor-height rule: the motor is not applied while it holds (the
        // clock above still runs).
        if self.motors_off_by_height {
            motor_change = ZERO;
        }
        self.apply_linear_velocity_change(body, om::add(friction_change, motor_change));
        // The motor's offset: under InWorldz it is the point every linear force acts
        // at; the Linden vehicle tutorial places the Second Life motor there
        // (paraphrased).
        let offset_change = if self.inworldz() {
            om::add(friction_change, motor_change)
        } else {
            motor_change
        };
        let turn = self.motor_offset_turn(offset_change, body);
        self.motor_torque_vel_change = om::add(self.motor_torque_vel_change, turn);
    }

    /// The change of world velocity InWorldz's linear motor makes in a collision
    /// step: the sum over the steps of Halcyon's that fall due in it, each worked
    /// out from the velocity the one before leaves, as a change on top of friction's.
    ///
    /// The stall check runs through a closure (the law calls it), so it works on a
    /// probe beside the controller's own stall state rather than borrowing the
    /// controller (the loop writes the controller's dynamics as it goes); the probe
    /// is written back when the loop is done.
    fn halcyon_linear_motor_on_its_clock(
        &mut self,
        h: f32,
        lastvel: Vec3,
        motor: Vec3,
        motor_ts: Vec3,
        decay_ts: Vec3,
        body: &dyn VehicleBody,
    ) -> Vec3 {
        let carried = self.linear_motor_carry;
        let due = steps_due(&mut self.linear_motor_carry, f64::from(h), "linear-motor");
        if due == 0 {
            return ZERO;
        }

        let mut probe = MotorStallProbe {
            stalled: self.linear_motor_stalled,
            checked: self.linear_motor_stall_checked,
            stpd: self.dynamics.short_term_position_delta,
            clock: self.dynamics.linear_decay_index,
            last_position: self.dynamics.last_position,
            time_step: self.dynamics.timestep,
            world_linear_vel: self.world_linear_vel,
            angular_decay_index: self.dynamics.angular_decay_index,
        };
        // Each step covers the 15 ms that has just gone by, so its clock reads what
        // it read at the start of that interval.
        let interval_start = probe.clock - carried as f32;
        let mut moderation = 0.0f32;
        let inverse = om::quat_inverse(self.rotation);
        let mut world = self.raw_world_linear_vel;
        let mut local = lastvel;
        let mut total = ZERO;
        let mut target = self.dynamics.linear_target_velocity;
        for i in 0..due {
            let read = interval_start + i as f32 * (laws::HALCYON_STEP as f32) + moderation;
            let mut index = read;
            let next;
            {
                // The closure borrows the probe only for the law's call; the block
                // ends that borrow so the loop can write the probe's clock after.
                let mut stalled_fn = || probe.check(body);
                next = laws::linear_motor(
                    laws::HALCYON_STEP as f32,
                    local,
                    motor,
                    motor_ts,
                    decay_ts,
                    &mut index,
                    &mut target,
                    self.settings.max_linear_speed,
                    &mut stalled_fn,
                    self.settings.motor_target_on_undriven_axes,
                    self.linear_axes_driven,
                );
            }
            if motor[0] != 0.0 {
                self.linear_axes_driven[0] = 1.0;
            }
            if motor[1] != 0.0 {
                self.linear_axes_driven[1] = 1.0;
            }
            if motor[2] != 0.0 {
                self.linear_axes_driven[2] = 1.0;
            }
            if index != read {
                // stalled: the clock is put far past any decay
                probe.clock = index;
            }

            let mut change = ZERO;
            let new_world = om::mul_quat(next, self.rotation);
            if next != local
                && (new_world[0].abs() >= laws::THRESHOLD_LINEAR_MOTOR_DELTA_V
                    || new_world[1].abs() >= laws::THRESHOLD_LINEAR_MOTOR_DELTA_V
                    || new_world[2].abs() >= laws::THRESHOLD_LINEAR_MOTOR_DELTA_V)
            {
                change = om::sub(new_world, world);

                // VEHICLE_FLAG_LIMIT_MOTOR_UP / _DOWN.
                if (self.snap.flags() & params::LIMIT_MOTOR_UP) != 0 && change[2] > 0.0 {
                    change[2] = 0.0;
                }
                if (self.snap.flags() & params::LIMIT_MOTOR_DOWN) != 0 && change[2] < 0.0 {
                    change[2] = 0.0;
                }

                // "Gravity check. Any up Z-forces less than the effective gravity are
                // nulled": the step's upward change of velocity has gravity times the
                // share of it not carried by buoyancy added to it, and is dropped if
                // that leaves it below zero.
                if change[2] > 0.0 {
                    change[2] += body.gravity()[2] * (1.0 - self.snap.float_at(params::F_BUOY));
                    if change[2] < 0.0 {
                        change[2] = 0.0;
                    }
                }

                // "Hover moderation. If hover is present, accelerate the motor
                // decay": a motor that still moves the vehicle up or down while a
                // hover flag is set and the hover is on has its decay clock put on ten
                // seconds.
                if change[2].abs() > laws::THRESHOLD_LINEAR_MOTOR_DELTA_V
                    && (self.snap.flags()
                        & (params::HOVER_GLOBAL_HEIGHT
                            | params::HOVER_TERRAIN_ONLY
                            | params::HOVER_WATER_ONLY))
                        != 0
                    && self.snap.float_at(params::F_HOVER_TS) < self.settings.max_hover_timescale
                {
                    moderation += HOVER_MODERATION_SECONDS;
                    probe.clock += HOVER_MODERATION_SECONDS;
                }
            }

            total = om::add(total, change);
            world = om::add(world, change);
            local = om::mul_quat(world, inverse);
        }

        // Write the stall state, the clock and the target back to the controller.
        self.linear_motor_stalled = probe.stalled;
        self.linear_motor_stall_checked = probe.checked;
        self.dynamics.short_term_position_delta = probe.stpd;
        self.dynamics.linear_decay_index = probe.clock;
        self.dynamics.linear_target_velocity = target;
        total
    }

    /// VEHICLE_LINEAR_MOTOR_OFFSET: the offset from the vehicle's centre of mass at
    /// which the linear motor acts, so the motor's push also turns the vehicle. The
    /// motor's change of velocity this step, dv, is an impulse m dv at the offset
    /// point r (in the vehicle frame); its angular impulse about the centre of mass
    /// turns the body by dw = I^-1 (r x m dv).
    fn motor_offset_turn(&self, motor_change: Vec3, body: &dyn VehicleBody) -> Vec3 {
        let offset = self.snap.vector_at(params::V_LIN_OFF);
        if offset == ZERO || motor_change == ZERO {
            return ZERO;
        }
        let r = om::mul_quat(offset, self.rotation);
        self.angular_change_of(om::cross(r, om::mul(motor_change, self.body_mass)), body)
    }

    // =====================================================================
    // InWorldz's wind and the motor-height rule
    // =====================================================================

    /// InWorldz's wind and water currents: a vehicle with VEHICLE_FLAG_REACT_TO_WIND
    /// is pushed by the wind at its position, and one with VEHICLE_FLAG_REACT_TO_CURRENTS
    /// by the water's current below the water. The wind is read in every collision
    /// step at the vehicle's position. With neither flag set, under Second Life's
    /// behaviour, or with no wind module, nothing is read and nothing pushes.
    fn simulate_wind(&mut self, h: f32, body: &mut dyn VehicleBody) {
        let react = params::REACT_TO_WIND | params::REACT_TO_CURRENTS;
        if !self.inworldz() || (self.snap.flags() & react) == 0 {
            self.wind_sample = ZERO;
            return;
        }

        let position = body.position();
        self.wind_sample = match body.try_get_wind(position) {
            Some(wind) if wind[0].is_finite() && wind[1].is_finite() => [wind[0], wind[1], 0.0],
            _ => ZERO,
        };

        let under_water = position[2] < body.get_water_level(position);
        if !under_water && (self.snap.flags() & params::REACT_TO_WIND) == 0 {
            return;
        }

        let wind_local = om::mul_quat(self.wind_sample, om::quat_inverse(self.rotation));
        let push = laws::wind_linear_velocity_change(
            wind_local,
            self.local_linear_vel,
            self.snap.vector_at(params::V_LIN_WIND),
            h,
        );
        if push != ZERO {
            self.apply_linear_velocity_change(body, om::mul_quat(push, self.rotation));
        }

        let turn = laws::wind_angular_velocity_change(
            wind_local,
            self.local_angular_vel,
            self.snap.vector_at(params::V_ANG_WIND),
            h,
        );
        if turn != ZERO {
            self.add_torque_velocity_change(om::mul_quat(turn, self.rotation));
        }
    }

    /// InWorldz's motor-height rule: a vehicle that has been more than
    /// VEHICLE_DISABLE_MOTORS_ABOVE metres above what lies below it for
    /// VEHICLE_DISABLE_MOTORS_AFTER seconds has its linear and angular motors
    /// switched off (friction, the attractor and gravity go on). The rule is off for
    /// a vehicle that hovers, has positive buoyancy, or moves slower than the minimum
    /// speed, and it is measured once in eight of Halcyon's 15 ms steps.
    fn simulate_motor_height(&mut self, h: f32, body: &mut dyn VehicleBody) {
        self.motors_off_by_height = false;
        if !self.inworldz() {
            return;
        }

        let mut limit = self.snap.float_at(params::F_DISABLE_ABOVE);
        if self.snap.float_at(params::F_HOVER_TS) < self.settings.max_hover_timescale
            || self.snap.float_at(params::F_BUOY) > 0.0
            || om::len(self.local_linear_vel) < laws::MOTOR_HEIGHT_MIN_SPEED
        {
            self.height_above = 0.0;
            limit = 0.0;
        }

        // Halcyon casts on every eighth frame of its 15 ms timer; here the time since
        // the last cast is carried, so the casts come every 0.12 s at any Update rate
        // (the remainder stays, so the average does not drift).
        let mut ray_due = false;
        self.height_ray_clock += f64::from(h);
        if self.height_ray_clock >= laws::MOTOR_HEIGHT_RAY_SECONDS {
            self.height_ray_clock -= laws::MOTOR_HEIGHT_RAY_SECONDS;
            if self.height_ray_clock >= laws::MOTOR_HEIGHT_RAY_SECONDS {
                self.height_ray_clock = 0.0;
            }
            ray_due = true;
        }

        if limit > 0.0
            && ray_due
            && let Some((center, half)) = body.try_get_bounds()
        {
            let rot = body.orientation();
            let apos = om::add(body.position(), om::mul_quat(center, rot));
            let down = om::mul_quat([0.0, 0.0, -1.0], rot);
            let up = om::mul_quat([0.0, 0.0, 1.0], rot);
            let left = om::mul_quat([0.0, half[1], -half[2]], rot);
            let right = om::mul_quat([0.0, -half[1], -half[2]], rot);
            self.height_above = limit + 1.0;
            if let Some(d) =
                body.cast_ray_nearest(om::add(om::add(apos, left), up), down, limit * 3.0)
            {
                self.height_above = d - up[2];
            }
            if self.height_above > limit {
                self.height_above = limit + 1.0;
                if let Some(d) =
                    body.cast_ray_nearest(om::add(om::add(apos, right), up), down, limit * 3.0)
                {
                    self.height_above = d - up[2];
                }
            }
        }

        self.motors_off_by_height = laws::motors_off_above_height(
            self.height_above,
            limit,
            self.snap.float_at(params::F_DISABLE_AFTER),
            h,
            &mut self.time_above_height,
        );
    }

    // =====================================================================
    // The angular motor and friction
    // =====================================================================

    /// The angular motor and angular friction over one step: the same equation as the
    /// linear motor's on the angular velocity about each vehicle axis. With VEHICLE_FLAG_TORQUE_WORLD_Z
    /// the third axis is the world's Z instead of the vehicle's. Returns the change
    /// about world Z, which the banking turn motor adds to.
    fn simulate_angular_motor_and_friction(
        &mut self,
        h: f32,
        motor_on: bool,
        friction_on: bool,
        body: &dyn VehicleBody,
    ) -> f32 {
        let world_vel = self.raw_world_angular_vel;
        let motor_ts = self.snap.vector_at(params::V_ANG_TS);
        let motor = self.mouselook_motor(self.dynamics.angular_direction, motor_ts);
        let decay_ts = self.snap.vector_at(params::V_ANG_DECAY);
        let friction_ts = if friction_on {
            self.snap.vector_at(params::V_ANG_FRIC)
        } else {
            FRICTION_OFF
        };
        let torque_world_z = (self.snap.flags() & params::TORQUE_WORLD_Z) != 0;

        // The velocity the equation acts on: about the vehicle's axes, or with
        // TORQUE_WORLD_Z the vehicle's X and Y of the velocity without its world-Z
        // part, and world Z.
        let inv_rotation = om::quat_inverse(self.rotation);
        let mut v0;
        if torque_world_z {
            v0 = om::mul_quat([world_vel[0], world_vel[1], 0.0], inv_rotation);
            v0[2] = world_vel[2];
        } else {
            v0 = om::mul_quat(world_vel, inv_rotation);
        }

        if !motor_on {
            self.dynamics.angular_decay_index = f32::INFINITY;
        }
        let age = f64::from(self.dynamics.angular_decay_index);

        if self.inworldz() {
            return self.simulate_angular_motor_and_friction_inworldz(
                h,
                v0,
                motor,
                motor_ts,
                decay_ts,
                friction_ts,
                torque_world_z,
                body,
            );
        }

        let mut v1 = [
            motor_step(
                f64::from(v0[0]),
                f64::from(motor[0]),
                f64::from(motor_ts[0]),
                f64::from(decay_ts[0]),
                age,
                f64::from(friction_ts[0]),
                f64::from(h),
                0.0,
            ) as f32,
            motor_step(
                f64::from(v0[1]),
                f64::from(motor[1]),
                f64::from(motor_ts[1]),
                f64::from(decay_ts[1]),
                age,
                f64::from(friction_ts[1]),
                f64::from(h),
                0.0,
            ) as f32,
            motor_step(
                f64::from(v0[2]),
                f64::from(motor[2]),
                f64::from(motor_ts[2]),
                f64::from(decay_ts[2]),
                age,
                f64::from(friction_ts[2]),
                f64::from(h),
                0.0,
            ) as f32,
        ];
        v1[0] = om::clamp(
            v1[0],
            -self.settings.max_angular_speed,
            self.settings.max_angular_speed,
        );
        v1[1] = om::clamp(
            v1[1],
            -self.settings.max_angular_speed,
            self.settings.max_angular_speed,
        );
        v1[2] = om::clamp(
            v1[2],
            -self.settings.max_angular_speed,
            self.settings.max_angular_speed,
        );

        let change = if torque_world_z {
            let before = om::add(
                om::mul_quat([v0[0], v0[1], 0.0], self.rotation),
                [0.0, 0.0, v0[2]],
            );
            let after = om::add(
                om::mul_quat([v1[0], v1[1], 0.0], self.rotation),
                [0.0, 0.0, v1[2]],
            );
            om::sub(after, before)
        } else {
            om::mul_quat(om::sub(v1, v0), self.rotation)
        };

        self.dynamics.angular_decay_index += h;

        // The change about world Z is applied in Step, with banking's.
        let about_world_z = change[2];
        self.motor_torque_vel_change =
            om::add(self.motor_torque_vel_change, [change[0], change[1], 0.0]);
        about_world_z
    }

    /// InWorldz's angular motor and friction: each is a change of angular velocity
    /// worked out from the velocity at the start of the step, and the two are added.
    /// The motor's change is applied only when it is at least pi / 512 about the
    /// world's x or y axis (the z part is always kept, for banking).
    #[allow(clippy::too_many_arguments)]
    fn simulate_angular_motor_and_friction_inworldz(
        &mut self,
        h: f32,
        v0: Vec3,
        motor: Vec3,
        motor_ts: Vec3,
        decay_ts: Vec3,
        friction_ts: Vec3,
        torque_world_z: bool,
        body: &dyn VehicleBody,
    ) -> f32 {
        let friction_change = [
            solver::friction_step(
                f64::from(v0[0]),
                f64::from(friction_ts[0]),
                f64::from(h),
                0.0,
            ) as f32
                - v0[0],
            solver::friction_step(
                f64::from(v0[1]),
                f64::from(friction_ts[1]),
                f64::from(h),
                0.0,
            ) as f32
                - v0[1],
            solver::friction_step(
                f64::from(v0[2]),
                f64::from(friction_ts[2]),
                f64::from(h),
                0.0,
            ) as f32
                - v0[2],
        ];

        let motor_world = self.halcyon_angular_motor_on_its_clock(
            h,
            v0,
            motor,
            motor_ts,
            decay_ts,
            torque_world_z,
            body,
        );
        let friction_world = self.change_to_world(friction_change, torque_world_z);

        self.dynamics.angular_decay_index += h;

        // The change about world Z is applied in Step, with banking's.
        let change = om::add(motor_world, friction_world);
        let about_world_z = change[2];
        self.motor_torque_vel_change =
            om::add(self.motor_torque_vel_change, [change[0], change[1], 0.0]);
        about_world_z
    }

    /// A change of angular velocity in the motor's frame (the vehicle's axes, or with
    /// TORQUE_WORLD_Z the vehicle's x and y and the world's z) as a change of world
    /// angular velocity.
    fn change_to_world(&self, change: Vec3, torque_world_z: bool) -> Vec3 {
        if torque_world_z {
            om::add(
                om::mul_quat([change[0], change[1], 0.0], self.rotation),
                [0.0, 0.0, change[2]],
            )
        } else {
            om::mul_quat(change, self.rotation)
        }
    }

    /// The change of world angular velocity InWorldz's angular motor and banking turn
    /// make in a collision step: the sum over the steps of Halcyon's that fall due in
    /// it, each worked out from the velocity the one before leaves. A step's change is
    /// kept only when it is at least pi / 512 about the world's x or y axis; about the
    /// world's z the motor's change and the banking turn's are added and the sum is
    /// kept only when it is at least that.
    #[allow(clippy::too_many_arguments)]
    fn halcyon_angular_motor_on_its_clock(
        &mut self,
        h: f32,
        v0: Vec3,
        motor: Vec3,
        motor_ts: Vec3,
        decay_ts: Vec3,
        torque_world_z: bool,
        body: &dyn VehicleBody,
    ) -> Vec3 {
        let carried = self.angular_motor_carry;
        let due = steps_due(&mut self.angular_motor_carry, f64::from(h), "angular-motor");
        if due == 0 {
            return ZERO;
        }

        let motors_off = self.motors_off_by_height;
        if motors_off {
            self.dynamics.angular_target_velocity = ZERO;
        }

        let mut start = self.dynamics.angular_decay_index;
        let interval_start = start - carried as f32;
        let mut local = v0;
        let mut total = ZERO;
        // The yaw rate the banking turn reads, carried from one step to the next.
        let mut turn_rate = self.raw_world_angular_vel[2];
        for i in 0..due {
            let read = interval_start + i as f32 * (laws::HALCYON_STEP as f32);
            let mut change = ZERO;
            let mut world = ZERO;
            if !motors_off {
                self.dynamics.angular_decay_index = read;
                change = self.halcyon_angular_motor(
                    laws::HALCYON_STEP as f32,
                    local,
                    motor,
                    motor_ts,
                    decay_ts,
                    body,
                );
                // Put the clock back where this collision step found it, unless the
                // stall check put it far past any decay.
                if self.dynamics.angular_decay_index == read {
                    self.dynamics.angular_decay_index = start;
                } else {
                    start = self.dynamics.angular_decay_index;
                }

                world = self.change_to_world(change, torque_world_z);
                if world[0].abs() < laws::THRESHOLD_ANGULAR_MOTOR_DELTA_V
                    && world[1].abs() < laws::THRESHOLD_ANGULAR_MOTOR_DELTA_V
                {
                    world[0] = 0.0;
                    world[1] = 0.0;
                    // The dropped change loses its x and y as it chains on, and
                    // keeps its z.
                    change = [0.0, 0.0, change[2]];
                }
            }

            // The banking turn's change, from the yaw rate this step starts at; the
            // motor's clock has moved on by the step.
            let bank = self.halcyon_banking_turn(
                turn_rate,
                om::dotnet_max_f(read + (laws::HALCYON_STEP as f32), start),
                body,
            );
            if (world[2] + bank).abs() < laws::THRESHOLD_ANGULAR_MOTOR_DELTA_V {
                world[2] = 0.0;
                change = [change[0], change[1], 0.0];
            } else {
                world[2] += bank;
            }
            total = om::add(total, world);
            local = om::add(local, change);
            turn_rate += world[2];
        }
        total
    }

    /// Halcyon's banking turn motor for one of its steps: the change of yaw rate
    /// toward the rate banking asks for, from the yaw rate the step starts at.
    fn halcyon_banking_turn(&mut self, last_rate: f32, clock: f32, body: &dyn VehicleBody) -> f32 {
        let timescale = self.snap.float_at(params::F_BANK_TS);
        if self.dynamics.banking_direction == 0.0 || timescale >= laws::MAX_TIMESTEP_SCALE {
            self.dynamics.banking_target_velocity = 0.0;
            return 0.0;
        }
        let mut target = self.dynamics.banking_target_velocity;
        let stalled = self.is_linear_motor_stalled(body);
        let change = laws::banking_turn_change(
            last_rate,
            self.dynamics.banking_direction,
            &mut target,
            om::dotnet_max_f(timescale / (laws::HALCYON_STEP as f32), 1.0),
            self.settings.max_angular_speed,
            clock < laws::THRESHOLD_ANGULAR_MOTOR_ENGAGED,
            stalled,
        );
        self.dynamics.banking_target_velocity = target;
        change
    }

    /// The change of angular velocity InWorldz's angular motor makes in one step, in
    /// the motor's frame, from the velocity `lastvel`: on each axis the motor ramps
    /// the velocity toward its direction by a per-step growth, kept as the motor's
    /// target for the next step, and the result blended with the velocity by the
    /// motor's grip. The grip is dropped on an axis where the velocity is already past
    /// the motor's, and on every axis while the linear motor is stalled.
    fn halcyon_angular_motor(
        &mut self,
        h: f32,
        lastvel: Vec3,
        motor: Vec3,
        motor_ts: Vec3,
        decay_ts: Vec3,
        body: &dyn VehicleBody,
    ) -> Vec3 {
        let last = lastvel;
        let dir = motor;
        let ts = motor_ts;
        let mut decay = [
            laws::movement_exp_decay(self.dynamics.angular_decay_index, decay_ts[0]),
            laws::movement_exp_decay(self.dynamics.angular_decay_index, decay_ts[1]),
            laws::movement_exp_decay(self.dynamics.angular_decay_index, decay_ts[2]),
        ];
        let mut target = [
            self.dynamics.angular_target_velocity[0],
            self.dynamics.angular_target_velocity[1],
            self.dynamics.angular_target_velocity[2],
        ];
        let attractor = [
            self.attractor_change[0],
            self.attractor_change[1],
            self.attractor_change[2],
        ];

        // If the decay hits maximum entropy no further computations are required.
        if decay[0] == 0.0 && decay[1] == 0.0 && decay[2] == 0.0 {
            self.dynamics.angular_target_velocity = ZERO;
            return ZERO;
        }

        let mut newvel = [0.0f32; 3];
        let mut ramp = [0.0f32; 3];
        let max = self.settings.max_angular_speed;

        // The attractor's timescale as the clamp reads it, held to at least the step;
        // with the attractor switched off for the region there is nothing to
        // overpower, and the clamp is out.
        let attract_timescale = if self.settings.do_vertical_attractor {
            om::dotnet_max_f(self.snap.float_at(params::F_ATTR_TS), h)
        } else {
            f32::INFINITY
        };
        for i in 0..3 {
            let dirsign = laws::pos_neg(dir[i]) as f32;

            // A target velocity is used where the velocity is lower, so that friction
            // at low speed cannot hold the motor down.
            let mut adjvel = last[i];
            if dirsign * (target[i] - adjvel) > 0.0 {
                adjvel = target[i];
            }

            ramp[i] = laws::growth_rate(adjvel, dir[i], om::dotnet_max_f(ts[i] / h, 1.0));
            newvel[i] = adjvel + adjvel * ramp[i];

            // At the crossover point, flip to indicate the velocity is growing.
            if ramp[i] == laws::THRESHOLD_INVERSE_CROSSOVER {
                ramp[i] = -ramp[i];
            }

            // Avoid zero velocity stiction when the new velocity is increasing.
            if ramp[i] > 0.0
                && dir[i] != 0.0
                && newvel[i].abs() < laws::THRESHOLD_ANGULAR_MOTOR_DELTA_V
            {
                newvel[i] = dirsign * laws::THRESHOLD_ANGULAR_MOTOR_DELTA_V * 8.0;
            }

            // The clamp against the vertical attractor, on the roll and pitch
            // velocities.
            if i < 2 && attract_timescale < laws::MAX_ATTRACT_TIMESTEP_SCALE {
                newvel[i] = laws::attractor_clamp(
                    newvel[i],
                    kind_of(self.snap.type_code()),
                    attract_timescale,
                );
            }

            // The new target: the new velocity while ramping toward zero, else held to
            // the direction.
            if dir[i] * newvel[i] < 0.0 || ramp[i] < 0.0 {
                target[i] = newvel[i];
            } else {
                target[i] = om::clamp(newvel[i], -dir[i].abs(), dir[i].abs());
            }

            newvel[i] = om::clamp(newvel[i], -max, max);

            // Release the motor when it has decayed and has no direction.
            if decay[i] == 0.0 && dir[i] == 0.0 {
                newvel[i] = last[i];
            }

            // If the velocity on the axis is already past the motor's (the motor adds
            // no power), or the attractor is acting on an axis the motor has no
            // direction on, use the velocity.
            if (attractor[i] != 0.0 && dir[i] == 0.0)
                || (ramp[i] >= 0.0 && dirsign * (last[i] - newvel[i]) > 0.0)
            {
                decay[i] = 0.0;
            }
        }

        self.dynamics.angular_target_velocity = [target[0], target[1], target[2]];

        // Accelerate the angular decay when the linear motor is stalled.
        if (decay[0] != 0.0 || decay[1] != 0.0 || decay[2] != 0.0)
            && self.is_linear_motor_stalled(body)
        {
            decay[0] = 0.0;
            decay[1] = 0.0;
            decay[2] = 0.0;
            self.dynamics.angular_decay_index = laws::MAX_DECAY_TIMESTEP_SCALE * 100.0;
            self.dynamics.angular_target_velocity = ZERO;
        }

        // Apply the decay to each axis. The blended velocity less the one the step
        // started from: the change of angular velocity the motor makes, which is
        // what the caller chains and totals.
        [
            newvel[0] * decay[0] + last[0] * (1.0 - decay[0]) - last[0],
            newvel[1] * decay[1] + last[1] * (1.0 - decay[1]) - last[1],
            newvel[2] * decay[2] + last[2] * (1.0 - decay[2]) - last[2],
        ]
    }

    // =====================================================================
    // The driver's camera (mouselook)
    // =====================================================================

    /// The angular motor's direction with VEHICLE_FLAG_MOUSELOOK_STEER or
    /// VEHICLE_FLAG_MOUSELOOK_BANK set, a driver's camera known and the driver in
    /// mouselook: each aimed axis asks for the turning rate that would close its
    /// angle to the camera in one motor timescale, held to that axis of the script's
    /// motor direction. Without a driver's camera, or with the driver not in
    /// mouselook, the flags change nothing.
    fn mouselook_motor(&self, mut motor: Vec3, motor_ts: Vec3) -> Vec3 {
        let mouselook = params::MOUSELOOK_STEER | params::MOUSELOOK_BANK;
        // InWorldz sets the motor from the camera in simulate_mouselook_input instead.
        if self.inworldz() || (self.snap.flags() & mouselook) == 0 {
            return motor;
        }
        let camera = match self.driver_camera.as_ref().and_then(|f| f()) {
            Some(view) if view.in_mouselook => view.at,
            _ => return motor,
        };
        if !camera[0].is_finite()
            || !camera[1].is_finite()
            || !camera[2].is_finite()
            || om::len_squared(camera) < MIN_CAMERA_AXIS
        {
            return motor;
        }

        // Where the camera looks in the vehicle's frame: its yaw from the x axis
        // (about +z, positive to the left) and its pitch (about +y, positive nose
        // down).
        let d = om::mul_quat(om::normalize(camera), om::quat_inverse(self.rotation));
        let yaw = f64::from(d[1]).atan2(f64::from(d[0]));
        let pitch = -f64::from(d[2]).atan2(f64::from(d[0] * d[0] + d[1] * d[1]).sqrt());
        motor[1] = aim(pitch, motor[1], motor_ts[1]);
        if (self.snap.flags() & params::MOUSELOOK_BANK) != 0 {
            motor[0] = aim(-yaw, motor[0], motor_ts[0]);
        } else {
            motor[2] = aim(yaw, motor[2], motor_ts[2]);
        }
        motor
    }

    /// InWorldz's camera steering: which sets the angular motor from the driver's
    /// camera on every step in place of [`Self::mouselook_motor`]'s aim. STEERING sets
    /// the angular motor to (0, pitch share x the script's y, yaw share x the script's
    /// z) when either share is not 0; BANKING to (-yaw share x the script's x, 0, 0)
    /// when the yaw share is not 0. Both set, banking is the later and stands.
    fn simulate_mouselook_input(&mut self, body: &mut dyn VehicleBody) {
        let any = params::MOUSELOOK_STEER
            | params::MOUSELOOK_BANK
            | params::MOUSE_POINT_STEER
            | params::MOUSE_POINT_BANK;
        let flags = self.snap.flags();
        if (flags & any) == 0 {
            return;
        }
        let view = match self.driver_camera.as_ref().and_then(|f| f()) {
            Some(view) => view,
            None => return,
        };
        let camera = view.at;
        if !camera[0].is_finite()
            || !camera[1].is_finite()
            || !camera[2].is_finite()
            || om::len_squared(camera) < MIN_CAMERA_AXIS
        {
            return;
        }

        let steering = ((flags & params::MOUSELOOK_STEER) != 0 && view.in_mouselook)
            || (flags & params::MOUSE_POINT_STEER) != 0;
        let banking = ((flags & params::MOUSELOOK_BANK) != 0 && view.in_mouselook)
            || (flags & params::MOUSE_POINT_BANK) != 0;
        if !steering && !banking {
            return;
        }

        let to_vehicle = om::quat_inverse(self.rotation);
        let d = om::mul_quat(om::normalize(camera), to_vehicle);
        let xcam = self.mouselook_share(d[1], params::F_MOUSE_AZ);
        // The pitch share is the vertical part of the camera's forward axis in the
        // vehicle's frame, positive for a camera looking down.
        let ycam = if (flags & params::LIMIT_ROLL_ONLY) != 0 {
            0.0
        } else {
            self.mouselook_share(-d[2], params::F_MOUSE_ALT)
        };
        let direction = self.snap.vector_at(params::V_ANG_DIR);
        if steering && (xcam != 0.0 || ycam != 0.0) {
            self.move_angular([0.0, ycam * direction[1], xcam * direction[2]], body);
        }
        if banking && xcam != 0.0 {
            self.move_angular([-xcam * direction[0], 0.0, 0.0], body);
        }
    }

    /// A camera's offset on one axis as InWorldz shapes it: the component of the
    /// camera's direction (in the vehicle's frame) times pi / 2 over the range, held
    /// to -1..1; 0 while that is no more than the mouselook angle, which with the
    /// default range is a camera within 2.8 degrees of the heading; outside it the
    /// sign times (e^|x| - 1) / (e - 1).
    fn mouselook_share(&self, component: f32, range: usize) -> f32 {
        let most = self.snap.float_at(range);
        // The C# tests `!(most > 0f)`, which a NaN range also fails: the share is 0.
        if most.is_nan() || most <= 0.0 {
            return 0.0;
        }
        let share = om::clamp(
            component * (std::f64::consts::PI / 2.0) as f32 / most,
            -1.0,
            1.0,
        );
        let size = share.abs();
        if size <= laws::THRESHOLD_MOUSELOOK_ANGLE {
            return 0.0;
        }
        om::sign(share) as f32
            * ((f64::from(size).exp() - 1.0) / (std::f64::consts::E - 1.0)) as f32
    }

    /// InWorldz: "Skip angular motor action if in camera mouselook mode and mouselook
    /// steer or bank are enabled": while the driver is in mouselook with either flag
    /// set, a script's set of the angular motor direction is kept as the direction the
    /// camera's share is taken of, and does not move the motor.
    fn script_motor_ignored(&self) -> bool {
        self.inworldz()
            && (self.live.flags() & (params::MOUSELOOK_STEER | params::MOUSELOOK_BANK)) != 0
            && self
                .driver_camera
                .as_ref()
                .and_then(|f| f())
                .is_some_and(|v| v.in_mouselook)
    }
}

/// The most Halcyon steps (of 15 ms) one collision step runs, as the motor solver
/// caps its panels. The count comes from the host's step length, so a step past the
/// cap runs the cap and reports the drop (`physics.vehicle-halcyon-steps`) instead
/// of looping the motor, hover and attractor laws without bound; the time past the
/// cap is dropped, as the substep accumulator drops a heartbeat past its cap.
const MAX_HALCYON_STEPS: i32 = 256;

/// The number of Halcyon steps (of 15 ms) that fall due when `h` seconds are added to
/// the time `carry` carries; the carry keeps the remainder. The small allowance keeps
/// three steps of exactly 5 ms from being one rounding error short of a step.
/// `route` names the clock in the drop report. A non-finite `h` or carry would leave
/// the carry non-finite forever, silently disabling every Halcyon sub-step, so it
/// resets the carry and runs nothing this step.
fn steps_due(carry: &mut f64, h: f64, route: &'static str) -> i32 {
    if !h.is_finite() || !carry.is_finite() {
        *carry = 0.0;
        return 0;
    }
    *carry += h;
    let due = (*carry / laws::HALCYON_STEP + 1e-6).floor() as i32;
    if due <= 0 {
        return 0;
    }
    if due > MAX_HALCYON_STEPS {
        drop_bound(
            PHYSICS_VEHICLE_HALCYON_STEPS,
            LimitKind::Hard,
            u64::try_from(MAX_HALCYON_STEPS).unwrap_or(u64::MAX),
            due as u64,
            route,
        );
        *carry = 0.0;
        return MAX_HALCYON_STEPS;
    }
    *carry = om::dotnet_max(0.0, *carry - due as f64 * laws::HALCYON_STEP);
    due
}

/// The turning rate an aimed axis asks for: the angle over the motor timescale (at
/// least the solver's minimum), held to the script's direction on that axis.
fn aim(angle: f64, most: f32, timescale: f32) -> f32 {
    let limit = f64::from(most.abs());
    let denom = om::dotnet_max(f64::from(timescale), solver::MIN_TIMESTEP_SCALE);
    om::math_clamp(angle / denom, -limit, limit) as f32
}

/// The friction step on each axis (no motor, a constant acceleration).
fn friction_step_vec(v0: Vec3, friction_ts: Vec3, h: f32, accel: Vec3) -> Vec3 {
    [
        solver::friction_step(
            f64::from(v0[0]),
            f64::from(friction_ts[0]),
            f64::from(h),
            f64::from(accel[0]),
        ) as f32,
        solver::friction_step(
            f64::from(v0[1]),
            f64::from(friction_ts[1]),
            f64::from(h),
            f64::from(accel[1]),
        ) as f32,
        solver::friction_step(
            f64::from(v0[2]),
            f64::from(friction_ts[2]),
            f64::from(h),
            f64::from(accel[2]),
        ) as f32,
    ]
}

#[cfg(test)]
mod step_oracle {
    //! The IVehicleBody step recording the vehicle chain closes on (Q160 / P3.20a),
    //! replayed against the pin. Every case re-runs a VehicleStepSplitTests sequence on
    //! the port's [`VehicleController`] over a logging body that mirrors the pin's
    //! `BehaviourBody`, and compares the ordered reads and writes the controller makes,
    //! the state the body takes after each advance and the final state against
    //! `fixtures/jolt-file/vehicle-step/steps.txt`, recorded from the pinned C# by
    //! `tools/jolt-config-oracle/VehicleStepOracle.cs` at the Jolt pin. The replay does
    //! not re-run the sensor sweep or the solver; the body takes the gravity share the
    //! controller sets and turns by its angular velocity, as the pin's test body does.
    //!
    //! Sources followed (OpenSim-Tranquillity at the Jolt pin, REFERENCES.md):
    //!   VehicleStepSplitTests.cs 24-156   the seven test methods and their sequences
    //!   VehicleBehaviourRig.cs 19-137     the body and rig the tests run on
    //!   IVehicleBody.cs 42-100            the interface the controller reads and writes
    //!   VehicleController.cs 1-65         the seam the port cites
    //!   VehicleController.cs 822-874      RestoreFlags and RestoreFlagsOverPreset,
    //!                                     the saved vehicle's flag words (P3.24b)
    //!   JoltPrim.cs 2663-2678             the whole-step fallback
    //!
    //! The turn in [`LoggingBody::advance`] is System.Numerics', not OpenMetaverse's;
    //! the [`sn`] module mirrors it bit for bit (axis-angle without normalising the
    //! axis, the multiply term order System.Numerics uses, `Concatenate(q1, q2)` as
    //! `q2 * q1`, and a pairwise-length normalise), pinned against the real
    //! System.Numerics in `.scratch/snturn.cs`.

    use super::{DriverView, VehicleController, params};
    use crate::jolt_config::{VehicleBehaviour, VehiclePresetSet};
    use crate::vehicle_body::{MotorRunningState, VehicleBody};
    use crate::vehicle_laws::VehicleSettings;
    use crate::vehicle_math::{self as om, Quat, Vec3};
    use crate::vehicle_params::Kind;
    use sha2::{Digest, Sha256};
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    // The script-level parameter codes the sequences set (VehicleConstants.cs at the
    // pin; the same values as vehicle_params' private P_* constants).
    const P_LINEAR_FRICTION: i32 = 16;
    const P_ANGULAR_FRICTION: i32 = 17;
    const P_LINEAR_MOTOR: i32 = 18;
    const P_ANGULAR_MOTOR: i32 = 19;
    const P_LINEAR_MOTOR_OFFSET: i32 = 20;
    const P_HOVER_HEIGHT: i32 = 24;
    const P_HOVER_EFFICIENCY: i32 = 25;
    const P_HOVER_TIMESCALE: i32 = 26;
    const P_BUOYANCY: i32 = 27;
    const P_LINEAR_DEFLECTION_TIMESCALE: i32 = 29;
    const P_ANGULAR_DEFLECTION_EFFICIENCY: i32 = 32;
    const P_ANGULAR_DEFLECTION_TIMESCALE: i32 = 33;
    const P_ANGULAR_MOTOR_TIMESCALE: i32 = 34;
    const P_ANGULAR_MOTOR_DECAY: i32 = 35;
    const P_ATTRACTION_EFFICIENCY: i32 = 36;
    const P_ATTRACTION_TIMESCALE: i32 = 37;
    const P_BANKING_EFFICIENCY: i32 = 38;
    const P_BANKING_MIX: i32 = 39;
    /// The script-level code of `BANKING_TIMESCALE` (VehicleParamCodes.cs 40).
    const P_BANKING_TIMESCALE: i32 = 40;
    const P_BANKING_AZIMUTH: i32 = 11_003;
    const P_INVERTED_BANKING: i32 = 11_006;
    const P_DISABLE_ABOVE: i32 = 11_004;
    const P_DISABLE_AFTER: i32 = 11_005;
    const P_LINEAR_WIND: i32 = 12_001;
    const TYPE_SLED: i32 = 1;
    const TYPE_CAR: i32 = 2;
    const TYPE_BOAT: i32 = 3;
    const TYPE_AIRPLANE: i32 = 4;
    const TYPE_BALLOON: i32 = 5;
    const FLAG_LIMIT_ROLL_ONLY: i32 = 2;
    // The four hover flags the row names, at the script-level numbers
    // VehicleConstants.cs' VehicleFlag gives them, 163-170 (Q163).
    const FLAG_HOVER_WATER_ONLY: i32 = 4;
    const FLAG_HOVER_TERRAIN_ONLY: i32 = 8;
    const FLAG_HOVER_GLOBAL_HEIGHT: i32 = 16;
    const FLAG_HOVER_UP_ONLY: i32 = 32;
    const FLAG_LIMIT_MOTOR_UP: i32 = 64;
    const FLAG_MOUSELOOK_STEER: i32 = 128;
    const FLAG_MOUSELOOK_BANK: i32 = 256;
    const FLAG_LIMIT_MOTOR_DOWN: i32 = 0x40_000;
    const FLAG_MOUSEPOINT_STEER: i32 = 0x10_0000;
    const FLAG_MOUSEPOINT_BANK: i32 = 0x20_0000;
    // The script-level numbers of VehicleConstants.cs' VehicleFlag, which the
    // controller maps to the engine's bits (VehicleController.FromScriptFlags, the
    // Rust from_script_flags): the script sends REACT_TO_WIND 0x20000 and the engine
    // stores it at 1 << 20. The saved-record words of the restore cases use the same
    // script-level numbers.
    const SCRIPT_REACT_TO_WIND: i32 = 0x20_000;

    const UPDATE: f32 = 1.0 / 45.0;

    /// System.Numerics' quaternion maths, mirrored bit for bit (see the module doc).
    mod sn {
        pub type Q = [f32; 4];

        /// `CreateFromAxisAngle`: the axis is used as given (not normalised), the
        /// vector part `axis * sin(angle / 2)` and the scalar `cos(angle / 2)`, both
        /// from the double-precision sine and cosine cast back to single.
        pub fn create_from_axis_angle(axis: [f32; 3], angle: f32) -> Q {
            let half = angle * 0.5;
            let s = (f64::from(half)).sin() as f32;
            let c = (f64::from(half)).cos() as f32;
            [axis[0] * s, axis[1] * s, axis[2] * s, c]
        }

        /// `Multiply`, in System.Numerics' term order (not OpenMetaverse's).
        pub fn multiply(a: Q, b: Q) -> Q {
            let x = ((a[3] * b[0] + a[0] * b[3]) + a[1] * b[2]) - a[2] * b[1];
            let y = ((a[3] * b[1] - a[0] * b[2]) + a[1] * b[3]) + a[2] * b[0];
            let z = ((a[3] * b[2] + a[0] * b[1]) - a[1] * b[0]) + a[2] * b[3];
            let w = ((a[3] * b[3] - a[0] * b[0]) - a[1] * b[1]) - a[2] * b[2];
            [x, y, z, w]
        }

        /// `Concatenate(q1, q2)` is `q2 * q1`.
        pub fn concatenate(q1: Q, q2: Q) -> Q {
            multiply(q2, q1)
        }

        /// `Length`: the pairwise sum of squares, then the square root.
        pub fn length(q: Q) -> f32 {
            let s = (q[0] * q[0] + q[1] * q[1]) + (q[2] * q[2] + q[3] * q[3]);
            (s as f64).sqrt() as f32
        }

        /// `Normalize`: each component divided by the length.
        pub fn normalize(q: Q) -> Q {
            let l = length(q);
            [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
        }
    }

    /// OpenMetaverse's `Quaternion.CreateFromAxisAngle` (the `Tilt` helper uses it):
    /// the axis normalised, the vector part `axis * sin(angle / 2)`, the scalar
    /// `cos(angle / 2)`.
    fn om_cfaa(axis: Vec3, angle: f32) -> Quat {
        let half = angle * 0.5;
        let s = (f64::from(half)).sin() as f32;
        let c = (f64::from(half)).cos() as f32;
        let n = om::normalize(axis);
        [n[0] * s, n[1] * s, n[2] * s, c]
    }

    fn fx(value: f32) -> String {
        format!("{:08X}", value.to_bits())
    }

    fn fx3(v: Vec3) -> String {
        format!("{} {} {}", fx(v[0]), fx(v[1]), fx(v[2]))
    }

    fn fx4(q: Quat) -> String {
        format!("{} {} {} {}", fx(q[0]), fx(q[1]), fx(q[2]), fx(q[3]))
    }

    fn hex_bytes(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{:02X}", b)).collect()
    }

    fn sha_lines(lines: &[String]) -> String {
        let mut hasher = Sha256::new();
        for line in lines {
            hasher.update(line.as_bytes());
        }
        hex_bytes(&hasher.finalize())
    }

    /// A mirror of the pin's `BehaviourBody` with the access log added. `advance` and
    /// `record_state` read the backing fields, so neither logs.
    struct LoggingBody {
        position: Vec3,
        orientation: Quat,
        linear: Vec3,
        angular: Vec3,
        gravity: Vec3,
        gravity_factor: f32,
        gravity_multiplier: f32,
        contact_mu: f32,
        slope_rad: f64,
        terrain_level: f32,
        water_level: f32,
        hold_orientation: bool,
        wind_at: Option<Rc<dyn Fn(Vec3) -> Vec3>>,
        bounds_half_size: Vec3,
        ray_floor_z: f32,
        log_on: bool,
        log: RefCell<Vec<String>>,
        seq: Cell<usize>,
        wind_reads: Cell<u32>,
        rays_cast: Cell<u32>,
        state: RefCell<Vec<String>>,
    }

    impl LoggingBody {
        fn new() -> Self {
            Self {
                position: [128.0, 128.0, 100.0],
                orientation: om::IDENTITY,
                linear: om::ZERO,
                angular: om::ZERO,
                gravity: [0.0, 0.0, -9.80665],
                gravity_factor: 1.0,
                gravity_multiplier: 1.0,
                contact_mu: f32::NAN,
                slope_rad: 0.0,
                terrain_level: 0.0,
                water_level: -100.0,
                hold_orientation: false,
                wind_at: None,
                bounds_half_size: om::ZERO,
                ray_floor_z: f32::NAN,
                log_on: false,
                log: RefCell::new(Vec::new()),
                seq: Cell::new(0),
                wind_reads: Cell::new(0),
                rays_cast: Cell::new(0),
                state: RefCell::new(Vec::new()),
            }
        }

        fn add(&self, member: &str, op: char, payload: &str) {
            if !self.log_on {
                return;
            }
            let seq = self.seq.get();
            self.seq.set(seq + 1);
            let mut line = format!("{seq} {member} {op}");
            if !payload.is_empty() {
                line.push(' ');
                line.push_str(payload);
            }
            line.push('\n');
            self.log.borrow_mut().push(line);
        }

        fn record_state(&self) {
            let tokens = [
                self.orientation[0],
                self.orientation[1],
                self.orientation[2],
                self.orientation[3],
                self.angular[0],
                self.angular[1],
                self.angular[2],
                self.linear[0],
                self.linear[1],
                self.linear[2],
                self.position[2],
                self.gravity_factor,
            ];
            let line: String = tokens.iter().map(|t| fx(*t)).collect::<Vec<_>>().join(" ");
            self.state.borrow_mut().push(line + "\n");
        }

        /// The engine's step for this body, as the pin's `BehaviourBody.Advance` runs
        /// it: the gravity share, then the position, then the angular-velocity turn.
        fn advance(&mut self, h: f64) {
            self.linear = om::add(
                self.linear,
                om::mul(self.gravity, self.gravity_factor * (h as f32)),
            );
            if !self.contact_mu.is_nan() {
                let normal = [
                    (self.slope_rad).sin() as f32,
                    0.0,
                    (self.slope_rad).cos() as f32,
                ];
                self.linear = om::sub(self.linear, om::mul(normal, om::dot(self.linear, normal)));
                let along = om::len(self.linear);
                if along > 0.0 {
                    let slow = ((self.contact_mu * -self.gravity[2]) as f64
                        * self.slope_rad.cos()
                        * h) as f32;
                    let scale = om::dotnet_max_f(0.0, along - slow) / along;
                    self.linear = om::mul(self.linear, scale);
                }
            }
            self.position = om::add(self.position, om::mul(self.linear, h as f32));
            if self.hold_orientation {
                return;
            }
            let w = self.angular;
            let speed = om::len(w);
            if speed <= 0.0 {
                return;
            }
            let axis = [w[0] / speed, w[1] / speed, w[2] / speed];
            let angle = ((speed as f64) * h) as f32;
            let turn = sn::create_from_axis_angle(axis, angle);
            let next = sn::normalize(sn::concatenate(self.orientation, turn));
            self.orientation = next;
        }

        fn final12(&self) -> String {
            let o = self.orientation;
            let w = self.angular;
            let v = self.linear;
            format!(
                "{} {} {} {} {} {} {} {} {} {} {} {}",
                fx(o[0]),
                fx(o[1]),
                fx(o[2]),
                fx(o[3]),
                fx(w[0]),
                fx(w[1]),
                fx(w[2]),
                fx(v[0]),
                fx(v[1]),
                fx(v[2]),
                fx(self.position[2]),
                fx(self.gravity_factor)
            )
        }
    }

    impl VehicleBody for LoggingBody {
        fn position(&self) -> Vec3 {
            self.add("Position", 'r', &fx3(self.position));
            self.position
        }
        fn orientation(&self) -> Quat {
            self.add("Orientation", 'r', &fx4(self.orientation));
            self.orientation
        }
        fn linear_velocity(&self) -> Vec3 {
            self.add("LinearVelocity", 'r', &fx3(self.linear));
            self.linear
        }
        fn set_linear_velocity(&mut self, velocity: Vec3) {
            self.add("LinearVelocity", 'w', &fx3(velocity));
            self.linear = velocity;
        }
        fn angular_velocity(&self) -> Vec3 {
            self.add("AngularVelocity", 'r', &fx3(self.angular));
            self.angular
        }
        fn set_angular_velocity(&mut self, angular_velocity: Vec3) {
            self.add("AngularVelocity", 'w', &fx3(angular_velocity));
            self.angular = angular_velocity;
        }
        fn mass(&self) -> f32 {
            self.add("Mass", 'r', &fx(1000.0));
            1000.0
        }
        fn inertia_diagonal(&self) -> Vec3 {
            self.add("InertiaDiagonal", 'r', &fx3([200.0, 400.0, 500.0]));
            [200.0, 400.0, 500.0]
        }
        fn gravity(&self) -> Vec3 {
            self.add("Gravity", 'r', &fx3(self.gravity));
            self.gravity
        }
        fn set_gravity_factor(&mut self, factor: f32) {
            self.add("SetGravityFactor", 'w', &fx(factor));
            self.gravity_factor = factor;
        }
        fn gravity_multiplier(&self) -> f32 {
            self.add("GravityMultiplier", 'r', &fx(self.gravity_multiplier));
            self.gravity_multiplier
        }
        fn has_collision(&self) -> bool {
            let hit = !self.contact_mu.is_nan();
            self.add("HasCollision", 'r', if hit { "1" } else { "0" });
            hit
        }
        fn add_force(&mut self, force: Vec3) {
            self.add("AddForce", 'c', &fx3(force));
        }
        fn add_torque(&mut self, torque: Vec3) {
            self.add("AddTorque", 'c', &fx3(torque));
        }
        fn keep_awake(&mut self) {
            self.add("KeepAwake", 'c', "");
        }
        fn get_terrain_height(&self, pos: Vec3) -> f32 {
            // The level the case injected (Q163 / P3.21a); every case before it ran on
            // 0.0, which is what the pin's mirror body returned.
            let height = self.terrain_level;
            self.add(
                "GetTerrainHeight",
                'r',
                &format!("{} {}", fx3(pos), fx(height)),
            );
            height
        }
        fn get_water_level(&self, pos: Vec3) -> f32 {
            self.add(
                "GetWaterLevel",
                'r',
                &format!("{} {}", fx3(pos), fx(self.water_level)),
            );
            self.water_level
        }
        fn try_get_bounds(&self) -> Option<(Vec3, Vec3)> {
            let center = om::ZERO;
            let half_size = self.bounds_half_size;
            let hit = half_size[0] > 0.0 && half_size[1] > 0.0 && half_size[2] > 0.0;
            if hit {
                self.add(
                    "TryGetBounds",
                    'r',
                    &format!("1 {} {}", fx3(center), fx3(half_size)),
                );
            } else {
                self.add("TryGetBounds", 'r', "0");
            }
            if hit { Some((center, half_size)) } else { None }
        }
        fn cast_ray_nearest(
            &mut self,
            origin: Vec3,
            direction: Vec3,
            max_distance: f32,
        ) -> Option<f32> {
            self.rays_cast.set(self.rays_cast.get() + 1);
            let mut distance = 0.0f32;
            let hit;
            if self.ray_floor_z.is_nan() || direction[2] >= 0.0 {
                hit = false;
            } else {
                let t = (self.ray_floor_z - origin[2]) / direction[2] * om::len(direction);
                if t < 0.0 || t > max_distance {
                    hit = false;
                } else {
                    distance = t;
                    hit = true;
                }
            }
            let mut payload = format!(
                "{} {} {} {}",
                fx3(origin),
                fx3(direction),
                fx(max_distance),
                if hit { "1" } else { "0" }
            );
            if hit {
                payload.push(' ');
                payload.push_str(&fx(distance));
            }
            self.add("CastRayNearest", 'r', &payload);
            if hit { Some(distance) } else { None }
        }
        fn try_get_wind(&self, position: Vec3) -> Option<Vec3> {
            self.wind_reads.set(self.wind_reads.get() + 1);
            let (wind, hit) = match &self.wind_at {
                Some(wind_at) => (wind_at(position), true),
                None => (om::ZERO, false),
            };
            let mut payload = format!("{} {}", fx3(position), if hit { "1" } else { "0" });
            if hit {
                payload.push(' ');
                payload.push_str(&fx3(wind));
            }
            self.add("TryGetWind", 'r', &payload);
            if hit { Some(wind) } else { None }
        }
    }

    /// The pin's `CountingBody` for the torque test, with the access log added. Its
    /// gravity is zero and its `SetGravityFactor` stores nothing, so the view's gravity
    /// factor is the 1 it never stores; the call is still recorded.
    struct CountingBody {
        position: Vec3,
        orientation: Quat,
        linear: Vec3,
        angular: Vec3,
        log_on: bool,
        log: RefCell<Vec<String>>,
        seq: Cell<usize>,
        torque_calls: Cell<u32>,
        force_calls: Cell<u32>,
    }

    impl CountingBody {
        fn new() -> Self {
            Self {
                position: [128.0, 128.0, 100.0],
                orientation: om::IDENTITY,
                linear: om::ZERO,
                angular: om::ZERO,
                log_on: false,
                log: RefCell::new(Vec::new()),
                seq: Cell::new(0),
                torque_calls: Cell::new(0),
                force_calls: Cell::new(0),
            }
        }

        fn add(&self, member: &str, op: char, payload: &str) {
            if !self.log_on {
                return;
            }
            let seq = self.seq.get();
            self.seq.set(seq + 1);
            let mut line = format!("{seq} {member} {op}");
            if !payload.is_empty() {
                line.push(' ');
                line.push_str(payload);
            }
            line.push('\n');
            self.log.borrow_mut().push(line);
        }

        fn final12(&self) -> String {
            let o = self.orientation;
            let w = self.angular;
            let v = self.linear;
            format!(
                "{} {} {} {} {} {} {} {} {} {} {} {}",
                fx(o[0]),
                fx(o[1]),
                fx(o[2]),
                fx(o[3]),
                fx(w[0]),
                fx(w[1]),
                fx(w[2]),
                fx(v[0]),
                fx(v[1]),
                fx(v[2]),
                fx(self.position[2]),
                fx(1.0)
            )
        }
    }

    impl VehicleBody for CountingBody {
        fn position(&self) -> Vec3 {
            self.add("Position", 'r', &fx3(self.position));
            self.position
        }
        fn orientation(&self) -> Quat {
            self.add("Orientation", 'r', &fx4(self.orientation));
            self.orientation
        }
        fn linear_velocity(&self) -> Vec3 {
            self.add("LinearVelocity", 'r', &fx3(self.linear));
            self.linear
        }
        fn set_linear_velocity(&mut self, velocity: Vec3) {
            self.add("LinearVelocity", 'w', &fx3(velocity));
            self.linear = velocity;
        }
        fn angular_velocity(&self) -> Vec3 {
            self.add("AngularVelocity", 'r', &fx3(self.angular));
            self.angular
        }
        fn set_angular_velocity(&mut self, angular_velocity: Vec3) {
            self.add("AngularVelocity", 'w', &fx3(angular_velocity));
            self.angular = angular_velocity;
        }
        fn mass(&self) -> f32 {
            self.add("Mass", 'r', &fx(1000.0));
            1000.0
        }
        fn inertia_diagonal(&self) -> Vec3 {
            self.add("InertiaDiagonal", 'r', &fx3([200.0, 400.0, 500.0]));
            [200.0, 400.0, 500.0]
        }
        fn gravity(&self) -> Vec3 {
            self.add("Gravity", 'r', &fx3(om::ZERO));
            om::ZERO
        }
        fn set_gravity_factor(&mut self, factor: f32) {
            self.add("SetGravityFactor", 'w', &fx(factor));
        }
        fn gravity_multiplier(&self) -> f32 {
            self.add("GravityMultiplier", 'r', &fx(1.0));
            1.0
        }
        fn has_collision(&self) -> bool {
            self.add("HasCollision", 'r', "0");
            false
        }
        fn add_force(&mut self, force: Vec3) {
            self.force_calls.set(self.force_calls.get() + 1);
            self.add("AddForce", 'c', &fx3(force));
        }
        fn add_torque(&mut self, torque: Vec3) {
            self.torque_calls.set(self.torque_calls.get() + 1);
            self.add("AddTorque", 'c', &fx3(torque));
        }
        fn keep_awake(&mut self) {
            self.add("KeepAwake", 'c', "");
        }
        fn get_terrain_height(&self, pos: Vec3) -> f32 {
            let height = 0.0f32;
            self.add(
                "GetTerrainHeight",
                'r',
                &format!("{} {}", fx3(pos), fx(height)),
            );
            height
        }
        fn get_water_level(&self, pos: Vec3) -> f32 {
            self.add(
                "GetWaterLevel",
                'r',
                &format!("{} {}", fx3(pos), fx(-100.0)),
            );
            -100.0
        }
        fn try_get_bounds(&self) -> Option<(Vec3, Vec3)> {
            self.add("TryGetBounds", 'r', "0");
            None
        }
        fn cast_ray_nearest(
            &mut self,
            origin: Vec3,
            direction: Vec3,
            max_distance: f32,
        ) -> Option<f32> {
            self.add(
                "CastRayNearest",
                'r',
                &format!("{} {} {} 0", fx3(origin), fx3(direction), fx(max_distance)),
            );
            None
        }
        fn try_get_wind(&self, position: Vec3) -> Option<Vec3> {
            self.add("TryGetWind", 'r', &format!("{} 0", fx3(position)));
            None
        }
    }

    /// A mirror of the pin's `BehaviourRig`: the body, the controller on the injected
    /// clock, and the step helpers. The constructor's disables run in the pin's order.
    struct Rig {
        body: LoggingBody,
        car: VehicleController,
        now: Arc<Mutex<f64>>,
    }

    /// The rig's clock as the controller takes it: the seconds it has accumulated
    /// so far, in the host's ticks (1e7 to the second). `Arc` and `Send + Sync`
    /// because the controller crosses threads inside a collision step (Q161).
    fn rig_clock(now: &Arc<Mutex<f64>>) -> Arc<dyn Fn() -> i64 + Send + Sync> {
        let now = Arc::clone(now);
        Arc::new(move || {
            let seconds = *now
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (seconds * 1e7) as i64
        })
    }

    impl Rig {
        fn new(settings: VehicleSettings, type_code: i32, gravity: bool) -> Self {
            let now = Arc::new(Mutex::new(0.0f64));
            let mut car = VehicleController::new(settings, 1.0, rig_clock(&now));
            let mut body = LoggingBody::new();
            car.process_type_change(type_code);
            if !gravity {
                body.gravity = om::ZERO;
            }
            car.process_float_param(P_ATTRACTION_TIMESCALE, 1000.0, &mut body);
            car.process_float_param(P_BANKING_EFFICIENCY, 0.0, &mut body);
            car.process_float_param(P_LINEAR_DEFLECTION_TIMESCALE, 1000.0, &mut body);
            car.process_float_param(P_ANGULAR_DEFLECTION_TIMESCALE, 1000.0, &mut body);
            car.process_float_param(P_HOVER_TIMESCALE, 1000.0, &mut body);
            car.process_float_param(P_BUOYANCY, 0.0, &mut body);
            car.process_vector_param(P_LINEAR_FRICTION, [1000.0; 3], &mut body);
            car.process_vector_param(P_ANGULAR_FRICTION, [1000.0; 3], &mut body);
            car.process_vehicle_flags(FLAG_LIMIT_MOTOR_UP, true);
            Self { body, car, now }
        }

        fn step_update(&mut self, h: f64, collision_steps: i32) {
            let sub = h / f64::from(collision_steps);
            self.car.begin_update(h as f32, &mut self.body);
            for _ in 0..collision_steps {
                self.car.step_once(sub as f32, &mut self.body);
                self.body.advance(sub);
                self.body.record_state();
                *self
                    .now
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) += sub;
            }
        }

        fn step(&mut self, h: f64) {
            self.car.step(h as f32, &mut self.body);
            self.body.advance(h);
            self.body.record_state();
            *self
                .now
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) += h;
        }

        fn tilt(&mut self, roll_degrees: f64, pitch_degrees: f64) {
            let pitch = (pitch_degrees * (std::f64::consts::PI / 180.0)) as f32;
            let roll = (roll_degrees * (std::f64::consts::PI / 180.0)) as f32;
            let pitch_quat = om_cfaa(om::UNIT_Y, pitch);
            let roll_quat = om_cfaa(om::UNIT_X, roll);
            let next = om::quat_mul(pitch_quat, roll_quat);
            // The pin's Tilt helper assigns through the body's Orientation
            // property, which logs while the case logs (LoggingBody.Orientation's
            // setter): a tilt between Updates therefore stands in the access log.
            // add() no-ops while logging is off, so the tilts before a case's
            // logging stay unlogged as before (Q162's banking-order case flips
            // the roll mid-run).
            self.body.add("Orientation", 'w', &fx4(next));
            self.body.orientation = next;
        }
    }

    /// The wind rig the split tests use: an InWorldz car that reacts to wind, with a
    /// steady 5 m/s wind along x at 0.5 efficiency on x and y.
    fn wind_rig() -> Rig {
        let mut rig = wind_rig_unflagged();
        rig.car.process_vehicle_flags(SCRIPT_REACT_TO_WIND, false);
        rig
    }

    /// The wind rig without the wind flag: the same InWorldz car with the wind
    /// efficiency and a steady wind, which nothing pushes until a flag or a restored
    /// record asks for it.
    fn wind_rig_unflagged() -> Rig {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            false,
        );
        rig.car
            .process_vector_param(P_LINEAR_WIND, [0.5, 0.5, 0.0], &mut rig.body);
        rig.body.wind_at = Some(Rc::new(|_| [5.0f32, 0.0, 0.0]));
        rig
    }

    fn after_one_update_rig() -> Rig {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            false,
        );
        rig.car
            .process_float_param(P_ATTRACTION_TIMESCALE, 490.0, &mut rig.body);
        rig.car
            .process_float_param(P_ATTRACTION_EFFICIENCY, 0.5, &mut rig.body);
        rig.tilt(5.0, 0.0);
        let orientation = rig.body.orientation;
        rig.body.angular = om::mul(om::mul_quat(om::UNIT_X, orientation), 0.5);
        rig
    }

    /// One recorded case, as the replay computes it.
    struct CaseResult {
        access: String,
        trace: Option<String>,
        engine: Option<String>,
        final_state: String,
        shows: Vec<(String, String)>,
    }

    fn logging_result(body: &LoggingBody, shows: Vec<(String, String)>) -> CaseResult {
        let access = sha_lines(&body.log.borrow());
        let state = body.state.borrow();
        CaseResult {
            access,
            trace: if state.is_empty() {
                None
            } else {
                Some(sha_lines(&state))
            },
            engine: None,
            final_state: body.final12(),
            shows,
        }
    }

    fn counting_result(body: &CountingBody, shows: Vec<(String, String)>) -> CaseResult {
        CaseResult {
            access: sha_lines(&body.log.borrow()),
            trace: None,
            engine: None,
            final_state: body.final12(),
            shows,
        }
    }

    fn param_during_update(n: i32) -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.body.linear = [10.0, 0.0, 0.0];
        rig.body.log_on = true;
        rig.car.begin_update(UPDATE, &mut rig.body);
        rig.car
            .process_vector_param(P_LINEAR_FRICTION, [0.5, 1000.0, 1000.0], &mut rig.body);
        let sub = UPDATE / n as f32;
        for _ in 0..n {
            rig.car.step_once(sub, &mut rig.body);
            rig.body.advance(f64::from(sub));
            rig.body.record_state();
        }
        let after_first = rig.body.linear[0];
        rig.car.begin_update(UPDATE, &mut rig.body);
        for _ in 0..n {
            rig.car.step_once(sub, &mut rig.body);
            rig.body.advance(f64::from(sub));
            rig.body.record_state();
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("after_first_update_x".to_string(), fx(after_first)),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    fn motor_waits() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.car.defer_state_changes = true;
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.body.log_on = true;
        rig.car.begin_update(UPDATE, &mut rig.body);
        rig.car.step_once(UPDATE, &mut rig.body);
        rig.body.log_on = false;
        // The host with no collision steps: the setting acts at once.
        let mut plain = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        plain
            .car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut plain.body);
        logging_result(
            &rig.body,
            vec![
                (
                    "deferred_linear_motor_set".to_string(),
                    if rig.car.linear_motor_set() { "1" } else { "0" }.to_string(),
                ),
                (
                    "linear_motor_age".to_string(),
                    fx(rig.car.linear_motor_age()),
                ),
                (
                    "plain_linear_motor_set".to_string(),
                    if plain.car.linear_motor_set() {
                        "1"
                    } else {
                        "0"
                    }
                    .to_string(),
                ),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    fn type_change() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.car.defer_state_changes = true;
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.car.process_type_change(TYPE_SLED);
        rig.body.log_on = true;
        rig.car.begin_update(UPDATE, &mut rig.body);
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "linear_motor_set".to_string(),
                    if rig.car.linear_motor_set() { "1" } else { "0" }.to_string(),
                ),
                (
                    "type".to_string(),
                    kind_code(rig.car.vehicle_type()).to_string(),
                ),
            ],
        )
    }

    fn wind_result(rig: &Rig) -> CaseResult {
        logging_result(
            &rig.body,
            vec![
                (
                    "wind_reads".to_string(),
                    rig.body.wind_reads.get().to_string(),
                ),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    fn wind_sampled(n: i32) -> CaseResult {
        let mut rig = wind_rig();
        rig.body.log_on = true;
        for _ in 0..16 {
            rig.step_update(f64::from(UPDATE), n);
        }
        rig.body.log_on = false;
        wind_result(&rig)
    }

    fn steady_wind(n: i32) -> CaseResult {
        let mut rig = wind_rig();
        rig.body.log_on = true;
        for _ in 0..45 {
            rig.step_update(f64::from(UPDATE), n);
        }
        rig.body.log_on = false;
        wind_result(&rig)
    }

    fn torque_as_av(n: i32) -> CaseResult {
        let mut body = CountingBody::new();
        let now = Arc::new(Mutex::new(0.0f64));
        let mut car = VehicleController::new(VehicleSettings::default(), 1.0, rig_clock(&now));
        car.process_type_change(TYPE_CAR);
        let sub = UPDATE / n as f32;
        body.log_on = true;
        car.begin_update(UPDATE, &mut body);
        car.step_once(sub, &mut body);
        body.log_on = false;
        body.set_angular_velocity(om::ZERO);
        body.log_on = true;
        car.add_torque_impulse([0.0, 0.0, 5.0]);
        car.torque_fini(&mut body);
        body.log_on = false;
        counting_result(
            &body,
            vec![
                ("angular_velocity_z".to_string(), fx(body.angular[2])),
                (
                    "torque_calls".to_string(),
                    body.torque_calls.get().to_string(),
                ),
                (
                    "force_calls".to_string(),
                    body.force_calls.get().to_string(),
                ),
            ],
        )
    }

    fn attractor_damping(n: i32) -> CaseResult {
        let mut rig = after_one_update_rig();
        rig.body.log_on = true;
        rig.step_update(f64::from(UPDATE), n);
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![(
                "final_angular_length".to_string(),
                fx(om::len(rig.body.angular)),
            )],
        )
    }

    fn whole_step_fallback() -> CaseResult {
        let mut rig = wind_rig();
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [6.0, 0.0, 0.0], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..16 {
            rig.step(f64::from(UPDATE));
        }
        rig.body.log_on = false;
        wind_result(&rig)
    }

    /// The shows the saved-flag cases carry: the engine flag word the pinned cores
    /// leave, then the wind the restored word lets act.
    fn restored_flags_result(rig: &Rig) -> CaseResult {
        let mut shows = vec![("flags".to_string(), format!("{:08X}", rig.car.flags()))];
        shows.push((
            "wind_reads".to_string(),
            rig.body.wind_reads.get().to_string(),
        ));
        shows.push(("final_linear_x".to_string(), fx(rig.body.linear[0])));
        logging_result(&rig.body, shows)
    }

    fn restore_flags_replace() -> CaseResult {
        let mut rig = wind_rig_unflagged();
        rig.car.restore_flags(SCRIPT_REACT_TO_WIND);
        rig.body.log_on = true;
        for _ in 0..16 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        restored_flags_result(&rig)
    }

    fn restore_flags_over_preset() -> CaseResult {
        let mut rig = wind_rig_unflagged();
        // The record's word differs from the record's own preset (LIMIT_MOTOR_DOWN |
        // LIMIT_ROLL_ONLY) on LIMIT_ROLL_ONLY and on the wind flag: those two take
        // the record's values, every other flag keeps what the controller holds.
        rig.car.restore_flags_over_preset(
            SCRIPT_REACT_TO_WIND,
            FLAG_LIMIT_MOTOR_DOWN | FLAG_LIMIT_ROLL_ONLY,
        );
        rig.body.log_on = true;
        for _ in 0..16 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        restored_flags_result(&rig)
    }

    /// A boolean as the shows spell it.
    fn bit1(value: bool) -> String {
        if value {
            "1".to_string()
        } else {
            "0".to_string()
        }
    }

    /// A motor's running state as a show: present, then the age, direction and
    /// target as bits; absent as a single 0.
    fn running(state: Option<MotorRunningState>) -> String {
        match state {
            Some(m) => format!("1 {} {} {}", fx(m.age), fx3(m.direction), fx3(m.target)),
            None => "0".to_string(),
        }
    }

    /// The Second Life hover spring: a car above its hover height falls toward it
    /// under the spring and gravity, HOVER_UP_ONLY cleared so the spring may also
    /// push down.
    fn hover_spring_sl() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, true);
        rig.car.process_vehicle_flags(FLAG_HOVER_UP_ONLY, true);
        rig.car
            .process_float_param(P_HOVER_TIMESCALE, 2.0, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_HEIGHT, 100.0, &mut rig.body);
        rig.body.position = [128.0, 128.0, 101.0];
        rig.body.log_on = true;
        for _ in 0..16 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("final_z".to_string(), fx(rig.body.position[2])),
                ("final_linear_z".to_string(), fx(rig.body.linear[2])),
            ],
        )
    }

    /// HOVER_UP_ONLY rising through the height inside a step: the spring lets go
    /// where the vehicle passes its height, and the carried share is handed back
    /// when it stops acting above the height.
    fn hover_up_only_crossing() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, true);
        rig.car.process_vehicle_flags(FLAG_HOVER_UP_ONLY, false);
        rig.car
            .process_float_param(P_HOVER_TIMESCALE, 2.0, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_HEIGHT, 100.0, &mut rig.body);
        rig.body.position = [128.0, 128.0, 99.5];
        rig.body.linear = [0.0, 0.0, 30.0];
        rig.body.log_on = true;
        for _ in 0..4 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("final_z".to_string(), fx(rig.body.position[2])),
                ("final_linear_z".to_string(), fx(rig.body.linear[2])),
            ],
        )
    }

    /// HOVER_UP_ONLY falling through the height inside a step: the vehicle falls
    /// freely to the height, the spring acts from there, and the gravity above the
    /// height goes with it.
    fn hover_from_above() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, true);
        rig.car.process_vehicle_flags(FLAG_HOVER_UP_ONLY, false);
        rig.car
            .process_float_param(P_HOVER_TIMESCALE, 2.0, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_HEIGHT, 100.0, &mut rig.body);
        rig.body.position = [128.0, 128.0, 100.05];
        rig.body.linear = [0.0, 0.0, -3.0];
        rig.body.log_on = true;
        for _ in 0..4 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("final_z".to_string(), fx(rig.body.position[2])),
                ("final_linear_z".to_string(), fx(rig.body.linear[2])),
            ],
        )
    }

    /// InWorldz's hover: Halcyon's force law over its 15 ms steps, and no gravity
    /// while the hover acts.
    fn hover_inworldz() -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            true,
        );
        rig.car
            .process_float_param(P_HOVER_TIMESCALE, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_HEIGHT, 101.0, &mut rig.body);
        rig.body.position = [128.0, 128.0, 100.0];
        rig.body.log_on = true;
        for _ in 0..16 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("final_z".to_string(), fx(rig.body.position[2])),
                ("final_linear_z".to_string(), fx(rig.body.linear[2])),
                (
                    "final_gravity_factor".to_string(),
                    fx(rig.body.gravity_factor),
                ),
            ],
        )
    }

    /// One of Q163's (P3.21a) hover-flag cases, mirroring the C# oracle's
    /// `HoverFlagCase`: the course's own unequal pair injected into the body
    /// (`Course.Ground` 25 m and `Course.Water` 20 m, `Harness.cs` 385-389), the four
    /// flags and the hover parameters set through the controller's own processors, the
    /// body placed before the log starts, and the target the port's own `hover_target`
    /// computes recorded beside the run's final state, so the replay compares the
    /// height the pin chose rather than a number this file transcribed.
    ///
    /// Every case keeps its body above the injected ground. The pin's `BeginUpdate`
    /// lifts a vehicle whose centre is more than `VehicleLimits.MaxGroundPenetration`
    /// (-0.5 m) under the terrain, at up to `GroundLiftMax` 10 m/s
    /// (`VehicleController.cs` 1062-1088), and that lift answers for the hover instead
    /// of it when the body is under the ground: a first draft of the global-height
    /// cases started at 9 m under a 25 m ground and the run recorded was the lift.
    #[allow(clippy::too_many_arguments)]
    fn hover_flag_case(
        settings: VehicleSettings,
        remove_flags: &[i32],
        add_flags: &[i32],
        buoyancy: f32,
        timescale: f32,
        efficiency: f32,
        height: f32,
        start_z: f32,
        updates: usize,
    ) -> CaseResult {
        let mut rig = Rig::new(settings, TYPE_CAR, true);
        rig.body.terrain_level = 25.0;
        rig.body.water_level = 20.0;
        for flag in remove_flags {
            rig.car.process_vehicle_flags(*flag, true);
        }
        for flag in add_flags {
            rig.car.process_vehicle_flags(*flag, false);
        }
        rig.car
            .process_float_param(P_BUOYANCY, buoyancy, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_TIMESCALE, timescale, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_EFFICIENCY, efficiency, &mut rig.body);
        rig.car
            .process_float_param(P_HOVER_HEIGHT, height, &mut rig.body);
        rig.body.position = [128.0, 128.0, start_z];
        rig.body.log_on = true;
        for _ in 0..updates {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        // Read the way the C# oracle reads it, after the run and with the log off, so
        // the read adds nothing to the access log.
        let (on, target, up_only) = match rig.car.hover_target(&rig.body) {
            Some((target, up_only)) => (true, target, up_only),
            None => (false, 0.0, false),
        };
        logging_result(
            &rig.body,
            vec![
                ("final_z".to_string(), fx(rig.body.position[2])),
                ("final_linear_z".to_string(), fx(rig.body.linear[2])),
                (
                    "final_gravity_factor".to_string(),
                    fx(rig.body.gravity_factor),
                ),
                ("terrain".to_string(), fx(rig.body.terrain_level)),
                ("water".to_string(), fx(rig.body.water_level)),
                ("flags".to_string(), format!("{:08X}", rig.car.flags())),
                ("hover_on".to_string(), bit(on)),
                ("hover_target".to_string(), fx(target)),
                ("hover_up_only".to_string(), bit(up_only)),
            ],
        )
    }

    fn bit(value: bool) -> String {
        if value {
            "1".to_string()
        } else {
            "0".to_string()
        }
    }

    /// Q163's (P3.21a) claim on its own terms, driven on the port's own controller
    /// rather than read off a fixture: over the course's unequal water and land each
    /// hover flag sets its own height and consults the water when its rule says so,
    /// and the critically damped spring settles inside the row's 0.02 m. The replay
    /// above proves the port and the pin agree bit for bit on the same runs; this
    /// names what they agree on, so a port that put two flags on one height, or read
    /// the water where the row says the ground is read, turns red here and not only in
    /// a hash. The two HOVER_UP_ONLY cases and InWorldz's two are the replay's: this
    /// test is the row's sentence about the base height.
    #[test]
    fn the_hover_flags_set_their_own_heights() {
        /// One hover run, with the two heights the case injects. Returns the target
        /// the port's own `hover_target` computes, the height it ended on, and
        /// whether the controller read the water.
        ///
        /// The terrain is read in every run whatever the flag: the pin's `BeginUpdate`
        /// ground-penetration lift samples it before the hover does
        /// (`VehicleController.cs` 1069), so a read count would say more about the
        /// lift than about the flag. The water is read by `HoverTarget` alone, and so
        /// is the one read that tells the flags apart.
        fn run(
            terrain: f32,
            water: f32,
            add: &[i32],
            height: f32,
            start_z: f32,
            updates: usize,
        ) -> (f32, f32, bool) {
            let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, true);
            rig.body.terrain_level = terrain;
            rig.body.water_level = water;
            rig.car.process_vehicle_flags(FLAG_HOVER_UP_ONLY, true);
            for flag in add {
                rig.car.process_vehicle_flags(*flag, false);
            }
            rig.car.process_float_param(P_BUOYANCY, 1.0, &mut rig.body);
            rig.car
                .process_float_param(P_HOVER_TIMESCALE, 1.0, &mut rig.body);
            rig.car
                .process_float_param(P_HOVER_EFFICIENCY, 1.0, &mut rig.body);
            rig.car
                .process_float_param(P_HOVER_HEIGHT, height, &mut rig.body);
            rig.body.position = [128.0, 128.0, start_z];
            rig.body.log_on = true;
            for _ in 0..updates {
                rig.step_update(f64::from(UPDATE), 1);
            }
            rig.body.log_on = false;
            let target = rig
                .car
                .hover_target(&rig.body)
                .map_or(f32::NAN, |(target, _)| target);
            let water_read = rig
                .body
                .log
                .borrow()
                .iter()
                .any(|line| line.split_whitespace().nth(1) == Some("GetWaterLevel"));
            (target, rig.body.position[2], water_read)
        }

        // The harness course's own pair, `Course.Ground` 25 m over `Course.Water`
        // 20 m (`Harness.cs` 385-389): the ground the higher, so the water-only flag
        // is the one that lands lower. The rows are the pin's own
        // `VehicleHoverTests.The_hover_flags_choose_the_height_it_hovers_over`, with
        // the hover height 8 m as three of its four rows use and 40 m as its global
        // row does.
        const GROUND: f32 = 25.0;
        const WATER: f32 = 20.0;
        let course = [
            (
                "water only",
                vec![FLAG_HOVER_WATER_ONLY],
                8.0,
                29.0,
                28.0,
                true,
            ),
            (
                "terrain only",
                vec![FLAG_HOVER_TERRAIN_ONLY],
                8.0,
                32.0,
                33.0,
                false,
            ),
            (
                "global height",
                vec![FLAG_HOVER_GLOBAL_HEIGHT],
                40.0,
                41.0,
                40.0,
                false,
            ),
            ("no flag", Vec::new(), 8.0, 32.0, 33.0, true),
            (
                "both flags",
                vec![FLAG_HOVER_WATER_ONLY, FLAG_HOVER_TERRAIN_ONLY],
                8.0,
                32.0,
                33.0,
                true,
            ),
        ];
        let mut targets: Vec<(&str, f32)> = Vec::new();
        for (what, add, height, start_z, want, want_water) in course {
            let (target, ended, water_read) = run(GROUND, WATER, &add, height, start_z, 300);
            assert_eq!(target, want, "{what}: the target the flag sets");
            assert_eq!(water_read, want_water, "{what}: the water read");
            // The row's bound: the hover height in the critically damped case is
            // within 0.02 m of the target.
            assert!(
                (ended - want).abs() <= 0.02,
                "{what}: settled at {ended} against the target {want}"
            );
            targets.push((what, target));
        }
        let target_of = |name: &str| targets.iter().find(|(n, _)| *n == name).unwrap().1;

        // The row's point: one boat over water does not distinguish them, so the
        // flags must not land on one height.
        assert_ne!(target_of("water only"), target_of("terrain only"));
        assert_ne!(target_of("global height"), target_of("water only"));
        assert_ne!(target_of("global height"), target_of("terrain only"));
        // Neither flag, or both: the higher of the two, and the run the pair agrees
        // with (VehicleHoverTests.cs 143-158 compares the two).
        assert_eq!(target_of("no flag"), target_of("both flags"));
        assert_eq!(
            target_of("terrain only"),
            GROUND + 8.0,
            "the higher of the two"
        );

        // The same five flags with the course's pair the other way round, ground 20 m
        // under water 25 m. On the course's own ordering the terrain-only and the
        // no-flag rows land on the same height, because the higher of the two is the
        // ground; swapped, the terrain-only flag is the lower one and the two branches
        // are told apart by the height itself and not only by a read count.
        for (what, add, want) in [
            ("terrain only", vec![FLAG_HOVER_TERRAIN_ONLY], 28.0),
            ("water only", vec![FLAG_HOVER_WATER_ONLY], 33.0),
            ("no flag", Vec::new(), 33.0),
            (
                "both flags",
                vec![FLAG_HOVER_WATER_ONLY, FLAG_HOVER_TERRAIN_ONLY],
                33.0,
            ),
        ] {
            let (target, ended, _water_read) = run(WATER, GROUND, &add, 8.0, want + 1.0, 300);
            assert_eq!(target, want, "swapped course, {what}: the target");
            assert!(
                (ended - want).abs() <= 0.02,
                "swapped course, {what}: settled at {ended} against {want}"
            );
        }
    }

    /// Q163's eleven hover cases, in the order the fixture carries them: the four
    /// flags over the course's unequal water and land, the pair that means "over both",
    /// no flag at all, the global height set with the other two, HOVER_UP_ONLY above
    /// its height over the water and below it at the global height, the row's named
    /// critically damped settle over the course's ground, and InWorldz's hover over
    /// the water with and without the buoyant up-only flag.
    fn hover_flag_results() -> Vec<CaseResult> {
        let sl = VehicleSettings::default();
        let iw = VehicleSettings {
            behaviour: VehicleBehaviour::InWorldz,
            ..Default::default()
        };
        vec![
            hover_flag_case(
                sl.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[FLAG_HOVER_WATER_ONLY],
                1.0,
                1.0,
                1.0,
                8.0,
                29.0,
                300,
            ),
            hover_flag_case(
                sl.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[FLAG_HOVER_TERRAIN_ONLY],
                1.0,
                1.0,
                1.0,
                8.0,
                32.0,
                300,
            ),
            hover_flag_case(
                sl.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[FLAG_HOVER_GLOBAL_HEIGHT],
                1.0,
                1.0,
                1.0,
                40.0,
                41.0,
                300,
            ),
            hover_flag_case(
                sl.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[FLAG_HOVER_WATER_ONLY, FLAG_HOVER_TERRAIN_ONLY],
                1.0,
                1.0,
                1.0,
                8.0,
                32.0,
                300,
            ),
            hover_flag_case(
                sl.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[],
                1.0,
                1.0,
                1.0,
                8.0,
                32.0,
                300,
            ),
            hover_flag_case(
                sl.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[
                    FLAG_HOVER_GLOBAL_HEIGHT,
                    FLAG_HOVER_WATER_ONLY,
                    FLAG_HOVER_TERRAIN_ONLY,
                ],
                1.0,
                1.0,
                1.0,
                40.0,
                41.0,
                300,
            ),
            hover_flag_case(
                sl.clone(),
                &[],
                &[FLAG_HOVER_WATER_ONLY, FLAG_HOVER_UP_ONLY],
                1.0,
                2.0,
                1.0,
                8.0,
                29.0,
                6,
            ),
            hover_flag_case(
                sl.clone(),
                &[],
                &[FLAG_HOVER_GLOBAL_HEIGHT, FLAG_HOVER_UP_ONLY],
                1.0,
                2.0,
                1.0,
                40.0,
                39.0,
                60,
            ),
            hover_flag_case(
                sl.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[],
                1.0,
                2.0,
                1.0,
                5.0,
                25.52,
                1350,
            ),
            hover_flag_case(
                iw.clone(),
                &[FLAG_HOVER_UP_ONLY],
                &[FLAG_HOVER_WATER_ONLY],
                0.0,
                0.5,
                0.5,
                8.0,
                27.0,
                300,
            ),
            hover_flag_case(
                iw.clone(),
                &[],
                &[FLAG_HOVER_WATER_ONLY, FLAG_HOVER_UP_ONLY],
                1.0,
                0.5,
                0.5,
                8.0,
                29.0,
                300,
            ),
        ]
    }

    /// The Second Life vertical attractor (the documented damped spring on roll and
    /// pitch, LIMIT_ROLL_ONLY cleared) with banking on: the roll gives the vehicle a
    /// yaw rate, and the roll rate the attractor owns turns with the vehicle from
    /// the second step.
    fn attractor_banking_sl() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.car.process_vehicle_flags(FLAG_LIMIT_ROLL_ONLY, true);
        rig.car
            .process_float_param(P_ATTRACTION_TIMESCALE, 2.0, &mut rig.body);
        rig.car
            .process_float_param(P_ATTRACTION_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_MIX, 0.0, &mut rig.body);
        rig.tilt(15.0, 10.0);
        rig.body.log_on = true;
        for _ in 0..3 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "final_angular_length".to_string(),
                    fx(om::len(rig.body.angular)),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
            ],
        )
    }

    /// Second Life's mouselook: with the steer and bank flags and the driver's
    /// camera, the angular motor aims at the camera, each axis held to the
    /// script's direction.
    fn mouselook_sl() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.car
            .process_vehicle_flags(FLAG_MOUSELOOK_STEER | FLAG_MOUSELOOK_BANK, false);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.6, 0.4, 0.2], &mut rig.body);
        rig.car.driver_camera = Some(Box::new(|| {
            Some(DriverView {
                at: [1.0, 1.0, -0.3],
                in_mouselook: true,
            })
        }));
        rig.body.log_on = true;
        for _ in 0..8 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "final_angular_length".to_string(),
                    fx(om::len(rig.body.angular)),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
            ],
        )
    }

    /// InWorldz's camera steering: the point flags set the angular motor from the
    /// driver's camera shares in every Update; banking is the later set and stands.
    fn mouselook_inworldz() -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            false,
        );
        rig.car
            .process_vehicle_flags(FLAG_MOUSEPOINT_STEER | FLAG_MOUSEPOINT_BANK, false);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.5, 0.5, 0.5], &mut rig.body);
        rig.car.driver_camera = Some(Box::new(|| {
            Some(DriverView {
                at: [1.0, 0.4, -0.2],
                in_mouselook: false,
            })
        }));
        rig.body.log_on = true;
        for _ in 0..8 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "final_angular_length".to_string(),
                    fx(om::len(rig.body.angular)),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
            ],
        )
    }

    /// The rest rule: a car resting on the ground is idle and held at rest; one in
    /// the air is not held; one with its motor pulling is not idle. Hold zeroes the
    /// velocities and keeps the gravity share on the body; Rest only runs the
    /// motors' decay clocks on.
    fn rest_hold() -> CaseResult {
        let mut ground = Rig::new(VehicleSettings::default(), TYPE_CAR, true);
        ground.body.contact_mu = 0.8;
        let ground_idle = ground.car.is_idle(&mut ground.body);
        let ground_holds = ground.car.holds_at_rest(&mut ground.body);

        let mut air = Rig::new(VehicleSettings::default(), TYPE_CAR, true);
        let air_holds = air.car.holds_at_rest(&mut air.body);

        let mut motor = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        motor
            .car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut motor.body);
        motor.step_update(f64::from(UPDATE), 1);
        let motor_idle = motor.car.is_idle(&mut motor.body);
        motor.body.log_on = true;
        motor.car.hold(UPDATE, &mut motor.body);
        let (after_hold, _) = motor.car.get_running_motors();
        motor.car.rest(UPDATE, &mut motor.body);
        let (after_rest, _) = motor.car.get_running_motors();
        motor.body.log_on = false;
        logging_result(
            &motor.body,
            vec![
                ("ground_is_idle".to_string(), bit1(ground_idle)),
                ("ground_holds_at_rest".to_string(), bit1(ground_holds)),
                ("air_holds_at_rest".to_string(), bit1(air_holds)),
                ("motor_is_idle".to_string(), bit1(motor_idle)),
                ("linear_age_after_hold".to_string(), running(after_hold)),
                ("linear_age_after_rest".to_string(), running(after_rest)),
            ],
        )
    }

    /// The linear motor's offset: the motor's push at the offset also turns the
    /// vehicle.
    fn motor_offset_turn() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.car
            .process_vector_param(P_LINEAR_MOTOR_OFFSET, [0.0, 0.5, 0.0], &mut rig.body);
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..4 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
            ],
        )
    }

    /// The motors across a region border: the running state, a motor set under
    /// defer counted as set at its start, the directions held as settings, and a
    /// arrived vehicle taking its motors up where they were.
    fn motors_across_border() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 0.5], &mut rig.body);
        for _ in 0..3 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        let (linear, angular) = rig.car.get_running_motors();

        let mut pending = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        pending.car.defer_state_changes = true;
        pending
            .car
            .process_vector_param(P_LINEAR_MOTOR, [4.0, 0.0, 0.0], &mut pending.body);
        let (pending_linear, _) = pending.car.get_running_motors();

        let mut arrived = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        arrived
            .car
            .restore_motor_directions([8.0, 0.0, 0.0], [0.0, 0.0, 0.5]);
        arrived
            .car
            .restore_running_motors(linear, angular, &mut arrived.body);
        arrived.body.log_on = true;
        for _ in 0..3 {
            arrived.step_update(f64::from(UPDATE), 1);
        }
        arrived.body.log_on = false;
        let (arrived_linear, _) = arrived.car.get_running_motors();
        logging_result(
            &arrived.body,
            vec![
                ("running_linear".to_string(), running(linear)),
                ("running_angular".to_string(), running(angular)),
                ("pending_linear".to_string(), running(pending_linear)),
                ("arrived_linear".to_string(), running(arrived_linear)),
                (
                    "arrived_final_linear_x".to_string(),
                    fx(arrived.body.linear[0]),
                ),
                (
                    "arrived_final_angular_z".to_string(),
                    fx(arrived.body.angular[2]),
                ),
            ],
        )
    }

    /// InWorldz's boat ground drag: a boat with HOVER_WATER_ONLY whose leading hull
    /// edge is at or under the terrain loses its linear motor.
    fn boat_ground_drag() -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_BOAT,
            false,
        );
        rig.body.bounds_half_size = [1.0, 2.0, 0.5];
        rig.body.position = [128.0, 128.0, 0.2];
        rig.body.linear = [2.0, 0.0, 0.0];
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..2 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        let (linear_after, _) = rig.car.get_running_motors();
        logging_result(
            &rig.body,
            vec![
                ("linear_after".to_string(), running(linear_after)),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    /// The sled's slope assist: a sled pitched nose down accelerates along its nose
    /// through the linear motor and friction equation.
    fn sled_slope() -> CaseResult {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_SLED, true);
        rig.tilt(0.0, 15.0);
        rig.body.log_on = true;
        for _ in 0..16 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
                ("final_z".to_string(), fx(rig.body.position[2])),
            ],
        )
    }

    /// InWorldz's motor-height rule with the ray hitting: a moving car with a box
    /// and a floor 2.5 m below the left ray's start measures its height as the ray
    /// distance less the vehicle's own metre (1.5 m), over the 1 m limit. The
    /// rule's clock runs eight steps' time on every step, so the 0.5 s delay runs
    /// out on the third step above the limit and the linear motor is switched off:
    /// the car can no longer be driven.
    fn motor_height_ray_hit() -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            false,
        );
        rig.car
            .process_float_param(P_DISABLE_ABOVE, 1.0, &mut rig.body);
        rig.car
            .process_float_param(P_DISABLE_AFTER, 0.5, &mut rig.body);
        rig.body.bounds_half_size = [1.0, 2.0, 0.5];
        rig.body.ray_floor_z = 0.0;
        rig.body.position = [128.0, 128.0, 2.0];
        rig.body.linear = [2.0, 0.0, 0.0];
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..10 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "rays_cast".to_string(),
                    rig.body.rays_cast.get().to_string(),
                ),
                ("height_above".to_string(), fx(rig.car.height_above)),
                ("motors_off".to_string(), bit1(rig.car.motors_off_by_height)),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    /// The same rule with both rays missing: the floor is 12.5 m below the ray
    /// start, past three times the limit, so the height stands at the
    /// limit-plus-one fallback, over the limit all the same, and the motors go
    /// off on the same clock.
    fn motor_height_ray_miss() -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            false,
        );
        rig.car
            .process_float_param(P_DISABLE_ABOVE, 1.0, &mut rig.body);
        rig.car
            .process_float_param(P_DISABLE_AFTER, 0.5, &mut rig.body);
        rig.body.bounds_half_size = [1.0, 2.0, 0.5];
        rig.body.ray_floor_z = -10.0;
        rig.body.position = [128.0, 128.0, 2.0];
        rig.body.linear = [2.0, 0.0, 0.0];
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..10 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "rays_cast".to_string(),
                    rig.body.rays_cast.get().to_string(),
                ),
                ("height_above".to_string(), fx(rig.car.height_above)),
                ("motors_off".to_string(), bit1(rig.car.motors_off_by_height)),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    /// Halcyon's spike cut: an InWorldz vehicle whose engine-side velocity changed
    /// past both limits between two collision steps (60 m/s upward over the 50,
    /// 120 rad/s of pitch over the 100) has the change cut from its velocities in
    /// the next step, and the two counters say so.
    fn physx_spike_cut() -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            false,
        );
        rig.body.log_on = true;
        rig.step_update(f64::from(UPDATE), 1);
        // The engine's contacts move the velocity between the steps, through the
        // body's interface as the engine's own write would.
        rig.body.set_linear_velocity([0.0, 0.0, 60.0]);
        rig.body.set_angular_velocity([0.0, 120.0, 0.0]);
        rig.step_update(f64::from(UPDATE), 1);
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "spike_angular_cuts".to_string(),
                    rig.car.spike_angular_cuts.to_string(),
                ),
                (
                    "spike_linear_cuts".to_string(),
                    rig.car.spike_linear_cuts.to_string(),
                ),
                ("final_linear_z".to_string(), fx(rig.body.linear[2])),
                ("final_angular_y".to_string(), fx(rig.body.angular[1])),
            ],
        )
    }

    /// The pin's own running car (VehicleStateQueueTests.cs 23-31): a documented
    /// car with both motor directions set and two collision steps run, so the
    /// motors are set and running when the case starts.
    fn running_car(defer: bool) -> Rig {
        let mut rig = Rig::new(VehicleSettings::default(), TYPE_CAR, false);
        rig.car.defer_state_changes = defer;
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut rig.body);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 1.0], &mut rig.body);
        rig.step_update(f64::from(UPDATE), 2);
        rig
    }

    /// The controller's live dynamics words, as the C# `Dyn()` snapshot reads
    /// them (`_props.Dynamics`).
    #[derive(Clone, Copy)]
    struct Words {
        linear_decay: f32,
        angular_decay: f32,
        linear_direction: Vec3,
        angular_direction: Vec3,
        linear_target: Vec3,
        angular_target: Vec3,
        banking_direction: f32,
        banking_target: f32,
        linear_delta: Vec3,
        angular_delta: Vec3,
    }

    impl Words {
        fn of(car: &VehicleController) -> Self {
            let d = &car.dynamics;
            Self {
                linear_decay: d.linear_decay_index,
                angular_decay: d.angular_decay_index,
                linear_direction: d.linear_direction,
                angular_direction: d.angular_direction,
                linear_target: d.linear_target_velocity,
                angular_target: d.angular_target_velocity,
                banking_direction: d.banking_direction,
                banking_target: d.banking_target_velocity,
                linear_delta: d.target_linear_delta,
                angular_delta: d.target_angular_delta,
            }
        }
    }

    /// The banking words as one show line: the direction and the rate, in bits.
    fn banking_line(w: &Words) -> String {
        format!("{} {}", fx(w.banking_direction), fx(w.banking_target))
    }

    /// The failed crossing's motor stop on the host that steps inside its
    /// collision steps (VehicleStateQueueTests.cs 61-81): reported off at once,
    /// landed at the next Update, never inside one, with the directions and the
    /// deltas kept (StopMotorsNow, VehicleController.cs 875-901).
    fn stop_motors_during_update(n: i32) -> CaseResult {
        let mut rig = running_car(true);
        for _ in 0..36 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.car.begin_update(UPDATE, &mut rig.body);
        let age = rig.car.linear_motor_age();
        rig.body.log_on = true;
        rig.car.stop_motors();
        let sub = UPDATE / n as f32;
        for _ in 0..n {
            rig.car.step_once(sub, &mut rig.body);
            rig.body.advance(f64::from(sub));
            rig.body.record_state();
        }
        let speed_before_landing = rig.body.linear[0];
        let mid_set = rig.car.linear_motor_set();
        let (mid_linear, mid_angular) = rig.car.get_running_motors();
        let mid = Words::of(&rig.car);
        rig.car.begin_update(UPDATE, &mut rig.body);
        let half = UPDATE / 2.0;
        for _ in 0..2 {
            rig.car.step_once(half, &mut rig.body);
            rig.body.advance(f64::from(half));
            rig.body.record_state();
        }
        rig.body.log_on = false;
        let landed = Words::of(&rig.car);
        let (off_linear, off_angular) = rig.car.get_running_motors();
        logging_result(
            &rig.body,
            vec![
                ("age_before_stop".to_string(), fx(age)),
                ("speed_before_landing".to_string(), fx(speed_before_landing)),
                ("speed_after_off_steps".to_string(), fx(rig.body.linear[0])),
                (
                    "mid_linear_motor_set".to_string(),
                    if mid_set { "1" } else { "0" }.to_string(),
                ),
                ("mid_running_linear".to_string(), running(mid_linear)),
                ("mid_running_angular".to_string(), running(mid_angular)),
                ("mid_linear_decay".to_string(), fx(mid.linear_decay)),
                ("mid_angular_decay".to_string(), fx(mid.angular_decay)),
                (
                    "mid_linear_direction".to_string(),
                    fx3(mid.linear_direction),
                ),
                ("mid_linear_delta".to_string(), fx3(mid.linear_delta)),
                (
                    "landed_linear_motor_set".to_string(),
                    if rig.car.linear_motor_set() { "1" } else { "0" }.to_string(),
                ),
                (
                    "landed_angular_motor_set".to_string(),
                    if rig.car.angular_motor_set() {
                        "1"
                    } else {
                        "0"
                    }
                    .to_string(),
                ),
                ("landed_running_linear".to_string(), running(off_linear)),
                ("landed_running_angular".to_string(), running(off_angular)),
                ("landed_linear_decay".to_string(), fx(landed.linear_decay)),
                ("landed_angular_decay".to_string(), fx(landed.angular_decay)),
                (
                    "landed_linear_target".to_string(),
                    fx3(landed.linear_target),
                ),
                (
                    "landed_angular_target".to_string(),
                    fx3(landed.angular_target),
                ),
                ("landed_banking".to_string(), banking_line(&landed)),
                (
                    "landed_linear_direction".to_string(),
                    fx3(landed.linear_direction),
                ),
                (
                    "landed_angular_direction".to_string(),
                    fx3(landed.angular_direction),
                ),
                ("landed_linear_delta".to_string(), fx3(landed.linear_delta)),
                (
                    "landed_angular_delta".to_string(),
                    fx3(landed.angular_delta),
                ),
            ],
        )
    }

    /// The same stop on a host that does not defer acts at once
    /// (VehicleStateQueueTests.cs 83-93).
    fn stop_motors_acts_at_once() -> CaseResult {
        let mut rig = running_car(false);
        for _ in 0..36 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = true;
        rig.car.stop_motors();
        let stopped = Words::of(&rig.car);
        let set_after_call = rig.car.linear_motor_set();
        rig.car.begin_update(UPDATE, &mut rig.body);
        let half = UPDATE / 2.0;
        for _ in 0..2 {
            rig.car.step_once(half, &mut rig.body);
            rig.body.advance(f64::from(half));
            rig.body.record_state();
        }
        rig.body.log_on = false;
        let after = Words::of(&rig.car);
        logging_result(
            &rig.body,
            vec![
                (
                    "set_after_call".to_string(),
                    if set_after_call { "1" } else { "0" }.to_string(),
                ),
                ("stopped_linear_decay".to_string(), fx(stopped.linear_decay)),
                (
                    "stopped_angular_decay".to_string(),
                    fx(stopped.angular_decay),
                ),
                (
                    "stopped_linear_target".to_string(),
                    fx3(stopped.linear_target),
                ),
                (
                    "stopped_angular_target".to_string(),
                    fx3(stopped.angular_target),
                ),
                ("stopped_banking".to_string(), banking_line(&stopped)),
                (
                    "stopped_linear_direction".to_string(),
                    fx3(stopped.linear_direction),
                ),
                (
                    "stopped_linear_delta".to_string(),
                    fx3(stopped.linear_delta),
                ),
                ("after_linear_decay".to_string(), fx(after.linear_decay)),
                ("after_angular_decay".to_string(), fx(after.angular_decay)),
                (
                    "after_linear_direction".to_string(),
                    fx3(after.linear_direction),
                ),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    /// A motor set made after a queued stop runs at the next Update
    /// (VehicleStateQueueTests.cs 95-105).
    fn stop_then_motor_set_runs() -> CaseResult {
        let mut rig = running_car(true);
        rig.body.log_on = true;
        rig.car.stop_motors();
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [3.0, 0.0, 0.0], &mut rig.body);
        rig.car.begin_update(UPDATE, &mut rig.body);
        let linear_set = rig.car.linear_motor_set();
        let angular_set = rig.car.angular_motor_set();
        let landed = Words::of(&rig.car);
        let half = UPDATE / 2.0;
        for _ in 0..2 {
            rig.car.step_once(half, &mut rig.body);
            rig.body.advance(f64::from(half));
            rig.body.record_state();
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "linear_motor_set".to_string(),
                    if linear_set { "1" } else { "0" }.to_string(),
                ),
                (
                    "angular_motor_set".to_string(),
                    if angular_set { "1" } else { "0" }.to_string(),
                ),
                ("landed_linear_decay".to_string(), fx(landed.linear_decay)),
                ("landed_angular_decay".to_string(), fx(landed.angular_decay)),
                (
                    "landed_linear_direction".to_string(),
                    fx3(landed.linear_direction),
                ),
                ("landed_linear_delta".to_string(), fx3(landed.linear_delta)),
                (
                    "landed_angular_direction".to_string(),
                    fx3(landed.angular_direction),
                ),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    /// A motor set made before a queued stop is dropped when the stop is made
    /// (VehicleStateQueueTests.cs 107-111): the direction and the delta the
    /// dropped set never reached stay the running motor's.
    fn motor_set_then_stop_dropped() -> CaseResult {
        let mut rig = running_car(true);
        rig.body.log_on = true;
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [3.0, 0.0, 0.0], &mut rig.body);
        rig.car.stop_motors();
        rig.car.begin_update(UPDATE, &mut rig.body);
        let linear_set = rig.car.linear_motor_set();
        let angular_set = rig.car.angular_motor_set();
        let landed = Words::of(&rig.car);
        let half = UPDATE / 2.0;
        for _ in 0..2 {
            rig.car.step_once(half, &mut rig.body);
            rig.body.advance(f64::from(half));
            rig.body.record_state();
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "linear_motor_set".to_string(),
                    if linear_set { "1" } else { "0" }.to_string(),
                ),
                (
                    "angular_motor_set".to_string(),
                    if angular_set { "1" } else { "0" }.to_string(),
                ),
                ("landed_linear_decay".to_string(), fx(landed.linear_decay)),
                ("landed_angular_decay".to_string(), fx(landed.angular_decay)),
                (
                    "landed_linear_direction".to_string(),
                    fx3(landed.linear_direction),
                ),
                ("landed_linear_delta".to_string(), fx3(landed.linear_delta)),
                (
                    "landed_angular_direction".to_string(),
                    fx3(landed.angular_direction),
                ),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    /// The banking pair the stop zeroes, on the mode the row proves: an InWorldz
    /// car banked by its roll, under the motor-height rule's 0.5 m/s so the rule
    /// is off and the motors are the stop's to stop. The capture refuses a rig
    /// that did not bank; the replay asserts the same.
    fn stop_motors_banking_inworldz() -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_CAR,
            false,
        );
        rig.car.defer_state_changes = true;
        rig.car
            .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_MIX, 0.0, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_TIMESCALE, 2.0, &mut rig.body);
        rig.car
            .process_vector_param(P_LINEAR_MOTOR, [0.4, 0.0, 0.0], &mut rig.body);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 1.0], &mut rig.body);
        rig.tilt(15.0, 0.0);
        for _ in 0..3 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        let banked = Words::of(&rig.car);
        assert!(banked.banking_direction != 0.0, "the rig did not bank");
        rig.body.log_on = true;
        rig.car.stop_motors();
        let queued = Words::of(&rig.car);
        rig.car.begin_update(UPDATE, &mut rig.body);
        let landed = Words::of(&rig.car);
        let half = UPDATE / 2.0;
        for _ in 0..2 {
            rig.car.step_once(half, &mut rig.body);
            rig.body.advance(f64::from(half));
            rig.body.record_state();
        }
        rig.body.log_on = false;
        let ended = Words::of(&rig.car);
        logging_result(
            &rig.body,
            vec![
                ("banked_before".to_string(), banking_line(&banked)),
                ("queued_after_call".to_string(), banking_line(&queued)),
                ("landed_banking".to_string(), banking_line(&landed)),
                ("landed_linear_decay".to_string(), fx(landed.linear_decay)),
                ("landed_angular_decay".to_string(), fx(landed.angular_decay)),
                (
                    "landed_linear_target".to_string(),
                    fx3(landed.linear_target),
                ),
                (
                    "landed_angular_target".to_string(),
                    fx3(landed.angular_target),
                ),
                (
                    "landed_linear_direction".to_string(),
                    fx3(landed.linear_direction),
                ),
                (
                    "landed_angular_direction".to_string(),
                    fx3(landed.angular_direction),
                ),
                (
                    "landed_linear_motor_set".to_string(),
                    if rig.car.linear_motor_set() { "1" } else { "0" }.to_string(),
                ),
                ("end_banking".to_string(), banking_line(&ended)),
                ("final_linear_x".to_string(), fx(rig.body.linear[0])),
            ],
        )
    }

    /// The rig the Q162 angular-motor cases run on: a car with the given behaviour.
    fn motor_rig(second_life: bool) -> Rig {
        if second_life {
            Rig::new(VehicleSettings::default(), TYPE_CAR, false)
        } else {
            Rig::new(
                VehicleSettings {
                    behaviour: VehicleBehaviour::InWorldz,
                    ..Default::default()
                },
                TYPE_CAR,
                false,
            )
        }
    }

    /// The signed angular motor, under either behaviour: the negative yaw direction,
    /// the motor's show words and the rate the body takes (Q162 cases 24-25).
    fn angular_motor_signed(second_life: bool) -> CaseResult {
        let mut rig = motor_rig(second_life);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, -0.5], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..12 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "motor_param".to_string(),
                    fx3(rig.car.get_vec_param(params::V_ANG_DIR)),
                ),
                (
                    "direction_in_effect".to_string(),
                    fx3(rig.car.angular_motor_direction_in_effect()),
                ),
                ("motor_age".to_string(), fx(rig.car.angular_motor_age())),
                (
                    "target_z".to_string(),
                    fx(rig.car.dynamics.angular_target_velocity[2]),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
                (
                    "final_angular_length".to_string(),
                    fx(om::len(rig.body.angular)),
                ),
            ],
        )
    }

    /// The held direction over the cap, Second Life: (9,0,-12) has the length 15 the
    /// 4 pi cap bounds, scaled down with its direction kept (Q162 case 26).
    fn angular_motor_held_sl() -> CaseResult {
        let mut rig = motor_rig(true);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [9.0, 0.0, -12.0], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..3 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "motor_param".to_string(),
                    fx3(rig.car.get_vec_param(params::V_ANG_DIR)),
                ),
                (
                    "direction_in_effect".to_string(),
                    fx3(rig.car.angular_motor_direction_in_effect()),
                ),
                ("motor_age".to_string(), fx(rig.car.angular_motor_age())),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
                (
                    "final_angular_length".to_string(),
                    fx(om::len(rig.body.angular)),
                ),
            ],
        )
    }

    /// The held direction over the cap, InWorldz: each axis held on its own, and the
    /// angular rate limiter scaling the direction by the deflection settings at the
    /// set (Q162 case 27).
    fn angular_motor_held_inworldz() -> CaseResult {
        let mut held = motor_rig(false);
        held.car
            .process_vector_param(P_ANGULAR_MOTOR, [20.0, 0.0, -20.0], &mut held.body);
        held.body.log_on = true;
        for _ in 0..3 {
            held.step_update(f64::from(UPDATE), 1);
        }
        held.body.log_on = false;
        let mut limited = motor_rig(false);
        limited
            .car
            .process_float_param(P_ANGULAR_DEFLECTION_EFFICIENCY, 1.0, &mut limited.body);
        limited
            .car
            .process_float_param(P_ANGULAR_DEFLECTION_TIMESCALE, 0.0156, &mut limited.body);
        limited
            .car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, -0.6], &mut limited.body);
        logging_result(
            &held.body,
            vec![
                (
                    "motor_param".to_string(),
                    fx3(held.car.get_vec_param(params::V_ANG_DIR)),
                ),
                (
                    "direction_in_effect".to_string(),
                    fx3(held.car.angular_motor_direction_in_effect()),
                ),
                ("final_angular_z".to_string(), fx(held.body.angular[2])),
                (
                    "final_angular_length".to_string(),
                    fx(om::len(held.body.angular)),
                ),
                (
                    "limited_motor_param".to_string(),
                    fx3(limited.car.get_vec_param(params::V_ANG_DIR)),
                ),
                (
                    "limited_direction_in_effect".to_string(),
                    fx3(limited.car.angular_motor_direction_in_effect()),
                ),
                (
                    "limited_deflection_eff".to_string(),
                    fx(limited.car.get_float_param(params::F_ANG_DEF_EFF)),
                ),
                (
                    "limited_deflection_ts".to_string(),
                    fx(limited.car.get_float_param(params::F_ANG_DEF_TS)),
                ),
            ],
        )
    }

    /// Zero input and decay under InWorldz: spin up, zero the direction (the grip
    /// restarts, the target unscaled while the clock is under the threshold), and
    /// the ramp runs the velocity back toward zero (Q162 case 28).
    fn angular_motor_zero_inworldz() -> CaseResult {
        let mut rig = motor_rig(false);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 0.6], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..5 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        let age_after_spin = rig.car.angular_motor_age();
        let target_after_spin = rig.car.dynamics.angular_target_velocity[2];
        let z_after_spin = rig.body.angular[2];
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 0.0], &mut rig.body);
        for _ in 0..10 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("age_after_spin".to_string(), fx(age_after_spin)),
                ("target_z_after_spin".to_string(), fx(target_after_spin)),
                ("angular_z_after_spin".to_string(), fx(z_after_spin)),
                (
                    "motor_param".to_string(),
                    fx3(rig.car.get_vec_param(params::V_ANG_DIR)),
                ),
                (
                    "direction_in_effect".to_string(),
                    fx3(rig.car.angular_motor_direction_in_effect()),
                ),
                (
                    "age_after_zero".to_string(),
                    fx(rig.car.angular_motor_age()),
                ),
                (
                    "target_z_after_zero".to_string(),
                    fx(rig.car.dynamics.angular_target_velocity[2]),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
            ],
        )
    }

    /// The same zero input and decay under Second Life's behaviour (Q162 case 29).
    fn angular_motor_zero_sl() -> CaseResult {
        let mut rig = motor_rig(true);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 0.5], &mut rig.body);
        rig.body.log_on = true;
        for _ in 0..5 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        let age_after_spin = rig.car.angular_motor_age();
        let z_after_spin = rig.body.angular[2];
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 0.0], &mut rig.body);
        for _ in 0..10 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                ("age_after_spin".to_string(), fx(age_after_spin)),
                ("angular_z_after_spin".to_string(), fx(z_after_spin)),
                (
                    "motor_param".to_string(),
                    fx3(rig.car.get_vec_param(params::V_ANG_DIR)),
                ),
                (
                    "direction_in_effect".to_string(),
                    fx3(rig.car.angular_motor_direction_in_effect()),
                ),
                (
                    "age_after_zero".to_string(),
                    fx(rig.car.angular_motor_age()),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
            ],
        )
    }

    /// The angular friction's decay: with no motor set the friction alone takes the
    /// velocity's share each step; with the motor pulling, InWorldz adds the friction
    /// change on top and it does not hold the motor down (Q162 case 30).
    fn angular_friction_decay_inworldz() -> CaseResult {
        let mut coast = motor_rig(false);
        coast
            .car
            .process_vector_param(P_ANGULAR_FRICTION, [0.3, 0.3, 0.3], &mut coast.body);
        coast.body.angular = [0.0, 0.0, 0.8];
        coast.body.log_on = true;
        for _ in 0..12 {
            coast.step_update(f64::from(UPDATE), 1);
        }
        coast.body.log_on = false;
        let mut driven = motor_rig(false);
        driven
            .car
            .process_vector_param(P_ANGULAR_FRICTION, [0.3, 0.3, 0.3], &mut driven.body);
        driven
            .car
            .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 0.6], &mut driven.body);
        driven.body.log_on = true;
        for _ in 0..12 {
            driven.step_update(f64::from(UPDATE), 1);
        }
        driven.body.log_on = false;
        logging_result(
            &coast.body,
            vec![
                (
                    "friction_ts".to_string(),
                    fx3(coast.car.get_vec_param(params::V_ANG_FRIC)),
                ),
                ("coast_angular_z".to_string(), fx(coast.body.angular[2])),
                ("driven_angular_z".to_string(), fx(driven.body.angular[2])),
                (
                    "driven_target_z".to_string(),
                    fx(driven.car.dynamics.angular_target_velocity[2]),
                ),
                (
                    "driven_motor_age".to_string(),
                    fx(driven.car.angular_motor_age()),
                ),
            ],
        )
    }

    /// InWorldz's banking: the roll asks for a yaw rate (BankingDirection) and the
    /// banking turn motor ramps the body's yaw toward it on Halcyon's clock
    /// (Q162 case 31).
    fn banking_inworldz() -> CaseResult {
        let mut rig = motor_rig(false);
        rig.car
            .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_MIX, 0.0, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_TIMESCALE, 0.5, &mut rig.body);
        rig.tilt(20.0, 0.0);
        rig.body.log_on = true;
        for _ in 0..12 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "banking_efficiency".to_string(),
                    fx(rig.car.get_float_param(params::F_BANK_EFF)),
                ),
                (
                    "banking_azimuth".to_string(),
                    fx(rig.car.get_float_param(params::F_BANK_AZ)),
                ),
                (
                    "banking_direction".to_string(),
                    fx(rig.car.dynamics.banking_direction),
                ),
                (
                    "banking_target_velocity".to_string(),
                    fx(rig.car.dynamics.banking_target_velocity),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
                (
                    "final_angular_length".to_string(),
                    fx(om::len(rig.body.angular)),
                ),
            ],
        )
    }

    /// The banking command order and its cadence: LIMIT_MOTOR_UP back on (the
    /// strength fades with the time in the air, accumulated in every collision
    /// step), the roll flips between Updates, two collision steps per Update
    /// (Q162 case 32).
    fn banking_order_inworldz() -> CaseResult {
        let mut rig = motor_rig(false);
        rig.car.process_vehicle_flags(FLAG_LIMIT_MOTOR_UP, false);
        rig.car
            .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_MIX, 0.0, &mut rig.body);
        rig.car
            .process_float_param(P_BANKING_TIMESCALE, 0.5, &mut rig.body);
        rig.tilt(20.0, 0.0);
        rig.body.log_on = true;
        for _ in 0..4 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        let direction_before_flip = rig.car.dynamics.banking_direction;
        rig.tilt(-20.0, 0.0);
        for _ in 0..4 {
            rig.step_update(f64::from(UPDATE), 2);
        }
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "direction_before_flip".to_string(),
                    fx(direction_before_flip),
                ),
                (
                    "banking_direction".to_string(),
                    fx(rig.car.dynamics.banking_direction),
                ),
                (
                    "banking_target_velocity".to_string(),
                    fx(rig.car.dynamics.banking_target_velocity),
                ),
                ("final_angular_z".to_string(), fx(rig.body.angular[2])),
                (
                    "final_angular_length".to_string(),
                    fx(om::len(rig.body.angular)),
                ),
            ],
        )
    }

    /// The LimitRollOnly tenth: the same 15-degree pitch, the car keeps a tenth of
    /// the pitch righting under the flag, the whole of it without, the airplane
    /// none of it (Q162 case 33).
    fn rollonly_pitch_tenth_inworldz() -> CaseResult {
        let mut tenth = motor_rig(false);
        tenth
            .car
            .process_float_param(P_ATTRACTION_EFFICIENCY, 0.6, &mut tenth.body);
        tenth
            .car
            .process_float_param(P_ATTRACTION_TIMESCALE, 2.0, &mut tenth.body);
        tenth.tilt(0.0, 15.0);
        let mut full = motor_rig(false);
        full.car.process_vehicle_flags(FLAG_LIMIT_ROLL_ONLY, true);
        full.car
            .process_float_param(P_ATTRACTION_EFFICIENCY, 0.6, &mut full.body);
        full.car
            .process_float_param(P_ATTRACTION_TIMESCALE, 2.0, &mut full.body);
        full.tilt(0.0, 15.0);
        let mut plane = Rig::new(
            VehicleSettings {
                behaviour: VehicleBehaviour::InWorldz,
                ..Default::default()
            },
            TYPE_AIRPLANE,
            false,
        );
        plane
            .car
            .process_float_param(P_ATTRACTION_EFFICIENCY, 0.6, &mut plane.body);
        plane
            .car
            .process_float_param(P_ATTRACTION_TIMESCALE, 2.0, &mut plane.body);
        plane.tilt(0.0, 15.0);
        tenth.body.log_on = true;
        for _ in 0..8 {
            tenth.step_update(f64::from(UPDATE), 1);
            full.step_update(f64::from(UPDATE), 1);
            plane.step_update(f64::from(UPDATE), 1);
        }
        tenth.body.log_on = false;
        logging_result(
            &tenth.body,
            vec![
                ("tenth_angular_y".to_string(), fx(tenth.body.angular[1])),
                ("full_angular_y".to_string(), fx(full.body.angular[1])),
                ("airplane_angular_y".to_string(), fx(plane.body.angular[1])),
                (
                    "tenth_angular_length".to_string(),
                    fx(om::len(tenth.body.angular)),
                ),
                (
                    "full_angular_length".to_string(),
                    fx(om::len(full.body.angular)),
                ),
                (
                    "tenth_flags".to_string(),
                    format!("{:08X}", tenth.car.flags()),
                ),
                (
                    "full_flags".to_string(),
                    format!("{:08X}", full.car.flags()),
                ),
                (
                    "airplane_flags".to_string(),
                    format!("{:08X}", plane.car.flags()),
                ),
            ],
        )
    }

    /// Banking's zero input and off configurations: efficiency 0, the timescale at
    /// the 500 s off value and the roll under the pi/128 threshold leave the yaw
    /// alone; a roll just over it asks for a rate (Q162 case 34).
    fn banking_zero_and_off_inworldz() -> CaseResult {
        let mut zero_eff = motor_rig(false);
        zero_eff.tilt(20.0, 0.0);
        let mut off_ts = motor_rig(false);
        off_ts
            .car
            .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut off_ts.body);
        off_ts
            .car
            .process_float_param(P_BANKING_TIMESCALE, 500.0, &mut off_ts.body);
        off_ts.tilt(20.0, 0.0);
        let mut under = motor_rig(false);
        under
            .car
            .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut under.body);
        under
            .car
            .process_float_param(P_BANKING_TIMESCALE, 0.5, &mut under.body);
        under.tilt(1.0, 0.0);
        let mut over = motor_rig(false);
        over.car
            .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut over.body);
        over.car
            .process_float_param(P_BANKING_TIMESCALE, 0.5, &mut over.body);
        over.tilt(1.5, 0.0);
        zero_eff.body.log_on = true;
        for _ in 0..6 {
            zero_eff.step_update(f64::from(UPDATE), 1);
            off_ts.step_update(f64::from(UPDATE), 1);
            under.step_update(f64::from(UPDATE), 1);
            over.step_update(f64::from(UPDATE), 1);
        }
        zero_eff.body.log_on = false;
        logging_result(
            &zero_eff.body,
            vec![
                (
                    "zero_eff_direction".to_string(),
                    fx(zero_eff.car.dynamics.banking_direction),
                ),
                (
                    "off_timescale_direction".to_string(),
                    fx(off_ts.car.dynamics.banking_direction),
                ),
                (
                    "under_threshold_direction".to_string(),
                    fx(under.car.dynamics.banking_direction),
                ),
                (
                    "over_threshold_direction".to_string(),
                    fx(over.car.dynamics.banking_direction),
                ),
                (
                    "zero_eff_angular_z".to_string(),
                    fx(zero_eff.body.angular[2]),
                ),
                (
                    "off_timescale_angular_z".to_string(),
                    fx(off_ts.body.angular[2]),
                ),
                (
                    "under_threshold_angular_z".to_string(),
                    fx(under.body.angular[2]),
                ),
                (
                    "over_threshold_angular_z".to_string(),
                    fx(over.body.angular[2]),
                ),
                (
                    "over_threshold_target".to_string(),
                    fx(over.car.dynamics.banking_target_velocity),
                ),
                (
                    "off_timescale_param".to_string(),
                    fx(off_ts.car.get_float_param(params::F_BANK_TS)),
                ),
            ],
        )
    }

    /// The cited parameter keys under InWorldz: an out-of-range value is clamped, a
    /// non-finite one is ignored and the stored value stands, a zero is stored as
    /// the range allows; the motor direction set as a float routes to the motor
    /// (the logged KeepAwake) and a non-finite component leaves the stored vector
    /// (Q162 case 35).
    fn angular_banking_param_clamps() -> CaseResult {
        let mut rig = motor_rig(false);
        rig.body.log_on = true;
        rig.car
            .process_float_param(P_ANGULAR_MOTOR, 0.5, &mut rig.body);
        rig.car
            .process_vector_param(P_ANGULAR_MOTOR, [f32::NAN, 0.0, 0.0], &mut rig.body);
        rig.car
            .process_float_param(P_ANGULAR_DEFLECTION_EFFICIENCY, 5.0, &mut rig.body);
        let def_eff = rig.car.get_float_param(params::F_ANG_DEF_EFF);
        rig.car
            .process_float_param(P_ANGULAR_DEFLECTION_EFFICIENCY, f32::NAN, &mut rig.body);
        let def_eff_nan = rig.car.get_float_param(params::F_ANG_DEF_EFF);
        rig.car
            .process_float_param(P_ANGULAR_DEFLECTION_TIMESCALE, 0.0, &mut rig.body);
        let def_ts_floor = rig.car.get_float_param(params::F_ANG_DEF_TS);
        rig.car
            .process_float_param(P_ANGULAR_DEFLECTION_TIMESCALE, 5000.0, &mut rig.body);
        let def_ts = rig.car.get_float_param(params::F_ANG_DEF_TS);
        rig.car
            .process_float_param(P_ANGULAR_MOTOR_TIMESCALE, 0.0, &mut rig.body);
        let motor_ts_floor = rig.car.get_vec_param(params::V_ANG_TS);
        rig.car
            .process_float_param(P_ANGULAR_MOTOR_DECAY, -1.0, &mut rig.body);
        let decay_floor = rig.car.get_vec_param(params::V_ANG_DECAY);
        rig.car
            .process_float_param(P_ANGULAR_MOTOR_DECAY, 2000.0, &mut rig.body);
        let decay_ceil = rig.car.get_vec_param(params::V_ANG_DECAY);
        rig.car
            .process_float_param(P_ANGULAR_MOTOR_DECAY, f32::INFINITY, &mut rig.body);
        let decay_inf = rig.car.get_vec_param(params::V_ANG_DECAY);
        rig.car
            .process_float_param(P_BANKING_EFFICIENCY, -2.0, &mut rig.body);
        let bank_eff_clamped = rig.car.get_float_param(params::F_BANK_EFF);
        rig.car
            .process_float_param(P_BANKING_EFFICIENCY, 0.0, &mut rig.body);
        let bank_eff_zero = rig.car.get_float_param(params::F_BANK_EFF);
        rig.car
            .process_float_param(P_BANKING_MIX, 2.0, &mut rig.body);
        let bank_mix_clamped = rig.car.get_float_param(params::F_BANK_MIX);
        rig.car
            .process_float_param(P_BANKING_MIX, 0.0, &mut rig.body);
        let bank_mix_zero = rig.car.get_float_param(params::F_BANK_MIX);
        rig.car
            .process_float_param(P_BANKING_TIMESCALE, 0.0, &mut rig.body);
        let bank_ts_floor = rig.car.get_float_param(params::F_BANK_TS);
        rig.car
            .process_float_param(P_BANKING_AZIMUTH, 0.001, &mut rig.body);
        let bank_az_floor = rig.car.get_float_param(params::F_BANK_AZ);
        rig.car
            .process_float_param(P_BANKING_AZIMUTH, 7.0, &mut rig.body);
        let bank_az = rig.car.get_float_param(params::F_BANK_AZ);
        rig.car
            .process_float_param(P_INVERTED_BANKING, 11.0, &mut rig.body);
        let inv_bank = rig.car.get_float_param(params::F_INV_BANK);
        rig.car
            .process_float_param(P_INVERTED_BANKING, f32::NAN, &mut rig.body);
        let inv_bank_nan = rig.car.get_float_param(params::F_INV_BANK);
        rig.body.log_on = false;
        logging_result(
            &rig.body,
            vec![
                (
                    "motor_param".to_string(),
                    fx3(rig.car.get_vec_param(params::V_ANG_DIR)),
                ),
                (
                    "direction_in_effect".to_string(),
                    fx3(rig.car.angular_motor_direction_in_effect()),
                ),
                ("ang_def_eff".to_string(), fx(def_eff)),
                ("ang_def_eff_nan".to_string(), fx(def_eff_nan)),
                ("ang_def_ts_floor".to_string(), fx(def_ts_floor)),
                ("ang_def_ts".to_string(), fx(def_ts)),
                ("ang_motor_ts_floor".to_string(), fx3(motor_ts_floor)),
                ("ang_motor_decay_floor".to_string(), fx3(decay_floor)),
                ("ang_motor_decay".to_string(), fx3(decay_ceil)),
                ("ang_motor_decay_inf".to_string(), fx3(decay_inf)),
                ("bank_eff".to_string(), fx(bank_eff_clamped)),
                ("bank_eff_zero".to_string(), fx(bank_eff_zero)),
                ("bank_mix".to_string(), fx(bank_mix_clamped)),
                ("bank_mix_zero".to_string(), fx(bank_mix_zero)),
                ("bank_ts_floor".to_string(), fx(bank_ts_floor)),
                ("bank_az_floor".to_string(), fx(bank_az_floor)),
                ("bank_az".to_string(), fx(bank_az)),
                ("inv_bank".to_string(), fx(inv_bank)),
                ("inv_bank_nan".to_string(), fx(inv_bank_nan)),
            ],
        )
    }

    /// Q164 (P3.21b): the vertical attractor's two perturbations over the stock
    /// recording's own window. The harness's `attract-roll` and `attract-pitch`
    /// scenarios (`Harness.cs` 1031-1046) tilt a balloon box 30 degrees at 2 s
    /// (`SetupAttract` 1718-1727, `Tilt` 1613-1620, `AttractTilt` 1607) and let
    /// the attractor alone right it; the stock recording runs them under the
    /// shipped section — InWorldz with the legacy preset set, whose balloon
    /// carries the attractor at 4 s / 0.5 and buoyancy 1. Each case is that
    /// perturbation on the controller channel: the balloon rig on the legacy
    /// preset set with the scenario's effective values restored through the
    /// controller's own processors, the scenario's own 30 degrees on its own
    /// axis, and the recording's own 30 s as the channel's 1350 Updates. The
    /// access log is the exact corrective commands and the trace the bounded
    /// integrated return's steps; the two behaviours are the switch, the same
    /// tilt and the same effective parameters under Halcyon's law (InWorldz)
    /// and the documented spring (Second Life).
    fn attract_perturbation(behaviour: VehicleBehaviour, roll: f64, pitch: f64) -> CaseResult {
        let mut rig = Rig::new(
            VehicleSettings {
                behaviour,
                presets: VehiclePresetSet::Legacy,
                ..Default::default()
            },
            TYPE_BALLOON,
            false,
        );
        // The rig's constructor holds the attractor off and the buoyancy at
        // zero, the values every earlier case ran on; the scenario's balloon
        // carries the legacy preset's, so the case restores the scenario's
        // effective three through the processors the scenario's calls went
        // through.
        rig.car
            .process_float_param(P_ATTRACTION_TIMESCALE, 4.0, &mut rig.body);
        rig.car
            .process_float_param(P_ATTRACTION_EFFICIENCY, 0.5, &mut rig.body);
        rig.car.process_float_param(P_BUOYANCY, 1.0, &mut rig.body);
        rig.tilt(roll, pitch);
        rig.body.log_on = true;
        for _ in 0..1350 {
            rig.step_update(f64::from(UPDATE), 1);
        }
        rig.body.log_on = false;
        let up = om::mul_quat(om::UNIT_Z, rig.body.orientation);
        let mut shows = vec![
            ("final_up_z".to_string(), fx(up[2])),
            ("final_angular_x".to_string(), fx(rig.body.angular[0])),
            ("final_angular_y".to_string(), fx(rig.body.angular[1])),
            ("final_angular_z".to_string(), fx(rig.body.angular[2])),
            (
                "final_angular_length".to_string(),
                fx(om::len(rig.body.angular)),
            ),
            (
                "final_linear_length".to_string(),
                fx(om::len(rig.body.linear)),
            ),
        ];
        if behaviour == VehicleBehaviour::InWorldz {
            // Halcyon's law carries its own state between steps: the strength
            // factor's escalation, the dormancy clock and the tilt the
            // dormancy compares with.
            let d = &rig.car.dynamics;
            shows.push(("escalation".to_string(), fx(d.vertical_force_adjust)));
            shows.push(("quiet_time".to_string(), fx(d.attractor_quiet_time)));
            shows.push(("last_vertical_angle".to_string(), fx(d.last_vertical_angle)));
        }
        logging_result(&rig.body, shows)
    }

    /// The vehicle type code, mirroring vehicle_params' private `code_of`.
    fn kind_code(kind: Kind) -> i32 {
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

    /// One case as the fixture records it.
    struct ExpectedCase {
        name: String,
        access: String,
        trace: Option<String>,
        engine: Option<String>,
        final_state: String,
        shows: Vec<(String, String)>,
    }

    #[test]
    fn vehicle_step_replay_matches_the_pin() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/vehicle-step/steps.txt");
        let text = std::fs::read_to_string(&path).expect("vehicle step fixture");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("byte_order little-endian\n"));
        assert!(text.contains("simulated false\n"));
        assert!(text.contains("update 3CB60B61\n"));

        let mut expected: Vec<ExpectedCase> = Vec::new();
        let mut digest = String::new();
        let mut current: Option<ExpectedCase> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("case ") {
                if let Some(done) = current.take() {
                    expected.push(done);
                }
                current = Some(ExpectedCase {
                    name: rest.to_string(),
                    access: String::new(),
                    trace: None,
                    engine: None,
                    final_state: String::new(),
                    shows: Vec::new(),
                });
            } else if let Some(value) = line.strip_prefix("digest ") {
                digest = value.to_string();
            } else if let Some(current) = current.as_mut() {
                if let Some(value) = line.strip_prefix("access ") {
                    current.access = value.to_string();
                } else if let Some(value) = line.strip_prefix("trace ") {
                    current.trace = Some(value.to_string());
                } else if let Some(value) = line.strip_prefix("engine ") {
                    current.engine = Some(value.to_string());
                } else if let Some(value) = line.strip_prefix("final ") {
                    current.final_state = value.to_string();
                } else if let Some(value) = line.strip_prefix("show ") {
                    let mut parts = value.splitn(2, ' ');
                    let key = parts.next().unwrap_or_default().to_string();
                    let val = parts.next().unwrap_or_default().to_string();
                    current.shows.push((key, val));
                }
            }
        }
        if let Some(done) = current.take() {
            expected.push(done);
        }
        assert!(!digest.is_empty(), "the fixture carries a digest");

        let mut results = Vec::new();
        for n in [1, 2, 4] {
            results.push(param_during_update(n));
        }
        results.push(motor_waits());
        results.push(type_change());
        for n in [1, 2, 3] {
            results.push(wind_sampled(n));
        }
        for n in [1, 3] {
            results.push(steady_wind(n));
        }
        for n in [1, 2, 4] {
            results.push(torque_as_av(n));
        }
        for n in [2, 3, 4] {
            results.push(attractor_damping(n));
        }
        results.push(whole_step_fallback());
        results.push(restore_flags_replace());
        results.push(restore_flags_over_preset());
        results.push(hover_spring_sl());
        results.push(hover_up_only_crossing());
        results.push(hover_from_above());
        results.push(hover_inworldz());
        results.extend(hover_flag_results());
        results.push(attractor_banking_sl());
        results.push(mouselook_sl());
        results.push(mouselook_inworldz());
        results.push(rest_hold());
        results.push(motor_offset_turn());
        results.push(motors_across_border());
        results.push(boat_ground_drag());
        results.push(sled_slope());
        results.push(motor_height_ray_hit());
        results.push(motor_height_ray_miss());
        results.push(physx_spike_cut());
        for n in [1, 3] {
            results.push(stop_motors_during_update(n));
        }
        results.push(stop_motors_acts_at_once());
        results.push(stop_then_motor_set_runs());
        results.push(motor_set_then_stop_dropped());
        results.push(stop_motors_banking_inworldz());
        results.push(angular_motor_signed(true));
        results.push(angular_motor_signed(false));
        results.push(angular_motor_held_sl());
        results.push(angular_motor_held_inworldz());
        results.push(angular_motor_zero_inworldz());
        results.push(angular_motor_zero_sl());
        results.push(angular_friction_decay_inworldz());
        results.push(banking_inworldz());
        results.push(banking_order_inworldz());
        results.push(rollonly_pitch_tenth_inworldz());
        results.push(banking_zero_and_off_inworldz());
        results.push(angular_banking_param_clamps());
        // Q164 (P3.21b): the attractor's two perturbations, the mode the row
        // proves first (roll, then pitch, InWorldz), then the switch's other
        // side (Second Life) on the same tilt and parameters.
        results.push(attract_perturbation(VehicleBehaviour::InWorldz, 30.0, 0.0));
        results.push(attract_perturbation(VehicleBehaviour::InWorldz, 0.0, 30.0));
        results.push(attract_perturbation(
            VehicleBehaviour::SecondLife,
            30.0,
            0.0,
        ));
        results.push(attract_perturbation(
            VehicleBehaviour::SecondLife,
            0.0,
            30.0,
        ));

        assert_eq!(results.len(), expected.len(), "the case count matches");
        let mut all = Sha256::new();
        for (result, want) in results.iter().zip(expected.iter()) {
            let name = &want.name;
            assert_eq!(result.access, want.access, "access log: {name}");
            assert_eq!(result.trace, want.trace, "state trace: {name}");
            assert_eq!(result.engine, want.engine, "engine writeback: {name}");
            assert_eq!(result.final_state, want.final_state, "final state: {name}");
            assert_eq!(result.shows, want.shows, "shows: {name}");
            all.update(result.access.as_bytes());
            if let Some(trace) = &result.trace {
                all.update(trace.as_bytes());
            }
            if let Some(engine) = &result.engine {
                all.update(engine.as_bytes());
            }
            all.update(result.final_state.as_bytes());
        }
        assert_eq!(hex_bytes(&all.finalize()), digest, "the global digest");
    }

    /// One snapshot of the controller's words, as `CrossingOracle.CarText`
    /// spells it: the decay clocks, the set flags, the directions, the targets,
    /// the banking pair, the deltas and the two running motors, in that order.
    fn car_lines(prefix: &str, car: &VehicleController) -> Vec<String> {
        let d = &car.dynamics;
        let (running_linear, running_angular) = car.get_running_motors();
        vec![
            format!("{prefix}_linear_decay {}", fx(d.linear_decay_index)),
            format!("{prefix}_angular_decay {}", fx(d.angular_decay_index)),
            format!(
                "{prefix}_linear_set {}",
                if car.linear_motor_set() { "1" } else { "0" }
            ),
            format!(
                "{prefix}_angular_set {}",
                if car.angular_motor_set() { "1" } else { "0" }
            ),
            format!("{prefix}_linear_direction {}", fx3(d.linear_direction)),
            format!("{prefix}_angular_direction {}", fx3(d.angular_direction)),
            format!("{prefix}_linear_target {}", fx3(d.linear_target_velocity)),
            format!("{prefix}_angular_target {}", fx3(d.angular_target_velocity)),
            format!(
                "{prefix}_banking {} {}",
                fx(d.banking_direction),
                fx(d.banking_target_velocity)
            ),
            format!("{prefix}_linear_delta {}", fx3(d.target_linear_delta)),
            format!("{prefix}_angular_delta {}", fx3(d.target_angular_delta)),
            format!("{prefix}_running_linear {}", running(running_linear)),
            format!("{prefix}_running_angular {}", running(running_angular)),
        ]
    }

    fn field<'a>(text: &'a str, prefix: &str) -> &'a str {
        text.lines()
            .find_map(|line| line.strip_prefix(prefix))
            .unwrap_or_else(|| panic!("missing {prefix}"))
    }

    fn hex_bits(text: &str) -> u32 {
        u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("bits {text}"))
    }

    fn vec3(text: &str) -> Vec3 {
        let mut words = text
            .split_whitespace()
            .map(|word| f32::from_bits(hex_bits(word)));
        [
            words.next().expect("x"),
            words.next().expect("y"),
            words.next().expect("z"),
        ]
    }

    fn quat4(text: &str) -> Quat {
        let mut words = text
            .split_whitespace()
            .map(|word| f32::from_bits(hex_bits(word)));
        [
            words.next().expect("x"),
            words.next().expect("y"),
            words.next().expect("z"),
            words.next().expect("w"),
        ]
    }

    fn away(text: &str) -> crate::crossing::RegionAway {
        match text {
            "None" => crate::crossing::RegionAway::None,
            "Crossing" => crate::crossing::RegionAway::Crossing,
            "OutOfBounds" => crate::crossing::RegionAway::OutOfBounds,
            other => panic!("away {other}"),
        }
    }

    fn away_name(away: crate::crossing::RegionAway) -> &'static str {
        match away {
            crate::crossing::RegionAway::None => "None",
            crate::crossing::RegionAway::Crossing => "Crossing",
            crate::crossing::RegionAway::OutOfBounds => "OutOfBounds",
        }
    }

    /// Q204 (P3.84): the vehicle variant of `CrossingFailure` — `JoltPrim.cs`
    /// 944–958 with `_vehicle?.StopMotors()` at 954 and the deferred stepping
    /// host at 2536 — replays through the ported
    /// `crate::crossing::crossing_failure_vehicle` and the ported
    /// [`VehicleController::stop_motors`]. Every recorded word is recomputed
    /// here: the controller's words before the call, after it and after the
    /// host's next Update, the prim's pose after it, the per-case digests over
    /// those lines and the global digest over the case digests. The test lives
    /// in this module because the rig doubles are this module's.
    #[test]
    fn the_vehicle_crossing_failure_stops_the_motors() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file");
        let manifest = std::fs::read_to_string(root.join("manifest.txt")).expect("manifest");
        assert!(manifest.lines().any(|line| line == "crossing"));
        let text =
            std::fs::read_to_string(root.join("crossing/motor-stop.txt")).expect("motor stop");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("method CrossingFailure\n"));
        assert!(text.contains("method StopMotors\n"));
        assert!(text.contains("source JoltPrim.cs 944-958\n"));
        assert!(text.contains("source JoltPrim.cs 2536\n"));
        assert!(text.contains("source VehicleController.cs 875-901\n"));
        assert!(text.contains("source VehicleStateQueueTests.cs 23-31\n"));
        assert!(text.contains("source VehicleBehaviourRig.cs 19-137\n"));
        assert!(text.contains("native not_called\n"));
        assert!(text.contains("byte_order little-endian\n"));
        assert!(text.contains("update 3CB60B61\n"));
        assert!(text.contains("clock 2000-01-01T00:00:00Z\n"));
        let header = text.split("\ncase ").next().expect("header");
        let want_global = field(header, "digest ").to_string();

        /// One recorded case: the inputs the replay builds its rig and prim
        /// from, the 53 word lines the digests cover, in block order, and the
        /// verdict words around them.
        struct MotorCase {
            name: String,
            defer: bool,
            banking: bool,
            region_x: i32,
            region_y: i32,
            before_position: Vec3,
            before_linear: Vec3,
            before_angular: Vec3,
            before_orientation: Quat,
            before_away: crate::crossing::RegionAway,
            before_body: u32,
            before_parked: u32,
            lines: Vec<String>,
            threw: String,
            removed: bool,
            rebuilds: i32,
            digest: String,
        }
        let mut cases: Vec<MotorCase> = Vec::new();
        for chunk in text.split("\ncase ").skip(1) {
            let name = chunk.lines().next().expect("case name").to_string();
            assert_eq!(field(chunk, "kind "), "vehicle-stop", "{name}");
            let mut region = field(chunk, "region ").split_whitespace();
            let region_x: i32 = region.next().expect("region x").parse().expect("region x");
            let region_y: i32 = region.next().expect("region y").parse().expect("region y");
            let lines: Vec<String> = chunk
                .lines()
                .filter(|line| {
                    line.starts_with("before_")
                        || line.starts_with("after_")
                        || line.starts_with("car_")
                })
                .map(str::to_string)
                .collect();
            assert_eq!(lines.len(), 53, "{name}");
            cases.push(MotorCase {
                name,
                defer: field(chunk, "defer ") == "1",
                banking: field(chunk, "banking ") == "1",
                region_x,
                region_y,
                before_position: vec3(field(chunk, "before_position ")),
                before_linear: vec3(field(chunk, "before_linear ")),
                before_angular: vec3(field(chunk, "before_angular ")),
                before_orientation: quat4(field(chunk, "before_orientation ")),
                before_away: away(field(chunk, "before_away ")),
                before_body: field(chunk, "before_body ").parse().expect("body"),
                before_parked: field(chunk, "before_parked ").parse().expect("parked"),
                lines,
                threw: field(chunk, "threw ").to_string(),
                removed: field(chunk, "removed ") == "true",
                rebuilds: field(chunk, "rebuilds ").parse().expect("rebuilds"),
                digest: field(chunk, "digest ").to_string(),
            });
        }
        assert_eq!(
            cases
                .iter()
                .map(|case| case.name.as_str())
                .collect::<Vec<&str>>(),
            [
                "vehicle-stop-deferred",
                "vehicle-stop-now",
                "vehicle-stop-banking",
                "vehicle-stop-ignored"
            ]
        );

        let mut global = String::new();
        for case in &cases {
            let name = case.name.clone();
            // The controller the pin's capture builds (CrossingOracle.cs
            // MakeVehicleRig): the banking rig is an InWorldz car banked by its
            // roll under the motor-height rule's 0.5 m/s; the documented rig
            // runs 0.8 s, under CheckResetMotors' one-second staleness.
            let mut rig = if case.banking {
                let mut rig = Rig::new(
                    VehicleSettings {
                        behaviour: VehicleBehaviour::InWorldz,
                        ..Default::default()
                    },
                    TYPE_CAR,
                    false,
                );
                rig.car.defer_state_changes = case.defer;
                rig.car
                    .process_float_param(P_BANKING_EFFICIENCY, 0.5, &mut rig.body);
                rig.car
                    .process_float_param(P_BANKING_MIX, 0.0, &mut rig.body);
                rig.car
                    .process_float_param(P_BANKING_TIMESCALE, 2.0, &mut rig.body);
                rig.car
                    .process_vector_param(P_LINEAR_MOTOR, [0.4, 0.0, 0.0], &mut rig.body);
                rig.car
                    .process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 1.0], &mut rig.body);
                rig.tilt(15.0, 0.0);
                for _ in 0..3 {
                    rig.step_update(f64::from(UPDATE), 1);
                }
                rig
            } else {
                let mut rig = running_car(case.defer);
                for _ in 0..36 {
                    rig.step_update(f64::from(UPDATE), 1);
                }
                rig
            };
            // The prim the pin's capture builds: away as given, moving,
            // spinning, outside the region, body 0 with the parked body 1.
            assert_eq!(case.before_orientation, [0.0, 0.0, 0.0, 1.0], "{name}");
            let prim = crate::crossing::EdgePrim {
                region_x: case.region_x,
                region_y: case.region_y,
                away: case.before_away,
                position: case.before_position,
                linear: case.before_linear,
                angular: case.before_angular,
                body: case.before_body,
                parked: case.before_parked,
            };

            // The words before the call, then the call itself.
            let before_lines = car_lines("car_before", &rig.car);
            let (after, outcome) =
                crate::crossing::crossing_failure_vehicle(prim, Some(&mut rig.car))
                    .expect(name.as_str());
            assert_eq!(case.threw, "none", "{name}");
            assert!(!case.removed, "{name}");
            let want_rebuilds = match outcome {
                crate::crossing::Unpark::Rebuild => 1,
                crate::crossing::Unpark::Unchanged | crate::crossing::Unpark::Restored => 0,
            };
            assert_eq!(case.rebuilds, want_rebuilds, "{name}");

            // The words after the call, then the host's next Update, then the
            // pose after it.
            let call_lines = car_lines("car_call", &rig.car);
            rig.car.begin_update(UPDATE, &mut rig.body);
            let update_lines = car_lines("car_update", &rig.car);

            let mut rebuilt: Vec<String> = Vec::with_capacity(53);
            rebuilt.push(format!("before_position {}", fx3(case.before_position)));
            rebuilt.push(format!("before_linear {}", fx3(case.before_linear)));
            rebuilt.push(format!("before_angular {}", fx3(case.before_angular)));
            rebuilt.push(format!(
                "before_orientation {}",
                fx4(case.before_orientation)
            ));
            rebuilt.push(format!("before_away {}", away_name(case.before_away)));
            rebuilt.push(format!("before_body {}", case.before_body));
            rebuilt.push(format!("before_parked {}", case.before_parked));
            rebuilt.extend(before_lines);
            rebuilt.push(format!("after_position {}", fx3(after.position)));
            rebuilt.push(format!("after_linear {}", fx3(after.linear)));
            rebuilt.push(format!("after_angular {}", fx3(after.angular)));
            rebuilt.push(format!(
                "after_orientation {}",
                fx4(case.before_orientation)
            ));
            rebuilt.push(format!("after_away {}", away_name(after.away)));
            rebuilt.push(format!("after_body {}", after.body));
            rebuilt.push(format!("after_parked {}", after.parked));
            rebuilt.extend(call_lines);
            rebuilt.extend(update_lines);
            for (got, want) in rebuilt.iter().zip(case.lines.iter()) {
                assert_eq!(got, want, "{name}");
            }

            // The case digest over those lines, then the global digest over the
            // case digests, both as the capture spells them.
            let mut case_hash = Sha256::new();
            for line in &rebuilt {
                case_hash.update(line.as_bytes());
                case_hash.update(b"\n");
            }
            let case_digest = hex_bytes(&case_hash.finalize());
            assert_eq!(case_digest, case.digest, "{name}");
            global.push_str(&case_digest);
        }
        let mut global_hash = Sha256::new();
        global_hash.update(global.as_bytes());
        assert_eq!(hex_bytes(&global_hash.finalize()), want_global);
    }

    /// The cap and the non-finite reset, at the clock itself.
    #[test]
    fn a_non_finite_step_resets_the_clock_carry() {
        let mut carry = 1.5f64;
        assert_eq!(super::steps_due(&mut carry, f64::NAN, "test"), 0);
        assert_eq!(carry, 0.0);
        // A normal step after the reset runs its due step again.
        assert_eq!(super::steps_due(&mut carry, 0.02, "test"), 1);
        assert!((carry - 0.005).abs() < 1e-12);
        // A carry already made non-finite by another route is reset the same way.
        let mut stuck = f64::NAN;
        assert_eq!(super::steps_due(&mut stuck, 0.02, "test"), 0);
        assert_eq!(stuck, 0.0);
        // A step under one Halcyon step waits for its turn, as before.
        let mut waiting = 0.0f64;
        assert_eq!(super::steps_due(&mut waiting, 0.01, "test"), 0);
        assert!((waiting - 0.01).abs() < 1e-12);
    }

    /// A step past the cap runs the cap and reports the drop, through the
    /// controller's own entry point. Record the report before any other report of
    /// this id: the ring keeps the first hit of an id in full for a minute.
    #[test]
    fn a_step_past_the_halcyon_cap_is_dropped_and_reported() {
        static GUARD: Mutex<Option<String>> = Mutex::new(None);
        let report = {
            let mut slot = GUARD.lock().unwrap_or_else(|poison| poison.into_inner());
            if slot.is_none() {
                let mut rig = wind_rig_unflagged();
                // 100 s of collision step: 6666 Halcyon steps would fall due.
                rig.car.step_once(100.0, &mut rig.body);
                *slot = Some(ferroan_diag::render());
            }
            slot.clone().expect("the cap report")
        };
        assert!(
            report.contains(
                "limit physics.vehicle-halcyon-steps hard drop configured=256 observed=6666"
            ),
            "{report}"
        );
        let metrics = ferroan_diag::metrics();
        assert!(
            metrics.contains(
                "ferroan_limit_hits_total{limit=\"physics.vehicle-halcyon-steps\",action=\"drop\"}"
            ),
            "{metrics}"
        );
    }
}

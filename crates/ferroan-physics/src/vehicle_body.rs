// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/IVehicleBody.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/MotorRunningState.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/StepForceProvider.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/VehicleStepProvider.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The vehicle controller's physics seam, and the step force provider that
//! runs the controller inside the engine's collision steps.
//!
//! [`VehicleBody`] is the neutral seam between the vehicle controller and
//! whatever physics engine hosts the body; no engine type crosses it. The
//! semantics that make the extracted math exact: a velocity set is an instant
//! velocity change applied now, and a get in the same frame reads back the
//! just-written value; `add_force` and `add_torque` are continuous forces
//! consumed by the next step; the orientation is the prim orientation, not any
//! engine-internal axis-corrected body orientation.
//!
//! [`VehicleStepProvider`] is a vehicle's step force provider: the host's
//! Update-rate path runs the controller's `begin_update` before the Update and
//! arms the provider with the numbers the steps need; inside the Update the
//! engine calls [`VehicleStepListener::on_step`] once per collision step for an
//! awake body, which reads the body's position, rotation and velocities, runs
//! the controller's `step_once` on that view, and writes the velocities back.
//! The last collision step disarms the provider, so a step that the host did
//! not arm for does nothing.
//!
//! What `on_step` may do. It runs on a worker thread or on the thread that
//! called Update, while the engine holds every body and constraint mutex. It
//! takes no lock, does not call back into the backend, allocates nothing, and
//! changes velocities only (a force or torque added from inside a collision
//! step would be applied again in each later one). It reads only what the
//! Update-rate path wrote before the Update, the terrain's heightfield and the
//! water height.
//!
//! The C# `OnStep` runs read, `StepOnce` and the write-back in one method with
//! a `finally`. In Rust the provider and the controller are disjoint fields of
//! the listener, so [`VehicleStepListener::on_step`] runs the three parts
//! around the step call; the order, and the `finally`'s effect (the write-back
//! and the disarm on the last step), are kept. The C# step-tick statistics
//! (`AddVehicleStepTicks`) are not ported; they are diagnostics only.

use crate::vehicle_math::{self as om, Quat, Vec3, mul, mul_quat, quat_inverse};

/// A running vehicle motor, as it is carried across a region border: the time
/// since the motor was set (its decay clock), the direction it is driving
/// toward and the velocity its ramp has reached.
#[derive(Clone, Copy, Debug)]
pub struct MotorRunningState {
    /// Seconds on the motor's decay clock; negative while a quick motor's decay
    /// is held back.
    pub age: f32,
    pub direction: Vec3,
    pub target: Vec3,
}

impl MotorRunningState {
    #[must_use]
    pub fn new(age: f32, direction: Vec3, target: Vec3) -> Self {
        Self {
            age,
            direction,
            target,
        }
    }
}

/// The minimal physics surface the vehicle controller needs, per frame.
///
/// A velocity set is an instant velocity change applied now; a subsequent get
/// in the same frame reads back the just-written value. `add_force` and
/// `add_torque` are continuous forces consumed by the next step (a host that
/// runs the controller inside the engine's collision steps gives the body these
/// two as the velocity changes they make over the collision step; the
/// controller itself adds no force and no torque). The orientation is the prim
/// orientation, not any engine-internal axis-corrected body orientation.
pub trait VehicleBody {
    fn position(&self) -> Vec3;
    /// The prim orientation (SL convention).
    fn orientation(&self) -> Quat;
    /// World linear velocity. A set reads back within the frame.
    fn linear_velocity(&self) -> Vec3;
    fn set_linear_velocity(&mut self, velocity: Vec3);
    /// World angular velocity. A set reads back within the frame.
    fn angular_velocity(&self) -> Vec3;
    fn set_angular_velocity(&mut self, angular_velocity: Vec3);
    /// Total dynamic mass (a linkset root reports the whole linkset's mass).
    fn mass(&self) -> f32;
    /// Local principal moments of inertia (diagonal).
    fn inertia_diagonal(&self) -> Vec3;
    /// World gravity vector, e.g. (0, 0, -9.80665). The controller decides how
    /// much of it the vehicle feels and sets that share with
    /// `set_gravity_factor`.
    fn gravity(&self) -> Vec3;
    /// The share of `gravity` the engine applies to the body over its next
    /// step. The engine spreads it over the step as it does any gravity, and it
    /// does not keep a resting body awake.
    fn set_gravity_factor(&mut self, factor: f32);
    /// The body's gravity multiplier (llSetPhysicsMaterial GRAVITY_MULTIPLIER),
    /// 1 by default.
    fn gravity_multiplier(&self) -> f32 {
        1.0
    }
    /// The body currently has a contact.
    fn has_collision(&self) -> bool;
    /// Continuous world-frame central force, consumed by the next step.
    fn add_force(&mut self, force: Vec3);
    /// Continuous world-frame torque, consumed by the next step.
    fn add_torque(&mut self, torque: Vec3);
    /// Wake the body / prevent it idling out.
    fn keep_awake(&mut self);
    /// Terrain height at the given position's XY.
    fn get_terrain_height(&self, pos: Vec3) -> f32;
    /// Water height at the given position's XY.
    fn get_water_level(&self, pos: Vec3) -> f32;
    /// The vehicle's bounding box in its own frame, as a centre and half sizes,
    /// for the motor-height rule's down rays. None when the host has none (the
    /// rule then never finds the vehicle high).
    fn try_get_bounds(&self) -> Option<(Vec3, Vec3)> {
        None
    }
    /// The nearest thing along a ray other than the vehicle itself: the distance
    /// from the origin to it. None when the ray hits nothing within
    /// `max_distance`, or the host casts none.
    fn cast_ray_nearest(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<f32> {
        let _ = (origin, direction, max_distance);
        None
    }
    /// The wind at a region position, in m/s along the world's x and y. None
    /// when the host has no wind module; the vehicle then behaves as if the air
    /// were still.
    fn try_get_wind(&self, position: Vec3) -> Option<Vec3> {
        let _ = position;
        None
    }
}

/// The collision step a provider is called for.
#[derive(Clone, Copy, Debug)]
pub struct StepInfo {
    /// The collision step's own length in seconds: the Update's length divided
    /// by its collision steps.
    pub delta_time: f32,
    pub is_first_step: bool,
    pub is_last_step: bool,
}

/// One body, as a provider sees it inside a collision step: velocity changes
/// only. It is valid for the duration of the call; do not keep it.
pub trait StepBody {
    /// The body's position (read only inside a step: the broad phase updates
    /// concurrently).
    fn position(&self) -> Vec3;
    fn rotation(&self) -> Quat;
    fn linear_velocity(&self) -> Vec3;
    fn angular_velocity(&self) -> Vec3;
    /// Adds `delta` to the linear velocity (a velocity change, applied once).
    fn add_linear_velocity(&mut self, delta: Vec3);
    /// Adds `delta` to the angular velocity (a velocity change, applied once).
    fn add_angular_velocity(&mut self, delta: Vec3);
    /// Changes the linear velocity by `impulse / mass`, once.
    fn add_impulse(&mut self, impulse: Vec3);
    /// Changes the angular velocity by the inverse inertia tensor times
    /// `impulse`, once.
    fn add_angular_impulse(&mut self, impulse: Vec3);
    fn set_linear_velocity(&mut self, velocity: Vec3);
    fn set_angular_velocity(&mut self, velocity: Vec3);
    /// Sets the share of gravity the engine applies to the body. The engine
    /// reads it when it applies gravity, after the step listeners, so a change
    /// made here is the gravity of this collision step.
    fn set_gravity_factor(&mut self, factor: f32);
}

/// The world facts a [`VehicleStepProvider`] reads through during a step, from
/// the host's scene and prim (the C# `_module` and `_prim`).
pub struct VehicleStepHost<'a> {
    /// The world gravity handed to the backend (JoltScene.DefaultGravity).
    pub gravity: Vec3,
    /// The terrain height at a region XY (JoltScene.TerrainHeightAt).
    pub terrain_height: &'a dyn Fn(f32, f32) -> f32,
    /// The water height (JoltScene.WaterLevel).
    pub water_level: &'a dyn Fn() -> f32,
    /// The body orientation to the prim orientation (JoltPrim.PrimOrientationOf).
    pub prim_orientation: &'a dyn Fn(Quat) -> Quat,
    /// The prim's gravity modifier (JoltPrim.GravModifier), read at Arm.
    pub gravity_multiplier: f32,
    /// The region's wind module (JoltScene.WindModule), read at Arm; None when
    /// the region has none. It answers with the wind at region coordinates
    /// (IWindModule.WindSpeed).
    pub wind: Option<&'a dyn Fn(i32, i32, i32) -> Vec3>,
}

/// A vehicle's step force provider: runs the vehicle controller's per-step
/// terms before every collision step of the engine's Update.
///
/// The host's Update-rate path runs the controller's `begin_update` before the
/// Update: the events, the rays, the stall check, the wind, and the parameter
/// snapshot. It then arms the provider with the numbers the steps need from the
/// host (mass, inertia, whether the vehicle touches something). Inside the
/// Update the engine calls the provider's `on_step` once per collision step for
/// an awake body; `on_step` reads the body's position, rotation and velocities,
/// runs the controller's `step_once` on that view, and writes the velocities
/// back (twice at most per step). The last collision step disarms the provider.
///
/// The provider holds the step body for the duration of one `on_step` (the C#
/// `_step` field), so a `set_gravity_factor` from inside the step reaches the
/// engine at the moment it is made.
pub struct VehicleStepProvider<'a, 'b> {
    host: &'a VehicleStepHost<'a>,
    // Written by Arm on the host's thread before the Update, read during it.
    armed: bool,
    mass: f32,
    inertia: Vec3,
    has_collision: bool,
    gravity_multiplier: f32,
    applied_gravity_factor: f32,
    // The region's wind module, taken in Arm; a step never looks it up.
    wind: Option<&'a dyn Fn(i32, i32, i32) -> Vec3>,
    // The body as the current collision step sees it. Position and rotation do
    // not change inside a step; the velocities are read once and written back
    // once if the controller changed them, and read back what was written in
    // between.
    step_body: Option<&'b mut dyn StepBody>,
    step_seconds: f32,
    position: Vec3,
    linear: Vec3,
    angular: Vec3,
    rotation: Quat,
    linear_dirty: bool,
    angular_dirty: bool,
}

impl<'a, 'b> VehicleStepProvider<'a, 'b> {
    pub fn new(host: &'a VehicleStepHost<'a>) -> Self {
        Self {
            host,
            armed: false,
            mass: 0.0,
            inertia: om::ZERO,
            has_collision: false,
            gravity_multiplier: 1.0,
            // The first step sets the vehicle's share, whatever the host set
            // before. C#'s float.NaN compares equal to nothing; Rust's NaN does
            // the same, so the first factor always passes the dedup below.
            applied_gravity_factor: f32::NAN,
            wind: None,
            step_body: None,
            // C# leaves `_stepSeconds` at its default of 0 until OnStep sets it;
            // nothing reads it before then.
            step_seconds: 0.0,
            position: om::ZERO,
            linear: om::ZERO,
            angular: om::ZERO,
            rotation: om::IDENTITY,
            linear_dirty: false,
            angular_dirty: false,
        }
    }

    /// True from [`Self::arm`] until the Update's last collision step (or
    /// [`Self::disarm`]).
    #[must_use]
    pub fn armed(&self) -> bool {
        self.armed
    }

    /// Lets the next Update's collision steps run the controller. Called on the
    /// host's thread before the Update.
    pub fn arm(&mut self, mass: f32, inertia_diagonal: Vec3, has_collision: bool) {
        self.mass = mass;
        self.inertia = inertia_diagonal;
        self.has_collision = has_collision;
        self.gravity_multiplier = self.host.gravity_multiplier;
        self.wind = self.host.wind;
        self.applied_gravity_factor = f32::NAN;
        self.armed = true;
    }

    pub fn disarm(&mut self) {
        self.armed = false;
    }

    /// The first part of `OnStep`: take the step body, read the body's state
    /// through it, and clear the dirty flags. The C# reads the position, the
    /// linear and angular velocities and the rotation, in that order.
    pub fn on_step_start(&mut self, body: &'b mut dyn StepBody, delta_time: f32) {
        self.step_seconds = delta_time;
        let position = body.position();
        let linear = body.linear_velocity();
        let angular = body.angular_velocity();
        let rotation = body.rotation();
        // The body is kept for the write-back in on_step_end; the reads above go
        // through the parameter, so the store comes after them.
        self.step_body = Some(body);
        self.position = position;
        self.rotation = (self.host.prim_orientation)(rotation);
        self.linear = linear;
        self.angular = angular;
        self.linear_dirty = false;
        self.angular_dirty = false;
    }

    /// The `finally` of `OnStep`: write the velocities back if the controller
    /// changed them, and disarm on the last step.
    pub fn on_step_end(&mut self, is_last_step: bool) {
        if let Some(body) = self.step_body.as_deref_mut() {
            if self.linear_dirty {
                body.set_linear_velocity(self.linear);
            }
            if self.angular_dirty {
                body.set_angular_velocity(self.angular);
            }
        }
        if is_last_step {
            self.armed = false;
        }
        self.step_body = None;
    }
}

impl VehicleBody for VehicleStepProvider<'_, '_> {
    fn position(&self) -> Vec3 {
        self.position
    }

    fn orientation(&self) -> Quat {
        self.rotation
    }

    fn linear_velocity(&self) -> Vec3 {
        self.linear
    }

    fn set_linear_velocity(&mut self, velocity: Vec3) {
        self.linear = velocity;
        self.linear_dirty = true;
    }

    fn angular_velocity(&self) -> Vec3 {
        self.angular
    }

    fn set_angular_velocity(&mut self, angular_velocity: Vec3) {
        self.angular = angular_velocity;
        self.angular_dirty = true;
    }

    fn mass(&self) -> f32 {
        self.mass
    }

    fn inertia_diagonal(&self) -> Vec3 {
        self.inertia
    }

    fn gravity(&self) -> Vec3 {
        self.host.gravity
    }

    fn set_gravity_factor(&mut self, factor: f32) {
        if factor == self.applied_gravity_factor {
            return;
        }
        self.applied_gravity_factor = factor;
        if let Some(body) = self.step_body.as_deref_mut() {
            body.set_gravity_factor(factor);
        }
    }

    fn has_collision(&self) -> bool {
        self.has_collision
    }

    fn gravity_multiplier(&self) -> f32 {
        self.gravity_multiplier
    }

    // A force over the collision step is the velocity change it makes over it.
    fn add_force(&mut self, force: Vec3) {
        if self.mass > 0.0 {
            let linear = self.linear;
            self.set_linear_velocity(om::add(linear, mul(force, self.step_seconds / self.mass)));
        }
    }

    // A torque over the collision step is the angular velocity change it makes
    // over it, through the inverse of the body's principal moments.
    fn add_torque(&mut self, torque: Vec3) {
        let rotation = self.rotation;
        let mut local = mul_quat(torque, quat_inverse(rotation));
        let inertia = self.inertia;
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
        let angular = self.angular;
        // C#: `_angular + local * _rotation * _stepSeconds` — the rotation first,
        // then the step's length.
        self.set_angular_velocity(om::add(
            angular,
            mul(mul_quat(local, rotation), self.step_seconds),
        ));
    }

    // The body is awake in every step the provider runs for, and waking one is
    // the Update-rate path's work.
    fn keep_awake(&mut self) {}

    fn get_terrain_height(&self, pos: Vec3) -> f32 {
        (self.host.terrain_height)(pos[0], pos[1])
    }

    fn get_water_level(&self, _pos: Vec3) -> f32 {
        (self.host.water_level)()
    }

    // A wind sample for the step, from the module Arm captured. The module
    // answers without a lock, so a collision step takes none.
    fn try_get_wind(&self, position: Vec3) -> Option<Vec3> {
        sample_wind(self.wind, position)
    }
}

/// The wind at a region position from the wind module, which must answer without
/// taking a lock (it is read inside the engine's collision steps). Allocation
/// free. None when there is no module or the position is not finite.
fn sample_wind(wind: Option<&dyn Fn(i32, i32, i32) -> Vec3>, pos: Vec3) -> Option<Vec3> {
    let wind = wind?;
    if !pos[0].is_finite() || !pos[1].is_finite() || !pos[2].is_finite() {
        return None;
    }
    const LIMIT: f32 = 1e6;
    let x = om::clamp(pos[0], -LIMIT, LIMIT).floor() as i32;
    let y = om::clamp(pos[1], -LIMIT, LIMIT).floor() as i32;
    let z = om::clamp(pos[2], -LIMIT, LIMIT).floor() as i32;
    Some(wind(x, y, z))
}

/// The controller and its step force provider, as the engine's step listener
/// runs them: the two are disjoint fields, so `on_step` can pass the provider
/// to the controller's `step_once` while the provider holds the step body.
pub struct VehicleStepListener<'c, 'a, 'b> {
    pub controller: &'c mut crate::vehicle_step::VehicleController,
    pub provider: VehicleStepProvider<'a, 'b>,
}

impl<'c, 'a, 'b> VehicleStepListener<'c, 'a, 'b> {
    /// One collision step, as the engine's step listener calls it: the armed
    /// check, the read, the controller's `step_once` on the provider's view,
    /// and the write-back and disarm. A step the host did not arm for does
    /// nothing.
    pub fn on_step(&mut self, body: &'b mut dyn StepBody, step: StepInfo) {
        if !self.provider.armed() {
            return;
        }
        self.provider.on_step_start(body, step.delta_time);
        self.controller
            .step_once(step.delta_time, &mut self.provider);
        self.provider.on_step_end(step.is_last_step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_laws::VehicleSettings;
    use crate::vehicle_params::{P_ANGULAR_MOTOR, P_LINEAR_MOTOR};
    use crate::vehicle_step::VehicleController;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// One single-precision value as 8 hex bits, the fixture's spelling.
    fn bit(value: f32) -> String {
        format!("{:08X}", value.to_bits())
    }

    /// A vector as three 8 hex bit groups.
    fn bit3(v: Vec3) -> String {
        format!("{} {} {}", bit(v[0]), bit(v[1]), bit(v[2]))
    }

    fn terrain_height(_x: f32, _y: f32) -> f32 {
        0.0
    }
    fn water_level() -> f32 {
        -100.0
    }
    fn prim_orientation(q: Quat) -> Quat {
        q
    }

    fn test_host() -> VehicleStepHost<'static> {
        VehicleStepHost {
            gravity: [0.0, 0.0, -9.80665],
            terrain_height: &terrain_height,
            water_level: &water_level,
            prim_orientation: &prim_orientation,
            gravity_multiplier: 1.0,
            wind: None,
        }
    }

    struct TestBody {
        position: Vec3,
        rotation: Quat,
        linear: Vec3,
        angular: Vec3,
        gravity_factor: f32,
        gravity_factor_writes: Vec<f32>,
        linear_writes: Vec<Vec3>,
        angular_writes: Vec<Vec3>,
        /// Every read and write a [`TestStepBody`] made to it, in order, as the
        /// ordered access log records them (one collision step's reads and
        /// write-backs on the provider path).
        events: RefCell<Vec<String>>,
    }

    impl TestBody {
        fn new() -> Self {
            Self {
                position: [128.0, 128.0, 100.0],
                rotation: om::IDENTITY,
                linear: om::ZERO,
                angular: om::ZERO,
                gravity_factor: 1.0,
                gravity_factor_writes: Vec::new(),
                linear_writes: Vec::new(),
                angular_writes: Vec::new(),
                events: RefCell::new(Vec::new()),
            }
        }

        fn record(&self, member: &str, op: char, payload: String) {
            self.events
                .borrow_mut()
                .push(format!("{member} {op} {payload}"));
        }
    }

    impl VehicleBody for TestBody {
        fn position(&self) -> Vec3 {
            self.position
        }
        fn orientation(&self) -> Quat {
            self.rotation
        }
        fn linear_velocity(&self) -> Vec3 {
            self.linear
        }
        fn set_linear_velocity(&mut self, velocity: Vec3) {
            self.linear = velocity;
            self.linear_writes.push(velocity);
        }
        fn angular_velocity(&self) -> Vec3 {
            self.angular
        }
        fn set_angular_velocity(&mut self, angular_velocity: Vec3) {
            self.angular = angular_velocity;
            self.angular_writes.push(angular_velocity);
        }
        fn mass(&self) -> f32 {
            1000.0
        }
        fn inertia_diagonal(&self) -> Vec3 {
            [200.0, 400.0, 500.0]
        }
        fn gravity(&self) -> Vec3 {
            [0.0, 0.0, -9.80665]
        }
        fn set_gravity_factor(&mut self, factor: f32) {
            self.gravity_factor = factor;
            self.gravity_factor_writes.push(factor);
        }
        fn has_collision(&self) -> bool {
            false
        }
        fn add_force(&mut self, _force: Vec3) {}
        fn add_torque(&mut self, _torque: Vec3) {}
        fn keep_awake(&mut self) {}
        fn get_terrain_height(&self, _pos: Vec3) -> f32 {
            0.0
        }
        fn get_water_level(&self, _pos: Vec3) -> f32 {
            -100.0
        }
    }

    struct TestStepBody<'a>(&'a mut TestBody);

    impl StepBody for TestStepBody<'_> {
        fn position(&self) -> Vec3 {
            self.0.record("position", 'r', bit3(self.0.position));
            self.0.position
        }
        fn rotation(&self) -> Quat {
            self.0.record(
                "rotation",
                'r',
                format!(
                    "{} {} {} {}",
                    bit(self.0.rotation[0]),
                    bit(self.0.rotation[1]),
                    bit(self.0.rotation[2]),
                    bit(self.0.rotation[3])
                ),
            );
            self.0.rotation
        }
        fn linear_velocity(&self) -> Vec3 {
            self.0.record("linear", 'r', bit3(self.0.linear));
            self.0.linear
        }
        fn angular_velocity(&self) -> Vec3 {
            self.0.record("angular", 'r', bit3(self.0.angular));
            self.0.angular
        }
        fn add_linear_velocity(&mut self, delta: Vec3) {
            self.0.record("add_linear_velocity", 'w', bit3(delta));
            self.0.linear = om::add(self.0.linear, delta);
        }
        fn add_angular_velocity(&mut self, delta: Vec3) {
            self.0.record("add_angular_velocity", 'w', bit3(delta));
            self.0.angular = om::add(self.0.angular, delta);
        }
        fn add_impulse(&mut self, impulse: Vec3) {
            self.0.record("add_impulse", 'w', bit3(impulse));
        }
        fn add_angular_impulse(&mut self, impulse: Vec3) {
            self.0.record("add_angular_impulse", 'w', bit3(impulse));
        }
        fn set_linear_velocity(&mut self, velocity: Vec3) {
            self.0.record("set_linear_velocity", 'w', bit3(velocity));
            self.0.linear = velocity;
            self.0.linear_writes.push(velocity);
        }
        fn set_angular_velocity(&mut self, velocity: Vec3) {
            self.0.record("set_angular_velocity", 'w', bit3(velocity));
            self.0.angular = velocity;
            self.0.angular_writes.push(velocity);
        }
        fn set_gravity_factor(&mut self, factor: f32) {
            self.0.record("set_gravity_factor", 'w', bit(factor));
            self.0.gravity_factor = factor;
            self.0.gravity_factor_writes.push(factor);
        }
    }

    #[test]
    fn a_force_is_the_velocity_change_it_makes_over_the_step() {
        let host = test_host();
        let mut body = TestBody::new();
        let mut provider = VehicleStepProvider::new(&host);
        provider.arm(1000.0, [200.0, 400.0, 500.0], false);
        assert!(provider.armed());

        let mut step = TestStepBody(&mut body);
        provider.on_step_start(&mut step, 0.02);
        // A force of 10 N over 0.02 s on 1000 kg: 0.0002 m/s.
        provider.add_force([10.0, 0.0, 0.0]);
        assert_eq!(provider.linear_velocity(), [0.0002, 0.0, 0.0]);
        // A torque of 500 Nm over 0.02 s about z on 500 kg m^2: 0.02 rad/s.
        provider.add_torque([0.0, 0.0, 500.0]);
        assert_eq!(provider.angular_velocity(), [0.0, 0.0, 0.02]);
        // The gravity factor reaches the engine at the moment it is set, and the
        // same factor twice is one write.
        provider.set_gravity_factor(0.25);
        provider.set_gravity_factor(0.25);
        provider.set_gravity_factor(0.5);

        provider.on_step_end(true);
        assert!(!provider.armed());
        // The body's reads wait for the step to end, so the provider no longer borrows
        // it: the gravity factor was one write per distinct value, and each velocity
        // was written back once.
        assert_eq!(body.gravity_factor_writes, [0.25, 0.5]);
        assert_eq!(body.linear, [0.0002, 0.0, 0.0]);
        assert_eq!(body.angular, [0.0, 0.0, 0.02]);
    }

    #[test]
    fn a_step_that_was_not_armed_does_nothing() {
        let host = test_host();
        let mut body = TestBody::new();
        let mut car = VehicleController::new(VehicleSettings::default(), 1.0, Rc::new(|| 0));
        car.process_type_change(2);
        let provider = VehicleStepProvider::new(&host);
        assert!(!provider.armed());
        let mut step = TestStepBody(&mut body);
        // Through the listener, as the engine calls it: the armed guard returns
        // before the read, the step or the write-back. Removing the guard runs
        // the controller over an unarmed provider and fails here.
        VehicleStepListener {
            controller: &mut car,
            provider,
        }
        .on_step(
            &mut step,
            StepInfo {
                delta_time: 0.02,
                is_first_step: true,
                is_last_step: true,
            },
        );
        assert!(body.linear_writes.is_empty());
        assert!(body.angular_writes.is_empty());
    }

    /// The engine's step listener composition: the armed check, the read, the
    /// controller's step over the provider's view, and the write-back and the
    /// last-step disarm, as one call.
    #[test]
    fn the_listener_runs_the_armed_step_and_disarms_on_the_last() {
        let host = test_host();
        let mut body = TestBody::new();
        let mut car = VehicleController::new(VehicleSettings::default(), 1.0, Rc::new(|| 0));
        car.process_type_change(2);
        // The motor set on the host's body acts from the next step.
        car.process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut body);
        let mut provider = VehicleStepProvider::new(&host);
        provider.arm(1000.0, [200.0, 400.0, 500.0], false);
        let mut listener = VehicleStepListener {
            controller: &mut car,
            provider,
        };
        let mut step = TestStepBody(&mut body);
        // The controller ran over the provider's view and its velocity change
        // was written back once; the last step disarms, and the guard the
        // unarmed test above drives is what makes the next step do nothing.
        listener.on_step(
            &mut step,
            StepInfo {
                delta_time: 0.02,
                is_first_step: false,
                is_last_step: true,
            },
        );
        assert!(!listener.provider.armed());
        assert_eq!(body.linear_writes.len(), 1);
        assert!(body.linear_writes[0][0] > 0.0);
    }

    /// The ordered reads and writes of one collision step on the provider path,
    /// as the C# `OnStep` runs them (VehicleStepProvider.cs 82-113): the four
    /// reads in its order — Position, LinearVelocity, AngularVelocity, then
    /// Rotation — the gravity share the controller sets during the step, and
    /// the `finally`'s write-back, the linear velocity first and the angular
    /// after. The provider path has no fixture case (the real `OnStep` needs
    /// the engine's native step body, whose stand-in would compare the port
    /// against a transcription of itself), so this log is what pins the order:
    /// reordering the reads in `on_step_start` or swapping the write-backs in
    /// `on_step_end` changes it and fails here.
    #[test]
    fn the_provider_reads_and_writes_back_in_the_pins_order() {
        let host = test_host();
        let mut body = TestBody::new();
        let mut car = VehicleController::new(VehicleSettings::default(), 1.0, Rc::new(|| 0));
        car.process_type_change(2);
        // Both motors set, so the controller changes both velocities and both
        // write-backs happen, in order.
        car.process_vector_param(P_LINEAR_MOTOR, [8.0, 0.0, 0.0], &mut body);
        car.process_vector_param(P_ANGULAR_MOTOR, [0.0, 0.0, 0.5], &mut body);
        let mut provider = VehicleStepProvider::new(&host);
        provider.arm(1000.0, [200.0, 400.0, 500.0], false);
        let mut listener = VehicleStepListener {
            controller: &mut car,
            provider,
        };
        let mut step = TestStepBody(&mut body);
        listener.on_step(
            &mut step,
            StepInfo {
                delta_time: 0.02,
                is_first_step: false,
                is_last_step: true,
            },
        );

        let events = body.events.borrow();
        assert_eq!(
            events.len(),
            7,
            "one collision step reads four, sets the gravity factor once and \
             writes back twice, and nothing else: {events:?}"
        );
        assert_eq!(
            &events[..4],
            [
                format!("position r {}", bit3(body.position)),
                "linear r 00000000 00000000 00000000".to_string(),
                "angular r 00000000 00000000 00000000".to_string(),
                "rotation r 00000000 00000000 00000000 3F800000".to_string(),
            ],
            "on_step_start reads the step body in the C# OnStep's order: \
             position, linear, angular, rotation"
        );
        assert_eq!(
            events[4], "set_gravity_factor w 3F800000",
            "the gravity share the controller sets during the step reaches the \
             engine at the moment it is made"
        );
        assert_eq!(
            events[5],
            format!("set_linear_velocity w {}", bit3(body.linear)),
            "the finally writes the linear velocity back, first"
        );
        assert_eq!(
            events[6],
            format!("set_angular_velocity w {}", bit3(body.angular)),
            "and the angular velocity after it"
        );
    }
}

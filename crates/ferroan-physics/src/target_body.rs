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
// Cite HalcyonBasicForces.cs 1-33 and BasicForcesStepProvider.cs 1-39.
// The full Halcyon terms are also in licenses/Halcyon.txt.
//
// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.Targets.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/BasicForcesStepProvider.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleSpring.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work. The Halcyon laws remain BSD-3-Clause.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! One physical body's move, hover and ground repel for a heartbeat.
//!
//! `JoltPrim.StepTargets` (`JoltPrim.Targets.cs` 182–321) decides whether a
//! controller acts and restores gravity when it lets go (`LetGo` 384–407).
//! `BasicForcesStepProvider.StepHalcyon` (247–317), `StepMoveToSpring`
//! (384–415) and `StepHoverSpring` (417–441) then run once per collision
//! slice. An InWorldz grab damps spin (`BasicForcesStepProvider.cs` 255–260,
//! `HalcyonBasicForces.GrabAngularKept` 68). The Second Life spring is
//! `VehicleSpring.MoveOver` (`VehicleSpring.cs` 69–81). The ground height is
//! an argument. An off-grid terrain sample is not read. This is not vehicle
//! hover.

use crate::targets::{self, HoverMeasure, STEP_SECONDS};

/// A move or hover request, applied before the heartbeat that should see it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TargetCommand {
    /// `PIDTarget`, `PIDTau` and `PIDActive`.
    Move {
        /// World target, metres.
        target: [f32; 3],
        /// Seconds. InWorldz ignores a tau at or under two Halcyon steps.
        tau: f32,
    },
    /// `PIDActive` false. Hover is left as it was.
    CancelMove,
    /// Ground hover or ground repel. The height is metres above the supplied ground.
    Hover {
        /// Metres above the ground, or the repel ceiling.
        height: f32,
        /// Seconds.
        tau: f32,
        /// Ground repel. InWorldz only.
        repel: bool,
    },
    /// The move is a drag, so InWorldz hover does not act.
    Grab,
    /// The drag ended. Hover can act again.
    Release,
    /// `PIDHoverActive` false. The move is left as it was.
    CancelHover,
    /// `[Jolt] BasicForcesBehaviour = SecondLife`.
    SecondLife,
    /// `[Jolt] BasicForcesBehaviour = InWorldz`.
    InWorldz,
    /// An InWorldz drag that starts from a script-set spin.
    SpinGrab {
        /// Angular velocity, radians per second, written before the heartbeat.
        angular: [f32; 3],
    },
}

/// Numbers the step reads and does not sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetSettings {
    /// Supplied ground, metres. Not a terrain sample.
    pub ground: f32,
    /// Water level, metres. Ground hover does not read it.
    pub water: f32,
    /// `(1 - buoyancy) * gravityModifier`, already clamped.
    pub script_gravity: f32,
    /// `[Jolt] BodyMaxLinearSpeed`.
    pub max_linear_speed: f32,
    /// The body's linear damping, per second.
    pub linear_damping: f32,
    /// What the hover measures.
    pub measure: HoverMeasure,
}

/// Pose at the start of a heartbeat or a collision slice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetPose {
    /// World position, metres.
    pub position: [f32; 3],
    /// Linear velocity, metres per second.
    pub velocity: [f32; 3],
    /// Angular velocity, radians per second.
    pub angular: [f32; 3],
    /// The backend reports the body active.
    pub awake: bool,
}

/// Writes applied before the next solver slice.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TargetWrite {
    /// Replace linear velocity when the controller changed it.
    pub velocity: Option<[f32; 3]>,
    /// Replace angular velocity when a grab damped it.
    pub angular: Option<[f32; 3]>,
    /// Replace the gravity factor.
    pub gravity: Option<f32>,
    /// Wake a body the controller is taking hold of, or has just released.
    pub wake: bool,
}

/// What the provider still has set after `StepTargets`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetFlags {
    /// The move acted.
    pub move_on: bool,
    /// The hover acted.
    pub hover: bool,
    /// The move was a drag.
    pub grab: bool,
    /// InWorldz laws, rather than the Second Life spring.
    pub inworldz: bool,
}

/// The Update-rate plan and the carry the slices keep.
#[derive(Clone, Debug)]
pub struct TargetDrive {
    inworldz: bool,
    move_on: bool,
    hover_on: bool,
    grab: bool,
    repel: bool,
    move_target: [f32; 3],
    move_tau: f32,
    hover_height: f32,
    hover_tau: f32,
    settings: TargetSettings,
    changed: bool,
    held: bool,
    last_was_move: bool,
    move_carry: [f32; 3],
    hover_carry: f32,
    applied: Option<f32>,
    armed: bool,
    plan_move: bool,
    plan_hover: bool,
    plan_grab: bool,
    plan_tau: f32,
    plan_hover_tau: f32,
    plan_repel: bool,
}

impl TargetDrive {
    /// InWorldz, nothing requested, gravity not yet written.
    #[must_use]
    pub fn new(settings: TargetSettings) -> Self {
        Self {
            inworldz: true,
            move_on: false,
            hover_on: false,
            grab: false,
            repel: false,
            move_target: [0.0; 3],
            move_tau: 0.0,
            hover_height: 0.0,
            hover_tau: 0.0,
            settings,
            changed: false,
            held: false,
            last_was_move: false,
            move_carry: [0.0; 3],
            hover_carry: 0.0,
            applied: None,
            armed: false,
            plan_move: false,
            plan_hover: false,
            plan_grab: false,
            plan_tau: 0.0,
            plan_hover_tau: 0.0,
            plan_repel: false,
        }
    }

    /// Store one script request. A non-finite number is refused and stored nothing.
    pub fn apply(&mut self, command: TargetCommand) -> bool {
        match command {
            TargetCommand::Move { target, tau } => {
                if !target.iter().all(|component| component.is_finite()) || !tau.is_finite() {
                    return false;
                }
                self.move_target = target;
                self.move_tau = tau;
                self.move_on = true;
            }
            TargetCommand::CancelMove => self.move_on = false,
            TargetCommand::Hover { height, tau, repel } => {
                if !height.is_finite() || !tau.is_finite() {
                    return false;
                }
                self.hover_height = height;
                self.hover_tau = tau;
                self.repel = repel;
                self.hover_on = true;
            }
            TargetCommand::Grab => {
                self.move_on = true;
                self.grab = true;
            }
            TargetCommand::Release => self.grab = false,
            TargetCommand::CancelHover => self.hover_on = false,
            TargetCommand::SecondLife => self.inworldz = false,
            TargetCommand::InWorldz => self.inworldz = true,
            TargetCommand::SpinGrab { angular } => {
                if !angular.iter().all(|component| component.is_finite()) {
                    return false;
                }
                self.move_on = true;
                self.grab = true;
            }
        }
        self.changed = true;
        true
    }

    /// Decide the plan for this heartbeat from the pose before its slices.
    pub fn prepare(&mut self, pose: TargetPose) -> TargetWrite {
        let mut write = TargetWrite::default();
        self.armed = false;
        self.plan_move = false;
        self.plan_hover = false;
        self.plan_grab = false;
        let changed = self.changed;
        self.changed = false;

        let (moving, hovering) = if self.inworldz {
            let moving = self.move_on && self.move_tau > STEP_SECONDS * 2.0;
            let hovering = self.hover_on
                && self.hover_tau >= STEP_SECONDS * 2.0
                && self.hover_height != 0.0
                && !self.grab;
            self.plan_grab = self.grab && moving;
            (moving, hovering)
        } else {
            let distance = sub(self.move_target, pose.position);
            let moving = self.move_on && self.move_tau > 0.0 && length(distance) < 65.0;
            let hovering =
                !moving && self.hover_on && self.hover_tau > 0.0 && self.hover_height != 0.0;
            (moving, hovering)
        };
        if !moving && !hovering {
            self.let_go(pose, &mut write);
            return write;
        }
        if !self.held || moving != self.last_was_move {
            self.reset_linear();
        }
        self.held = true;
        self.last_was_move = moving;

        let away = if moving {
            length(sub(pose.position, self.move_target))
        } else {
            (targets::height_above(
                self.settings.measure,
                pose.position[2],
                self.settings.ground,
                self.settings.water,
            ) - self.hover_height)
                .abs()
        };
        let tolerance = if self.inworldz { 0.05 } else { 0.005 };
        if !pose.awake && !changed && away < tolerance {
            return write;
        }
        if !pose.awake {
            write.wake = true;
            self.reset_linear();
        }
        self.plan_move = moving;
        self.plan_hover = hovering;
        self.plan_tau = if self.inworldz {
            self.move_tau
        } else {
            self.move_tau.max(2.0 / 45.0)
        };
        self.plan_hover_tau = if self.inworldz {
            self.hover_tau
        } else {
            self.hover_tau.max(2.0 / 45.0)
        };
        self.plan_repel = self.repel && self.inworldz;
        self.applied = None;
        self.armed = true;
        write
    }

    /// The provider is armed for this heartbeat's collision slices.
    #[must_use]
    pub fn armed(&self) -> bool {
        self.armed
    }

    /// Flags after [`Self::prepare`].
    #[must_use]
    pub fn flags(&self) -> TargetFlags {
        TargetFlags {
            move_on: self.plan_move,
            hover: self.plan_hover,
            grab: self.plan_grab,
            inworldz: self.inworldz,
        }
    }

    /// One collision slice. `step_seconds` is the heartbeat divided by the slice count.
    pub fn on_slice(&mut self, pose: TargetPose, step_seconds: f32) -> TargetWrite {
        let mut write = TargetWrite::default();
        if !self.armed || !step_seconds.is_finite() || step_seconds <= 0.0 {
            return write;
        }
        if self.inworldz {
            self.step_halcyon(pose, step_seconds, &mut write);
        } else if self.plan_move {
            self.step_move_spring(pose, step_seconds, &mut write);
        } else if self.plan_hover {
            self.step_hover_spring(pose, step_seconds, &mut write);
        }
        write
    }

    fn let_go(&mut self, pose: TargetPose, write: &mut TargetWrite) {
        if !self.held {
            return;
        }
        self.held = false;
        let carry = if self.last_was_move {
            self.move_carry
        } else {
            [0.0, 0.0, self.hover_carry]
        };
        write.gravity = Some(self.settings.script_gravity);
        if !is_zero(carry) {
            write.velocity = Some(add(pose.velocity, carry));
        }
        write.wake = true;
        self.reset_linear();
    }

    fn reset_linear(&mut self) {
        self.move_carry = [0.0; 3];
        self.hover_carry = 0.0;
    }

    fn set_gravity(&mut self, on: bool, write: &mut TargetWrite) {
        let factor = if on {
            self.settings.script_gravity
        } else {
            0.0
        };
        if self.applied == Some(factor) {
            return;
        }
        self.applied = Some(factor);
        write.gravity = Some(factor);
    }

    fn step_halcyon(&mut self, pose: TargetPose, step_seconds: f32, write: &mut TargetWrite) {
        let vel = pose.velocity;
        let mut dv = [0.0; 3];
        let mut gravity_on = true;
        if self.plan_grab && !is_zero(pose.angular) {
            // DoGrabTarget: keep `(1 - 0.9) ^ (h / 0.015)` of the spin. A zero spin is left alone.
            write.angular = Some(scale(pose.angular, grab_angular_kept(step_seconds)));
        }
        if self.plan_move {
            let distance = sub(self.move_target, pose.position);
            gravity_on = false;
            let tolerance = 0.05_f32;
            if length_squared(distance) <= tolerance * tolerance {
                if !is_zero(vel) {
                    dv = sub(dv, vel);
                } else {
                    dv = add(
                        dv,
                        targets::move_to_velocity(distance, self.plan_tau, step_seconds),
                    );
                }
            } else {
                dv = add(
                    dv,
                    sub(
                        targets::move_to_velocity(distance, self.plan_tau, step_seconds),
                        vel,
                    ),
                );
            }
        }
        if self.plan_hover {
            let above = targets::height_above(
                self.settings.measure,
                pose.position[2],
                self.settings.ground,
                self.settings.water,
            );
            let result = targets::hover(
                above,
                self.hover_height,
                self.plan_hover_tau,
                self.plan_repel,
                vel[2],
                step_seconds,
            );
            if result.acts {
                dv[2] += result.vertical_velocity - vel[2];
            }
            if result.gravity_off {
                gravity_on = false;
            }
        }
        if self.plan_move || self.plan_hover {
            self.set_gravity(gravity_on, write);
            if !is_zero(dv) {
                let mut velocity = add(vel, dv);
                let speed = length(velocity);
                if speed > self.settings.max_linear_speed {
                    velocity = scale(velocity, self.settings.max_linear_speed / speed);
                }
                write.velocity = Some(velocity);
            }
        }
    }

    fn step_move_spring(&mut self, pose: TargetPose, step_seconds: f32, write: &mut TargetWrite) {
        self.set_gravity(false, write);
        let error = sub(pose.position, self.move_target);
        let rate = add(pose.velocity, self.move_carry);
        let tau = self.plan_tau;
        let h = step_seconds;
        let step = f64::from(h);
        let (mx, cx) = move_over(
            f64::from(error[0]),
            f64::from(rate[0]),
            f64::from(tau),
            step,
        );
        let (my, cy) = move_over(
            f64::from(error[1]),
            f64::from(rate[1]),
            f64::from(tau),
            step,
        );
        let (mz, cz) = move_over(
            f64::from(error[2]),
            f64::from(rate[2]),
            f64::from(tau),
            step,
        );
        let spring_end = [(mx + cx) as f32, (my + cy) as f32, (mz + cz) as f32];
        let spring_move = [mx as f32, my as f32, mz as f32];
        let damp = damping_q(self.settings.linear_damping, h);
        let mut velocity = [
            spring_move[0] / damp,
            spring_move[1] / damp,
            spring_move[2] / damp,
        ];
        self.move_carry = [
            spring_end[0] - velocity[0] * damp,
            spring_end[1] - velocity[1] * damp,
            spring_end[2] - velocity[2] * damp,
        ];
        let speed = length(velocity);
        if speed > self.settings.max_linear_speed {
            velocity = scale(velocity, self.settings.max_linear_speed / speed);
            self.move_carry = [0.0; 3];
        }
        write.velocity = Some(velocity);
    }

    /// Second Life hover on level ground. The supplied ground does not rise, and
    /// script acceleration on this row is zero, so `StepHoverSpring` keeps the
    /// horizontal velocity and replaces Z.
    fn step_hover_spring(&mut self, pose: TargetPose, step_seconds: f32, write: &mut TargetWrite) {
        self.set_gravity(false, write);
        let target = self.settings.ground + self.hover_height;
        let error = f64::from(pose.position[2] - target);
        let rate = f64::from(pose.velocity[2] + self.hover_carry);
        let (move_z, carry_z) = move_over(
            error,
            rate,
            f64::from(self.plan_hover_tau),
            f64::from(step_seconds),
        );
        let damp = damping_q(self.settings.linear_damping, step_seconds);
        let mut vertical = (move_z as f32) / damp;
        self.hover_carry = (move_z + carry_z) as f32 - vertical * damp;
        if vertical.abs() > self.settings.max_linear_speed {
            vertical = vertical.copysign(self.settings.max_linear_speed);
            self.hover_carry = 0.0;
        }
        write.velocity = Some([pose.velocity[0], pose.velocity[1], vertical]);
    }
}

/// Halcyon takes this share of a dragged body's spin away in one 15 ms step
/// (`GrabAngularDamping`, `HalcyonBasicForces.cs` 64).
const GRAB_ANGULAR_DAMPING: f32 = 0.9;

/// Share of angular velocity an InWorldz grab keeps over one slice
/// (`GrabAngularKept`, `HalcyonBasicForces.cs` 68). `1 - 0.9` is not the `f32` literal `0.1`.
fn grab_angular_kept(step_seconds: f32) -> f32 {
    (1.0 - GRAB_ANGULAR_DAMPING).powf(step_seconds / STEP_SECONDS)
}

fn move_over(error: f64, rate: f64, tau: f64, step_seconds: f64) -> (f64, f64) {
    let frequency = 1.0 / tau;
    move_over_general(error, rate, frequency * frequency, frequency, step_seconds)
}

fn move_over_general(error: f64, rate: f64, stiffness: f64, drag: f64, step: f64) -> (f64, f64) {
    let (next, next_rate) = step_general(error, rate, stiffness, drag, step);
    let movement = (next - error) / step;
    (movement, next_rate - movement)
}

fn step_general(error: f64, rate: f64, stiffness: f64, drag: f64, step: f64) -> (f64, f64) {
    let decay = (-drag * step).exp();
    let discriminant = drag * drag - stiffness;
    if discriminant.abs() < 1.0e-12 * stiffness.max(1.0e-12) {
        let slope = rate + drag * error;
        return (
            decay * (error + slope * step),
            decay * (rate - drag * slope * step),
        );
    }
    if discriminant < 0.0 {
        let omega = (-discriminant).sqrt();
        let cosine = (omega * step).cos();
        let sine = (omega * step).sin();
        return (
            decay * (error * cosine + (rate + drag * error) / omega * sine),
            decay * (rate * cosine - (stiffness * error + drag * rate) / omega * sine),
        );
    }
    let omega = discriminant.sqrt();
    let cosine = (omega * step).cosh();
    let sine = (omega * step).sinh();
    (
        decay * (error * cosine + (rate + drag * error) / omega * sine),
        decay * (rate * cosine - (stiffness * error + drag * rate) / omega * sine),
    )
}

fn damping_q(damping: f32, step_seconds: f32) -> f32 {
    let mut keep = 1.0 - f64::from(damping.max(0.0) * step_seconds);
    if keep <= 0.0 {
        keep = 1.0;
    }
    keep as f32
}

fn add(left: [f32; 3], right: [f32; 3]) -> [f32; 3] {
    [left[0] + right[0], left[1] + right[1], left[2] + right[2]]
}

fn sub(left: [f32; 3], right: [f32; 3]) -> [f32; 3] {
    [left[0] - right[0], left[1] - right[1], left[2] - right[2]]
}

fn scale(value: [f32; 3], factor: f32) -> [f32; 3] {
    [value[0] * factor, value[1] * factor, value[2] * factor]
}

fn length_squared(value: [f32; 3]) -> f32 {
    value[0] * value[0] + value[1] * value[1] + value[2] * value[2]
}

fn length(value: [f32; 3]) -> f32 {
    length_squared(value).sqrt()
}

fn is_zero(value: [f32; 3]) -> bool {
    value[0] == 0.0 && value[1] == 0.0 && value[2] == 0.0
}

#[cfg(test)]
mod tests {
    use super::{TargetCommand, TargetSettings};
    use crate::targets::HoverMeasure;
    use crate::{FlagBody, Physics, PlacedBody};

    const MAX_PHASES: usize = 32;
    const MAX_STEPS: u32 = 96;
    const MAX_SLICES: u32 = 16;
    const MAX_SAMPLES: usize = 128;

    #[test]
    fn a_body_follows_the_pinned_target_trajectory() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/jolt-record/targets.txt"
        );
        let text = std::fs::read_to_string(path).expect("targets fixture");
        assert!(text.len() < 65_536, "targets fixture is too large");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("terrain not_off_grid\n"));
        assert!(text.contains("vehicle not_used\n"));
        assert!(text.contains("native stepped\n"));
        assert!(text.contains("hover_measure Ground\n"));
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() <= 1600, "targets fixture has too many lines");

        let heartbeat = hex1(word(&text, "heartbeat "));
        let collision_steps: u32 = word(&text, "collision_steps ").parse().expect("steps");
        assert!((1..=MAX_SLICES).contains(&collision_steps));
        let gravity = hex3(word(&text, "gravity "));
        let damping = hex1(word(&text, "linear_damping "));
        let max_linear = hex1(word(&text, "max_linear_speed "));
        let script_gravity = hex1(word(&text, "script_gravity "));
        let ground = hex1(word(&text, "ground "));
        let water = hex1(word(&text, "water "));
        let start = hex3(word(&text, "start "));
        let half = hex3(word(&text, "half "));
        let phases = phases_of(&lines);
        let samples = samples_of(&lines);
        let scripted: u32 = phases.iter().map(|phase| phase.steps).sum();
        assert_eq!(scripted as usize, samples.len());

        let ini = format!(
            "[Startup]\nphysics = Jolt\n[Jolt]\nGravity = {z}\nCollisionSteps = {collision_steps}\nPrimLinearDamping = {damping}\nPhysicsStepRate = 0\n",
            z = gravity[2],
        );
        let config = ferroan_config::Config::parse(&ini).expect("ini");
        let physics = Physics::start(&config, heartbeat).expect("physics");
        assert_eq!(
            physics.effective_rate(),
            0.0,
            "rate 0 is one step per heartbeat"
        );
        physics
            .create_placed(PlacedBody {
                flags: FlagBody {
                    physical: true,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: start,
                half,
            })
            .expect("insert");
        assert!(
            physics
                .arm_target(TargetSettings {
                    ground,
                    water,
                    script_gravity,
                    max_linear_speed: max_linear,
                    linear_damping: damping,
                    measure: HoverMeasure::Ground,
                })
                .expect("arm"),
            "arm"
        );
        let mut index = 0usize;
        let mut settle_target = None;
        for phase in &phases {
            if let Some(TargetCommand::Move { target, .. }) = phase.command {
                settle_target = Some(target);
            }
            for step in 0..phase.steps {
                if step == 0
                    && let Some(command) = phase.command
                {
                    assert!(
                        physics.command_target(command).expect("command"),
                        "apply {}",
                        phase.name
                    );
                }
                let stepped = physics.heartbeat(f64::from(heartbeat)).expect("heartbeat");
                assert_eq!(stepped.count, 1, "one backend step");
                let got = &physics.placed_views().expect("views")[0];
                let gravity_factor = physics.placed_gravity(0).expect("gravity").expect("factor");
                let flags = physics.target_flags().expect("flags");
                let want = &samples[index];
                assert_eq!(want.phase, phase.name, "sample {index} phase");
                assert_eq!(
                    got.position[0].to_bits(),
                    want.position[0].to_bits(),
                    "sample {index} x {} vs {}",
                    got.position[0],
                    want.position[0]
                );
                assert_eq!(
                    got.position[1].to_bits(),
                    want.position[1].to_bits(),
                    "sample {index} y {} vs {}",
                    got.position[1],
                    want.position[1]
                );
                assert_eq!(
                    got.position[2].to_bits(),
                    want.position[2].to_bits(),
                    "sample {index} z {} vs {}",
                    got.position[2],
                    want.position[2]
                );
                assert_eq!(
                    got.velocity[0].to_bits(),
                    want.velocity[0].to_bits(),
                    "sample {index} vx {} vs {}",
                    got.velocity[0],
                    want.velocity[0]
                );
                assert_eq!(
                    got.velocity[1].to_bits(),
                    want.velocity[1].to_bits(),
                    "sample {index} vy {} vs {}",
                    got.velocity[1],
                    want.velocity[1]
                );
                assert_eq!(
                    got.velocity[2].to_bits(),
                    want.velocity[2].to_bits(),
                    "sample {index} vz {} vs {}",
                    got.velocity[2],
                    want.velocity[2]
                );
                assert_eq!(
                    got.angular[0].to_bits(),
                    want.angular[0].to_bits(),
                    "sample {index} wx {} vs {}",
                    got.angular[0],
                    want.angular[0]
                );
                assert_eq!(
                    got.angular[1].to_bits(),
                    want.angular[1].to_bits(),
                    "sample {index} wy {} vs {}",
                    got.angular[1],
                    want.angular[1]
                );
                assert_eq!(
                    got.angular[2].to_bits(),
                    want.angular[2].to_bits(),
                    "sample {index} wz {} vs {}",
                    got.angular[2],
                    want.angular[2]
                );
                assert_eq!(
                    gravity_factor.to_bits(),
                    want.gravity.to_bits(),
                    "sample {index} gravity {gravity_factor} vs {}",
                    want.gravity
                );
                assert_eq!(flags.move_on, want.move_on, "sample {index} move");
                assert_eq!(flags.hover, want.hover, "sample {index} hover");
                assert_eq!(flags.grab, want.grab, "sample {index} grab");
                assert_eq!(flags.inworldz, want.inworldz, "sample {index} inworldz");
                index += 1;
            }
        }
        let last = samples.last().expect("last sample");
        let target = settle_target.expect("settle target");
        let speed = (last.velocity[0] * last.velocity[0]
            + last.velocity[1] * last.velocity[1]
            + last.velocity[2] * last.velocity[2])
            .sqrt();
        assert!(speed < 0.01, "settled speed {speed}");
        let dx = last.position[0] - target[0];
        let dy = last.position[1] - target[1];
        let dz = last.position[2] - target[2];
        let away = (dx * dx + dy * dy + dz * dz).sqrt();
        assert!(away < 0.05, "settled distance {away}");
        let spin: Vec<&Sample> = samples
            .iter()
            .filter(|sample| sample.phase == "spin")
            .collect();
        assert!(spin.len() >= 2, "grab spin samples");
        assert_ne!(spin[0].angular[2], 0.0, "grab starts with spin");
        let first_spin = spin[0].angular[2].abs();
        let later_spin = spin[spin.len() - 1].angular[2].abs();
        assert!(later_spin < first_spin, "grab damps spin");
        drop(physics);
    }

    struct Phase {
        name: &'static str,
        steps: u32,
        command: Option<TargetCommand>,
    }

    struct Sample {
        phase: String,
        position: [f32; 3],
        velocity: [f32; 3],
        angular: [f32; 3],
        gravity: f32,
        move_on: bool,
        hover: bool,
        grab: bool,
        inworldz: bool,
    }

    fn phases_of(lines: &[&str]) -> Vec<Phase> {
        let mut phases = Vec::new();
        for line in lines {
            let Some(rest) = line.strip_prefix("phase ") else {
                continue;
            };
            let (body, steps) = rest
                .rsplit_once(" steps ")
                .unwrap_or_else(|| panic!("phase {line}"));
            let steps: u32 = steps.parse().expect("phase steps");
            assert!((1..=MAX_STEPS).contains(&steps), "phase steps {steps}");
            let (name, command) = command_of(body);
            phases.push(Phase {
                name,
                steps,
                command,
            });
            assert!(phases.len() <= MAX_PHASES, "too many phases");
        }
        assert!(!phases.is_empty());
        phases
    }

    fn command_of(body: &str) -> (&'static str, Option<TargetCommand>) {
        if body == "wake" {
            return ("wake", None);
        }
        if body == "cancel" {
            return ("cancel", Some(TargetCommand::CancelMove));
        }
        if body == "grab" {
            return ("grab", Some(TargetCommand::Grab));
        }
        if body == "release" {
            return ("release", Some(TargetCommand::Release));
        }
        if body == "cancel-hover" {
            return ("cancel-hover", Some(TargetCommand::CancelHover));
        }
        if body == "mode InWorldz" {
            return ("mode", Some(TargetCommand::InWorldz));
        }
        if let Some(rest) = body.strip_prefix("spin ") {
            return (
                "spin",
                Some(TargetCommand::SpinGrab {
                    angular: hex3(rest),
                }),
            );
        }
        if let Some(rest) = body.strip_prefix("move ") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            assert_eq!(parts.len(), 5);
            assert_eq!(parts[3], "tau");
            return (
                "move",
                Some(TargetCommand::Move {
                    target: [hex1(parts[0]), hex1(parts[1]), hex1(parts[2])],
                    tau: hex1(parts[4]),
                }),
            );
        }
        if let Some(rest) = body.strip_prefix("hover ") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            assert_eq!(parts.len(), 5);
            assert_eq!(parts[1], "tau");
            assert_eq!(parts[3], "repel");
            return (
                "hover",
                Some(TargetCommand::Hover {
                    height: hex1(parts[0]),
                    tau: hex1(parts[2]),
                    repel: parts[4] == "1",
                }),
            );
        }
        if body == "mode SecondLife" {
            return ("mode", Some(TargetCommand::SecondLife));
        }
        panic!("unknown phase {body}");
    }

    fn samples_of(lines: &[&str]) -> Vec<Sample> {
        let mut samples = Vec::new();
        let mut index = 0usize;
        while index < lines.len() {
            let Some(rest) = lines[index].strip_prefix("sample ") else {
                index += 1;
                continue;
            };
            let phase = rest
                .split_once(" phase ")
                .unwrap_or_else(|| panic!("sample {}", lines[index]))
                .1
                .to_string();
            let position = hex3(field(lines[index + 1], "position "));
            let velocity = hex3(field(lines[index + 2], "velocity "));
            let angular = hex3(field(lines[index + 3], "angular "));
            let gravity = hex1(field(lines[index + 4], "gravity "));
            let move_on = field(lines[index + 5], "move ") == "1";
            let hover = field(lines[index + 6], "hover ") == "1";
            let grab = field(lines[index + 7], "grab ") == "1";
            let inworldz = field(lines[index + 8], "inworldz ") == "1";
            samples.push(Sample {
                phase,
                position,
                velocity,
                angular,
                gravity,
                move_on,
                hover,
                grab,
                inworldz,
            });
            assert!(samples.len() <= MAX_SAMPLES, "too many samples");
            index += 9;
        }
        samples
    }

    fn field<'a>(line: &'a str, name: &str) -> &'a str {
        line.strip_prefix(name)
            .unwrap_or_else(|| panic!("missing {name} in {line}"))
    }

    fn word<'a>(text: &'a str, name: &str) -> &'a str {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    }

    fn hex1(text: &str) -> f32 {
        assert_eq!(text.len(), 8, "hex {text}");
        let bits = u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("hex {text}"));
        f32::from_bits(bits)
    }

    fn hex3(text: &str) -> [f32; 3] {
        let parts: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(parts.len(), 3);
        [hex1(parts[0]), hex1(parts[1]), hex1(parts[2])]
    }
}

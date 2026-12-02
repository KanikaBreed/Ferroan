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
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs (TerrainHeightAt 197-209)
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
//! `VehicleSpring.MoveOver` (`VehicleSpring.cs` 69–81). A flat span keeps one
//! ground height. A course span samples `TerrainHeightAt` at the current
//! position and at the position the slice will reach. Script acceleration on
//! this row is zero, so the hover divides `(rise + move)` by the damping.
//! This is not vehicle hover.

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
    /// Ground hover or ground repel. The height is metres above the measured surface.
    Hover {
        /// Metres above the surface, or the repel ceiling.
        height: f32,
        /// Seconds.
        tau: f32,
        /// Ground repel. InWorldz only.
        repel: bool,
        /// Water level for a water hover. Absent keeps the armed surface.
        water: Option<f32>,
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

/// Where a ground hover reads its surface.
///
/// `Flat` is one stored height, so a projected sample does not rise.
/// `Course` is the harness ramp, bilinear-sampled the way
/// `JoltScene.TerrainHeightAt` reads the field `SetTerrain` cooked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroundSpan {
    /// `TargetSettings.ground` at every position.
    Flat,
    /// Level ground, then a rise from `bottom_y` to `top_y`.
    ///
    /// `slope_tan` is `tan(degrees * π / 180)` in the bits the pin computed.
    /// `side` is the region width in metres. The cooked field is `side + 1`
    /// samples and the last row repeats. A side outside `2..=4096` samples as
    /// `level`.
    Course {
        /// Height off the ramp, metres.
        level: f32,
        /// Ramp starts at this Y, metres.
        bottom_y: f32,
        /// Ramp ends at this Y, metres. Past it the height stays.
        top_y: f32,
        /// Rise per metre of Y, from the pin's `MathF.Tan`.
        slope_tan: f32,
        /// Region side, metres. The harness course is 256.
        side: u32,
    },
}

/// Numbers the step reads. A flat span does not sample terrain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetSettings {
    /// Supplied ground, metres. A flat span uses this everywhere.
    pub ground: f32,
    /// Which surface the hover spring samples. Flat is the stored ground.
    pub span: GroundSpan,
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
    /// Volume detect may hover below the ground. A solid prim may not.
    pub volume_detect: bool,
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
    /// `JoltScene._targeted` (`JoltScene.cs` 2604–2636). `StepTargets` runs
    /// only while this is set, and that is the only write of the plan flag.
    targeted: bool,
    /// `BasicForcesStepProvider.InWorldz`, copied from the mode when
    /// `StepTargets` runs (`JoltPrim.Targets.cs` 187), not when it is skipped.
    reported_inworldz: bool,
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
            targeted: false,
            reported_inworldz: true,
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
            TargetCommand::Hover {
                height,
                tau,
                repel,
                water,
            } => {
                if !height.is_finite()
                    || !tau.is_finite()
                    || water.is_some_and(|level| !level.is_finite())
                {
                    return false;
                }
                self.hover_height = height;
                self.hover_tau = tau;
                self.repel = repel;
                self.hover_on = true;
                if let Some(level) = water {
                    self.settings.measure = HoverMeasure::Water;
                    self.settings.water = level;
                }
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
        // PIDActive, PIDHoverActive and Grabbed add the prim (`JoltPrim.Targets.cs`
        // 116 and 171, `JoltPrim.cs` 1841). A mode change does not.
        if matches!(
            command,
            TargetCommand::Move { .. }
                | TargetCommand::Hover { .. }
                | TargetCommand::Grab
                | TargetCommand::Release
                | TargetCommand::SpinGrab { .. }
        ) {
            self.targeted = true;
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
        if self.targeted {
            self.reported_inworldz = self.inworldz;
        }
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
            // `PrepareLinearTargets` returns `move || hover` here, and the scene
            // drops the prim when that is false (`JoltScene.cs` 2635–2636).
            if !self.move_on && !self.hover_on {
                self.targeted = false;
            }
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
                ground_at(&self.settings, pose.position[0], pose.position[1]),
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
            inworldz: self.reported_inworldz,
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
                ground_at(&self.settings, pose.position[0], pose.position[1]),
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

    /// Second Life hover. Script acceleration on this row is zero, so
    /// `StepHoverSpring` keeps the horizontal velocity and replaces Z.
    ///
    /// The surface is the hover type (`HoverTargetAt`) at this position and at
    /// the position one slice ahead. A flat span makes those heights equal, so
    /// the rise is zero. Script acceleration is zero on this row, so the
    /// damping divides the whole sum, as `StepHoverSpring` does when `az` is 0.
    fn step_hover_spring(&mut self, pose: TargetPose, step_seconds: f32, write: &mut TargetWrite) {
        self.set_gravity(false, write);
        let target_now = hover_target(
            &self.settings,
            pose.position[0],
            pose.position[1],
            self.hover_height,
        );
        let ahead_x = pose.position[0] + pose.velocity[0] * step_seconds;
        let ahead_y = pose.position[1] + pose.velocity[1] * step_seconds;
        let target_next = hover_target(&self.settings, ahead_x, ahead_y, self.hover_height);
        let rise = (target_next - target_now) / step_seconds;
        let error = f64::from(pose.position[2] - target_now);
        let rate = f64::from(pose.velocity[2] + self.hover_carry - rise);
        let (move_z, carry_z) = move_over(
            error,
            rate,
            f64::from(self.plan_hover_tau),
            f64::from(step_seconds),
        );
        let damp = damping_q(self.settings.linear_damping, step_seconds);
        let mut vertical = (rise + (move_z as f32)) / damp;
        self.hover_carry = (move_z + carry_z) as f32 + rise - vertical * damp;
        if vertical.abs() > self.settings.max_linear_speed {
            // Magnitude from the cap, sign from the requested velocity.
            vertical = self.settings.max_linear_speed.copysign(vertical);
            self.hover_carry = 0.0;
        }
        write.velocity = Some([pose.velocity[0], pose.velocity[1], vertical]);
    }
}

/// Height the Second Life spring holds, at one horizontal position.
///
/// `HoverTargetAt`: water, ground, the higher of the two, or the region's zero,
/// plus the hover height. A solid prim does not go below the ground.
fn hover_target(settings: &TargetSettings, x: f32, y: f32, height: f32) -> f32 {
    let ground = ground_at(settings, x, y);
    let base = match settings.measure {
        HoverMeasure::GroundAndWater => ground.max(settings.water),
        HoverMeasure::Water => settings.water,
        HoverMeasure::Absolute => 0.0,
        HoverMeasure::Ground => ground,
    };
    let target = base + height;
    if !settings.volume_detect && target < ground {
        ground
    } else {
        target
    }
}

/// Ground at one region position. A flat span ignores the coordinates.
fn ground_at(settings: &TargetSettings, x: f32, y: f32) -> f32 {
    match settings.span {
        GroundSpan::Flat => settings.ground,
        GroundSpan::Course {
            level,
            bottom_y,
            top_y,
            slope_tan,
            side,
        } => terrain_height_at(x, y, side, level, bottom_y, top_y, slope_tan),
    }
}

/// `JoltScene.TerrainHeightAt` over the harness course field.
///
/// The cooked side is `side + 1`. A side outside `2..=4096` returns `level`
/// and does not build the field.
fn terrain_height_at(
    x: f32,
    y: f32,
    side: u32,
    level: f32,
    bottom_y: f32,
    top_y: f32,
    slope_tan: f32,
) -> f32 {
    if !(2..=4096).contains(&side) {
        return level;
    }
    let m = side + 1;
    let edge = m as f32 - 1.001;
    let x = if x.is_finite() {
        x.clamp(0.0, edge)
    } else {
        0.0
    };
    let y = if y.is_finite() {
        y.clamp(0.0, edge)
    } else {
        0.0
    };
    let x0 = x as i32;
    let y0 = y as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let sample = |_ix: i32, iy: i32| -> f32 {
        let sy = iy.clamp(0, side as i32 - 1);
        course_height(sy as f32, level, bottom_y, top_y, slope_tan)
    };
    let h00 = sample(x0, y0);
    let h10 = sample(x0 + 1, y0);
    let h01 = sample(x0, y0 + 1);
    let h11 = sample(x0 + 1, y0 + 1);
    h00 * (1.0 - fx) * (1.0 - fy) + h10 * fx * (1.0 - fy) + h01 * (1.0 - fx) * fy + h11 * fx * fy
}

/// One integer sample of the harness course (`Course.HeightAt`).
fn course_height(y: f32, level: f32, bottom_y: f32, top_y: f32, slope_tan: f32) -> f32 {
    if y <= bottom_y {
        return level;
    }
    level + (y.min(top_y) - bottom_y) * slope_tan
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

    fn settings(measure: HoverMeasure, cap: f32) -> TargetSettings {
        TargetSettings {
            ground: 10.0,
            span: super::GroundSpan::Flat,
            water: 30.0,
            script_gravity: 1.0,
            max_linear_speed: cap,
            linear_damping: 0.0,
            measure,
            volume_detect: false,
        }
    }

    #[test]
    fn water_above_ground_is_the_hover_surface() {
        let water = settings(HoverMeasure::Water, 500.0);
        // Ground 10, water 30, height 2. The centre is held at 32.
        assert_eq!(super::hover_target(&water, 128.0, 128.0, 2.0), 32.0);
        let ahead = super::hover_target(&water, 128.0 + 1.0, 128.0, 2.0);
        assert_eq!(ahead, 32.0, "flat water does not rise");
        let ground = settings(HoverMeasure::Ground, 500.0);
        assert_eq!(super::hover_target(&ground, 0.0, 0.0, -5.0), 10.0);
        let mut volume = ground;
        volume.volume_detect = true;
        assert_eq!(super::hover_target(&volume, 0.0, 0.0, -5.0), 5.0);
    }

    #[test]
    fn a_moving_ground_hover_samples_two_heights() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/jolt-record/hover-ground.txt"
        );
        let text = std::fs::read_to_string(path).expect("hover-ground fixture");
        assert!(text.len() < 8_192, "hover-ground fixture is too large");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("scenario hover-ground\n"));
        let now = hex1(word(&text, "ground_now "));
        let next = hex1(word(&text, "ground_next "));
        assert_ne!(
            now.to_bits(),
            next.to_bits(),
            "the two surfaces are the same height"
        );
        let side: u32 = word(&text, "side ").parse().expect("side");
        assert!(
            (2..=4096).contains(&side),
            "hover-ground side {side} is outside the region edge"
        );
        let collision_steps: u32 = word(&text, "collision_steps ").parse().expect("steps");
        assert_eq!(collision_steps, 1);
        let level = hex1(word(&text, "level "));
        let bottom_y = hex1(word(&text, "bottom_y "));
        let top_y = hex1(word(&text, "top_y "));
        let slope_tan = hex1(word(&text, "slope_tan "));
        let start = hex3(word(&text, "start "));
        let velocity = hex3(word(&text, "velocity "));
        let half = hex3(word(&text, "half "));
        assert_eq!(half[0].to_bits(), 0.5f32.to_bits());
        assert_eq!(half[1].to_bits(), 0.5f32.to_bits());
        assert_eq!(half[2].to_bits(), 0.5f32.to_bits());
        let heartbeat = hex1(word(&text, "heartbeat "));
        let gravity = hex3(word(&text, "gravity "));
        let damping = hex1(word(&text, "linear_damping "));
        let max_linear = hex1(word(&text, "max_linear_speed "));
        let script_gravity = hex1(word(&text, "script_gravity "));
        let water = hex1(word(&text, "water "));
        let hover_height = hex1(word(&text, "hover_height "));
        let hover_tau = hex1(word(&text, "hover_tau "));
        let settings = super::TargetSettings {
            ground: now,
            span: super::GroundSpan::Course {
                level,
                bottom_y,
                top_y,
                slope_tan,
                side,
            },
            water,
            script_gravity,
            max_linear_speed: max_linear,
            linear_damping: damping,
            measure: HoverMeasure::Ground,
            volume_detect: false,
        };
        let slice = heartbeat / collision_steps as f32;
        let sampled_now = super::ground_at(&settings, start[0], start[1]);
        let ahead_x = start[0] + velocity[0] * slice;
        let ahead_y = start[1] + velocity[1] * slice;
        let sampled_next = super::ground_at(&settings, ahead_x, ahead_y);
        assert_eq!(
            sampled_now.to_bits(),
            now.to_bits(),
            "ground now {sampled_now} vs {now}"
        );
        assert_eq!(
            sampled_next.to_bits(),
            next.to_bits(),
            "ground next {sampled_next} vs {next}"
        );

        let _guard = crate::thread::OwnerGuard::enter();
        let mut owner =
            crate::body_flags::StepOwner::new(gravity, damping, heartbeat, collision_steps, 64);
        owner.insert(placed(start, true, false)).expect("box");
        assert!(owner.set_linear_velocity(0, velocity));
        assert!(owner.arm_at(0, settings));
        assert!(owner.command_at(0, TargetCommand::SecondLife));
        assert!(owner.command_at(
            0,
            TargetCommand::Hover {
                height: hover_height,
                tau: hover_tau,
                repel: false,
                water: None,
            },
        ));
        let mut pairs = std::collections::BTreeSet::new();
        owner.drive_scene(heartbeat, &mut pairs);
        let got = &owner.views()[0];
        let want_position = hex3(word(&text, "sample_position "));
        let want_velocity = hex3(word(&text, "sample_velocity "));
        let want_angular = hex3(word(&text, "sample_angular "));
        let want_gravity = hex1(word(&text, "sample_gravity "));
        assert_eq!(got.position[0].to_bits(), want_position[0].to_bits());
        assert_eq!(got.position[1].to_bits(), want_position[1].to_bits());
        assert_eq!(got.position[2].to_bits(), want_position[2].to_bits());
        assert_eq!(got.velocity[0].to_bits(), want_velocity[0].to_bits());
        assert_eq!(got.velocity[1].to_bits(), want_velocity[1].to_bits());
        assert_eq!(
            got.velocity[2].to_bits(),
            want_velocity[2].to_bits(),
            "vz {} vs {}",
            got.velocity[2],
            want_velocity[2]
        );
        assert_eq!(got.angular[0].to_bits(), want_angular[0].to_bits());
        assert_eq!(got.angular[1].to_bits(), want_angular[1].to_bits());
        assert_eq!(got.angular[2].to_bits(), want_angular[2].to_bits());
        let factor = owner.gravity_factor(0).expect("gravity factor");
        assert_eq!(factor.to_bits(), want_gravity.to_bits());
    }

    #[test]
    fn hover_speed_cap_keeps_ascent_and_descent() {
        let down = capped_vertical(40.0, 2.0);
        let up = capped_vertical(10.0, 40.0);
        assert!(down < 0.0, "descent {down}");
        assert!(up > 0.0, "ascent {up}");
        assert_eq!(
            down.abs().to_bits(),
            0.25f32.to_bits(),
            "capped descent {down}"
        );
        assert_eq!(up.to_bits(), 0.25f32.to_bits(), "capped ascent {up}");
    }

    fn capped_vertical(z: f32, height: f32) -> f32 {
        let mut drive = super::TargetDrive::new(settings(HoverMeasure::Ground, 0.25));
        assert!(drive.apply(TargetCommand::SecondLife));
        assert!(drive.apply(TargetCommand::Hover {
            height,
            tau: 0.2,
            repel: false,
            water: None,
        }));
        let pose = super::TargetPose {
            position: [128.0, 128.0, z],
            velocity: [0.0; 3],
            angular: [0.0; 3],
            awake: true,
        };
        let _prepared = drive.prepare(pose);
        assert!(drive.armed(), "hover is armed");
        drive.on_slice(pose, 0.015).velocity.expect("velocity")[2]
    }

    fn placed(position: [f32; 3], physical: bool, volume_detect: bool) -> PlacedBody {
        PlacedBody {
            flags: FlagBody {
                physical,
                phantom: false,
                volume_detect,
                selected: false,
                kinematic: false,
            },
            position,
            half: [0.5, 0.5, 0.5],
        }
    }

    fn start_physics(rate: &str) -> Physics {
        let ini = format!(
            "[Startup]\nphysics = Jolt\n[Jolt]\nGravity = -9.8\nCollisionSteps = 1\nPhysicsStepRate = {rate}\n"
        );
        let config = ferroan_config::Config::parse(&ini).expect("ini");
        Physics::start(&config, 1.0 / 45.0).expect("physics")
    }

    #[test]
    fn a_move_addresses_one_body_and_dies_with_it() {
        let physics = start_physics("0");
        physics
            .create_placed(placed([128.0, 128.0, 40.0], true, false))
            .expect("first");
        physics
            .create_placed(placed([140.0, 128.0, 40.0], true, false))
            .expect("second");
        assert!(
            physics
                .arm_target(1, settings(HoverMeasure::Ground, 500.0))
                .expect("arm")
        );
        assert!(
            !physics
                .arm_target(4, settings(HoverMeasure::Ground, 500.0))
                .expect("missing"),
            "a missing body is not armed"
        );
        assert!(
            physics
                .command_target(
                    1,
                    TargetCommand::Move {
                        target: [160.0, 128.0, 40.0],
                        tau: 0.5,
                    },
                )
                .expect("command")
        );
        let step = physics.heartbeat(1.0 / 45.0).expect("heartbeat");
        assert_eq!(step.count, 1);
        let views = physics.placed_views().expect("views");
        assert_eq!(views[0].velocity[0], 0.0, "the other body is not driven");
        assert!(
            views[1].velocity[0] > 1.0,
            "the addressed body moves, vx {}",
            views[1].velocity[0]
        );
        assert!(physics.remove_body().expect("remove").changed);
        physics
            .create_placed(placed([140.0, 128.0, 40.0], true, false))
            .expect("replacement");
        let _ = physics
            .heartbeat(1.0 / 45.0)
            .expect("replacement heartbeat");
        let replaced = physics.placed_views().expect("views");
        assert_eq!(
            replaced[1].velocity[0], 0.0,
            "the replacement does not inherit the move"
        );
        drop(physics);
    }

    #[test]
    fn removing_the_only_moving_body_does_not_drive_the_replacement() {
        let physics = start_physics("0");
        physics
            .create_placed(placed([128.0, 128.0, 40.0], true, false))
            .expect("box");
        assert!(
            physics
                .arm_target(0, settings(HoverMeasure::Ground, 500.0))
                .expect("arm")
        );
        assert!(
            physics
                .command_target(
                    0,
                    TargetCommand::Move {
                        target: [160.0, 128.0, 40.0],
                        tau: 0.5,
                    },
                )
                .expect("command")
        );
        let _ = physics.heartbeat(1.0 / 45.0).expect("move");
        assert!(physics.remove_body().expect("remove").changed);
        physics
            .create_placed(placed([128.0, 128.0, 40.0], true, false))
            .expect("replacement");
        let _ = physics.heartbeat(1.0 / 45.0).expect("next");
        let view = physics.placed_views().expect("views");
        assert_eq!(view.len(), 1);
        assert_eq!(
            view[0].velocity[0], 0.0,
            "replacement vx {}",
            view[0].velocity[0]
        );
        drop(physics);
    }

    #[test]
    fn an_idle_target_keeps_a_sensor_pair_for_the_heartbeat() {
        let bare = crossing_score(false);
        let idle = crossing_score(true);
        assert_eq!(bare, 1.0, "ordinary heartbeat scores the crossing");
        assert_eq!(idle, bare, "an idle target scores the same crossing");
    }

    fn crossing_score(idle_target: bool) -> f32 {
        let _guard = crate::thread::OwnerGuard::enter();
        let mut owner = crate::body_flags::StepOwner::new([0.0, 0.0, -9.8], 0.0, 1.0 / 45.0, 1, 64);
        owner
            .insert(placed([128.0, 128.0, 20.0], false, true))
            .expect("sensor");
        owner
            .insert(placed([128.0, 128.0, 21.2], true, false))
            .expect("box");
        assert!(owner.set_linear_velocity(1, [0.0, 0.0, -8.0]));
        if idle_target {
            assert!(owner.arm_at(1, settings(HoverMeasure::Ground, 500.0)));
            let mut pairs = std::collections::BTreeSet::new();
            for _ in 0..15 {
                owner.drive_scene(1.0 / 45.0, &mut pairs);
            }
            owner.publish_scores(&pairs);
        } else {
            owner.simulate(15, 1.0 / 45.0);
        }
        owner.views()[0].score
    }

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
                .arm_target(
                    0,
                    TargetSettings {
                        ground,
                        span: super::GroundSpan::Flat,
                        water,
                        script_gravity,
                        max_linear_speed: max_linear,
                        linear_damping: damping,
                        measure: HoverMeasure::Ground,
                        volume_detect: false,
                    },
                )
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
                        physics.command_target(0, command).expect("command"),
                        "apply {}",
                        phase.name
                    );
                }
                let stepped = physics.heartbeat(f64::from(heartbeat)).expect("heartbeat");
                assert_eq!(stepped.count, 1, "one backend step");
                let got = &physics.placed_views().expect("views")[0];
                let gravity_factor = physics.placed_gravity(0).expect("gravity").expect("factor");
                let flags = physics.target_flags(0).expect("flags");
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
        let last = samples
            .iter()
            .rev()
            .find(|sample| sample.phase == "move")
            .expect("settled move");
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
            assert!(parts.len() == 5 || parts.len() == 7, "hover {body}");
            assert_eq!(parts[1], "tau");
            assert_eq!(parts[3], "repel");
            let water = if parts.len() == 7 {
                assert_eq!(parts[5], "water");
                Some(hex1(parts[6]))
            } else {
                None
            };
            return (
                "hover",
                Some(TargetCommand::Hover {
                    height: hex1(parts[0]),
                    tau: hex1(parts[2]),
                    repel: parts[4] == "1",
                    water,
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

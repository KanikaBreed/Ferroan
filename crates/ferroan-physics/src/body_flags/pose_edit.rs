// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported from Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs,
// JoltPrim.Kinematic.cs, JoltPrim.AngularTarget.cs, JoltScene.cs and NonFiniteGuard.cs, KanikaBreed/OpenSim-Tranquillity
// at 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
//
// Kinematic angular motion follows Jolt/Math/Quat.inl and Jolt/Physics/Body/Body.cpp
// at Jolt Physics e77f175595e64cb44218cc9d9d56fc365ad0e36a.
// Copyright 2021 Jorrit Rouwe
//
// Permission is hereby granted, free of charge, to any person obtaining a copy of this
// software and associated documentation files (the "Software"), to deal in the Software
// without restriction, including without limitation the rights to use, copy, modify, merge,
// publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons
// to whom the Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all copies or
// substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
// INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
// PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
// FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
// OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.
// SPDX-License-Identifier: MPL-2.0 AND MIT

use super::{BodyLayer, Live, ResizeReply, StepOwner};

#[derive(Clone, Copy, Debug)]
pub(super) struct SupportMove {
    pub(super) target: [f32; 3],
    pub(super) rotation: [f32; 4],
    from: [f32; 3],
    from_rotation: [f32; 4],
    duration: f32,
    elapsed: f32,
    quiet: f64,
    settled: bool,
}

fn dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

// Pin9 AngleBetween compares the supplied components before deciding whether
// the jump exceeds a quarter turn (JoltPrim.AngularTarget.cs 251–255).
fn jump_angle(a: [f32; 4], b: [f32; 4]) -> bool {
    2.0 * dot(a, b).abs().min(1.0).acos() > std::f32::consts::FRAC_PI_2
}

// MoveKinematic derives spin from target * conjugate(current). Preserve the
// parts of that delta used by Jolt 5.6 Quat::GetAngularVelocity, then give the
// solver a unit target. Wide intermediates also cover finite, very large edits.
fn kinematic_rotation(current: [f32; 4], target: [f32; 4]) -> [f32; 4] {
    if (dot(target, target) - 1.0).abs() <= 1.0e-6 {
        return target;
    }
    let [x, y, z, w] = target.map(f64::from);
    let [a, b, c, d] = current.map(f64::from);
    let scalar = x * a + y * b + z * c + w * d;
    let axis = [
        d * x - w * a - y * c + z * b,
        d * y - w * b - z * a + x * c,
        d * z - w * c - x * b + y * a,
    ]
    .map(|v| v * scalar.signum());
    let length_sq = axis.iter().map(|v| v * v).sum::<f64>();
    let (xyz, w) = if length_sq < 4.0e-4 {
        // Jolt uses twice the imaginary vector for very small rotations.
        (axis, (1.0 - length_sq).sqrt())
    } else {
        let w = scalar.abs().min(1.0);
        let scale = ((1.0 - w * w) / length_sq).sqrt();
        (axis.map(|v| v * scale), w)
    };
    crate::physical_limits::quaternion_mul(
        [xyz[0] as f32, xyz[1] as f32, xyz[2] as f32, w as f32],
        current,
    )
}

fn slerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let cos = dot(a, b);
    let sign = cos.signum();
    let cos = cos.abs().min(1.0);
    let (wa, wb) = if cos > 1.0 - 1.0e-6 {
        (1.0 - t, t)
    } else {
        let angle = cos.acos();
        (
            ((1.0 - t) * angle).sin() / angle.sin(),
            (t * angle).sin() / angle.sin(),
        )
    };
    std::array::from_fn(|i| wa * a[i] + sign * wb * b[i])
}

impl StepOwner {
    /// Set the actor position. A qualifying fixed support moves on the next heartbeat.
    pub fn set_position(&mut self, index: usize, position: [f32; 3]) -> ResizeReply {
        let Some(body) = self.bodies.get(index).copied() else {
            return self.missing_resize();
        };
        let rotation = body.view().actor_rotation;
        let applied = self.edit_pose(index, body, position, rotation);
        self.reply_at(index, applied)
            .unwrap_or_else(|| self.missing_resize())
    }

    /// Set the orientation and reevaluate the rotated physical size.
    pub fn set_rotation(&mut self, index: usize, rotation: [f32; 4]) -> ResizeReply {
        let Some(body) = self.bodies.get(index).copied() else {
            return self.missing_resize();
        };
        let applied = self.edit_pose(index, body, body.view().actor_position, rotation);
        if applied {
            self.apply_size_hold(self.link_root_of(index));
        }
        self.reply_at(index, applied)
            .unwrap_or_else(|| self.missing_resize())
    }

    fn edit_pose(
        &mut self,
        index: usize,
        body: Live,
        position: [f32; 3],
        actor_rotation: [f32; 4],
    ) -> bool {
        let norm = dot(actor_rotation, actor_rotation);
        if !position
            .iter()
            .chain(&actor_rotation)
            .all(|n| n.is_finite())
            || norm < 1.0e-8
        {
            return false;
        }
        let old = body.view();
        if old.actor_position == position && old.actor_rotation == actor_rotation {
            return true;
        }
        // The actor keeps the accepted bits. Only the quaternion sent to Jolt
        // must be unit length, even when a finite input's squared norm overflows.
        let rotation = if !norm.is_finite() {
            let max = actor_rotation.into_iter().map(f32::abs).fold(0.0, f32::max);
            let scaled = actor_rotation.map(|n| n / max);
            let length = dot(scaled, scaled).sqrt();
            scaled.map(|n| n / length)
        } else if (norm - 1.0).abs() > 1.0e-6 {
            actor_rotation.map(|n| n / norm.sqrt())
        } else {
            actor_rotation
        };
        if let Some(support) = self.bodies[index].support.as_mut() {
            support.target = position;
            support.rotation = rotation;
            support.from = body.position;
            support.from_rotation = body.rotation;
            support.elapsed = 0.0;
            support.quiet = 0.0;
            support.settled = false;
            self.bodies[index].actor_rotation = actor_rotation;
            return true;
        }
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        let distance = position
            .iter()
            .zip(body.position)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
            .sqrt();
        let carry = self.jolt.moved_prims_carry_riders
            && body.created.layer == BodyLayer::Static
            && !body.flags.kinematic
            && distance <= 4.0
            && !jump_angle(old.actor_rotation, actor_rotation)
            && !world
                .overlap_support(body.position, body.half, body.rotation, body.id, true, 16)
                .is_empty();
        if carry {
            let mut flags = body.flags;
            flags.kinematic = true;
            if !self.recreate(index, body, flags) {
                return false;
            }
            let gap = (distance / 3.0).max(self.heartbeat).min(0.25);
            self.bodies[index].support = Some(SupportMove {
                target: position,
                rotation,
                from: body.position,
                from_rotation: body.rotation,
                duration: if gap > 1.5 * self.heartbeat { gap } else { 0.0 },
                elapsed: 0.0,
                quiet: 0.0,
                settled: false,
            });
        } else {
            let wake = body.flags.physical && !body.flags.selected && !body.pending;
            if !self
                .world
                .as_mut()
                .is_some_and(|w| w.set_transform(body.id, position, rotation, wake))
            {
                return false;
            }
            self.bodies[index].position = position;
            self.bodies[index].rotation = rotation;
        }
        self.bodies[index].actor_rotation = actor_rotation;
        if !body.flags.physical {
            self.wake_near(body, body.position, body.rotation);
            self.wake_near(body, position, rotation);
        }
        true
    }

    fn wake_near(&mut self, support: Live, position: [f32; 3], rotation: [f32; 4]) {
        let Some(world) = self.world.as_mut() else {
            return;
        };
        let hits = world.overlap_support(
            position,
            support.half,
            rotation,
            support.id,
            false,
            self.bodies.len(),
        );
        for body in &self.bodies {
            if body.flags.physical
                && !body.flags.selected
                && !body.pending
                && hits.contains(&body.id)
            {
                world.activate(body.id);
            }
        }
    }

    pub(crate) fn step_supports(&mut self, seconds: f32) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        for index in 0..self.bodies.len() {
            let body = self.bodies[index];
            let Some(mut pose) = body.support else {
                continue;
            };
            let pending = pose.quiet == 0.0;
            pose.quiet += f64::from(seconds);
            let segment_active = !pose.settled && pose.elapsed < pose.duration;
            if !pending && !segment_active && pose.quiet > 0.5 {
                let mut fixed = body.flags;
                fixed.kinematic = false;
                let at = Live {
                    position: pose.target,
                    rotation: pose.rotation,
                    ..body
                };
                self.recreate(index, at, fixed);
                continue;
            }
            let Some(world) = self.world.as_mut() else {
                continue;
            };
            // The first fast move may coast for one heartbeat. After that, or
            // when a slower segment finishes, Pin9 snaps to the target and stops.
            let segment_complete = pose.duration > 0.0 && pose.elapsed >= pose.duration;
            let fast_complete = pose.duration == 0.0 && pose.elapsed >= 2.0 * seconds;
            let jump = pose.elapsed == 0.0
                && (jump_angle(body.rotation, body.actor_rotation)
                    || body
                        .position
                        .iter()
                        .zip(pose.target)
                        .map(|(a, b)| (a - b) * (a - b))
                        .sum::<f32>()
                        .sqrt()
                        > (40.0 * seconds).max(4.0));
            if !pose.settled && (segment_complete || fast_complete || jump) {
                world.set_transform(body.id, pose.target, pose.rotation, false);
                world.set_linear_velocity(body.id, [0.0; 3]);
                world.set_angular_velocity(body.id, [0.0; 3]);
                pose.settled = true;
            }
            if pose.settled {
                self.bodies[index].support = Some(pose);
                continue;
            }
            let (position, rotation) = if pose.duration > 0.0 && pose.elapsed < pose.duration {
                pose.elapsed += seconds;
                let t = (pose.elapsed / pose.duration).min(1.0);
                (
                    std::array::from_fn(|i| pose.from[i] * (1.0 - t) + pose.target[i] * t),
                    slerp(pose.from_rotation, body.actor_rotation, t),
                )
            } else {
                pose.elapsed += seconds;
                (
                    std::array::from_fn(|i| {
                        body.position[i] + ((pose.target[i] - body.position[i]) / seconds) * seconds
                    }),
                    body.actor_rotation,
                )
            };
            world.move_kinematic(
                body.id,
                position,
                kinematic_rotation(body.rotation, rotation),
                seconds,
            );
            self.bodies[index].support = Some(pose);
        }
    }
}

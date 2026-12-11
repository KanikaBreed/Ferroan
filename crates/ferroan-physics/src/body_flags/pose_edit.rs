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

// The constants of the repeated-set mechanism, `JoltPrim.Kinematic.cs` 52–71 and
// 214–217. `fixtures/jolt-record/keyframed.txt` reads every one of them back.
// `KinematicSetSlack` is not here: it widens the jump limit only while keyframed
// motion moves the prim, and Ferroan has no producer of that hint.
const JUMP_DISTANCE: f32 = 4.0;
const JUMP_SPEED: f32 = 40.0;
const SPEED_WINDOW: usize = 4;
const FOLLOW_BAND: f32 = 0.04;
const COAST_BEATS: u32 = 1;
const TRACK_GAP_BEATS: f32 = 1.5;
const MAX_GAP_SECONDS: f64 = 0.25;
const QUIET_SECONDS: f64 = 0.5;
const FIRST_SET_SPEED: f32 = 3.0;

/// One moving support: the pose its prim last took, and the state
/// `StepKinematic` (`JoltPrim.Kinematic.cs` 360–434) keeps between heartbeats.
#[derive(Clone, Copy, Debug)]
pub(super) struct SupportMove {
    /// The pose the prim last took (`_kinTarget`).
    pub(super) target: [f32; 3],
    /// Its orientation in body space (`_kinRotation`).
    pub(super) rotation: [f32; 4],
    /// A pose waits for the next heartbeat (`_kinPending`).
    pending: bool,
    /// The body was moved towards a pose, and not put at one (`_kinMoving`).
    moving: bool,
    /// A series of plain sets is moving the prim (`_moveKinematic`).
    pub(super) series: bool,
    /// The running mean of the time between the sets (`_moveGap`).
    gap: f32,
    /// The speeds the last heartbeats asked for (`_speedWindow`).
    speeds: [[f32; 3]; SPEED_WINDOW],
    /// How many of them are valid, and where the next one is written.
    speed_count: usize,
    speed_next: usize,
    /// Heartbeats the body coasted past the last pose (`_coasted`).
    coasted: u32,
    /// The glide of one set (`StepMoveSegment`).
    segment: Segment,
}

/// The glide from one pose to the next, over the time the sets are apart
/// (`StepMoveSegment`, `JoltPrim.Kinematic.cs` 289–299).
#[derive(Clone, Copy, Debug)]
struct Segment {
    from: [f32; 3],
    to: [f32; 3],
    from_rotation: [f32; 4],
    to_rotation: [f32; 4],
    seconds: f32,
    elapsed: f32,
    active: bool,
}

impl SupportMove {
    /// `CreateBodyInternal` 556–567 on a body it makes again: the waiting pose is
    /// re-pointed at the object, the glide and the moved flag are dropped, and the
    /// series, its running mean gap and its speed window survive. A physical
    /// toggle reaches this with `_moveKinematic` still set, so the series goes on
    /// across it (`JoltPrim.Kinematic.cs` 112, 250, 254, 354 are its only
    /// writers); `EndMove` clears the series first and then drops the whole move.
    pub(super) fn recreated(mut self, at: [f32; 3], turned: [f32; 4]) -> Self {
        self.target = at;
        self.rotation = turned;
        self.pending = false;
        self.moving = false;
        self.segment.active = false;
        self
    }

    /// A body that a series of plain sets just made kinematic, left at the pose
    /// it was created at and waiting for the first covered time (`NoteMoveSet`
    /// 230–258 with `SyncKinematicBody` 147–169).
    fn waiting(target: [f32; 3], rotation: [f32; 4], gap: f32) -> Self {
        Self {
            target,
            rotation,
            pending: true,
            moving: false,
            series: true,
            gap,
            speeds: [[0.0; 3]; SPEED_WINDOW],
            speed_count: 0,
            speed_next: 0,
            coasted: 0,
            segment: Segment {
                from: [0.0; 3],
                to: [0.0; 3],
                from_rotation: [0.0, 0.0, 0.0, 1.0],
                to_rotation: [0.0, 0.0, 0.0, 1.0],
                seconds: 0.0,
                elapsed: 0.0,
                active: false,
            },
        }
    }
}

/// `Math.Clamp` on a float: the bounds are inclusive and the order is low, high.
fn clamp(value: f32, low: f32, high: f32) -> f32 {
    value.max(low).min(high)
}

fn dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

// Pin9 AngleBetween compares the supplied components before deciding whether
// the jump exceeds a quarter turn (JoltPrim.AngularTarget.cs 251–255).
fn jump_angle(a: [f32; 4], b: [f32; 4]) -> bool {
    2.0 * dot(a, b).abs().min(1.0).acos() > std::f32::consts::FRAC_PI_2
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

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] * s)
}

fn divide(a: [f32; 3], s: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] / s)
}

/// `SVector3.Lerp` at `JoltPrim.Kinematic.cs` 293. `SVector3` is
/// `System.Numerics.Vector3`, and the runtime the oracle runs on does not
/// interpolate it as `a + t * (b - a)`: it rounds `b * t` and adds `a * (1 - t)`
/// to that product in a single rounding, which `mul_add` is. A probe of 200,000
/// triples against that runtime found the single-rounding form equal to the
/// BCL's `Lerp` on every one and the twice rounded form unequal on 72,239, and
/// the recording is the committed evidence: on `physical beat 13` of
/// `fixtures/jolt-record/keyframed.txt` the body's position is the same f32
/// under both forms, while the velocity the pin records for the move is 2,880
/// ULPs from the twice rounded one's in x (`3F4696C0` against `3F46A200`) and
/// 360 in z (`3F02A370` against `3F02A4D8`).
fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let rest = 1.0 - t;
    std::array::from_fn(|i| a[i].mul_add(rest, b[i] * t))
}

fn length(a: [f32; 3]) -> f32 {
    a.iter().map(|n| n * n).sum::<f32>().sqrt()
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// `ForgetSpeeds` (301–306).
fn forget_speeds(support: &mut SupportMove) {
    support.speed_count = 0;
    support.speed_next = 0;
    support.coasted = 0;
}

/// `MeanSpeed` (308–314): the mean of the speeds the last heartbeats asked for.
fn mean_speed(support: &SupportMove) -> [f32; 3] {
    let sum = support.speeds[..support.speed_count]
        .iter()
        .fold([0.0; 3], |acc, next| add(acc, *next));
    divide(sum, support.speed_count.max(1) as f32)
}

/// `StepMoveSegment` (289–299).
fn move_segment(
    support: &mut SupportMove,
    id: u32,
    world: &mut crate::native::FlagWorld,
    seconds: f32,
) {
    let (at, turned, done) = {
        let segment = &mut support.segment;
        segment.elapsed += seconds;
        let t = (segment.elapsed / segment.seconds).min(1.0);
        (
            lerp(segment.from, segment.to, t),
            slerp(segment.from_rotation, segment.to_rotation, t),
            t >= 1.0,
        )
    };
    world.move_kinematic(id, at, turned, seconds);
    support.moving = true;
    if done {
        support.segment.active = false;
    }
}

/// `StepTracked` (319–332): move towards the last pose at the mean of the speeds
/// the last heartbeats asked for, kept within [`FOLLOW_BAND`] of it.
fn track(
    from: [f32; 3],
    to: [f32; 3],
    rotation: [f32; 4],
    seconds: f32,
    support: &mut SupportMove,
    id: u32,
    world: &mut crate::native::FlagWorld,
) {
    support.speeds[support.speed_next] = divide(sub(to, from), seconds);
    support.speed_next = (support.speed_next + 1) % SPEED_WINDOW;
    support.speed_count = (support.speed_count + 1).min(SPEED_WINDOW);
    support.coasted = 0;
    let mean = mean_speed(support);
    let mut next = add(from, scale(mean, seconds));
    let off = sub(to, next);
    let far = length(off);
    if far > FOLLOW_BAND {
        next = sub(to, scale(off, FOLLOW_BAND / far));
    }
    world.move_kinematic(id, next, rotation, seconds);
    support.moving = true;
}

/// `CoastTracked` (336–348): no new pose this heartbeat, but the body was
/// following a motion a heartbeat ago. `false` leaves the body to the caller.
fn coast(
    from: [f32; 3],
    to: [f32; 3],
    rotation: [f32; 4],
    seconds: f32,
    support: &mut SupportMove,
    id: u32,
    world: &mut crate::native::FlagWorld,
) -> bool {
    if support.speed_count == 0 || support.coasted >= COAST_BEATS {
        return false;
    }
    let mean = mean_speed(support);
    let mut next = add(from, scale(mean, seconds));
    if dot3(sub(to, next), mean) < 0.0 {
        next = to; // would pass the last pose
    }
    support.coasted += 1;
    world.move_kinematic(id, next, rotation, seconds);
    support.moving = true;
    true
}

/// `SetBodyPoseAndVelocity(_body, ToS(target), bodyRotation, Zero, Zero)`, which
/// the backend skips for a static body: the jump snap and the stop at the last pose.
fn place(id: u32, world: &mut crate::native::FlagWorld, at: [f32; 3], turned: [f32; 4]) {
    world.set_transform(id, at, turned, false);
    world.set_linear_velocity(id, [0.0; 3]);
    world.set_angular_velocity(id, [0.0; 3]);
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
        let Some(rotation) = crate::native::unit_body_rotation(actor_rotation) else {
            // `unit_body_rotation` refuses a quaternion that is not a number
            // and one too short to carry a rotation, the two clauses of
            // `NonFiniteGuard.Ok(Quaternion)` (`NonFiniteGuard.cs` 48-50,
            // applied at `JoltPrim.cs` 1071). Only the first clause is a
            // non-finite input, so only it is this id's: a finite quaternion
            // under `MinQuaternionLengthSq` is a degenerate rotation, and
            // `physics.prim-finite` does not claim it.
            let failed = crate::native::unusable_floats(&actor_rotation, false);
            if failed > 0 {
                crate::native::report_prim_finite(
                    actor_rotation.len() as u64,
                    failed as u64,
                    crate::native::ROUTE_BODY_EDIT,
                );
            }
            return false;
        };
        // `JoltPrim.Position`'s guard (`JoltPrim.cs` 1051): a pose that is not
        // a number leaves the body where it was, and the `false` the caller
        // turns into an unchanged reply says nothing about why.
        let failed = crate::native::unusable_floats(&position, false);
        if failed > 0 {
            crate::native::report_prim_finite(
                position.len() as u64,
                failed as u64,
                crate::native::ROUTE_BODY_EDIT,
            );
            return false;
        }
        let old = body.view();
        if old.actor_position == position && old.actor_rotation == actor_rotation {
            return true;
        }
        // JoltPrim.cs 1059: a pose set on a kinematic body only records it, and
        // the next heartbeat's covered time moves the body to it. The body's kind
        // is the flag, not the stored move: a physical toggle keeps the series
        // while the body is dynamic (`JoltPrim.Kinematic.cs` 137–139,
        // `JoltPrim.cs` 558), and a set on it is repositioned as `WatchesMoves`'
        // `!_isPhysical` sends it. The move has to be stored as well, because a
        // body created `kinematic` has no move to follow and is repositioned —
        // the divergence `docs/found/Q130.md` records for the unported hint.
        if self.bodies[index].flags.kinematic && self.bodies[index].support.is_some() {
            self.note_kinematic_pose(index, position, rotation);
            self.bodies[index].actor_rotation = actor_rotation;
            return true;
        }
        if let Some(gap) = self.note_move_set(index, body, position, actor_rotation) {
            let mut flags = body.flags;
            flags.kinematic = true;
            // SyncKinematicBody creates the body and poses it at the place the
            // set left, so the recreate keeps the old native position.
            if !self.recreate(index, body, flags) {
                return false;
            }
            self.bodies[index].support = Some(SupportMove::waiting(position, rotation, gap));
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

    /// `NoteKinematicPose` (172–189): keep the running mean of the time between
    /// the sets of a series, then store the pose.
    fn note_kinematic_pose(&mut self, index: usize, position: [f32; 3], rotation: [f32; 4]) {
        let now = self.kinematic_clock;
        let heartbeat = self.kinematic_heartbeat;
        let last = self.bodies[index].move_clock;
        let series = self.bodies[index]
            .support
            .is_some_and(|move_state| move_state.series);
        if let Some(support) = self.bodies[index].support.as_mut() {
            if series {
                let gap = (now - last) as f32;
                // A second set in the same heartbeat is not a gap.
                if gap > 0.5 * heartbeat {
                    support.gap = clamp(
                        0.5 * support.gap + 0.5 * gap,
                        heartbeat,
                        MAX_GAP_SECONDS as f32 + heartbeat,
                    );
                }
            }
            support.target = position;
            support.rotation = rotation;
            support.pending = true;
        }
        if series {
            self.bodies[index].move_clock = now;
        }
    }

    /// `NoteMoveSet` (230–258): a plain set that begins a series. Returns the
    /// gap the body glides over, or `None` when the set leaves the body fixed.
    ///
    /// The clock is stamped before the jump check, so a set that is not a motion
    /// still ends the gap the next set is judged against. A region that has not
    /// taken a step yet is loading, and no set of it is a motion. Only a body
    /// created `Static` watches, which is `WatchesMoves`' `!_isPhysical` and
    /// `!_keyframed` terms: a dynamic body is not one, and a kinematic body never
    /// reaches here because `edit_pose` records a set on it first.
    ///
    /// `JoltPrim.cs` 1059 tests `_kinematicBody` before it looks for a series.
    /// The two used to be one state here — the flag and the stored move were set
    /// and cleared together on every path — and a physical toggle came between
    /// them: `StepOwner::set_physical` keeps the series while the body is dynamic
    /// and recomputes the flag from `KinematicWanted`, so the flag alone decides
    /// the dispatch and a body created `kinematic` with no move to follow is
    /// repositioned, which `docs/found/Q130.md` records as the unported hint's
    /// divergence.
    fn note_move_set(
        &mut self,
        index: usize,
        body: Live,
        position: [f32; 3],
        actor_rotation: [f32; 4],
    ) -> Option<f32> {
        let world = self.world.as_ref()?;
        let watches = self.jolt.moved_prims_carry_riders
            && self.stepped
            && body.created.layer == BodyLayer::Static;
        if !watches {
            return None;
        }
        let now = self.kinematic_clock;
        let heartbeat = self.kinematic_heartbeat;
        let gap = now - body.move_clock;
        self.bodies[index].move_clock = now;
        let distance = length(sub(position, body.position));
        if distance > JUMP_DISTANCE || jump_angle(body.view().actor_rotation, actor_rotation) {
            return None;
        }
        let beat = f64::from(0.5 * heartbeat);
        if gap > beat && gap <= MAX_GAP_SECONDS + f64::from(heartbeat) {
            Some(gap as f32)
        } else if gap > beat
            && !world
                .overlap_support(body.position, body.half, body.rotation, body.id, true, 16)
                .is_empty()
        {
            // The first set of a series with a rider on the prim: the body takes
            // the step at no more than FIRST_SET_SPEED, and at least a heartbeat.
            let step = distance / FIRST_SET_SPEED;
            Some(step.max(heartbeat).min(MAX_GAP_SECONDS as f32))
        } else {
            None
        }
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

    /// `JoltScene.StepKinematics` (260–273) with `JoltPrim.StepKinematic`
    /// (360–434), over the time one heartbeat's steps cover. The clock takes that
    /// time and the heartbeat becomes it, so a burst of steps is judged in whole
    /// heartbeats; a heartbeat that covers nothing leaves every pose waiting.
    pub(crate) fn step_supports(&mut self, seconds: f32) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        self.kinematic_clock += f64::from(seconds);
        self.kinematic_heartbeat = seconds;
        for index in 0..self.bodies.len() {
            let body = self.bodies[index];
            let Some(mut support) = body.support else {
                continue;
            };
            if !body.flags.kinematic || body.id == crate::native::INVALID_BODY {
                continue;
            }
            if !self.step_kinematic(index, body, &mut support, seconds) {
                continue;
            }
            self.bodies[index].support = Some(support);
        }
    }

    /// One prim's `StepKinematic`. `false` ends the series and makes the body a
    /// fixed one, which [`StepOwner::recreate`] has already done.
    fn step_kinematic(
        &mut self,
        index: usize,
        body: Live,
        support: &mut SupportMove,
        seconds: f32,
    ) -> bool {
        let heartbeat = self.kinematic_heartbeat;
        // Nothing has set the prim for the quiet time: the body stopped where the
        // last pose put it, and is made a fixed body at the object's place.
        if !support.pending
            && !support.segment.active
            && support.series
            && self.kinematic_clock - body.move_clock > QUIET_SECONDS
        {
            self.end_move(index, body, support.target);
            return false;
        }
        let target = support.target;
        let turned = support.rotation;
        let pending = std::mem::replace(&mut support.pending, false);
        let Some(world) = self.world.as_mut() else {
            return true;
        };
        if pending {
            let from = body.position;
            // Keyframed motion widens the jump limit by KinematicSetSlack; the
            // hint has no producer here, so the limit is the bare heartbeat's.
            let jump = JUMP_DISTANCE.max(JUMP_SPEED * seconds);
            if length(sub(target, from)) > jump
                || (support.series && jump_angle(body.rotation, turned))
            {
                // A move across the parcel, not a motion: the body is put there
                // with no velocity, so nothing is flung.
                place(body.id, world, target, turned);
                support.moving = false;
                support.segment.active = false;
                forget_speeds(support);
            } else if support.series && support.gap > TRACK_GAP_BEATS * heartbeat {
                // Sets that come less often than every heartbeat: glide to the new
                // pose over the time the sets are apart.
                support.segment = Segment {
                    from,
                    to: target,
                    from_rotation: body.rotation,
                    to_rotation: turned,
                    seconds: seconds.max(support.gap),
                    elapsed: 0.0,
                    active: true,
                };
                forget_speeds(support);
                move_segment(support, body.id, world, seconds);
            } else {
                support.segment.active = false;
                track(from, target, turned, seconds, support, body.id, world);
            }
        } else if support.segment.active {
            move_segment(support, body.id, world, seconds);
        } else {
            // No new pose this heartbeat: the body coasts once at the speed it
            // had, and otherwise a kinematic body keeps the velocity it was
            // given, so it is put at the last pose and stopped.
            let coasted = coast(
                body.position,
                target,
                turned,
                seconds,
                support,
                body.id,
                world,
            );
            if !coasted && support.moving {
                place(body.id, world, target, turned);
                support.moving = false;
                forget_speeds(support);
            }
        }
        true
    }

    /// `EndMove` (352–356) with `SyncKinematicBody` (147–169): the fixed body is
    /// created where the object is, not where the body trailed it to.
    fn end_move(&mut self, index: usize, body: Live, target: [f32; 3]) {
        let at = Live {
            position: target,
            ..body
        };
        let mut flags = body.flags;
        flags.kinematic = false;
        self.recreate(index, at, flags);
    }
}

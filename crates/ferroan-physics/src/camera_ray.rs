// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   (CastAll 2415-2448, ClipRay and Slab 2460-2481, the camera queue
//    2676-2741)
//   Source/OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Viewer camera-ray queue.
//!
//! `RaycastWorld` (`JoltScene.cs` 2681–2690) queues one callback. A null
//! callback returns. `SupportsRayCast` (2679) is `CameraRayBudgetMs > 0`.
//! When that is false the base `RaycastWorld` (`PhysicsScene.cs` 327–329)
//! answers at once. `DrainCameraRays` (2693–2705) answers the current ray
//! before it reads the clock, then leaves the rest queued. `AnswerCameraRay`
//! (2707–2724) casts the ray with `CastAll` (2415–2448) against the region
//! scene and keeps the closest hit. `AnswerQueuedCameraRaysWithMisses`
//! (2737–2741, called from `Dispose` at 3721–3724) answers a miss. The
//! filter is `RayFilterFlags.AllPrims`, which is static, dynamic and sensor.
//! The scene frame delivers completed replies to the controlling viewer.

use std::sync::mpsc::Sender;

use crate::native::{RAY_COLLECT_CAP, REGION_METRES, RegionScene, SceneRayHit};
use crate::ray_budget::RayBudgetConfig;

/// Waiting camera rays. Pin8's queue is unbounded. Ferroan refuses past this.
pub const CAMERA_RAY_BACKLOG: usize = 256;

/// `ToQueryFilter(RayFilterFlags.AllPrims)`: static, dynamic and sensor.
pub const CAMERA_FILTER_BITS: u32 = 22;

/// `[Jolt] CameraRayBudgetMs` default, milliseconds.
pub const DEFAULT_BUDGET_MS: f64 = 30.0;

/// Tick scale for [`budget_limit`]. One tick is one millisecond.
pub const CLOCK_FREQUENCY: i64 = 1_000;

/// `JoltScene.RayClipMargin`, `RayClipMinZ` and `RayClipMaxZ` (2409–2413).
pub(crate) const RAY_CLIP_MARGIN: f32 = 8.0;
pub(crate) const RAY_CLIP_MIN_Z: f32 = -128.0;
pub(crate) const RAY_CLIP_MAX_Z: f32 = 10_000.0;

/// One viewer camera request: `RaycastWorld(position, direction, length, callback)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraRay {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub length: f32,
}

/// What the callback receives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraReply {
    pub hit: bool,
    pub position_bits: [u32; 3],
    pub id: u32,
    pub depth_bits: u32,
    pub normal_bits: [u32; 3],
}

/// One queued request. The physics thread sends [`CameraReply`] on `reply`.
pub(crate) struct PendingRay {
    pub ray: CameraRay,
    pub reply: Sender<CameraReply>,
}

/// The `[Jolt]` values one camera cast reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CastLimits {
    /// `RayCastMaxHits`, the span `AnswerCameraRay` asks `CastAll` for.
    pub max_hits: usize,
    /// `RayCastMaxTestedHits`.
    pub max_tested: u32,
    /// `RayCastSimulatorBudgetMs`. `RayCastBudget.None` still stops the cast there.
    pub simulator_budget_ms: f32,
    /// `RayCastBudgetMs`, the script entry's allowance (P3.17b).
    pub script_budget_ms: f32,
}

impl CastLimits {
    pub(crate) fn from_config(config: &crate::JoltConfig) -> Self {
        Self {
            max_hits: usize::try_from(config.ray_cast_max_hits)
                .unwrap_or(1)
                .clamp(1, RAY_COLLECT_CAP),
            // `RayMaxTested` (`JoltPhysicsBackend.RayCasts.cs` 202): zero or a
            // negative value takes the pin's default. The parser refuses one, so
            // this is the guard the pin's ternary has.
            max_tested: if config.ray_cast_max_tested_hits > 0 {
                u32::try_from(config.ray_cast_max_tested_hits).unwrap_or(1)
            } else {
                u32::try_from(crate::ray_budget::default_max_tested_hits()).unwrap_or(1)
            },
            simulator_budget_ms: config.ray_cast_simulator_budget_ms,
            script_budget_ms: config.ray_cast_budget_ms,
        }
    }

    /// The budgets' own view of these values, at the clock's frequency.
    #[must_use]
    pub(crate) fn config(&self, frequency: i64) -> RayBudgetConfig {
        RayBudgetConfig {
            script_ms: self.script_budget_ms,
            simulator_ms: self.simulator_budget_ms,
            frequency,
        }
    }
}

/// `CameraRayBudgetMs > 0`.
#[must_use]
pub fn supports_ray(budget_ms: f64) -> bool {
    budget_ms.is_finite() && budget_ms > 0.0
}

/// `(long)(budgetMs * Frequency / 1000.0)`, for a finite positive budget.
#[must_use]
pub fn budget_limit(budget_ms: f64, frequency: i64) -> i64 {
    if !budget_ms.is_finite() || budget_ms <= 0.0 || frequency <= 0 {
        return 0;
    }
    let ticks = budget_ms * (frequency as f64) / 1000.0;
    if !ticks.is_finite() || ticks <= 0.0 {
        return 0;
    }
    if ticks >= i64::MAX as f64 {
        i64::MAX
    } else {
        ticks as i64
    }
}

/// Miss from `AnswerCameraRay` and from teardown. Depth is zero.
#[must_use]
pub fn queue_miss() -> CameraReply {
    CameraReply {
        hit: false,
        position_bits: [0, 0, 0],
        id: 0,
        depth_bits: 0.0f32.to_bits(),
        normal_bits: [0, 0, 0],
    }
}

/// Immediate miss from `PhysicsScene.RaycastWorld`. The distance is `999999999999f`.
#[must_use]
pub fn base_miss() -> CameraReply {
    CameraReply {
        hit: false,
        position_bits: [0, 0, 0],
        id: 0,
        depth_bits: 999_999_999_999.0f32.to_bits(),
        normal_bits: [0, 0, 0],
    }
}

/// One `ContactResult` from `CastAll`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CameraHit {
    pub depth: f32,
    pub id: u32,
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// `AnswerCameraRay`'s choice: the closest hit by depth. Equal depths keep
/// the earlier hit. No hit is [`queue_miss`].
pub(crate) fn closest(hits: impl IntoIterator<Item = CameraHit>) -> CameraReply {
    let mut best: Option<CameraHit> = None;
    for hit in hits {
        if best.is_none_or(|current| hit.depth < current.depth) {
            best = Some(hit);
        }
    }
    match best {
        None => queue_miss(),
        Some(hit) => CameraReply {
            hit: true,
            position_bits: hit.position.map(f32::to_bits),
            id: hit.id,
            depth_bits: hit.depth.to_bits(),
            normal_bits: hit.normal.map(f32::to_bits),
        },
    }
}

/// `AnswerCameraRay` on the worker's region scene: `CastAll` with
/// `RayCastMaxHits`, the AllPrims filter and `RayCastBudget.None`, then the
/// closest hit. A missing scene is `_backend == null`, so a miss. A native
/// failure is the caught exception, so a miss.
pub(crate) fn cast(
    scene: Option<&mut RegionScene>,
    ray: &CameraRay,
    limits: CastLimits,
    account: &mut crate::ray_casts::RayCastAccount<'_>,
) -> CameraReply {
    let Some(scene) = scene else {
        return queue_miss();
    };
    let Some((start, unit, from, to)) = clipped(ray) else {
        return queue_miss();
    };
    let mut hits = [SceneRayHit::default(); RAY_COLLECT_CAP];
    let want = limits.max_hits.clamp(1, RAY_COLLECT_CAP);
    // `AnswerCameraRay` casts with `RayCastBudget.None` (`JoltScene.cs`
    // 2713–2714): the viewer's camera ray is charged to neither the script's nor
    // the simulator's budget, and is still cut short at the simulator budget's
    // time, which `ray_cast_limited` sets once it holds the lock.
    let Ok(found) = scene.ray_cast_limited(
        start,
        unit,
        to - from,
        crate::native::CastStop {
            filter: CAMERA_FILTER_BITS,
            max_tested: limits.max_tested,
            budget: crate::ray_budget::RayCastBudget::None,
            only_body: crate::native::INVALID_BODY,
            part_user_data: 0,
            back_faces: false,
        },
        account,
        &mut hits[..want],
    ) else {
        return queue_miss();
    };
    closest(hits[..found.kept].iter().map(|hit| shaped(hit, from)))
}

/// `CastAll`'s `ContactResult` shaping (`JoltScene.cs` 2437–2446): the depth
/// is the distance from the caller's start, and the `ConsumerID` is the struck
/// child of a welded linkset where the ray hit one, else the body's part. The
/// arrival ray's cast (`landing_ray.rs`) shapes its hits the same way; the
/// camera fixtures (`camera-linkset`) pin the child branch.
pub(crate) fn shaped(hit: &crate::native::SceneRayHit, from: f32) -> CameraHit {
    CameraHit {
        depth: from + hit.distance,
        id: if hit.child_user_data != 0 {
            hit.child_user_data
        } else {
            u32::try_from(hit.user_data).unwrap_or(0)
        },
        position: hit.point,
        normal: hit.normal,
    }
}

/// `CastAll`'s checks, the unit direction and `ClipRay` (2421–2432). Returns
/// the clipped start, the unit direction and `[from, to]`. The arrival ray's
/// cast (`landing_ray.rs`) sends the same `CastAll` port.
pub(crate) fn clipped(ray: &CameraRay) -> Option<([f32; 3], [f32; 3], f32, f32)> {
    let CameraRay {
        origin,
        direction,
        length,
    } = *ray;
    if length.is_nan()
        || length <= 0.0
        || !length.is_finite()
        || !origin.iter().all(|v| v.is_finite())
        || !direction.iter().all(|v| v.is_finite())
    {
        return None;
    }
    let unit = normalize(direction);
    if !unit.iter().all(|v| v.is_finite()) || unit == [0.0; 3] {
        return None;
    }
    let size = REGION_METRES as f32;
    let mut from = 0.0f32;
    let mut to = length;
    let inside = slab(
        origin[0],
        unit[0],
        -RAY_CLIP_MARGIN,
        size + RAY_CLIP_MARGIN,
        &mut from,
        &mut to,
    ) && slab(
        origin[1],
        unit[1],
        -RAY_CLIP_MARGIN,
        size + RAY_CLIP_MARGIN,
        &mut from,
        &mut to,
    ) && slab(
        origin[2],
        unit[2],
        RAY_CLIP_MIN_Z,
        RAY_CLIP_MAX_Z,
        &mut from,
        &mut to,
    );
    if !inside {
        return None;
    }
    let start = std::array::from_fn(|axis| origin[axis] + unit[axis] * from);
    Some((start, unit, from, to))
}

/// `JoltScene.Slab` (2471–2481).
fn slab(p: f32, d: f32, min: f32, max: f32, from: &mut f32, to: &mut f32) -> bool {
    if d.abs() < 1e-9 {
        return p >= min && p <= max;
    }
    let mut a = (min - p) / d;
    let mut b = (max - p) / d;
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    *from = net_max(*from, a);
    *to = net_min(*to, b);
    *from < *to
}

/// `MathF.Max`: NaN wins, and +0 is above -0.
fn net_max(x: f32, y: f32) -> f32 {
    if x.is_nan() || y.is_nan() {
        return f32::NAN;
    }
    if x == y {
        return if x.is_sign_negative() { y } else { x };
    }
    if x > y { x } else { y }
}

/// `MathF.Min`: NaN wins, and -0 is below +0.
fn net_min(x: f32, y: f32) -> f32 {
    if x.is_nan() || y.is_nan() {
        return f32::NAN;
    }
    if x == y {
        return if x.is_sign_negative() { x } else { y };
    }
    if x < y { x } else { y }
}

// `normalize` follows OpenMetaverse.Types/Vector3.cs (`Normalize`, 225–262)
// at a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
/*
 * Copyright (c) 2006-2016, openmetaverse.co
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
/// OpenMetaverse `Vector3.Normalize`: a squared length at or below 1e-6 is
/// zero. With SSE4.1 the components are divided by the length (`DIVPS`);
/// otherwise they are multiplied by its reciprocal.
fn normalize(v: [f32; 3]) -> [f32; 3] {
    let squared = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if squared.is_nan() || squared <= 1e-6 {
        return [0.0; 3];
    }
    let length = squared.sqrt();
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("sse4.1") {
        return v.map(|x| x / length);
    }
    let reciprocal = 1.0 / length;
    v.map(|x| x * reciprocal)
}

/// `RaycastWorld`. A null callback does not answer. A disabled budget answers
/// the base miss and does not queue. Otherwise the ray waits.
#[cfg(test)]
fn submit(
    queue: &mut std::collections::VecDeque<PendingRay>,
    budget_ms: f64,
    null_callback: bool,
    ray: CameraRay,
    reply: Sender<CameraReply>,
) -> bool {
    if null_callback {
        return false;
    }
    if !supports_ray(budget_ms) {
        let _ = reply.send(base_miss());
        return true;
    }
    queue.push_back(PendingRay { ray, reply });
    true
}

/// `DrainCameraRays`. An empty queue does not read the clock. The ray already
/// popped is answered before the elapsed check. `pop` must not return a ray
/// the caller still wants queued. `answer` is `AnswerCameraRay`.
pub(crate) fn drain(
    mut pop: impl FnMut() -> Option<PendingRay>,
    budget_ms: f64,
    mut now: impl FnMut() -> i64,
    frequency: i64,
    mut answer: impl FnMut(&CameraRay) -> CameraReply,
) {
    let Some(first) = pop() else {
        return;
    };
    let start = now();
    let limit = budget_limit(budget_ms, frequency);
    let _ = first.reply.send(answer(&first.ray));
    if now().saturating_sub(start) > limit {
        return;
    }
    while let Some(ray) = pop() {
        let _ = ray.reply.send(answer(&ray.ray));
        if now().saturating_sub(start) > limit {
            break;
        }
    }
}

/// `AnswerQueuedCameraRaysWithMisses`.
pub(crate) fn teardown(mut pop: impl FnMut() -> Option<PendingRay>) {
    while let Some(ray) = pop() {
        let _ = ray.reply.send(queue_miss());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_queue_matches_the_pinned_callbacks() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/camera/rays.txt");
        let text = std::fs::read_to_string(&path).expect("camera fixture");
        assert!(text.contains("method RaycastWorld\n"));
        assert!(text.contains("source 2676-2741\n"));
        assert!(text.contains("drain 2693-2705\n"));
        assert!(text.contains("answer 2707-2724\n"));
        assert!(text.contains("teardown 3721-3724\n"));
        assert!(text.contains("base PhysicsScene.cs 327-329\n"));
        assert!(text.contains("filter AllPrims\n"));
        assert!(text.contains("filter_bits 22\n"));
        assert!(text.contains("layers Static Dynamic Sensor\n"));
        assert!(text.contains("phantom included\n"));
        assert!(text.contains("terrain excluded\n"));
        assert!(text.contains("avatar excluded\n"));
        assert!(text.contains("native not_called\n"));
        assert_eq!(CAMERA_FILTER_BITS, 22);

        let cases = cases(&text);
        let closest = case(&cases, "closest");
        replay_one(closest, DEFAULT_BUDGET_MS, Clock::Never);
        let none = case(&cases, "none");
        replay_one(none, DEFAULT_BUDGET_MS, Clock::Never);
        replay_budget(case(&cases, "budget"));
        replay_disabled(case(&cases, "disabled"));
        replay_teardown(case(&cases, "teardown"));
        let null_case = case(&cases, "null-callback");
        assert!(null_case.callbacks_zero);
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut queue = std::collections::VecDeque::new();
        assert!(!submit(&mut queue, DEFAULT_BUDGET_MS, true, down(), tx));
        assert!(queue.is_empty());
    }

    #[test]
    fn configured_budget_applies_on_the_worker() {
        let start = |budget: &str| {
            let config =
                ferroan_config::Config::parse(&format!("[Jolt]\nCameraRayBudgetMs = {budget}"))
                    .unwrap();
            crate::Physics::start(&config, 1.0 / 11.0).unwrap()
        };
        let disabled = start("0");
        assert_eq!(disabled.camera_ray(down()).try_recv().unwrap(), base_miss());

        // A positive sub-nanosecond budget rounds to zero stopwatch ticks.
        let limited = start("0.0000001");
        let first = limited.camera_ray(down());
        let second = limited.camera_ray(down());
        limited.heartbeat(1.0 / 11.0).unwrap();
        assert_eq!(first.try_recv().unwrap(), queue_miss());
        assert!(second.try_recv().is_err());
        limited.heartbeat(1.0 / 11.0).unwrap();
        assert_eq!(second.try_recv().unwrap(), queue_miss());
    }

    /// A downward camera ray at the centre of the region.
    fn down() -> CameraRay {
        CameraRay {
            origin: [128.0, 128.0, 50.0],
            direction: [0.0, 0.0, -1.0],
            length: 30.0,
        }
    }

    #[test]
    fn a_heartbeat_casts_one_camera_ray_and_the_257th_is_a_miss() {
        let physics = crate::Physics::for_frame(1.0 / 11.0).expect("thread");
        physics
            .add_scene_static(crate::AnalyticKind::Box, [1.0; 3], [128.0, 128.0, 40.0], 42)
            .expect("box");
        let waiting = physics.camera_ray(down());
        assert!(waiting.try_recv().is_err());
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let reply = waiting.recv().expect("answered");
        assert!(reply.hit);
        assert_eq!(reply.id, 42);
        assert!((f32::from_bits(reply.depth_bits) - 9.5).abs() < 1e-4);
        assert_eq!(reply.normal_bits, [0, 0, 1.0f32.to_bits()]);

        let mut held = Vec::new();
        for _ in 0..CAMERA_RAY_BACKLOG {
            let rx = physics.camera_ray(down());
            assert!(rx.try_recv().is_err());
            held.push(rx);
        }
        let extra = physics.camera_ray(down());
        let miss = extra.try_recv().expect("bound miss");
        assert_eq!(miss, queue_miss());
        for rx in &held {
            assert!(rx.try_recv().is_err());
        }
        drop(physics);
        for rx in held {
            let miss = rx.recv().expect("teardown miss");
            assert_eq!(miss, queue_miss());
        }
    }

    /// A frame on a driven clock whose `[Jolt] RayCastSimulatorBudgetMs` is
    /// `budget_ms`, with the centre box the camera rays below hit. The driven
    /// clock makes what a cast costs a count of its readings rather than the
    /// speed of the machine, as the arrival refusal test does.
    fn budgeted_frame(budget_ms: &str) -> crate::Physics {
        let config = ferroan_config::Config::parse(&format!(
            "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastSimulatorBudgetMs = {budget_ms}\n"
        ))
        .expect("config");
        let clock = std::sync::Arc::new(crate::ray_budget::test_clock::StepClock::new(250));
        let physics = crate::Physics::start_with_clock(&config, 1.0 / 11.0, clock).expect("thread");
        physics
            .add_scene_static(crate::AnalyticKind::Box, [1.0; 3], [128.0, 128.0, 40.0], 42)
            .expect("box");
        physics
    }

    /// The camera ray keeps `RayCastBudget.None` and is charged and counted
    /// nowhere, as the README says and the pin's `AnswerCameraRay` does
    /// (`JoltScene.cs` 2713–2714): under a simulator budget a charged cast
    /// would spend and be refused against, the camera ray is still answered
    /// whole, and neither budget's counters move.
    #[test]
    fn a_camera_ray_is_charged_and_counted_nowhere() {
        let physics = budgeted_frame("1000");
        let reply = cast_once(&physics, down());
        assert!(reply.hit, "the camera ray is answered");
        assert_eq!(reply.id, 42);
        let stats = physics.ray_budget_report().expect("report").stats;
        assert_eq!(
            stats.script,
            crate::ray_budget::BudgetCounters::default(),
            "the script's counters"
        );
        assert_eq!(
            stats.simulator,
            crate::ray_budget::BudgetCounters::default(),
            "the simulator's counters"
        );
        assert_eq!(stats.casts, 0, "charged to neither budget");
        assert_eq!(stats.refused, 0);
        assert_eq!(stats.cut_short, 0);
        assert_eq!(stats.ticks_total, 0);
        assert_eq!(stats.ticks_max_heartbeat, 0);
    }

    /// `RayCastBudget.None` is cut short at the simulator budget's time, which
    /// `ray_cast_limited` sets once it holds the lock: with the driven clock's
    /// first reading past the allowance the camera ray answers the queue miss,
    /// as the cut-short arrival cast answers nothing, and is charged and
    /// counted nowhere either.
    #[test]
    fn a_camera_ray_cut_short_at_the_simulator_budget_time_is_counted_nowhere() {
        let physics = budgeted_frame("0.1");
        let reply = cast_once(&physics, down());
        assert_eq!(reply, queue_miss(), "the cut-short cast answers nothing");
        let stats = physics.ray_budget_report().expect("report").stats;
        assert_eq!(
            stats.script,
            crate::ray_budget::BudgetCounters::default(),
            "the script's counters"
        );
        assert_eq!(
            stats.simulator,
            crate::ray_budget::BudgetCounters::default(),
            "the simulator's counters"
        );
        assert_eq!(stats.casts, 0, "the cut-short cast was counted nowhere");
        assert_eq!(stats.refused, 0);
        assert_eq!(stats.cut_short, 0);
        assert_eq!(stats.ticks_total, 0);
        assert_eq!(stats.ticks_max_heartbeat, 0);
    }

    /// The frame's physics with a camera budget that never runs out, so the
    /// rays a replay queues are all cast on the heartbeat the recording cast
    /// them on, however loaded the test machine is.
    fn unbudgeted(ini: &str) -> crate::Physics {
        let config = ferroan_config::Config::parse(ini).expect("config");
        crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread")
    }

    fn cast_once(physics: &crate::Physics, ray: CameraRay) -> CameraReply {
        let waiting = physics.camera_ray(ray);
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        waiting.recv().expect("answered")
    }

    /// Restored prims go in by local id with their world rotation, a
    /// cylinder's axis correction before it, and leave by local id.
    #[test]
    fn restored_prims_are_cast_under_their_local_ids_until_removed() {
        let physics = crate::Physics::for_frame(1.0 / 11.0).expect("thread");
        let quarter_x = [
            std::f32::consts::FRAC_1_SQRT_2,
            0.0,
            0.0,
            std::f32::consts::FRAC_1_SQRT_2,
        ];
        let wall = crate::ScenePrim {
            local: 42,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [128.0, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: false,
            convex: false,
            shape_none: false,
            dynamics: None,
            link_root: 42,
            friction: 0.6,
            restitution: 0.5,
        };
        // Four metres tall before its rotation, lying along Y after it.
        let Some(log) = crate::analytic_shape(0, 16, no_cuts(), [1.0, 1.0, 4.0]) else {
            panic!("cylinder");
        };
        let log = crate::ScenePrim {
            local: 43,
            shape: crate::ScenePrimShape::Analytic(log),
            position: [140.0, 128.0, 40.0],
            rotation: quarter_x,
            sensor: false,
            phantom: false,
            physical: false,
            convex: false,
            shape_none: false,
            dynamics: None,
            link_root: 43,
            friction: 0.6,
            restitution: 0.5,
        };
        let detector = crate::ScenePrim {
            local: 44,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box { half: [0.5; 3] }),
            position: [100.0, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: true,
            phantom: false,
            physical: false,
            convex: false,
            shape_none: false,
            dynamics: None,
            link_root: 44,
            friction: 0.6,
            restitution: 0.5,
        };
        let placed = physics
            .sync_scene_prims(Vec::new(), vec![wall, log, detector])
            .expect("sync");
        assert_eq!(placed, 3);
        let down_at = |x: f32, y: f32| CameraRay {
            origin: [x, y, 50.0],
            direction: [0.0, 0.0, -1.0],
            length: 30.0,
        };
        let hit = cast_once(&physics, down());
        assert!(hit.hit);
        assert_eq!(hit.id, 42);
        // 1.5 m along Y from the log's centre is inside its length only when
        // the correction and the rotation both apply.
        let along = cast_once(&physics, down_at(140.0, 129.5));
        assert!(along.hit);
        assert_eq!(along.id, 43);
        assert!((f32::from_bits(along.depth_bits) - 9.5).abs() < 1e-3);
        let sensed = cast_once(&physics, down_at(100.0, 128.0));
        assert!(sensed.hit);
        assert_eq!(sensed.id, 44);

        // Removed: the wall misses. Moved: the detector is hit where it went.
        let moved = crate::ScenePrim {
            position: [100.0, 140.0, 40.0],
            ..detector
        };
        let placed = physics
            .sync_scene_prims(vec![42], vec![moved])
            .expect("sync");
        assert_eq!(placed, 1);
        assert!(!cast_once(&physics, down()).hit);
        assert!(!cast_once(&physics, down_at(100.0, 128.0)).hit);
        assert_eq!(cast_once(&physics, down_at(100.0, 140.0)).id, 44);
    }

    /// A 50 % hollow box: the square hole is 0.5 m across, along Z.
    fn hollow_box(size: [f32; 3]) -> crate::ProfilePrim {
        crate::ProfilePrim {
            profile_begin: 0,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            profile_curve: 1,
            path_curve: 16,
            profile_hollow: 25000,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_skew: 0,
            path_radius_offset: 0,
            path_revolutions: 0,
            size,
        }
    }

    /// The review's case, a one-metre hollow box, static and physical: Pin9
    /// hits its near face at X = 126.5 either way (`JoltScene.cs` 1262–1275
    /// and 2713–2716). The static box is the mesher's triangle mesh and the
    /// physical one its convex cells, so a ray down the hole passes through
    /// both. A CONVEX part is one hull, which closes the hole. A sculpt is its
    /// bounding box, and so is a hollow part under 0.2 m on every side. The
    /// physical box is kinematic: the heartbeat does not drop it.
    #[test]
    fn hollow_physical_and_sculpt_prims_are_in_the_camera_query() {
        let physics = crate::Physics::for_frame(1.0 / 11.0).expect("thread");
        let base = crate::ScenePrim {
            local: 0,
            shape: crate::ScenePrimShape::Profile(hollow_box([1.0; 3])),
            position: [0.0, 128.0, 40.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: false,
            convex: false,
            shape_none: false,
            dynamics: None,
            link_root: 0,
            friction: 0.6,
            restitution: 0.5,
        };
        let at = |local: u32, x: f32| crate::ScenePrim {
            local,
            link_root: local,
            position: [x, 128.0, 40.0],
            ..base
        };
        let prims = vec![
            at(61, 110.0),
            crate::ScenePrim {
                physical: true,
                ..at(62, 120.0)
            },
            crate::ScenePrim {
                convex: true,
                ..at(63, 130.0)
            },
            crate::ScenePrim {
                shape: crate::ScenePrimShape::Bounds { half: [0.5; 3] },
                ..at(64, 140.0)
            },
            crate::ScenePrim {
                shape: crate::ScenePrimShape::Profile(hollow_box([0.1; 3])),
                ..at(65, 150.0)
            },
        ];
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), prims).expect("sync"),
            5
        );
        let down_at = |x: f32| CameraRay {
            origin: [x, 128.0, 50.0],
            direction: [0.0, 0.0, -1.0],
            length: 30.0,
        };
        let depth = |reply: &CameraReply| f32::from_bits(reply.depth_bits);
        for (x, local) in [(110.0, 61), (120.0, 62)] {
            let side = cast_once(
                &physics,
                CameraRay {
                    origin: [x - 4.0, 128.0, 40.0],
                    direction: [1.0, 0.0, 0.0],
                    length: 4.0,
                },
            );
            assert!(side.hit && side.id == local, "{local}: {side:?}");
            assert!((depth(&side) - 3.5).abs() < 1e-3, "{local}: {side:?}");
            assert!(!cast_once(&physics, down_at(x)).hit, "{local}: the hole");
            let wall = cast_once(&physics, down_at(x + 0.4));
            assert!(wall.hit && wall.id == local, "{local}: {wall:?}");
            assert!((depth(&wall) - 9.5).abs() < 1e-3, "{local}: {wall:?}");
        }
        for (x, local, top) in [(130.0, 63, 9.5), (140.0, 64, 9.5), (150.0, 65, 9.95)] {
            let closed = cast_once(&physics, down_at(x));
            assert!(closed.hit && closed.id == local, "{local}: {closed:?}");
            assert!((depth(&closed) - top).abs() < 1e-3, "{local}: {closed:?}");
        }
        for _ in 0..20 {
            physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        }
        let still = cast_once(&physics, down_at(120.4));
        assert!((depth(&still) - 9.5).abs() < 1e-3, "{still:?}");
    }

    fn no_cuts() -> crate::PrimCuts {
        crate::PrimCuts {
            profile_begin: 0,
            profile_end: 0,
            profile_hollow: 0,
            path_twist: 0,
            path_twist_begin: 0,
            path_begin: 0,
            path_end: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
        }
    }

    #[test]
    fn a_ray_with_no_region_scene_misses() {
        let physics = crate::Physics::for_frame(1.0 / 11.0).expect("thread");
        let waiting = physics.camera_ray(down());
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        assert_eq!(waiting.recv().expect("answered"), queue_miss());
    }

    /// Pin9 `RaycastWorld` on the record harness: two static boxes, a static
    /// sphere and 32 coincident boxes over flat terrain, nine rays queued after
    /// the first simulate and answered on the next.
    /// The worker casts the same rays against its region scene.
    #[test]
    fn camera_rays_cast_live_bodies_as_recorded() {
        let text = include_str!("../../../fixtures/jolt-record/camera-cast.txt");
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        assert_eq!(value("scenario "), "camera-cast");
        assert_eq!(value("filter_bits "), CAMERA_FILTER_BITS.to_string());
        let bits = |t: &str| f32::from_bits(u32::from_str_radix(t, 16).expect("bits"));
        let terrain = bits(value("terrain "));
        let physics = unbudgeted("[Startup]\nphysics = Jolt\n");
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![terrain; cells])
            .expect("terrain");
        for line in text.lines().filter(|line| line.starts_with("shape ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let kind = match t[1] {
                "box" => crate::AnalyticKind::Box,
                "sphere" => crate::AnalyticKind::Sphere,
                other => panic!("shape {other}"),
            };
            let local: u32 = t[2].parse().expect("local");
            physics
                .add_scene_static(
                    kind,
                    [bits(t[4]), bits(t[5]), bits(t[6])],
                    [bits(t[8]), bits(t[9]), bits(t[10])],
                    local,
                )
                .expect("shape");
        }
        // The harness activates its bodies in the first simulate and queues
        // the rays at heartbeat 1, so one step has updated the broadphase
        // before the cast. Equal fractions come back in that tree's order.
        physics.heartbeat(1.0 / 11.0).expect("first heartbeat");
        let mut waiting = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("ray ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let ray = CameraRay {
                origin: [bits(t[3]), bits(t[4]), bits(t[5])],
                direction: [bits(t[7]), bits(t[8]), bits(t[9])],
                length: bits(t[11]),
            };
            let rx = physics.camera_ray(ray);
            assert!(
                rx.try_recv().is_err(),
                "{} answered before the heartbeat",
                t[1]
            );
            waiting.push((t[1].to_owned(), rx));
        }
        assert_eq!(waiting.len(), 9);
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let replies: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("reply "))
            .collect();
        assert_eq!(replies.len(), waiting.len());
        for ((name, rx), line) in waiting.into_iter().zip(replies) {
            let t: Vec<&str> = line.split(' ').collect();
            assert_eq!(t[1], name, "callback order");
            let hex = |s: &str| u32::from_str_radix(s, 16).expect("bits");
            let want = CameraReply {
                hit: t[3] == "1",
                position_bits: [hex(t[5]), hex(t[6]), hex(t[7])],
                id: t[9].parse().expect("id"),
                depth_bits: hex(t[11]),
                normal_bits: [hex(t[13]), hex(t[14]), hex(t[15])],
            };
            let got = rx.try_recv().expect("answered on the heartbeat");
            assert_eq!(got, want, "{name}");
        }
    }

    /// Pin9 `RaycastWorld` on the record harness with the region's mesher:
    /// hollow boxes cooked as a static mesh, physical cells and one CONVEX
    /// hull, a sculpt and a small hollow box as boxes, and a hollow cylinder,
    /// each cast from the side, down its middle and down its wall, and a
    /// straight half-circle, which is a half cylinder: a ray over its cut
    /// half misses and one over its solid half hits. The physical box is a
    /// lone part, so it is a dynamic body; its buoyancy is 1 in Pin9 and
    /// here, so it holds its place.
    #[test]
    fn camera_rays_cast_mesher_and_physical_prims_as_recorded() {
        let text = include_str!("../../../fixtures/jolt-record/camera-shapes.txt");
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        assert_eq!(value("scenario "), "camera-shapes");
        let hex = |t: &str| u32::from_str_radix(t, 16).expect("bits");
        let bits = |t: &str| f32::from_bits(hex(t));
        let physics = unbudgeted("[Startup]\nphysics = Jolt\n");
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![bits(value("terrain ")); cells])
            .expect("terrain");
        let mut prims = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("shape ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let at = |name: &str| t.iter().position(|w| *w == name).expect(name) + 1;
            let field = |name: &str| t[at(name)];
            let triple = |name: &str| std::array::from_fn(|i| bits(t[at(name) + i]));
            let size: [f32; 3] = triple("size");
            let profile = crate::ProfilePrim {
                profile_begin: 0,
                profile_end: 0,
                path_begin: 0,
                path_end: 0,
                profile_curve: field("profile").parse().expect("profile"),
                path_curve: field("path").parse().expect("path"),
                profile_hollow: field("hollow").parse().expect("hollow"),
                path_scale_x: 100,
                path_scale_y: 100,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_skew: 0,
                path_radius_offset: 0,
                path_revolutions: 0,
                size,
            };
            let cuts = crate::PrimCuts {
                profile_hollow: profile.profile_hollow,
                ..no_cuts()
            };
            let shape = if field("sculpt") == "1" {
                crate::ScenePrimShape::Bounds {
                    half: size.map(|side| side * 0.5),
                }
            } else if let Some(analytic) =
                crate::analytic_shape(profile.profile_curve & 0x0F, profile.path_curve, cuts, size)
            {
                crate::ScenePrimShape::Analytic(analytic)
            } else {
                crate::ScenePrimShape::Profile(profile)
            };
            prims.push(crate::ScenePrim {
                local: t[1].parse().expect("local"),
                shape,
                position: triple("pos"),
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: field("physical") == "1",
                convex: field("convex") == "1",
                shape_none: false,
                // The harness's `AddPart` sets density 1000.
                dynamics: (field("physical") == "1").then(|| crate::PrimDynamics {
                    density: 1000.0,
                    gravity_modifier: 1.0,
                    buoyancy: field("buoyancy").parse().expect("buoyancy"),
                }),
                link_root: t[1].parse().expect("local"),
                friction: 0.6,
                restitution: 0.5,
            });
        }
        assert_eq!(prims.len(), 7);
        assert!(prims.iter().any(|prim| prim.dynamics.is_some()));
        assert!(
            prims
                .iter()
                .any(|prim| matches!(prim.shape, crate::ScenePrimShape::Profile(_)))
        );
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), prims).expect("sync"),
            7
        );
        physics.heartbeat(1.0 / 11.0).expect("first heartbeat");
        let mut waiting = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("ray ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let ray = CameraRay {
                origin: [bits(t[3]), bits(t[4]), bits(t[5])],
                direction: [bits(t[7]), bits(t[8]), bits(t[9])],
                length: bits(t[11]),
            };
            waiting.push((t[1].to_owned(), physics.camera_ray(ray)));
        }
        assert_eq!(waiting.len(), 23);
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let answered: Vec<Option<CameraReply>> =
            waiting.iter().map(|(_, rx)| rx.try_recv().ok()).collect();
        let replies: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("reply "))
            .collect();
        assert_eq!(replies.len(), waiting.len());
        let mut wrong = Vec::new();
        for (((name, _), got), line) in waiting.iter().zip(answered).zip(replies) {
            let t: Vec<&str> = line.split(' ').collect();
            assert_eq!(t[1], name, "callback order");
            let want = CameraReply {
                hit: t[3] == "1",
                position_bits: [hex(t[5]), hex(t[6]), hex(t[7])],
                id: t[9].parse().expect("id"),
                depth_bits: hex(t[11]),
                normal_bits: [hex(t[13]), hex(t[14]), hex(t[15])],
            };
            let got = got.expect("answered on the heartbeat");
            if got != want {
                wrong.push(format!("{name}: got {got:?}, want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Pin9 `RaycastWorld` after a lone physical box has fallen for twelve
    /// heartbeats: the ray at its restore height misses, the ray at its
    /// current height hits it, and a ray down onto it meets its top face. The
    /// region scene steps the same dynamic body at one step per heartbeat,
    /// as the recording does, so the replies match bit for bit, the height
    /// of the top face included.
    #[test]
    fn a_camera_ray_meets_a_falling_physical_prim_where_it_is() {
        replay_fall(
            include_str!("../../../fixtures/jolt-record/camera-fall.txt"),
            "camera-fall",
            false,
        );
    }

    /// Pin9 welds a physical root and a one-metre child 3 m east of it into
    /// one compound body (`RebuildCompoundNow`, `JoltPrim.cs` 2070–2131), and
    /// the camera meets both where they have fallen: the ray at the restore
    /// height misses, a ray from the west hits the root and one from the
    /// east the child, each with its own local id.
    #[test]
    fn a_camera_ray_meets_a_falling_physical_linkset_where_it_is() {
        replay_fall(
            include_str!("../../../fixtures/jolt-record/camera-linkset.txt"),
            "camera-linkset",
            false,
        );
    }

    /// A welded linkset whose child, 2 m lower than its root, lands first:
    /// the one compound body tips onto the child's side, where two lone
    /// boxes would land level. The rays down onto the root, the child and
    /// the gap between them match Pin9's, so the compound's shape, mass and
    /// inertia are its.
    #[test]
    fn a_welded_linkset_tips_where_its_child_lands_first() {
        replay_fall(
            include_str!("../../../fixtures/jolt-record/camera-tip.txt"),
            "camera-tip",
            false,
        );
    }

    /// Two lone boxes, restitution 0.5 and 1.0, after their first bounce:
    /// the body takes the part's restitution (`SceneObjectPart.cs`
    /// 5072–5076, `JoltPrim.cs` 579–580), so the bouncier box is higher.
    #[test]
    fn a_camera_ray_meets_a_bouncing_prim_at_its_restitution() {
        replay_fall(
            include_str!("../../../fixtures/jolt-record/camera-bounce.txt"),
            "camera-bounce",
            false,
        );
    }

    /// The same boxes placed with wood's restitution and given the recorded
    /// one in place before the first heartbeat, which is what the recording
    /// does: its `Restitution` setter runs on the live actor
    /// (`SetContactMaterial`, `JoltPrim.cs` 1413–1432), whose body keeps its
    /// pose and waits for its first activation.
    #[test]
    fn a_restitution_set_in_place_bounces_as_recorded() {
        replay_fall(
            include_str!("../../../fixtures/jolt-record/camera-bounce.txt"),
            "camera-bounce",
            true,
        );
    }

    /// Replay a fall recording: place its boxes through `sync_scene_prims`,
    /// run its heartbeats at one physics step each (`PhysicsStepRate = 0`,
    /// the harness's `PhysicsRateHz = 0`), queue its rays and match every
    /// reply on the next heartbeat. With `in_place`, the boxes are placed
    /// with wood's restitution and take the recorded one through
    /// `set_scene_prim_materials` before the first heartbeat.
    fn replay_fall(text: &str, scenario: &str, in_place: bool) {
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        assert_eq!(value("scenario "), scenario);
        let hex = |t: &str| u32::from_str_radix(t, 16).expect("bits");
        let bits = |t: &str| f32::from_bits(hex(t));
        let physics = unbudgeted("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n");
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![bits(value("terrain ")); cells])
            .expect("terrain");
        let prims = fall_prims(text);
        let wanted = prims.len();
        assert!(wanted > 0);
        let placed: Vec<crate::ScenePrim> = prims
            .iter()
            .map(|prim| crate::ScenePrim {
                restitution: if in_place { 0.5 } else { prim.restitution },
                ..*prim
            })
            .collect();
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            wanted
        );
        if in_place {
            let changed: Vec<(u32, f32, f32)> = prims
                .iter()
                .filter(|prim| prim.restitution != 0.5)
                .map(|prim| (prim.local, prim.friction, prim.restitution))
                .collect();
            assert!(!changed.is_empty());
            assert_eq!(
                physics
                    .set_scene_prim_materials(changed.clone())
                    .expect("materials"),
                changed.len()
            );
        }
        let heartbeats: usize = value("heartbeats ").parse().expect("heartbeats");
        for _ in 0..heartbeats {
            physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        }
        for line in text.lines().filter_map(|line| line.strip_prefix("queued ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let local: u32 = t[0].parse().expect("local");
            let start = prims
                .iter()
                .find(|prim| prim.local == local)
                .expect("part")
                .position;
            assert!(bits(t[4]) < start[2] - 5.0, "{local} fell");
        }
        let mut waiting = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("ray ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let ray = CameraRay {
                origin: [bits(t[3]), bits(t[4]), bits(t[5])],
                direction: [bits(t[7]), bits(t[8]), bits(t[9])],
                length: bits(t[11]),
            };
            waiting.push((t[1].to_owned(), physics.camera_ray(ray)));
        }
        // The rays are answered at the top of the next heartbeat, before it
        // steps the bodies again.
        physics.heartbeat(1.0 / 11.0).expect("answering heartbeat");
        let replies: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("reply "))
            .collect();
        assert_eq!(replies.len(), waiting.len());
        let mut wrong = Vec::new();
        for ((name, rx), line) in waiting.iter().zip(replies) {
            let t: Vec<&str> = line.split(' ').collect();
            assert_eq!(t[1], name, "callback order");
            let want = CameraReply {
                hit: t[3] == "1",
                position_bits: [hex(t[5]), hex(t[6]), hex(t[7])],
                id: t[9].parse().expect("id"),
                depth_bits: hex(t[11]),
                normal_bits: [hex(t[13]), hex(t[14]), hex(t[15])],
            };
            let got = rx.try_recv().expect("answered on the next heartbeat");
            if got != want {
                wrong.push(format!("{name}: got {got:?}, want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The physical one-metre boxes a fall recording's `shape` lines place,
    /// each with buoyancy 0 and the recorded density, restitution and root.
    fn fall_prims(text: &str) -> Vec<crate::ScenePrim> {
        let bits = |t: &str| f32::from_bits(u32::from_str_radix(t, 16).expect("bits"));
        let mut prims = Vec::new();
        for line in text.lines().filter_map(|line| line.strip_prefix("shape ")) {
            let shape: Vec<&str> = line.split(' ').collect();
            let at = |name: &str| shape.iter().position(|w| *w == name).expect(name) + 1;
            let triple =
                |name: &str| -> [f32; 3] { std::array::from_fn(|i| bits(shape[at(name) + i])) };
            let size = triple("size");
            prims.push(crate::ScenePrim {
                local: shape[0].parse().expect("local"),
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: size.map(|side| side * 0.5),
                }),
                position: triple("pos"),
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: true,
                convex: false,
                shape_none: false,
                dynamics: Some(crate::PrimDynamics {
                    density: bits(shape[at("density")]),
                    gravity_modifier: 1.0,
                    buoyancy: 0.0,
                }),
                link_root: shape[at("link")].parse().expect("link"),
                friction: 0.6,
                restitution: bits(shape[at("restitution")]),
            });
        }
        prims
    }

    /// Pin9 removes the welded east child of a falling three-part linkset
    /// at heartbeat 4 and the west child at heartbeat 8 (`RemovePrim`,
    /// `Destroy` and `UnlinkChild`, then `RebuildCompoundNow` at the top of
    /// the next simulate; `JoltPrim.cs` 1003–1005 and 2044–2131). A removed
    /// child leaves the camera query at once: the rays down onto it and in
    /// from its side miss on the next heartbeat, while the root and the
    /// child still welded are hit where the linkset has fallen. With both
    /// children gone the root is a lone body again and falls on with the
    /// velocity it had (`CreateBodyInternal`, 569–574). Every reply matches
    /// Pin9's bit for bit.
    #[test]
    fn a_removed_welded_child_leaves_the_camera_query() {
        let text = include_str!("../../../fixtures/jolt-record/camera-unlink.txt");
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        assert_eq!(value("scenario "), "camera-unlink");
        let hex = |t: &str| u32::from_str_radix(t, 16).expect("bits");
        let bits = |t: &str| f32::from_bits(hex(t));
        let physics = unbudgeted("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n");
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![bits(value("terrain ")); cells])
            .expect("terrain");
        let prims = fall_prims(text);
        assert_eq!(prims.len(), 3);
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), prims).expect("sync"),
            3
        );
        let removals: Vec<(usize, u32)> = text
            .lines()
            .filter_map(|line| line.strip_prefix("remove "))
            .map(|line| {
                let (beat, local) = line.split_once(' ').expect("remove");
                (beat.parse().expect("beat"), local.parse().expect("local"))
            })
            .collect();
        assert_eq!(removals.len(), 2);
        // Each round's rays, keyed by the heartbeat after which they are queued.
        let mut rounds: Vec<(usize, Vec<(String, CameraRay)>)> = Vec::new();
        for line in text.lines() {
            if let Some(beat) = line.strip_prefix("round ") {
                rounds.push((beat.parse().expect("round"), Vec::new()));
            } else if line.starts_with("ray ") {
                let t: Vec<&str> = line.split(' ').collect();
                let ray = CameraRay {
                    origin: [bits(t[3]), bits(t[4]), bits(t[5])],
                    direction: [bits(t[7]), bits(t[8]), bits(t[9])],
                    length: bits(t[11]),
                };
                rounds
                    .last_mut()
                    .expect("a round")
                    .1
                    .push((t[1].to_owned(), ray));
            }
        }
        assert_eq!(rounds.len(), 2);
        let heartbeats: usize = value("heartbeats ").parse().expect("heartbeats");
        let mut waiting = Vec::new();
        for beat in 1..=heartbeats {
            physics.heartbeat(1.0 / 11.0).expect("heartbeat");
            for (_, local) in removals.iter().filter(|(at, _)| *at == beat) {
                assert_eq!(
                    physics
                        .sync_scene_prims(vec![*local], Vec::new())
                        .expect("remove"),
                    0
                );
            }
            for (_, rays) in rounds.iter().filter(|(at, _)| *at == beat) {
                for (name, ray) in rays {
                    let rx = physics.camera_ray(*ray);
                    assert!(
                        rx.try_recv().is_err(),
                        "{name} answered before the heartbeat"
                    );
                    waiting.push((name.clone(), rx));
                }
            }
        }
        physics.heartbeat(1.0 / 11.0).expect("answering heartbeat");
        let replies: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("reply "))
            .collect();
        assert_eq!(replies.len(), waiting.len());
        let mut wrong = Vec::new();
        for ((name, rx), line) in waiting.iter().zip(replies) {
            let t: Vec<&str> = line.split(' ').collect();
            assert_eq!(t[1], name, "callback order");
            let want = CameraReply {
                hit: t[3] == "1",
                position_bits: [hex(t[5]), hex(t[6]), hex(t[7])],
                id: t[9].parse().expect("id"),
                depth_bits: hex(t[11]),
                normal_bits: [hex(t[13]), hex(t[14]), hex(t[15])],
            };
            let got = rx.try_recv().expect("answered on the next heartbeat");
            if got != want {
                wrong.push(format!("{name}: got {got:?}, want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// One scripted backend hit. Distances are the backend's, before `from` is added.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct ScriptedHit {
        distance_bits: u32,
        id: u32,
        position_bits: [u32; 3],
        normal_bits: [u32; 3],
    }

    /// The recorded rays start inside the region, so `from` is zero and the
    /// depth is the backend distance.
    fn answer(hits: &[ScriptedHit]) -> CameraReply {
        closest(hits.iter().map(|hit| CameraHit {
            depth: f32::from_bits(hit.distance_bits),
            id: hit.id,
            position: hit.position_bits.map(f32::from_bits),
            normal: hit.normal_bits.map(f32::from_bits),
        }))
    }

    /// The scripted backend answers each cast with the next list, as
    /// `RecordingBackend.CameraScripts` does.
    struct Scripted {
        queue: std::collections::VecDeque<PendingRay>,
        scripts: std::collections::VecDeque<Vec<ScriptedHit>>,
    }

    impl Scripted {
        fn new() -> Self {
            Self {
                queue: std::collections::VecDeque::new(),
                scripts: std::collections::VecDeque::new(),
            }
        }

        fn submit(
            &mut self,
            budget_ms: f64,
            hits: &[ScriptedHit],
        ) -> std::sync::mpsc::Receiver<CameraReply> {
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(submit(&mut self.queue, budget_ms, false, down(), tx));
            if supports_ray(budget_ms) {
                self.scripts.push_back(hits.to_vec());
            }
            rx
        }
    }

    struct Case {
        phases: Vec<Phase>,
        callbacks_zero: bool,
        disabled: bool,
    }

    struct Phase {
        casts: Vec<Vec<ScriptedHit>>,
        replies: Vec<CameraReply>,
        queued: Option<usize>,
        filter: Option<u32>,
    }

    enum Clock {
        Never,
        ExpireFirst,
    }

    fn case<'a>(cases: &'a [(&str, Case)], name: &str) -> &'a Case {
        cases
            .iter()
            .find(|(found, _)| *found == name)
            .map(|(_, case)| case)
            .expect(name)
    }

    fn replay_one(case: &Case, budget_ms: f64, clock: Clock) {
        assert_eq!(case.phases.len(), 1);
        let phase = &case.phases[0];
        assert_eq!(phase.filter, Some(CAMERA_FILTER_BITS));
        let mut scripted = Scripted::new();
        let rxs: Vec<_> = phase
            .casts
            .iter()
            .map(|hits| scripted.submit(budget_ms, hits))
            .collect();
        drain_clock(&mut scripted, budget_ms, clock);
        assert_eq!(scripted.queue.len(), phase.queued.expect("queued"));
        let got: Vec<_> = rxs.iter().filter_map(|rx| rx.try_recv().ok()).collect();
        assert_eq!(got, phase.replies);
    }

    fn replay_budget(case: &Case) {
        assert_eq!(case.phases.len(), 2);
        let first = &case.phases[0];
        assert_eq!(first.filter, Some(CAMERA_FILTER_BITS));
        let mut scripted = Scripted::new();
        let rxs: Vec<_> = first
            .casts
            .iter()
            .map(|hits| scripted.submit(1.0, hits))
            .collect();
        drain_clock(&mut scripted, 1.0, Clock::ExpireFirst);
        assert_eq!(scripted.queue.len(), first.queued.expect("queued"));
        let first_reply = rxs[0].try_recv().expect("first reply");
        assert_eq!(vec![first_reply], first.replies);
        for rx in rxs.iter().skip(1) {
            assert!(rx.try_recv().is_err());
        }

        let second = &case.phases[1];
        assert_eq!(second.filter, Some(CAMERA_FILTER_BITS));
        drain_clock(&mut scripted, 1.0, Clock::Never);
        assert_eq!(scripted.queue.len(), second.queued.expect("queued"));
        let got: Vec<_> = rxs
            .iter()
            .skip(1)
            .map(|rx| rx.try_recv().expect("second reply"))
            .collect();
        assert_eq!(got, second.replies);
    }

    fn replay_disabled(case: &Case) {
        assert!(case.disabled);
        assert_eq!(case.phases.len(), 1);
        let phase = &case.phases[0];
        let mut scripted = Scripted::new();
        let rx = scripted.submit(0.0, &[]);
        assert!(scripted.queue.is_empty());
        assert_eq!(phase.queued, Some(0));
        let reply = rx.try_recv().expect("base miss");
        assert_eq!(reply, base_miss());
        assert_eq!(phase.replies, vec![reply]);
    }

    fn replay_teardown(case: &Case) {
        assert_eq!(case.phases.len(), 1);
        let phase = &case.phases[0];
        let mut scripted = Scripted::new();
        let rxs: Vec<_> = phase
            .casts
            .iter()
            .map(|hits| scripted.submit(DEFAULT_BUDGET_MS, hits))
            .collect();
        teardown(|| scripted.queue.pop_front());
        assert!(scripted.queue.is_empty());
        let got: Vec<_> = rxs
            .into_iter()
            .map(|rx| rx.try_recv().expect("teardown reply"))
            .collect();
        assert_eq!(got, phase.replies);
    }

    fn drain_clock(scripted: &mut Scripted, budget_ms: f64, clock: Clock) {
        let mut reads = 0u32;
        let Scripted { queue, scripts } = scripted;
        drain(
            || queue.pop_front(),
            budget_ms,
            || match clock {
                Clock::Never => 0,
                Clock::ExpireFirst => {
                    reads += 1;
                    if reads > 1 { 100 } else { 0 }
                }
            },
            CLOCK_FREQUENCY,
            |_| answer(&scripts.pop_front().expect("script")),
        );
    }

    fn cases(text: &str) -> Vec<(&str, Case)> {
        let mut out = Vec::new();
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let Some(name) = line.strip_prefix("case ") else {
                continue;
            };
            let mut case = Case {
                phases: Vec::new(),
                callbacks_zero: false,
                disabled: false,
            };
            let mut phase = Phase {
                casts: Vec::new(),
                replies: Vec::new(),
                queued: None,
                filter: None,
            };
            let mut open: Option<Vec<ScriptedHit>> = None;
            while let Some(line) = lines.peek().copied() {
                if line.starts_with("case ") {
                    break;
                }
                lines.next();
                if line == "callbacks 0" {
                    case.callbacks_zero = true;
                } else if line == "budget 0" {
                    case.disabled = true;
                } else if line.starts_with("phase ") {
                    if phase.queued.is_some()
                        || !phase.casts.is_empty()
                        || !phase.replies.is_empty()
                    {
                        case.phases.push(phase);
                        phase = Phase {
                            casts: Vec::new(),
                            replies: Vec::new(),
                            queued: None,
                            filter: None,
                        };
                    }
                } else if line == "cast" {
                    open = Some(Vec::new());
                } else if let Some(rest) = line.strip_prefix("hit ") {
                    let hits = open.as_mut().expect("hit");
                    hits.push(parse_hit(rest));
                } else if line == "end" {
                    phase.casts.push(open.take().expect("end"));
                } else if let Some(rest) = line.strip_prefix("filter ") {
                    phase.filter = Some(rest.parse::<u32>().expect("filter"));
                } else if let Some(rest) = line.strip_prefix("reply ") {
                    phase.replies.push(parse_reply(rest));
                } else if let Some(rest) = line.strip_prefix("queued ") {
                    phase.queued = Some(rest.parse().expect("queued"));
                }
            }
            if phase.queued.is_some() || !phase.casts.is_empty() || !phase.replies.is_empty() {
                case.phases.push(phase);
            }
            out.push((name, case));
        }
        out
    }

    fn parse_hit(text: &str) -> ScriptedHit {
        let mut parts = text.split(' ');
        let distance_bits = hex(parts.next().expect("dist"));
        let id = parts.next().expect("id").parse().expect("id");
        ScriptedHit {
            distance_bits,
            id,
            position_bits: [
                hex(parts.next().expect("x")),
                hex(parts.next().expect("y")),
                hex(parts.next().expect("z")),
            ],
            normal_bits: [
                hex(parts.next().expect("nx")),
                hex(parts.next().expect("ny")),
                hex(parts.next().expect("nz")),
            ],
        }
    }

    fn parse_reply(text: &str) -> CameraReply {
        let mut parts = text.split(' ');
        let hit = parts.next().expect("hit") == "1";
        CameraReply {
            hit,
            position_bits: [
                hex(parts.next().expect("x")),
                hex(parts.next().expect("y")),
                hex(parts.next().expect("z")),
            ],
            id: parts.next().expect("id").parse().expect("id"),
            depth_bits: hex(parts.next().expect("depth")),
            normal_bits: [
                hex(parts.next().expect("nx")),
                hex(parts.next().expect("ny")),
                hex(parts.next().expect("nz")),
            ],
        }
    }

    fn hex(text: &str) -> u32 {
        u32::from_str_radix(text, 16).expect("bits")
    }
}

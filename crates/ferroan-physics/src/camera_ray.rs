// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   Source/OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Viewer camera-ray queue.
//!
//! `RaycastWorld` (`JoltScene.cs` 2681–2690) queues one callback. A null
//! callback returns. `SupportsRayCast` (2679) is `CameraRayBudgetMs > 0`.
//! When that is false the base `RaycastWorld` (`PhysicsScene.cs` 327–329)
//! answers at once. `DrainCameraRays` (2693–2705) answers the current ray
//! before it reads the clock, then leaves the rest queued. `AnswerCameraRay`
//! (2707–2724) keeps the closest hit. `AnswerQueuedCameraRaysWithMisses`
//! (2737–2741, called from `Dispose` at 3721–3724) answers a miss. The
//! filter is `RayFilterFlags.AllPrims`, which is static, dynamic and sensor.
//! The viewer constraint plane is not this queue.

use std::sync::mpsc::Sender;

/// Waiting camera rays. Pin8's queue is unbounded. Ferroan refuses past this.
pub const CAMERA_RAY_BACKLOG: usize = 256;

/// `ToQueryFilter(RayFilterFlags.AllPrims)`: static, dynamic and sensor.
pub const CAMERA_FILTER_BITS: u32 = 22;

/// `[Jolt] CameraRayBudgetMs` default, milliseconds.
pub const DEFAULT_BUDGET_MS: f64 = 30.0;

/// Tick scale for [`budget_limit`]. One tick is one millisecond.
pub const CLOCK_FREQUENCY: i64 = 1_000;

/// One scripted backend hit. Distances are the backend's, before `from` is added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptedHit {
    pub distance_bits: u32,
    pub id: u32,
    pub position_bits: [u32; 3],
    pub normal_bits: [u32; 3],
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
    pub hits: Box<[ScriptedHit]>,
    pub reply: Sender<CameraReply>,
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

/// Closest hit by depth. Equal depths keep the earlier hit. `from` is zero
/// for a ray that starts inside the region, so depth is the backend distance.
#[must_use]
pub fn answer(hits: &[ScriptedHit]) -> CameraReply {
    let mut best: Option<&ScriptedHit> = None;
    for hit in hits {
        let depth = f32::from_bits(hit.distance_bits);
        let replace = match best {
            None => true,
            Some(current) => depth < f32::from_bits(current.distance_bits),
        };
        if replace {
            best = Some(hit);
        }
    }
    match best {
        None => queue_miss(),
        Some(hit) => CameraReply {
            hit: true,
            position_bits: hit.position_bits,
            id: hit.id,
            depth_bits: hit.distance_bits,
            normal_bits: hit.normal_bits,
        },
    }
}

/// `RaycastWorld`. A null callback does not answer. A disabled budget answers
/// the base miss and does not queue. Otherwise the ray waits.
#[cfg(test)]
fn submit(
    queue: &mut std::collections::VecDeque<PendingRay>,
    budget_ms: f64,
    null_callback: bool,
    hits: Vec<ScriptedHit>,
    reply: Sender<CameraReply>,
) -> bool {
    if null_callback {
        return false;
    }
    if !supports_ray(budget_ms) {
        let _ = reply.send(base_miss());
        return true;
    }
    queue.push_back(PendingRay {
        hits: hits.into_boxed_slice(),
        reply,
    });
    true
}

/// `DrainCameraRays`. An empty queue does not read the clock. The ray already
/// popped is answered before the elapsed check. `pop` must not return a ray
/// the caller still wants queued.
pub(crate) fn drain(
    mut pop: impl FnMut() -> Option<PendingRay>,
    budget_ms: f64,
    mut now: impl FnMut() -> i64,
    frequency: i64,
) {
    let Some(first) = pop() else {
        return;
    };
    let start = now();
    let limit = budget_limit(budget_ms, frequency);
    send_answer(first);
    if now().saturating_sub(start) > limit {
        return;
    }
    while let Some(ray) = pop() {
        send_answer(ray);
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

fn send_answer(ray: PendingRay) {
    let _ = ray.reply.send(answer(&ray.hits));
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
        assert!(
            text.contains("constraint_plane pending ScenePresence.cs 2683-2692 and 2716-2737\n")
        );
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
        assert!(!submit(&mut queue, DEFAULT_BUDGET_MS, true, Vec::new(), tx));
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
        assert_eq!(
            disabled.camera_ray(Vec::new()).try_recv().unwrap(),
            base_miss()
        );

        // A positive sub-nanosecond budget rounds to zero stopwatch ticks.
        let limited = start("0.0000001");
        let first = limited.camera_ray(Vec::new());
        let second = limited.camera_ray(Vec::new());
        limited.heartbeat(1.0 / 11.0).unwrap();
        assert_eq!(first.try_recv().unwrap(), queue_miss());
        assert!(second.try_recv().is_err());
        limited.heartbeat(1.0 / 11.0).unwrap();
        assert_eq!(second.try_recv().unwrap(), queue_miss());
    }

    #[test]
    fn a_heartbeat_answers_one_camera_ray_and_the_257th_is_a_miss() {
        let physics = crate::Physics::for_frame(1.0 / 11.0).expect("thread");
        let hit = ScriptedHit {
            distance_bits: 1.0f32.to_bits(),
            id: 42,
            position_bits: [0, 0, 0],
            normal_bits: [0, 0, 1.0f32.to_bits()],
        };
        let too_many = physics.camera_ray(vec![hit; 257]);
        assert_eq!(too_many.try_recv().unwrap(), queue_miss());
        let waiting = physics.camera_ray(vec![hit]);
        assert!(waiting.try_recv().is_err());
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let reply = waiting.recv().expect("answered");
        assert!(reply.hit);
        assert_eq!(reply.id, 42);
        assert_eq!(reply.depth_bits, 1.0f32.to_bits());

        let mut held = Vec::new();
        for _ in 0..CAMERA_RAY_BACKLOG {
            let rx = physics.camera_ray(Vec::new());
            assert!(rx.try_recv().is_err());
            held.push(rx);
        }
        let extra = physics.camera_ray(Vec::new());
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
        let mut queue = std::collections::VecDeque::new();
        let mut rxs = Vec::new();
        for hits in &phase.casts {
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(submit(&mut queue, budget_ms, false, hits.clone(), tx));
            rxs.push(rx);
        }
        drain_clock(&mut queue, budget_ms, clock);
        assert_eq!(queue.len(), phase.queued.expect("queued"));
        let mut got = Vec::new();
        for rx in rxs {
            if let Ok(reply) = rx.try_recv() {
                got.push(reply);
            }
        }
        assert_eq!(got, phase.replies);
    }

    fn replay_budget(case: &Case) {
        assert_eq!(case.phases.len(), 2);
        let first = &case.phases[0];
        assert_eq!(first.filter, Some(CAMERA_FILTER_BITS));
        let mut queue = std::collections::VecDeque::new();
        let mut rxs = Vec::new();
        for hits in &first.casts {
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(submit(&mut queue, 1.0, false, hits.clone(), tx));
            rxs.push(rx);
        }
        drain_clock(&mut queue, 1.0, Clock::ExpireFirst);
        assert_eq!(queue.len(), first.queued.expect("queued"));
        let first_reply = rxs[0].try_recv().expect("first reply");
        assert_eq!(vec![first_reply], first.replies);
        for rx in rxs.iter().skip(1) {
            assert!(rx.try_recv().is_err());
        }

        let second = &case.phases[1];
        assert_eq!(second.filter, Some(CAMERA_FILTER_BITS));
        drain_clock(&mut queue, 1.0, Clock::Never);
        assert_eq!(queue.len(), second.queued.expect("queued"));
        let mut got = Vec::new();
        for rx in rxs.into_iter().skip(1) {
            got.push(rx.try_recv().expect("second reply"));
        }
        assert_eq!(got, second.replies);
    }

    fn replay_disabled(case: &Case) {
        assert!(case.disabled);
        assert_eq!(case.phases.len(), 1);
        let phase = &case.phases[0];
        let mut queue = std::collections::VecDeque::new();
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(submit(&mut queue, 0.0, false, Vec::new(), tx));
        assert!(queue.is_empty());
        assert_eq!(phase.queued, Some(0));
        let reply = rx.try_recv().expect("base miss");
        assert_eq!(reply, base_miss());
        assert_eq!(phase.replies, vec![reply]);
    }

    fn replay_teardown(case: &Case) {
        assert_eq!(case.phases.len(), 1);
        let phase = &case.phases[0];
        let mut queue = std::collections::VecDeque::new();
        let mut rxs = Vec::new();
        for hits in &phase.casts {
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(submit(
                &mut queue,
                DEFAULT_BUDGET_MS,
                false,
                hits.clone(),
                tx
            ));
            rxs.push(rx);
        }
        teardown(|| queue.pop_front());
        assert!(queue.is_empty());
        let got: Vec<_> = rxs
            .into_iter()
            .map(|rx| rx.try_recv().expect("teardown reply"))
            .collect();
        assert_eq!(got, phase.replies);
    }

    fn drain_clock(
        queue: &mut std::collections::VecDeque<PendingRay>,
        budget_ms: f64,
        clock: Clock,
    ) {
        let mut reads = 0u32;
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

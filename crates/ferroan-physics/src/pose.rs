// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One position set and one rotation set of a static support.
//!
//! With a rider at rest, the first set makes the body kinematic
//! (`JoltPrim.Kinematic.cs` 230–257) and leaves that body where it was.
//! The next heartbeat's `StepKinematic` (397–423) moves it. A non-finite
//! position is rejected. The repeated-set series is P3.49.

use crate::{BodyEdit, BodyMotion, FlagBody, Physics, PlacedBody, StepView};
use ferroan_config::Config;

const TRACE: &str = include_str!("../../../fixtures/jolt-record/pose.txt");

fn snapshot(kind: &str, phase: &str) -> &'static str {
    TRACE
        .lines()
        .find(|line| line.starts_with(&format!("{kind} {phase} ")))
        .unwrap()
}

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let mut fields = line.split_ascii_whitespace();
    fields.find(|&s| s == name).unwrap();
    fields.next().unwrap()
}

fn floats<const N: usize>(line: &str, keys: [&str; N]) -> [f32; N] {
    keys.map(|key| f32::from_bits(u32::from_str_radix(field(line, key), 16).unwrap()))
}

fn check_support(worker: &Physics, phase: &str) -> (u32, u32) {
    check_support_with_actor(
        worker,
        phase,
        floats(snapshot("support", phase), ["qx", "qy", "qz", "qw"]),
    )
}

fn check_support_with_actor(worker: &Physics, phase: &str, actor_rotation: [f32; 4]) -> (u32, u32) {
    let s = worker.placed_views().unwrap()[0];
    let line = snapshot("support", phase);
    assert_eq!(
        s.motion == BodyMotion::Kinematic,
        field(line, "kinematic") == "1",
        "{phase}"
    );
    assert_eq!(
        s.actor_position,
        floats(line, ["px", "py", "pz"]),
        "{phase} target"
    );
    assert_eq!(
        s.actor_rotation.map(f32::to_bits),
        actor_rotation.map(f32::to_bits),
        "{phase} target rotation"
    );
    assert_eq!(
        s.position,
        floats(line, ["body_px", "body_py", "body_pz"]),
        "{phase} backend"
    );
    assert_eq!(
        s.rotation,
        floats(line, ["body_qx", "body_qy", "body_qz", "body_qw"]),
        "{phase}",
    );
    (s.id, field(line, "handle").parse().unwrap())
}

fn check_rider(s: StepView, phase: &str) -> (u32, u32) {
    let line = snapshot("box", phase);
    assert_eq!(s.awake, field(line, "awake") == "1", "{phase}");
    assert_eq!(
        s.position,
        floats(line, ["px", "py", "pz"]),
        "{phase} rider position"
    );
    assert_eq!(
        s.velocity,
        floats(line, ["vx", "vy", "vz"]),
        "{phase} rider velocity"
    );
    (s.id, field(line, "handle").parse().unwrap())
}

fn placed(physical: bool, z: f32, half: [f32; 3]) -> PlacedBody {
    PlacedBody {
        flags: FlagBody {
            physical,
            phantom: false,
            volume_detect: false,
            selected: false,
            kinematic: false,
        },
        position: [128.0, 128.0, z],
        half,
    }
}

fn occupied_support(carry_riders: bool) -> Physics {
    let config = Config::parse(&format!(
        "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\nMovedPrimsCarryRiders = {carry_riders}\n"
    ))
    .unwrap();
    let dt = 1.0 / 11.0;
    let worker = Physics::start(&config, dt as f32).unwrap();
    worker
        .create_placed(placed(false, 25.0, [2.0, 2.0, 0.5]))
        .unwrap();
    worker.create_placed(placed(true, 27.0, [0.5; 3])).unwrap();
    for _ in 0..60 {
        worker.heartbeat(dt).unwrap();
    }
    worker
}

#[test]
fn the_support_pose_matches_the_recording() {
    let worker = occupied_support(true);
    let dt = 1.0 / 11.0;
    let asleep = check_rider(worker.placed_views().unwrap()[1], "asleep");
    let before = check_support(&worker, "before");
    assert!(
        worker
            .edit_body(0, BodyEdit::Position([128.0 + 0.2, 128.0, 25.0]))
            .unwrap()
            .applied
    );
    let moved = check_support(&worker, "moved");
    assert_ne!(before.0, moved.0);
    assert_ne!(before.1, moved.1);
    let (sin, cos) = 0.05f32.sin_cos();
    assert!(
        worker
            .edit_body(0, BodyEdit::Rotation([0.0, 0.0, sin, cos]))
            .unwrap()
            .applied
    );
    assert_eq!(moved, check_support(&worker, "turned"));
    let rotation = [0.0, 0.0, sin, cos];
    for (value, phase) in [(rotation.map(|n| n * 2.0), "scaled"), (rotation, "turned")] {
        assert!(
            worker
                .edit_body(0, BodyEdit::Rotation(value))
                .unwrap()
                .applied
        );
        assert_eq!(moved, check_support(&worker, phase));
    }
    assert!(
        !worker
            .edit_body(0, BodyEdit::Position([f32::NAN, 128.0, 25.0]))
            .unwrap()
            .applied
    );
    assert_eq!(moved, check_support(&worker, "rejected"));
    assert_eq!(
        asleep,
        check_rider(worker.placed_views().unwrap()[1], "woken")
    );
    worker.heartbeat(dt).unwrap();
    assert_eq!(moved, check_support(&worker, "stepped"));
    assert_eq!(
        asleep,
        check_rider(worker.placed_views().unwrap()[1], "after")
    );
    for _ in 1..5 {
        worker.heartbeat(dt).unwrap();
    }
    assert_eq!(moved, check_support(&worker, "quiet5"));
    worker.heartbeat(dt).unwrap();
    let fixed = check_support(&worker, "quiet6");
    assert_ne!(fixed.0, moved.0);
    assert_ne!(fixed.1, moved.1);
}

#[test]
fn a_scaled_turn_on_a_moving_support_steps_with_its_unit_target() {
    for (scale, edit, step) in [
        (2., "doubled", "doubledStep"),
        (0.9, "shortened", "shortenedStep"),
    ] {
        let worker = occupied_support(true);
        let before = check_support(&worker, "before");
        worker
            .edit_body(0, BodyEdit::Position([128.2, 128., 25.]))
            .unwrap();
        let (s, c) = 0.05f32.sin_cos();
        assert!(
            worker
                .edit_body(0, BodyEdit::Rotation([0., 0., scale * s, scale * c]))
                .unwrap()
                .applied
        );
        let moved = check_support(&worker, edit);
        assert_ne!(before.0, moved.0);
        worker.heartbeat(1. / 11.).unwrap();
        assert_eq!(
            moved,
            check_support_with_actor(
                &worker,
                step,
                floats(snapshot("support", edit), ["qx", "qy", "qz", "qw"])
            )
        );
        check_rider(worker.placed_views().unwrap()[1], step);
    }
}

fn check_static_turn(rotation: [f32; 4], edit: &str, step: &str) {
    // The Pin9 recording uses the unit edit. A scaled actor edit must give the
    // same native support and rider motion while retaining its actor components.
    assert_eq!(
        rotation,
        floats(snapshot("support", edit), ["qx", "qy", "qz", "qw"])
    );
    for scale in [1.0, 0.5] {
        let worker = occupied_support(false);
        let before = check_support(&worker, "before");
        let asleep = check_rider(worker.placed_views().unwrap()[1], "asleep");
        let input = rotation.map(|v| v * scale);
        assert!(
            worker
                .edit_body(0, BodyEdit::Rotation(input))
                .unwrap()
                .applied
        );
        assert_eq!(before, check_support_with_actor(&worker, edit, input));
        worker.heartbeat(1. / 11.).unwrap();
        assert_eq!(before, check_support_with_actor(&worker, step, input));
        let views = worker.placed_views().unwrap();
        assert_eq!(views[0].motion, BodyMotion::Static);
        assert_eq!(asleep, check_rider(views[1], step));
    }
}

#[test]
fn a_unit_yaw_keeps_the_occupied_support_static() {
    let (s, c) = 0.05f32.sin_cos();
    check_static_turn([0., 0., s, c], "staticYaw", "staticYawStep");
}

#[test]
fn a_unit_tilt_matches_the_recorded_rider_motion() {
    let (s, c) = 0.3f32.sin_cos();
    check_static_turn([s, 0., 0., c], "staticTilt", "staticTiltStep");
}

#[test]
fn a_zero_substep_heartbeat_preserves_the_actor_rotation() {
    let config =
        Config::parse("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 45\n").unwrap();
    let worker = Physics::start(&config, 1. / 11.).unwrap();
    worker.create_placed(placed(true, 27., [0.5; 3])).unwrap();
    let (s, c) = 0.05f32.sin_cos();
    worker
        .edit_body(0, BodyEdit::Rotation([0., 0., 2. * s, 2. * c]))
        .unwrap();
    for (dt, count) in [(0.00001, 0), (1. / 45., 1)] {
        assert_eq!(worker.heartbeat(dt).unwrap().count, count);
        let line = TRACE
            .lines()
            .find(|l| l.starts_with(&format!("dynamic steps {count} ")))
            .unwrap();
        let view = worker.placed_views().unwrap()[0];
        assert_eq!(view.pending, field(line, "pending") == "1");
        assert_eq!(
            [view.actor_rotation[2], view.actor_rotation[3]],
            floats(line, ["qz", "qw"])
        );
    }
}

#[test]
fn oriented_support_probe_includes_avatar_markers_but_wake_only_selects_dynamic() {
    use crate::native::{BoxBody, FlagWorld, INVALID_BODY};
    use std::collections::BTreeSet;

    let worker = Physics::for_frame(1.0 / 11.0).unwrap();
    worker
        .on_thread(|| {
            let mut world = FlagWorld::open(32, -9.8, &crate::JoltConfig::default()).unwrap();
            let identity = [0.0, 0.0, 0.0, 1.0];
            let mut ids = Vec::new();
            for layer in [1, 2, 3, 4, 5, 6, 7, 8, 9] {
                let id = world.add_box(&BoxBody {
                    half: [0.1; 3],
                    position: [0.0, 1.5, 0.0],
                    layer,
                    motion: 1,
                    rotation: identity,
                    velocity: [0.0; 3],
                    angular: [0.0; 3],
                    damping: 0.02,
                    sensor: false,
                });
                assert_ne!(id, INVALID_BODY);
                ids.push(id);
            }
            let half = [2.0, 0.2, 0.2];
            let (s, c) = std::f32::consts::FRAC_PI_4.sin_cos();
            let rotated = [0.0, 0.0, s, c];
            assert!(
                world
                    .overlap_support([0.0; 3], half, identity, INVALID_BODY, true, 16)
                    .is_empty()
            );
            assert_eq!(
                world.overlap_support([0.0; 3], half, rotated, INVALID_BODY, true, 16),
                BTreeSet::from([ids[1], ids[2], ids[5]])
            );
            assert_eq!(
                world.overlap_support([0.0; 3], half, rotated, INVALID_BODY, false, 16),
                BTreeSet::from([ids[1]])
            );
            assert!(
                world
                    .overlap_support([0.0; 3], half, rotated, ids[1], false, 16)
                    .is_empty()
            );
        })
        .unwrap();
}

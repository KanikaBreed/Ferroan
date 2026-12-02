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
        floats(line, ["qx", "qy", "qz", "qw"]).map(f32::to_bits),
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
        "{phase} backend rotation"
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

#[test]
fn the_support_pose_matches_the_recording() {
    let config = Config::parse(
        "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\nMovedPrimsCarryRiders = true\n",
    )
    .unwrap();
    let dt = 1.0 / 11.0;
    let worker = Physics::start(&config, dt as f32).unwrap();
    for (physical, z, half) in [(false, 25.0, [2.0, 2.0, 0.5]), (true, 27.0, [0.5; 3])] {
        worker
            .create_placed(PlacedBody {
                flags: FlagBody {
                    physical,
                    phantom: false,
                    volume_detect: false,
                    selected: false,
                    kinematic: false,
                },
                position: [128.0, 128.0, z],
                half,
            })
            .unwrap();
    }
    for _ in 0..60 {
        worker.heartbeat(dt).unwrap();
    }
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

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One position set and one rotation set of a static support.
//!
//! With a rider at rest, the first set makes the body kinematic
//! (`JoltPrim.Kinematic.cs` 230–257) and leaves that body where it was.
//! The next heartbeat's `StepKinematic` (397–423) moves it. A non-finite
//! position is rejected. The repeated-set series is P3.49.

/// A pose set keeps the body that was already there. A zero id is not a body.
#[must_use]
pub fn body_kept(before: u32, after: u32) -> bool {
    before != 0 && before == after
}

/// A finite component is stored as the bits that were set.
#[must_use]
pub fn finite_component_kept(asked: f32, stored: f32) -> bool {
    asked.is_finite() && asked.to_bits() == stored.to_bits()
}

/// The first set of a support that has a rider makes a fixed body kinematic.
#[must_use]
pub fn kinematic_set_begins(before: u32, after: u32) -> bool {
    before == 0 && after == 1
}

/// The set leaves the body where it was. The next step moves that component.
#[must_use]
pub fn step_moves_body(before: f32, at_set: f32, after_step: f32) -> bool {
    before.is_finite()
        && at_set.to_bits() == before.to_bits()
        && after_step.is_finite()
        && after_step.to_bits() != before.to_bits()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{body_kept, finite_component_kept, kinematic_set_begins, step_moves_body};

    #[test]
    fn a_finite_set_keeps_the_bits_and_a_non_finite_set_does_not() {
        assert!(finite_component_kept(0.2, 0.2));
        assert!(!finite_component_kept(f32::NAN, 0.2));
        assert!(body_kept(4, 4));
        assert!(!body_kept(4, 5));
        assert!(!body_kept(0, 0));
        assert!(kinematic_set_begins(0, 1));
        assert!(!kinematic_set_begins(1, 1));
        assert!(step_moves_body(128.0, 128.0, 128.2));
        assert!(!step_moves_body(128.0, 128.2, 128.2));
    }

    #[test]
    fn the_support_pose_matches_the_recording() {
        let text = std::fs::read_to_string(fixture()).unwrap();
        assert!(text.contains("carriers 1\n"));
        assert_eq!(
            hex_line(&text, "gravity_z ").to_bits(),
            (-9.80665f32).to_bits()
        );
        let asked_x = hex_line(&text, "asked_x ");
        let asked = text
            .lines()
            .find(|line| line.starts_with("asked_qx "))
            .unwrap();
        let before = support(&text, "before");
        let moved = support(&text, "moved");
        let turned = support(&text, "turned");
        let rejected = support(&text, "rejected");
        let stepped = support(&text, "stepped");
        assert!(kinematic_set_begins(before.kinematic, moved.kinematic));
        assert_eq!(turned.kinematic, 1);
        assert_eq!(rejected.kinematic, 1);
        assert_eq!(stepped.kinematic, 1);
        assert!(body_kept(before.handle, before.handle));
        assert!(!body_kept(before.handle, moved.handle));
        assert!(body_kept(moved.handle, turned.handle));
        assert!(body_kept(turned.handle, rejected.handle));
        assert!(body_kept(rejected.handle, stepped.handle));
        assert!(finite_component_kept(asked_x, moved.position[0]));
        assert!(finite_component_kept(
            moved.position[0],
            rejected.position[0]
        ));
        assert!(finite_component_kept(
            rejected.position[0],
            stepped.position[0]
        ));
        assert_eq!(moved.position[1].to_bits(), before.position[1].to_bits());
        assert_eq!(moved.position[2].to_bits(), before.position[2].to_bits());
        assert!(step_moves_body(before.body_x, moved.body_x, stepped.body_x));
        assert_eq!(before.handle, 16_777_217);
        assert_eq!(moved.handle, 33_554_433);
        assert_eq!(stepped.body_x.to_bits(), 0x4300_3330);
        assert_eq!(moved.body_qw.to_bits(), 0x3F80_0000);
        assert_eq!(stepped.body_qz.to_bits(), 0x3D4C_B6C6);
        assert_eq!(stepped.body_qw.to_bits(), 0x3F7F_AE19);
        assert!(finite_component_kept(
            field(asked, "qx "),
            turned.rotation[0]
        ));
        assert!(finite_component_kept(
            field(asked, "qy "),
            turned.rotation[1]
        ));
        assert!(finite_component_kept(
            field(asked, "qz "),
            turned.rotation[2]
        ));
        assert!(finite_component_kept(
            field(asked, "qw "),
            turned.rotation[3]
        ));
        assert_ne!(before.rotation[3].to_bits(), turned.rotation[3].to_bits());
        let asleep = box_line(&text, "asleep");
        let woken = box_line(&text, "woken");
        let after = box_line(&text, "after");
        assert_eq!(asleep.handle, 16_777_218);
        assert_eq!(asleep.awake, 0);
        assert_eq!(woken.awake, 0);
        assert!(body_kept(asleep.handle, woken.handle));
        assert!(body_kept(woken.handle, after.handle));
        assert_eq!(after.awake, 1);
        assert_eq!(after.px.to_bits(), 0x4300_0740);
        assert_eq!(after.vx.to_bits(), 0x3F08_9E35);
    }

    struct SupportSnap {
        kinematic: u32,
        handle: u32,
        position: [f32; 3],
        rotation: [f32; 4],
        body_x: f32,
        body_qz: f32,
        body_qw: f32,
    }

    struct BoxSnap {
        handle: u32,
        awake: u32,
        px: f32,
        vx: f32,
    }

    fn support(text: &str, phase: &str) -> SupportSnap {
        let line = line_starting(text, &format!("support {phase} "));
        SupportSnap {
            kinematic: word(line, "kinematic ").parse().unwrap(),
            handle: word(line, "handle ").parse().unwrap(),
            position: [field(line, "px "), field(line, "py "), field(line, "pz ")],
            rotation: [
                field(line, "qx "),
                field(line, "qy "),
                field(line, "qz "),
                field(line, "qw "),
            ],
            body_x: field(line, "body_px "),
            body_qz: field(line, "body_qz "),
            body_qw: field(line, "body_qw "),
        }
    }

    fn box_line(text: &str, phase: &str) -> BoxSnap {
        let line = line_starting(text, &format!("box {phase} "));
        BoxSnap {
            handle: word(line, "handle ").parse().unwrap(),
            awake: word(line, "awake ").parse().unwrap(),
            px: field(line, "px "),
            vx: field(line, "vx "),
        }
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-record/pose.txt")
    }

    fn line_starting<'a>(text: &'a str, prefix: &str) -> &'a str {
        text.lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("{prefix}"))
    }

    fn hex_line(text: &str, key: &str) -> f32 {
        let line = text.lines().find(|line| line.starts_with(key)).unwrap();
        from_hex(&line[key.len()..])
    }

    fn field(line: &str, key: &str) -> f32 {
        from_hex(word(line, key))
    }

    fn word<'a>(line: &'a str, key: &str) -> &'a str {
        let at = line.find(key).unwrap_or_else(|| panic!("missing {key}"));
        let rest = &line[at + key.len()..];
        rest.split(' ').next().unwrap()
    }

    fn from_hex(token: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(token.trim(), 16).unwrap())
    }
}

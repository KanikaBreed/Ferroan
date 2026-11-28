// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs
//   (BodyLayer 241-245, create-time inert body 594-640,
//    ActivatePending 664-668, selection 1856-1894,
//    HoldSelected 1968-1976, ApplyCollisionLayer 2257-2267)
//   and
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   (DrainPendingActivation before the step, 2748-2811)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Create-time body flags.
//!
//! A new body is inserted asleep. A physical body is woken on the next
//! simulate unless selection is already holding it. Selection makes that
//! body kinematic and leaves it asleep, so it does not fall. Volume detect
//! is the sensor layer and wins over phantom. A phantom that is not a
//! volume detector touches terrain only. The subscriber event set is
//! P3.18a and is not required for the sensor score.

/// What the body collides with. `JoltPrim.BodyLayer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyLayer {
    /// Non-physical prim.
    Static,
    /// Physical prim.
    Dynamic,
    /// Volume detect. Reports overlap and does not resolve it.
    Sensor,
    /// Phantom. Terrain only.
    Phantom,
    /// Keyframed non-physical prim.
    MovingStatic,
}

impl BodyLayer {
    /// The C# enum name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Static => "Static",
            Self::Dynamic => "Dynamic",
            Self::Sensor => "Sensor",
            Self::Phantom => "Phantom",
            Self::MovingStatic => "MovingStatic",
        }
    }
}

/// How the body moves. `BodyMotionType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyMotion {
    /// Immovable.
    Static,
    /// Held or scripted. Gravity does not act.
    Kinematic,
    /// Full dynamics.
    Dynamic,
}

impl BodyMotion {
    /// The C# enum name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Static => "Static",
            Self::Kinematic => "Kinematic",
            Self::Dynamic => "Dynamic",
        }
    }
}

/// Flags known when the body is created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagBody {
    /// Physical prim.
    pub physical: bool,
    /// `STATUS_PHANTOM`.
    pub phantom: bool,
    /// `llVolumeDetect`. Wins over phantom.
    pub volume_detect: bool,
    /// Build-tool selection. Applied before the first simulate.
    pub selected: bool,
    /// Keyframed motion on a non-physical prim.
    pub kinematic: bool,
}

/// The body `CreateBodyInternal` inserts, after a create-time selection hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatedBody {
    /// Collision layer.
    pub layer: BodyLayer,
    /// Motion type after a create-time hold.
    pub motion: BodyMotion,
    /// Volume detect. The body reports overlap and does not resolve it.
    pub sensor: bool,
    /// Inserted asleep. `StartActive` is false.
    pub start_active: bool,
    /// Waiting for `DrainPendingActivation`. Physical bodies only.
    pub activation_pending: bool,
}

/// `DrainPendingActivation` / `ActivatePending`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wake {
    /// The pending flag is cleared for a body that was waiting.
    pub pending: bool,
    /// True when the body is activated. A selected body stays asleep.
    pub awake: bool,
}

/// Layer, motion and the inert insert. Selection is already applied.
#[must_use]
pub fn create_body(flags: FlagBody) -> CreatedBody {
    let layer = if flags.volume_detect {
        BodyLayer::Sensor
    } else if flags.phantom {
        BodyLayer::Phantom
    } else if flags.physical {
        BodyLayer::Dynamic
    } else if flags.kinematic {
        BodyLayer::MovingStatic
    } else {
        BodyLayer::Static
    };
    let motion = if flags.physical {
        if flags.selected {
            BodyMotion::Kinematic
        } else {
            BodyMotion::Dynamic
        }
    } else if flags.kinematic {
        BodyMotion::Kinematic
    } else {
        BodyMotion::Static
    };
    CreatedBody {
        layer,
        motion,
        sensor: flags.volume_detect,
        start_active: false,
        activation_pending: flags.physical,
    }
}

/// The step-thread wake. A selected physical body was stored as kinematic,
/// so it is not activated. The pending flag is cleared either way.
#[must_use]
pub fn activate_pending(body: CreatedBody) -> Wake {
    if !body.activation_pending {
        return Wake {
            pending: false,
            awake: false,
        };
    }
    Wake {
        pending: false,
        awake: body.motion == BodyMotion::Dynamic,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{FlagBody, activate_pending, create_body};
    use crate::free_flight;

    #[test]
    fn create_time_flags_match_the_recording() {
        let text = std::fs::read_to_string(fixture()).expect("body-flags");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("source_scene JoltScene.cs 2798-2819\n"));
        assert!(text.contains("source_select JoltPrim.cs 1856-1894\n"));
        assert!(text.contains("source_layer JoltPrim.cs 2257-2267\n"));
        assert_eq!(value(&text, "subscribed_required "), "0");
        let gravity = hex3(value(&text, "gravity "));
        let damping = hex1(value(&text, "linear_damping "));
        let heartbeat = hex1(value(&text, "heartbeat "));
        let steps: u32 = value(&text, "collision_steps ").parse().expect("steps");
        let solid_top = hex1(value(&text, "solid_top "));
        let phantom_bottom = hex1(value(&text, "phantom_bottom "));

        let stay0 = state(&text, "stay", 0);
        let stay9 = state(&text, "stay", 9);
        expect_created("stay", &stay0);
        assert_eq!(stay0.pos, stay9.pos);
        assert_eq!(stay9.vel, [0.0, 0.0, 0.0]);
        assert!(!stay9.awake);

        let fall0 = state(&text, "fall", 0);
        let fall1 = state(&text, "fall", 1);
        let fall9 = state(&text, "fall", 9);
        expect_created("fall", &fall0);
        let fall_wake = activate_pending(create_body(flags_of(&fall0)));
        assert!(!fall_wake.pending && fall_wake.awake);
        assert!(!fall1.pending && fall1.awake);
        assert!(fall9.pos[2] < fall0.pos[2]);
        for beat in [1_u32, 9] {
            let sample = if beat == 1 { &fall1 } else { &fall9 };
            let flight = free_flight(
                fall0.pos, fall0.vel, gravity, damping, heartbeat, steps, beat,
            );
            assert!(
                (flight.position[2] - sample.pos[2]).abs() < 0.001,
                "fall beat {beat} z"
            );
            assert!(
                (flight.velocity[2] - sample.vel[2]).abs() < 0.01,
                "fall beat {beat} vz"
            );
            assert_eq!(sample.pos[0].to_bits(), fall0.pos[0].to_bits());
            assert_eq!(sample.pos[1].to_bits(), fall0.pos[1].to_bits());
        }

        let solid0 = state(&text, "solid", 0);
        let solid9 = state(&text, "solid", 9);
        expect_created("solid", &solid0);
        assert!(solid9.pos[2] > solid_top);

        let phantom0 = state(&text, "phantom", 0);
        let phantom9 = state(&text, "phantom", 9);
        expect_created("phantom", &phantom0);
        assert!(phantom9.pos[2] < phantom_bottom);
        assert!(phantom9.pos[2] < solid9.pos[2]);

        let detect0 = state(&text, "detect", 0);
        let detect1 = state(&text, "detect", 1);
        let overlap0 = state(&text, "overlap", 0);
        let overlap1 = state(&text, "overlap", 1);
        expect_created("detect", &detect0);
        expect_created("overlap", &overlap0);
        assert!(detect1.score > 0.0 && overlap1.score > 0.0);
        assert!(!detect1.subscribed && !overlap1.subscribed);
        assert!(!detect1.wants && !overlap1.wants);
        assert_eq!(detect1.events, 0);
        assert_eq!(overlap1.events, 0);
        let detect_wake = activate_pending(create_body(flags_of(&detect0)));
        assert!(!detect_wake.pending && !detect_wake.awake);

        let held0 = state(&text, "held", 0);
        let held1 = state(&text, "held", 1);
        let held9 = state(&text, "held", 9);
        expect_created("held", &held0);
        let held_wake = activate_pending(create_body(flags_of(&held0)));
        assert!(!held_wake.pending && !held_wake.awake);
        assert!(!held1.pending && !held1.awake);
        assert_eq!(held9.pos, held0.pos);
        assert_eq!(held9.vel, [0.0, 0.0, 0.0]);
    }

    struct Sample {
        physical: bool,
        phantom: bool,
        volume: bool,
        selected: bool,
        layer: String,
        motion: String,
        pending: bool,
        awake: bool,
        subscribed: bool,
        wants: bool,
        score: f32,
        events: u32,
        pos: [f32; 3],
        vel: [f32; 3],
    }

    fn expect_created(name: &str, sample: &Sample) {
        let created = create_body(flags_of(sample));
        assert_eq!(created.layer.name(), sample.layer, "{name} layer");
        assert_eq!(created.motion.name(), sample.motion, "{name} motion");
        assert_eq!(created.sensor, sample.volume, "{name} sensor");
        assert!(!created.start_active, "{name} start");
        assert_eq!(created.activation_pending, sample.pending, "{name} pending");
        assert_eq!(sample.pending, sample.physical, "{name} pending physical");
        assert!(!sample.awake, "{name} birth awake");
    }

    fn flags_of(sample: &Sample) -> FlagBody {
        FlagBody {
            physical: sample.physical,
            phantom: sample.phantom,
            volume_detect: sample.volume,
            selected: sample.selected,
            kinematic: false,
        }
    }

    fn state(text: &str, name: &str, beat: u32) -> Sample {
        let prefix = format!("state {name} beat {beat} ");
        let line = text
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing {prefix}"));
        let tok: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(tok.len(), 40, "{line}");
        Sample {
            physical: bit(tok[7]),
            phantom: bit(tok[9]),
            volume: bit(tok[11]),
            selected: bit(tok[13]),
            layer: tok[15].to_string(),
            motion: tok[17].to_string(),
            pending: bit(tok[21]),
            awake: bit(tok[23]),
            subscribed: bit(tok[25]),
            wants: bit(tok[27]),
            score: hex1(tok[29]),
            events: tok[31].parse().expect("events"),
            pos: [hex1(tok[33]), hex1(tok[34]), hex1(tok[35])],
            vel: [hex1(tok[37]), hex1(tok[38]), hex1(tok[39])],
        }
    }

    fn bit(text: &str) -> bool {
        match text {
            "1" => true,
            "0" => false,
            _ => panic!("bit {text}"),
        }
    }

    fn value<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .unwrap_or_else(|| panic!("missing {key}"))
    }

    fn hex1(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).expect("hex"))
    }

    fn hex3(text: &str) -> [f32; 3] {
        let mut parts = text.split_whitespace();
        [
            hex1(parts.next().expect("x")),
            hex1(parts.next().expect("y")),
            hex1(parts.next().expect("z")),
        ]
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-record/body-flags.txt")
    }
}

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

/// One body handed to [`StepOwner::insert`].
///
/// `half` is half the size on each axis. The owner integrates and resolves.
/// It does not subscribe to script collision events.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedBody {
    /// Create-time flags.
    pub flags: FlagBody,
    /// World position, metres.
    pub position: [f32; 3],
    /// Half-extent, metres.
    pub half: [f32; 3],
}

/// Pose, wake and raw contact after a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepView {
    /// World position.
    pub position: [f32; 3],
    /// Linear velocity.
    pub velocity: [f32; 3],
    /// Awake after the last wake or step.
    pub awake: bool,
    /// Still waiting for `DrainPendingActivation`.
    pub pending: bool,
    /// Raw overlap score. Script events are not this score.
    pub score: f32,
    /// Script collision callbacks. This owner never subscribes, so this stays 0.
    pub events: u32,
    /// `SubscribedEvents`. Stays false on this row.
    pub subscribed: bool,
    /// Layer after create.
    pub layer: BodyLayer,
    /// Motion after create.
    pub motion: BodyMotion,
}

#[derive(Clone, Copy, Debug)]
struct Live {
    created: CreatedBody,
    position: [f32; 3],
    velocity: [f32; 3],
    awake: bool,
    pending: bool,
    score: f32,
    events: u32,
    subscribed: bool,
    half: [f32; 3],
}

impl Live {
    fn view(self) -> StepView {
        StepView {
            position: self.position,
            velocity: self.velocity,
            awake: self.awake,
            pending: self.pending,
            score: self.score,
            events: self.events,
            subscribed: self.subscribed,
            layer: self.created.layer,
            motion: self.created.motion,
        }
    }
}

/// The bodies this row steps.
///
/// A dynamic body uses the free-flight substep. A solid pair resolves when
/// the mover's bottom crosses the other's top. A phantom does not, unless
/// [`StepOwner::phantom_contact`] is set. A sensor overlap sets the raw score
/// and does not count a script event. A selected body stays kinematic and asleep.
#[derive(Clone, Debug)]
pub struct StepOwner {
    bodies: Vec<Live>,
    gravity: [f32; 3],
    damping: f32,
    heartbeat: f32,
    collision_steps: u32,
    /// Overlap with a volume detector sets [`StepView::score`]. Off, the score stays 0.
    pub sensor_detection: bool,
    /// A phantom resolves against a solid the way a solid does.
    pub phantom_contact: bool,
}

impl StepOwner {
    /// Gravity is metres per second squared. `heartbeat` is one simulate.
    /// `collision_steps` slices that simulate.
    #[must_use]
    pub fn new(gravity: [f32; 3], damping: f32, heartbeat: f32, collision_steps: u32) -> Self {
        Self {
            bodies: Vec::new(),
            gravity,
            damping,
            heartbeat,
            collision_steps,
            sensor_detection: true,
            phantom_contact: false,
        }
    }

    /// Insert one asleep body and return its create-time view.
    pub fn insert(&mut self, placed: PlacedBody) -> StepView {
        let created = create_body(placed.flags);
        let body = Live {
            created,
            position: placed.position,
            velocity: [0.0; 3],
            awake: false,
            pending: created.activation_pending,
            score: 0.0,
            events: 0,
            subscribed: false,
            half: placed.half,
        };
        let view = body.view();
        self.bodies.push(body);
        view
    }

    /// One simulate: wake pending bodies, then `collision_steps` substeps.
    pub fn heartbeat(&mut self) {
        for body in &mut self.bodies {
            if body.pending {
                let wake = activate_pending(body.created);
                body.pending = wake.pending;
                body.awake = wake.awake;
            }
        }
        let steps = self.collision_steps;
        let dt = self.heartbeat / steps as f32;
        if steps > 0
            && self.heartbeat.is_finite()
            && self.heartbeat > 0.0
            && dt.is_finite()
            && dt > 0.0
        {
            let damp = (1.0 - self.damping * dt).max(0.0);
            for _ in 0..steps {
                self.integrate(dt, damp);
                self.resolve();
            }
        }
        self.score_overlaps();
    }

    /// Views in insert order.
    #[must_use]
    pub fn views(&self) -> Vec<StepView> {
        self.bodies.iter().copied().map(Live::view).collect()
    }

    fn integrate(&mut self, dt: f32, damp: f32) {
        for body in &mut self.bodies {
            if body.created.motion != BodyMotion::Dynamic || !body.awake {
                continue;
            }
            for axis in 0..3 {
                body.velocity[axis] += dt * self.gravity[axis];
                body.velocity[axis] *= damp;
                body.position[axis] += body.velocity[axis] * dt;
            }
        }
    }

    fn resolve(&mut self) {
        let count = self.bodies.len();
        for i in 0..count {
            if self.bodies[i].created.motion != BodyMotion::Dynamic || !self.bodies[i].awake {
                continue;
            }
            for j in 0..count {
                if i != j {
                    self.resolve_pair(i, j);
                }
            }
        }
    }

    fn resolve_pair(&mut self, mover: usize, other: usize) {
        if self.bodies[mover].created.sensor || self.bodies[other].created.sensor {
            return;
        }
        let mover_phantom = self.bodies[mover].created.layer == BodyLayer::Phantom;
        let other_phantom = self.bodies[other].created.layer == BodyLayer::Phantom;
        if (mover_phantom || other_phantom) && !self.phantom_contact {
            return;
        }
        let pos_i = self.bodies[mover].position;
        let half_i = self.bodies[mover].half;
        let pos_j = self.bodies[other].position;
        let half_j = self.bodies[other].half;
        if (pos_i[0] - pos_j[0]).abs() >= half_i[0] + half_j[0]
            || (pos_i[1] - pos_j[1]).abs() >= half_i[1] + half_j[1]
        {
            return;
        }
        let top = pos_j[2] + half_j[2];
        let bottom = pos_i[2] - half_i[2];
        if bottom < top && pos_i[2] >= pos_j[2] {
            self.bodies[mover].position[2] = top + half_i[2];
            if self.bodies[mover].velocity[2] < 0.0 {
                self.bodies[mover].velocity[2] = 0.0;
            }
        }
    }

    fn score_overlaps(&mut self) {
        for body in &mut self.bodies {
            body.score = 0.0;
        }
        if !self.sensor_detection {
            return;
        }
        let count = self.bodies.len();
        for i in 0..count {
            for j in (i + 1)..count {
                let sensor = self.bodies[i].created.sensor || self.bodies[j].created.sensor;
                if !sensor {
                    continue;
                }
                let a = self.bodies[i];
                let b = self.bodies[j];
                let overlaps = (a.position[0] - b.position[0]).abs() < a.half[0] + b.half[0]
                    && (a.position[1] - b.position[1]).abs() < a.half[1] + b.half[1]
                    && (a.position[2] - b.position[2]).abs() < a.half[2] + b.half[2];
                if overlaps {
                    self.bodies[i].score = 1.0;
                    self.bodies[j].score = 1.0;
                }
            }
        }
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

    use super::{
        BodyLayer, BodyMotion, FlagBody, PlacedBody, StepOwner, activate_pending, create_body,
    };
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

    /// The four outcomes are this owner's step, not the recorded sample positions.
    /// Sensor detection off leaves the overlap score at 0. Phantom contact on
    /// stops the crossing. Neither path subscribes to script events.
    #[test]
    fn stepped_flags_come_from_the_owner() {
        let text = std::fs::read_to_string(fixture()).expect("body-flags");
        let gravity = hex3(value(&text, "gravity "));
        let damping = hex1(value(&text, "linear_damping "));
        let heartbeat = hex1(value(&text, "heartbeat "));
        let steps: u32 = value(&text, "collision_steps ").parse().expect("steps");
        let solid_top = hex1(value(&text, "solid_top "));
        let phantom_bottom = hex1(value(&text, "phantom_bottom "));

        let mut owner = scene(gravity, damping, heartbeat, steps);
        place_flags(&mut owner);
        let born = owner.views();
        assert!(!born[3].awake && born[3].pending);
        assert_eq!(born[3].motion, BodyMotion::Dynamic);
        assert_eq!(born[5].layer, BodyLayer::Phantom);
        assert_eq!(born[6].layer, BodyLayer::Sensor);
        assert_eq!(born[8].motion, BodyMotion::Kinematic);
        assert_eq!(born[3].events, 0);
        assert!(!born[3].subscribed);

        owner.heartbeat();
        let beat1 = owner.views();
        assert!(beat1[6].score > 0.0 && beat1[7].score > 0.0);
        assert_eq!(beat1[6].events, 0);
        assert_eq!(beat1[7].events, 0);
        assert!(!beat1[6].subscribed && !beat1[7].subscribed);
        assert!(!beat1[8].awake);
        assert_eq!(beat1[8].position[2].to_bits(), 30.5f32.to_bits());

        for _ in 0..8 {
            owner.heartbeat();
        }
        let beat9 = owner.views();
        assert!(
            beat9[3].position[2] > solid_top,
            "solid {}",
            beat9[3].position[2]
        );
        assert!(
            beat9[5].position[2] < phantom_bottom,
            "phantom {}",
            beat9[5].position[2]
        );
        assert!(beat9[5].position[2] < beat9[3].position[2]);
        assert_eq!(beat9[8].position[2].to_bits(), 30.5f32.to_bits());
        assert_eq!(beat9[8].velocity, [0.0, 0.0, 0.0]);
        assert!(!beat9[8].awake);
        assert_eq!(beat9[5].events, 0);
        assert!(!beat9[5].subscribed);

        let mut quiet = scene(gravity, damping, heartbeat, steps);
        quiet.sensor_detection = false;
        place_flags(&mut quiet);
        quiet.heartbeat();
        let missed = quiet.views();
        assert_eq!(missed[6].score, 0.0);
        assert_eq!(missed[7].score, 0.0);
        assert_eq!(missed[6].events, 0);

        let mut blocking = scene(gravity, damping, heartbeat, steps);
        blocking.phantom_contact = true;
        place_flags(&mut blocking);
        for _ in 0..9 {
            blocking.heartbeat();
        }
        let stopped = blocking.views();
        assert!(stopped[5].position[2] > phantom_bottom);
        assert_eq!(stopped[5].events, 0);
        assert!(!stopped[5].subscribed);
    }

    fn scene(gravity: [f32; 3], damping: f32, heartbeat: f32, steps: u32) -> StepOwner {
        StepOwner::new(gravity, damping, heartbeat, steps)
    }

    fn place_flags(owner: &mut StepOwner) {
        let box_half = [0.5, 0.5, 0.5];
        let slab = [1.5, 1.5, 0.25];
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [40.0, 40.0, 30.0],
            half: box_half,
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [80.0, 40.0, 30.5],
            half: box_half,
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [120.0, 40.0, 27.75],
            half: slab,
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [120.0, 40.0, 30.0],
            half: box_half,
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: false,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [160.0, 40.0, 27.75],
            half: slab,
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: true,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [160.0, 40.0, 30.0],
            half: box_half,
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: false,
                phantom: true,
                volume_detect: true,
                selected: false,
                kinematic: false,
            },
            position: [40.0, 120.0, 40.0],
            half: [2.0, 2.0, 2.0],
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [40.0, 120.0, 40.0],
            half: [0.25, 0.25, 0.25],
        });
        owner.insert(PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: true,
                kinematic: false,
            },
            position: [80.0, 120.0, 30.5],
            half: box_half,
        });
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

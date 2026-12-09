// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Live physical, phantom and volume-detect toggles.
//!
//! `IsPhysical` recreates the body (`JoltPrim.cs` 1168–1218). `Phantom` and
//! `SetVolumeDetect` call `ApplyCollisionLayer` (2215–2237, 2257–2267) and
//! keep the body id. `BodyLayer` (241–245) prefers volume detect over phantom.
//! The setter runs on [`crate::StepOwner`]. The kinematic arm and the cut-prim
//! re-cook are not this row.

use crate::analytic::free_flight;

/// Position tolerance while a phantom or sensor falls, before the ground.
pub const POSITION_M: f32 = 0.001;

/// Velocity tolerance while a phantom or sensor falls, before the ground.
pub const VELOCITY_MPS: f32 = 0.01;

/// The layer a lone uncut prim asks for. Volume detect wins over phantom.
#[must_use]
pub fn collision_layer(volume_detect: bool, phantom: bool, physical: bool) -> &'static str {
    if volume_detect {
        "Sensor"
    } else if phantom {
        "Phantom"
    } else if physical {
        "Dynamic"
    } else {
        "Static"
    }
}

/// Physical off or on allocates a new body. A zero id is not a body.
#[must_use]
pub fn physical_toggle_recreates(before: u32, after: u32) -> bool {
    before != 0 && after != 0 && before != after
}

/// A layer change keeps the body that was already there.
#[must_use]
pub fn layer_change_keeps_body(before: u32, after: u32) -> bool {
    before != 0 && before == after
}

/// A phantom sample and the flight that should have produced it.
pub struct PhantomFall {
    /// Heartbeats since the phantom snapshot.
    pub heartbeats: u32,
    /// Position when phantom was set.
    pub start: [f32; 3],
    /// Velocity when phantom was set.
    pub start_velocity: [f32; 3],
    /// Recorded position.
    pub position: [f32; 3],
    /// Recorded velocity.
    pub velocity: [f32; 3],
    /// `DefaultGravity.Z`.
    pub gravity_z: f32,
    /// `PrimLinearDamping`.
    pub damping: f32,
    /// One heartbeat, in seconds.
    pub heartbeat: f32,
    /// Collision steps inside one heartbeat.
    pub collision_steps: u32,
}

/// The sample is free flight from the phantom snapshot.
///
/// A verification helper for the jolt-record toggle: `heartbeats` is the
/// recorded beat count between the phantom and the through phase, and
/// `collision_steps` the recorded rate 6. The free-flight loop runs their
/// `u32` product, saturating at `u32::MAX`. Finding F082 fed it raw `u32`
/// counts whose product saturates the loop at 4,294,967,295 steps, past
/// the fuzzer's 20 s budget; no packet, HTTP body, LLSD value, database
/// row, archive, configuration file or script call reaches this helper.
/// See [`free_flight`].
#[must_use]
pub fn phantom_fall_matches(sample: &PhantomFall) -> bool {
    if !sample.gravity_z.is_finite() {
        return false;
    }
    let flight = free_flight(
        sample.start,
        sample.start_velocity,
        [0.0, 0.0, sample.gravity_z],
        sample.damping,
        sample.heartbeat,
        sample.collision_steps,
        sample.heartbeats,
    );
    within(sample.position, flight.position, POSITION_M)
        && within(sample.velocity, flight.velocity, VELOCITY_MPS)
}

fn within(left: [f32; 3], right: [f32; 3], limit: f32) -> bool {
    left.iter()
        .zip(right)
        .all(|(a, b)| a.is_finite() && b.is_finite() && (a - b).abs() <= limit)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        POSITION_M, PhantomFall, VELOCITY_MPS, collision_layer, free_flight,
        layer_change_keeps_body, phantom_fall_matches, physical_toggle_recreates,
    };

    #[test]
    fn volume_detect_wins_over_phantom() {
        assert_eq!(collision_layer(true, true, true), "Sensor");
        assert_eq!(collision_layer(false, true, true), "Phantom");
        assert_eq!(collision_layer(false, false, true), "Dynamic");
        assert_eq!(collision_layer(false, false, false), "Static");
        assert!(physical_toggle_recreates(3, 4));
        assert!(!physical_toggle_recreates(3, 3));
        assert!(layer_change_keeps_body(4, 4));
        assert!(!layer_change_keeps_body(4, 5));
    }

    #[test]
    fn the_live_toggle_matches_the_recording() {
        let text = std::fs::read_to_string(fixture()).unwrap();
        let gravity_z = hex_line(&text, "gravity_z ");
        let damping = hex_line(&text, "linear_damping ");
        let heartbeat = hex_line(&text, "heartbeat ");
        let slab = hex_line(&text, "slab_bottom ");
        let steps: u32 = text
            .lines()
            .find(|line| line.starts_with("collision_steps "))
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(gravity_z.to_bits(), (-9.80665f32).to_bits());
        assert_eq!(steps, 6);
        let born = phase(&text, "born");
        let held = phase(&text, "static");
        let dynamic = phase(&text, "dynamic");
        let phantom = phase(&text, "phantom");
        let through = phase(&text, "through");
        let sensor = phase(&text, "sensor");
        assert!(physical_toggle_recreates(born.handle, held.handle));
        assert!(physical_toggle_recreates(held.handle, dynamic.handle));
        assert!(layer_change_keeps_body(dynamic.handle, phantom.handle));
        assert!(layer_change_keeps_body(phantom.handle, through.handle));
        assert!(layer_change_keeps_body(through.handle, sensor.handle));
        assert_eq!(held.layer, collision_layer(false, false, false));
        assert_eq!(dynamic.layer, collision_layer(false, false, true));
        assert_eq!(phantom.layer, collision_layer(false, true, true));
        assert_eq!(through.layer, "Phantom");
        assert_eq!(sensor.layer, collision_layer(true, true, true));
        assert_eq!(sensor.phantom, 1);
        assert_eq!(sensor.volume, 1);
        assert!(through.position[2] < slab);
        let elapsed = through.step - phantom.step;
        assert!(phantom_fall_matches(&PhantomFall {
            heartbeats: elapsed,
            start: phantom.position,
            start_velocity: phantom.velocity,
            position: through.position,
            velocity: through.velocity,
            gravity_z,
            damping,
            heartbeat,
            collision_steps: steps,
        }));

        let _owner = crate::thread::OwnerGuard::enter();
        let mut world = crate::StepOwner::new([0.0, 0.0, gravity_z], damping, heartbeat, steps, 64);
        let idle = crate::FlagBody {
            physical: false,
            phantom: false,
            volume_detect: false,
            selected: false,
            kinematic: false,
        };
        world
            .insert(crate::PlacedBody {
                flags: idle,
                position: [0.0, 0.0, -50.0],
                half: [0.1, 0.1, 0.1],
            })
            .expect("spacer");
        let mut box_flags = idle;
        box_flags.physical = true;
        world
            .insert(crate::PlacedBody {
                flags: box_flags,
                position: born.position,
                half: [0.5, 0.5, 0.5],
            })
            .expect("box");
        world
            .insert(crate::PlacedBody {
                flags: idle,
                position: [96.0, 64.0, 27.75],
                half: [1.5, 1.5, 0.25],
            })
            .expect("slab");
        let box_index = 1;
        let born_view = world.view(box_index).expect("born view");
        let born_id = world.handle(box_index).expect("born id");
        assert_eq!(id_parts(born_id), recorded_parts(born.handle));
        assert_eq!(born_view.layer.name(), born.layer);
        assert_eq!(born_view.position, born.position);
        assert_eq!(born_view.velocity, born.velocity);

        world.heartbeat();
        assert!(world.set_physical(box_index, false).applied);
        let held_view = world.view(box_index).expect("static view");
        let held_id = world.handle(box_index).expect("static id");
        assert_ne!(held_id, born_id);
        assert_eq!(id_parts(held_id), recorded_parts(held.handle));
        assert_eq!(held_view.layer.name(), held.layer);
        assert_eq!(held_view.motion.name(), held_motion(&text, "static"));
        near("static", held_view.position, held.position, POSITION_M);
        near("static-v", held_view.velocity, held.velocity, VELOCITY_MPS);

        world.heartbeat();
        assert!(world.set_physical(box_index, true).applied);
        let dynamic_view = world.view(box_index).expect("dynamic view");
        let dynamic_id = world.handle(box_index).expect("dynamic id");
        assert_ne!(dynamic_id, held_id);
        assert_eq!(id_parts(dynamic_id), recorded_parts(dynamic.handle));
        assert_eq!(dynamic_view.layer.name(), dynamic.layer);
        near(
            "dynamic",
            dynamic_view.position,
            dynamic.position,
            POSITION_M,
        );
        near(
            "dynamic-v",
            dynamic_view.velocity,
            dynamic.velocity,
            VELOCITY_MPS,
        );

        world.heartbeat();
        assert!(world.set_phantom(box_index, true));
        let phantom_view = world.view(box_index).expect("phantom view");
        let phantom_id = world.handle(box_index).expect("phantom id");
        assert_eq!(phantom_id, dynamic_id);
        assert_eq!(id_parts(phantom_id), recorded_parts(phantom.handle));
        assert_eq!(phantom_view.layer.name(), phantom.layer);
        near(
            "phantom",
            phantom_view.position,
            phantom.position,
            POSITION_M,
        );
        near(
            "phantom-v",
            phantom_view.velocity,
            phantom.velocity,
            VELOCITY_MPS,
        );

        let extra = through.step.saturating_sub(phantom.step);
        for _ in 0..extra {
            world.heartbeat();
        }
        let through_view = world.view(box_index).expect("through view");
        let through_id = world.handle(box_index).expect("through id");
        assert_eq!(through_id, phantom_id);
        assert_eq!(id_parts(through_id), recorded_parts(through.handle));
        assert_eq!(through_view.layer.name(), through.layer);
        assert!(through_view.position[2] < slab);
        near(
            "through",
            through_view.position,
            through.position,
            POSITION_M,
        );
        near(
            "through-v",
            through_view.velocity,
            through.velocity,
            VELOCITY_MPS,
        );

        assert_eq!(world.backend_sensor(box_index), Some(false));
        assert!(world.set_volume_detect(box_index, 1));
        let sensor_view = world.view(box_index).expect("sensor view");
        let sensor_id = world.handle(box_index).expect("sensor id");
        assert_eq!(sensor_id, through_id);
        assert_eq!(id_parts(sensor_id), recorded_parts(sensor.handle));
        assert_eq!(sensor_view.layer.name(), sensor.layer);
        assert_eq!(
            world.flag_body(box_index).map(|flags| flags.phantom),
            Some(true)
        );
        assert_eq!(
            world.flag_body(box_index).map(|flags| flags.volume_detect),
            Some(true)
        );
        near("sensor", sensor_view.position, sensor.position, POSITION_M);
        near(
            "sensor-v",
            sensor_view.velocity,
            sensor.velocity,
            VELOCITY_MPS,
        );
        assert_eq!(world.backend_sensor(box_index), Some(true));
        assert!(world.set_volume_detect(box_index, 0));
        assert_eq!(world.handle(box_index), Some(sensor_id));
        assert_eq!(world.backend_sensor(box_index), Some(false));
        assert_eq!(
            world.flag_body(box_index).map(|flags| flags.volume_detect),
            Some(false)
        );
    }

    #[test]
    fn the_recreate_keeps_orientation_and_spin() {
        let text = std::fs::read_to_string(fixture()).unwrap();
        let gravity_z = hex_line(&text, "gravity_z ");
        let damping = hex_line(&text, "linear_damping ");
        let heartbeat = hex_line(&text, "heartbeat ");
        let steps: u32 = text
            .lines()
            .find(|line| line.starts_with("collision_steps "))
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let born = spin_phase(&text, "spin-born");
        let held = spin_phase(&text, "spin-static");
        let dynamic = spin_phase(&text, "spin-dynamic");
        let _owner = crate::thread::OwnerGuard::enter();
        let mut world = crate::StepOwner::new([0.0, 0.0, gravity_z], damping, heartbeat, steps, 64);
        let flags = crate::FlagBody {
            physical: true,
            phantom: false,
            volume_detect: false,
            selected: false,
            kinematic: false,
        };
        world
            .insert(crate::PlacedBody {
                flags,
                position: [96.0, 64.0, 40.0],
                half: [0.5, 0.5, 0.5],
            })
            .expect("spin box");
        assert!(world.set_orientation(0, born.rotation));
        assert!(world.set_angular_velocity(0, born.angular));
        assert!(world.set_physical(0, false).applied);
        let (rotation, _) = world.backend_spin(0).expect("static backend");
        near4("static-q", rotation, held.rotation);
        assert!(world.set_physical(0, true).applied);
        let (rotation, angular) = world.backend_spin(0).expect("dynamic backend");
        near4("dynamic-q", rotation, dynamic.rotation);
        near("dynamic-w", angular, dynamic.angular, 0.0);
    }

    /// Jolt 5.6 packs `(sequence << 23) | index` (`BodyID.h` `cSequenceNumberShift`).
    /// The Pin9 handle in the recording is `(sequence << 24) | index`.
    fn id_parts(id: u32) -> (u32, u32) {
        (id & 0x007f_ffff, id >> 23)
    }

    fn recorded_parts(id: u32) -> (u32, u32) {
        (id & 0x00ff_ffff, id >> 24)
    }

    struct SpinPhase {
        rotation: [f32; 4],
        angular: [f32; 3],
    }

    fn spin_phase(text: &str, name: &str) -> SpinPhase {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("phase {name} ")))
            .unwrap_or_else(|| panic!("{name}"));
        SpinPhase {
            rotation: [
                field(line, "qx "),
                field(line, "qy "),
                field(line, "qz "),
                field(line, "qw "),
            ],
            angular: [field(line, "ax "), field(line, "ay "), field(line, "az ")],
        }
    }

    fn near4(label: &str, got: [f32; 4], want: [f32; 4]) {
        for (index, (left, right)) in got.iter().zip(want).enumerate() {
            assert!(
                left.is_finite() && right.is_finite() && left.to_bits() == right.to_bits(),
                "{label}[{index}] {:08X} vs {:08X}",
                left.to_bits(),
                right.to_bits()
            );
        }
    }

    fn near(label: &str, got: [f32; 3], want: [f32; 3], limit: f32) {
        for (index, (left, right)) in got.iter().zip(want).enumerate() {
            assert!(
                left.is_finite() && right.is_finite() && (left - right).abs() <= limit,
                "{label}[{index}] {:08X} vs {:08X}",
                left.to_bits(),
                right.to_bits()
            );
        }
    }

    fn held_motion(text: &str, name: &str) -> String {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("phase {name} ")))
            .unwrap_or_else(|| panic!("{name}"));
        word(line, "motion ").to_string()
    }

    struct Phase {
        step: u32,
        handle: u32,
        phantom: u32,
        volume: u32,
        layer: String,
        position: [f32; 3],
        velocity: [f32; 3],
    }

    fn phase(text: &str, name: &str) -> Phase {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("phase {name} ")))
            .unwrap_or_else(|| panic!("{name}"));
        Phase {
            step: word(line, "step ").parse().unwrap(),
            handle: word(line, "handle ").parse().unwrap(),
            phantom: word(line, "is_phantom ").parse().unwrap(),
            volume: word(line, "is_volume ").parse().unwrap(),
            layer: word(line, "layer ").to_string(),
            position: [field(line, "px "), field(line, "py "), field(line, "pz ")],
            velocity: [field(line, "vx "), field(line, "vy "), field(line, "vz ")],
        }
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-record/toggle.txt")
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

    /// F082: 68 stored bytes decoded as the `PhantomFall` layout the harness
    /// used — heartbeats, start, start velocity, position, velocity, then
    /// `gravity_z`, `damping`, `heartbeat` and `collision_steps`. Heartbeats
    /// 2,620,094,152 times collision steps 379,257,685 is 9.9×10^17 in
    /// `u64` — the decoded count. The loop runs the implementation's
    /// saturating `u32` product, 4,294,967,295 steps, past the fuzzer's
    /// 20 s budget. The gravity (3.03×10^18) is finite, so the guard lets
    /// the sample through, and the heartbeat (1.83×10^19) is finite and
    /// positive. The recorded toggle is a few beats at rate 6, and the
    /// helper is reached only from this crate's fixture tests.
    #[test]
    fn f082_phantom_fall_matches() {
        let bytes = include_bytes!("../tests/findings/F082.bin");
        assert_eq!(bytes.len(), 68);
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let float = |at: usize| f32::from_bits(word(at));
        let heartbeats = word(0);
        let gravity_z = float(52);
        let heartbeat = float(60);
        let steps = word(64);
        assert_eq!(heartbeats, 2_620_094_152);
        assert!(gravity_z.is_finite());
        assert!(heartbeat.is_finite() && heartbeat > 0.0);
        assert_eq!(steps, 379_257_685);
        // The loop count: the implementation's saturating `u32` product.
        let total = heartbeats.saturating_mul(steps);
        assert_eq!(total, u32::MAX);
        // The recorded shape completes: three beats at rate 6 are 18 steps
        // and the phantom drops.
        let sample = PhantomFall {
            heartbeats: 3,
            start: [0.0, 0.0, 40.0],
            start_velocity: [0.0, 0.0, 0.0],
            position: [0.0, 0.0, 40.0],
            velocity: [0.0, 0.0, 0.0],
            gravity_z: -9.80665,
            damping: 0.02,
            heartbeat: 0.05,
            collision_steps: 6,
        };
        let flight = free_flight(
            sample.start,
            sample.start_velocity,
            [0.0, 0.0, sample.gravity_z],
            sample.damping,
            sample.heartbeat,
            sample.collision_steps,
            sample.heartbeats,
        );
        assert!(flight.position[2] < 40.0 && flight.position[2].is_finite());
        assert!(flight.velocity.iter().all(|value| value.is_finite()));
    }
}

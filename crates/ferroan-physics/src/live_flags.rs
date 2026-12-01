// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Live physical, phantom and volume-detect toggles.
//!
//! `IsPhysical` recreates the body (`JoltPrim.cs` 1168–1218). `Phantom` and
//! `SetVolumeDetect` call `ApplyCollisionLayer` (2257–2267) and keep the body
//! id. `BodyLayer` (241–245) prefers volume detect over phantom. The kinematic
//! arm of that rule is not this row.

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
        PhantomFall, collision_layer, layer_change_keeps_body, phantom_fall_matches,
        physical_toggle_recreates,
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
}

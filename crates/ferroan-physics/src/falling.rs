// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Three boxes falling under the script gravity factor, before contact.
//!
//! The factor is `ScriptGravityFactor` (`JoltPrim.cs` 1813–1819) after
//! `LegacyBuoyancy` (`HalcyonBasicForces.cs` 100–104). A factor of 0 stays
//! on the start pose. Any other factor uses the free-flight envelope: 1 mm
//! and 0.01 m/s. Water is not an input.

use crate::analytic::free_flight;

/// Position tolerance before contact.
pub const POSITION_M: f32 = 0.001;

/// Velocity tolerance before contact.
pub const VELOCITY_MPS: f32 = 0.01;

/// One recorded pose and the flight that should have produced it.
pub struct FallingSample {
    /// `ScriptGravityFactor` after `LegacyBuoyancy`.
    pub factor: f32,
    /// Heartbeats since the box was released.
    pub heartbeats: u32,
    /// Position at heartbeat 0.
    pub start: [f32; 3],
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

/// The sample is the free-flight pose for `factor` after `heartbeats`.
#[must_use]
pub fn falling_sample_matches(sample: &FallingSample) -> bool {
    if !sample.factor.is_finite() || !sample.gravity_z.is_finite() {
        return false;
    }
    let flight = free_flight(
        sample.start,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, sample.gravity_z * sample.factor],
        sample.damping,
        sample.heartbeat,
        sample.collision_steps,
        sample.heartbeats,
    );
    if sample.factor == 0.0 {
        return sample.position == flight.position && sample.velocity == flight.velocity;
    }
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

    use super::{FallingSample, falling_sample_matches};
    use crate::gravity::{GravityScale, legacy_buoyancy, script_gravity_factor};

    #[test]
    fn a_zero_factor_stays_and_a_full_factor_drops() {
        let start = [40.0, 64.0, 40.0];
        let gravity = f32::from_bits(0xC11C_E80A);
        let damping = f32::from_bits(0x3CA3_D70A);
        let heartbeat = f32::from_bits(0x3DBA_2E8C);
        assert!(falling_sample_matches(&FallingSample {
            factor: 0.0,
            heartbeats: 2,
            start,
            position: start,
            velocity: [0.0, 0.0, 0.0],
            gravity_z: gravity,
            damping,
            heartbeat,
            collision_steps: 6,
        }));
        assert!(!falling_sample_matches(&FallingSample {
            factor: 1.0,
            heartbeats: 2,
            start,
            position: start,
            velocity: [0.0, 0.0, 0.0],
            gravity_z: gravity,
            damping,
            heartbeat,
            collision_steps: 6,
        }));
    }

    #[test]
    fn the_three_boxes_match_the_recording_before_contact() {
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
        assert_eq!(gravity_z.to_bits(), (-9.80665f32).to_bits());
        assert_eq!(steps, 6);
        let scale = GravityScale {
            max_linear: 500.0,
            step_rate: 1000.0,
            gravity_length: gravity_z.abs(),
        };
        for name in ["full", "half", "seam"] {
            for step in 0..=2 {
                let line = text
                    .lines()
                    .find(|line| line.starts_with(&format!("box {name} step {step} ")))
                    .unwrap_or_else(|| panic!("{name} {step}"));
                let input = field(line, "input ");
                let stored = field(line, "stored ");
                assert_eq!(stored.to_bits(), legacy_buoyancy(input).to_bits());
                let factor = script_gravity_factor(stored, 1.0, scale);
                let start = [field(line, "sx "), field(line, "sy "), field(line, "sz ")];
                let position = [field(line, "px "), field(line, "py "), field(line, "pz ")];
                let velocity = [field(line, "vx "), field(line, "vy "), field(line, "vz ")];
                assert!(
                    falling_sample_matches(&FallingSample {
                        factor,
                        heartbeats: step,
                        start,
                        position,
                        velocity,
                        gravity_z,
                        damping,
                        heartbeat,
                        collision_steps: steps,
                    }),
                    "{name} step {step} factor {factor}"
                );
            }
        }
        let seam = text
            .lines()
            .find(|line| line.starts_with("box seam step 0 "))
            .unwrap();
        assert_eq!(field(seam, "input ").to_bits(), 0.977f32.to_bits());
        assert_eq!(field(seam, "stored ").to_bits(), 1.0f32.to_bits());
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-record/falling.txt")
    }

    fn hex_line(text: &str, key: &str) -> f32 {
        let line = text
            .lines()
            .find(|line| line.starts_with(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        from_hex(&line[key.len()..])
    }

    fn field(line: &str, key: &str) -> f32 {
        let at = line.find(key).unwrap_or_else(|| panic!("missing {key}"));
        let rest = &line[at + key.len()..];
        let token = rest.split(' ').next().unwrap();
        from_hex(token)
    }

    fn from_hex(token: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(token.trim(), 16).unwrap())
    }
}

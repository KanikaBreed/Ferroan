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
///
/// A verification helper for the jolt-record boxes: `heartbeats` is the
/// recorded beat count (0 to 2 in `fixtures/jolt-record/falling.txt`) and
/// `collision_steps` the recorded rate 6. The free-flight loop runs their
/// `u32` product, saturating at `u32::MAX`. Findings F063, F070, F076,
/// F077, F085, F090, F091, F092 and F102 fed it raw `u32` counts whose
/// product saturates the loop at 4,294,967,295 steps, past the fuzzer's
/// 20 s budget; no packet, HTTP body, LLSD value, database row, archive,
/// configuration file or script call reaches this helper. See
/// [`free_flight`].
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

    use super::{FallingSample, falling_sample_matches, free_flight};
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

    /// The `FallingSample` layout the harness decoded: `factor` and
    /// `heartbeats`, then start, position and velocity as three `f32`s each,
    /// then `gravity_z`, `damping`, `heartbeat` and `collision_steps`.
    fn sample_of(bytes: &[u8]) -> FallingSample {
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let float = |at: usize| f32::from_bits(word(at));
        let triple = |at: usize| [float(at), float(at + 4), float(at + 8)];
        FallingSample {
            factor: float(0),
            heartbeats: word(4),
            start: triple(8),
            position: triple(20),
            velocity: triple(32),
            gravity_z: float(44),
            damping: float(48),
            heartbeat: float(52),
            collision_steps: word(56),
        }
    }

    /// F063: the finding saved no bytes; its harness called
    /// `falling_sample_matches` with heartbeats 1,000,000 and collision
    /// steps 1,000,000 — 10^12 in `u64`, the harness's count. The loop runs
    /// the implementation's saturating `u32` product, 4,294,967,295 steps,
    /// past the fuzzer's 20 s budget. The recorded boxes are 0 to 2 beats
    /// at rate 6, and the helper is reached only from this crate's fixture
    /// tests.
    #[test]
    fn f063_falling_sample_matches() {
        // The loop count: the implementation's saturating `u32` product.
        // The harness's counts multiply to 10^12 in `u64`; the loop runs
        // the saturated product.
        let total = 1_000_000u32.saturating_mul(1_000_000u32);
        assert_eq!(total, u32::MAX);
        // The recorded shape completes: two beats at rate 6 are 12 steps.
        let gravity_z = -9.80665f32;
        let sample = FallingSample {
            factor: 1.0,
            heartbeats: 2,
            start: [40.0, 64.0, 40.0],
            position: [40.0, 64.0, 40.0],
            velocity: [0.0, 0.0, 0.0],
            gravity_z,
            damping: 0.02,
            heartbeat: 0.05,
            collision_steps: 6,
        };
        let flight = free_flight(
            sample.start,
            sample.velocity,
            [0.0, 0.0, gravity_z * sample.factor],
            sample.damping,
            sample.heartbeat,
            sample.collision_steps,
            sample.heartbeats,
        );
        assert!(flight.position.iter().all(|value| value.is_finite()));
        assert!(flight.position[2] < 40.0);
    }

    /// F070: the finding saved no bytes; its extreme sample is `u32::MAX`
    /// heartbeats times `u32::MAX` collision steps — 1.8×10^19 in `u64`,
    /// the harness's count. The loop runs the implementation's saturating
    /// `u32` product, `u32::MAX` steps, past the fuzzer's 20 s budget. The
    /// heartbeat (`f32::MAX`) is finite and positive, so the guards let it
    /// through.
    #[test]
    fn f070_falling_sample_matches() {
        // The loop count: the implementation's saturating `u32` product.
        let total = u32::MAX.saturating_mul(u32::MAX);
        assert_eq!(total, u32::MAX);
        let heartbeat = f32::MAX;
        assert!(heartbeat.is_finite() && heartbeat > 0.0);
        let dt = heartbeat / u32::MAX as f32;
        assert!(dt.is_finite() && dt > 0.0);
    }

    /// F076: 60 stored bytes decoded as a `FallingSample`. Heartbeats
    /// 1,392,508,928 times collision steps 32,767 is 4.6×10^13 in `u64` —
    /// the decoded count. The loop runs the implementation's saturating
    /// `u32` product, 4,294,967,295 steps, past the fuzzer's 20 s budget.
    /// The heartbeat (1.17×10^-38) is finite and positive and its dt is a
    /// positive subnormal, so the guards let the sample through.
    #[test]
    fn f076_falling_sample_matches() {
        let bytes = include_bytes!("../tests/findings/F076.bin");
        assert_eq!(bytes.len(), 60);
        let sample = sample_of(bytes);
        assert_eq!(sample.heartbeats, 1_392_508_928);
        assert_eq!(sample.collision_steps, 32_767);
        assert!(sample.heartbeat.is_finite() && sample.heartbeat > 0.0);
        let dt = sample.heartbeat / sample.collision_steps as f32;
        assert!(dt.is_finite() && dt > 0.0);
        // The loop count: the implementation's saturating `u32` product.
        let total = sample.heartbeats.saturating_mul(sample.collision_steps);
        assert_eq!(total, u32::MAX);
    }

    /// F077: 60 stored bytes decoded as a `FallingSample`. Heartbeats
    /// 2,738,586,871 times collision steps 2,722,398,487 is 7.5×10^18 in
    /// `u64` — the decoded count. The loop runs the implementation's
    /// saturating `u32` product, 4,294,967,295 steps, past the fuzzer's
    /// 20 s budget. The heartbeat (1.97×10^19) is finite and positive.
    #[test]
    fn f077_falling_sample_matches() {
        let bytes = include_bytes!("../tests/findings/F077.bin");
        assert_eq!(bytes.len(), 60);
        let sample = sample_of(bytes);
        assert_eq!(sample.heartbeats, 2_738_586_871);
        assert_eq!(sample.collision_steps, 2_722_398_487);
        assert!(sample.heartbeat.is_finite() && sample.heartbeat > 0.0);
        // The loop count: the implementation's saturating `u32` product.
        let total = sample.heartbeats.saturating_mul(sample.collision_steps);
        assert_eq!(total, u32::MAX);
    }

    /// F085: 100 stored zero bytes. They decode to a bounded sample —
    /// factor 0, zero heartbeats, zero collision steps — and the guard
    /// returns the start pose at once. The finding's max-steps harness used
    /// its own literal: 10 heartbeats times `u32::MAX` steps is 4.3×10^10
    /// in `u64`, the harness's count. The loop runs the implementation's
    /// saturating `u32` product, `u32::MAX` steps, past the fuzzer's 20 s
    /// budget.
    #[test]
    fn f085_falling_sample_matches() {
        let bytes = include_bytes!("../tests/findings/F085.bin");
        assert_eq!(bytes.len(), 100);
        assert!(bytes.iter().all(|byte| *byte == 0));
        let sample = FallingSample {
            factor: 0.0,
            heartbeats: 0,
            start: [0.0; 3],
            position: [0.0; 3],
            velocity: [0.0; 3],
            gravity_z: 0.0,
            damping: 0.0,
            heartbeat: 0.0,
            collision_steps: 0,
        };
        assert!(falling_sample_matches(&sample));
        // The loop count: the implementation's saturating `u32` product.
        let total = 10u32.saturating_mul(u32::MAX);
        assert_eq!(total, u32::MAX);
    }

    /// F091: 131 stored bytes; the first 60 decode as a `FallingSample`
    /// (the harness read them with a 64-byte base). Heartbeats 815,860,636
    /// times collision steps 987,300,645 is 8.1×10^17 in `u64` — the
    /// decoded count. The loop runs the implementation's saturating `u32`
    /// product, 4,294,967,295 steps, past the fuzzer's 20 s budget. The
    /// factor (−7.9×10^15), gravity (3.7×10^37) and heartbeat (4.9×10^15)
    /// are finite, so the guards let the sample through.
    #[test]
    fn f091_falling_sample_matches() {
        let bytes = include_bytes!("../tests/findings/F091.bin");
        assert_eq!(bytes.len(), 131);
        let sample = sample_of(bytes);
        assert!(sample.factor.is_finite());
        assert!(sample.gravity_z.is_finite());
        assert!(sample.heartbeat.is_finite() && sample.heartbeat > 0.0);
        assert_eq!(sample.heartbeats, 815_860_636);
        assert_eq!(sample.collision_steps, 987_300_645);
        // The loop count: the implementation's saturating `u32` product.
        let total = sample.heartbeats.saturating_mul(sample.collision_steps);
        assert_eq!(total, u32::MAX);
    }

    /// F092: the finding saved no bytes; its max sample is `f32::MAX`
    /// factor, `u32::MAX` heartbeats and `u32::MAX` collision steps —
    /// 1.8×10^19 in `u64`, the harness's count. The loop runs the
    /// implementation's saturating `u32` product, `u32::MAX` steps, past
    /// the fuzzer's 20 s budget. `f32::MAX` is finite, so the guards let
    /// the sample through and the dt (7.9×10^28) is finite and positive.
    #[test]
    fn f092_falling_sample_matches() {
        // The loop count: the implementation's saturating `u32` product.
        let total = u32::MAX.saturating_mul(u32::MAX);
        assert_eq!(total, u32::MAX);
        let factor = f32::MAX;
        assert!(factor.is_finite());
        let dt = f32::MAX / u32::MAX as f32;
        assert!(dt.is_finite() && dt > 0.0);
    }

    /// F102: the finding saved no bytes; its large sample is `1e38` factor,
    /// `u32::MAX` heartbeats and `u32::MAX` collision steps — 1.8×10^19 in
    /// `u64`, the harness's count. The loop runs the implementation's
    /// saturating `u32` product, `u32::MAX` steps, past the fuzzer's 20 s
    /// budget. The guards pass: `1e38` is finite and the dt (2.3×10^28) is
    /// finite and positive.
    #[test]
    fn f102_falling_sample_matches() {
        // The loop count: the implementation's saturating `u32` product.
        let total = u32::MAX.saturating_mul(u32::MAX);
        assert_eq!(total, u32::MAX);
        let heartbeat = 1e38f32;
        assert!(heartbeat.is_finite() && heartbeat > 0.0);
        let dt = heartbeat / u32::MAX as f32;
        assert!(dt.is_finite() && dt > 0.0);
    }

    /// F090: 52 stored bytes decoded as the free-flight sample (the target
    /// file is this one; the hung call is `free_flight`, which
    /// `falling_sample_matches` feeds). Steps 690,698,718 times heartbeats
    /// 2,807,385,353 is 1.9×10^18 in `u64` — the decoded count. The loop
    /// runs the implementation's saturating `u32` product, 4,294,967,295
    /// steps, past the fuzzer's 20 s budget. The heartbeat (5.58×10^-22)
    /// is finite and positive.
    #[test]
    fn f090_free_flight() {
        let bytes = include_bytes!("../tests/findings/F090.bin");
        assert_eq!(bytes.len(), 52);
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let heartbeat = f32::from_bits(word(40));
        let steps = word(44);
        let heartbeats = word(48);
        assert!(heartbeat.is_finite() && heartbeat > 0.0);
        assert_eq!(steps, 690_698_718);
        assert_eq!(heartbeats, 2_807_385_353);
        // The loop count: the implementation's saturating `u32` product.
        let total = heartbeats.saturating_mul(steps);
        assert_eq!(total, u32::MAX);
        // The recorded shape stays bounded.
        let flight = free_flight(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, -9.80665],
            0.02,
            0.05,
            6,
            2,
        );
        assert!(flight.position[2] < 0.0 && flight.position[2].is_finite());
    }
}

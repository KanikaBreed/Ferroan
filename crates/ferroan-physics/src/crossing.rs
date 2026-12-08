// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Ordinary-prim crossing failure and leaving the simulation.
//!
//! `CrossingFailure` (`JoltPrim.cs` 944–955) runs only while the prim is parked
//! for a crossing. X and Y move to 0.5 m inside the region. Z is lifted 0.2 m
//! and clamped to the simulation band. Linear velocity becomes zero. The
//! actor's cached angular velocity is not written. When `Unpark` puts the
//! parked body back, the body's linear and angular velocities are both set to
//! zero (`JoltPrim.cs` 873–877). A missing parked body returns before those
//! body writes. This port does not cook the replacement. Stopping a vehicle's
//! motors is P3.84. A crossing that succeeds is Phase 4.
//!
//! `LeaveOutOfBounds` (902–908) keeps X and Y, clamps Z to the body band, copies
//! the orientation it was given, and zeros both velocities. `LeaveEngine` sets
//! the away flag and removes a valid body. It does not park that body.

/// `Constants.MinSimulationHeight`.
pub const MIN_SIMULATION_HEIGHT: f32 = -100.0;
/// `Constants.MaxSimulationHeight`.
pub const MAX_SIMULATION_HEIGHT: f32 = 50_000.0;
/// `JoltPrim.MinBodyZ`.
pub const MIN_BODY_Z: f32 = -100.0;
/// `JoltPrim.MaxBodyZ`.
pub const MAX_BODY_Z: f32 = 100_000.0;

const EDGE_MARGIN: f32 = 0.5;
const FAILURE_LIFT: f32 = 0.2;

/// Why the prim is out of the simulation, from `JoltPrim.Away`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionAway {
    /// The body is in the scene.
    None,
    /// Parked while a crossing is in progress.
    Crossing,
    /// Removed after it left the body band.
    OutOfBounds,
}

/// Pose `CrossingFailure` reads and writes.
///
/// `parked` is the body held aside. A valid parked body whose shape still
/// matches is restored. A missing parked body still updates the pose and asks
/// for a new body. A region whose interior is empty is a separate error and
/// writes nothing.
#[derive(Clone, Copy, Debug)]
pub struct EdgePrim {
    /// Scene width in metres. The interior edge is this value minus 0.5.
    pub region_x: i32,
    /// Scene depth in metres.
    pub region_y: i32,
    /// `_away` before the call.
    pub away: RegionAway,
    /// `_position`.
    pub position: [f32; 3],
    /// `_velocity`. Failure sets this to zero. An ignored call keeps it.
    pub linear: [f32; 3],
    /// `_rotationalVelocity`. Failure does not write the actor cache. Restoring
    /// a parked body also zeros that body's angular velocity in the backend.
    pub angular: [f32; 3],
    /// `_body` after the call. A restore copies the parked id. A rebuild keeps
    /// the current id, which these cases leave at 0.
    pub body: u32,
    /// `_parkedBody`. Restoring it clears this id.
    pub parked: u32,
}

/// Pose `LeaveOutOfBounds` reads and writes.
#[derive(Clone, Copy, Debug)]
pub struct BoundsPrim {
    /// `_position`. Only Z is clamped.
    pub position: [f32; 3],
    /// `_orientation`. The call copies the orientation it was given.
    pub orientation: [f32; 4],
    /// `_velocity`. The call sets this to zero.
    pub linear: [f32; 3],
    /// `_rotationalVelocity`. The call sets this to zero.
    pub angular: [f32; 3],
    /// `_away` after `LeaveEngine`.
    pub away: RegionAway,
    /// `_body`. A valid body is removed.
    pub body: u32,
    /// `_parkedBody`. This call does not park.
    pub parked: u32,
    /// `RemoveBody` ran.
    pub removed: bool,
}

/// What `Unpark` did with the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unpark {
    /// The prim was not crossing, so the call wrote nothing.
    Unchanged,
    /// The parked body is the prim's body again.
    Restored,
    /// The parked body was gone. The pose is updated and a new body is requested.
    /// This port does not cook that body.
    Rebuild,
}

/// `Math.Clamp` rejects a region whose interior is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossingError {
    /// `0.5` is greater than `region - 0.5`.
    InvalidRegion,
}

/// `CrossingFailure`. [`CrossingError::InvalidRegion`] is the `Math.Clamp`
/// throw, before any pose write. A missing parked body is [`Unpark::Rebuild`]
/// after the pose write.
pub fn crossing_failure(mut prim: EdgePrim) -> Result<(EdgePrim, Unpark), CrossingError> {
    if prim.away != RegionAway::Crossing {
        return Ok((prim, Unpark::Unchanged));
    }
    let x_max = (prim.region_x as f32) - EDGE_MARGIN;
    let y_max = (prim.region_y as f32) - EDGE_MARGIN;
    if EDGE_MARGIN > x_max || EDGE_MARGIN > y_max {
        return Err(CrossingError::InvalidRegion);
    }
    prim.position[0] = prim.position[0].clamp(EDGE_MARGIN, x_max);
    prim.position[1] = prim.position[1].clamp(EDGE_MARGIN, y_max);
    prim.position[2] =
        (prim.position[2] + FAILURE_LIFT).clamp(MIN_SIMULATION_HEIGHT, MAX_SIMULATION_HEIGHT);
    prim.linear = [0.0; 3];
    prim.away = RegionAway::None;
    let outcome = if prim.parked == 0 {
        Unpark::Rebuild
    } else {
        prim.body = prim.parked;
        prim.parked = 0;
        Unpark::Restored
    };
    Ok((prim, outcome))
}

/// `LeaveOutOfBounds`. X and Y stay. Z uses the body band, which is wider than
/// the simulation band. A valid body is removed, not parked.
#[must_use]
pub fn leave_out_of_bounds(mut prim: BoundsPrim, orientation: [f32; 4]) -> BoundsPrim {
    prim.position[2] = prim.position[2].clamp(MIN_BODY_Z, MAX_BODY_Z);
    prim.orientation = orientation;
    prim.linear = [0.0; 3];
    prim.angular = [0.0; 3];
    prim.away = RegionAway::OutOfBounds;
    if prim.body != 0 {
        prim.removed = true;
        prim.body = 0;
    }
    prim
}

#[cfg(test)]
mod tests {
    use super::{
        BoundsPrim, CrossingError, EdgePrim, MAX_BODY_Z, MAX_SIMULATION_HEIGHT, MIN_BODY_Z,
        MIN_SIMULATION_HEIGHT, RegionAway, Unpark, crossing_failure, leave_out_of_bounds,
    };
    use sha2::{Digest, Sha256};

    #[test]
    fn crossing_clamps_match_the_pinned_prim() {
        let root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file");
        let manifest = std::fs::read_to_string(root.join("manifest.txt")).expect("manifest");
        assert!(manifest.lines().any(|line| line == "crossing"));
        assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs\n"));
        let text = std::fs::read_to_string(root.join("crossing/edge.txt")).expect("edge");
        assert!(text.contains("method CrossingFailure\n"));
        assert!(text.contains("method LeaveOutOfBounds\n"));
        assert!(text.contains("source JoltPrim.cs 902-908\n"));
        assert!(text.contains("source JoltPrim.cs 944-955\n"));
        assert!(text.contains("native not_called\n"));
        assert!(text.contains("byte_order little-endian\n"));
        let header = text.split("\ncase ").next().expect("header");
        assert_eq!(
            hex(field(header, "min_simulation_height ")),
            MIN_SIMULATION_HEIGHT.to_bits()
        );
        assert_eq!(
            hex(field(header, "max_simulation_height ")),
            MAX_SIMULATION_HEIGHT.to_bits()
        );
        assert_eq!(hex(field(header, "min_body_z ")), MIN_BODY_Z.to_bits());
        assert_eq!(hex(field(header, "max_body_z ")), MAX_BODY_Z.to_bits());
        assert_eq!(hex(field(header, "lift ")), 0.2f32.to_bits());
        assert_eq!(hex(field(header, "edge ")), 0.5f32.to_bits());

        let mut digest = Sha256::new();
        let mut cases = 0u32;
        for case in text.split("\ncase ").skip(1) {
            let name = case.lines().next().expect("case name");
            let kind = field(case, "kind ");
            let threw = field(case, "threw ");
            let region = field(case, "region ");
            let mut region_words = region.split_whitespace();
            let region_x: i32 = region_words
                .next()
                .expect("region x")
                .parse()
                .expect("region x");
            let region_y: i32 = region_words
                .next()
                .expect("region y")
                .parse()
                .expect("region y");
            match kind {
                "failure" | "failure-throw" => {
                    let prim = EdgePrim {
                        region_x,
                        region_y,
                        away: away(field(case, "before_away ")),
                        position: vec3(field(case, "before_position ")),
                        linear: vec3(field(case, "before_linear ")),
                        angular: vec3(field(case, "before_angular ")),
                        body: field(case, "before_body ").parse().expect("body"),
                        parked: field(case, "before_parked ").parse().expect("parked"),
                    };
                    let replay = crossing_failure(prim);
                    if kind == "failure-throw" {
                        assert!(
                            matches!(replay, Err(CrossingError::InvalidRegion)),
                            "{name}"
                        );
                        assert_eq!(threw, "ArgumentException");
                        assert_eq!(field(case, "rebuilds "), "0", "{name}");
                        assert_eq!(
                            field(case, "before_position "),
                            field(case, "after_position ")
                        );
                        assert_eq!(field(case, "before_linear "), field(case, "after_linear "));
                        assert_eq!(
                            field(case, "before_angular "),
                            field(case, "after_angular ")
                        );
                        assert_eq!(field(case, "before_away "), field(case, "after_away "));
                        assert_eq!(field(case, "removed "), "false");
                        cases += 1;
                        continue;
                    }
                    let (replay, outcome) = replay.expect(name);
                    assert_eq!(threw, "none");
                    let expect_rebuilds = match outcome {
                        Unpark::Rebuild => "1",
                        Unpark::Unchanged | Unpark::Restored => "0",
                    };
                    assert_eq!(field(case, "rebuilds "), expect_rebuilds, "{name}");
                    assert_eq!(
                        bits3(replay.position),
                        field(case, "after_position "),
                        "{name}"
                    );
                    assert_eq!(bits3(replay.linear), field(case, "after_linear "), "{name}");
                    assert_eq!(
                        bits3(replay.angular),
                        field(case, "after_angular "),
                        "{name}"
                    );
                    assert_eq!(away_name(replay.away), field(case, "after_away "), "{name}");
                    assert_eq!(
                        replay.body.to_string(),
                        field(case, "after_body "),
                        "{name}"
                    );
                    assert_eq!(
                        replay.parked.to_string(),
                        field(case, "after_parked "),
                        "{name}"
                    );
                    assert_eq!(field(case, "removed "), "false", "{name}");
                    hash_words(&mut digest, &replay.position);
                    hash_words(&mut digest, &replay.linear);
                    hash_words(&mut digest, &replay.angular);
                    let orientation = vec4(field(case, "after_orientation "));
                    assert_eq!(
                        bits4(orientation),
                        field(case, "before_orientation "),
                        "{name}"
                    );
                    hash_words(&mut digest, &orientation);
                }
                "bounds" => {
                    let orientation = vec4(field(case, "before_orientation "));
                    let given = vec4(field(case, "after_orientation "));
                    let prim = BoundsPrim {
                        position: vec3(field(case, "before_position ")),
                        orientation,
                        linear: vec3(field(case, "before_linear ")),
                        angular: vec3(field(case, "before_angular ")),
                        away: away(field(case, "before_away ")),
                        body: field(case, "before_body ").parse().expect("body"),
                        parked: field(case, "before_parked ").parse().expect("parked"),
                        removed: false,
                    };
                    let replay = leave_out_of_bounds(prim, given);
                    assert_eq!(threw, "none");
                    assert_eq!(
                        bits3(replay.position),
                        field(case, "after_position "),
                        "{name}"
                    );
                    assert_eq!(bits3(replay.linear), field(case, "after_linear "), "{name}");
                    assert_eq!(
                        bits3(replay.angular),
                        field(case, "after_angular "),
                        "{name}"
                    );
                    assert_eq!(
                        bits4(replay.orientation),
                        field(case, "after_orientation "),
                        "{name}"
                    );
                    assert_eq!(away_name(replay.away), field(case, "after_away "), "{name}");
                    assert_eq!(
                        replay.body.to_string(),
                        field(case, "after_body "),
                        "{name}"
                    );
                    assert_eq!(
                        replay.parked.to_string(),
                        field(case, "after_parked "),
                        "{name}"
                    );
                    assert_eq!(
                        if replay.removed { "true" } else { "false" },
                        field(case, "removed ")
                    );
                    assert_eq!(field(case, "rebuilds "), "0", "{name}");
                    hash_words(&mut digest, &replay.position);
                    hash_words(&mut digest, &replay.linear);
                    hash_words(&mut digest, &replay.angular);
                    hash_words(&mut digest, &replay.orientation);
                }
                other => panic!("kind {other}"),
            }
            cases += 1;
        }
        assert_eq!(cases, 11);
        let got = digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>();
        assert_eq!(got, field(header, "digest "));
    }

    /// F112: the recorded input is 20 bytes
    /// (`00000080003c00006fe9f4b306ca3d80003c0000`). The generated harness
    /// decodes it with its own reader and calls `leave_out_of_bounds`
    /// 20 000 times. That function is loop-free and allocation-free, so the
    /// recorded timeout is an artifact of the harness, not of this module.
    /// This test decodes the input once with the finding's reader, checks
    /// the documented contract on the result, and then runs 20 000 calls to
    /// show the function completes far inside any budget.
    #[test]
    fn f112_leave_out_of_bounds_completes() {
        /// The finding's reader, restricted to the methods the decode uses.
        struct Cur<'a> {
            b: &'a [u8],
            i: usize,
        }

        impl<'a> Cur<'a> {
            fn new(b: &'a [u8]) -> Self {
                Cur { b, i: 0 }
            }

            fn take(&mut self, n: usize) -> &'a [u8] {
                let start = self.i.min(self.b.len());
                let end = (start + n).min(self.b.len());
                self.i = end;
                &self.b[start..end]
            }

            fn byte(&mut self) -> u8 {
                match self.take(1).first() {
                    Some(v) => *v,
                    None => 0,
                }
            }

            fn u32(&mut self) -> u32 {
                let taken = self.take(4);
                let mut buf = [0u8; 4];
                for (k, slot) in buf.iter_mut().enumerate() {
                    *slot = *taken.get(k).unwrap_or(&0);
                }
                u32::from_le_bytes(buf)
            }

            fn f32(&mut self) -> f32 {
                f32::from_bits(self.u32())
            }
        }

        fn away_of(b: u8) -> RegionAway {
            match b % 3 {
                0 => RegionAway::None,
                1 => RegionAway::Crossing,
                _ => RegionAway::OutOfBounds,
            }
        }

        fn bounds_from(c: &mut Cur<'_>) -> (BoundsPrim, [f32; 4]) {
            let prim = BoundsPrim {
                position: [c.f32(), c.f32(), c.f32()],
                orientation: [c.f32(), c.f32(), c.f32(), c.f32()],
                linear: [c.f32(), c.f32(), c.f32()],
                angular: [c.f32(), c.f32(), c.f32()],
                away: away_of(c.byte()),
                body: c.u32(),
                parked: c.u32(),
                removed: c.byte() & 1 == 1,
            };
            let orient = [c.f32(), c.f32(), c.f32(), c.f32()];
            (prim, orient)
        }

        let input: [u8; 20] = [
            0x00, 0x00, 0x00, 0x80, 0x00, 0x3C, 0x00, 0x00, 0x6F, 0xE9, 0xF4, 0xB3, 0x06, 0xCA,
            0x3D, 0x80, 0x00, 0x3C, 0x00, 0x00,
        ];
        let mut cursor = Cur::new(&input);
        let (prim, orient) = bounds_from(&mut cursor);
        // The 20-byte input runs out after the orientation: both velocities
        // are zero, the away byte reads as 0 (None), the body and parked ids
        // are 0 and nothing is removed.
        assert_eq!(prim.linear, [0.0; 3]);
        assert_eq!(prim.angular, [0.0; 3]);
        assert_eq!(prim.away, RegionAway::None);
        assert_eq!(prim.body, 0);
        assert_eq!(prim.parked, 0);
        assert!(!prim.removed);

        let left = leave_out_of_bounds(prim, orient);
        assert!(left.position[2] >= MIN_BODY_Z && left.position[2] <= MAX_BODY_Z);
        assert_eq!(left.orientation, orient);
        assert_eq!(left.linear, [0.0; 3]);
        assert_eq!(left.angular, [0.0; 3]);
        assert_eq!(left.away, RegionAway::OutOfBounds);
        assert_eq!(left.body, 0);
        assert!(!left.removed);

        // The replays prove the budget, not the mapping: comparing each
        // result against one built by the same call would prove nothing
        // (AGENTS.md §6). The contract is pinned by the asserts above.
        let started = std::time::Instant::now();
        for _ in 0..20_000 {
            let prim = std::hint::black_box(prim);
            let orient = std::hint::black_box(orient);
            std::hint::black_box(leave_out_of_bounds(prim, orient));
        }
        let elapsed = started.elapsed();
        println!("f112: 20 000 leave_out_of_bounds calls in {elapsed:?}");
        assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
    }

    fn hash_words(digest: &mut Sha256, words: &[f32]) {
        for word in words {
            digest.update(word.to_le_bytes());
        }
    }

    fn field<'a>(text: &'a str, prefix: &str) -> &'a str {
        text.lines()
            .find_map(|line| line.strip_prefix(prefix))
            .unwrap_or_else(|| panic!("missing {prefix}"))
    }

    fn hex(text: &str) -> u32 {
        u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("bits {text}"))
    }

    fn vec3(text: &str) -> [f32; 3] {
        let mut words = text
            .split_whitespace()
            .map(|word| f32::from_bits(hex(word)));
        [
            words.next().expect("x"),
            words.next().expect("y"),
            words.next().expect("z"),
        ]
    }

    fn vec4(text: &str) -> [f32; 4] {
        let mut words = text
            .split_whitespace()
            .map(|word| f32::from_bits(hex(word)));
        [
            words.next().expect("x"),
            words.next().expect("y"),
            words.next().expect("z"),
            words.next().expect("w"),
        ]
    }

    fn bits3(value: [f32; 3]) -> String {
        format!(
            "{:08X} {:08X} {:08X}",
            value[0].to_bits(),
            value[1].to_bits(),
            value[2].to_bits()
        )
    }

    fn bits4(value: [f32; 4]) -> String {
        format!(
            "{:08X} {:08X} {:08X} {:08X}",
            value[0].to_bits(),
            value[1].to_bits(),
            value[2].to_bits(),
            value[3].to_bits()
        )
    }

    fn away(text: &str) -> RegionAway {
        match text {
            "None" => RegionAway::None,
            "Crossing" => RegionAway::Crossing,
            "OutOfBounds" => RegionAway::OutOfBounds,
            other => panic!("away {other}"),
        }
    }

    fn away_name(away: RegionAway) -> &'static str {
        match away {
            RegionAway::None => "None",
            RegionAway::Crossing => "Crossing",
            RegionAway::OutOfBounds => "OutOfBounds",
        }
    }
}

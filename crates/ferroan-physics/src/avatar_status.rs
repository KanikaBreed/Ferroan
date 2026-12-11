// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltCharacter.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/IPhysicsBackend.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! `jolt avatarstatus` — the per-avatar character diagnostic.
//!
//! `AvatarStatus` (`JoltScene.cs` 811–845) copies `_avatars.Values` under the
//! lock (813–815), answers `no avatars in the physics scene - log in first,
//! then re-run.` and returns when the list is empty (817, before the header at
//! 819 and the legend at 844), prints the raw count and the step in the header
//! (819), and then four lines per avatar (839–842): the identity, position,
//! speed and flying flag; the supported, sliding, ground-normal and
//! `groundBody` state; the capsule dimensions with `standHalf` and
//! `feetOffset`; and the terrain raycast's Z against the seat it predicts,
//! with the verdict in brackets.
//!
//! The cast is one `RayCast` per avatar from `(p.X, p.Y, 5000)` straight down,
//! max 10000, `QueryFilter.Terrain` (826), through
//! [`TerrainProbeBackend::ray_cast`] — the same ray surface the terrain probes
//! use — and the `!nan` gate on that line skips it entirely for an avatar
//! whose position is NaN, leaving `terrainZ` NaN (825).
//! [`expected_centre`] is `terrainZ + StandHalf + FeetOffset` (828), where
//! `StandHalf` is the capsule half-height plus its radius
//! (`JoltCharacter.cs` 90) and `FeetOffset` is the constructor's stored
//! capsule-centre-to-feet gap (`JoltCharacter.cs` 58, 91 and 104); `dZ` is the
//! position's Z less that seat (829).
//!
//! [`verdict`] keeps the pin's chain order exactly (832–837): NaN first, then
//! flying, then the terrain PASS at `|dZ| < 0.5`, then the prim PASS at a valid
//! non-terrain ground body with `dZ > -0.5`, then unsupported, then the OFF
//! arm. The order is load-bearing: 834 takes every supported avatar with
//! `|dZ| < 0.5` whatever the ground is, so 835 is reached only at `dZ >= 0.5`,
//! and its own `dZ > -0.5f` test is therefore never the clause that refuses —
//! both are recorded in [the found record](../../../docs/found/Q201.md).
//!
//! The dispatch lines are the shared ones (665–687): the missing-backend line
//! before the stamp, the region stamp at the root prompt. The region refusal
//! (`WrongConsoleScene`, 669–670) belongs to P3.27 and is not modelled here,
//! and neither are the four arms before `avatarstatus` in the dispatch (727 is
//! the fifth); this is the handler those arms fall through to.
//!
//! No wall-clock field is in the text, so none is masked. No command is added
//! to the Ferroan console: the twelve names are registered (Q175) and the
//! console wiring for the body queries is a later row, as [`crate::sensor_test`]
//! is. The avatar list is the scene's character table, whose depth Ferroan
//! bounds at [`MAX_REPORTED_AVATARS`] before this diagnostic can see it, and a
//! caller past that bound is refused with `physics.avatar-status-avatars`
//! (docs/LIMITS.md) rather than reported.

use ferroan_diag::{Kind, PHYSICS_AVATAR_STATUS_AVATARS, refuse};

use crate::console_cmds::SCENE;
use crate::sensor_query::yes_no;
use crate::terrain_probe::{TerrainProbeBackend, TerrainProbeFilter, fmt_fixed};
use crate::vehicle_math::len as vector_length;

/// The cast's origin Z (`JoltScene.cs` 826): 5000 m above the region.
pub const CAST_ORIGIN_Z: f32 = 5000.0;

/// The cast's max distance (`JoltScene.cs` 826).
pub const CAST_MAX: f32 = 10000.0;

/// The cast's direction (`JoltScene.cs` 826): straight down.
pub const CAST_DIRECTION: [f32; 3] = [0.0, 0.0, -1.0];

/// Both verdict thresholds (`JoltScene.cs` 834 and 835): 0.5 m.
pub const SUPPORT_TOLERANCE: f32 = 0.5;

/// The avatars one report may hold.
///
/// Pin9 does not cap `_avatars` (`JoltScene.cs` 278 is a plain
/// `Dictionary<uint, JoltCharacter>` and 813–815 copies every value), so the
/// cap is Ferroan's: it is the depth of the scene's own character table, which
/// `physics.scene-characters` refuses past 256 before a character exists, so
/// no scene can hand this diagnostic more. A caller that does is refused with
/// [`PHYSICS_AVATAR_STATUS_AVATARS`] and answers no line, as
/// [`crate::metrics_report`] refuses a report past its region cap.
pub const MAX_REPORTED_AVATARS: usize = 256;

/// One avatar's reported state: the fields `AvatarStatus` reads off a
/// `JoltCharacter` (`JoltScene.cs` 822–842), each one the pin's own property
/// or cached drained field.
///
/// `ground_body` is `BodyId.Value` (`IPhysicsBackend.cs` 50). The pin's
/// `IsValid` is a property over it, `Value != 0` (53), not a stored field, so
/// this type derives it in `ground_body_is_valid` and no caller can hand the
/// diagnostic a validity that disagrees with the handle; the pin prints
/// `groundBody` from the two together (831). `feet_offset` is
/// `JoltCharacter.FeetOffset` (91), the capsule-centre-to-visual-feet gap the
/// constructor stores (58 and 104) and the scene layer adds to the seat at
/// arrival (`JoltScene.cs` 1090); Ferroan's character creation does not carry
/// it yet, so a caller supplies it and [the found
/// record](../../../docs/found/Q201.md) names the gap.
#[derive(Clone, Debug)]
pub struct AvatarState {
    /// `a.LocalID` (`PhysicsActor.cs` 263–266), printed left-aligned in six.
    pub local_id: u32,
    /// `a.Name`, quoted in the first line.
    pub name: String,
    /// `a.Position` (`JoltCharacter.cs` 281), the cached drain's position.
    pub position: [f32; 3],
    /// `a.Velocity` (341), the last drained linear velocity; its length is the
    /// reported speed (839).
    pub velocity: [f32; 3],
    /// `a.Flying` (364), the second arm of the verdict chain.
    pub flying: bool,
    /// `a.IsSupported` (80).
    pub supported: bool,
    /// `a.IsSliding` (81).
    pub sliding: bool,
    /// `a.GroundNormal` (82).
    pub ground_normal: [f32; 3],
    /// `a.GroundBody.Value` (`IPhysicsBackend.cs` 50). Its `IsValid` (53) is
    /// derived, never stored.
    pub ground_body: u32,
    /// `a.GroundIsTerrain` (84).
    pub ground_is_terrain: bool,
    /// `a.CapsuleHalfHeight` (85), excluding the caps.
    pub capsule_half_height: f32,
    /// `a.CapsuleRadius` (86).
    pub capsule_radius: f32,
    /// `a.FeetOffset` (91).
    pub feet_offset: f32,
}

impl AvatarState {
    /// `StandHalf` (`JoltCharacter.cs` 90): the cylinder half-height plus one
    /// hemispherical cap. The pin computes it as a property, never stores it.
    #[must_use]
    pub fn stand_half(&self) -> f32 {
        self.capsule_half_height + self.capsule_radius
    }

    /// `a.Velocity.Length()` (839), the SSE order
    /// `(X*X + Y*Y) + Z*Z` then the root (`vehicle_math.rs` 88–98).
    #[must_use]
    pub fn speed(&self) -> f32 {
        vector_length(self.velocity)
    }

    /// Whether any component of the position is NaN (`JoltScene.cs` 823).
    #[must_use]
    pub fn is_nan_position(&self) -> bool {
        self.position.iter().any(|component| component.is_nan())
    }

    /// `a.GroundBody.IsValid` (`IPhysicsBackend.cs` 53), which the pin derives
    /// as `Value != 0u` and never stores. Deriving it here is the point: a flag
    /// carried beside the handle could disagree with it, and the report would
    /// then print `none` for a live handle and refuse the prim arm at 835 with
    /// no recorded case able to see the difference. Private, so the handle stays
    /// the one source of truth.
    fn ground_body_is_valid(&self) -> bool {
        self.ground_body != 0
    }

    /// `groundBody` (831): `terrain(N)` when the ground is the terrain,
    /// `body(N)` when the handle is valid and it is not, and `none` otherwise.
    /// The first arm wins over validity, so an avatar whose ground is the
    /// terrain with an invalid handle prints `terrain(0)`.
    #[must_use]
    pub fn ground_body_text(&self) -> String {
        if self.ground_is_terrain {
            format!("terrain({})", self.ground_body)
        } else if self.ground_body_is_valid() {
            format!("body({})", self.ground_body)
        } else {
            "none".to_string()
        }
    }

    /// The verdict chain (832–837), in the pin's order. `d_z` is the seat
    /// difference this avatar's cast produced.
    #[must_use]
    pub fn verdict(&self, d_z: f32) -> &'static str {
        if self.is_nan_position() {
            "FAIL: NaN position"
        } else if self.flying {
            "flying (gravity off - ground checks N/A)"
        } else if self.supported && !d_z.is_nan() && d_z.abs() < SUPPORT_TOLERANCE {
            "PASS: supported, seated on terrain"
        } else if self.supported
            && self.ground_body_is_valid()
            && !self.ground_is_terrain
            && !d_z.is_nan()
            && d_z > -SUPPORT_TOLERANCE
        {
            "PASS: supported, standing on a prim above the terrain"
        } else if !self.supported {
            "off: not supported (in the air / falling)"
        } else {
            "OFF: supported but not at terrain height (check dZ)"
        }
    }
}

/// `expectedCentre` (828): the terrain Z under the avatar, plus its
/// `StandHalf`, plus its `FeetOffset`. A NaN `terrain_z` — a miss, or an avatar
/// the `!nan` gate skipped — makes the seat and `dZ` NaN with it, which is
/// what both PASS arms then test for.
#[must_use]
pub fn expected_centre(terrain_z: f32, avatar: &AvatarState) -> f32 {
    terrain_z + avatar.stand_half() + avatar.feet_offset
}

/// `dZ` (829): the avatar's position Z less the seat the cast predicts.
#[must_use]
pub fn dz(position_z: f32, expected: f32) -> f32 {
    position_z - expected
}

/// `jolt avatarstatus` (`JoltScene.cs` 727–730 dispatch, 811–845 handler),
/// over the shared dispatch lines (665–687): the missing-backend line before
/// the stamp, and the region stamp at the root prompt.
///
/// `root_prompt` is `MainConsole.Instance.ConsoleScene is null` (686). A
/// `None` backend is the null the dispatch reads once (674–675) and answers
/// before anything else, so an absent backend speaks the one line even with
/// avatars in the scene. `step` is `_stepCount` (819), the header's own number.
/// `avatars` are in the order the scene's dictionary enumerated them; the pin
/// reports that order and this keeps it, sorting or reversing the list would
/// print a different report for the same scene.
///
/// The returned text is the console lines joined with `\n`, without a
/// trailing newline, as the pinned handler speaks them. `None` is the refusal
/// past [`MAX_REPORTED_AVATARS`], which reports `physics.avatar-status-avatars`
/// and speaks nothing.
pub fn avatar_status(
    region: &str,
    root_prompt: bool,
    step: i64,
    backend: Option<&mut dyn TerrainProbeBackend>,
    avatars: &[AvatarState],
) -> Option<String> {
    let Some(backend) = backend else {
        return Some(format!("{SCENE} no backend."));
    };
    if avatars.len() > MAX_REPORTED_AVATARS {
        refuse(
            PHYSICS_AVATAR_STATUS_AVATARS,
            Kind::Hard,
            MAX_REPORTED_AVATARS as u64,
            u64::try_from(avatars.len()).unwrap_or(u64::MAX),
            "physics.avatar-status",
        );
        return None;
    }

    let mut lines: Vec<String> = Vec::new();
    if root_prompt {
        lines.push(format!("{SCENE} --- region '{region}' ---"));
    }

    // 817: the empty scene answers and returns before the header (819) and the
    // legend (844), and casts nothing.
    if avatars.is_empty() {
        lines.push(format!(
            "{SCENE} no avatars in the physics scene - log in first, then re-run."
        ));
        return Some(lines.join("\n"));
    }

    lines.push(format!(
        "{SCENE} avatar status ({} in scene, step {step}):",
        avatars.len()
    ));

    for avatar in avatars {
        let nan = avatar.is_nan_position();

        // 825–827: one cast per avatar that is not NaN about, from 5000 m
        // straight down, terrain only, in the pin's own short-circuiting
        // `!nan && RayCast(...)`. A NaN avatar casts nothing and a miss leaves
        // `terrain_z` NaN.
        let mut terrain_z = f32::NAN;
        if !nan
            && let Some(hit) = backend.ray_cast(
                [avatar.position[0], avatar.position[1], CAST_ORIGIN_Z],
                CAST_DIRECTION,
                CAST_MAX,
                TerrainProbeFilter::Terrain,
            )
        {
            terrain_z = hit.point[2];
        }
        let expected = expected_centre(terrain_z, avatar);
        let d_z = dz(avatar.position[2], expected);
        let verdict = avatar.verdict(d_z);

        lines.push(format!(
            "  id={:<6} '{}' pos=({},{},{}) speed={} m/s flying={}",
            avatar.local_id,
            avatar.name,
            fmt_fixed(avatar.position[0], 2),
            fmt_fixed(avatar.position[1], 2),
            fmt_fixed(avatar.position[2], 3),
            fmt_fixed(avatar.speed(), 3),
            yes_no(avatar.flying),
        ));
        lines.push(format!(
            "        supported={} sliding={} groundNormal=({},{},{}) groundBody={}",
            yes_no(avatar.supported),
            yes_no(avatar.sliding),
            fmt_fixed(avatar.ground_normal[0], 2),
            fmt_fixed(avatar.ground_normal[1], 2),
            fmt_fixed(avatar.ground_normal[2], 2),
            avatar.ground_body_text(),
        ));
        lines.push(format!(
            "        capsule: halfHeight={} radius={} standHalf={} feetOffset={}",
            fmt_fixed(avatar.capsule_half_height, 3),
            fmt_fixed(avatar.capsule_radius, 3),
            fmt_fixed(avatar.stand_half(), 3),
            fmt_fixed(avatar.feet_offset, 3),
        ));
        lines.push(format!(
            "        terrainZ={} expectedCentreZ={} dZ={}  [{verdict}]",
            fmt_fixed(terrain_z, 3),
            fmt_fixed(expected, 3),
            fmt_fixed(d_z, 3),
        ));
    }

    // 844: the legend, which only a run that reached the header prints.
    lines.push(
        "  PASS = supported=Y, not NaN, |dZ|<0.5 (capsule centre ~ terrain + standHalf), or supported=Y on a prim (groundBody=body(..)) above the terrain. After walking: pos tracks, supported stays Y on flat terrain."
            .to_string(),
    );
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain_probe::TerrainProbeHit;
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;

    /// The scripted seam the fixture replays: the recorded terrain answers,
    /// and the casts it received in order, logged in the pinned recording
    /// backend's own format so the replay compares the log byte for byte.
    struct ScriptedGround {
        scripts: Vec<Option<TerrainProbeHit>>,
        casts: usize,
        calls: Vec<String>,
    }

    impl ScriptedGround {
        fn new(scripts: Vec<Option<TerrainProbeHit>>) -> Self {
            Self {
                scripts,
                casts: 0,
                calls: Vec::new(),
            }
        }
    }

    impl TerrainProbeBackend for ScriptedGround {
        fn ray_cast(
            &mut self,
            origin: [f32; 3],
            direction: [f32; 3],
            max_distance: f32,
            filter: TerrainProbeFilter,
        ) -> Option<TerrainProbeHit> {
            let index = self.casts;
            self.casts += 1;
            self.calls.push(format!(
                "cast {index} filter {} origin {} {} {} direction {} {} {} max {}",
                filter.mask(),
                hex(origin[0]),
                hex(origin[1]),
                hex(origin[2]),
                hex(direction[0]),
                hex(direction[1]),
                hex(direction[2]),
                hex(max_distance),
            ));
            match self.scripts.get(index).copied().flatten() {
                Some(hit) => {
                    self.calls.push(format!(
                        "answer hit point {} {} {} body {} userdata {} distance {}",
                        hex(hit.point[0]),
                        hex(hit.point[1]),
                        hex(hit.point[2]),
                        hit.body,
                        hit.user_data,
                        hex(hit.distance),
                    ));
                    Some(hit)
                }
                None => {
                    self.calls.push("answer miss".to_string());
                    None
                }
            }
        }
    }

    struct CaseRecord {
        console: String,
        /// `None` is the missing backend the dispatch answers before the stamp.
        backend: Option<BackendRecord>,
        /// The avatars in the order the pin's dictionary enumerated them.
        avatars: Vec<AvatarState>,
    }

    struct BackendRecord {
        script: Vec<Option<TerrainProbeHit>>,
        calls: Vec<String>,
    }

    /// The recorded fixture, replayed through the ported handler.
    #[test]
    fn avatar_status_fixture_matches_the_pinned_handler() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file");
        let manifest = std::fs::read_to_string(root.join("manifest.txt")).expect("manifest");
        assert!(
            manifest.lines().any(|line| line == "avatar-status"),
            "{manifest}"
        );
        let result =
            std::fs::read_to_string(root.join("avatar-status/result.txt")).expect("result");
        let calls = std::fs::read_to_string(root.join("avatar-status/calls.txt")).expect("calls");

        // The payload is everything before the digest line, and the digest is
        // its SHA-256, as the file oracle writes it.
        let rest = result.strip_suffix('\n').expect("trailing newline");
        let (left, digest) = rest.rsplit_once("\ndigest ").expect("digest");
        let payload = format!("{left}\n");
        let computed =
            Sha256::digest(payload.as_bytes())
                .iter()
                .fold(String::new(), |mut text, byte| {
                    text.push_str(&format!("{byte:02X}"));
                    text
                });
        assert_eq!(digest, computed, "digest");

        // The header the oracle states about its own capture. Every one of
        // these is a number the replay reads back rather than repeats, so a
        // fixture edited by hand fails here before it fails somewhere else.
        assert!(
            payload.starts_with(
                "format 1\nsource JoltScene.cs 811-845\ndispatch JoltScene.cs 665-687\ndispatch JoltScene.cs 727-730\n"
            ),
            "{}",
            // Cut on a character boundary: the recorded names are the oracle's
            // verbatim, so a regenerated fixture carrying a multi-byte one
            // must still fail this assertion with its head printed, not panic
            // mid-character.
            &payload[..payload.floor_char_boundary(200.min(payload.len()))]
        );
        let step: i64 = line_value(&payload, "step ")
            .expect("step")
            .parse()
            .expect("step value");
        let region = line_value(&payload, "region ").expect("region").to_string();
        assert_eq!(line_value(&payload, "filter "), Some("Terrain"));
        assert_eq!(
            line_value(&payload, "origin Z ").expect("origin"),
            &hex(CAST_ORIGIN_Z)
        );
        assert_eq!(line_value(&payload, "max ").expect("max"), &hex(CAST_MAX));
        assert_eq!(line_value(&payload, "native "), Some("not_called"));
        assert_eq!(line_value(&payload, "clock "), Some("none"));
        assert_eq!(
            line_value(&calls, "step ").expect("calls step"),
            step.to_string()
        );
        assert_eq!(
            line_value(&calls, "region ")
                .expect("calls region")
                .to_string(),
            region
        );
        assert_eq!(
            line_value(&calls, "origin Z ").expect("calls origin"),
            &hex(CAST_ORIGIN_Z)
        );
        assert_eq!(
            line_value(&calls, "max ").expect("calls max"),
            &hex(CAST_MAX)
        );

        // The oracle's claim about its own capture: this project masks a
        // wall-clock or a process field as `#`, and no recorded case body
        // carries one. The replay below is what makes the row's closure hold
        // rather than this line — the handler here has no clock to read and
        // still reproduces every recorded line byte for byte, and the oracle
        // compares two reads of the capture, so a clock that moves fails the
        // capture before it reaches this file.
        let bodies = parse_cases(&payload);
        assert!(
            !bodies.iter().any(|(_, body)| body.contains('#')),
            "a recorded case body carries a masked field"
        );

        let records = parse_calls(&calls);
        assert_eq!(bodies.len(), records.len(), "one record per case");
        assert_eq!(bodies.len(), 17, "every recorded case replays");
        let mut replayed = 0;
        for (name, body) in &bodies {
            let record = &records
                .iter()
                .find(|(recorded, _)| recorded == name)
                .unwrap_or_else(|| panic!("no call record for case {name}"))
                .1;
            let root_prompt = record.console == "root";
            assert!(root_prompt || record.console == "region", "{name}: scope");
            let mut scripted = record
                .backend
                .as_ref()
                .map(|backend| ScriptedGround::new(backend.script.clone()));
            let spoken = match scripted.as_mut() {
                Some(seam) => {
                    avatar_status(&region, root_prompt, step, Some(seam), &record.avatars)
                }
                None => avatar_status(&region, root_prompt, step, None, &record.avatars),
            };
            assert_eq!(spoken.as_deref(), Some(body.as_str()), "case {name}");
            if let (Some(seam), Some(backend)) = (&scripted, &record.backend) {
                assert_eq!(seam.calls, backend.calls, "case {name} backend calls");
                assert_eq!(
                    seam.casts,
                    backend.script.len().min(seam.calls.len() / 2),
                    "case {name} cast count"
                );
            }
            replayed += 1;
        }
        assert_eq!(replayed, 17, "every recorded case replays");
    }

    /// The verdict chain's own arms, each on a case the recording pins, so a
    /// reordered chain fails the case whose arm it moved rather than failing
    /// somewhere unreadable.
    #[test]
    fn every_verdict_arm_is_reached_by_a_recorded_case() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file");
        let result =
            std::fs::read_to_string(root.join("avatar-status/result.txt")).expect("result");
        let payload = result
            .strip_suffix('\n')
            .expect("trailing newline")
            .rsplit_once("\ndigest ")
            .expect("digest")
            .0
            .to_string();
        let bodies = parse_cases(&format!("{payload}\n"));
        let arms = [
            "FAIL: NaN position",
            "flying (gravity off - ground checks N/A)",
            "PASS: supported, seated on terrain",
            "PASS: supported, standing on a prim above the terrain",
            "off: not supported (in the air / falling)",
            "OFF: supported but not at terrain height (check dZ)",
        ];
        for arm in arms {
            assert!(
                bodies.iter().any(|(_, body)| body.contains(arm)),
                "no recorded case reaches {arm}"
            );
        }
        // The three `groundBody` spellings and the missing-subject line.
        for needle in [
            "groundBody=terrain(",
            "groundBody=body(",
            "groundBody=none",
            "no avatars in the physics scene - log in first, then re-run.",
            "no backend.",
        ] {
            assert!(
                bodies.iter().any(|(_, body)| body.contains(needle)),
                "no recorded case carries {needle}"
            );
        }
    }

    /// `StandHalf` is the pin's own sum (`JoltCharacter.cs` 90), and the
    /// recording's capsule numbers are the properties the pin reports, so the
    /// seat the report prints is that sum and not a stored value.
    #[test]
    fn stand_half_is_the_capsule_sum_and_the_seat_adds_the_feet_offset() {
        let avatar = AvatarState {
            local_id: 1,
            name: "Seat".to_string(),
            position: [0.0, 0.0, 27.0],
            velocity: [0.0, 0.0, 0.0],
            flying: false,
            supported: true,
            sliding: false,
            ground_normal: [0.0, 0.0, 1.0],
            ground_body: 0,
            ground_is_terrain: true,
            capsule_half_height: 0.75,
            capsule_radius: 0.25,
            feet_offset: 0.25,
        };
        assert_eq!(avatar.stand_half(), 1.0);
        // 26.0 + (0.75 + 0.25) + 0.25: the seat is the terrain, the capsule
        // sum and the feet offset, in the pin's order (JoltScene.cs 828).
        assert_eq!(expected_centre(26.0, &avatar), 27.25);
        assert_eq!(dz(27.25, expected_centre(26.0, &avatar)), 0.0);
        // The feet offset moves the seat, so the same avatar at the same
        // position and the same terrain answers a different dZ.
        let mut lifted = avatar.clone();
        lifted.feet_offset = 0.5;
        assert_eq!(expected_centre(26.0, &lifted), 27.5);
        assert_eq!(dz(27.25, expected_centre(26.0, &lifted)), -0.25);
        // A miss leaves the seat NaN, and so the difference (825-829).
        let missed = expected_centre(f32::NAN, &avatar);
        assert!(missed.is_nan());
        assert!(dz(27.25, missed).is_nan());
    }

    /// The cap is the depth of the scene's own character table. One past it is
    /// refused and casts nothing; one at it reports, as the pin would.
    #[test]
    fn the_report_refuses_past_the_character_depth() {
        let at_cap: Vec<AvatarState> = (0..MAX_REPORTED_AVATARS).map(seat_avatar).collect();
        let over_cap: Vec<AvatarState> = (0..=MAX_REPORTED_AVATARS).map(seat_avatar).collect();
        assert_eq!(at_cap.len(), MAX_REPORTED_AVATARS);
        assert_eq!(over_cap.len(), MAX_REPORTED_AVATARS + 1);

        let mut ground = ScriptedGround::new(Vec::new());
        assert!(
            avatar_status("North", false, 1, Some(&mut ground), &over_cap).is_none(),
            "a report past the cap is refused"
        );
        assert!(ground.calls.is_empty(), "a refused report casts nothing");
        let report = ferroan_diag::render();
        assert!(
            report.contains(&format!(
                "limit physics.avatar-status-avatars hard refuse configured={} observed={} route=physics.avatar-status",
                MAX_REPORTED_AVATARS,
                MAX_REPORTED_AVATARS + 1,
            )),
            "{report}"
        );

        // At the cap the same list reports, and the count in the header is the
        // raw one the pin prints.
        let mut ground = ScriptedGround::new(vec![None; MAX_REPORTED_AVATARS]);
        let spoken = avatar_status("North", true, 1, Some(&mut ground), &at_cap)
            .expect("a report at the cap is answered");
        assert!(
            spoken.starts_with(
                "[JOLT SCENE] --- region 'North' ---\n[JOLT SCENE] avatar status (256 in scene, step 1):"
            ),
            "{}",
            // A character boundary, as above: this head is built in the test,
            // but the same slice shape should not become a mid-character panic
            // if a future name in it is multi-byte.
            &spoken[..spoken.floor_char_boundary(200.min(spoken.len()))]
        );
        assert_eq!(ground.casts, MAX_REPORTED_AVATARS);
    }

    /// The order the scene's dictionary enumerated the avatars in is the order
    /// the report prints, so a port that sorted, reversed or de-duplicated the
    /// list answers a different report for the same scene. The recorded
    /// `ground-body-forms` case inserts 4200, 7 and 900.
    #[test]
    fn the_report_keeps_the_order_it_was_given() {
        let ordered = [4200u32, 7, 900];
        let avatars: Vec<AvatarState> = ordered.iter().map(|id| seat_avatar_with_id(*id)).collect();
        let mut ground = ScriptedGround::new(vec![None; 3]);
        let spoken = avatar_status("North", false, 1, Some(&mut ground), &avatars)
            .expect("a report is answered");
        let ids: Vec<&str> = spoken
            .lines()
            .filter_map(|line| line.strip_prefix("  id="))
            .map(|line| line.split('\'').next().expect("quote"))
            .map(|field| field.trim_end())
            .collect();
        assert_eq!(ids.len(), 3, "{spoken}");
        for (found, wanted) in ids.iter().zip(ordered.iter()) {
            assert_eq!(
                found.trim(),
                wanted.to_string(),
                "the report reordered the avatars: {spoken}"
            );
        }
        // Reversed, the same three avatars answer a different report.
        let mut reversed: Vec<AvatarState> = avatars.clone();
        reversed.reverse();
        let mut ground = ScriptedGround::new(vec![None; 3]);
        let other = avatar_status("North", false, 1, Some(&mut ground), &reversed)
            .expect("a report is answered");
        assert_ne!(spoken, other, "the order is load-bearing");
    }

    fn seat_avatar(index: usize) -> AvatarState {
        seat_avatar_with_id(u32::try_from(index + 1).unwrap_or(u32::MAX))
    }

    fn seat_avatar_with_id(local_id: u32) -> AvatarState {
        AvatarState {
            local_id,
            name: "Seat".to_string(),
            position: [0.0, 0.0, 27.0],
            velocity: [0.0, 0.0, 0.0],
            flying: false,
            supported: true,
            sliding: false,
            ground_normal: [0.0, 0.0, 1.0],
            ground_body: 0,
            ground_is_terrain: true,
            capsule_half_height: 0.75,
            capsule_radius: 0.25,
            feet_offset: 0.0,
        }
    }

    /// The `case NAME LEN` blocks of the result payload, byte-exact.
    fn parse_cases(payload: &str) -> Vec<(String, String)> {
        let bytes = payload.as_bytes();
        let mut cases = Vec::new();
        let mut index = 0;
        while index < bytes.len() {
            let line_end = bytes[index..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|offset| index + offset)
                .unwrap_or(bytes.len());
            let line = &payload[index..line_end];
            index = line_end + 1;
            let Some(rest) = line.strip_prefix("case ") else {
                continue;
            };
            let (name, length) = rest
                .rsplit_once(' ')
                .unwrap_or_else(|| panic!("case header {line}"));
            let length: usize = length
                .parse()
                .unwrap_or_else(|error| panic!("case length: {error}"));
            let body = payload
                .get(index..index + length)
                .unwrap_or_else(|| panic!("case {name} body past the end"));
            index += length + 1;
            cases.push((name.to_string(), body.to_string()));
        }
        cases
    }

    /// The per-case records of `calls.txt`.
    fn parse_calls(text: &str) -> Vec<(String, CaseRecord)> {
        let mut records: Vec<(String, CaseRecord)> = Vec::new();
        let mut current: Option<(String, CaseRecord)> = None;
        for line in text.lines() {
            if line == "format 1"
                || line.starts_with("source ")
                || line.starts_with("dispatch ")
                || line.starts_with("step ")
                || line.starts_with("region ")
                || line.starts_with("filter ")
                || line.starts_with("origin Z ")
                || line.starts_with("max ")
            {
                continue;
            }
            if let Some(name) = line.strip_prefix("case ") {
                if let Some(done) = current.take() {
                    records.push(done);
                }
                current = Some((
                    name.to_string(),
                    CaseRecord {
                        console: String::new(),
                        backend: None,
                        avatars: Vec::new(),
                    },
                ));
                continue;
            }
            let (_, record) = current.as_mut().expect("a case before its lines");
            if let Some(scope) = line.strip_prefix("console ") {
                record.console = scope.to_string();
            } else if line == "backend none" {
                record.backend = None;
            } else if line == "backend scripted" {
                record.backend = Some(BackendRecord {
                    script: Vec::new(),
                    calls: Vec::new(),
                });
            } else if let Some(script) = line.strip_prefix("ground script") {
                let backend = record
                    .backend
                    .as_mut()
                    .expect("a script follows the backend");
                backend.script = parse_script(script);
            } else if let Some(call) = line.strip_prefix("call ") {
                let backend = record.backend.as_mut().expect("calls follow the backend");
                backend.calls.push(call.to_string());
            } else if let Some(avatar) = line.strip_prefix("avatar ") {
                if avatar != "none" {
                    record.avatars.push(parse_avatar(avatar));
                }
            } else {
                panic!("unexpected calls line {line:?}");
            }
        }
        if let Some(done) = current {
            records.push(done);
        }
        records
    }

    /// One `ground script` line: `hit` then six fields, or `miss`.
    fn parse_script(text: &str) -> Vec<Option<TerrainProbeHit>> {
        let fields: Vec<&str> = text.split(' ').filter(|field| !field.is_empty()).collect();
        let mut answers = Vec::new();
        let mut index = 0;
        while index < fields.len() {
            match fields[index] {
                "hit" => {
                    let rest = fields
                        .get(index + 1..index + 7)
                        .unwrap_or_else(|| panic!("a hit with fewer than six fields: {text}"));
                    answers.push(Some(TerrainProbeHit {
                        body: rest[3].parse().expect("body"),
                        user_data: rest[4].parse().expect("user data"),
                        child_user_data: 0,
                        point: [bits(rest[0]), bits(rest[1]), bits(rest[2])],
                        normal: [0.0, 0.0, 1.0],
                        distance: bits(rest[5]),
                    }));
                    index += 7;
                }
                "miss" => {
                    answers.push(None);
                    index += 1;
                }
                other => panic!("a ground script entry is neither hit nor miss: {other:?}"),
            }
        }
        answers
    }

    /// One `avatar` line: the name, the LocalId, the position and velocity as
    /// float bits, the three drained flags, the ground normal, the ground body
    /// and its terrain flag, and the three capsule numbers.
    fn parse_avatar(text: &str) -> AvatarState {
        let fields: Vec<&str> = text.split(' ').collect();
        assert_eq!(fields.len(), 19, "avatar {text}");
        let ground_body: u32 = fields[14].parse().expect("ground body");
        AvatarState {
            name: fields[0].to_string(),
            local_id: fields[1].parse().expect("local id"),
            position: [bits(fields[2]), bits(fields[3]), bits(fields[4])],
            velocity: [bits(fields[5]), bits(fields[6]), bits(fields[7])],
            flying: fields[8] == "1",
            supported: fields[9] == "1",
            sliding: fields[10] == "1",
            ground_normal: [bits(fields[11]), bits(fields[12]), bits(fields[13])],
            ground_body,
            ground_is_terrain: fields[15] == "1",
            capsule_half_height: bits(fields[16]),
            capsule_radius: bits(fields[17]),
            feet_offset: bits(fields[18]),
        }
    }

    fn line_value<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
        text.lines().find_map(|line| line.strip_prefix(prefix))
    }

    fn bits(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).expect("float bits"))
    }

    fn hex(value: f32) -> String {
        format!("{:08X}", value.to_bits())
    }
}

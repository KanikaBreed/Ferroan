// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs
//   (MaterialTable and InWorldzMaterialTable 84-111, MaterialTableFor
//    113-114, the range check of SetMaterial 1405-1410)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work. The InWorldz numbers are Halcyon's
// (InWorldz.PhysxPhysics/Material.cs, BuiltinMaterialInit), as the Pin9
// comment at InWorldzMaterialTable records; the values are facts, not copied
// code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The PRIM_MATERIAL preset rows and the live setters' value guards.
//!
//! `JoltPrim.MaterialTable` (`JoltPrim.cs` 84–97) lists the eight
//! `PRIM_MATERIAL` frictions and restitutions as the SL wiki gives them.
//! `JoltPrim.InWorldzMaterialTable` (100–111) is the same two numbers under
//! `[Jolt] BasicForcesBehaviour = InWorldz`, the default: InWorldz's own
//! preset table, with `PRIM_MATERIAL_LIGHT` mapped to wood.
//! `MaterialTableFor` (113–114) picks the table, and `SetMaterial`
//! (1405–1410) ignores an index outside it.
//!
//! The four live setters' guards are here as pure functions: a non-finite
//! value is rejected and the stored one stays (`NonFiniteGuard.Rejected`,
//! `JoltPrim.cs` 1297, 1387, 1396 and 1441), a finite one is clamped to the
//! wiki range (`JoltPrim.cs` 68–79). The scene applies them in
//! [`crate::native`]; the recording replay is at the bottom of this file.

use crate::jolt_config::BasicForces;

/// `JoltPrim.MaxFriction` (`JoltPrim.cs` 75): friction clamps to 0..=255.
pub(crate) const MAX_FRICTION: f32 = 255.0;
/// `JoltPrim.MinGravityModifier` and `MaxGravityModifier` (`JoltPrim.cs`
/// 76–77): the gravity multiplier clamps to −1..=28.
pub(crate) const MIN_GRAVITY_MODIFIER: f32 = -1.0;
pub(crate) const MAX_GRAVITY_MODIFIER: f32 = 28.0;
/// `JoltPrim.MinDensity` and `MaxDensity` (`JoltPrim.cs` 78–79): the density
/// clamps to 1..=22587 kg/m^3 in simulator units.
pub(crate) const MIN_DENSITY: f32 = 1.0;
pub(crate) const MAX_DENSITY: f32 = 22587.0;

/// `JoltPrim.MaterialTable` (`JoltPrim.cs` 84–97): `PRIM_MATERIAL_STONE` (0)
/// to `PRIM_MATERIAL_LIGHT` (7), the friction and restitution as the SL wiki
/// lists them.
pub(crate) const SECOND_LIFE_MATERIALS: [(f32, f32); 8] = [
    (0.8, 0.4), // stone
    (0.3, 0.4), // metal
    (0.2, 0.7), // glass
    (0.6, 0.5), // wood
    (0.9, 0.3), // flesh
    (0.4, 0.7), // plastic
    (0.9, 0.9), // rubber
    (0.6, 0.5), // light
];

/// `JoltPrim.InWorldzMaterialTable` (`JoltPrim.cs` 100–111): the same two
/// numbers under `[Jolt] BasicForcesBehaviour = InWorldz`, the default.
/// InWorldz's own preset table; `PRIM_MATERIAL_LIGHT` is wood there.
pub(crate) const IN_WORLDZ_MATERIALS: [(f32, f32); 8] = [
    (0.5, 0.05), // stone, made "mostly like ground" for navigable roads
    (0.3, 0.4),  // metal
    (0.2, 0.7),  // glass
    (0.6, 0.5),  // wood
    (0.9, 0.3),  // flesh
    (0.4, 0.7),  // plastic
    (0.9, 0.9),  // rubber
    (0.6, 0.5),  // light, as wood
];

/// `JoltPrim.MaterialTableFor` (`JoltPrim.cs` 113–114): the table the
/// behaviour selects.
pub(crate) const fn material_table(behaviour: BasicForces) -> &'static [(f32, f32); 8] {
    match behaviour {
        BasicForces::SecondLife => &SECOND_LIFE_MATERIALS,
        BasicForces::InWorldz => &IN_WORLDZ_MATERIALS,
    }
}

/// `JoltPrim.SetMaterial` (`JoltPrim.cs` 1405–1410): the preset row an index
/// selects, or `None` for an index outside the table, which the call ignores.
pub(crate) fn preset_material(behaviour: BasicForces, material: i32) -> Option<(f32, f32)> {
    if material < 0 || material >= i32::try_from(material_table(behaviour).len()).ok()? {
        return None;
    }
    Some(material_table(behaviour)[material as usize])
}

/// `JoltPrim.Friction`'s guard (`JoltPrim.cs` 1383–1390): a non-finite value
/// is `None`, the refused value leaves the stored one; a finite one clamps to
/// 0..=255.
pub(crate) fn friction_set(value: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(0.0, MAX_FRICTION))
}

/// `JoltPrim.Restitution`'s guard (`JoltPrim.cs` 1392–1400): a non-finite
/// value is `None`; a finite one clamps to 0..=1.
pub(crate) fn restitution_set(value: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(0.0, 1.0))
}

/// `JoltPrim.Density`'s guard (`JoltPrim.cs` 1292–1309): a non-finite value
/// is `None`; a finite one clamps to 1..=22587.
pub(crate) fn density_set(value: f32) -> Option<f32> {
    value
        .is_finite()
        .then(|| value.clamp(MIN_DENSITY, MAX_DENSITY))
}

/// `JoltPrim.GravModifier`'s guard (`JoltPrim.cs` 1436–1447): a non-finite
/// value is `None`; a finite one clamps to −1..=28.
pub(crate) fn modifier_set(value: f32) -> Option<f32> {
    value
        .is_finite()
        .then(|| value.clamp(MIN_GRAVITY_MODIFIER, MAX_GRAVITY_MODIFIER))
}

/// The outcome of one live setter on one placed prim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrimSet {
    /// The stored value changed and the setter's effect ran.
    Applied,
    /// A non-finite value was refused and the stored value stays
    /// (`NonFiniteGuard.Rejected`, `JoltPrim.cs` 1297, 1387, 1396, 1441).
    Rejected,
    /// The value equalled the stored one, so nothing ran and nothing woke
    /// (`SetContactMaterial`, `Density` and `GravModifier`'s early returns,
    /// `JoltPrim.cs` 1413–1415, 1300 and 1443).
    Unchanged,
    /// `SetMaterial`'s index was outside the table and the call is ignored
    /// (`JoltPrim.cs` 1406–1408).
    Ignored,
    /// No placed prim holds that local id.
    Missing,
}

impl PrimSet {
    /// Whether the call found its prim, whatever it did with the value. The
    /// scene's batch APIs count these.
    pub(crate) fn found(&self) -> bool {
        !matches!(self, PrimSet::Missing)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        IN_WORLDZ_MATERIALS, SECOND_LIFE_MATERIALS, density_set, friction_set, material_table,
        modifier_set, preset_material, restitution_set,
    };
    use crate::jolt_config::BasicForces;

    /// The two tables are the pin's, row for row (`JoltPrim.cs` 84–111), and
    /// light is wood under InWorldz (MaterialsTests.cs 622–627).
    #[test]
    fn the_tables_are_the_pinned_ones() {
        assert_eq!(
            SECOND_LIFE_MATERIALS,
            [
                (0.8, 0.4),
                (0.3, 0.4),
                (0.2, 0.7),
                (0.6, 0.5),
                (0.9, 0.3),
                (0.4, 0.7),
                (0.9, 0.9),
                (0.6, 0.5),
            ]
        );
        assert_eq!(
            IN_WORLDZ_MATERIALS,
            [
                (0.5, 0.05),
                (0.3, 0.4),
                (0.2, 0.7),
                (0.6, 0.5),
                (0.9, 0.3),
                (0.4, 0.7),
                (0.9, 0.9),
                (0.6, 0.5),
            ]
        );
        // Light is wood under InWorldz (`MaterialsTests.cs` 622–627): the
        // bits the fixture's `preset inworldz 3 ` row recorded, so the
        // expected value comes from the C# recording and not from the
        // constant; the literal pin above fixes the wood row (index 7), so
        // the two rows' equality follows.
        assert_eq!(
            (
                IN_WORLDZ_MATERIALS[3].0.to_bits(),
                IN_WORLDZ_MATERIALS[3].1.to_bits()
            ),
            (0x3F19999A, 0x3F000000)
        );
        assert_eq!(
            material_table(BasicForces::SecondLife).as_slice(),
            SECOND_LIFE_MATERIALS.as_slice()
        );
        assert_eq!(
            material_table(BasicForces::InWorldz).as_slice(),
            IN_WORLDZ_MATERIALS.as_slice()
        );
    }

    /// `SetMaterial` ignores an index outside the table and selects the
    /// behaviour's row inside it (MaterialsTests.cs 633–651 covers the
    /// actor-level path; this is the lookup it reads).
    #[test]
    fn the_preset_lookup_matches_the_row() {
        for m in 0..8 {
            assert_eq!(
                preset_material(BasicForces::InWorldz, m),
                Some(IN_WORLDZ_MATERIALS[m as usize])
            );
            assert_eq!(
                preset_material(BasicForces::SecondLife, m),
                Some(SECOND_LIFE_MATERIALS[m as usize])
            );
        }
        assert_eq!(preset_material(BasicForces::InWorldz, 8), None);
        assert_eq!(preset_material(BasicForces::InWorldz, -1), None);
        assert_eq!(preset_material(BasicForces::SecondLife, i32::MAX), None);
        assert_eq!(preset_material(BasicForces::SecondLife, i32::MIN), None);
    }

    /// Each guard refuses a non-finite value and clamps a finite one to the
    /// wiki range (`JoltPrim.cs` 68–79 and the four setters).
    #[test]
    fn the_guards_refuse_and_clamp() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(friction_set(bad), None);
            assert_eq!(restitution_set(bad), None);
            assert_eq!(density_set(bad), None);
            assert_eq!(modifier_set(bad), None);
        }
        assert_eq!(friction_set(300.0), Some(255.0));
        assert_eq!(friction_set(-5.0), Some(0.0));
        assert_eq!(friction_set(0.7), Some(0.7));
        assert_eq!(restitution_set(2.0), Some(1.0));
        assert_eq!(restitution_set(-1.0), Some(0.0));
        assert_eq!(restitution_set(0.3), Some(0.3));
        assert_eq!(density_set(30_000.0), Some(22_587.0));
        assert_eq!(density_set(0.5), Some(1.0));
        assert_eq!(density_set(2000.0), Some(2000.0));
        assert_eq!(modifier_set(50.0), Some(28.0));
        assert_eq!(modifier_set(-2.0), Some(-1.0));
        assert_eq!(modifier_set(0.5), Some(0.5));
    }
}

/// The P3.50 recording replay: the live setters against
/// `fixtures/jolt-record/materials.txt`, recorded at Pin9 from the pinned C#
/// module on the deterministic linux-x64 joltc (D150, D157). The recorder is
/// `tools/jolt-config-oracle/MaterialsOracle.cs`.
#[cfg(test)]
mod replay {
    use crate::native::PrimRead;

    /// Pin9's materials on the record harness: the two preset tables and the
    /// ignored out-of-range indices, the four guards' refusals and clamps, a
    /// static part's stored density, a lone body's mass and gravity factor,
    /// and the sleep-and-wake cases — a static slab's new friction wakes the
    /// load resting on it, an equal pair wakes nothing, a welded child's
    /// preset writes its entry on the root's body and wakes the root, lone
    /// bodies' density and gravity take at once, and a welded child's density
    /// defers the rebuild to the next simulate. Every recorded bit matches.
    #[test]
    fn the_live_setters_match_the_materials_recording() {
        let text = include_str!("../../../fixtures/jolt-record/materials.txt");
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        assert_eq!(value("format "), "1");
        assert_eq!(value("scenario "), "materials");
        assert_eq!(value("channel "), "harness");
        assert_eq!(value("rate_hz "), "11");
        assert_eq!(value("physics_rate_hz "), "0");
        assert_eq!(value("reads "), "2");
        // The replay's assumptions, as the recording's scene had them: the
        // heartbeat, the region gravity, and the solver's collision steps
        // (the sleep beat below ties the two sleepings together).
        assert_eq!(
            value("heartbeat "),
            format!("{:08X}", (1.0f32 / 11.0).to_bits())
        );
        assert_eq!(
            value("gravity "),
            format!("00000000 00000000 {:08X}", (-9.80665f32).to_bits())
        );
        assert_eq!(value("collision_steps "), "6");
        let hex = |t: &str| u32::from_str_radix(t, 16).expect("bits");
        let bits = |t: &str| f32::from_bits(hex(t));
        let sleep: usize = value("sleep_index ").parse().expect("sleep_index");
        let heartbeats: usize = value("samples ").parse().expect("samples");
        assert!((1..=77).contains(&sleep), "sleep_index {sleep}");
        assert!(
            heartbeats >= sleep + 3,
            "samples {heartbeats} for beat {sleep}"
        );
        // The beats the recording reads, in order.
        assert_eq!(
            value("beats "),
            format!("0 1 {} {} {}", sleep, sleep + 1, sleep + 2)
        );

        let physics = unbudgeted("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n");
        let terrain = bits(value("terrain "));
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![terrain; cells])
            .expect("terrain");

        // The nine prims, as the recording places them: two static slabs with
        // a load on each, a welded pair, and three lone dynamic bodies.
        let mut prims = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("prim ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let at = |key: &str| t.iter().position(|w| *w == key).expect(key) + 1;
            let triple = |key: &str| -> [f32; 3] { std::array::from_fn(|i| bits(t[at(key) + i])) };
            let size = triple("size");
            let physical = t[at("physical")] == "1";
            prims.push(crate::ScenePrim {
                local: t[at("local")].parse().expect("local"),
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
                }),
                position: triple("pos"),
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical,
                convex: false,
                shape_none: false,
                dynamics: physical.then(|| crate::PrimDynamics {
                    density: bits(t[at("density")]),
                    gravity_modifier: bits(t[at("grav")]),
                    buoyancy: bits(t[at("buoy")]),
                }),
                link_root: t[at("link")].parse().expect("link"),
                friction: bits(t[at("friction")]),
                restitution: bits(t[at("restitution")]),
            });
        }
        assert_eq!(prims.len(), 9);
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), prims).expect("sync"),
            9
        );

        // The create-time state: the stored fields of all nine, the mass and
        // awake bits of the seven whose bodies exist on both sides at this
        // point (the welded pair's mass reads "-" before the first simulate).
        let locals = [5201u32, 5202, 5203, 5204, 5205, 5206, 5207, 5208, 5209];
        let reads = physics.scene_prim_reads(&locals).expect("reads");
        let inits: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("init "))
            .collect();
        assert_eq!(inits.len(), 9);
        for (line, read) in inits.iter().zip(&reads) {
            let t: Vec<&str> = line.split(' ').collect();
            let at = |key: &str| t.iter().position(|w| *w == key).expect(key) + 1;
            let read = read.as_ref().expect("read");
            assert_eq!(hex(t[at("friction")]), read.friction.to_bits(), "{line}");
            assert_eq!(
                hex(t[at("restitution")]),
                read.restitution.to_bits(),
                "{line}"
            );
            assert_eq!(hex(t[at("density")]), read.sim_density.to_bits(), "{line}");
            assert_eq!(
                hex(t[at("grav")]),
                read.gravity_modifier.to_bits(),
                "{line}"
            );
            assert_eq!(hex(t[at("buoy")]), read.buoyancy.to_bits(), "{line}");
            assert_eq!(t[at("awake")] == "1", read.active, "{line}");
            let mass = t[at("recmass")];
            if mass != "-" {
                assert_eq!(Some(bits(mass)), read.mass, "{line}");
            }
        }

        // One fixture line, split into its fields.
        let beat = |prefix: &str| -> Vec<String> {
            text.lines()
                .find(|line| line.starts_with(prefix))
                .unwrap_or_else(|| panic!("{prefix}"))
                .split(' ')
                .map(String::from)
                .collect()
        };
        // One placed part's read, by value.
        fn read_one(physics: &crate::Physics, local: u32) -> PrimRead {
            let reads = physics.scene_prim_reads(&[local]).expect("reads");
            *reads[0].as_ref().expect("read")
        }
        // One stored pair's two lines' bits.
        fn pair_bits(read: &PrimRead) -> (u32, u32) {
            (read.friction.to_bits(), read.restitution.to_bits())
        }

        // The setup phase, in the recording's order: every read follows its
        // setter, as the recorder's lines do. The bodies are pending here, on
        // both sides, so no setter wakes anything yet.
        //
        // The preset tables: the InWorldz default first, then the Second Life
        // move, then back. The scene takes the behaviour between calls, as
        // the C# config field does.
        for m in 0..8i32 {
            assert_eq!(
                physics
                    .set_scene_prim_presets(vec![(5207, m)])
                    .expect("presets"),
                1
            );
            let line = beat(&format!("preset inworldz {m} "));
            let (friction, restitution) = pair_bits(&read_one(&physics, 5207));
            assert_eq!(hex(&line[3]), friction, "inworldz {m}");
            assert_eq!(hex(&line[4]), restitution, "inworldz {m}");
        }
        physics
            .set_scene_basic_forces(crate::BasicForces::SecondLife)
            .expect("behaviour");
        for m in 0..8i32 {
            assert_eq!(
                physics
                    .set_scene_prim_presets(vec![(5207, m)])
                    .expect("presets"),
                1
            );
            let line = beat(&format!("preset secondlife {m} "));
            let (friction, restitution) = pair_bits(&read_one(&physics, 5207));
            assert_eq!(hex(&line[3]), friction, "secondlife {m}");
            assert_eq!(hex(&line[4]), restitution, "secondlife {m}");
        }
        physics
            .set_scene_basic_forces(crate::BasicForces::InWorldz)
            .expect("behaviour");
        assert_eq!(
            physics
                .set_scene_prim_presets(vec![(5207, 0)])
                .expect("presets"),
            1
        );
        let line = beat("preset restore 0 ");
        let (friction, restitution) = pair_bits(&read_one(&physics, 5207));
        assert_eq!(hex(&line[3]), friction);
        assert_eq!(hex(&line[4]), restitution);

        // Indices outside the table are ignored: the stored pair stays.
        for (input, prefix) in [(8i32, "preset ignore 8 "), (-1i32, "preset ignore -1 ")] {
            assert_eq!(
                physics
                    .set_scene_prim_presets(vec![(5207, input)])
                    .expect("presets"),
                1
            );
            let line = beat(prefix);
            let (friction, restitution) = pair_bits(&read_one(&physics, 5207));
            assert_eq!(hex(&line[3]), friction);
            assert_eq!(hex(&line[4]), restitution);
        }

        // An entry that names no placed part is not found, whatever the
        // index: the preset's table lookup must not swallow it before the
        // placement check, or the batch count claims a part that does not
        // exist. The recording has no unplaced prim — C# calls `SetMaterial`
        // on the prim itself — so this asserts the API contract the other
        // three setters keep.
        for input in [8i32, 0] {
            assert_eq!(
                physics
                    .set_scene_prim_presets(vec![(5999, input)])
                    .expect("presets"),
                0,
                "unplaced local with index {input}"
            );
        }

        // The clamps, in order, each from the last.
        for (value, friction) in [
            (300.0f32, true),
            (2.0f32, false),
            (-5.0f32, true),
            (-1.0f32, false),
        ] {
            let field = if friction { "friction" } else { "restitution" };
            let hexed = format!("{:08X}", value.to_bits());
            let result = if friction {
                physics.set_scene_prim_friction(vec![(5207, value)])
            } else {
                physics.set_scene_prim_restitution(vec![(5207, value)])
            };
            assert_eq!(result.expect("clamp"), 1);
            let line = beat(&format!("preset clamp {field} {hexed} "));
            let (got_friction, got_restitution) = pair_bits(&read_one(&physics, 5207));
            assert_eq!(hex(&line[4]), got_friction);
            assert_eq!(hex(&line[5]), got_restitution);
        }

        // A distinctive pair, then the refusals: the stored pair stays.
        assert_eq!(
            physics
                .set_scene_prim_friction(vec![(5207, 0.7)])
                .expect("friction"),
            1
        );
        assert_eq!(
            physics
                .set_scene_prim_restitution(vec![(5207, 0.3)])
                .expect("restitution"),
            1
        );
        let line = beat("preset pair ");
        let (friction, restitution) = pair_bits(&read_one(&physics, 5207));
        assert_eq!(hex(&line[2]), friction);
        assert_eq!(hex(&line[3]), restitution);

        assert_eq!(
            physics
                .set_scene_prim_friction(vec![(5207, f32::NAN)])
                .expect("friction"),
            1
        );
        let line = beat("preset reject friction ");
        let (friction, restitution) = pair_bits(&read_one(&physics, 5207));
        assert_eq!(hex(&line[3]), friction);
        assert_eq!(hex(&line[4]), restitution);

        assert_eq!(
            physics
                .set_scene_prim_restitution(vec![(5207, f32::INFINITY)])
                .expect("restitution"),
            1
        );
        let line = beat("preset reject restitution ");
        let (friction, restitution) = pair_bits(&read_one(&physics, 5207));
        assert_eq!(hex(&line[3]), friction);
        assert_eq!(hex(&line[4]), restitution);

        // The density cases on the lone dynamic body: the stored density and
        // the body's mass. The refusal sits between the 2000 case and the
        // clamps, in the recording's order: it keeps the 2000 pair.
        for (value, refused) in [
            (2000.0f32, false),
            (f32::NAN, true),
            (30000.0f32, false),
            (0.5f32, false),
        ] {
            let prefix = if refused {
                "preset reject density ".to_string()
            } else {
                format!("preset density {:08X} ", value.to_bits())
            };
            assert_eq!(
                physics
                    .set_scene_prim_density(vec![(5207, value)])
                    .expect("density"),
                1
            );
            let line = beat(&prefix);
            let read = read_one(&physics, 5207);
            assert_eq!(hex(&line[3]), read.sim_density.to_bits());
            assert_eq!(read.mass.map(|m| m.to_bits()), Some(hex(&line[4])));
        }

        // A static part stores the density and takes no mass.
        assert_eq!(
            physics
                .set_scene_prim_density(vec![(5201, 500.0)])
                .expect("density"),
            1
        );
        let line = beat("slab density ");
        let read = read_one(&physics, 5201);
        assert_eq!(hex(&line[3]), read.sim_density.to_bits());
        assert_eq!(read.mass.map(|m| m.to_bits()), Some(hex(&line[4])));

        // The gravity multiplier cases: the stored value and the body's
        // factor.
        for value in [0.5f32, 50.0f32, -2.0f32] {
            let hexed = format!("{:08X}", value.to_bits());
            assert_eq!(
                physics
                    .set_scene_prim_gravity_modifiers(vec![(5207, value)])
                    .expect("gravity"),
                1
            );
            let line = beat(&format!("preset grav {hexed} "));
            let read = read_one(&physics, 5207);
            assert_eq!(hex(&line[3]), read.gravity_modifier.to_bits());
            assert_eq!(hex(&line[4]), read.gravity_factor.to_bits());
        }
        assert_eq!(
            physics
                .set_scene_prim_gravity_modifiers(vec![(5207, f32::NAN)])
                .expect("gravity"),
            1
        );
        let line = beat("preset reject grav ");
        let read = read_one(&physics, 5207);
        assert_eq!(hex(&line[3]), read.gravity_modifier.to_bits());
        assert_eq!(hex(&line[4]), read.gravity_factor.to_bits());

        // A child's multiplier is kept on the child; the root's body factor
        // stays the root's.
        assert_eq!(
            physics
                .set_scene_prim_gravity_modifiers(vec![(5206, 0.25)])
                .expect("gravity"),
            1
        );
        let line = beat("lchild grav ");
        let child = read_one(&physics, 5206);
        let root = read_one(&physics, 5205);
        assert_eq!(hex(&line[3]), child.gravity_modifier.to_bits());
        assert_eq!(hex(&line[4]), root.gravity_factor.to_bits());

        // The awake bits of the five watched bodies.
        let watched = [5202u32, 5204, 5205, 5208, 5209];
        let watched_reads = |physics: &crate::Physics| -> Vec<bool> {
            physics
                .scene_prim_reads(&watched)
                .expect("reads")
                .into_iter()
                .map(|read| read.expect("read").active)
                .collect()
        };

        for k in 0..heartbeats {
            if k == 1 {
                // The first simulate welded the pair: the compound's mass is
                // the sum of the parts' volumes at their densities, and the
                // body is awake. The child's stored fields rode the weld.
                let weld = beat("weld ");
                let weld_reads = physics.scene_prim_reads(&[5205, 5206]).expect("reads");
                let root = weld_reads[0].as_ref().expect("root read");
                let child = weld_reads[1].as_ref().expect("child read");
                assert_eq!(hex(&weld[2]), root.mass.expect("root mass").to_bits());
                assert_eq!(weld[3] == "1", root.active);
                assert_eq!(hex(&weld[6]), child.friction.to_bits());
                assert_eq!(hex(&weld[7]), child.restitution.to_bits());
                assert_eq!(hex(&weld[8]), child.sim_density.to_bits());
                assert_eq!(hex(&weld[9]), child.gravity_modifier.to_bits());
            }
            if k >= 1 && k + 1 == sleep {
                // The recording scanned for the sleep beat: the beat before
                // it still has a body awake.
                assert!(
                    watched_reads(&physics).iter().any(|awake| *awake),
                    "beat {k} was already asleep"
                );
            }
            if k == sleep {
                // Every watched body is asleep here, as the recording found it.
                assert!(
                    watched_reads(&physics).iter().all(|awake| !*awake),
                    "beat {k} was not the sleep beat"
                );
                // An equal density runs nothing: `Density`'s unchanged early
                // return (`JoltPrim.cs` 1300), the stored value and the mass
                // stay, and the body stays asleep. These read now, before the
                // setters below wake their bodies.
                let density_same = beat("nowake weight density ");
                assert_eq!(
                    physics
                        .set_scene_prim_density(vec![(5208, bits(&density_same[3]))])
                        .expect("density"),
                    1
                );
                let weight_same = read_one(&physics, 5208);
                assert_eq!(hex(&density_same[3]), weight_same.sim_density.to_bits());
                assert_eq!(Some(bits(&density_same[4])), weight_same.mass);
                assert!(!weight_same.active, "an equal density woke the weight");
                // An equal gravity multiplier runs nothing either: the same
                // early return at `JoltPrim.cs` 1443.
                let grav_same = beat("nowake modulus grav ");
                assert_eq!(
                    physics
                        .set_scene_prim_gravity_modifiers(vec![(5209, bits(&grav_same[3]))])
                        .expect("gravity"),
                    1
                );
                let modulus_same = read_one(&physics, 5209);
                assert_eq!(hex(&grav_same[3]), modulus_same.gravity_modifier.to_bits());
                assert_eq!(hex(&grav_same[4]), modulus_same.gravity_factor.to_bits());
                assert!(!modulus_same.active, "an equal gravity woke the modulus");
                // A static slab's new friction wakes the load resting on it.
                let wake = beat("wake slab friction ");
                assert_eq!(
                    physics
                        .set_scene_prim_friction(vec![(5201, bits(&wake[3]))])
                        .expect("friction"),
                    1
                );
                // An equal pair runs nothing: the early return, and no wake.
                let nowake = beat("nowake slab2 friction ");
                assert_eq!(
                    physics
                        .set_scene_prim_friction(vec![(5203, bits(&nowake[3]))])
                        .expect("friction"),
                    1
                );
                // The struck child's preset writes its entry on the root's
                // body and wakes the root.
                let preset = beat("child preset ");
                let material: i32 = preset[2].parse().expect("material");
                assert_eq!(
                    physics
                        .set_scene_prim_presets(vec![(5206, material)])
                        .expect("presets"),
                    1
                );
                // A lone body's density and gravity multiplier take at once,
                // with the recorded inputs.
                let density = beat("weight density ");
                assert_eq!(
                    physics
                        .set_scene_prim_density(vec![(5208, bits(&density[2]))])
                        .expect("density"),
                    1
                );
                let grav = beat("modulus grav ");
                assert_eq!(
                    physics
                        .set_scene_prim_gravity_modifiers(vec![(5209, bits(&grav[2]))])
                        .expect("gravity"),
                    1
                );
                let reads = physics
                    .scene_prim_reads(&[5201, 5202, 5203, 5204, 5205, 5206, 5208, 5209])
                    .expect("reads");
                let mut iter = reads.into_iter();
                let mut next = |name: &str| iter.next().expect(name).expect(name);
                let slab = next("slab");
                let load = next("load");
                let slab2 = next("slab2");
                let load2 = next("load2");
                let root = next("root");
                let child = next("child");
                let weight = next("weight");
                let modulus = next("modulus");
                assert_eq!(hex(&wake[4]), slab.friction.to_bits());
                assert_eq!(hex(&wake[5]), slab.restitution.to_bits());
                assert_eq!(wake[7] == "1", load.active, "the load woke");
                assert_eq!(hex(&nowake[3]), slab2.friction.to_bits());
                assert_eq!(hex(&nowake[4]), slab2.restitution.to_bits());
                assert_eq!(nowake[6] == "1", load2.active);
                assert!(!load2.active, "an equal pair woke the load2");
                assert_eq!(hex(&preset[3]), child.friction.to_bits());
                assert_eq!(hex(&preset[4]), child.restitution.to_bits());
                assert_eq!(
                    child.part,
                    Some((bits(&preset[5]), bits(&preset[6]))),
                    "the child's part entry"
                );
                assert_eq!(hex(&preset[7]), root.friction.to_bits());
                assert_eq!(hex(&preset[8]), root.restitution.to_bits());
                assert_eq!(preset[10] == "1", root.active, "the root woke");
                assert_eq!(hex(&density[3]), weight.sim_density.to_bits());
                assert_eq!(Some(bits(&density[4])), weight.mass);
                assert_eq!(density[5] == "1", weight.active, "the weight woke");
                assert_eq!(hex(&grav[3]), modulus.gravity_modifier.to_bits());
                assert_eq!(hex(&grav[4]), modulus.gravity_factor.to_bits());
                assert_eq!(grav[5] == "1", modulus.active, "the modulus woke");
            }
            if k == sleep + 1 {
                // A welded child's density marks the root for the next
                // simulate's rebuild: the mass on this side of it is still
                // the old one.
                let linkset = beat("linkset density ");
                assert_eq!(
                    physics
                        .set_scene_prim_density(vec![(5206, bits(&linkset[2]))])
                        .expect("density"),
                    1
                );
                let link_reads = physics.scene_prim_reads(&[5206, 5205]).expect("reads");
                let child = link_reads[0].as_ref().expect("child read");
                let root = link_reads[1].as_ref().expect("root read");
                assert_eq!(hex(&linkset[3]), child.sim_density.to_bits());
                assert_eq!(Some(bits(&linkset[4])), root.mass);
                assert_eq!(linkset[5] == "1", root.active);
            }
            if k == sleep + 2 {
                // The rebuild took the child's density: the compound's mass
                // is the sum at the new densities, the child's entry on the
                // new body survived it, and the body is awake.
                let rebuilt = beat("linkset rebuilt ");
                let rebuilt_reads = physics.scene_prim_reads(&[5205, 5206]).expect("reads");
                let root = rebuilt_reads[0].as_ref().expect("root read");
                let child = rebuilt_reads[1].as_ref().expect("child read");
                assert_eq!(Some(bits(&rebuilt[2])), root.mass);
                assert_eq!(rebuilt[3] == "1", root.active);
                assert_eq!(
                    child.part,
                    Some((bits(&rebuilt[4]), bits(&rebuilt[5]))),
                    "the rebuilt part entry"
                );
            }
            physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        }
    }

    /// The batch material APIs admit at most the scene's box slots
    /// (`physics.material-batch`): a batch past it is refused before any
    /// setter runs — including one naming the non-physical part, whose entry
    /// would run the `WakeWhatRestsOn` collide query — and nothing is stored;
    /// a batch at the cap runs and counts every entry. C# has no batch API
    /// (the setters are per-prim properties, `JoltPrim.cs` 1292–1447), so
    /// this is Ferroan's own worker bound. All six batch APIs carry it: the
    /// pair batch the frame and the camera rays use, and the five setter
    /// batches, which share the same per-entry wake-rests query.
    #[test]
    fn the_material_batches_stop_at_the_scene_box_slots() {
        // `MaxBodies = 4`: terrain holds one slot, so the box slots are 3.
        let physics =
            unbudgeted("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\nMaxBodies = 4\n");
        let box_prim = |local: u32, physical: bool| crate::ScenePrim {
            local,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                half: [0.5, 0.5, 0.5],
            }),
            position: [10.0, 40.0, 30.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical,
            convex: false,
            shape_none: false,
            dynamics: physical.then_some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: local,
            friction: 0.7,
            restitution: 0.3,
        };
        assert_eq!(
            physics
                .sync_scene_prims(
                    Vec::new(),
                    vec![box_prim(7001, true), box_prim(7002, false)]
                )
                .expect("sync"),
            2
        );
        let slots = 3usize;

        // One entry past the cap: all six batch APIs refuse, and neither
        // part's stored fields move. The friction and pair batches name the
        // static part, the entry whose refusal must precede its collide
        // query.
        let refused = [
            physics
                .set_scene_prim_friction(vec![(7002u32, 0.9f32); slots + 1])
                .expect_err("oversized friction batch"),
            physics
                .set_scene_prim_materials(vec![(7002u32, 0.9f32, 0.3f32); slots + 1])
                .expect_err("oversized materials batch"),
            physics
                .set_scene_prim_restitution(vec![(7001u32, 0.9f32); slots + 1])
                .expect_err("oversized restitution batch"),
            physics
                .set_scene_prim_presets(vec![(7001u32, 6i32); slots + 1])
                .expect_err("oversized preset batch"),
            physics
                .set_scene_prim_density(vec![(7001u32, 1500.0f32); slots + 1])
                .expect_err("oversized density batch"),
            physics
                .set_scene_prim_gravity_modifiers(vec![(7001u32, 2.0f32); slots + 1])
                .expect_err("oversized gravity batch"),
        ];
        for error in refused {
            assert!(
                matches!(error, crate::native::NativeError::Bounds),
                "{error:?}"
            );
        }
        assert!(ferroan_diag::metrics().contains("physics.material-batch"));
        let reads = physics.scene_prim_reads(&[7001, 7002]).expect("reads");
        for read in reads.iter().flatten() {
            assert_eq!(
                (read.friction.to_bits(), read.restitution.to_bits()),
                (0.7f32.to_bits(), 0.3f32.to_bits()),
                "a refused batch stored a pair"
            );
            assert_eq!(read.sim_density.to_bits(), 1000.0f32.to_bits());
            assert_eq!(read.gravity_modifier.to_bits(), 1.0f32.to_bits());
        }

        // At the cap: the batch runs and counts every entry, the repeated
        // equal applications included.
        assert_eq!(
            physics
                .set_scene_prim_friction(vec![(7001u32, 0.9f32); slots])
                .expect("friction at the cap"),
            slots
        );
        let read = physics.scene_prim_reads(&[7001]).expect("reads");
        assert_eq!(read[0].as_ref().expect("read").friction, 0.9);
    }

    /// The scene's preset table follows the `[Jolt] BasicForcesBehaviour`
    /// the worker starts with, as C# reads its config field on every
    /// `SetMaterial` (`JoltConfig.cs` 32, `MaterialTableFor`,
    /// `JoltPrim.cs` 113–114): a SecondLife config stores SecondLife's
    /// stone row through the preset setter with no runtime behaviour
    /// change, and the pair differs from the InWorldz row a build that
    /// never read the config key would store. The replay drives the runtime
    /// setter; this drives the config wiring into the scene.
    #[test]
    fn the_configured_basic_forces_table_is_the_preset_one() {
        let text = include_str!("../../../fixtures/jolt-record/materials.txt");
        let row = |prefix: &str| -> (u32, u32) {
            let line = text
                .lines()
                .find(|line| line.starts_with(prefix))
                .unwrap_or_else(|| panic!("{prefix}"));
            let t: Vec<&str> = line.split(' ').collect();
            (
                u32::from_str_radix(t[3], 16).expect("friction bits"),
                u32::from_str_radix(t[4], 16).expect("restitution bits"),
            )
        };
        let secondlife = row("preset secondlife 0 ");
        let inworldz = row("preset inworldz 0 ");
        assert_ne!(secondlife, inworldz, "the two tables must differ");

        let physics = unbudgeted(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n\
             BasicForcesBehaviour = SecondLife\n",
        );
        let prim = crate::ScenePrim {
            local: 7001,
            shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                half: [0.5, 0.5, 0.5],
            }),
            position: [10.0, 40.0, 30.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sensor: false,
            phantom: false,
            physical: true,
            convex: false,
            shape_none: false,
            dynamics: Some(crate::PrimDynamics {
                density: 1000.0,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: 7001,
            friction: 0.7,
            restitution: 0.3,
        };
        assert_eq!(
            physics
                .sync_scene_prims(Vec::new(), vec![prim])
                .expect("sync"),
            1
        );
        assert_eq!(
            physics
                .set_scene_prim_presets(vec![(7001u32, 0i32)])
                .expect("presets"),
            1
        );
        let read = physics.scene_prim_reads(&[7001]).expect("reads");
        let read = read[0].as_ref().expect("read");
        assert_eq!(
            (read.friction.to_bits(), read.restitution.to_bits()),
            secondlife,
            "the config's table, as the recording's SecondLife stone row"
        );
        assert_ne!(
            (read.friction.to_bits(), read.restitution.to_bits()),
            inworldz,
            "a build that never read the config key starts InWorldz"
        );
    }

    /// The frame's physics with no ray budget, as the camera replays run it.
    fn unbudgeted(ini: &str) -> crate::Physics {
        let config = ferroan_config::Config::parse(ini).expect("config");
        crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread")
    }
}

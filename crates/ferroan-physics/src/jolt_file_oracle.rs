// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Checks the structure of `fixtures/jolt-file`, the pinned
//! `JoltScene.NoteDilationSample` record. [`crate::DilationWindow`] replays
//! the ratio. All twelve scene A dilation values are pinned here, so a hand
//! edit of the fixture fails ordinary CI. The manifest also names the
//! `JoltCharacter` compile; `character_oracle` replays that fixture. The
//! `stats` line is the reporter transform. It names the analytic cook;
//! `analytic` replays that fixture. The `heightfield` line is the padded
//! field `SetTerrain` stores; `pad_heightfield` replays it. It names the
//! gravity matrix; `gravity` replays that fixture. The manifest also names
//! the collision compile; `collision` replays that fixture. The manifest
//! also names the mesh compile; `mesh` replays that fixture. It names the
//! profile-ring compile; `rings` replays that fixture. `straight` is the
//! uncut box, prism and cylinder. `circular` is the torus, the tube and the
//! sphere. `hollow` is the hollow box, the cut hollow box, the circle with a
//! square hole, the square with a circular hole, and the hollow torus. `sweep` is one path-parameter family
//! at a time: taper, twist, shear and a path cut on the box, then skew,
//! radius offset, revolutions, twist and shear on the torus. `cells` is the
//! sector and span candidates for a box, a cut box, a hollow box, a circle
//! with a square hole and a hollow torus. `sculpt` samples an asymmetric map,
//! a 64×64 stride, a resized torus, mirror, invert and a missing image. It names the crossing
//! compile; `crossing` replays that fixture. It names the vehicle compile;
//! `vehicle_params` replays that fixture. It names the vehicle step;
//! `step_oracle` replays that fixture. It names the console compile;
//! `console_cmds` replays that fixture. It names the physics-enabled compile;
//! `physics_enabled` replays that fixture. `targets` calls
//! `HalcyonBasicForces.MoveToVelocity`, `HeightAbove` and `Hover`.
//! `cook-select` calls `CookMeshShape` and records the backend calls.
//! `camera` calls `RaycastWorld` and records the queued callbacks. The
//! manifest also names the sensor query; `sensor_query` replays that
//! fixture. The manifest also names the avatar status; `avatar_status`
//! replays that fixture.

use std::path::PathBuf;

const WINDOW: u32 = 11;

/// Scene A samples 0 through 11. Samples 0, 1, 3 and 7 are 1, 0.75, 0.625 and 0.5625.
const SCENE_A_DILATION: [&str; 12] = [
    "3F800000", "3F400000", "3F2AAAAB", "3F200000", "3F19999A", "3F155555", "3F124925", "3F100000",
    "3F0E38E4", "3F0CCCCD", "3F0BA2E9", "3EF45D17",
];

#[test]
fn note_dilation_fixture_keeps_the_pinned_structure() {
    assert_eq!(1f32.to_bits(), 0x3F80_0000);
    assert_eq!(0.5f32.to_bits(), 0x3F00_0000);
    assert_eq!(0.25f32.to_bits(), 0x3E80_0000);
    assert_eq!(0.75f32.to_bits(), 0x3F40_0000);
    assert_eq!(0.625f32.to_bits(), 0x3F20_0000);
    assert_eq!(0.5625f32.to_bits(), 0x3F10_0000);
    assert_eq!(SCENE_A_DILATION[0], format!("{:08X}", 1f32.to_bits()));
    assert_eq!(SCENE_A_DILATION[1], format!("{:08X}", 0.75f32.to_bits()));
    assert_eq!(SCENE_A_DILATION[3], format!("{:08X}", 0.625f32.to_bits()));
    assert_eq!(SCENE_A_DILATION[7], format!("{:08X}", 0.5625f32.to_bits()));

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file");
    let manifest = std::fs::read_to_string(root.join("manifest.txt")).expect("manifest");
    let config = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-config/manifest.txt"),
    )
    .expect("config manifest");
    let revision = value(&manifest, "revision ");
    assert_eq!(revision.len(), 40);
    assert!(revision.chars().all(|ch| ch.is_ascii_hexdigit()));
    assert_eq!(revision, value(&config, "revision "));
    assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs\n"));
    assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/JoltConfig.cs\n"));
    assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/JoltCharacter.cs\n"));
    assert!(manifest.contains("compile OpenSim.Region.Framework/Scenes/SimStatsReporter.cs\n"));
    assert!(
        manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/CollisionFrameTracker.cs\n")
    );
    assert!(manifest.contains("compile OpenSim.Region.Framework/Scenes/SceneObjectPart.cs\n"));
    assert!(manifest.contains("compile OpenSim.Region.Framework/Scenes/CollisionSounds.cs\n"));
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/Meshmerizer.cs\n")
    );
    assert!(
        manifest.contains("compile OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/Mesh.cs\n")
    );
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/PrimMesher.cs\n")
    );
    assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs\n"));
    assert!(
        manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/HalcyonBasicForces.cs\n")
    );
    assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/PrimHullCells.cs\n"));
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleController.cs\n")
    );
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleProperties.cs\n")
    );
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleParamCodes.cs\n")
    );
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleSettings.cs\n")
    );
    assert!(
        manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleLimits.cs\n")
    );
    assert!(
        manifest.contains(
            "compile OpenSim.Region.PhysicsModules.Jolt.Vehicles/HalcyonVehicleLaws.cs\n"
        )
    );
    assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/CapacityReport.cs\n"));
    assert!(manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/JoltMetrics.cs\n"));
    assert!(
        manifest.contains("compile OpenSim.Region.PhysicsModules.Jolt/SubstepAccumulator.cs\n")
    );
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Jolt.Backend/IPhysicsBackend.cs\n")
    );
    assert!(manifest.contains("compile OpenSim.Region.Framework/Scenes/Scene.cs\n"));
    assert!(
        manifest.contains(
            "compile OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs\n"
        )
    );
    assert!(manifest.contains(
        "compile OpenSim.Region.OptionalModules/World/SceneCommands/SceneCommandsModule.cs\n"
    ));
    assert!(manifest.lines().any(|line| line == "note-dilation"));
    assert!(manifest.lines().any(|line| line == "character"));
    assert!(manifest.lines().any(|line| line == "stats"));
    assert!(manifest.lines().any(|line| line == "analytic"));
    assert!(manifest.lines().any(|line| line == "heightfield"));
    assert!(manifest.lines().any(|line| line == "gravity"));
    assert!(manifest.lines().any(|line| line == "collision"));
    assert!(manifest.lines().any(|line| line == "mesh"));
    assert!(manifest.lines().any(|line| line == "rings"));
    assert!(manifest.lines().any(|line| line == "straight"));
    assert!(manifest.lines().any(|line| line == "circular"));
    assert!(manifest.lines().any(|line| line == "hollow"));
    assert!(manifest.lines().any(|line| line == "sweep"));
    assert!(manifest.lines().any(|line| line == "cells"));
    assert!(manifest.lines().any(|line| line == "crossing"));
    assert!(manifest.lines().any(|line| line == "vehicle"));
    assert!(manifest.lines().any(|line| line == "vehicle-step"));
    assert!(manifest.lines().any(|line| line == "console"));
    assert!(manifest.lines().any(|line| line == "sensor"));
    assert!(manifest.lines().any(|line| line == "avatar-status"));
    assert!(manifest.lines().any(|line| line == "physics-enabled"));
    assert!(manifest.lines().any(|line| line == "sculpt"));
    assert!(manifest.lines().any(|line| line == "targets"));
    assert!(manifest.lines().any(|line| line == "cook-select"));
    assert!(manifest.lines().any(|line| line == "camera"));
    assert!(
        manifest.contains("compile OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs\n")
    );
    let rays = std::fs::read_to_string(root.join("camera/rays.txt")).expect("camera");
    assert!(rays.contains("method RaycastWorld\n"));
    assert!(rays.contains("filter_bits 22\n"));
    assert_eq!(
        rays.lines()
            .filter(|line| line.starts_with("constraint_plane "))
            .count(),
        2
    );
    assert_eq!(
        rays.lines()
            .filter(|line| line.starts_with("constraint_body "))
            .count(),
        2
    );
    assert!(
        manifest
            .contains("compile OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/SculptMap.cs\n")
    );

    let calls = std::fs::read_to_string(root.join("note-dilation/calls.txt")).expect("calls");
    assert_eq!(calls, expected_calls());

    let result = std::fs::read_to_string(root.join("note-dilation/result.txt")).expect("result");
    assert_result(&result);

    let native = std::fs::read_to_string(root.join("note-dilation/native.txt")).expect("native");
    assert_eq!(native, expected_native());

    let straight = std::fs::read_to_string(root.join("straight/extrude.txt")).expect("straight");
    assert!(straight.starts_with("format 1\n"), "{straight}");
    assert!(straight.contains("case box\n"));
    assert!(straight.contains("case prism\n"));
    assert!(straight.contains("case cylinder\n"));
    assert!(straight.contains("path linear\n"));
    assert!(
        !straight.contains("/home") && !straight.contains("/mnt") && !straight.contains("/tmp")
    );

    let circular = std::fs::read_to_string(root.join("circular/extrude.txt")).expect("circular");
    assert!(circular.starts_with("format 1\n"), "{circular}");
    assert!(circular.contains("case torus\n"));
    assert!(circular.contains("case tube\n"));
    assert!(circular.contains("case sphere\n"));
    assert!(circular.contains("path circular\n"));
    assert!(circular.contains("bottom_cap none\n"));
    assert!(
        !circular.contains("/home") && !circular.contains("/mnt") && !circular.contains("/tmp")
    );

    let hollow = std::fs::read_to_string(root.join("hollow/extrude.txt")).expect("hollow");
    assert!(hollow.starts_with("format 1\n"), "{hollow}");
    assert!(hollow.contains("case box-hollow\n"));
    assert!(hollow.contains("case box-cut-hollow\n"));
    assert!(hollow.contains("case circle-square-hollow\n"));
    assert!(hollow.contains("case square-circle-hollow\n"));
    assert!(hollow.contains("case torus-hollow\n"));
    assert!(hollow.contains("path mixed\n"));
    assert!(hollow.contains("bottom_cap per-case\n"));
    assert!(hollow.contains("hollow 27500\n"));
    assert!(!hollow.contains("/home") && !hollow.contains("/mnt") && !hollow.contains("/tmp"));

    let sweep = std::fs::read_to_string(root.join("sweep/extrude.txt")).expect("sweep");
    assert!(sweep.starts_with("format 1\n"), "{sweep}");
    assert!(sweep.contains("case taper-box\n"));
    assert!(sweep.contains("case twist-box\n"));
    assert!(sweep.contains("case shear-box\n"));
    assert!(sweep.contains("case path-cut-box\n"));
    assert!(sweep.contains("case skew-torus\n"));
    assert!(sweep.contains("case radius-torus\n"));
    assert!(sweep.contains("case turn-torus\n"));
    assert!(sweep.contains("case twist-torus\n"));
    assert!(sweep.contains("case shear-torus\n"));
    assert!(sweep.contains("case taper-skew-torus\n"));
    assert!(sweep.contains("path mixed\n"));
    assert!(sweep.contains("bottom_cap per-case\n"));
    assert!(sweep.contains("source_create PrimMesher.cs 1263\n"));
    assert!(!sweep.contains("/home") && !sweep.contains("/mnt") && !sweep.contains("/tmp"));

    let wire = std::fs::read_to_string(root.join("note-dilation/wire.txt")).expect("wire");
    assert!(wire.starts_with("format 1\n"), "{wire}");
    assert!(wire.contains("method FloatZeroOneToushort\n"));
    assert!(wire.contains("packet RegionData.TimeDilation\n"));
    assert!(!wire.contains("/home") && !wire.contains("/mnt") && !wire.contains("/tmp"));
}

fn expected_calls() -> String {
    let mut text = String::from(
        "format 1\nclock Stopwatch\nunits time_step_seconds gap_ticks\nconfig unused\n",
    );
    text.push_str("\nscene A\n");
    text.push_str("call 3F800000 frequency\n");
    for _ in 0..10 {
        text.push_str("call 3F000000 frequency\n");
    }
    text.push_str("call 3E800000 frequency\n");
    text.push_str("\nscene B\n");
    text.push_str("call 3F800000 1\n");
    text
}

fn expected_native() -> String {
    let mut text = String::from("format 1\n");
    for when in ["before_construct", "after_construct", "after_calls"] {
        text.push_str("observed ");
        text.push_str(when);
        text.push('\n');
        text.push_str("JoltNative.s_loaded null\n");
        text.push_str("JoltNative.s_handle 0\n");
        text.push_str("JoltPhysicsBackend.s_foundationRefCount 0\n");
        text.push_str("joltc_mapped false\n");
    }
    text.push_str(
        "witness s_foundationRefCount stays 0, so JoltPhysicsBackend.Initialize did not call Foundation.Init\n",
    );
    text.push_str("witness joltc is not mapped, so Foundation.Init did not call JPH_Init\n");
    text
}

fn assert_result(text: &str) {
    let (header, scenes) = parse(text);
    assert_eq!(
        header,
        vec![
            "format 1",
            "method NoteDilationSample",
            "source JoltScene.cs 2928-2942",
            "access private",
            "config unused",
            "initialise not_called",
            "clock Stopwatch",
            "units time_step_seconds gap_ticks dilation_ratio",
            "window 11",
            "property_matches_field true",
        ]
    );
    assert_eq!(scenes.len(), 2);
    assert_eq!(scenes[0].0, "A");
    assert_eq!(scenes[1].0, "B");
    let scene_a: Vec<&str> = std::iter::once("3F800000")
        .chain(std::iter::repeat_n("3F000000", 10))
        .chain(std::iter::once("3E800000"))
        .collect();
    assert_scene(&scenes[0].1, &scene_a, "frequency");
    assert_scene(&scenes[1].1, &["3F800000"], "1");
}

fn assert_scene(samples: &[Sample], steps: &[&str], gap: &str) {
    assert_eq!(samples.len(), steps.len() + 1);
    assert_before(&samples[0]);
    // Any frequency above 1 makes a one-tick gap shorter than a 1 second
    // step, so scene B stays at dilation 1. Scene A's gap ticks equal that
    // frequency, which is the fixture's one-second gap.
    const FREQUENCY: i64 = 10_000_000;
    let mut window = crate::DilationWindow::default();
    assert_eq!(window.time_dilation().to_bits(), 1f32.to_bits());
    assert_eq!(window.count(), 0);
    assert_eq!(window.next_slot(), 0);
    for (index, sample) in samples.iter().enumerate().skip(1) {
        let call = index - 1;
        let calls = u32::try_from(index).unwrap();
        let time_step = f32::from_bits(u32::from_str_radix(steps[call], 16).unwrap());
        let gap_ticks = if gap == "frequency" { FREQUENCY } else { 1 };
        window.note_sample(time_step, gap_ticks, FREQUENCY);
        assert_eq!(window.count(), calls.min(WINDOW) as usize);
        assert_eq!(window.next_slot(), (calls % WINDOW) as usize);
        assert_eq!(
            format!("{:08X}", window.time_dilation().to_bits()),
            sample.dilation
        );
        assert_eq!(sample.label, call.to_string());
        assert_eq!(sample.time_step.as_deref(), Some(steps[call]));
        assert_eq!(sample.gap.as_deref(), Some(gap));
        assert_eq!(sample.count, calls.min(WINDOW));
        assert_eq!(sample.next, calls % WINDOW);
        if gap == "frequency" {
            assert_eq!(sample.dilation, SCENE_A_DILATION[call]);
        } else if call == 0 {
            assert_eq!(sample.dilation, format!("{:08X}", 1f32.to_bits()));
        }
        assert_eq!(sample.steps.len(), WINDOW as usize);
        assert_eq!(sample.gaps.len(), WINDOW as usize);
        for slot in 0..WINDOW {
            let step = sample.steps[slot as usize].clone();
            let stored_gap = sample.gaps[slot as usize].clone();
            assert_eq!(sample.step_index[slot as usize], slot);
            assert_eq!(sample.gap_index[slot as usize], slot);
            let written = written_call(call, slot);
            match written {
                None => {
                    assert_eq!(step, zero_double());
                    assert_eq!(stored_gap, zero_double());
                }
                Some(source) => {
                    assert_eq!(step, widened(steps[source]));
                    if gap == "frequency" {
                        assert_eq!(stored_gap, format!("{:016X}", 1f64.to_bits()));
                    } else {
                        assert_eq!(stored_gap, "frequency_divisor");
                    }
                }
            }
            assert_eq!(
                format!("{:016X}", window.step_seconds(slot as usize).to_bits()),
                step
            );
            if gap == "frequency" {
                assert_eq!(
                    format!("{:016X}", window.gap_seconds(slot as usize).to_bits()),
                    stored_gap
                );
            }
        }
    }
}

fn written_call(call: usize, slot: u32) -> Option<usize> {
    let slot = slot as usize;
    if call < slot {
        return None;
    }
    let mut latest = None;
    let mut cursor = slot;
    while cursor <= call {
        latest = Some(cursor);
        cursor += WINDOW as usize;
    }
    latest
}

fn assert_before(sample: &Sample) {
    assert_eq!(sample.label, "before");
    assert!(sample.time_step.is_none());
    assert!(sample.gap.is_none());
    assert_eq!(sample.count, 0);
    assert_eq!(sample.next, 0);
    assert_eq!(sample.dilation, format!("{:08X}", 1f32.to_bits()));
    assert!(sample.steps.iter().all(|step| step == &zero_double()));
    assert!(sample.gaps.iter().all(|gap| gap == &zero_double()));
}

fn widened(bits: &str) -> String {
    let value = f32::from_bits(u32::from_str_radix(bits, 16).unwrap());
    format!("{:016X}", f64::from(value).to_bits())
}

fn zero_double() -> String {
    format!("{:016X}", 0f64.to_bits())
}

fn value(text: &str, prefix: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("missing {prefix}"))
        .to_string()
}

struct Sample {
    label: String,
    time_step: Option<String>,
    gap: Option<String>,
    count: u32,
    next: u32,
    dilation: String,
    step_index: Vec<u32>,
    steps: Vec<String>,
    gap_index: Vec<u32>,
    gaps: Vec<String>,
}

fn parse(text: &str) -> (Vec<&str>, Vec<(&str, Vec<Sample>)>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut header = Vec::new();
    let mut scenes = Vec::new();
    let mut index = 0;
    while index < lines.len() && !lines[index].starts_with("scene ") {
        if !lines[index].is_empty() {
            header.push(lines[index]);
        }
        index += 1;
    }
    while index < lines.len() {
        while index < lines.len() && lines[index].is_empty() {
            index += 1;
        }
        if index >= lines.len() {
            break;
        }
        if lines[index] == "property_matches_field true" {
            header.push(lines[index]);
            index += 1;
            continue;
        }
        assert!(lines[index].starts_with("scene "), "{}", lines[index]);
        let name = &lines[index]["scene ".len()..];
        index += 1;
        let mut samples = Vec::new();
        while index < lines.len() && lines[index].starts_with("sample ") {
            let label = lines[index]["sample ".len()..].to_string();
            index += 1;
            let mut time_step = None;
            let mut gap = None;
            if lines[index].starts_with("time_step ") {
                time_step = Some(lines[index]["time_step ".len()..].to_string());
                index += 1;
                gap = Some(take(&lines, &mut index, "gap "));
            }
            let count = take(&lines, &mut index, "count ").parse().unwrap();
            let next = take(&lines, &mut index, "next ").parse().unwrap();
            let dilation = take(&lines, &mut index, "dilation ");
            let mut step_index = Vec::new();
            let mut steps = Vec::new();
            while index < lines.len() && lines[index].starts_with("step ") {
                let (slot, bits) = slot(lines[index], "step ");
                step_index.push(slot);
                steps.push(bits);
                index += 1;
            }
            let mut gap_index = Vec::new();
            let mut gaps = Vec::new();
            while index < lines.len() && lines[index].starts_with("gap_slot ") {
                let (slot_index, bits) = slot(lines[index], "gap_slot ");
                gap_index.push(slot_index);
                gaps.push(bits);
                index += 1;
            }
            samples.push(Sample {
                label,
                time_step,
                gap,
                count,
                next,
                dilation,
                step_index,
                steps,
                gap_index,
                gaps,
            });
        }
        scenes.push((name, samples));
    }
    (header, scenes)
}

fn take(lines: &[&str], index: &mut usize, prefix: &str) -> String {
    let line = lines[*index];
    *index += 1;
    line.strip_prefix(prefix)
        .unwrap_or_else(|| panic!("{line} is not {prefix}"))
        .to_string()
}

fn slot(line: &str, prefix: &str) -> (u32, String) {
    let rest = line.strip_prefix(prefix).unwrap();
    let (index, bits) = rest.split_once(' ').unwrap();
    (index.parse().unwrap(), bits.to_string())
}

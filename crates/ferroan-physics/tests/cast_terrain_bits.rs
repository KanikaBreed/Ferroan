// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The terrain hit's bits against the pin's own capture:
//! `fixtures/jolt-record/cast-ray-terrain.txt` records the three bit groups
//! `tools/script-oracle/Sets/CastRay.cs`'s stand-in scripts for the cast-ray
//! recording's terrain hit (`fixtures/script-oracle/cast-ray.txt`, Q471) —
//! position z, normal y and depth — from the pin's own `JoltScene`, its
//! `JoltPhysicsBackend` and the deterministic linux-x64 joltc `886e0886` the
//! Pin9 row of REFERENCES.md names (single precision,
//! `CROSS_PLATFORM_DETERMINISTIC`, baseline `det-886e0886-linux-x64`).
//!
//! The test rebuilds the recording's scene — the 256×256 flat map at z 20.0,
//! the vertical ray from (128, 128, 52) down to the terrain the recording's
//! default cast rides, and the scene's one static body, the harness's sampled
//! actor 96 m west and south of the ray's column — and requires this crate's
//! native link to
//! answer the recorded bits exactly, so the authority for the three values is
//! the pin's module and not Ferroan's own physics: the bits the stand-in
//! scripts into the pin's engine seam are the bits the pin's engine answers,
//! measured from the pin, and Ferroan has to reproduce them. The test then
//! ties the capture to the stand-in's own constants (`TerrainZBits`,
//! `TerrainNormalYBits` and the depth the stand-in derives from them), so a
//! capture that moved would redden here until the stand-in, the recording and
//! this test are reconciled; the recording's replay
//! (`crates/ferroan-scene/src/frame/tests/cast_ray_replay.rs`) carries the
//! same agreement on the text side, every said line byte for byte.
//!
//! The scene is the recording's: the cast carries the filter the pin's option
//! walk builds for the default options — back-face cull plus one flag per type
//! the cast does not reject (land, agents, physical, nonphysical), no phantom
//! ask — exactly what `cast_ray`'s `filter_flags` assembles, and the recording
//! pins the layer mask the pin's own `ToQueryFilter` answers for those flags
//! (`filter_bits`), which the test requires to be the mask
//! `to_query_filter` builds from the same flags. Cull alone carries no layer
//! bit and the terrain is filtered out of the cast; the handler's default
//! options never build it, because `filter_flags` answers `None` ("nothing to
//! hit", `[0]` before the engine) for a filter with no type flag. The frame
//! uploads the same field through `Heightmap::from_cells` (`frame.rs`'s
//! terrain leg).
//!
//! The cast runs under the parser's ceiling on the simulator budget
//! (`RayCastSimulatorBudgetMs = 1000`, the production parser accepts at most
//! that): the recording raised the budget to an hour so a busy machine could
//! not cut its casts short, and the replay must not be cut short either, or a
//! refused cast would answer no hits and move the compare with the load.
//!
//! Regenerate the capture with `cargo xtask jolt record` (the Jolt row's
//! producer; ordinary tests replay the committed file and do not run the
//! producer). Run this replay with
//! `cargo test -p ferroan-physics --test cast_terrain_bits`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_physics::{
    AnalyticKind, FILTER_AGENT, FILTER_BACK_FACE_CULL, FILTER_LAND, FILTER_NONPHYSICAL,
    FILTER_PHYSICAL, Physics, to_query_filter,
};

/// The pin-side capture (`tools/jolt-config-oracle/CastRayTerrainOracle.cs`).
const RECORDING: &str = include_str!("../../../fixtures/jolt-record/cast-ray-terrain.txt");

/// The stand-in's three bit groups (`CastRay.cs`'s `TerrainZBits`,
/// `TerrainNormalYBits` and the depth it derives, `position.Z - TerrainZBits`):
/// the position z 20.000009536743164, the normal's y 5.960464477539063e-8 and
/// the depth 31.999990463256836 the recording's hit carries. The capture must
/// carry them, or the stand-in scripts bits the pin's own Jolt does not answer.
const STANDIN_POSITION_Z_BITS: u32 = 0x41A0_0005;
const STANDIN_NORMAL_Y_BITS: u32 = 0x3380_0001;
const STANDIN_DEPTH_BITS: u32 = 0x41FF_FFFB;

/// The default cast's engine filter: back-face cull plus one flag per type the
/// cast does not reject — the recording's stand-in scripts reject nothing —
/// which is `cast_ray::filter_flags(0, false)`'s answer.
const FILTER: u32 =
    FILTER_BACK_FACE_CULL | FILTER_LAND | FILTER_AGENT | FILTER_PHYSICAL | FILTER_NONPHYSICAL;

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).expect("the fixture's bits are hex")
}

fn bits(value: f32) -> u32 {
    value.to_bits()
}

#[test]
fn the_terrain_hit_matches_the_pins_own_capture() {
    // The header keys' values, after the key.
    let value = |key: &str| {
        RECORDING
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .expect(key)
    };
    // The record lines, whole: their fields are positional.
    let line = |key: &str| {
        RECORDING
            .lines()
            .find(|line| line.starts_with(key))
            .expect(key)
    };
    assert_eq!(value("format "), "1");
    assert_eq!(value("scenario "), "cast-ray-terrain");
    assert_eq!(value("baseline "), "det-886e0886-linux-x64");
    // The layer mask the pin's own `ToQueryFilter` answered for the default
    // flags is the mask this test casts with: the fixture's `filter_bits` and
    // `to_query_filter(FILTER)` are one number, or the cast tests a different
    // layer set than the pin's recording walked.
    assert_eq!(
        value("filter_bits ").parse::<u32>().expect("filter bits"),
        to_query_filter(FILTER),
        "the recording's filter is the cast's filter"
    );
    let terrain = hex(value("terrain "));
    let asked: u32 = value("hit_count ").parse().expect("the asked count");

    // The case's ends, and the block the body runs on them (LSLSystemAPI.cs
    // 17584-17585 and 17650-17651): `dir * (1 / dist)` and the length, with
    // no extra metre — the rez block's `dist += 1.0f` is GetNewRezLocation's,
    // not llCastRay's.
    let case_words: Vec<&str> = line("case ").split(' ').collect();
    assert_eq!(
        case_words[1], "main",
        "the one case is the recording's main ray"
    );
    let start: [f32; 3] = std::array::from_fn(|i| f32::from_bits(hex(case_words[3 + i])));
    let end: [f32; 3] = std::array::from_fn(|i| f32::from_bits(hex(case_words[7 + i])));
    let dir = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let dist = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    let inverse = 1.0 / dist;
    let direction = [dir[0] * inverse, dir[1] * inverse, dir[2] * inverse];

    // The recorded cast line carries the same block the test recomputes.
    let cast_words: Vec<&str> = line("cast ").split(' ').collect();
    assert_eq!(cast_words[2], "origin");
    for axis in 0..3 {
        assert_eq!(
            bits(start[axis]),
            hex(cast_words[3 + axis]),
            "the cast's origin is the case's start"
        );
        assert_eq!(
            bits(direction[axis]),
            hex(cast_words[7 + axis]),
            "the cast's direction is dir * (1 / dist)"
        );
    }
    assert_eq!(cast_words[10], "len");
    assert_eq!(
        bits(dist),
        hex(cast_words[11]),
        "the cast's length is the segment's"
    );
    assert_eq!(cast_words[12], "count");
    assert_eq!(
        cast_words[13],
        asked.to_string(),
        "the cast's count is the asked"
    );

    // The recorded hit: the terrain's, at the bits the pin's engine answered.
    let hit_words: Vec<&str> = line("hit ").split(' ').collect();
    assert_eq!(hit_words[2], "id");
    let id: u32 = hit_words[3].parse().expect("the consumer id");
    assert_eq!(hit_words[4], "pos");
    let pos = [hex(hit_words[5]), hex(hit_words[6]), hex(hit_words[7])];
    assert_eq!(hit_words[8], "normal");
    let normal = [hex(hit_words[9]), hex(hit_words[10]), hex(hit_words[11])];
    assert_eq!(hit_words[12], "depth");
    let depth = hex(hit_words[13]);

    // The recording's scene, rebuilt: the flat map at the recorded terrain,
    // its one recorded shape — the harness's sampled actor, static and off the
    // ray's column — one heartbeat, and the cast the fixture recorded.
    let config = ferroan_config::Config::parse(
        "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastSimulatorBudgetMs = 1000\n",
    )
    .expect("the config parses");
    let physics = Physics::start(&config, 1.0 / 11.0).expect("the physics thread starts");
    physics
        .set_scene_terrain(&vec![f32::from_bits(terrain); 256 * 256])
        .expect("the terrain uploads");
    let shapes: Vec<Vec<&str>> = RECORDING
        .lines()
        .filter(|line| line.starts_with("shape "))
        .map(|line| line.split(' ').collect())
        .collect();
    assert_eq!(shapes.len(), 1, "the scene holds the one recorded shape");
    for words in &shapes {
        let field = |name: &str| words.iter().position(|word| *word == name).expect(name) + 1;
        let local: u32 = words[1].parse().expect("the shape's local id");
        let size = std::array::from_fn(|i| f32::from_bits(hex(words[field("size") + i])));
        let position = std::array::from_fn(|i| f32::from_bits(hex(words[field("pos") + i])));
        assert_eq!(
            words[field("physical")],
            "0",
            "the scene's one body is the static actor the harness samples"
        );
        physics
            .add_scene_static(AnalyticKind::Box, size, position, local)
            .expect("the shape uploads");
    }
    physics.heartbeat(1.0 / 11.0).expect("the heartbeat steps");
    let cast = physics
        .raycast_world_filtered(start, direction, dist, asked, FILTER)
        .expect("the cast is answered");
    assert_eq!(
        cast.hits.len(),
        1,
        "the recording's scene answers the one recorded hit: the box sits 96 m west and south of the ray's column"
    );
    let got = &cast.hits[0];
    assert_eq!(got.id, id, "the terrain hit's consumer id");
    for axis in 0..3 {
        assert_eq!(
            bits(got.position[axis]),
            pos[axis],
            "the hit point is the pin's, to the bit"
        );
        assert_eq!(
            bits(got.normal[axis]),
            normal[axis],
            "the face normal is the pin's, to the bit"
        );
    }
    assert_eq!(
        bits(got.depth),
        depth,
        "the depth from the caller's start is the pin's, to the bit"
    );

    // The tie to the stand-in: the capture carries the bits
    // `CastRay.cs` scripts, so the script-oracle recording's terrain hit and
    // the pin's own engine answer are one set of values.
    assert_eq!(
        pos[2], STANDIN_POSITION_Z_BITS,
        "the pin's capture carries the position z the stand-in scripts"
    );
    assert_eq!(
        normal[1], STANDIN_NORMAL_Y_BITS,
        "the pin's capture carries the normal y the stand-in scripts"
    );
    assert_eq!(
        depth, STANDIN_DEPTH_BITS,
        "the pin's capture carries the depth the stand-in derives"
    );
}

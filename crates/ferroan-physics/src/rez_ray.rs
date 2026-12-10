// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (2481-2486, 2488-2493, 2526-2547)
//   Source/OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs (45-72, 80-86)
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs (2283-2284, 2415-2448, 2485-2494)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// The rez cast's entry, its re-normalisation and its count clamp transcribe
// `JoltScene.cs`'s `CastAll` (2415-2448) and remain available under MPL-2.0;
// the filter flags, the hit count and the `ContactResult` fields remain
// available under BSD-3-Clause. Both form part of Ferroan's MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MPL-2.0 AND BSD-3-Clause

//! The rez placement ray (P3.16b).
//!
//! `Scene.GetNewRezLocation` places a new prim with the five-argument cast
//! before it looks at the scene's own geometry (`Scene.cs` 2535–2547): a ray
//! from `RayStart` along `RayEnd - RayStart`, one metre longer than the
//! segment, with `RayFilterFlags.BackFaceCull | land | physical | nonphysical
//! | LSLPhantom` and `physcount` 4 hits, through
//! `Scene.RayCastFiltered` (`Scene.cs` 2488–2493) into
//! `JoltScene.RaycastWorld`'s five-argument entry (`JoltScene.cs` 2283–2284)
//! and `CastAll` (`JoltScene.cs` 2415–2448), charged to the simulator's ray
//! budget (`BudgetFor`). Terrain is in this filter, unlike the arrival
//! landing ray's, so a rez with no target can land on the ground through the
//! physics hit (`Scene.cs` 2551–2565 reads `ConsumerID == 0`).
//!
//! The filter maps to the terrain, static, dynamic and sensor layers
//! ([`REZ_FILTER_BITS`]); `BackFaceCull` maps to no layer, because the bounded
//! cast culls back faces either way (`RayCastLimited` passes `backFaces:
//! false`, `JoltPhysicsBackend.RayCasts.cs` 222–224). A refused or cut-short
//! cast gives the five-argument callers no hits
//! (`JoltScene.cs` 2283–2284), and a gone physics scene answers null
//! (`Scene.cs` 2488–2493), which the caller reads as no hits too.
//!
//! The cast goes through the P3.3 request queue as `Job::RezRay`
//! (`Physics::rez_ray`), answered on the physics thread like the C# cast that
//! takes `_simLock`.
//!
//! [`rez_block`] is the block's own gate and its direction and length
//! (`Scene.cs` 2526–2533); [`rez_placement`] is the selection over the hits
//! (2548–2592): the terrain hit a nil target takes, the named target's hit,
//! the first hit when neither matches, and the `Normal * scale * 0.5` offset
//! with the water compare. [`rez_placement`] answers `None` on an empty hit
//! list, which is the miss: the caller stays on the terrain rule
//! (2658–2666), P2.8a's placement, which stops being the placement when the
//! ray hits.

use crate::camera_ray::{CameraRay, CastLimits};

/// `ToQueryFilter(RayFilterFlags.BackFaceCull | RayFilterFlags.land |
/// RayFilterFlags.physical | RayFilterFlags.nonphysical |
/// RayFilterFlags.LSLPhantom)` (`Scene.cs` 2537–2541, `JoltScene.cs`
/// 2485–2494): `land` is the terrain layer, `nonphysical` the static one,
/// `physical` the dynamic one and `LSLPhantom` (`phantom | volumedtc`) the
/// sensor one. `agent` and `water` are not in the flag set, so the avatar
/// layer is not either. `BackFaceCull` (0x4000) maps to no layer.
///
/// The recording (`fixtures/jolt-record/rez-ray.txt`) emits the pinned
/// `ToQueryFilter`'s own answer as `filter_bits`, and the replay asserts this
/// constant is it, so a mis-transcribed flag cannot pass both sides.
pub const REZ_FILTER_BITS: u32 = 23;

/// `Scene.GetNewRezLocation`'s `int physcount = 4` (`Scene.cs` 2544): the hit
/// count the rez cast asks for. `CastAll` clamps it to `[1, [Jolt]
/// RayCastMaxHits]` (`JoltScene.cs` 2434), and the cast does the same: the
/// span is the config's, which `jolt_config` bounds at 256 and warns about
/// when a config asks past it, as it does for every other cast.
pub const REZ_HIT_COUNT: u32 = 4;

/// One `ContactResult` from the rez cast (`PhysicsScene.cs` 80–86).
///
/// `id` is the `ConsumerID` `CastAll` shapes: the struck child of a welded
/// linkset where the ray hit it, else the body's part local id, and 0 for
/// terrain (`JoltScene.cs` 2437–2448). `GetNewRezLocation` reads it to find
/// the terrain hit and the rezzed target (`Scene.cs` 2555 and 2570).
/// `depth` is measured from the caller's start, not the clipped one
/// (`JoltScene.cs` 2448).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RezHit {
    /// The `ConsumerID`: a part local id, or 0 for terrain.
    pub id: u32,
    /// `Pos`, the hit point.
    pub position: [f32; 3],
    /// `Normal`, the hit face's normal.
    pub normal: [f32; 3],
    /// `Depth`, from the caller's start.
    pub depth: f32,
}

/// `CastAll` (`JoltScene.cs` 2415–2448) for the rez ray: the checks, the
/// re-normalisation and `ClipRay` (2460–2481) from the `camera_ray` port, the
/// bounded cast with the rez filter and the simulator's budget, and the
/// `ContactResult` shaping. `None` is the gone physics scene
/// (`Scene.RayCastFiltered` answers null, `Scene.cs` 2488–2493). A refused or
/// cut-short cast keeps nothing, as `RayCastBounded` answers status without
/// hits (`JoltPhysicsBackend.RayCasts.cs` 320–330), and the five-argument
/// entry gives those callers no hits.
///
/// `direction` is the caller's, which `GetNewRezLocation` already made unit
/// (`Scene.cs` 2531); `CastAll` normalises it again (2424–2425), as this does.
pub(crate) fn rez_cast(
    scene: Option<&mut crate::native::RegionScene>,
    origin: [f32; 3],
    direction: [f32; 3],
    length: f32,
    count: u32,
    limits: CastLimits,
    account: &mut crate::ray_casts::RayCastAccount<'_>,
) -> Vec<RezHit> {
    let Some(scene) = scene else {
        return Vec::new();
    };
    let ray = CameraRay {
        origin,
        direction,
        length,
    };
    let Some((start, unit, from, to)) = crate::camera_ray::clipped(&ray) else {
        return Vec::new();
    };
    // int want = Math.Clamp(Count, 1, _joltConfig.RayCastMaxHits);
    let want = usize::try_from(count)
        .unwrap_or(usize::MAX)
        .clamp(1, limits.max_hits);
    let mut hits = vec![crate::native::SceneRayHit::default(); want];
    // The rez cast is the five-argument entry's, so it is charged to the
    // simulator's budget and counted against what this heartbeat has already
    // spent on it (`JoltScene.cs` 2266–2271 and 2283–2284, `BudgetFor` 2359).
    // The deadline and the charge are set inside `ray_cast_limited`, once it
    // holds the lock, as `RayCastBounded` reads the clock after `_simLock`
    // (305–312 and 354–360).
    let Ok(found) = scene.ray_cast_limited(
        start,
        unit,
        to - from,
        crate::native::CastStop {
            filter: REZ_FILTER_BITS,
            max_tested: limits.max_tested,
            budget: crate::ray_budget::RayCastBudget::Simulator,
            only_body: crate::native::INVALID_BODY,
            part_user_data: 0,
            back_faces: false,
        },
        account,
        &mut hits,
    ) else {
        return Vec::new();
    };
    // The same `ContactResult` shaping as the camera and arrival paths
    // (`JoltScene.cs` 2437–2448), which those fixtures pin.
    hits[..found.kept]
        .iter()
        .map(|hit| {
            let shaped = crate::camera_ray::shaped(hit, from);
            RezHit {
                id: shaped.id,
                position: shaped.position,
                normal: shaped.normal,
                depth: shaped.depth,
            }
        })
        .collect()
}

/// `Scene.GetNewRezLocation`'s cast request (`Scene.cs` 2526–2533): the two
/// gate terms, the unit direction and the length one metre past the segment.
/// `None` is a block that does not cast — `RayEndIsIntersection` is 1
/// (2526), or the segment has no length (2529) — and the caller keeps its own
/// rule.
///
/// The start, the segment and the flag are the packet's, so they are bounded
/// by the circuit that decoded them before they reach here; `CastAll`
/// re-checks finiteness and clips the segment to the region
/// (`JoltScene.cs` 2421–2429), which [`rez_cast`] runs.
///
/// `dir * (1 / dist)` is the reciprocal multiply and `Vector3.Length()` is
/// the float square root of the float squared sum, which is the form
/// `crates/ferroan-scene/src/obb.rs`'s `unit_direction` keeps for the
/// geometric trace beside it; this crate cannot call into that one, so the
/// three lines are here as well. Measured against the pinned
/// `OpenMetaverse.Types` 1.2.9 `Vector3` rather than assumed: on five vectors
/// whose squared sums are not exact, the float square root matched all five
/// and a double one matched three, and the reciprocal multiply matched all
/// five where a component-wise division matched three. The recording emits
/// the direction and the length the pinned runtime used, and the replay
/// asserts these bits. Its `oblique-ground` case is the one that does the
/// work: that segment is not axis-aligned and its squared sum is not exactly
/// representable, so a component-wise division answers `0xBF7FE295` where the
/// reciprocal multiply answers `0xBF7FE296`, and accumulating the same
/// products in a double answers `0x4219445B` where the float accumulation
/// answers `0x4219445A`. Every other case is axis-aligned with a whole-number
/// length, where all four forms agree bit for bit, so that one case is what
/// pins the rounding this file keeps.
pub fn rez_block(
    ray_start: [f32; 3],
    ray_end: [f32; 3],
    ray_end_is_intersection: u8,
) -> Option<([f32; 3], [f32; 3], f32)> {
    // if (RayEndIsIntersection != (byte)1)
    if ray_end_is_intersection == 1 {
        return None;
    }
    let dir = [
        ray_end[0] - ray_start[0],
        ray_end[1] - ray_start[1],
        ray_end[2] - ray_start[2],
    ];
    // float dist = dir.Length();
    let dist = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    // if (dist != 0)
    if dist == 0.0 {
        return None;
    }
    // Vector3 direction = dir * (1 / dist);
    // dist += 1.0f;
    let inverse = 1.0 / dist;
    Some((
        ray_start,
        [dir[0] * inverse, dir[1] * inverse, dir[2] * inverse],
        dist + 1.0,
    ))
}

/// `Scene.GetNewRezLocation`'s selection over the hits (`Scene.cs`
/// 2548–2592), in the C# order. With a nil `RayTargetID` it takes the first
/// hit whose `ConsumerID` is 0, the terrain (2551–2565), walking past any prim
/// in front of it. With a named target it takes the first hit whose part is
/// that target (2566–2583), walking past a stranger. With neither, it takes
/// the first hit (2585–2591).
///
/// `target` is the local id `RayTargetID` names, which is the key
/// `GetSceneObjectPart(uint)` looks a hit's `ConsumerID` up by
/// (`Scene.cs` 5764–5767) and the part's UUID is then compared with
/// `RayTargetID` (2573). A hit whose part is gone is skipped there and cannot
/// match here either.
///
/// A hit is placed at `r.Pos + r.Normal * scale * 0.5` (2557–2559), and the
/// water point replaces it when the water is higher than it (2561).
///
/// `None` is an empty hit list: the miss. The caller stays on the terrain
/// rule (`Scene.cs` 2658–2666), which is P2.8a's placement. A hit the ray
/// found is therefore the placement, and the stand-in only answers a miss.
pub fn rez_placement(
    hits: &[RezHit],
    target: Option<u32>,
    scale: [f32; 3],
    water: [f32; 3],
) -> Option<[f32; 3]> {
    // if (physresults is not null && physresults.Count > 0)
    let first = hits.first()?;
    match target {
        // look for terrain ?
        None => {
            for hit in hits {
                if hit.id == 0 {
                    return Some(higher(placed(hit, scale), water));
                }
            }
        }
        Some(target) => {
            for hit in hits {
                if hit.id == target {
                    return Some(higher(placed(hit, scale), water));
                }
            }
        }
    }
    // else the first we got
    Some(higher(placed(first, scale), water))
}

/// `pos = r.Normal * scale; pos *= 0.5f; pos = r.Pos + pos;`
/// (`Scene.cs` 2557–2559). The multiply by the scale comes before the halve,
/// which is a different float result from halving the scale first.
fn placed(hit: &RezHit, scale: [f32; 3]) -> [f32; 3] {
    let mut pos = hit.position;
    for axis in 0..3 {
        let mut bump = hit.normal[axis] * scale[axis];
        bump *= 0.5;
        pos[axis] = hit.position[axis] + bump;
    }
    pos
}

/// `if (wpos.Z > pos.Z) pos = wpos;` (`Scene.cs` 2561). `wpos` is
/// `(0, 0, Constants.MinSimulationHeight)` unless the ray crosses the water
/// from above, so a placement at or above the water keeps itself.
fn higher(pos: [f32; 3], water: [f32; 3]) -> [f32; 3] {
    if water[2] > pos[2] { water } else { pos }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(value: f32) -> u32 {
        value.to_bits()
    }

    fn hex(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).expect("bits"))
    }

    /// The recording's scene: flat 25 m terrain and the case shapes, one step
    /// to activate them, as the harness run does before its heartbeat-1 casts.
    fn recorded_scene(text: &str) -> crate::Physics {
        // The replay casts under the parser's ceiling on the simulator
        // budget, not the production 5 ms default: the recording raised
        // `[Jolt] RayCastSimulatorBudgetMs` to an hour so a busy machine
        // could not cut its casts short, and the replay must not be cut
        // short either, or the hit counts would move with the load. The
        // production parser accepts at most 1000 ms, a thousand times the
        // microsecond-scale work of these casts.
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastSimulatorBudgetMs = 1000\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        let terrain = hex(text
            .lines()
            .find_map(|line| line.strip_prefix("terrain "))
            .expect("terrain"));
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![terrain; cells])
            .expect("terrain");
        let mut placed = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("shape ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let field = |name: &str| t.iter().position(|w| *w == name).expect(name) + 1;
            let local: u32 = t[1].parse().expect("local");
            let triple = |name: &str| std::array::from_fn(|i| hex(t[field(name) + i]));
            let size = triple("size");
            let position = triple("pos");
            let physical = t[field("physical")] == "1";
            if physical {
                placed.push(crate::ScenePrim {
                    local,
                    shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                        half: [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
                    }),
                    position,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    sensor: false,
                    phantom: false,
                    physical,
                    convex: false,
                    shape_none: false,
                    dynamics: None,
                    link_root: local,
                    friction: 18.0,
                    restitution: 0.5,
                });
            } else {
                physics
                    .add_scene_static(crate::AnalyticKind::Box, size, position, local)
                    .expect("shape");
            }
        }
        if !placed.is_empty() {
            physics.sync_scene_prims(Vec::new(), placed).expect("prims");
        }
        physics.heartbeat(1.0 / 11.0).expect("first heartbeat");
        physics
    }

    /// One parsed case: the packet inputs `GetNewRezLocation` reads, the cast
    /// the pinned runtime made, and the hits it answered.
    struct Case {
        name: String,
        start: [f32; 3],
        end: [f32; 3],
        intersection: u8,
        /// `RayTargetID` as the local id it names, `None` for a nil target.
        target: Option<u32>,
        cast: Option<([f32; 3], [f32; 3], f32, u32)>,
        hits: Vec<RezHit>,
    }

    fn cases(text: &str) -> Vec<Case> {
        let mut out: Vec<Case> = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("case ")) {
            let t: Vec<&str> = line.split(' ').collect();
            out.push(Case {
                name: t[1].to_owned(),
                start: [hex(t[3]), hex(t[4]), hex(t[5])],
                end: [hex(t[7]), hex(t[8]), hex(t[9])],
                intersection: t[13].parse().expect("intersection"),
                target: if t[11] == "nil" {
                    None
                } else {
                    Some(t[11].parse().expect("target"))
                },
                cast: None,
                hits: Vec::new(),
            });
        }
        for line in text.lines().filter(|line| line.starts_with("cast ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let case = out.iter_mut().find(|c| c.name == t[1]).expect("case");
            case.cast = Some((
                [hex(t[3]), hex(t[4]), hex(t[5])],
                [hex(t[7]), hex(t[8]), hex(t[9])],
                hex(t[11]),
                t[13].parse().expect("count"),
            ));
        }
        for line in text.lines().filter(|line| line.starts_with("hit ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let case = out.iter_mut().find(|c| c.name == t[1]).expect("case");
            case.hits.push(RezHit {
                id: t[3].parse().expect("id"),
                position: [hex(t[5]), hex(t[6]), hex(t[7])],
                normal: [hex(t[9]), hex(t[10]), hex(t[11])],
                depth: hex(t[13]),
            });
        }
        out
    }

    /// The recording's placement scale and water height.
    fn inputs(text: &str) -> ([f32; 3], [f32; 3]) {
        let scale = text
            .lines()
            .find_map(|line| line.strip_prefix("scale "))
            .expect("scale");
        let scale: Vec<&str> = scale.split(' ').collect();
        let water = hex(text
            .lines()
            .find_map(|line| line.strip_prefix("water "))
            .expect("water"));
        (
            [hex(scale[0]), hex(scale[1]), hex(scale[2])],
            [0.0, 0.0, water],
        )
    }

    fn find<'a>(parsed: &'a [Case], name: &str) -> &'a Case {
        parsed.iter().find(|case| case.name == name).expect(name)
    }

    /// Pin9's five-argument `RaycastWorld` on the record harness (Q155): the
    /// rez filter over flat terrain with static boxes, cast the way
    /// `GetNewRezLocation` casts. The worker answers the same hits, bit for
    /// bit, through the P3.3 queue, and the block's own start, direction and
    /// length are the recording's.
    #[test]
    fn rez_rays_hit_as_recorded() {
        let text = include_str!("../../../fixtures/jolt-record/rez-ray.txt");
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        assert_eq!(value("scenario "), "rez-ray");
        assert_eq!(value("baseline "), "det-886e0886-linux-x64");
        // The recording's filter bits, read from the pinned `ToQueryFilter`
        // by the oracle: the Rust constant must be the same mask, or the cast
        // tests a different layer set. Terrain is in it (bit 0), which the
        // arrival landing ray's filter is not.
        assert_eq!(value("filter_bits "), REZ_FILTER_BITS.to_string());
        assert_eq!(
            REZ_FILTER_BITS & 1,
            1,
            "the terrain layer is in the rez filter"
        );
        // The recording's hit count is the production `physcount`, and the
        // header agrees with it.
        assert_eq!(value("hit_count "), REZ_HIT_COUNT.to_string());
        let physics = recorded_scene(text);
        let parsed = cases(text);
        assert_eq!(parsed.len(), 12, "every recorded case parsed");
        let mut cast_cases = 0;
        for case in &parsed {
            // The block's own gate and direction (Scene.cs 2526-2533), then
            // the cast it asks for.
            let Some((start, direction, length)) =
                rez_block(case.start, case.end, case.intersection)
            else {
                assert!(
                    case.cast.is_none(),
                    "{}: the gate closed but the recording cast",
                    case.name
                );
                continue;
            };
            cast_cases += 1;
            let (origin, recorded, recorded_length, count) =
                case.cast.as_ref().expect("the recording cast");
            assert_eq!(*count, REZ_HIT_COUNT, "{}: cast count", case.name);
            for axis in 0..3 {
                assert_eq!(
                    bits(start[axis]),
                    bits(origin[axis]),
                    "{}: cast start",
                    case.name
                );
                assert_eq!(
                    bits(direction[axis]),
                    bits(recorded[axis]),
                    "{}: cast direction",
                    case.name
                );
            }
            assert_eq!(
                bits(length),
                bits(*recorded_length),
                "{}: cast length",
                case.name
            );
            let got = physics
                .rez_ray(start, direction, length, *count)
                .expect("answered on the thread");
            assert_eq!(got.len(), case.hits.len(), "{}: hit count", case.name);
            for (got, want) in got.iter().zip(&case.hits) {
                assert_eq!(got.id, want.id, "{}: consumer id", case.name);
                for axis in 0..3 {
                    assert_eq!(
                        bits(got.position[axis]),
                        bits(want.position[axis]),
                        "{}: pos",
                        case.name
                    );
                    assert_eq!(
                        bits(got.normal[axis]),
                        bits(want.normal[axis]),
                        "{}: normal",
                        case.name
                    );
                }
                assert_eq!(bits(got.depth), bits(want.depth), "{}: depth", case.name);
            }
        }
        assert_eq!(cast_cases, 10, "the two gate cases cast nothing");
    }

    /// The placement `Scene.GetNewRezLocation` leaves each recorded case: the
    /// hit its own selection rules pick, at `r.Pos + r.Normal * scale * 0.5`,
    /// with the water compare. The constants are the hand derivation of
    /// `Scene.cs` 2548–2592 applied to the recorded hits, written beside
    /// each case; `GetNewRezLocation` needs a full `Scene`, so the oracle
    /// cannot run it. Each case also pins what a wrong selection would have
    /// answered, so a mis-read rule moves an assertion.
    #[test]
    fn the_placement_takes_the_hit_the_csharp_selects() {
        let text = include_str!("../../../fixtures/jolt-record/rez-ray.txt");
        let (scale, water) = inputs(text);
        assert_eq!(scale, [0.5, 0.5, 0.5], "AddNewPrim's scale (Scene.cs 2686)");
        let parsed = cases(text);
        // (case, expected pos bits, the wrong choice's bits it must not be).
        type Row = (&'static str, [u32; 3], Option<[u32; 3]>);
        let expected: [Row; 9] = [
            // A nil target scans past the box and takes the ground (2555).
            // The wrong answer is the box's own top plus the offset.
            ("terrain", [0x4281_0000, 0x4281_0000, 0x41CA_0008], None),
            (
                "box-then-land",
                [0x42C1_0000, 0x4281_0000, 0x41CA_0008],
                Some([0x42C1_0000, 0x4281_0000, 0x4223_0000]),
            ),
            // The named target is the first hit, ahead of the ground behind
            // it: the target scan answers, not the terrain scan.
            (
                "target-first",
                [0x4300_8000, 0x4281_0000, 0x4223_0000],
                Some([0x4300_8000, 0x4281_0000, 0x41CA_0008]),
            ),
            // The named target is the SECOND hit, behind a stranger: keeping
            // the first would place the prim 10 m too high.
            (
                "target-second",
                [0x4320_8000, 0x4281_0000, 0x4223_0000],
                Some([0x4320_8000, 0x4281_0000, 0x424B_0000]),
            ),
            // The named target is not among the hits, so the block falls to
            // `physresults[0]` (2585), not to the ground.
            (
                "target-missing",
                [0x4340_8000, 0x4281_0000, 0x4223_0000],
                Some([0x4340_8000, 0x4281_0000, 0x41CA_0008]),
            ),
            // A side face: the normal is horizontal, so the offset moves X
            // and the Z stays at the ray's own height.
            ("face-side", [0x435E_4000, 0x4281_0000, 0x41F0_0000], None),
            // The extra metre reached a box whose top is below RayEnd.
            ("extra-metre", [0x4281_0000, 0x42C1_0000, 0x421F_0000], None),
            // An oblique ray onto the ground: the placement carries the hit's
            // skewed X and Y through unchanged, and the terrain rule's
            // stand-in — `RayEnd` plus half the scale's Z (2658–2666) — is not
            // the answer, because the ray hit. The recorded normal's Y is
            // 5.96e-8, and its bump is below this Y's float resolution, so it
            // vanishes and only Z moves.
            (
                "oblique-ground",
                [0x4280_E5EB, 0x4301_65EB, 0x41CA_0006],
                Some([0x4281_0000, 0x4301_8000, 0x41AB_999A]),
            ),
            // `physcount` 4 cut the ground out of this column, so the nil
            // target's scan finds no terrain and falls to the first box.
            ("many", [0x42C1_0000, 0x42C1_0000, 0x4241_0000], None),
        ];
        for (case, (name, want, wrong)) in parsed.iter().zip(&expected) {
            assert_eq!(&case.name, name, "case name");
            let got = rez_placement(&case.hits, case.target, scale, water).expect("a hit answered");
            for axis in 0..3 {
                assert_eq!(bits(got[axis]), want[axis], "{name}: placement");
            }
            if let Some(wrong) = wrong {
                let mut wrong_value = [0.0f32; 3];
                for axis in 0..3 {
                    wrong_value[axis] = f32::from_bits(wrong[axis]);
                }
                assert_ne!(got, wrong_value, "{name}: not the wrong selection");
            }
        }
        // The wrong answers the table names are derivations of the recorded
        // hits, so a case whose hits changed would silently stop testing
        // anything: pin the two scans' inputs.
        let landed = find(&parsed, "box-then-land");
        assert_eq!(landed.hits[0].id, 7401, "the box is the first hit");
        assert_eq!(landed.hits[1].id, 0, "the ground is behind it");
        let second = find(&parsed, "target-second");
        assert_eq!(second.hits[0].id, 7420, "the stranger is first");
        assert_eq!(second.hits[1].id, 7421, "the target is second");
        assert_eq!(second.target, Some(7421));
        let many = find(&parsed, "many");
        assert_eq!(many.hits.len(), 4, "physcount truncated the column");
        assert!(
            !many.hits.iter().any(|hit| hit.id == 0),
            "the ground was cut off by the count"
        );
    }

    /// A miss, and the two gates that cast nothing, leave the placement to
    /// the terrain rule (`Scene.cs` 2658–2666): `rez_placement` answers
    /// `None`, so P2.8a's rule keeps the prim. The rule's own numbers stay
    /// pinned by `crates/ferroan-scene/src/rez.rs`, which already answers
    /// `RayEnd` plus half the scale for a nil target, an intersection flag
    /// and a zero-length ray.
    #[test]
    fn a_miss_leaves_the_placement_to_the_terrain_rule() {
        let text = include_str!("../../../fixtures/jolt-record/rez-ray.txt");
        let (scale, water) = inputs(text);
        let parsed = cases(text);
        // The two gates close the block before it casts (`Scene.cs` 2526 and
        // 2529): no cast line in the recording, no hits, and no placement.
        for name in ["gate-intersection", "gate-coincident"] {
            let case = find(&parsed, name);
            assert!(
                rez_block(case.start, case.end, case.intersection).is_none(),
                "{name}: the gate closed the block"
            );
            assert!(case.cast.is_none(), "{name}: nothing cast");
            assert!(case.hits.is_empty(), "{name}: no hits");
            assert_eq!(
                rez_placement(&case.hits, case.target, scale, water),
                None,
                "{name}: the gate is not a placement"
            );
        }
        // The upward ray is the miss that did cast: its own gate passed, the
        // recording cast, and the answer was empty.
        let miss = find(&parsed, "miss");
        assert!(
            rez_block(miss.start, miss.end, miss.intersection).is_some(),
            "miss: the block casts"
        );
        assert!(miss.cast.is_some(), "miss: the recording cast");
        assert!(miss.hits.is_empty(), "miss: no hits");
        assert_eq!(
            rez_placement(&miss.hits, miss.target, scale, water),
            None,
            "miss: the miss is not a placement"
        );
        // An empty hit list is the miss whatever the target is.
        assert_eq!(rez_placement(&[], Some(7411), scale, water), None);
    }

    /// `if (wpos.Z > pos.Z) pos = wpos;` (Scene.cs 2561): the water point
    /// replaces a lower placement and keeps a higher one. The recording's
    /// water is below every hit, so this is the only case that reads it.
    #[test]
    fn the_water_point_replaces_a_lower_placement() {
        let scale = [0.5f32; 3];
        let hit = RezHit {
            id: 7,
            position: [10.0, 10.0, 25.0],
            normal: [0.0, 0.0, 1.0],
            depth: 35.0,
        };
        // 25.0 + 0.25 = 25.25, below a 30 m water plane.
        let deep = rez_placement(&[hit], None, scale, [0.0, 0.0, 30.0]).expect("placed");
        assert_eq!(deep, [0.0, 0.0, 30.0]);
        // The same placement over a 20 m water plane keeps itself.
        let shallow = rez_placement(&[hit], None, scale, [0.0, 0.0, 20.0]).expect("placed");
        assert_eq!(shallow, [10.0, 10.0, 25.25]);
        // `Constants.MinSimulationHeight`, the no-crossing water point.
        let none = rez_placement(&[hit], None, scale, [0.0, 0.0, -100.0]).expect("placed");
        assert_eq!(none, [10.0, 10.0, 25.25]);
    }

    /// The offset is `r.Normal * scale` halved, not the scale halved first,
    /// and it is a vector: a horizontal normal moves X and Y as well as Z.
    #[test]
    fn the_offset_is_the_normal_times_the_scale_halved() {
        let scale = [0.5f32; 3];
        let water = [0.0, 0.0, -100.0];
        let hit = RezHit {
            id: 7,
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
            depth: 0.0,
        };
        assert_eq!(
            rez_placement(&[hit], None, scale, water),
            Some([1.0, 2.0, 3.25]),
            "a +Z face lifts by a quarter"
        );
        let side = RezHit {
            normal: [-1.0, 0.0, 0.0],
            ..hit
        };
        assert_eq!(
            rez_placement(&[side], None, scale, water),
            Some([0.75, 2.0, 3.0]),
            "a -X face moves X by a quarter"
        );
        // An anisotropic scale offsets each axis by its own half.
        let wide = RezHit {
            normal: [1.0, 0.0, 0.0],
            ..hit
        };
        assert_eq!(
            rez_placement(&[wide], None, [2.0, 4.0, 0.5], water),
            Some([2.0, 2.0, 3.0]),
            "each axis takes its own scale"
        );
    }

    /// The rez cast is the five-argument entry's, so it spends the simulator's
    /// budget and nothing else. At the parser's floor of 0.1 ms, which is 100
    /// ticks on the driven clock's microsecond frequency and so less than one
    /// reading, the first cast is admitted and cut short and answers nothing,
    /// the second is refused, and the report counts both on the simulator's
    /// budget with the script's untouched. That is the pin's own reading:
    /// `BudgetFor` (`JoltScene.cs` 2356–2359) answers `RayCastBudget.Simulator`
    /// for every flag set, and 2268–2271 names the simulator's rez placement
    /// among that entry's callers. No recorded case can tell the three variants
    /// apart, because the recording's budget is an hour and every cast in it is
    /// admitted; the two counter assertions below are what catch a
    /// `rez_cast` charged to `RayCastBudget::None`, which the module's warm-up
    /// casts take and which is counted nowhere, or to `RayCastBudget::Script`.
    #[test]
    fn a_rez_cast_spends_the_simulator_budget_and_nothing_else() {
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastSimulatorBudgetMs = 0.1\n",
        )
        .expect("config");
        let clock = std::sync::Arc::new(crate::ray_budget::test_clock::StepClock::new(250));
        let physics = crate::Physics::start_with_clock(&config, 1.0 / 11.0, clock).expect("thread");
        physics
            .set_scene_terrain(&vec![25.0; crate::native::REGION_METRES.pow(2)])
            .expect("terrain");
        physics
            .add_scene_static(
                crate::AnalyticKind::Box,
                [4.0, 4.0, 1.0],
                [64.5, 64.5, 40.0],
                7341,
            )
            .expect("shape");
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        // The arrival test's own downward ray through the rez entry: the terrain
        // and the box are both in `REZ_FILTER_BITS`, unlike the landing filter.
        let first = physics
            .rez_ray([64.5, 64.5, 300.0], [0.0, 0.0, -1.0], 275.0, REZ_HIT_COUNT)
            .expect("answered");
        assert!(first.is_empty(), "the cast cut short answers nothing");
        let second = physics
            .rez_ray([64.5, 64.5, 300.0], [0.0, 0.0, -1.0], 275.0, REZ_HIT_COUNT)
            .expect("answered");
        assert!(second.is_empty(), "the refused cast answers nothing");
        let stats = physics.ray_budget_report().expect("report").stats;
        assert_eq!(stats.simulator.casts, 2, "both rez casts were counted");
        assert_eq!(stats.simulator.refused, 1, "the second was refused");
        assert_eq!(stats.script.casts, 0, "the script's budget was not touched");
    }
}

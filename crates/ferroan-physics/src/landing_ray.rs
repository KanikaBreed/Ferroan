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
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs (1418-1421, 1528-1602)
//   Source/OpenSim.Framework/Constants.cs (TeleportFlags, 109-152)
//   Source/OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs (45-64, 80-86)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (RayCastFiltered 2488-2493)
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs (2283-2284, 2415-2448, 2485-2494)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// The arrival cast's entry and count clamp transcribe `JoltScene.cs`'s
// `CastAll` (2415-2448) and remain available under MPL-2.0; the landing
// policy, the teleport flags and the filter's source lines remain available
// under BSD-3-Clause. Both form part of Ferroan's MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MPL-2.0 AND BSD-3-Clause

//! The arrival landing ray (P3.16).
//!
//! `ScenePresence.MakeRootAgent` lands a newcomer on the first prim or avatar
//! capsule the arrival ray finds (`ScenePresence.cs` 1543–1602): a downward
//! cast from above the arrival point with
//! `RayFilterFlags.BackFaceCull | RayFilterFlags.PrimsNonPhantomAgents`,
//! through `Scene.RayCastFiltered` (`Scene.cs` 2488–2493) into
//! `JoltScene.RaycastWorld`'s five-argument entry (`JoltScene.cs` 2283–2284)
//! and `CastAll` (`JoltScene.cs` 2415–2448), charged to the simulator's ray
//! budget (`BudgetFor`, 2359). The filter maps to the static, dynamic and
//! avatar layers ([`LANDING_FILTER_BITS`]); terrain is not in it, so the ray
//! never lands on the ground — the scene's own rule does that, and this ray
//! lands on prims. A refused or cut-short cast gives the five-argument callers
//! no hits.
//!
//! [`arrival_landing`] is the landing policy itself: the ground lift, the
//! teleport-flag gate, the distance, and the skip-gap choice over the hits
//! (`PhysMinSkipGap` 20 m, `PhysSkipGapDelta` 30 m, `PhysSearchHeight` 300 m,
//! `PhysNumberCollisions` 30, `ScenePresence.cs` 1418–1421). The cast goes
//! through the P3.3 request queue as `Job::ArrivalRay`
//! (`Physics::arrival_ray`), answered on the physics thread like the C# cast
//! that takes `_simLock`.
//!
//! The hit list is compared bit for bit with the Pin9 recording
//! (`fixtures/jolt-record/landing-ray.txt`, the P3.57 baseline
//! `det-886e0886-linux-x64`), which runs the real five-argument
//! `JoltScene.RaycastWorld` against static, phantom, dynamic and stacked
//! boxes. The policy's landing heights are derived from the cited C# lines
//! applied to those recorded hits: `MakeRootAgent` needs a full `Scene`, so
//! the oracle cannot run it, and the derivation is written beside each
//! expected value in the tests.

use crate::camera_ray::{CameraRay, CastLimits};

/// `ToQueryFilter(RayFilterFlags.BackFaceCull | RayFilterFlags.PrimsNonPhantomAgents)`
/// (`JoltScene.cs` 2485–2494): `PrimsNonPhantomAgents` is
/// `nonphysical | physical | agent` (`PhysicsScene.cs` 64), which maps to the
/// static, dynamic and avatar layers. `BackFaceCull` maps to no layer; the
/// bounded cast culls back faces either way (`RayCastLimited` passes
/// `backFaces: false`, `JoltPhysicsBackend.RayCasts.cs` 222–224).
pub const LANDING_FILTER_BITS: u32 = 14;

/// `ScenePresence.PhysSearchHeight` (1418).
pub const PHYS_SEARCH_HEIGHT: f32 = 300.0;

/// `ScenePresence.PhysMinSkipGap` (1419).
pub const PHYS_MIN_SKIP_GAP: f32 = 20.0;

/// `ScenePresence.PhysSkipGapDelta` (1420).
pub const PHYS_SKIP_GAP_DELTA: f32 = 30.0;

/// `ScenePresence.PhysNumberCollisions` (1421): the hit count the landing
/// cast asks for. `CastAll` clamps it to `[Jolt] RayCastMaxHits`.
pub const PHYS_NUMBER_COLLISIONS: u32 = 30;

/// `TeleportFlags.ViaLocation` (`Constants.cs` 109–152).
pub const TELEPORT_VIA_LOCATION: u32 = 1 << 4;

/// `TeleportFlags.ViaLogin` (`Constants.cs` 109–152).
pub const TELEPORT_VIA_LOGIN: u32 = 1 << 7;

/// `TeleportFlags.ViaRegionID` (`Constants.cs` 109–152).
pub const TELEPORT_VIA_REGION_ID: u32 = 1 << 12;

/// `TeleportFlags.ViaHGLogin` (`Constants.cs` 109–152).
pub const TELEPORT_VIA_HG_LOGIN: u32 = 1 << 30;

/// One `ContactResult` from the landing cast (`PhysicsScene.cs` 80–86).
///
/// `id` is the `ConsumerID` `CastAll` shapes: the struck child of a welded
/// linkset where the ray hit it, else the body's part local id, and 0 for
/// terrain (`JoltScene.cs` 2436–2446). `depth` is measured from the caller's
/// start, not the clipped one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandingHit {
    pub id: u32,
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub depth: f32,
}

/// The arrival as `MakeRootAgent` has it when the landing block runs
/// (`ScenePresence.cs` 1490–1552).
#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    /// `pos` after the illegal-position clamp, before the ground lift.
    pub position: [f32; 3],
    /// `m_scene.GetGroundHeight(pos.X, pos.Y)`, before the `+ .01f`.
    pub ground_height: f32,
    /// `Appearance.AvatarHeight`; `None` is no appearance, which takes the
    /// 0.8 m default half-height.
    pub avatar_height: Option<f32>,
    /// `IsCarriedHere()`.
    pub carried: bool,
    /// What `CheckAndAdjustLandingPoint` reported.
    pub position_changed: bool,
    /// `m_scene.SupportsRayCastFiltered()`: true for the Jolt module
    /// (`JoltScene.cs` 2247), false for BasicPhysics (`PhysicsScene.cs`
    /// 347–350).
    pub supports_filtered: bool,
    /// `m_teleportFlags`.
    pub teleport_flags: u32,
}

/// What the landing block leaves behind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    /// `pos` as `AbsolutePosition` takes it.
    pub position: [f32; 3],
    /// Whether `checkPhysics` ran the cast.
    pub cast: bool,
    /// Whether a hit moved `pos.Z`.
    pub landed: bool,
    /// How many hits the cast answered.
    pub hits: usize,
}

/// The core landing policy: `ScenePresence.MakeRootAgent`'s landing block
/// (`ScenePresence.cs` 1528–1602), in the C# order.
///
/// `cast` runs the arrival ray from the computed start for the computed
/// distance — `Physics::arrival_ray` with `PHYS_NUMBER_COLLISIONS` hits in
/// production. The block lifts `pos.Z` onto the ground, gates on the carry,
/// the landing-point move, the engine's filtered-ray support, the test height
/// and the teleport flags, then chooses where to land: the first hit, unless
/// it is more than [`PHYS_MIN_SKIP_GAP`] + [`PHYS_SKIP_GAP_DELTA`] above the
/// ground, in which case nothing is landed; with more than one hit, the hits
/// sort by depth with .NET's unstable comparison sort and the skip-gap walk
/// picks the choice. A hit that would lower the avatar is not taken.
pub fn arrival_landing(
    arrival: &Arrival,
    cast: impl FnOnce([f32; 3], f32) -> Vec<LandingHit>,
) -> Landing {
    let mut position = arrival.position;
    // float groundHeight = m_scene.GetGroundHeight(pos.X, pos.Y) + .01f;
    let mut ground = arrival.ground_height + 0.01;
    // if (PhysSearchHeight < groundHeight + 100f) physTestHeight = groundHeight + 100f;
    // else physTestHeight = PhysSearchHeight;
    let phys_test_height = if PHYS_SEARCH_HEIGHT < ground + 100.0 {
        ground + 100.0
    } else {
        PHYS_SEARCH_HEIGHT
    };
    // float localAVHalfHeight = 0.8f;
    // if (Appearance != null && Appearance.AvatarHeight > 0)
    //     localAVHalfHeight = 0.5f * Appearance.AvatarHeight;
    let half = match arrival.avatar_height {
        Some(height) if height > 0.0 => 0.5 * height,
        _ => 0.8,
    };
    // groundHeight += localAVHalfHeight;
    // if (!carried && groundHeight > pos.Z) pos.Z = groundHeight;
    ground += half;
    if !arrival.carried && ground > position[2] {
        position[2] = ground;
    }
    // bool checkPhysics = !carried && !positionChanged &&
    //         m_scene.SupportsRayCastFiltered() && pos.Z < physTestHeight &&
    //         ((m_teleportFlags & (ViaLogin | ViaRegionID)) == (ViaLogin | ViaRegionID)
    //         || (m_teleportFlags & ViaLocation) != 0
    //         || (m_teleportFlags & ViaHGLogin) != 0);
    let check_physics = !arrival.carried
        && !arrival.position_changed
        && arrival.supports_filtered
        && position[2] < phys_test_height
        && ((arrival.teleport_flags & (TELEPORT_VIA_LOGIN | TELEPORT_VIA_REGION_ID))
            == (TELEPORT_VIA_LOGIN | TELEPORT_VIA_REGION_ID)
            || arrival.teleport_flags & TELEPORT_VIA_LOCATION != 0
            || arrival.teleport_flags & TELEPORT_VIA_HG_LOGIN != 0);
    let mut landing = Landing {
        position,
        cast: check_physics,
        landed: false,
        hits: 0,
    };
    if !check_physics {
        return landing;
    }
    // float dist = physTestHeight - groundHeight + localAVHalfHeight;
    let dist = phys_test_height - ground + half;
    // Vector3 RayStart = pos; RayStart.Z = physTestHeight;
    let mut start = landing.position;
    start[2] = phys_test_height;
    let mut hits = cast(start, dist);
    landing.hits = hits.len();
    // while (physresults != null && physresults.Count > 0) { ... break; }
    // The list is null only when the physics scene is gone, which answers no
    // hits here, and the body ends in `break`, so the block runs at most once.
    let Some(first) = hits.first() else {
        return landing;
    };
    // float dest = physresults[0].Pos.Z;
    let mut dest = first.position[2];
    // if (dest - groundHeight > PhysMinSkipGap + PhysSkipGapDelta) break;
    if dest - ground > PHYS_MIN_SKIP_GAP + PHYS_SKIP_GAP_DELTA {
        return landing;
    }
    // if (physresults.Count > 1) { physresults.Sort(...Depth...); ...skip-gap walk... }
    if hits.len() > 1 {
        // `List<ContactResult>.Sort` by `a.Depth.CompareTo(b.Depth)`:
        // .NET's unstable comparison introsort, the port `net_sort` keeps.
        crate::net_sort::sort(&mut hits, |a, b| {
            crate::net_sort::float_compare_to(a.depth, b.depth)
        });
        let mut sel = 0usize;
        // float curd = physresults[0].Depth;
        // float nextd = curd + PhysMinSkipGap;
        // float maxDepth = dist - pos.Z;
        let mut curd = hits[0].depth;
        let mut nextd = curd + PHYS_MIN_SKIP_GAP;
        let max_depth = dist - landing.position[2];
        // for(int i = 1; i < count; i++) { curd = physresults[i].Depth;
        //   if(curd >= nextd) { sel = i;
        //     if(curd >= maxDepth || curd >= nextd + PhysSkipGapDelta) break; }
        //   nextd = curd + PhysMinSkipGap; }
        for (i, hit) in hits.iter().enumerate().skip(1) {
            curd = hit.depth;
            if curd >= nextd {
                sel = i;
                if curd >= max_depth || curd >= nextd + PHYS_SKIP_GAP_DELTA {
                    break;
                }
            }
            nextd = curd + PHYS_MIN_SKIP_GAP;
        }
        // dest = physresults[sel].Pos.Z;
        dest = hits[sel].position[2];
    }
    // dest += localAVHalfHeight;
    // if (dest > pos.Z) pos.Z = dest;
    dest += half;
    if dest > landing.position[2] {
        landing.position[2] = dest;
        landing.landed = true;
    }
    landing
}

/// `CastAll` (`JoltScene.cs` 2415–2448) for the arrival ray: the checks, the
/// unit direction and `ClipRay` (2460–2481) from the `camera_ray` port, the
/// bounded cast with the landing filter and the simulator's budget, and the
/// `ContactResult` shaping. `None` is the gone physics scene
/// (`Scene.RayCastFiltered` answers null, `Scene.cs` 2488–2493). A refused or
/// cut-short cast keeps nothing, as `RayCastBounded` answers status without
/// hits (`JoltPhysicsBackend.RayCasts.cs` 320–330), and the five-argument
/// entry gives those callers no hits.
pub(crate) fn landing_cast(
    scene: Option<&mut crate::native::RegionScene>,
    origin: [f32; 3],
    length: f32,
    count: u32,
    limits: CastLimits,
    account: &mut crate::ray_casts::RayCastAccount<'_>,
) -> Vec<LandingHit> {
    let Some(scene) = scene else {
        return Vec::new();
    };
    // MakeRootAgent's fixed direction: `new(0f, 0f, -1f)` (1560).
    let ray = CameraRay {
        origin,
        direction: [0.0, 0.0, -1.0],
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
    // The arrival cast is the five-argument entry's, so it is charged to the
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
            filter: LANDING_FILTER_BITS,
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
    // The same `ContactResult` shaping as the camera path (`JoltScene.cs`
    // 2437–2446), which the camera fixtures pin.
    hits[..found.kept]
        .iter()
        .map(|hit| {
            let shaped = crate::camera_ray::shaped(hit, from);
            LandingHit {
                id: shaped.id,
                position: shaped.position,
                normal: shaped.normal,
                depth: shaped.depth,
            }
        })
        .collect()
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

    /// The fixture's scene: flat 25 m terrain, the case shapes, one step to
    /// activate them, as the harness run does before its heartbeat-1 casts.
    fn recorded_scene(text: &str) -> crate::Physics {
        // The replay casts under the parser's ceiling on the simulator
        // budget, not the production 5 ms default: the recording raised
        // `[Jolt] RayCastSimulatorBudgetMs` to an hour so a busy machine
        // could not cut its casts short, and the replay must not be cut
        // short either, or the hit counts would move with the load. The
        // production parser accepts at most 1000 ms, a million times the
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
            let phantom = t[field("phantom")] == "1";
            if physical || phantom {
                placed.push(crate::ScenePrim {
                    local,
                    shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                        half: [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5],
                    }),
                    position,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    sensor: false,
                    phantom,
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

    /// One parsed case: its policy inputs, its cast and its recorded hits.
    /// `x` and `y` are the case's column on the ground, taken from the
    /// recorded cast's origin (a gate case casts nothing and stays at 0).
    /// `avatar_height` is the recording's header value, which fixes the
    /// policy's half-height: the replay reads it rather than retyping it.
    struct Case {
        name: String,
        ground: f32,
        ask: f32,
        avatar_height: f32,
        x: f32,
        y: f32,
        flags: u32,
        carried: bool,
        changed: bool,
        cast: Option<([f32; 3], f32, u32)>,
        hits: Vec<LandingHit>,
    }

    fn cases(text: &str) -> Vec<Case> {
        // The recording's avatar height, read from the fixture the way the
        // replay test reads the teleport bits: the half-height shifts every
        // landing height, so it comes from the recording, not a literal.
        let avatar_height = text
            .lines()
            .find_map(|line| line.strip_prefix("avatar_height "))
            .and_then(|bits| u32::from_str_radix(bits, 16).ok())
            .map(f32::from_bits)
            .expect("avatar_height");
        let mut out: Vec<Case> = Vec::new();
        for line in text.lines().filter(|line| line.starts_with("case ")) {
            let t: Vec<&str> = line.split(' ').collect();
            out.push(Case {
                name: t[1].to_owned(),
                ground: hex(t[3]),
                ask: hex(t[5]),
                avatar_height,
                x: 0.0,
                y: 0.0,
                flags: u32::from_str_radix(t[7], 16).expect("flags"),
                carried: t[9] == "1",
                changed: t[11] == "1",
                cast: None,
                hits: Vec::new(),
            });
        }
        for line in text.lines().filter(|line| line.starts_with("cast ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let case = out.iter_mut().find(|c| c.name == t[1]).expect("case");
            case.x = hex(t[3]);
            case.y = hex(t[4]);
            case.cast = Some((
                [hex(t[3]), hex(t[4]), hex(t[5])],
                hex(t[11]),
                t[13].parse().expect("count"),
            ));
        }
        for line in text.lines().filter(|line| line.starts_with("hit ")) {
            let t: Vec<&str> = line.split(' ').collect();
            let case = out.iter_mut().find(|c| c.name == t[1]).expect("case");
            case.hits.push(LandingHit {
                id: t[3].parse().expect("id"),
                position: [hex(t[5]), hex(t[6]), hex(t[7])],
                normal: [hex(t[9]), hex(t[10]), hex(t[11])],
                depth: hex(t[13]),
            });
        }
        out
    }

    fn arrival(case: &Case) -> Arrival {
        Arrival {
            position: [case.x, case.y, case.ask],
            ground_height: case.ground,
            avatar_height: Some(case.avatar_height),
            carried: case.carried,
            position_changed: case.changed,
            supports_filtered: true,
            teleport_flags: case.flags,
        }
    }

    /// Pin9's five-argument `RaycastWorld` on the record harness (Q154): the
    /// landing filter, static, phantom, dynamic, stacked, eighteen boxes and
    /// the break-pinned column, cast from above each arrival point. The
    /// worker answers the same hits, bit for bit, through the P3.3 queue, and
    /// the recording's teleport bits are the pinned enum's.
    #[test]
    fn landing_rays_hit_the_boxes_as_recorded() {
        let text = include_str!("../../../fixtures/jolt-record/landing-ray.txt");
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .expect(key)
        };
        assert_eq!(value("scenario "), "landing-ray");
        assert_eq!(value("baseline "), "det-886e0886-linux-x64");
        assert_eq!(value("filter_bits "), LANDING_FILTER_BITS.to_string());
        // The recording's teleport bits, read from the pinned enum
        // (`Constants.cs` 109-152) by the oracle: the Rust constants must be
        // the same bits, or the gate cases test a different flag layout.
        let mut fields = value("teleport_bits ").split(' ');
        let field = |name: &str, fields: &mut std::str::Split<'_, char>| {
            assert_eq!(fields.next(), Some(name));
            u32::from_str_radix(fields.next().expect(name), 16).expect("bits")
        };
        assert_eq!(
            field("via_location", &mut fields),
            TELEPORT_VIA_LOCATION,
            "pinned enum bit"
        );
        assert_eq!(
            field("via_login", &mut fields),
            TELEPORT_VIA_LOGIN,
            "pinned enum bit"
        );
        assert_eq!(
            field("via_region_id", &mut fields),
            TELEPORT_VIA_REGION_ID,
            "pinned enum bit"
        );
        assert_eq!(
            field("via_hg_login", &mut fields),
            TELEPORT_VIA_HG_LOGIN,
            "pinned enum bit"
        );
        assert!(fields.next().is_none(), "no trailing field");
        let physics = recorded_scene(text);
        for case in cases(text) {
            let Some((origin, length, count)) = case.cast else {
                continue;
            };
            // The recorded cast asks the count the production cast will use:
            // `MakeRootAgent` passes `PhysNumberCollisions` (`ScenePresence.cs`
            // 1421 and 1556). A mis-set constant would truncate the
            // eighteen-hit column while every comparison below still ran on
            // the recording's own count.
            assert_eq!(count, PHYS_NUMBER_COLLISIONS, "{}: cast count", case.name);
            let got = physics
                .arrival_ray(origin, length, count)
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
    }

    /// The landing heights the recorded hits leave the policy, derived from
    /// `ScenePresence.cs` 1543–1602 applied to those hits: the box lands on
    /// its top plus the 1 m half; the stacked column lands on the deeper box
    /// the skip-gap walk picks; the far box breaks the block; the bare column
    /// keeps the lifted ground; eighteen hits stay on the top box; the
    /// break-pinned column lands on the middle box the walk's break stops on;
    /// the gate cases cast nothing. `MakeRootAgent` needs a full `Scene`, so
    /// the oracle cannot run it; these constants are the hand derivation
    /// beside the recorded bits, and a wrong policy moves at least one of
    /// them.
    #[test]
    fn the_landing_policy_lands_as_the_recorded_hits_leave_it() {
        let text = include_str!("../../../fixtures/jolt-record/landing-ray.txt");
        let physics = recorded_scene(text);
        // (case, expected pos.Z bits, cast, landed, hits).
        let expected: [(&str, u32, bool, bool, usize); 13] = [
            ("box", 0x4226_0000, true, true, 1),
            ("phantom", 0x4226_0000, true, true, 1),
            ("stack", 0x4226_0000, true, true, 2),
            ("far", 0x41F0_0000, true, false, 1),
            ("bare", 0x41D0_147B, true, false, 0),
            ("dynamic", 0x4226_0000, true, true, 1),
            ("many", 0x4242_0000, true, true, 18),
            // The break stops on the middle box, and the recording's hit on
            // it carries Pos.Z 0x4248_0004 (50.0000152587890625, not the
            // shape's exact 50.0 top): plus the 1 m half (`dest +=
            // localAVHalfHeight`, `ScenePresence.cs` 1598) that is
            // 0x424C_0004, the value the sibling test derives from the hit.
            ("walk-break", 0x424C_0004, true, true, 3),
            ("via-location", 0x4226_0000, true, true, 1),
            ("via-hg", 0x4226_0000, true, true, 1),
            ("gate-flags", 0x41F0_0000, false, false, 0),
            ("gate-carried", 0x41F0_0000, false, false, 0),
            ("gate-changed", 0x41F0_0000, false, false, 0),
        ];
        let parsed = cases(text);
        assert_eq!(parsed.len(), expected.len());
        for (case, (name, z, cast, landed, hits)) in parsed.iter().zip(&expected) {
            assert_eq!(&case.name, name, "case name");
            // The policy on the recorded hits: the derivation's input.
            let recorded = arrival_landing(&arrival(case), |_, _| case.hits.clone());
            assert_eq!(
                bits(recorded.position[2]),
                *z,
                "{name}: recorded-hits landing"
            );
            assert_eq!(recorded.cast, *cast, "{name}: cast");
            assert_eq!(recorded.landed, *landed, "{name}: landed");
            assert_eq!(recorded.hits, *hits, "{name}: hits");
            if let Some((origin, length, count)) = case.cast {
                // The same policy through the real queue: the production
                // path. The cast runs from the start and distance the policy
                // computes, and those are the recorded cast's.
                let mut seen: Option<([f32; 3], f32)> = None;
                let outcome = arrival_landing(&arrival(case), |start, dist| {
                    seen = Some((start, dist));
                    physics
                        .arrival_ray(start, dist, count)
                        .expect("answered on the thread")
                });
                let (start, dist) = seen.expect("the policy cast");
                for axis in 0..3 {
                    assert_eq!(bits(start[axis]), bits(origin[axis]), "{name}: cast start");
                }
                assert_eq!(bits(dist), bits(length), "{name}: cast length");
                assert_eq!(bits(outcome.position[2]), *z, "{name}: live landing");
            } else {
                // A gate case casts nothing: the closure would be a bug.
                let outcome = arrival_landing(&arrival(case), |_, _| {
                    panic!("{} cast despite the gate", case.name)
                });
                assert_eq!(bits(outcome.position[2]), *z, "{name}: gate landing");
                assert!(!outcome.cast, "{name}: no cast");
            }
        }
    }

    /// A wrong policy must fail the recorded cases: first-hit landing picks
    /// the top box of the stacked column, no skip-gap break lands the far
    /// box, and a walk without its break lands nothing on the three-box
    /// column. The expectations above tell those apart; this pins the three
    /// decisions directly on the recorded hits.
    #[test]
    fn the_skip_gap_walk_picks_the_deeper_box_and_the_break_lands_nothing() {
        let text = include_str!("../../../fixtures/jolt-record/landing-ray.txt");
        let parsed = cases(text);
        let stack = parsed.iter().find(|c| c.name == "stack").expect("stack");
        let outcome = arrival_landing(&arrival(stack), |_, _| stack.hits.clone());
        // The walk picks the lower box (7321), not the first hit (7322): the
        // first hit stays under the 50 m break, and the deeper hit's depth is
        // past PhysMinSkipGap and past maxDepth, which select index 1. The
        // recorded order is ascending depth, so index 1 is the lower box.
        assert_eq!(outcome.hits, 2, "both hits are answered");
        assert_eq!(
            bits(outcome.position[2]),
            bits(stack.hits[1].position[2] + 1.0),
            "the lower box plus the half"
        );
        assert_ne!(
            bits(outcome.position[2]),
            bits(stack.hits[0].position[2] + 1.0),
            "not the first hit"
        );
        let far = parsed.iter().find(|c| c.name == "far").expect("far");
        let outcome = arrival_landing(&arrival(far), |_, _| far.hits.clone());
        // 80.5 - 26.01 = 54.49 is past 20 + 30: the block breaks.
        assert_eq!(bits(outcome.position[2]), bits(far.ask), "the asked height");
        assert!(!outcome.landed);
        // The walk's own break, on a non-final index: the depths run 228, 250
        // and 272, so i=1 selects (250 >= 248) and breaks (250 >= maxDepth
        // 244.99) on the middle box. Without the break the walk carries to
        // i=2 (272 >= 270), selects the lowest box and lands nothing: the
        // break changes the choice, so removing it moves this assertion.
        let brk = parsed
            .iter()
            .find(|c| c.name == "walk-break")
            .expect("walk-break");
        let outcome = arrival_landing(&arrival(brk), |_, _| brk.hits.clone());
        assert_eq!(outcome.hits, 3, "all three hits are answered");
        assert_eq!(
            bits(outcome.position[2]),
            bits(brk.hits[1].position[2] + 1.0),
            "the break stops on the middle box"
        );
        assert_ne!(
            bits(outcome.position[2]),
            bits(brk.hits[2].position[2] + 1.0),
            "not the box the break skips"
        );
        assert!(outcome.landed, "the middle box lifts the avatar");
    }

    /// The gate, branch by branch (`ScenePresence.cs` 1542–1548).
    #[test]
    fn the_gate_casts_only_when_the_block_allows_it() {
        let hit = || {
            vec![LandingHit {
                id: 1,
                position: [0.0, 0.0, 40.5],
                normal: [0.0, 0.0, 1.0],
                depth: 259.5,
            }]
        };
        let base = Arrival {
            position: [64.5, 64.5, 30.0],
            ground_height: 25.0,
            avatar_height: Some(2.0),
            carried: false,
            position_changed: false,
            supports_filtered: true,
            teleport_flags: TELEPORT_VIA_LOGIN | TELEPORT_VIA_REGION_ID,
        };
        let landed = |arrival: &Arrival| {
            let mut called = false;
            let outcome = arrival_landing(arrival, |_, _| {
                called = true;
                hit()
            });
            (called, outcome)
        };
        // Both login bits: the cast runs and lands on the box.
        let (called, outcome) = landed(&base);
        assert!(called);
        assert!(outcome.landed);
        assert_eq!(bits(outcome.position[2]), bits(41.5));
        // One of the two bits only: no cast.
        let mut one = base;
        one.teleport_flags = TELEPORT_VIA_LOGIN;
        assert!(!landed(&one).0, "ViaLogin alone");
        let mut other = base;
        other.teleport_flags = TELEPORT_VIA_REGION_ID;
        assert!(!landed(&other).0, "ViaRegionID alone");
        // ViaLocation alone, and ViaHGLogin alone: the cast runs.
        let mut lure = base;
        lure.teleport_flags = TELEPORT_VIA_LOCATION;
        assert!(landed(&lure).0, "ViaLocation");
        let mut hypergrid = base;
        hypergrid.teleport_flags = TELEPORT_VIA_HG_LOGIN;
        assert!(landed(&hypergrid).0, "ViaHGLogin");
        // Carried, moved and unsupported: no cast.
        let mut carried = base;
        carried.carried = true;
        assert!(!landed(&carried).0, "carried");
        let mut changed = base;
        changed.position_changed = true;
        assert!(!landed(&changed).0, "position changed");
        let mut unsupported = base;
        unsupported.supports_filtered = false;
        assert!(!landed(&unsupported).0, "no filtered rays");
        // At or above the test height: no cast.
        let mut high = base;
        high.position[2] = 300.0;
        assert!(!landed(&high).0, "at the test height");
        let mut higher = base;
        higher.position[2] = 400.0;
        assert!(!landed(&higher).0, "above the test height");
    }

    /// The block never lowers the avatar: `if (dest > pos.Z) pos.Z = dest;`
    /// (`ScenePresence.cs` 1599–1600). A chosen hit whose top plus the half
    /// sits at or below the arrival Z leaves the height and `landed` alone;
    /// the cast still ran.
    #[test]
    fn a_hit_at_or_below_the_arrival_z_never_lowers_it() {
        let arrival = Arrival {
            position: [64.5, 64.5, 30.0],
            ground_height: 25.0,
            avatar_height: Some(2.0),
            carried: false,
            position_changed: false,
            supports_filtered: true,
            teleport_flags: TELEPORT_VIA_LOGIN | TELEPORT_VIA_REGION_ID,
        };
        let on = |top: f32| {
            arrival_landing(&arrival, |_, _| {
                vec![LandingHit {
                    id: 1,
                    position: [64.5, 64.5, top],
                    normal: [0.0, 0.0, 1.0],
                    depth: 259.5,
                }]
            })
        };
        // 28.0 plus the 1 m half is 29.0, below the 30.0 arrival.
        let outcome = on(28.0);
        assert!(outcome.cast, "the gate ran the cast");
        assert!(!outcome.landed, "a hit below the arrival Z does not land");
        assert_eq!(bits(outcome.position[2]), bits(30.0), "the height stands");
        // The comparison is C#'s strict `>`: a hit whose top plus the half
        // lands exactly on the arrival Z also leaves it alone.
        let edge = on(29.0);
        assert!(!edge.landed, "at the arrival Z, no");
        assert_eq!(bits(edge.position[2]), bits(30.0), "the height stands");
        // The control: above it, the hit lands on the top plus the half.
        let above = on(29.5);
        assert!(above.landed, "above the arrival Z it lands");
        assert_eq!(bits(above.position[2]), bits(30.5), "the top plus the half");
    }

    /// The lift, the half-height default and the empty list (1528–1542, 1564).
    #[test]
    fn the_lift_the_half_and_the_empty_list_follow_the_block() {
        // The lift: an ask below the lifted ground stands on the ground.
        let arrival = Arrival {
            position: [0.0, 0.0, 20.0],
            ground_height: 25.0,
            avatar_height: Some(2.0),
            carried: false,
            position_changed: false,
            supports_filtered: true,
            teleport_flags: TELEPORT_VIA_LOGIN | TELEPORT_VIA_REGION_ID,
        };
        let outcome = arrival_landing(&arrival, |_, _| Vec::new());
        assert_eq!(bits(outcome.position[2]), bits(26.01), "the lift");
        assert!(outcome.cast);
        assert_eq!(outcome.hits, 0);
        // A carried avatar is not lifted.
        let mut carried = arrival;
        carried.carried = true;
        let outcome = arrival_landing(&carried, |_, _| Vec::new());
        assert_eq!(bits(outcome.position[2]), bits(20.0), "no lift");
        // No appearance, and a non-positive height: the 0.8 m default half.
        for height in [None, Some(0.0), Some(-1.0)] {
            let arrival = Arrival {
                position: [0.0, 0.0, 25.0],
                ground_height: 25.0,
                avatar_height: height,
                carried: false,
                position_changed: false,
                supports_filtered: true,
                teleport_flags: TELEPORT_VIA_LOGIN | TELEPORT_VIA_REGION_ID,
            };
            let outcome = arrival_landing(&arrival, |_, _| Vec::new());
            assert_eq!(bits(outcome.position[2]), bits(25.81), "the 0.8 default");
        }
        // A NaN ground leaves the test height at 300 and the lift alone; the
        // hit still lands.
        let arrival = Arrival {
            position: [0.0, 0.0, 30.0],
            ground_height: f32::NAN,
            avatar_height: Some(2.0),
            carried: false,
            position_changed: false,
            supports_filtered: true,
            teleport_flags: TELEPORT_VIA_LOGIN | TELEPORT_VIA_REGION_ID,
        };
        let outcome = arrival_landing(&arrival, |_, _| {
            vec![LandingHit {
                id: 1,
                position: [0.0, 0.0, 40.5],
                normal: [0.0, 0.0, 1.0],
                depth: 259.5,
            }]
        });
        assert!(outcome.cast);
        assert_eq!(bits(outcome.position[2]), bits(41.5), "the hit lands");
    }

    /// `CastAll`'s refusals answer no hits (2421–2432): a non-positive or
    /// non-finite length, a non-finite origin, and a count clamped to
    /// `[1, RayCastMaxHits]`.
    #[test]
    fn the_cast_refuses_what_castall_refuses() {
        // The parser's ceiling on the simulator budget, as `recorded_scene`
        // sets it: the ordinary cast below must not be cut short by the
        // production 5 ms default on a busy machine.
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastSimulatorBudgetMs = 1000\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&config, 1.0 / 11.0).expect("thread");
        physics
            .set_scene_terrain(&vec![25.0; crate::native::REGION_METRES.pow(2)])
            .expect("terrain");
        physics
            .add_scene_static(
                crate::AnalyticKind::Box,
                [4.0, 4.0, 1.0],
                [64.5, 64.5, 40.0],
                7301,
            )
            .expect("shape");
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let empty = physics
            .arrival_ray([64.5, 64.5, 300.0], 0.0, 30)
            .expect("answered");
        assert!(empty.is_empty(), "a zero length casts nothing");
        let empty = physics
            .arrival_ray([64.5, 64.5, 300.0], -5.0, 30)
            .expect("answered");
        assert!(empty.is_empty(), "a negative length casts nothing");
        let empty = physics
            .arrival_ray([64.5, 64.5, 300.0], f32::NAN, 30)
            .expect("answered");
        assert!(empty.is_empty(), "a NaN length casts nothing");
        let empty = physics
            .arrival_ray([f32::NAN, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert!(empty.is_empty(), "a NaN origin casts nothing");
        // The box still hits with the ordinary cast, and with a count the
        // clamp raises from 0 to 1.
        let hit = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert_eq!(hit.len(), 1, "the ordinary cast hits");
        assert_eq!(hit[0].id, 7301);
        let one = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 0)
            .expect("answered");
        assert_eq!(one.len(), 1, "a zero count clamps to one hit");
        assert_eq!(one[0].id, 7301);
    }

    /// A cut-short cast answers no hits, as Pin9's gives them:
    /// `ClosestHits.Add` sets `CutShort` past `MaxTested` candidates or past
    /// the deadline (`JoltPhysicsBackend.RayCasts.cs` 106–110), `RayCastBounded`
    /// then hands back nothing (325–331), and the five-argument entry returns
    /// that empty list. `RayCastMaxTestedHits = 1` cuts the cast at the second
    /// candidate of the two-box column with no clock involved, so the answer
    /// cannot move with the machine's load; the control answers both hits
    /// without the cut.
    #[test]
    fn a_cut_short_cast_answers_no_hits() {
        let column = |physics: &crate::Physics| {
            physics
                .set_scene_terrain(&vec![25.0; crate::native::REGION_METRES.pow(2)])
                .expect("terrain");
            physics
                .add_scene_static(
                    crate::AnalyticKind::Box,
                    [4.0, 4.0, 1.0],
                    [64.5, 64.5, 40.0],
                    7321,
                )
                .expect("shape");
            physics
                .add_scene_static(
                    crate::AnalyticKind::Box,
                    [4.0, 4.0, 1.0],
                    [64.5, 64.5, 70.0],
                    7322,
                )
                .expect("shape");
            physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        };
        let cut = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastMaxTestedHits = 1\nRayCastSimulatorBudgetMs = 1000\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&cut, 1.0 / 11.0).expect("thread");
        column(&physics);
        let hits = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert!(hits.is_empty(), "the second candidate cuts the cast short");
        let open = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastSimulatorBudgetMs = 1000\n",
        )
        .expect("config");
        let physics = crate::Physics::start_unbudgeted(&open, 1.0 / 11.0).expect("thread");
        column(&physics);
        let hits = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert_eq!(hits.len(), 2, "the ordinary cast answers both boxes");
    }

    /// The arrival cast is the five-argument entry's, so it is admitted against
    /// what this heartbeat has already spent on the simulator's budget, and
    /// refused once that is gone (`RayCastBounded` 277–284, `BudgetFor` 2359).
    /// What the entry answers there is recorded: the `simulator-spent` run's
    /// `filtered-second` in `fixtures/jolt-record/ray-budgets.txt` is refused,
    /// with no hits and no message, because the five-argument entry cannot be
    /// told (`JoltScene.cs` 2262–2264). This is the arrival path's wiring to
    /// that admission, on a clock the test drives so the arithmetic is exact:
    /// the parser's floor of 0.1 ms is 100 ticks at the clock's frequency, less
    /// than one reading, so the first cast is cut short at its first candidate:
    /// three readings, charged from the first to the last for 500 ticks and
    /// moving the clock 750. The second is refused without reading it at all.
    #[test]
    fn a_refused_arrival_cast_answers_no_hits() {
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
        let first = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert!(first.is_empty(), "the cast cut short answers nothing");
        let second = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert!(second.is_empty(), "the refused cast answers nothing");
        let stats = physics.ray_budget_report().expect("report").stats;
        assert_eq!(stats.simulator.casts, 2, "both casts were counted");
        assert_eq!(stats.simulator.cut_short, 1, "the first was cut short");
        assert_eq!(stats.simulator.refused, 1, "the second was refused");
        assert_eq!(
            stats.simulator.ticks_total, 500,
            "the cut-short cast's charge: its first and last readings, with the \
             deadline check's between them"
        );
        assert_eq!(stats.script.casts, 0, "the script's budget was not touched");
    }

    /// The pin runs `BeginRayCastBudget` as the first thing every `Simulate`
    /// does (`JoltScene.cs` 2794, "per heartbeat, at every PhysicsStepRate"),
    /// and says a cast charged to a spent budget "is refused until the next
    /// heartbeat" (`JoltPhysicsBackend.RayCasts.cs` 22). Its own test for the
    /// reset drives many heartbeats: the flood test asserts the budget was
    /// spent in at least 30 of 33 (`RayCastAndPushLimitTests.cs` 561,
    /// 611–613), which only holds if each heartbeat starts the spent time
    /// again. This is the wiring's end of that behaviour on a driven clock:
    /// the two casts of `a_refused_arrival_cast_answers_no_hits` spend and
    /// exhaust the floor budget, a second heartbeat runs the reset, and the
    /// third cast is admitted like the first — cut short and charged its own
    /// 500 ticks. The answers alone cannot tell the two worlds apart, because
    /// the five-argument entry cannot be told a refusal (`JoltScene.cs`
    /// 2262–2264) and both answer nothing; the counters are the readout, as
    /// the pin's own test reads them. With the worker's `begin_heartbeat` call
    /// removed this test is red on three assertions: the refusal count reads 2
    /// where 1 was refused, the cut-short count reads 1 where 2 were cut
    /// short, and the cumulative total reads 500 where both heartbeats'
    /// charges sum to 1000. `casts` (3) and `used_ticks` (500) hold in both
    /// worlds — a refused cast still counts as made (277–284), and the reset's
    /// zero plus the third cast's charge is the same 500 the exhausted budget
    /// already held — so they pin the counting semantics, not this wiring.
    #[test]
    fn the_next_heartbeat_admits_what_the_last_refused() {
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
                7342,
            )
            .expect("shape");
        physics.heartbeat(1.0 / 11.0).expect("heartbeat");
        let first = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert!(first.is_empty(), "the cast cut short answers nothing");
        let second = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert!(second.is_empty(), "the refused cast answers nothing");
        // The second heartbeat runs `BeginRayCastBudget` before its own casts
        // (`JoltScene.cs` 2794), so the spent time starts again and the third
        // cast is admitted like the first.
        physics.heartbeat(1.0 / 11.0).expect("second heartbeat");
        let third = physics
            .arrival_ray([64.5, 64.5, 300.0], 275.0, 30)
            .expect("answered");
        assert!(
            third.is_empty(),
            "the admitted cast is cut short like the first"
        );
        let stats = physics.ray_budget_report().expect("report").stats;
        assert_eq!(stats.simulator.casts, 3, "all three casts were counted");
        assert_eq!(
            stats.simulator.refused, 1,
            "only the middle cast was refused: the reset admitted the third"
        );
        assert_eq!(
            stats.simulator.cut_short, 2,
            "the first and the third were both cut short"
        );
        assert_eq!(
            stats.simulator.used_ticks, 500,
            "the spent time started again at the second heartbeat and the \
             third cast charged its own 500"
        );
        assert_eq!(
            stats.simulator.ticks_total, 1000,
            "the cumulative total keeps both heartbeats' charges"
        );
        assert_eq!(stats.script.casts, 0, "the script's budget was not touched");
    }
}

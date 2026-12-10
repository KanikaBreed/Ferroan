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
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//     (`SupportsRaycastWorldFiltered` and the two entry points 2247-2284,
//      `RaycastActor` 2286-2337, `BudgetFor` 2356-2359, `CastAll` 2415-2452,
//      `ToQueryFilter` 2485-2494)
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.RayCasts.cs
//     (`RayCastLimited` and `RayCastBody` 222-233)
//   Source/OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs
//     (`RayFilterFlags` 45-72, `ContactResult` 78-86, `RaycastActor` 352)
// KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// The three entry points and the backend's bounded cast transcribe `JoltScene.cs`
// and `JoltPhysicsBackend.RayCasts.cs` and remain available under MPL-2.0; the
// filter's flags and the contact result remain available under BSD-3-Clause. Both
// form part of Ferroan's MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0 AND BSD-3-Clause

//! The three ray-cast entry points and the budgets they are charged to (P3.17b).
//!
//! Two `llCastRay` entry points route through `RaycastWorld`, and both must be
//! answered or `llCastRay` returns 0 (`JoltScene.cs` 2249–2256): the
//! five-argument filtered overload, which OpenSim's script engines call, and the
//! four-argument one, which a Halcyon-derived `llCastRay` calls. They are
//! charged to separate budgets, so running one out never refuses a cast on the
//! other (2266–2271). The four-argument caller is the script's, so it is charged
//! to [`RayCastBudget::Script`] and a cast the region had no time left for, or
//! that ran out of it, throws [`RayTimeExceeded`] — Second Life's
//! `RCERR_CAST_TIME_EXCEEDED`. The five-argument caller has no way to be told, so
//! it gets no hits. Nothing in `RayFilterFlags` marks a script's cast today, so
//! every five-argument cast goes to [`RayCastBudget::Simulator`]
//! (`BudgetFor`, 2356–2359).
//!
//! `RaycastActor` is a ray against one part only, as ubODE's is: whatever lies in
//! front of the part is passed through. It is charged to the simulator's budget,
//! and a refused or cut-short cast gives no hits (2286–2292). The pin hits a part
//! welded into its linkset root's body — and the root itself — on the part's own
//! shape, resolving the part's index in `RayCastBounded` (254–270); this row does
//! not port that resolution — its fixture holds no welded linkset, and its own
//! text puts the welded-child sit ray in P3.25 — so an actor ray at a welded
//! child, and at the root whose body holds the weld's compound, answers no hits
//! here: answering the compound body without the resolution would answer its
//! children's sub-shape hits as the root's. The sit ray that uses `RaycastActor`
//! is P3.25.

use crate::native::{INVALID_BODY, RegionScene, SceneRayHit};
use crate::ray_budget::{
    RayBudgetConfig, RayBudgets, RayCastBudget, RayCastStatus, RayClock, RayTimeExceeded,
};

/// `RayFilterFlags.water` (`PhysicsScene.cs` 48). Water has no body.
pub const FILTER_WATER: u32 = 0x01;
/// `RayFilterFlags.land` (49).
pub const FILTER_LAND: u32 = 0x02;
/// `RayFilterFlags.agent` (50).
pub const FILTER_AGENT: u32 = 0x04;
/// `RayFilterFlags.nonphysical` (51).
pub const FILTER_NONPHYSICAL: u32 = 0x08;
/// `RayFilterFlags.physical` (52).
pub const FILTER_PHYSICAL: u32 = 0x10;
/// `RayFilterFlags.phantom` (53).
pub const FILTER_PHANTOM: u32 = 0x20;
/// `RayFilterFlags.volumedtc` (54).
pub const FILTER_VOLUME_DTC: u32 = 0x40;
/// `RayFilterFlags.ContactsUnImportant` (57).
pub const FILTER_CONTACTS_UNIMPORTANT: u32 = 0x2000;
/// `RayFilterFlags.BackFaceCull` (58).
pub const FILTER_BACK_FACE_CULL: u32 = 0x4000;
/// `RayFilterFlags.ClosestHit` (59).
pub const FILTER_CLOSEST_HIT: u32 = 0x8000;
/// `RayFilterFlags.LSLPhantom` (62).
pub const FILTER_LSL_PHANTOM: u32 = FILTER_PHANTOM | FILTER_VOLUME_DTC;
/// `RayFilterFlags.PrimsNonPhantom` (63).
pub const FILTER_PRIMS_NON_PHANTOM: u32 = FILTER_NONPHYSICAL | FILTER_PHYSICAL;
/// `RayFilterFlags.PrimsNonPhantomAgents` (64).
pub const FILTER_PRIMS_NON_PHANTOM_AGENTS: u32 =
    FILTER_NONPHYSICAL | FILTER_PHYSICAL | FILTER_AGENT;
/// `RayFilterFlags.AllPrims` (66).
pub const FILTER_ALL_PRIMS: u32 =
    FILTER_NONPHYSICAL | FILTER_PHANTOM | FILTER_VOLUME_DTC | FILTER_PHYSICAL;
/// `RayFilterFlags.AllButLand` (67).
pub const FILTER_ALL_BUT_LAND: u32 =
    FILTER_AGENT | FILTER_NONPHYSICAL | FILTER_PHYSICAL | FILTER_PHANTOM | FILTER_VOLUME_DTC;
/// `RayFilterFlags.ClosestAndBackCull` (69).
pub const FILTER_CLOSEST_AND_BACK_CULL: u32 = FILTER_CLOSEST_HIT | FILTER_BACK_FACE_CULL;
/// `RayFilterFlags.All` (71).
pub const FILTER_ALL: u32 = 0x3f;

/// `RaycastActor`'s kind bits for one part (`JoltScene.cs` 2303–2307): physical
/// or nonphysical, plus phantom and volume detect. A part whose kind is not in
/// the flags the caller asked for is not answered.
#[must_use]
pub const fn kind_bits(physical: bool, phantom: bool, volume_detect: bool) -> u32 {
    let mut kind = if physical {
        FILTER_PHYSICAL
    } else {
        FILTER_NONPHYSICAL
    };
    if phantom {
        kind |= FILTER_PHANTOM;
    }
    if volume_detect {
        kind |= FILTER_VOLUME_DTC;
    }
    kind
}

/// `ToQueryFilter` (`JoltScene.cs` 2485–2494): the reject-type flags to the
/// layer mask the native filter reads, whose values are `IPhysicsBackend.cs`
/// 217–229 and [`crate::native`]'s `QUERY_*` constants. Water has no body, the
/// three collision-control flags reach no layer, and phantom and volume-detect
/// together map to the sensor layer.
#[must_use]
pub const fn to_query_filter(flags: u32) -> u32 {
    let mut query = 0u32;
    if flags & FILTER_LAND != 0 {
        query |= crate::native::QUERY_TERRAIN;
    }
    if flags & FILTER_NONPHYSICAL != 0 {
        query |= crate::native::QUERY_STATIC;
    }
    if flags & FILTER_PHYSICAL != 0 {
        query |= crate::native::QUERY_DYNAMIC;
    }
    if flags & FILTER_AGENT != 0 {
        query |= crate::native::QUERY_AVATAR;
    }
    if flags & FILTER_LSL_PHANTOM != 0 {
        query |= crate::native::QUERY_SENSOR;
    }
    query
}

/// One part's body, kind and compound part id, as [`RegionScene::prim_actor`]
/// answers them for [`raycast_actor`].
#[derive(Clone, Copy, Debug)]
pub struct PrimActor {
    /// The native body id the part's hits are on. The pin reads it off
    /// `prim.PartBody` (`JoltPrim.cs` 177), which is a welded child's root's for
    /// one welded into a linkset.
    pub body: u32,
    /// The part's kind bits ([`kind_bits`]).
    pub kind: u32,
    /// The part's own local id when its body holds a welded compound, and 0
    /// otherwise: `RayCastBody`'s `partUserData` (`JoltScene.cs` 2324), which
    /// narrows the compound body's hits to this part's own sub-shape
    /// (`JoltPhysicsBackend.RayCasts.cs` 259–269). A lone part answers 0 and
    /// casts its whole body.
    pub part: u32,
}

/// `BudgetFor` (`JoltScene.cs` 2356–2359). Nothing in `RayFilterFlags` marks a
/// script's cast today, so every five-argument cast goes to the simulator's
/// budget, whatever its flags.
#[must_use]
pub const fn budget_for(_flags: u32) -> RayCastBudget {
    RayCastBudget::Simulator
}

/// One `ContactResult` (`PhysicsScene.cs` 80–86) as the three entry points shape
/// it. `id` is `ConsumerID`: the struck part's local id, a linkset's child where
/// the ray hit one, and 0 for the terrain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldHit {
    pub id: u32,
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub depth: f32,
}

/// The four-argument `RaycastWorld`'s answer (`JoltScene.cs` 2274–2281): the
/// hits of a cast that ran, or the exception the script engine reports as
/// Second Life's `RCERR_CAST_TIME_EXCEEDED`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptRayCast {
    pub cast: WorldCast,
    /// `RayCastTimeExceededException`, when the status was not
    /// [`RayCastStatus::Ok`]. Its hits are the cast's own, which are empty.
    pub exceeded: Option<RayTimeExceeded>,
}

impl ScriptRayCast {
    /// `CastAll`'s answer turned into what the four-argument entry returns: the
    /// exception on a status that is not ok, and the hits otherwise. A cast that
    /// did not run keeps its status and its charge, and has no hits.
    pub(crate) fn of(cast: WorldCast) -> Self {
        let exceeded = (cast.status != RayCastStatus::Ok).then_some(RayTimeExceeded {
            status: cast.status,
        });
        Self { cast, exceeded }
    }
}

/// What one cast answered: its status, its hits and what it charged.
///
/// A refused or cut-short cast keeps nothing, as `RayCastBounded` answers a
/// status without hits (`JoltPhysicsBackend.RayCasts.cs` 314–341).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldCast {
    pub status: RayCastStatus,
    pub hits: Vec<WorldHit>,
    /// What the cast charged its budget, in clock ticks. Zero when it was
    /// refused, and when it is charged to no budget.
    pub spent: i64,
}

/// What a cast reads the clock and the budgets through, on the physics thread.
pub struct RayCastAccount<'a> {
    pub clock: &'a dyn RayClock,
    pub budgets: &'a mut RayBudgets,
    pub config: RayBudgetConfig,
}

/// `Math.Clamp(Count, 1, _joltConfig.RayCastMaxHits)`, bounded by what the
/// collector can hold: `RayCastMaxHits` is parsed into 1..256 and
/// [`crate::native::RAY_COLLECT_CAP`] is the same 256, so the clamp is the bound
/// and this only keeps a caller's own count from asking for more than the
/// collector keeps.
fn want_hits(count: u32, max_hits: usize) -> usize {
    usize::try_from(count)
        .unwrap_or(usize::MAX)
        .clamp(1, max_hits.min(crate::native::RAY_COLLECT_CAP))
}

/// `CastAll` (`JoltScene.cs` 2415–2452) for one entry point: the checks and the
/// clip from [`crate::camera_ray::clipped`], the count clamp, the bounded cast on
/// `budget`, and the `ContactResult` shaping. A `None` scene is `_backend == null`
/// and answers no hits with status [`RayCastStatus::Ok`].
///
/// The arguments are the entry point's own, one for one: the scene and its backend,
/// the ray, the count the caller asked for, the layer filter and budget its entry
/// charges to, the region's cast limits and the clock and budgets it reads.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cast_all(
    scene: Option<&mut RegionScene>,
    origin: [f32; 3],
    direction: [f32; 3],
    length: f32,
    count: u32,
    query: u32,
    budget: RayCastBudget,
    limits: crate::camera_ray::CastLimits,
    account: &mut RayCastAccount<'_>,
) -> WorldCast {
    let mut cast = WorldCast::default();
    let Some(scene) = scene else {
        return cast;
    };
    // `qf == QueryFilter.None` answers no hits, as a missing backend does.
    if query == 0 {
        return cast;
    }
    // `int want = Math.Clamp(Count, 1, _joltConfig.RayCastMaxHits);`
    let want = want_hits(count, limits.max_hits);
    let Some((start, unit, from, to)) = crate::camera_ray::clipped(&crate::camera_ray::CameraRay {
        origin,
        direction,
        length,
    }) else {
        return cast;
    };
    let mut hits = vec![SceneRayHit::default(); want];
    let found = scene.ray_cast_limited(
        start,
        unit,
        to - from,
        crate::native::CastStop {
            filter: query,
            max_tested: limits.max_tested,
            budget,
            only_body: INVALID_BODY,
            part_user_data: 0,
            back_faces: false,
        },
        account,
        &mut hits,
    );
    let Ok(found) = found else {
        return cast;
    };
    cast.status = found.status;
    cast.spent = found.spent;
    // `ConsumerID = hits[i].ChildUserData != 0 ? hits[i].ChildUserData :
    // hits[i].UserData`, and `Depth = from + hits[i].Distance` from the caller's
    // start, not the clipped one (2437–2446).
    cast.hits = hits[..found.kept]
        .iter()
        .map(|hit| crate::camera_ray::shaped(hit, from))
        .map(|shaped| WorldHit {
            id: shaped.id,
            position: shaped.position,
            normal: shaped.normal,
            depth: shaped.depth,
        })
        .collect();
    cast
}

/// The four-argument `RaycastWorld` (`JoltScene.cs` 2274–2281): the script's
/// entry, charged to [`RayCastBudget::Script`], which throws
/// [`RayTimeExceeded`] when the status is not [`RayCastStatus::Ok`].
pub fn raycast_world_script(
    scene: Option<&mut RegionScene>,
    origin: [f32; 3],
    direction: [f32; 3],
    length: f32,
    count: u32,
    limits: crate::camera_ray::CastLimits,
    account: &mut RayCastAccount<'_>,
) -> ScriptRayCast {
    let cast = cast_all(
        scene,
        origin,
        direction,
        length,
        count,
        crate::native::QUERY_DEFAULT_BITS,
        RayCastBudget::Script,
        limits,
        account,
    );
    ScriptRayCast::of(cast)
}

/// The five-argument `RaycastWorld` (`JoltScene.cs` 2283–2284): the filtered
/// entry, charged through [`budget_for`], whose status the caller cannot be told
/// and so gets no hits when the cast was refused or cut short.
///
/// One argument per parameter of the C# overload (2283–2284).
#[allow(clippy::too_many_arguments)]
pub fn raycast_world_filtered(
    scene: Option<&mut RegionScene>,
    origin: [f32; 3],
    direction: [f32; 3],
    length: f32,
    count: u32,
    flags: u32,
    limits: crate::camera_ray::CastLimits,
    account: &mut RayCastAccount<'_>,
) -> WorldCast {
    let mut cast = cast_all(
        scene,
        origin,
        direction,
        length,
        count,
        to_query_filter(flags),
        budget_for(flags),
        limits,
        account,
    );
    if cast.status != RayCastStatus::Ok {
        cast.hits.clear();
    }
    cast
}

/// `RaycastActor` (`JoltScene.cs` 2293–2337): a ray against one part only.
///
/// The part's kind must be in `flags`, as ubODE checks it; only prims are
/// answered and an avatar gets no hits, which the kind bits carry. The direction
/// is normalised and the ray clipped as `CastAll` clips it. Back faces count
/// unless the caller asks to cull them, so a ray that starts inside the part hits
/// the face it leaves by. The depth is from the caller's start, not the clipped
/// one, and the consumer id is the part's own local id.
///
/// A part welded into its linkset is answered on the compound and keeps only
/// the hits on the part's own sub-shape: the pin casts both the child and the
/// root on the root's compound body and resolves the part's index in
/// `RayCastBounded` (254–270) from the `partUserData` of `JoltScene.cs` 2324,
/// the root's own local id being sub-shape 0 (`JoltPrim.cs` 2099). The sit ray
/// of P3.25 is the caller that recording pins (`fixtures/jolt-record/sit-ray.txt`).
///
/// One argument per parameter of `RaycastActor` (2293), plus the limits and the
/// account the cast runs on.
#[allow(clippy::too_many_arguments)]
pub fn raycast_actor(
    scene: Option<&mut RegionScene>,
    local: u32,
    origin: [f32; 3],
    direction: [f32; 3],
    length: f32,
    count: u32,
    flags: u32,
    limits: crate::camera_ray::CastLimits,
    account: &mut RayCastAccount<'_>,
) -> WorldCast {
    let mut cast = WorldCast::default();
    let Some(scene) = scene else {
        return cast;
    };
    // `backend == null || actor is not JoltPrim prim || prim.IsRemoved`, and
    // `!body.IsValid || !(length > 0f) || !float.IsFinite(length) ||
    // !position.IsFinite() || !direction.IsFinite()` (2296–2301).
    let Some(actor) = scene.prim_actor(local) else {
        return cast;
    };
    if !length.is_finite()
        || length <= 0.0
        || !origin.iter().all(|value| value.is_finite())
        || !direction.iter().all(|value| value.is_finite())
    {
        return cast;
    }
    // `if ((kind & flags) == 0) return results;` (2308–2309).
    if actor.kind & flags == 0 {
        return cast;
    }
    // `dn.Normalize()`, the `IsFinite` and zero checks and `ClipRay` (2311–2317),
    // the same clip `CastAll` runs; `Vector3 start = position + dn * from` is
    // what `clipped` returns as its start.
    let Some((start, unit, from, to)) = crate::camera_ray::clipped(&crate::camera_ray::CameraRay {
        origin,
        direction,
        length,
    }) else {
        return cast;
    };
    // `int want = (flags & RayFilterFlags.ClosestHit) != 0 ? 1 :
    // Math.Clamp(Count, 1, _joltConfig.RayCastMaxHits);` (2319).
    let want = if flags & FILTER_CLOSEST_HIT != 0 {
        1
    } else {
        want_hits(count, limits.max_hits)
    };
    // `bool backFaces = (flags & RayFilterFlags.BackFaceCull) == 0;` (2323).
    let back_faces = flags & FILTER_BACK_FACE_CULL == 0;
    let mut hits = vec![SceneRayHit::default(); want];
    let budget = budget_for(flags);
    let found = scene.ray_cast_limited(
        start,
        unit,
        to - from,
        crate::native::CastStop {
            // `RayCastBody` passes `QueryFilter.None` and the body itself: every
            // layer, that body's hits only (`JoltPhysicsBackend.RayCasts.cs`
            // 226–232 and 310), narrowed to the part's own sub-shape on a
            // welded compound (`partUserData`, 259–269).
            filter: 0,
            max_tested: limits.max_tested,
            budget,
            only_body: actor.body,
            part_user_data: actor.part,
            back_faces,
        },
        account,
        &mut hits,
    );
    let Ok(found) = found else {
        return cast;
    };
    cast.status = found.status;
    cast.spent = found.spent;
    // A refused or cut-short cast gives no hits (2290–2291), and
    // `RayCastBounded` answers no hits with that status.
    if found.status != RayCastStatus::Ok {
        return cast;
    }
    cast.hits = hits[..found.kept]
        .iter()
        .map(|hit| WorldHit {
            // `ConsumerID = prim.LocalID`, not the hit's user data: the ray is
            // against this part, whatever body carries it.
            id: local,
            position: hit.point,
            normal: hit.normal,
            // `from + hits[i].Distance`, from the caller's start (2333).
            depth: from + hit.distance,
        })
        .collect();
    cast
}

#[cfg(test)]
mod tests {
    use crate::ray_budget::{
        RayBudgetReport, RayCastStatus,
        test_clock::{FREQUENCY as CLOCK_FREQUENCY, StepClock},
    };
    use std::sync::Arc;

    /// The P3.17b recording (`fixtures/jolt-record/ray-budgets.txt`): three runs
    /// of the pinned module on the harness with a clock the recording drives, and
    /// for every cast its status, its hits, the ticks it charged and moved, and
    /// the whole counter set after it.
    const RECORDING: &str = include_str!("../../../fixtures/jolt-record/ray-budgets.txt");

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Entry {
        Script,
        Filtered,
        Actor,
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Hit {
        id: u32,
        position: [f32; 3],
        normal: [f32; 3],
        depth: f32,
    }

    /// `FillRayCastStats`' ray fields (`JoltPhysicsBackend.RayCasts.cs` 368–377)
    /// as the recording writes them: the ticks and the milliseconds both.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Counters {
        raycasts: i64,
        refused: i64,
        cut_short: i64,
        ticks: i64,
        max_heartbeat_ticks: i64,
        script: [i64; 4],
        simulator: [i64; 4],
        ms_total_bits: u64,
        max_ms_bits: u64,
    }

    struct Shape {
        local: u32,
        size: [f32; 3],
        position: [f32; 3],
        physical: bool,
    }

    struct Cast {
        name: String,
        entry: Entry,
        local: u32,
        origin: [f32; 3],
        direction: [f32; 3],
        length: f32,
        count: u32,
        flags: u32,
        status: String,
        message: Option<String>,
        hits: Vec<Hit>,
        charged: i64,
        moved: i64,
        counters: Counters,
    }

    struct Run {
        name: String,
        script_ms: f32,
        simulator_ms: f32,
        shapes: Vec<Shape>,
        casts: Vec<Cast>,
        end: Option<Counters>,
    }

    struct Header {
        scenario: String,
        baseline: String,
        step: i64,
        frequency: i64,
        clip_margin: f32,
        clip_min_z: f32,
        clip_max_z: f32,
        terrain: f32,
    }

    fn bits(value: f32) -> u32 {
        value.to_bits()
    }

    fn hex(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).expect("float bits"))
    }

    fn words(line: &str) -> Vec<&str> {
        line.split(' ').collect()
    }

    /// A key as the recording writes it, without the space that follows it.
    fn key(name: &str) -> &str {
        name.strip_suffix(' ').unwrap_or(name)
    }

    /// The word after `name` on a line. The call sites name a key as the recording
    /// writes it, with the space that follows, so the trailing space is dropped
    /// here: `words` has already split the line.
    fn field<'a>(fields: &[&'a str], name: &str) -> &'a str {
        let name = key(name);
        let at = fields
            .iter()
            .position(|word| *word == name)
            .unwrap_or_else(|| panic!("{name} on {fields:?}"));
        fields[at + 1]
    }

    /// The three float bits after `name`.
    fn triple(fields: &[&str], name: &str) -> [f32; 3] {
        let name = key(name);
        let at = fields
            .iter()
            .position(|word| *word == name)
            .unwrap_or_else(|| panic!("{name} on {fields:?}"));
        std::array::from_fn(|index| hex(fields[at + 1 + index]))
    }

    /// One budget's four counters: casts, refused, cut short and the ticks total.
    fn budget_counter(fields: &[&str], name: &str) -> [i64; 4] {
        let name = key(name);
        let at = fields
            .iter()
            .position(|word| *word == name)
            .unwrap_or_else(|| panic!("{name} on {fields:?}"));
        std::array::from_fn(|index| fields[at + 1 + index].parse().expect("counter"))
    }

    fn counters(line: &str) -> Counters {
        let fields = words(line);
        Counters {
            raycasts: field(&fields, "raycasts ").parse().expect("raycasts"),
            refused: field(&fields, "refused ").parse().expect("refused"),
            cut_short: field(&fields, "cutshort ").parse().expect("cutshort"),
            ticks: field(&fields, "ticks ").parse().expect("ticks"),
            max_heartbeat_ticks: field(&fields, "max_heartbeat_ticks ")
                .parse()
                .expect("max_heartbeat_ticks"),
            script: budget_counter(&fields, "script "),
            simulator: budget_counter(&fields, "simulator "),
            ms_total_bits: u64::from_str_radix(field(&fields, "ms_total "), 16).expect("bits"),
            max_ms_bits: u64::from_str_radix(field(&fields, "max_ms "), 16).expect("bits"),
        }
    }

    /// The recording, parsed: its header and its runs, each with its shapes, its
    /// casts and the counters after its last one.
    fn recording() -> (Header, Vec<Run>) {
        let mut header = Header {
            scenario: String::new(),
            baseline: String::new(),
            step: -1,
            frequency: -1,
            clip_margin: 0.0,
            clip_min_z: 0.0,
            clip_max_z: 0.0,
            terrain: 0.0,
        };
        let mut runs: Vec<Run> = Vec::new();
        for line in RECORDING.lines() {
            if line.is_empty() {
                continue;
            }
            let fields = words(line);
            match fields[0] {
                "format" => assert_eq!(fields[1], "1", "format"),
                "scenario" => header.scenario = fields[1].to_owned(),
                "baseline" => header.baseline = fields[1].to_owned(),
                "clock" => {
                    header.step = field(&fields, "step ").parse().expect("step");
                    header.frequency = field(&fields, "frequency ").parse().expect("frequency");
                }
                "clip" => {
                    header.clip_margin = field(&fields, "margin ").parse().expect("margin");
                    header.clip_min_z = field(&fields, "min_z ").parse().expect("min_z");
                    header.clip_max_z = field(&fields, "max_z ").parse().expect("max_z");
                }
                "terrain" => header.terrain = hex(fields[1]),
                // The C# the recording ran; the structure test pins what it names.
                "source" => {}
                "run" => runs.push(Run {
                    name: fields[1].to_owned(),
                    script_ms: hex(field(&fields, "script_ms ")),
                    simulator_ms: hex(field(&fields, "simulator_ms ")),
                    shapes: Vec::new(),
                    casts: Vec::new(),
                    end: None,
                }),
                "shape" => {
                    let run = runs.last_mut().expect("a run");
                    run.shapes.push(Shape {
                        local: fields[1].parse().expect("local"),
                        size: triple(&fields, "size "),
                        position: triple(&fields, "pos "),
                        physical: field(&fields, "physical ") == "1",
                    });
                }
                "cast" => {
                    let entry = match field(&fields, "entry ") {
                        "script" => Entry::Script,
                        "filtered" => Entry::Filtered,
                        "actor" => Entry::Actor,
                        other => panic!("entry {other}"),
                    };
                    let message = fields
                        .iter()
                        .position(|word| *word == key("message "))
                        .map(|at| fields[at + 1..].join(" ").trim_matches('"').to_owned());
                    runs.last_mut().expect("a run").casts.push(Cast {
                        name: fields[1].to_owned(),
                        entry,
                        local: if entry == Entry::Actor {
                            field(&fields, "local ").parse().expect("local")
                        } else {
                            0
                        },
                        origin: triple(&fields, "origin "),
                        direction: triple(&fields, "dir "),
                        length: hex(field(&fields, "len ")),
                        count: field(&fields, "count ").parse().expect("count"),
                        flags: u32::from_str_radix(field(&fields, "flags "), 16).expect("flags"),
                        status: field(&fields, "status ").to_owned(),
                        message,
                        hits: Vec::new(),
                        charged: field(&fields, "charged ").parse().expect("charged"),
                        moved: field(&fields, "moved ").parse().expect("moved"),
                        counters: Counters {
                            raycasts: 0,
                            refused: 0,
                            cut_short: 0,
                            ticks: 0,
                            max_heartbeat_ticks: 0,
                            script: [0; 4],
                            simulator: [0; 4],
                            ms_total_bits: 0,
                            max_ms_bits: 0,
                        },
                    });
                }
                "hit" => {
                    let run = runs.last_mut().expect("a run");
                    let stored = run.casts.last_mut().expect("a hit names its cast");
                    assert_eq!(stored.name, fields[1], "the hit names its cast");
                    stored.hits.push(Hit {
                        id: field(&fields, "id ").parse().expect("id"),
                        position: triple(&fields, "pos "),
                        normal: triple(&fields, "normal "),
                        depth: hex(field(&fields, "depth ")),
                    });
                }
                "counters" => {
                    let parsed = counters(line);
                    let run = runs.last_mut().expect("a run");
                    if fields[2] == "end" {
                        run.end = Some(parsed);
                    } else {
                        run.casts.last_mut().expect("a cast").counters = parsed;
                    }
                }
                other => panic!("unparsed line {other}"),
            }
        }
        assert!(runs.len() >= 3, "the recording's runs");
        (header, runs)
    }

    fn run<'a>(runs: &'a [Run], name: &str) -> &'a Run {
        runs.iter()
            .find(|run| run.name == name)
            .unwrap_or_else(|| panic!("the {name} run"))
    }

    fn cast<'a>(runs: &'a [Run], name: &str, which: &str) -> &'a Cast {
        run(runs, name)
            .casts
            .iter()
            .find(|cast| cast.name == which)
            .unwrap_or_else(|| panic!("the {which} cast"))
    }

    /// The cast before `which` in the same run: the counters a cast that reaches
    /// no budget leaves are the ones the cast before it left. A run whose first
    /// cast is `which` has no such cast, and the panic names the one asked for.
    fn before<'a>(runs: &'a [Run], which: &str) -> &'a Cast {
        runs.iter()
            .find_map(|run| {
                let at = run.casts.iter().position(|cast| cast.name == which)?;
                Some(&run.casts[at.checked_sub(1)?])
            })
            .unwrap_or_else(|| panic!("a cast before {which}"))
    }

    fn ids(cast: &Cast) -> Vec<u32> {
        cast.hits.iter().map(|hit| hit.id).collect()
    }

    fn status_name(status: RayCastStatus) -> &'static str {
        match status {
            RayCastStatus::Ok => "ok",
            RayCastStatus::Refused => "refused",
            RayCastStatus::CutShort => "cutshort",
        }
    }

    /// The run's scene: the recording's terrain and shapes, the two budgets it
    /// names, and the clock it names, with one heartbeat before the casts as the
    /// harness runs one step before its heartbeat-1 input (`BeginRayCastBudget` is
    /// the first thing `Simulate` does, `JoltScene.cs` 2794).
    /// The clock comes back with the scene: the replay compares what a cast
    /// charged against the port's own reading of it, and how far the clock moved
    /// against the recording's `moved`, so neither half of the arithmetic is
    /// checked against the recording alone.
    fn scene(header: &Header, run: &Run) -> (crate::Physics, Arc<StepClock>) {
        let config = ferroan_config::Config::parse(&format!(
            "[Startup]\nphysics = Jolt\n[Jolt]\nRayCastBudgetMs = {:.9}\nRayCastSimulatorBudgetMs = {:.9}\n",
            run.script_ms, run.simulator_ms
        ))
        .expect("config");
        let clock = Arc::new(StepClock::new(header.step));
        let physics =
            crate::Physics::start_with_clock(&config, 1.0 / 11.0, clock.clone()).expect("thread");
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![header.terrain; cells])
            .expect("terrain");
        // Placed the way the frame places a restored part, through the sync the
        // production path uses: `RaycastActor` casts at a part, so the part has to
        // be in the scene's part table and not only in its body table. Every part
        // the recording rez's is static, because a physical one would move between
        // the step and the casts and the replay steps once.
        let mut placed = Vec::new();
        for shape in &run.shapes {
            assert!(!shape.physical, "{} is a dynamic part", shape.local);
            placed.push(crate::ScenePrim {
                local: shape.local,
                shape: crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [
                        shape.size[0] * 0.5,
                        shape.size[1] * 0.5,
                        shape.size[2] * 0.5,
                    ],
                }),
                position: shape.position,
                rotation: [0.0, 0.0, 0.0, 1.0],
                sensor: false,
                phantom: false,
                physical: false,
                convex: false,
                shape_none: false,
                dynamics: None,
                link_root: shape.local,
                friction: 18.0,
                restitution: 0.5,
            });
        }
        if !placed.is_empty() {
            physics.sync_scene_prims(Vec::new(), placed).expect("prims");
        }
        physics.heartbeat(1.0 / 11.0).expect("first heartbeat");
        (physics, clock)
    }

    fn cast_one(
        physics: &crate::Physics,
        cast: &Cast,
    ) -> (RayCastStatus, Vec<Hit>, i64, Option<String>) {
        let shaped = |hits: &[crate::ray_casts::WorldHit]| {
            hits.iter()
                .map(|hit| Hit {
                    id: hit.id,
                    position: hit.position,
                    normal: hit.normal,
                    depth: hit.depth,
                })
                .collect()
        };
        match cast.entry {
            Entry::Script => {
                let answer = physics
                    .raycast_world_script(cast.origin, cast.direction, cast.length, cast.count)
                    .expect("answered on the thread");
                let message = answer
                    .exceeded
                    .as_ref()
                    .map(|exceeded| exceeded.message().to_owned());
                if answer.exceeded.is_some() {
                    assert!(
                        answer.cast.hits.is_empty(),
                        "{}: a thrown cast answers no hits",
                        cast.name
                    );
                }
                (
                    answer.cast.status,
                    shaped(&answer.cast.hits),
                    answer.cast.spent,
                    message,
                )
            }
            Entry::Filtered => {
                let answer = physics
                    .raycast_world_filtered(
                        cast.origin,
                        cast.direction,
                        cast.length,
                        cast.count,
                        cast.flags,
                    )
                    .expect("answered on the thread");
                (answer.status, shaped(&answer.hits), answer.spent, None)
            }
            Entry::Actor => {
                let answer = physics
                    .raycast_actor(
                        cast.local,
                        cast.origin,
                        cast.direction,
                        cast.length,
                        cast.count,
                        cast.flags,
                    )
                    .expect("answered on the thread");
                (answer.status, shaped(&answer.hits), answer.spent, None)
            }
        }
    }

    fn assert_counters(want: &Counters, report: &RayBudgetReport, what: &str) {
        let stats = &report.stats;
        let checks = [
            ("raycasts", want.raycasts, stats.casts),
            ("refused", want.refused, stats.refused),
            ("cutshort", want.cut_short, stats.cut_short),
            ("ticks", want.ticks, stats.ticks_total),
            (
                "max_heartbeat_ticks",
                want.max_heartbeat_ticks,
                stats.ticks_max_heartbeat,
            ),
            ("script casts", want.script[0], stats.script.casts),
            ("script refused", want.script[1], stats.script.refused),
            ("script cutshort", want.script[2], stats.script.cut_short),
            ("script ticks", want.script[3], stats.script.ticks_total),
            ("simulator casts", want.simulator[0], stats.simulator.casts),
            (
                "simulator refused",
                want.simulator[1],
                stats.simulator.refused,
            ),
            (
                "simulator cutshort",
                want.simulator[2],
                stats.simulator.cut_short,
            ),
            (
                "simulator ticks",
                want.simulator[3],
                stats.simulator.ticks_total,
            ),
        ];
        for (name, want_value, got_value) in checks {
            assert_eq!(want_value, got_value, "{what}: {name}");
        }
        assert_eq!(
            want.ms_total_bits,
            report.ms_total_all().to_bits(),
            "{what}: ms_total"
        );
        assert_eq!(
            want.max_ms_bits,
            report.ms_max_heartbeat().to_bits(),
            "{what}: max_ms"
        );
    }

    /// Every cast of every run, through the queue the region uses, against the
    /// recording's own numbers: the status, the hits bit for bit, the ticks the
    /// cast charged, and the whole counter set after it.
    #[test]
    fn the_budgets_admit_refuse_and_charge_exactly_as_the_recording_says() {
        let (header, runs) = recording();
        assert_eq!(header.scenario, "ray-budgets");
        assert_eq!(header.baseline, "det-886e0886-linux-x64");
        // The recording's clock is the one the replay drives, at the step it names.
        assert_eq!(header.frequency, CLOCK_FREQUENCY, "the recording's clock");
        assert!(header.step > 0);
        // The clip the recording's clip cases pin, against the port's constants.
        assert_eq!(
            bits(header.clip_margin),
            bits(crate::camera_ray::RAY_CLIP_MARGIN)
        );
        assert_eq!(
            bits(header.clip_min_z),
            bits(crate::camera_ray::RAY_CLIP_MIN_Z)
        );
        assert_eq!(
            bits(header.clip_max_z),
            bits(crate::camera_ray::RAY_CLIP_MAX_Z)
        );

        for run in &runs {
            let (physics, clock) = scene(&header, run);
            let quiet = Counters {
                raycasts: 0,
                refused: 0,
                cut_short: 0,
                ticks: 0,
                max_heartbeat_ticks: 0,
                script: [0; 4],
                simulator: [0; 4],
                ms_total_bits: 0,
                max_ms_bits: 0,
            };
            assert_counters(
                &quiet,
                &physics.ray_budget_report().expect("report"),
                &format!("{} start", run.name),
            );
            for recorded in &run.casts {
                // How far the clock moved across the cast, measured on the clock
                // the replay drives: every reading the port took, whether or not
                // the charge covers it. The recording's `moved` is the same
                // quantity, so a read outside the charged window — before `start`
                // or after the last one — fails here even though `charged` below
                // still matches.
                let read_before = clock.readings();
                let (status, hits, spent, message) = cast_one(&physics, recorded);
                assert_eq!(
                    clock.readings() - read_before,
                    recorded.moved,
                    "{}: the clock's own movement",
                    recorded.name
                );
                if recorded.status == "nocast" {
                    // The module answered before the backend — a clip that leaves no
                    // part of the ray in the region, a kind the caller did not ask
                    // for — so the port answers Ok having read no clock and charged
                    // nothing, and the counters after it are the ones before it.
                    assert_eq!(spent, 0, "{}: a cast that ran was charged", recorded.name);
                    assert_eq!(RayCastStatus::Ok, status, "{}: status", recorded.name);
                } else {
                    assert_eq!(
                        recorded.status,
                        status_name(status),
                        "{}: status",
                        recorded.name
                    );
                }
                assert_eq!(
                    recorded.message.as_deref(),
                    message.as_deref(),
                    "{}: message",
                    recorded.name
                );
                assert_eq!(
                    recorded.hits.len(),
                    hits.len(),
                    "{}: hit count",
                    recorded.name
                );
                for (want, got) in recorded.hits.iter().zip(&hits) {
                    assert_eq!(want.id, got.id, "{}: consumer id", recorded.name);
                    for axis in 0..3 {
                        assert_eq!(
                            bits(want.position[axis]),
                            bits(got.position[axis]),
                            "{}: pos",
                            recorded.name
                        );
                        assert_eq!(
                            bits(want.normal[axis]),
                            bits(got.normal[axis]),
                            "{}: normal",
                            recorded.name
                        );
                    }
                    assert_eq!(
                        bits(want.depth),
                        bits(got.depth),
                        "{}: depth",
                        recorded.name
                    );
                }
                assert_eq!(recorded.charged, spent, "{}: charged ticks", recorded.name);
                assert_counters(
                    &recorded.counters,
                    &physics.ray_budget_report().expect("report"),
                    &recorded.name,
                );
            }
            let end = run.end.expect("the run's counters");
            assert_counters(
                &end,
                &physics.ray_budget_report().expect("report"),
                &format!("{} end", run.name),
            );
        }
    }

    /// What the recording carries, case by case: the row's eight behaviours, and
    /// the two budgets drawn apart. A cast that answers nothing for the wrong
    /// reason would pass the comparison above, so the cases that must differ do.
    #[test]
    fn the_recording_carries_every_behaviour_the_row_names() {
        let (header, runs) = recording();
        // A hit and a miss, on the script's entry.
        assert_eq!(ids(cast(&runs, "default", "hit")), vec![7601, 7602]);
        assert!(cast(&runs, "default", "miss").hits.is_empty());
        // The same two on the simulator's entry, charged to the other budget.
        assert_eq!(
            ids(cast(&runs, "default", "filtered")),
            vec![7601, 7602],
            "the filtered entry answers the same hits"
        );
        // Start inside: the prim the ray starts in is not hit, and what lies beyond
        // it is, on both entries; the control from outside finds both.
        assert_eq!(
            ids(cast(&runs, "default", "inside-script")),
            vec![7604],
            "a cast that starts inside a prim does not hit it"
        );
        assert_eq!(ids(cast(&runs, "default", "inside-filtered")), vec![7604]);
        assert_eq!(
            ids(cast(&runs, "default", "outside-filtered")),
            vec![7603, 7604],
            "the control from outside hits the prim"
        );
        // The layer mask the five-argument entry builds: land alone reaches the
        // heightfield down the column no box stands in, and flags naming no layer
        // build QueryFilter.None, so the "hit" case's own ray — with its two
        // boxes in the way — answers nothing and casts nothing.
        assert_eq!(
            ids(cast(&runs, "default", "filter-land")),
            vec![0],
            "land alone reaches the terrain"
        );
        let layerless = cast(&runs, "default", "filter-none");
        assert!(layerless.hits.is_empty(), "no layer names nothing");
        assert_eq!(
            layerless.counters,
            before(&runs, "filter-none").counters,
            "no cast ran"
        );
        // The backface flag, on an actor ray: back faces count unless the caller
        // asks to cull them, so a ray that starts inside the part hits the face it
        // leaves by with the flag clear and nothing with it set.
        let backfaces = cast(&runs, "default", "actor-inside-backfaces");
        assert_eq!(ids(backfaces), vec![7601], "the face it leaves by");
        assert!(
            cast(&runs, "default", "actor-inside-cull").hits.is_empty(),
            "culled, the same ray finds nothing"
        );
        assert_eq!(
            ids(cast(&runs, "default", "actor-outside")),
            vec![7601],
            "from outside, the near face"
        );
        // A kind the cast does not ask for answers nothing and casts nothing.
        let kind = cast(&runs, "default", "actor-kind");
        assert!(kind.hits.is_empty());
        assert_eq!(
            kind.counters,
            before(&runs, "actor-kind").counters,
            "no cast ran"
        );
        // Clipping: a box past the region's 256 m edge but inside the 8 m margin is
        // struck, one past the margin is not, and a ray that starts outside the
        // widened box and points away from it is not cast at all.
        assert_eq!(ids(cast(&runs, "default", "clip-in")), vec![7605]);
        assert!(cast(&runs, "default", "clip-out").hits.is_empty());
        let away = cast(&runs, "default", "clip-away");
        assert!(away.hits.is_empty());
        assert_eq!(
            away.counters,
            before(&runs, "clip-away").counters,
            "a clipped-away cast reaches no budget"
        );
        // The same body at the same point collapses to one hit; two bodies at one
        // point answer two, at one point.
        let boxes = cast(&runs, "default", "coincident-boxes");
        assert_eq!(boxes.hits.len(), 2, "two bodies, two hits");
        assert_eq!(boxes.hits[0].position, boxes.hits[1].position);
        assert_eq!(boxes.hits[0].depth, boxes.hits[1].depth);
        assert_ne!(boxes.hits[0].id, boxes.hits[1].id);
        // The same body at the same point, on the ground: a ray straight down
        // through a heightfield vertex answers the one hit ClosestHits keeps, and
        // is charged one reading more per triangle it met than the control at a
        // cell centre, which meets one. Both go down a column no box stands in.
        let vertex = cast(&runs, "default", "coincident-terrain");
        let centre = cast(&runs, "default", "terrain-centre");
        assert_eq!(ids(vertex), vec![0], "the terrain's consumer id is 0");
        assert_eq!(ids(centre), vec![0]);
        assert_eq!(
            centre.charged,
            2 * header.step,
            "the cast's reading and the one hit's"
        );
        assert!(
            vertex.charged > centre.charged,
            "the triangles it collapses each read the clock"
        );

        // An empty script budget: the entry throws, cut short first and then
        // refused, and the simulator's budget still answers in the same heartbeat.
        let script = cast(&runs, "script-spent", "script-first");
        assert_eq!(script.status, "cutshort");
        assert!(script.hits.is_empty());
        assert_eq!(
            script.message.as_deref(),
            Some(
                "ray cast cut short: it ran past the region's ray cast time or the hits one cast may test"
            )
        );
        for name in ["script-second", "script-third"] {
            let refused = cast(&runs, "script-spent", name);
            assert_eq!(refused.status, "refused", "{name}");
            assert_eq!(refused.charged, 0, "{name} is not charged");
            assert_eq!(refused.moved, 0, "{name} does not read the clock");
            assert_eq!(
                refused.message.as_deref(),
                Some("ray cast refused: the region has spent its ray cast time for this frame")
            );
        }
        assert!(
            !cast(&runs, "script-spent", "filtered-first")
                .hits
                .is_empty(),
            "the script's budget spent, the simulator's still hits"
        );
        assert_eq!(cast(&runs, "script-spent", "filtered-second").status, "ok");

        // The mirror: an empty simulator budget answers no hits and no exception.
        let sim_first = cast(&runs, "simulator-spent", "filtered-first");
        assert_eq!(sim_first.status, "cutshort");
        assert!(sim_first.hits.is_empty());
        assert_eq!(sim_first.message, None, "the entry cannot be told");
        assert_eq!(
            cast(&runs, "simulator-spent", "filtered-second").status,
            "refused"
        );
        assert!(
            !cast(&runs, "simulator-spent", "script-first")
                .hits
                .is_empty(),
            "the simulator's budget spent, the script's still hits"
        );
        assert_eq!(cast(&runs, "simulator-spent", "script-second").status, "ok");
    }

    /// A cast that ran was charged the clock time from its first reading to its
    /// last, and the recording's own invariant is that every reading but the last
    /// moved the clock inside it (`RayCastAndPushLimitTests.cs` 510–524). A cast
    /// that did not run, or that was refused, moved it not at all.
    ///
    /// This test keeps the recording self-consistent; the replay keeps the port
    /// honest against it, comparing the recorded `moved` with the clock the replay
    /// drives. Between them a read the charge does not cover cannot pass: the
    /// replay's `charged` would still match, and `moved` would not.
    #[test]
    fn the_recorded_charges_are_the_readings_the_clock_made() {
        let (header, runs) = recording();
        for run in &runs {
            for recorded in &run.casts {
                if recorded.status == "nocast" || recorded.status == "refused" {
                    assert_eq!(recorded.moved, 0, "{}: moved", recorded.name);
                    assert_eq!(recorded.charged, 0, "{}: charged", recorded.name);
                } else {
                    assert_eq!(
                        recorded.charged + header.step,
                        recorded.moved,
                        "{}: the last reading is the charge's own",
                        recorded.name
                    );
                }
            }
        }
    }

    /// `ToQueryFilter` (`JoltScene.cs` 2485–2494) flag by flag, against the
    /// pin's `QueryFilter` values written as literals (`IPhysicsBackend.cs`
    /// 217–229: `Terrain = 1 << 0`, `Static = 1 << 1`, `Dynamic = 1 << 2`,
    /// `Avatar = 1 << 3`, `Sensor = 1 << 4`) and its `RayFilterFlags`
    /// composites (`PhysicsScene.cs` 45–71): the four layer flags each reach one
    /// layer, `LSLPhantom`'s two together reach the sensor layer, and water, the
    /// three collision-control flags and an empty set reach none — so an empty
    /// set is the `QueryFilter.None` `CastAll` answers before the budget
    /// (2421–2422). The literals are not `crate::native`'s copies of the same
    /// five values, which the second half of the test then compares against: a
    /// table whose expectations came from the constants under test could not
    /// fail on a mis-transcribed bit.
    ///
    /// What the recording tells end to end is `nonphysical` (the `filtered` case
    /// strikes the slab and the cube only because the static layer is in the
    /// mask) and `land` (the `filter-land` case reaches the heightfield and
    /// nothing else). The harness has no avatar-layer body and rezzes no phantom
    /// part, so `agent` and the sensor layer are pinned here and not by a hit;
    /// `docs/found/Q157.md` says which is which, and the rows whose callers set
    /// those flags record them.
    #[test]
    fn every_reject_type_flag_reaches_the_layer_the_pin_maps_it_to() {
        use super::{
            FILTER_AGENT, FILTER_ALL, FILTER_ALL_BUT_LAND, FILTER_ALL_PRIMS, FILTER_BACK_FACE_CULL,
            FILTER_CLOSEST_AND_BACK_CULL, FILTER_CLOSEST_HIT, FILTER_CONTACTS_UNIMPORTANT,
            FILTER_LAND, FILTER_LSL_PHANTOM, FILTER_NONPHYSICAL, FILTER_PHANTOM, FILTER_PHYSICAL,
            FILTER_PRIMS_NON_PHANTOM, FILTER_PRIMS_NON_PHANTOM_AGENTS, FILTER_VOLUME_DTC,
            FILTER_WATER, to_query_filter,
        };
        const TERRAIN: u32 = 1;
        const STATIC: u32 = 2;
        const DYNAMIC: u32 = 4;
        const AVATAR: u32 = 8;
        const SENSOR: u32 = 16;
        for (flags, want, name) in [
            (FILTER_WATER, 0u32, "water has no body"),
            (FILTER_LAND, TERRAIN, "land"),
            (FILTER_AGENT, AVATAR, "agent"),
            (FILTER_NONPHYSICAL, STATIC, "nonphysical"),
            (FILTER_PHYSICAL, DYNAMIC, "physical"),
            (FILTER_PHANTOM, SENSOR, "phantom"),
            (FILTER_VOLUME_DTC, SENSOR, "volumedtc"),
            (
                FILTER_CONTACTS_UNIMPORTANT,
                0u32,
                "ContactsUnImportant reaches no layer",
            ),
            (FILTER_BACK_FACE_CULL, 0u32, "BackFaceCull reaches no layer"),
            (FILTER_CLOSEST_HIT, 0u32, "ClosestHit reaches no layer"),
            (0, 0u32, "an empty set builds QueryFilter.None"),
        ] {
            assert_eq!(to_query_filter(flags), want, "{name}");
        }
        // The composites, as the callers name them (`PhysicsScene.cs` 62–71).
        assert_eq!(to_query_filter(FILTER_LSL_PHANTOM), SENSOR, "LSLPhantom");
        assert_eq!(
            to_query_filter(FILTER_PRIMS_NON_PHANTOM),
            STATIC | DYNAMIC,
            "PrimsNonPhantom"
        );
        assert_eq!(
            to_query_filter(FILTER_PRIMS_NON_PHANTOM_AGENTS),
            STATIC | DYNAMIC | AVATAR,
            "PrimsNonPhantomAgents"
        );
        assert_eq!(
            to_query_filter(FILTER_ALL_PRIMS),
            STATIC | DYNAMIC | SENSOR,
            "AllPrims"
        );
        assert_eq!(
            to_query_filter(FILTER_ALL_BUT_LAND),
            AVATAR | STATIC | DYNAMIC | SENSOR,
            "AllButLand"
        );
        assert_eq!(
            to_query_filter(FILTER_CLOSEST_AND_BACK_CULL),
            0u32,
            "ClosestAndBackCull reaches no layer"
        );
        assert_eq!(
            to_query_filter(FILTER_ALL),
            TERRAIN | STATIC | DYNAMIC | AVATAR | SENSOR,
            "All is every flag from water to phantom, and water reaches no layer"
        );
        // The pin's `All` is the value, not the name: `All = 0x3f` at
        // `PhysicsScene.cs` 71, while `AllPrims` (66) and `AllButLand` (67)
        // carry `volumedtc` (54), so the pin's own "All" is no superset of its
        // "AllButLand". `to_query_filter` cannot see the bit either way —
        // `phantom` already opens the sensor layer, and `water` reaches none —
        // so the constant is pinned here as a literal against the pin's, and a
        // "correction" to 0x7f or a drop of `water` to 0x3e is red like a
        // mis-transcribed bit.
        assert_eq!(FILTER_ALL, 0x3f, "RayFilterFlags.All (PhysicsScene.cs 71)");
        // The native filter opens with `crate::native`'s copies of the same five
        // values, so a bit mis-transcribed there — which no recorded case can
        // tell for the three layers the harness holds no body for — fails here.
        assert_eq!(crate::native::QUERY_TERRAIN, TERRAIN, "QueryFilter.Terrain");
        assert_eq!(crate::native::QUERY_STATIC, STATIC, "QueryFilter.Static");
        assert_eq!(crate::native::QUERY_DYNAMIC, DYNAMIC, "QueryFilter.Dynamic");
        assert_eq!(crate::native::QUERY_AVATAR, AVATAR, "QueryFilter.Avatar");
        assert_eq!(crate::native::QUERY_SENSOR, SENSOR, "QueryFilter.Sensor");
        // `Default = Terrain | Static | Dynamic | Avatar` (227), the mask
        // `QueryFilter.Default` casts with and `QUERY_DEFAULT_BITS` copies.
        assert_eq!(
            crate::native::QUERY_DEFAULT_BITS,
            TERRAIN | STATIC | DYNAMIC | AVATAR,
            "QueryFilter.Default"
        );
    }

    /// `RaycastActor`'s kind derivation (`JoltScene.cs` 2303–2307:
    /// `prim.IsPhysical ? physical : nonphysical`, then `Phantom` and
    /// `IsVolumeDtc`) in the direction no recording walks — the part's three
    /// booleans to the `RayFilterFlags` bits — against the pin's literals
    /// (`PhysicsScene.cs` 51–54: `nonphysical = 0x08`, `physical = 0x10`,
    /// `phantom = 0x20`, `volumedtc = 0x40`) written here as literals and not as
    /// the four constants `kind_bits` ORs in. The literals pin the constants'
    /// values too, so one table covers a mis-mapped branch and a
    /// mis-transcribed bit. The test above cannot see this pair: `to_query_filter`
    /// asks `FILTER_LSL_PHANTOM`'s two bits together (158–160), so both reaching
    /// the sensor layer leaves which constant is 0x20 and which 0x40 unpinned
    /// there.
    ///
    /// All eight combinations, because two of the four branches are invisible to
    /// every recording. The only recorded casts that carry a filter are
    /// `ray-budgets`' 27 — `cut-ray`, `landing-ray` and `rez-ray` carry none —
    /// and their six distinct values, `0000`, `0002`, `0008`, `4008`, `4010` and
    /// `401E`, set neither `phantom` nor `volumedtc`; no `shape` line in any
    /// fixture names a volume-detect or sensor field; and the one part recorded
    /// as phantom (`landing-ray.txt` 14, `shape 7312 … physical 1 phantom 1`) is
    /// named nowhere else in that file and its fixture's casts carry no filter, so
    /// nothing compares its kind bits against a flag set. Nor does the one Rust
    /// test that builds a phantom part:
    /// `a_delinked_part_keeps_the_kind_it_was_placed_with` (`native.rs`) casts
    /// under `FILTER_NONPHYSICAL` and `FILTER_PHYSICAL`, neither of the two bits,
    /// so a swap leaves it answering the same. Measured both ways: with this
    /// table absent the crate's whole suite came back green on the swap — 320
    /// passed and 0 failed, as it did unmutated — and with it present the swap
    /// turns this test alone red, 320 passed and 1 failed over two targets with
    /// this the only named failure, and transposing `physical` with
    /// `nonphysical` in the ternary turns it red too. The row whose callers set
    /// those flags records it end to end.
    #[test]
    fn every_part_flag_reaches_the_kind_bit_the_pin_maps_it_to() {
        use super::kind_bits;
        // The pin's four bits and their eight combinations, written as the
        // literals the pin gives them and not as the four constants `kind_bits`
        // ORs in: an expectation taken from the implementation could not fail on
        // a mis-mapped branch.
        let cases: [(bool, bool, bool, u32, &str); 8] = [
            (false, false, false, 0x08, "nonphysical"),
            (true, false, false, 0x10, "physical"),
            (false, true, false, 0x28, "nonphysical, phantom"),
            (true, true, false, 0x30, "physical, phantom"),
            (false, false, true, 0x48, "nonphysical, volumedtc"),
            (true, false, true, 0x50, "physical, volumedtc"),
            (false, true, true, 0x68, "nonphysical, phantom, volumedtc"),
            (true, true, true, 0x70, "physical, phantom, volumedtc"),
        ];
        for (physical, phantom, volume_detect, want, name) in cases {
            assert_eq!(kind_bits(physical, phantom, volume_detect), want, "{name}");
        }
    }
}

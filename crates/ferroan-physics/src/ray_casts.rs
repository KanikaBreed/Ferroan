// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//     (`SupportsRaycastWorldFiltered` and the two entry points 2247–2284,
//      `RaycastActor` 2286–2337, `BudgetFor` 2356–2359, `CastAll` 2415–2452,
//      `ToQueryFilter` 2485–2494)
//   Source/OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs
//     (`RayFilterFlags` 45–72, `ContactResult` 78–86)
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/JoltPhysicsBackend.RayCasts.cs
//     (`RayCastLimited` and `RayCastBody` 222–233)
// KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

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
//! front of the part is passed through, and a part welded into its linkset root's
//! body is hit on its own shape. It is charged to the simulator's budget, and a
//! refused or cut-short cast gives no hits (2286–2292). The welded-child sit ray
//! that uses it is P3.25.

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
/// layer mask the native filter reads. Water has no body; phantom and
/// volume-detect map to the sensor layer.
#[must_use]
pub const fn to_query_filter(flags: u32) -> u32 {
    // The layer mask's bits, as `native.rs`'s `QUERY_*` constants.
    const TERRAIN: u32 = 1;
    const STATIC: u32 = 2;
    const DYNAMIC: u32 = 4;
    const AVATAR: u32 = 8;
    const SENSOR: u32 = 16;
    let mut query = 0u32;
    if flags & FILTER_LAND != 0 {
        query |= TERRAIN;
    }
    if flags & FILTER_NONPHYSICAL != 0 {
        query |= STATIC;
    }
    if flags & FILTER_PHYSICAL != 0 {
        query |= DYNAMIC;
    }
    if flags & FILTER_AGENT != 0 {
        query |= AVATAR;
    }
    if flags & (FILTER_PHANTOM | FILTER_VOLUME_DTC) != 0 {
        query |= SENSOR;
    }
    query
}

/// One part's body and kind, as [`RegionScene::prim_actor`] answers them for
/// [`raycast_actor`].
#[derive(Clone, Copy, Debug)]
pub struct PrimActor {
    /// `prim.PartBody` (`JoltPrim.cs` 177): the native body id, the root's for a
    /// welded child.
    pub body: u32,
    /// The part's kind bits ([`kind_bits`]).
    pub kind: u32,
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
            // 226–232 and 310).
            filter: 0,
            max_tested: limits.max_tested,
            budget,
            only_body: actor.body,
            part_user_data: local,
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

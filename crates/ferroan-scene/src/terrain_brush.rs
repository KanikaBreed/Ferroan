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
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs
//     (StandardTerrainEffects 50-66, client_OnModifyTerrain's point branch
//     1365-1431, its finally 1537-1541, EnforceEstateLimits 1052-1071,
//     LimitChannelChanges 1078-1114 and the empty StoreUndoState 1564-1566)
//   Source/OpenSim.Region.CoreModules/World/Terrain/PaintBrushes/
//     (FlattenSphere.cs, RaiseSphere.cs, LowerSphere.cs, SmoothSphere.cs,
//     NoiseSphere.cs and RevertSphere.cs, each PaintEffect)
//   Source/OpenSim.Region.Framework/Scenes/TerrainUtil.cs
//     (PerlinNoise2D 110-122 and the noise family it sums: InterpolatedNoise,
//     SmoothedNoise1, Noise, Interpolate)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Every file above is byte-identical at Pin9 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// (measured with cmp for this row), which is the pin the closing evidence
// compares against. The flood branch of client_OnModifyTerrain (1433-1534) is
// P5.18l (Q728) and is not ported here.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The viewer's terrain point brush (P5.18k, Q624): the six
//! `StandardTerrainEffects` paint effects, the estate-limit enforcement a
//! non-god brush runs, and the Perlin noise the `Noise` brush sums.
//!
//! The frame's handler (`Scene::apply_modify_terrain`) owns the cooldown, the
//! `_modifyLock` gate and the per-block walk; this module owns what the pin's
//! point branch (1380-1431) computes once the lock is held. Every effect
//! writes through [`write_cell`], which refuses what the pin's channel
//! refuses and otherwise goes through [`Heightmap::assign_cell`], the port of
//! `TerrainData`'s indexer (TerrainData.cs 99-112), so a changed cell taints
//! its 16 m patch exactly where the pin's `m_taints.Set` does, and an
//! unchanged cell — the `distancefactor > 0` refusals, the masked-out cells,
//! the `newz <= 0` clamps — writes nothing and taints nothing.

use crate::height::Heightmap;

/// The pin's `(int)(value + 0.5)` on a float `value`: the sum runs in double
/// (the unsuffixed `0.5` is a double literal), and the cast saturates at both
/// ends of the int range and answers 0 for a NaN — docs/found/Q570.md
/// measures that rule on the pinned runtime, and Rust's `as i32` answers it.
fn half_up(value: f32) -> i32 {
    (f64::from(value) + 0.5) as i32
}

/// `StandardTerrainEffects` (TerrainModule.cs 55-63), the brush byte a
/// viewer's `ModifyBlock.Action` carries. The pin's dictionaries hold these
/// six; any other byte is the unknown action whose debug line (1428-1431)
/// the frame logs.
pub mod effects {
    /// `Flatten`: toward `ModifyBlock.Height`, `FlattenSphere.cs`.
    pub const FLATTEN: u8 = 0;
    /// `Raise`: up by `ModifyBlock.Seconds` as strength, `RaiseSphere.cs`.
    pub const RAISE: u8 = 1;
    /// `Lower`: down, clamped at 0, `LowerSphere.cs`.
    pub const LOWER: u8 = 2;
    /// `Smooth`: toward the local average, `SmoothSphere.cs`.
    pub const SMOOTH: u8 = 3;
    /// `Noise`: Perlin noise added inside the sphere, `NoiseSphere.cs`.
    pub const NOISE: u8 = 4;
    /// `Revert`: toward the baked map, `RevertSphere.cs`.
    pub const REVERT: u8 = 5;
}

/// One `ModifyBlock`'s worth of brush input, as
/// `client_OnModifyTerrain` receives it (TerrainModule.cs 1365): the packet's
/// `ModifyBlock` fields and the `ParcelData` block's four corners. `height`
/// is the pin's `rz` (the flatten target), `strength` the pin's `seconds` —
/// the viewer's brush strength rides the `Seconds` field — and the point's
/// corners are `west`/`north` and `south`/`east`; the point branch tests
/// `north == south && east == west` before any of this runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushInput {
    pub action: u8,
    pub height: f32,
    pub strength: f32,
    pub brush_size: f32,
    pub north: f32,
    pub west: f32,
    pub south: f32,
    pub east: f32,
}

/// What the point branch computed, for the frame's log and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrushOutcome {
    /// A known action: the pin reached the mask walk (1382-1427). An unknown
    /// action logs its debug line and changes nothing (1428-1431); a walk with
    /// no admitted cell paints nothing and runs no estate limit (the pin's
    /// `if (allowed)`, 1416).
    pub known_action: bool,
    /// At least one cell answered `CanTerraformLand`, so the pin painted and
    /// enforced (1416-1426).
    pub painted: bool,
}

/// The world one brush reads and writes. `may_terraform` is the pin's
/// `m_scene.Permissions.CanTerraformLand(user, new Vector3(x, y, -1))`
/// (PermissionsModule.cs 2029-2072, ported at
/// [`crate::parcels::edit::can_terraform_land`]), asked per cell; `baked` is
/// the pin's `m_baked`, the estate-limit baseline and the `Revert` brush's
/// revert map; the two limits are `(float)RegionSettings.TerrainLowerLimit`
/// and `(float)RegionSettings.TerrainRaiseLimit` (TerrainModule.cs 1081-1082).
pub struct BrushWorld<'a> {
    pub map: &'a mut Heightmap,
    pub baked: &'a Heightmap,
    pub may_terraform: &'a dyn Fn(i32, i32) -> bool,
    /// `bool god = m_scene.Permissions.IsGod(user)` (TerrainModule.cs 1378),
    /// the flag `if (!god) EnforceEstateLimits(...)` (1424-1425) reads — and
    /// **not** the administrator rule the admission fold takes. The facade
    /// answers true when `OnIsAdministrator` has no handler
    /// (Scene.Permissions.cs 883-895), which is a region with no
    /// `DefaultPermissionsModule` (`PermissionsModule.cs` 150-151 returns
    /// before 257 subscribes it), and the loaded module's handler answers
    /// `m_bypassPermissionsValue` under the bypass key (640-643, whose
    /// initializer is true at 82), so both configurations are god for a
    /// stranger and the estate clamp never runs for them.
    pub god: bool,
    pub raise_limit: f32,
    pub lower_limit: f32,
}

/// `client_OnModifyTerrain`'s point branch (TerrainModule.cs 1380-1431) for
/// one block, with the lock and the cooldown already taken by the caller.
///
/// The caller has established `north == south && east == west`; a packet that
/// is not a point belongs to the flood branch (1433-1534), which is Q728.
pub fn point_brush(input: &BrushInput, world: &mut BrushWorld<'_>) -> BrushOutcome {
    let effect = match input.action {
        effects::FLATTEN => Effect::Flatten,
        effects::RAISE => Effect::Raise,
        effects::LOWER => Effect::Lower,
        effects::SMOOTH => Effect::Smooth,
        effects::NOISE => Effect::Noise,
        effects::REVERT => Effect::Revert,
        _ => {
            // `m_log.LogDebug("Unknown terrain brush type " + action)`
            // (1430). The frame logs the line; nothing here changes.
            return BrushOutcome {
                known_action: false,
                painted: false,
            };
        }
    };

    // The bounds (1388-1401): each corner is the float corner minus or plus
    // the brush size — float arithmetic, both operands float — then `+ 0.5`
    // in double, C#'s unsuffixed `0.5` being a double literal that widens
    // the float sum before it. The `(int)` cast that follows saturates at
    // both ends of the int range and answers 0 for a NaN
    // (docs/found/Q570.md, measured on the pinned runtime), the rule Rust's
    // `as i32` already answers. The X pair reads `west`, the Y pair reads
    // `north` — the pin's own fields, equal to the south/east pair for a
    // point but read as written.
    let width = world.map.width();
    let height = world.map.height();
    let mut start_x = half_up(input.west - input.brush_size);
    if start_x < 0 {
        start_x = 0;
    }
    let mut end_x = half_up(input.west + input.brush_size);
    if end_x >= width {
        end_x = width - 1;
    }
    let mut start_y = half_up(input.north - input.brush_size);
    if start_y < 0 {
        start_y = 0;
    }
    let mut end_y = half_up(input.north + input.brush_size);
    if end_y >= height {
        end_y = height - 1;
    }

    // The allow mask (1384-1415): the pin allocates a full-map `bool[,]` and
    // marks each admitted cell of the bound box; the box-local vector is the
    // same mask, and the `allowed` flag is its any-bit. A NaN bound
    // (`start_x`/`end_x` from a NaN corner) casts to 0 and the clamps still
    // hold, as the pin's casts and clamps do.
    let mut mask = Vec::new();
    let mut allowed = false;
    if start_x <= end_x && start_y <= end_y {
        let box_w = (end_x - start_x + 1) as usize;
        let box_h = (end_y - start_y + 1) as usize;
        mask = vec![false; box_w * box_h];
        for x in start_x..=end_x {
            for y in start_y..=end_y {
                if (world.may_terraform)(x, y) {
                    mask[(y - start_y) as usize * box_w + (x - start_x) as usize] = true;
                    allowed = true;
                }
            }
        }
    }
    if !allowed {
        return BrushOutcome {
            known_action: true,
            painted: false,
        };
    }

    // `StoreUndoState()` (1418) is empty at the pin (1564-1566): the `Revert`
    // effect blends toward `m_baked`, which `RevertSphere` took at
    // construction (714), not toward an undo snapshot. There is nothing to
    // store, so the port stores nothing either.

    let ctx = PaintCtx {
        west: input.west,
        south: input.south,
        height: input.height,
        size: input.brush_size,
        strength: input.strength,
        start_x,
        end_x,
        start_y,
        end_y,
    };
    match effect {
        Effect::Flatten => flatten(&ctx, world.map, &mask),
        Effect::Raise => raise(&ctx, world.map, &mask),
        Effect::Lower => lower(&ctx, world.map, &mask),
        Effect::Smooth => smooth(&ctx, world.map, &mask),
        Effect::Noise => noise(&ctx, world.map, &mask),
        Effect::Revert => revert(&ctx, world, &mask),
    }

    // `if (!god) EnforceEstateLimits(startX, endX, startY, endY)` (1424-1425).
    if !world.god {
        enforce_estate_limits(world, start_x, end_x, start_y, end_y);
    }

    BrushOutcome {
        known_action: true,
        painted: true,
    }
}

/// The `PaintEffect` argument bundle: `rx`, `ry`, `rz`, `size` and `strength`
/// as the point branch passes them (1419-1421) — `west`, `south`, `height`,
/// `brushSize`, `seconds` — beside the bound box and the mask.
struct PaintCtx {
    west: f32,
    south: f32,
    height: f32,
    size: f32,
    strength: f32,
    start_x: i32,
    end_x: i32,
    start_y: i32,
    end_y: i32,
}

impl PaintCtx {
    /// `dx2 = (x - rx) * (x - rx)` (1404 and each effect): the int column
    /// minus the float centre, in float, squared in float.
    fn dx2(&self, x: i32) -> f32 {
        let d = x as f32 - self.west;
        d * d
    }

    /// `(dx2 + (y - ry) * (y - ry))`, the float sum the effects square-root
    /// (RaiseSphere 52, LowerSphere 51) or divide by the brush size
    /// (FlattenSphere 54, NoiseSphere 55, RevertSphere 65, SmoothSphere 61).
    fn d2(&self, dx2: f32, y: i32) -> f32 {
        let d = y as f32 - self.south;
        dx2 + d * d
    }

    fn masked(&self, mask: &[bool], x: i32, y: i32) -> bool {
        let box_w = (self.end_x - self.start_x + 1) as usize;
        mask[(y - self.start_y) as usize * box_w + (x - self.start_x) as usize]
    }
}

enum Effect {
    Flatten,
    Raise,
    Lower,
    Smooth,
    Noise,
    Revert,
}

/// `RaiseSphere.PaintEffect`: `size = 0.5f * (float)Math.PI / size`, then a
/// cos-sphere added where the factor is positive. The radius is a double
/// square root of the float sum, the cosine a double, and both narrow to
/// float before the compare and the add (RaiseSphere.cs 37-58).
/// One cell write, behind the pin's channel guard: `TerrainChannel`'s
/// indexer refuses NaN and the infinities before they reach the heightmap
/// (`TerrainChannel.cs` 150-155), so a value that is not finite changes
/// nothing and taints nothing. [`Heightmap::assign_cell`] is the
/// `TerrainData` indexer itself, which taints only on a change
/// (TerrainData.cs 99-112).
fn write_cell(map: &mut Heightmap, x: i32, y: i32, value: f32) {
    if value.is_finite() {
        map.assign_cell(x, y, value);
    }
}

fn raise(ctx: &PaintCtx, map: &mut Heightmap, mask: &[bool]) {
    let size = 0.5_f32 * std::f32::consts::PI / ctx.size;
    for x in ctx.start_x..=ctx.end_x {
        let dx2 = ctx.dx2(x);
        for y in ctx.start_y..=ctx.end_y {
            if !ctx.masked(mask, x, y) {
                continue;
            }
            let r = f64::from(ctx.d2(dx2, y)).sqrt();
            let distancefactor = (r * f64::from(size)).cos() as f32;
            if distancefactor > 0.0 {
                let current = map.cell_height(x, y);
                write_cell(map, x, y, current + distancefactor * ctx.strength);
            }
        }
    }
}

/// `LowerSphere.PaintEffect`: the same cos-sphere subtracted, and a result at
/// or below 0 clamps to exactly 0 (LowerSphere.cs 36-63).
fn lower(ctx: &PaintCtx, map: &mut Heightmap, mask: &[bool]) {
    let size = 0.5_f32 * std::f32::consts::PI / ctx.size;
    for x in ctx.start_x..=ctx.end_x {
        let dx2 = ctx.dx2(x);
        for y in ctx.start_y..=ctx.end_y {
            if !ctx.masked(mask, x, y) {
                continue;
            }
            let r = f64::from(ctx.d2(dx2, y)).sqrt();
            let distancefactor = (r * f64::from(size)).cos() as f32;
            if distancefactor > 0.0 {
                let current = map.cell_height(x, y);
                let newz = current - distancefactor * ctx.strength;
                if newz <= 0.0 {
                    write_cell(map, x, y, 0.0);
                } else {
                    write_cell(map, x, y, newz);
                }
            }
        }
    }
}

/// `FlattenSphere.PaintEffect`: `size *= 2 * size` first (FlattenSphere.cs
/// 43) — written as the same association in one assignment, the pin's two-step
/// float product `size = size * (2 * size)` — then a linear falloff to the
/// target height, the target assigned outright once the factor reaches 1
/// (FlattenSphere.cs 36-65).
fn flatten(ctx: &PaintCtx, map: &mut Heightmap, mask: &[bool]) {
    let mut size = ctx.size;
    size = size * (2.0 * size);
    for x in ctx.start_x..=ctx.end_x {
        let dx2 = ctx.dx2(x);
        for y in ctx.start_y..=ctx.end_y {
            if !ctx.masked(mask, x, y) {
                continue;
            }
            let mut distancefactor = ctx.d2(dx2, y) / size;
            if distancefactor > 1.0 {
                continue;
            }
            distancefactor = ctx.strength * (1.0 - distancefactor);
            let current = map.cell_height(x, y);
            if distancefactor >= 1.0 {
                write_cell(map, x, y, ctx.height);
            } else {
                write_cell(map, x, y, current + (ctx.height - current) * distancefactor);
            }
        }
    }
}

/// `SmoothSphere.PaintEffect`: a delta map over the admitted cells — each
/// inside the squared-size sphere toward the local average of the
/// `ssize`-box — blended in a second mask-free pass that only writes a
/// positive result (SmoothSphere.cs 36-102). `ssize` is the pin's
/// `(int)(size + 0.5)` of the unsquared size, capped at 4; a negative size
/// leaves it negative, the average loops run empty, `avgsteps` stays 0 and
/// the tweak goes NaN, which the blend's `tz != 0.0` admits but its
/// `newz > 0.0` refuses — the same nothing the pin paints.
fn smooth(ctx: &PaintCtx, map: &mut Heightmap, mask: &[bool]) {
    let mut ssize = half_up(ctx.size);
    if ssize > 4 {
        ssize = 4;
    }
    let mut size = ctx.size;
    size *= size;
    let mut strength = ctx.strength;
    if strength > 1.0 {
        strength = 1.0;
    }

    let box_w = (ctx.end_x - ctx.start_x + 1) as usize;
    let box_h = (ctx.end_y - ctx.start_y + 1) as usize;
    // `float[,] tweak = new float[endX - startX + 1, endY - startY + 1]`
    // (42): zeros where the mask refused or the sphere passed.
    let mut tweak = vec![0.0_f32; box_w * box_h];

    // The delta map (52-87).
    for (i, x) in (ctx.start_x..=ctx.end_x).enumerate() {
        let dx2 = ctx.dx2(x);
        for (j, y) in (ctx.start_y..=ctx.end_y).enumerate() {
            if !ctx.masked(mask, x, y) {
                continue;
            }
            let mut distancefactor = ctx.d2(dx2, y) / size;
            if distancefactor <= 1.0 {
                distancefactor = strength * (1.0 - distancefactor);
                let mut average = 0.0_f32;
                let mut avgsteps = 0_i32;
                let mut n = x - ssize;
                while n <= x + ssize {
                    if n >= 0 && n < map.width() {
                        let mut l = y - ssize;
                        while l <= y + ssize {
                            if l >= 0 && l < map.height() {
                                avgsteps += 1;
                                average += map.cell_height(n, l);
                            }
                            l += 1;
                        }
                    }
                    n += 1;
                }
                average /= avgsteps as f32;
                let current = map.cell_height(x, y);
                tweak[j * box_w + i] = distancefactor * (current - average);
            }
        }
    }

    // The blend (88-101): no mask check — a refused cell's tweak stays 0 and
    // the `tz != 0.0` refuses it.
    for (i, x) in (ctx.start_x..=ctx.end_x).enumerate() {
        for (j, y) in (ctx.start_y..=ctx.end_y).enumerate() {
            let tz = tweak[j * box_w + i];
            if tz != 0.0 {
                let current = map.cell_height(x, y);
                let newz = current - tz;
                if newz > 0.0 {
                    write_cell(map, x, y, newz);
                }
            }
        }
    }
}

/// `NoiseSphere.PaintEffect`: the squared size, the linear falloff, and the
/// pin's Perlin noise at the cell's normalized position —
/// `PerlinNoise2D(x / (double)Width, y / (double)Height, 8, 1.0)` — added
/// through a float cast (NoiseSphere.cs 37-64).
fn noise(ctx: &PaintCtx, map: &mut Heightmap, mask: &[bool]) {
    let mut size = ctx.size;
    size *= size;
    let width = f64::from(map.width());
    let height = f64::from(map.height());
    for x in ctx.start_x..=ctx.end_x {
        let dx2 = ctx.dx2(x);
        for y in ctx.start_y..=ctx.end_y {
            if !ctx.masked(mask, x, y) {
                continue;
            }
            let mut distancefactor = ctx.d2(dx2, y) / size;
            if distancefactor > 1.0 {
                continue;
            }
            distancefactor = ctx.strength * (1.0 - distancefactor);
            let n = perlin_noise_2d(f64::from(x) / width, f64::from(y) / height, 8, 1.0);
            let noise_value = n as f32;
            let current = map.cell_height(x, y);
            write_cell(map, x, y, current + noise_value * distancefactor);
        }
    }
}

/// `RevertSphere.PaintEffect`: the unsquared size in the falloff, the
/// strength refusals up front, and the blend toward the revert map — the
/// baked map `RevertSphere` took at construction (TerrainModule.cs 714,
/// RevertSphere.cs 43-73). A negative strength returns before any cell;
/// above 1 it clamps to 1.
fn revert(ctx: &PaintCtx, world: &mut BrushWorld<'_>, mask: &[bool]) {
    let mut strength = ctx.strength;
    if strength < 0.0 {
        return;
    }
    if strength > 1.0 {
        strength = 1.0;
    }
    let size = ctx.size;
    for x in ctx.start_x..=ctx.end_x {
        let dx2 = ctx.dx2(x);
        for y in ctx.start_y..=ctx.end_y {
            if !ctx.masked(mask, x, y) {
                continue;
            }
            let mut distancefactor = ctx.d2(dx2, y) / size;
            if distancefactor > 1.0 {
                continue;
            }
            distancefactor = strength * (1.0 - distancefactor);
            let current = world.map.cell_height(x, y);
            let reverted = world.baked.cell_height(x, y);
            let next = current * (1.0 - distancefactor) + reverted * distancefactor;
            write_cell(world.map, x, y, next);
        }
    }
}

/// `EnforceEstateLimits(startX, endX, startY, endY)` (TerrainModule.cs
/// 1052-1071): every 16th cell of the bound box — the pin steps by
/// `Constants.TerrainPatchSize` from `startX`, so the walk is not patch
/// aligned and folds several steps onto one patch — whose patch is tainted
/// gets its block clamped.
fn enforce_estate_limits(
    world: &mut BrushWorld<'_>,
    start_x: i32,
    end_x: i32,
    start_y: i32,
    end_y: i32,
) {
    let mut x = start_x;
    while x <= end_x {
        let mut y = start_y;
        while y <= end_y {
            if world.map.is_tainted_at(x, y) {
                limit_channel_changes(world, x, y);
            }
            y += crate::height::PATCH_SIZE;
        }
        x += crate::height::PATCH_SIZE;
    }
}

/// `LimitChannelChanges(terrData, xStart, yStart)` (TerrainModule.cs
/// 1078-1114): each cell of the 16 m block starting at `(xStart, yStart)`,
/// cut at the map's edge, whose delta from the baked map leaves
/// `[TerrainLowerLimit, TerrainRaiseLimit]` is rewritten to the limit —
/// through the indexer, so a clamp re-taints the patch like any write.
fn limit_channel_changes(world: &mut BrushWorld<'_>, x_start: i32, y_start: i32) {
    let BrushWorld {
        map,
        baked,
        raise_limit: max_delta,
        lower_limit: min_delta,
        ..
    } = world;
    let max_delta = *max_delta;
    let min_delta = *min_delta;
    // The pin declares `endx`/`endy` floats and compares `x < endx`; both
    // sides are small exact integers, so the int comparison answers the same.
    let end_x = (x_start + crate::height::PATCH_SIZE).min(map.width());
    let end_y = (y_start + crate::height::PATCH_SIZE).min(map.height());
    let mut x = x_start;
    while x < end_x {
        let mut y = y_start;
        while y < end_y {
            let requested = map.cell_height(x, y);
            let baked_height = baked.cell_height(x, y);
            let requested_delta = requested - baked_height;
            if requested_delta > max_delta {
                write_cell(map, x, y, baked_height + max_delta);
            } else if requested_delta < min_delta {
                write_cell(map, x, y, baked_height + min_delta);
            }
            y += 1;
        }
        x += 1;
    }
}

/// `TerrainUtil.PerlinNoise2D` (TerrainUtil.cs 110-122): the octaves summed,
/// each `InterpolatedNoise(x * 2^i, y * 2^i) * persistence^i`. The pin's
/// `Math.Pow(2, i)` and `Math.Pow(persistence, i)` are exact at these
/// exponents, so `powi` answers the same doubles.
fn perlin_noise_2d(x: f64, y: f64, octaves: i32, persistence: f64) -> f64 {
    let mut total = 0.0;
    for i in 0..octaves {
        let frequency = 2.0_f64.powi(i);
        let amplitude = persistence.powi(i);
        total += interpolated_noise(x * frequency, y * frequency) * amplitude;
    }
    total
}

/// `TerrainUtil.InterpolatedNoise` (91-108): the four smoothed corners at the
/// integer cell, bilinearly interpolated by the fractional offsets. The
/// `(int)` casts truncate toward zero and saturate, as the pin's do
/// (docs/found/Q570.md); the noise arguments stay small — a normalized cell
/// over 128 octaves — so no cast leaves the range here.
fn interpolated_noise(x: f64, y: f64) -> f64 {
    let integer_x = x as i32;
    let fractional_x = x - f64::from(integer_x);
    let integer_y = y as i32;
    let fractional_y = y - f64::from(integer_y);

    let v1 = smoothed_noise_1(integer_x, integer_y);
    let v2 = smoothed_noise_1(integer_x + 1, integer_y);
    let v3 = smoothed_noise_1(integer_x, integer_y + 1);
    let v4 = smoothed_noise_1(integer_x + 1, integer_y + 1);

    let i1 = interpolate(v1, v2, fractional_x);
    let i2 = interpolate(v3, v4, fractional_x);
    interpolate(i1, i2, fractional_y)
}

/// `TerrainUtil.SmoothedNoise1` (78-84): the four corners over 16, the four
/// sides over 8, the centre over 4.
fn smoothed_noise_1(x: i32, y: i32) -> f64 {
    let corners = (noise_at(x - 1, y - 1)
        + noise_at(x + 1, y - 1)
        + noise_at(x - 1, y + 1)
        + noise_at(x + 1, y + 1))
        / 16.0;
    let sides =
        (noise_at(x - 1, y) + noise_at(x + 1, y) + noise_at(x, y - 1) + noise_at(x, y + 1)) / 8.0;
    let center = noise_at(x, y) / 4.0;
    corners + sides + center
}

/// `TerrainUtil.Noise` (71-76): the integer hash, in the pin's unchecked
/// arithmetic — every product and sum wraps, the shift drops its high bits,
/// and `& 0x7fffffff` clears the sign before the divide. Rust's wrapping
/// operations are the C# `unchecked` block.
fn noise_at(x: i32, y: i32) -> f64 {
    let mut n = x.wrapping_add((f64::from(y) * 749.0) as i32);
    n = n.wrapping_shl(13) ^ n;
    // `n * (n * n * 15731 + 789221) + 1376312589`: the final add sits outside
    // the product, exactly where the C# writes it.
    let hashed = n
        .wrapping_mul(n.wrapping_mul(n).wrapping_mul(15731).wrapping_add(789221))
        .wrapping_add(1376312589)
        & 0x7fff_ffff;
    1.0 - (hashed as f64) / 1073741824.0
}

/// `TerrainUtil.Interpolate` (86-89): `x * (1 - z) + y * z`.
fn interpolate(x: f64, y: f64, z: f64) -> f64 {
    x * (1.0 - z) + y * z
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_flags::PermissionMode;
    use crate::parcels::Parcel;
    use serde::Deserialize;
    use uuid::Uuid;

    /// A flat 32x32 map at 20, the test maps' base.
    fn flat() -> Heightmap {
        Heightmap::from_cells(32, 32, vec![20.0; 32 * 32])
    }

    fn allow_all(_x: i32, _y: i32) -> bool {
        true
    }

    fn raise_input() -> BrushInput {
        BrushInput {
            action: effects::RAISE,
            height: 20.0,
            strength: 2.0,
            brush_size: 3.0,
            north: 16.0,
            west: 16.0,
            south: 16.0,
            east: 16.0,
        }
    }

    #[test]
    fn an_unknown_action_changes_nothing_and_reports_itself_unknown() {
        let mut map = flat();
        let baked = flat();
        let mut world = BrushWorld {
            map: &mut map,
            baked: &baked,
            may_terraform: &allow_all,
            god: false,
            raise_limit: 100.0,
            lower_limit: -100.0,
        };
        let mut input = raise_input();
        input.action = 6;
        let outcome = point_brush(&input, &mut world);
        assert!(!outcome.known_action && !outcome.painted);
        assert!(map.cells().iter().all(|cell| *cell == 20.0));
        assert!(!map.any_patch_tainted());
    }

    #[test]
    fn a_raise_brush_adds_the_cos_sphere_and_taints_only_changed_cells() {
        let mut map = flat();
        let baked = flat();
        let mut world = BrushWorld {
            map: &mut map,
            baked: &baked,
            may_terraform: &allow_all,
            god: false,
            raise_limit: 100.0,
            lower_limit: -100.0,
        };
        let outcome = point_brush(&raise_input(), &mut world);
        assert!(outcome.known_action && outcome.painted);
        let centre = map.cell_height(16, 16);
        assert!(centre > 20.0, "the centre rose: {centre}");
        assert!(map.any_patch_tainted());
    }

    // ---- The fixture replay: fixtures/terrain-brush/observations.json ----

    /// The pin the fixture was generated at (REFERENCES.md, Pin10). The replay
    /// proves this row against this fixture only; a fixture from another
    /// revision fails here first, and `cargo xtask terrain-brush verify`
    /// rebuilds it byte for byte at the same pin.
    const FIXTURE_REVISION: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

    #[derive(Deserialize)]
    struct Fixture {
        revision: String,
        #[serde(rename = "mapSize")]
        map_size: i32,
        #[serde(rename = "patchSize")]
        patch_size: i32,
        users: Users,
        cases: Vec<Row>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Users {
        estate_owner: String,
        manager: String,
        parcel_owner: String,
        landlord: String,
        stranger: String,
        parcel_group: String,
    }

    #[derive(Deserialize)]
    struct Row {
        observed: Observed,
        input: Input,
    }

    /// The case's `input` section, read only for what the `observed` section
    /// does not echo: the after-bake brushes' specs (Q739). The observed
    /// section resolves `brushes` and `baked` against their defaults; the
    /// after-bake list has no observed echo, so the replay reads it here
    /// where the oracle recorded it (`AfterBake`, null where the case fired
    /// none).
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Input {
        after_bake: Option<Vec<BrushSpec>>,
    }

    /// One case as the oracle recorded it. The `input` section can leave
    /// `brushes` and `baked` null where the case took a default, so the replay
    /// reads the resolved `observed` section, which carries the inputs and the
    /// observations together.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Observed {
        id: String,
        map: MapSpec,
        baked: MapSpec,
        parcels: Vec<ParcelSpec>,
        actor: String,
        user_level: i32,
        member: bool,
        member_group: Option<String>,
        powers: u64,
        estate_managers: bool,
        block_terraform: bool,
        bypass: bool,
        no_module: bool,
        /// `m_scene.Permissions.IsGod(actor)` (TerrainModule.cs 1378) as the pin
        /// answered it for this case, and the brush's `if (!god)` gate
        /// (1424-1425). The three keys above do not derive it through the
        /// administrator rule: `IsGod` is true with no handler at all
        /// (Scene.Permissions.cs 883-895) and under the bypass key
        /// (PermissionsModule.cs 640-643, whose value is true at 82).
        is_god: bool,
        raise_limit: f64,
        lower_limit: f64,
        wiring: bool,
        wait_ms_before: Option<Vec<i64>>,
        brushes: Vec<BrushSpec>,
        start_digest: String,
        steps: Vec<Step>,
        kind: u8,
        patches: Vec<[i32; 2]>,
        bodies: Vec<Body>,
        unknown_action_logs: Vec<String>,
        tainted_event: bool,
        /// Q739: the bake block, recorded where the case's `Bake` fired the
        /// delegate and null where it did not. The two `CanIssueEstateCommand`
        /// verdicts ride on every case beside it; the region's gate replay
        /// (`crates/ferroan-region/src/main.rs`) is what reads them, and this
        /// replay reads the block's observations of the bake itself.
        bake: Option<BakeBlock>,
    }

    /// What the pin recorded of one bake: the `Scene.Bakedmap` digest before
    /// the delegate and after it, every `StoreBakedTerrain` call
    /// `UpdateBakedMap` ends with (`TerrainModule.cs` 757, `Scene.cs`
    /// 2291-2296) with the stored map's digest, the live map's fate through
    /// the bake, and the after-bake brushes' steps — each brush's changed
    /// cells and the map's digest after it, 30 ms apart.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct BakeBlock {
        baked_before: String,
        baked_after: String,
        store_calls: Vec<StoreCall>,
        live_changed: Vec<Changed>,
        live_digest: String,
        after_brushes: Vec<Step>,
    }

    /// One `StoreBakedTerrain` call. The digest is what the mirror reads —
    /// the stored map is the baked map — and the region the call stored
    /// under is recorded evidence neither replay compares: the pin's
    /// `SaveBakedTerrain` passes the scene's `RegionInfo.RegionID`
    /// (`Scene.cs` 2291-2296), and Ferroan stamps the row's region in the
    /// store worker, from the id captured at `terrain_save::spawn` — the
    /// claim `terrain_save.rs`'s worker test reads back from the store — so
    /// this struct does not carry it.
    #[derive(Deserialize)]
    struct StoreCall {
        digest: String,
    }

    #[derive(Deserialize)]
    struct MapSpec {
        kind: String,
        value: f32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ParcelSpec {
        cells: String,
        owner: String,
        group_id: Option<String>,
        group_owned: bool,
        flags: u32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct BrushSpec {
        action: u8,
        height: f32,
        seconds: f32,
        brush_size: f32,
        brush_index: u8,
        use_extended: bool,
        north: f32,
        west: f32,
        south: f32,
        east: f32,
    }

    #[derive(Deserialize)]
    struct Step {
        changed: Vec<Changed>,
        digest: String,
    }

    /// One changed cell: the position and the new value's exact `f32` bits,
    /// eight lowercase hex digits.
    ///
    /// The fixture records each cell as the three-element JSON array
    /// `[x, y, bits]`, which is what the oracle's `Changed` writes
    /// (`tools/terrain-brush-oracle/Program.cs`), and not as an object. serde
    /// reads that positionally: the visitor the derive generates for a struct
    /// with named fields implements `visit_seq` and takes the fields in
    /// declaration order (serde_derive's `de/struct_.rs`, which generates it
    /// for every struct that is neither untagged nor flattened), and
    /// `serde_json`'s `deserialize_struct` sends a `[` to it. So the order is
    /// part of the recorded shape: a field added or reordered here would read
    /// the array's elements against the wrong names, and
    /// `cargo xtask terrain-brush verify` is what proves the file this struct
    /// reads is the one the pin's C# writes.
    #[derive(Deserialize, Debug, PartialEq)]
    struct Changed {
        x: i32,
        y: i32,
        bits: String,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Body {
        patch_x: i32,
        patch_y: i32,
        bits: String,
        bit_pos: u32,
    }

    fn fixture() -> Fixture {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/terrain-brush/observations.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("the fixture parses: {error}"))
    }

    /// The named generator in the pin's double arithmetic and raster order (y
    /// outer, x inner), cast to float as `TerrainData`'s constructor casts it.
    fn heights(spec: &MapSpec, size: i32) -> Vec<f32> {
        let mut cells = Vec::with_capacity((size * size) as usize);
        for y in 0..size {
            for x in 0..size {
                let value = match spec.kind.as_str() {
                    "flat" => f64::from(spec.value),
                    "slope" => f64::from(spec.value) + f64::from(x) * 0.5,
                    "bump" => {
                        if (8..16).contains(&x) && (8..24).contains(&y) {
                            f64::from(spec.value) + 6.0
                        } else {
                            f64::from(spec.value)
                        }
                    }
                    other => panic!("unknown map {other}"),
                };
                cells.push(value as f32);
            }
        }
        cells
    }

    /// SHA-256 over every cell's four little-endian bits in raster order, the
    /// oracle's digest: it proves the unchanged cells as well as the changed.
    fn digest(cells: &[f32]) -> String {
        use sha2::{Digest, Sha256};
        let mut bytes = Vec::with_capacity(cells.len() * 4);
        for cell in cells {
            bytes.extend_from_slice(&cell.to_le_bytes());
        }
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The cells whose bits changed, in raster order, with the new value's
    /// exact bits.
    fn changed_cells(before: &[f32], after: &[f32], size: i32) -> Vec<Changed> {
        let mut out = Vec::new();
        for (index, (old, new)) in before.iter().zip(after).enumerate() {
            if old.to_bits() != new.to_bits() {
                let index = index as i32;
                out.push(Changed {
                    x: index % size,
                    y: index / size,
                    bits: format!("{:08x}", new.to_bits()),
                });
            }
        }
        out
    }

    fn uuid(text: &str) -> Uuid {
        text.parse()
            .unwrap_or_else(|error| panic!("the fixture's {text} parses: {error}"))
    }

    fn actor_id(users: &Users, name: &str) -> Uuid {
        let text = match name {
            "owner" => &users.parcel_owner,
            "landlord" => &users.landlord,
            "estate-owner" => &users.estate_owner,
            "manager" => &users.manager,
            "stranger" => &users.stranger,
            other => panic!("unknown actor {other}"),
        };
        uuid(text)
    }

    /// `InCells`, the recording channel's rectangle test, in the same float
    /// comparison the oracle made. The pin's rectangles split on x alone.
    fn in_cells(cells: &str, x: f32, size: i32) -> bool {
        match cells {
            "all" => true,
            "west" => x < size as f32 / 2.0,
            "east" => x >= size as f32 / 2.0,
            other => panic!("unknown cells {other}"),
        }
    }

    /// `HandlerModifyLand`'s brush-size rule (LLClientView.cs 9296-9300) and
    /// the event's argument order: the pin's `rz` slot is `height`, and the
    /// event's `seconds` is the `strength` every brush reads (RaiseSphere.cs
    /// 55, LowerSphere.cs 55).
    fn brush_input(spec: &BrushSpec) -> BrushInput {
        let brush_size = if spec.use_extended {
            spec.brush_size
        } else {
            f32::from(1u8 << spec.brush_index.min(2))
        };
        BrushInput {
            action: spec.action,
            height: spec.height,
            strength: spec.seconds,
            brush_size,
            north: spec.north,
            west: spec.west,
            south: spec.south,
            east: spec.east,
        }
    }

    /// Every fixture case, end to end: the generators rebuild the pin's map,
    /// each brush changes exactly the pin's cells to exactly the pin's bits,
    /// where a case baked the bake moves the baseline and the stored row the
    /// way the pin's block records, the after-bake brushes land on exactly
    /// the pin's cells and digests, the taint walk finds exactly the pin's
    /// patches in the pin's order, and each patch's `LayerData` body is byte
    /// for byte the pinned compressor's.
    #[test]
    fn every_case_matches_the_pin() {
        let fixture = fixture();
        assert_eq!(
            fixture.revision, FIXTURE_REVISION,
            "the fixture was generated at the row's pin"
        );
        assert_eq!(fixture.map_size, 32);
        assert_eq!(fixture.patch_size, 16);
        assert!(
            fixture.cases.len() >= 31,
            "the fixture carries {} cases",
            fixture.cases.len()
        );
        for row in &fixture.cases {
            check_case(&fixture, row);
        }
    }

    fn check_case(fixture: &Fixture, row: &Row) {
        let obs = &row.observed;
        let id = obs.id.as_str();
        // The after-bake brushes' specs: null where the case fired none.
        let after_bake: &[BrushSpec] = row.input.after_bake.as_deref().unwrap_or(&[]);
        let size = fixture.map_size;
        let mut map = Heightmap::from_cells(size, size, heights(&obs.map, size));
        assert_eq!(
            digest(map.cells()),
            obs.start_digest,
            "{id}: the generators rebuild the pin's map"
        );
        let baked = Heightmap::from_cells(size, size, heights(&obs.baked, size));

        // The permission fold, exactly as the oracle wired it. `allow_grid_gods
        // = true` with no presence in the scene reaches `IsGridAdministrator`
        // through the account service's `UserLevel` (PermissionsModule.cs
        // 640-660); the bypass startup key answers the bypass value before any
        // rule (2032, set at 158); the estate override is
        // `IsEstateManagerOrOwner` (EstateSettings.cs 376-379, read at 674-680),
        // so the estate owner is estate staff whatever the config.
        //
        // `administrator` is the fold `CanTerraformLand`'s estate override
        // reads — `GenericEstatePermission` (2035-2036), `IsEstateManager` or
        // `IsAdministrator` — and only Enforce mode reaches it: the other two
        // answer before any rule (2032, and the handler-less facade at
        // Scene.Permissions.cs 833-845). `god` is a different question, and the
        // recording carries the pin's own answer in `isGod`
        // (`m_scene.Permissions.IsGod`, TerrainModule.cs 1378): true with no
        // handler at all (Scene.Permissions.cs 883-895) and true under the
        // bypass key (PermissionsModule.cs 640-643, whose value is true at 82),
        // so a stranger is god in both configurations and `if (!god)`
        // (1424-1425) skips the estate clamp. Deriving it from `administrator`
        // instead clamps the two `*-skips-limits` rows: the pin records their
        // 45 cells whole, the centre at `41b00000`, where that fold writes
        // `41940000` in all 45, the value `limits-clamp-nongod` records.
        let mode = if obs.no_module {
            PermissionMode::NoModule
        } else if obs.bypass {
            PermissionMode::Bypass
        } else {
            PermissionMode::Enforce
        };
        let administrator = match (obs.no_module, obs.bypass) {
            (true, _) => false,
            (false, true) => true,
            (false, false) => obs.user_level >= 200,
        };
        let estate_staff = match obs.actor.as_str() {
            "estate-owner" => true,
            "manager" => obs.estate_managers,
            _ => false,
        };
        let actor = actor_id(&fixture.users, &obs.actor);
        let member_group = obs
            .member_group
            .as_deref()
            .map(uuid)
            .unwrap_or_else(|| uuid(&fixture.users.parcel_group));

        // The parcels: the recording channel's rectangles as real parcels, in
        // the channel's order, the first match answering the clipped lookup
        // (PermissionsModule.cs 2052).
        let parcels: Vec<Parcel> = obs
            .parcels
            .iter()
            .map(|spec| {
                crate::parcels::edit::terraform_parcel(
                    actor_id(&fixture.users, &spec.owner),
                    spec.group_id.as_deref().map(uuid).unwrap_or_default(),
                    spec.group_owned,
                    spec.flags,
                )
            })
            .collect();

        let may_terraform = |x: i32, _y: i32| -> bool {
            let parcel = obs
                .parcels
                .iter()
                .zip(&parcels)
                .find(|(spec, _)| in_cells(&spec.cells, x as f32, size))
                .map(|(_, parcel)| parcel);
            crate::parcels::edit::can_terraform_land(
                actor,
                &|group: Uuid| (obs.member && group == member_group).then_some(obs.powers),
                administrator,
                estate_staff,
                mode,
                parcel,
                obs.block_terraform,
            )
        };

        let mut world = BrushWorld {
            map: &mut map,
            baked: &baked,
            may_terraform: &may_terraform,
            // The pin's own `IsGod` answer for this case, not the fold above:
            // the two differ exactly where the handler is absent or bypassing,
            // and there the pin skips `EnforceEstateLimits` (1424-1425).
            god: obs.is_god,
            raise_limit: obs.raise_limit as f32,
            lower_limit: obs.lower_limit as f32,
        };

        // The steps. A block that is not the first and whose wait is zero or
        // absent the pin's cooldown skipped (1369-1370, stamped in the finally
        // at 1537-1541): the replay paints nothing for it, and the case's own
        // observation — the map untouched — is what it recorded.
        assert_eq!(
            obs.steps.len(),
            obs.brushes.len(),
            "{id}: one step per brush"
        );
        let mut before = world.map.cells().to_vec();
        for (index, spec) in obs.brushes.iter().enumerate() {
            let step = &obs.steps[index];
            let skipped = index > 0
                && obs
                    .wait_ms_before
                    .as_ref()
                    .and_then(|waits| waits.get(index))
                    .copied()
                    .unwrap_or(0)
                    == 0;
            if !skipped {
                let outcome = point_brush(&brush_input(spec), &mut world);
                assert_eq!(
                    outcome.known_action,
                    spec.action <= effects::REVERT,
                    "{id} step {index}: the action's knownness"
                );
            }
            let after = world.map.cells().to_vec();
            assert_eq!(
                changed_cells(&before, &after, size),
                step.changed,
                "{id} step {index}: the changed cells"
            );
            assert_eq!(digest(&after), step.digest, "{id} step {index}: the map");
            before = after;
        }

        // Q739's bake: where the case fired the delegate after its brushes
        // (LLClientView.cs 11243-11245), the replay performs what the pin
        // recorded of it — `UpdateBakedMap` (TerrainModule.cs 752-759) copies
        // the live map into `m_baked` and `Scene.SaveBakedTerrain` (2291-2296)
        // stores the copy — then fires the after-bake brushes against the
        // baseline the bake left, so the walk below reads the same map the
        // pin's walk ran over. The live map stands: the pin's bake copies it
        // and never writes it, and the copy the bake installs is the
        // heightfield with the taints cleared (`TerrainData.Clone`, 327-333)
        // — the digest the block records as `bakedAfter`.
        if let Some(bake) = &obs.bake {
            assert!(
                bake.live_changed.is_empty(),
                "{id}: the bake leaves the live map alone"
            );
            assert_eq!(
                digest(map.cells()),
                bake.live_digest,
                "{id}: the live map at the bake"
            );
            assert_eq!(
                digest(baked.cells()),
                bake.baked_before,
                "{id}: the recorded baseline is the row's baked map"
            );
            let installed = map.baked_copy();
            let baseline: &Heightmap = if bake.store_calls.is_empty() {
                // The owner gate refused — or the packet gate never fired the
                // delegate — so the pin installs nothing: the recorded
                // baseline stands and no row is stored. Which of the two it
                // was, the region's gate replay says from the case's verdicts.
                assert_eq!(
                    bake.baked_after, bake.baked_before,
                    "{id}: a refused bake leaves the baseline"
                );
                &baked
            } else {
                assert_eq!(
                    digest(installed.cells()),
                    bake.baked_after,
                    "{id}: the installed copy is the live map's"
                );
                for call in &bake.store_calls {
                    assert_eq!(
                        call.digest, bake.baked_after,
                        "{id}: the stored row is the baked map"
                    );
                }
                &installed
            };
            let mut world_after = BrushWorld {
                map: &mut map,
                baked: baseline,
                // The bake moves the estate-limit baseline and `Revert`'s
                // blend target, never the admission rule: the same world,
                // over the moved baseline.
                may_terraform: &may_terraform,
                god: obs.is_god,
                raise_limit: obs.raise_limit as f32,
                lower_limit: obs.lower_limit as f32,
            };
            assert_eq!(
                bake.after_brushes.len(),
                after_bake.len(),
                "{id}: one step per after-bake brush"
            );
            let mut before_after = world_after.map.cells().to_vec();
            for (index, spec) in after_bake.iter().enumerate() {
                let step = &bake.after_brushes[index];
                let outcome = point_brush(&brush_input(spec), &mut world_after);
                assert_eq!(
                    outcome.known_action,
                    spec.action <= effects::REVERT,
                    "{id} after-bake step {index}: the action's knownness"
                );
                let after = world_after.map.cells().to_vec();
                assert_eq!(
                    changed_cells(&before_after, &after, size),
                    step.changed,
                    "{id} after-bake step {index}: the changed cells"
                );
                assert_eq!(
                    digest(&after),
                    step.digest,
                    "{id} after-bake step {index}: the map"
                );
                before_after = after;
            }
        }

        // The walk: the taints the steps — and the after-bake brushes — left
        // are the patches the pin sent, in
        // the pin's order — `GetAndClearNextTaint` walks the taint array
        // ascending (907-943), and `SendToClients` folds each index to its
        // patch the way the replay does (1126-1165).
        let indices = map.check_terrain_updates();
        let columns = size / fixture.patch_size;
        let pairs: Vec<[i32; 2]> = indices
            .iter()
            .map(|&index| {
                let py = index / columns;
                [index - py * columns, py]
            })
            .collect();
        assert_eq!(pairs, obs.patches, "{id}: the patches in the walk's order");
        assert_eq!(
            obs.bodies.len(),
            obs.patches.len(),
            "{id}: one body per patch"
        );

        // The bodies: the port's single-patch `LayerData` for each patch the
        // pin sent, byte for byte against the pinned compressor's output — the
        // same `CreatePatchFromTerrainData` call `SendLayerData` makes per
        // patch (LLClientView.cs 1826), and the same layer type it computes
        // for a map this size (1800-1801: `Land`, 0x4c).
        for body in &obs.bodies {
            let layer = crate::compress::land_patch_layer(&map, body.patch_x, body.patch_y);
            assert_eq!(
                layer.kind, obs.kind,
                "{id}: patch ({},{}) layer type",
                body.patch_x, body.patch_y
            );
            // The recorded bits are `CreatePatchFromTerrainData`'s own output —
            // the patch between the stride, count, type and end-marker bytes
            // `SendLayerData` frames them with (LLClientView.cs 1826) — so they
            // compare against the port's patch bits for the same patch.
            // `BytePos` steps back one byte when the packing ends byte-aligned
            // — the getter `crate::bits`'s `bytes()` mirrors, and the pin's own
            // framing shows the `+ 1` at LLClientView.cs 1837 and 1865 — so the
            // hex runs one byte past it and the total is
            // `BitPos == 0 ? bytes * 8 : (bytes - 1) * 8 + BitPos`.
            let hex_bytes = body.bits.len() / 2;
            let total = if body.bit_pos == 0 {
                hex_bytes * 8
            } else {
                (hex_bytes - 1) * 8 + body.bit_pos as usize
            };
            let mut recorded = Vec::with_capacity(total);
            for character in body.bits.chars() {
                let value = character
                    .to_digit(16)
                    .unwrap_or_else(|| panic!("{id}: the body's hex is hex"));
                for bit in (0..4).rev() {
                    recorded.push(value >> bit & 1 == 1);
                }
            }
            recorded.truncate(total);
            let (_, rust_bits) = crate::compress::land_patch_bits(&map)
                .into_iter()
                .find(|((px, py), _)| *px == body.patch_x && *py == body.patch_y)
                .unwrap_or_else(|| {
                    panic!(
                        "{id}: patch ({},{}) is in the map",
                        body.patch_x, body.patch_y
                    )
                });
            assert_eq!(
                rust_bits, recorded,
                "{id}: patch ({},{}) bits",
                body.patch_x, body.patch_y
            );
        }

        // The unknown action's captured debug line (1430), and the taint event
        // only the wiring case's public trigger fires (932-935).
        let unknown: Vec<&BrushSpec> = obs
            .brushes
            .iter()
            .filter(|brush| brush.action > effects::REVERT)
            .collect();
        for brush in &unknown {
            let line = format!("Unknown terrain brush type {}", brush.action);
            assert!(
                obs.unknown_action_logs.contains(&line),
                "{id}: the pin logged the unknown action"
            );
        }
        if unknown.is_empty() {
            assert!(
                obs.unknown_action_logs.is_empty(),
                "{id}: no unknown action, no debug line"
            );
        }
        assert_eq!(obs.tainted_event, obs.wiring, "{id}: the taint event");
    }
}

// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported from JoltScene.cs (CookPrimShape, CookMeshShapeCore, CookPrimCellsShared,
// CookPrimCellsCopy, CookPrimCells, RealVolumeOf), PrimHullCells.cs (Build, Better,
// Cook, CookCompound, MeshVolume, AssessMesh) and JoltPhysicsBackend.cs (CreateMeshShape,
// CreateConvexHullShape, CreateHullCompoundShape), KanikaBreed/OpenSim-Tranquillity
// at 41f18f983bb2bfc82e033fed410d361ba57d5aa4. The profile cook's size rules
// follow Meshmerizer.cs MakeMesh (lines 1040-1066) at the same revision, under
// licenses/OpenSimulator-BSD-3-Clause.txt.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

use super::{FlagWorld, INVALID_BODY};
use crate::body_flags::ShapeCost;
use crate::prim_rings::{
    CircularPrim, PrimRings, StraightPrim, circular_rings, sphere_rings, straight_rings,
};
use oxijolt_sys::*;
use std::ptr::NonNull;

struct Shape(NonNull<JPH_Shape>);

impl Shape {
    /// Hand the one native reference to the caller, who destroys it.
    fn into_raw(self) -> *mut JPH_Shape {
        let shape = self.0.as_ptr();
        std::mem::forget(self);
        shape
    }
}

impl Drop for Shape {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns exactly one native reference. Only the physics
        // thread can create it. The pointer is non-null and live until this release.
        unsafe { JPH_Shape_Destroy(self.0.as_ptr()) }
    }
}

/// `JoltScene.MeshLod`: the level of detail the scene asks the mesher for.
const MESH_LOD: f32 = 32.0;

/// `Meshmerizer.minSizeForComplexMesh`: a non-physical request for a prim
/// under this on every side is its bounding box's eight corners.
const MIN_SIZE_FOR_COMPLEX_MESH: f32 = 0.2;

/// `JoltScene.MesherMinSide`: `MakeMesh` raises a smaller side to this.
const MESHER_MIN_SIDE: f32 = 0.01;

/// How the scene cooks a profile prim's mesher output
/// (`JoltPrim.CookAsHull` and `UseHullList`, `JoltPrim.cs` 253–262).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProfileCook {
    /// A non-physical prim: a static triangle mesh, each triangle followed
    /// by its reverse when `TwoSidedMeshes` is on.
    Mesh { two_sided: bool },
    /// One convex hull of the mesher's points: a physical prim of shape type
    /// CONVEX, or a non-physical one marked CONVEX.
    Hull,
    /// A physical prim of shape type PRIM: convex cells when it is not
    /// convex, else the one hull.
    Cells,
}

/// `Meshmerizer.ExtrudePrimShape` for a part made from its own profile and
/// path, at `size`. A straight or flexible path is `ExtrudeLinear`, any
/// other `ExtrudeCircular`.
fn profile_rings(prim: &super::ProfilePrim, size: [f32; 3]) -> Option<PrimRings> {
    if prim.path_curve == 16 || prim.path_curve == 128 {
        straight_rings(&StraightPrim {
            profile_begin: prim.profile_begin,
            profile_end: prim.profile_end,
            path_begin: prim.path_begin,
            path_end: prim.path_end,
            profile_curve: prim.profile_curve,
            path_curve: prim.path_curve,
            profile_hollow: prim.profile_hollow,
            path_scale_x: prim.path_scale_x,
            path_scale_y: prim.path_scale_y,
            path_shear_x: prim.path_shear_x,
            path_shear_y: prim.path_shear_y,
            path_twist: prim.path_twist,
            path_twist_begin: prim.path_twist_begin,
            size,
            lod: MESH_LOD,
        })
    } else {
        circular_rings(&CircularPrim {
            profile_begin: prim.profile_begin,
            profile_end: prim.profile_end,
            path_begin: prim.path_begin,
            path_end: prim.path_end,
            profile_curve: prim.profile_curve,
            path_curve: prim.path_curve,
            path_scale_x: prim.path_scale_x,
            path_scale_y: prim.path_scale_y,
            path_shear_x: prim.path_shear_x,
            path_shear_y: prim.path_shear_y,
            path_twist: prim.path_twist,
            path_twist_begin: prim.path_twist_begin,
            path_taper_x: prim.path_taper_x,
            path_taper_y: prim.path_taper_y,
            path_skew: prim.path_skew,
            path_radius_offset: prim.path_radius_offset,
            path_revolutions: prim.path_revolutions,
            profile_hollow: prim.profile_hollow,
            size,
            lod: MESH_LOD,
        })
    }
}

/// `CookMeshShapeCore` for a part made from its own profile and path
/// (`JoltScene.cs` 1546–1700). The mesher is asked for the non-physical
/// mesh, so a part under 0.2 m on every side is its bounding box's eight
/// corners whatever the cook. `None` is the mesher giving nothing usable;
/// the caller then takes `CookPrimShape`'s bounding box. The returned shape
/// carries one native reference the caller destroys. The second value is
/// `massVolume`: the real volume, at the size, a part cooked as cells
/// weighs, when Pin9 trusts its mesh (`JoltScene.cs` 1698); `None` for any
/// other cook. It is the `double` `_massVolume` keeps (`JoltPrim.cs` 369),
/// not its `float` cast: every use in Pin9 casts where it casts. The third
/// value is `HullCount` (`JoltPrim.cs` 266, 422): the winning candidate's
/// cell count for a cells cook, else 1, as `CookPrimShape`'s one-shape paths
/// leave it. The fourth is the kind the winning cook made, not the kind asked
/// for: `CookMeshShapeCore`'s cells arm falls through to `hull(mesher)`
/// when the split gives no usable candidate (`JoltScene.cs` 1691–1712),
/// and that fallback's part is a hull.
pub(super) fn cook_profile(
    prim: &super::ProfilePrim,
    cook: ProfileCook,
) -> Option<(*mut JPH_Shape, Option<f64>, u32, super::PrimCookKind)> {
    let size = prim.size;
    if !size.iter().all(|x| x.is_finite() && *x > 0.0) {
        return None;
    }
    let mesh_size = size.map(|x| x.max(MESHER_MIN_SIDE));
    let rings = profile_rings(prim, mesh_size)?;
    if !rings.vertices.iter().flatten().all(|x| x.is_finite()) {
        return None;
    }
    let (points, faces) = if size.iter().all(|&x| x < MIN_SIZE_FOR_COMPLEX_MESH) {
        let (points, faces) = crate::prim_rings::bounding_box_mesh(&rings.vertices);
        (points.to_vec(), faces.to_vec())
    } else {
        (rings.vertices.clone(), rings.faces.clone())
    };
    // `verts.Length < 12 || indices.Length < 3`: fewer than four points or
    // no triangle is unusable.
    if points.len() < 4 || faces.is_empty() {
        return None;
    }
    let shape = match cook {
        ProfileCook::Mesh { two_sided } => mesh(&points, &faces, two_sided)
            .map(|shape| (shape, None, 1, super::PrimCookKind::Mesh)),
        ProfileCook::Hull => hull(&points).map(|shape| (shape, None, 1, super::PrimCookKind::Hull)),
        ProfileCook::Cells => {
            // `CookPrimCellsShared`: the cells of the unit shape, scaled to
            // the size. `ScaleReusable` holds once every side is at least
            // `MesherMinSide`; a smaller part cooks its own at the size.
            let shared = size.iter().all(|&x| x >= MESHER_MIN_SIDE);
            let (unit, scale) = if shared {
                (profile_rings(prim, [1.0; 3])?, size)
            } else {
                (rings.clone(), [1.0; 3])
            };
            // `CookPrimCells` 1903-1904 and the one-hull fallback: a build that
            // did not succeed or won one cell keeps one hull of the mesher's
            // points, which weighs no mass volume.
            physical(&unit, volume(&unit), signed_volume(&unit), scale)
                .map(|(shape, cost)| {
                    (
                        shape,
                        cost.mass_volume,
                        cost.count,
                        super::PrimCookKind::Cells,
                    )
                })
                .or_else(|| hull(&points).map(|shape| (shape, None, 1, super::PrimCookKind::Hull)))
        }
    };
    shape.map(|(shape, mass_volume, hulls, kind)| (shape.into_raw(), mass_volume, hulls, kind))
}

/// `CookPrimCellsCopy` (`JoltScene.cs` 1463–1495): the cells of the unit shape
/// scaled point by point to `size`, cooked as one hull compound of the part's
/// own.
///
/// A part that may not share the shape the cache holds takes this instead of
/// the scaled record `CookPrimCellsShared` left it — at the weld, through
/// `MakeShapePrivate` (`JoltPrim.cs` 389–397), when its density differs from
/// the root's or its mass factor is more than `OwnDensityMargin` (382–385)
/// from one. A density is then written into each of its hulls
/// (`RebuildCompoundNow` 2125 through `SetShapeDensity`'s hull-list path,
/// `JoltPhysicsBackend.cs` 2728–2735), and a scaled record — a decorated shape
/// over the unit compound — takes none, so the part would keep Jolt's default
/// and the linkset's centre of mass and inertia would be weighted as if it had
/// the root's density.
///
/// The cells are the ones the part's own shared cook chose, from the same unit
/// rings and the same split search (`CookPrimCellsShared` 1418–1431 registers
/// them as the basis), so this scales the basis's cells rather than forming a
/// second opinion about the split. `None` is a cook that gives nothing: the
/// rings, the search or a hull failed, or the search chose one cell, which
/// `CookPrimCells` (1907–1908) rejects and `CookCompound` (445–473) would not
/// make a compound of. The caller keeps the shape it has. The second value is
/// `massVolume`, the basis's unit weight times the size's product, as 1493
/// gives it.
pub(super) fn cook_cells_copy(
    prim: &super::ProfilePrim,
    size: [f32; 3],
) -> Option<(*mut JPH_Shape, Option<f64>)> {
    if !size.iter().all(|x| x.is_finite() && *x > 0.0) {
        return None;
    }
    let unit = profile_rings(prim, [1.0; 3])?;
    if !unit.vertices.iter().flatten().all(|x| x.is_finite()) {
        return None;
    }
    let signed = signed_volume(&unit);
    let build = accept(&unit, volume(&unit));
    if !build.success {
        return None;
    }
    // An internal invariant, as in [`physical`]: `accept` carries a winner
    // exactly when the build succeeded.
    let winner = build.winner?;
    // `CookPrimCells` (1907–1908) rejects a one-cell set, and `compound` needs
    // two cells to be a compound at all.
    if winner.cells.len() < 2 {
        return None;
    }
    // `CookPrimCellsCopy` 1475–1482: every point of every cell times the size
    // on that axis, in the cell's own layer order.
    let scaled: Vec<Vec<[f32; 3]>> = winner
        .cells
        .iter()
        .map(|cell| {
            cell.iter()
                .map(|[x, y, z]| [*x * size[0], *y * size[1], *z * size[2]])
                .collect()
        })
        .collect();
    let shape = compound(&scaled)?;
    // `RealVolumeOf` (`JoltScene.cs` 1934–1948) at the unit size — the same
    // trust rule [`physical`] applies — times the size's product, which is how
    // the basis's `UnitMassVolume` becomes this part's weight at 1493.
    let sides = f64::from(size[0]) * f64::from(size[1]) * f64::from(size[2]);
    let mass_volume = (signed > 1e-9
        && signed <= winner.cells_volume * (1.0 + MESH_OVER_CELLS_TOLERANCE))
        .then_some(signed * sides);
    Some((shape.into_raw(), mass_volume))
}

fn vec3([x, y, z]: [f32; 3]) -> JPH_Vec3 {
    JPH_Vec3 { x, y, z }
}

fn hull(points: &[[f32; 3]]) -> Option<Shape> {
    let count = u32::try_from(points.len()).ok()?;
    if count < 4 || !points.iter().flatten().all(|x| x.is_finite()) {
        return None;
    }
    let points: Vec<_> = points.iter().copied().map(vec3).collect();
    // SAFETY: Jolt copies the finite contiguous points while this vector lives.
    // The owner thread destroys the settings after cooking and takes one shape
    // reference. Count is the checked vector length, bounded by the ring generator.
    unsafe {
        let settings = NonNull::new(JPH_ConvexHullShapeSettings_Create(
            points.as_ptr(),
            count,
            0.05,
        ))?;
        let shape = JPH_ConvexHullShapeSettings_CreateShape(settings.as_ptr());
        JPH_ShapeSettings_Destroy(settings.as_ptr().cast());
        NonNull::new(shape.cast()).map(Shape)
    }
}

fn compound(cells: &[Vec<[f32; 3]>]) -> Option<Shape> {
    if cells.len() < 2 {
        return None;
    }
    let children: Vec<Shape> = cells.iter().map(|cell| hull(cell)).collect::<Option<_>>()?;
    let rotation = JPH_Quat {
        x: 0.,
        y: 0.,
        z: 0.,
        w: 1.,
    };
    // SAFETY: the physics thread owns settings and retains every hull through Create.
    // Jolt retains its own references. Each of the 2..=MAX_CELLS children has
    // cooked successfully. The stack pose is copied before the call returns.
    unsafe {
        let settings = NonNull::new(JPH_StaticCompoundShapeSettings_Create())?;
        for child in &children {
            JPH_CompoundShapeSettings_AddShape2(
                settings.as_ptr().cast(),
                &vec3([0.; 3]),
                &rotation,
                child.0.as_ptr(),
                0,
            );
        }
        let shape = JPH_StaticCompoundShape_Create(settings.as_ptr());
        JPH_ShapeSettings_Destroy(settings.as_ptr().cast());
        NonNull::new(shape.cast()).map(Shape)
    }
}

fn mesh(points: &[[f32; 3]], faces: &[[u32; 3]], two_sided: bool) -> Option<Shape> {
    let vertices: Vec<_> = points.iter().copied().map(vec3).collect();
    let count = u32::try_from(vertices.len()).ok()?;
    let mut triangles = Vec::new();
    for &[a, b, c] in faces {
        if [a, b, c].iter().any(|&i| i >= count) {
            return None;
        }
        triangles.push(JPH_IndexedTriangle {
            i1: a,
            i2: b,
            i3: c,
            materialIndex: 0,
            userData: 0,
        });
        if two_sided {
            triangles.push(JPH_IndexedTriangle {
                i1: a,
                i2: c,
                i3: b,
                materialIndex: 0,
                userData: 0,
            });
        }
    }
    let nt = u32::try_from(triangles.len()).ok()?;
    // SAFETY: settings copy both arrays while they are alive on the owner thread.
    // Every triangle index is checked and both counts equal their buffer lengths.
    // Jolt sanitizes degenerate triangles. We release the settings and own the result.
    unsafe {
        let settings = NonNull::new(JPH_MeshShapeSettings_Create2(
            vertices.as_ptr(),
            count,
            triangles.as_ptr(),
            nt,
        ))?;
        let shape = JPH_MeshShapeSettings_CreateShape(settings.as_ptr());
        JPH_ShapeSettings_Destroy(settings.as_ptr().cast());
        NonNull::new(shape.cast()).map(Shape)
    }
}

fn volume(rings: &PrimRings) -> f64 {
    let mut sum = 0.0;
    for &[a, b, c] in &rings.faces {
        let [ax, ay, az] = rings.vertices[a as usize].map(f64::from);
        let [bx, by, bz] = rings.vertices[b as usize].map(f64::from);
        let [cx, cy, cz] = rings.vertices[c as usize].map(f64::from);
        sum += ax * (by * cz - bz * cy) - ay * (bx * cz - bz * cx) + az * (bx * cy - by * cx);
    }
    sum.abs() / 6.0
}

/// `MeshOverCellsTolerance` (`JoltScene.cs` 1931): a mesh volume above the
/// cells' by more than this fraction is not believed — the cells hold the
/// whole solid.
const MESH_OVER_CELLS_TOLERANCE: f64 = 0.005;

/// `AssessMesh`'s signed volume (`PrimHullCells.cs` 508-540): the divergence
/// sum with each triangle divided by six before it accumulates, signed
/// rather than absolute. This is what a prim cooked as cells weighs when
/// the mesh is trusted (`RealVolumeOf`, `JoltScene.cs` 1934-1948); [`volume`]
/// is the `MeshVolume` (680-696) `Build` measures its candidates against,
/// and the two can differ in the last bits (`hull-cells.txt` records both).
fn signed_volume(rings: &PrimRings) -> f64 {
    let mut sum = 0.0;
    for &[a, b, c] in &rings.faces {
        let [ax, ay, az] = rings.vertices[a as usize].map(f64::from);
        let [bx, by, bz] = rings.vertices[b as usize].map(f64::from);
        let [cx, cy, cz] = rings.vertices[c as usize].map(f64::from);
        sum +=
            (ax * (by * cz - bz * cy) - ay * (bx * cz - bz * cx) + az * (bx * cy - by * cx)) / 6.0;
    }
    sum
}

/// The winning candidate of [`accept`], as `PrimHullCellSet` carries it
/// (`PrimHullCells.cs` 40-70): the identity of the pair that cooked, its
/// cells and the volume bits. The cells are returned so the caller cooks
/// them itself — Build keeps nothing it cooks (`PrimHullCells.cs` 117-121).
pub(super) struct CellWinner {
    /// `SectorDegrees`: the profile sector the cells were cut with. The
    /// set's identity fields are what the recording reads them by; the
    /// scene cooks from `cells`, `cells_volume` and `volume_ratio` alone.
    #[cfg(test)]
    pub sector_degrees: f64,
    /// `SpanDegrees`: the path span the cells were cut with.
    #[cfg(test)]
    pub span_degrees: f64,
    /// `Pieces`: the convex pieces of the profile.
    #[cfg(test)]
    pub pieces: usize,
    /// `Spans`: the spans of the path.
    #[cfg(test)]
    pub spans: usize,
    /// `Cells`: the points of each cell, in layer order.
    pub cells: Vec<Vec<[f32; 3]>>,
    /// `CellsVolume`: the volume of the cells as one compound, the `float`
    /// Jolt measured widened to `double` (`Cook` 416-438).
    pub cells_volume: f64,
    /// `VolumeRatio`: `CellsVolume` over `MeshVolume`.
    pub volume_ratio: f64,
}

/// What [`accept`] returns: the state of the `PrimHullCellSet` `Build`
/// hands back, success or failure.
pub(super) struct CellBuild {
    /// `Success`: a candidate cooked and was measured.
    pub success: bool,
    /// `Failure`: empty when it succeeded, otherwise the pinned text.
    /// Pin9 turns it into a notice; the scene keeps its one hull instead.
    #[cfg(test)]
    pub failure: String,
    /// The winning candidate, when one cooked.
    pub winner: Option<CellWinner>,
    /// `PairsCooked`: how many candidates the loop asked the backend to
    /// cook, the failed ones included (`Build` 145-160 counts every `Cook`).
    #[cfg(test)]
    pub pairs_cooked: usize,
    /// `Coarsened`: the fine split was over the cell limit.
    #[cfg(test)]
    pub coarsened: bool,
    /// `MeshVolume`: the volume the candidates were measured against.
    #[cfg(test)]
    pub mesh_volume: f64,
}

/// `PrimHullCells.Build` (`PrimHullCells.cs` 123-171): the backend-driven
/// acceptance. Every candidate of [`build_candidates`] is cooked as one
/// compound and measured; the fine pair wins at once when it fits and
/// cooks, else the closest volume ratio wins, `Better` (173-179) breaking a
/// tie on the cell count. Nothing cooked is kept.
pub(super) fn accept(rings: &PrimRings, mesh_volume: f64) -> CellBuild {
    use crate::hull_cells::{
        MAX_CELLS, build_candidates, fine_candidate, materialize_cells, rings_problem,
    };
    // Pin9 turns the failure text into a notice and the loop counters into
    // the set's readout; the recording reads them, the scene keeps its one
    // hull instead. Outside tests the text is computed and dropped.
    let empty = |failure: String| {
        #[cfg(not(test))]
        drop(failure);
        CellBuild {
            success: false,
            #[cfg(test)]
            failure,
            winner: None,
            #[cfg(test)]
            pairs_cooked: 0,
            #[cfg(test)]
            coarsened: false,
            #[cfg(test)]
            mesh_volume,
        }
    };
    // `CheckRings` (224-235) and the mesh volume check run before any cook.
    if let Some(problem) = rings_problem(rings) {
        return empty(problem.to_owned());
    }
    if mesh_volume.is_nan() || mesh_volume <= 0.0 || mesh_volume.is_infinite() {
        return empty("the mesh has no volume".to_owned());
    }
    let Some(fine) = fine_candidate(rings) else {
        // Unreachable after `rings_problem`: `split` only fails on the rings.
        return empty("the rings are not a profile swept along a path".to_owned());
    };
    let fits = fine.count() <= MAX_CELLS;
    let candidates = build_candidates(rings);
    let listed = !candidates.is_empty();
    #[cfg(test)]
    let mut pairs = 0;
    let mut best: Option<CellWinner> = None;
    for candidate in candidates {
        // `CellPoints` cannot fail for a listed candidate: the rings passed
        // `CheckRings` and no candidate is past the cell limit.
        let Some(cells) = materialize_cells(rings, &candidate) else {
            continue;
        };
        #[cfg(test)]
        {
            pairs += 1;
        }
        let Some(cells_volume) = cook_attempt(&cells) else {
            continue;
        };
        let winner = CellWinner {
            #[cfg(test)]
            sector_degrees: candidate.sector_degrees,
            #[cfg(test)]
            span_degrees: candidate.span_degrees,
            #[cfg(test)]
            pieces: candidate.pieces.len(),
            #[cfg(test)]
            spans: candidate.spans.len(),
            cells,
            cells_volume,
            volume_ratio: cells_volume / mesh_volume,
        };
        // The fine split is used when it fits and cooks (152-160).
        if fits && candidate == fine {
            best = Some(winner);
            break;
        }
        let replace = match &best {
            None => true,
            Some(current) => better(&winner, current),
        };
        if replace {
            best = Some(winner);
        }
    }
    let Some(winner) = best else {
        return empty(if listed {
            "no split of the prim cooks into convex hulls".to_owned()
        } else {
            format!("no split of the prim is within {MAX_CELLS} cells")
        });
    };
    CellBuild {
        success: true,
        #[cfg(test)]
        failure: String::new(),
        winner: Some(winner),
        #[cfg(test)]
        pairs_cooked: pairs,
        #[cfg(test)]
        coarsened: !fits,
        #[cfg(test)]
        mesh_volume,
    }
}

/// `Better` (`PrimHullCells.cs` 173-179): the closer volume ratio wins; a
/// tie within 1e-9 goes to the smaller cell count.
fn better(a: &CellWinner, b: &CellWinner) -> bool {
    let ea = (a.volume_ratio - 1.0).abs();
    let eb = (b.volume_ratio - 1.0).abs();
    if (ea - eb).abs() > 1e-9 {
        return ea < eb;
    }
    a.cells.len() < b.cells.len()
}

/// `Cook` (416-438) over `CookCompound` (445-473): the cells as one shape,
/// measured and released. One cell is its lone hull; any cell that does not
/// cook rejects the candidate; a volume that is not positive or is infinite
/// rejects it too. `None` is the failed attempt.
fn cook_attempt(cells: &[Vec<[f32; 3]>]) -> Option<f64> {
    let shape = if cells.len() == 1 {
        hull(cells.first()?)?
    } else {
        compound(cells)?
    };
    // SAFETY: the owner thread reads one scalar from its live, owned shape.
    // There are no borrowed outputs or indices and the read takes no
    // reference; the shape is destroyed below, before this returns.
    let volume = f64::from(unsafe { JPH_Shape_GetVolume(shape.0.as_ptr()) });
    drop(shape);
    if volume.is_nan() || volume <= 0.0 || volume.is_infinite() {
        None
    } else {
        Some(volume)
    }
}

fn physical(
    rings: &PrimRings,
    mesh_volume: f64,
    signed: f64,
    scale: [f32; 3],
) -> Option<(Shape, ShapeCost)> {
    let build = accept(rings, mesh_volume);
    // `CookPrimCells` (JoltScene.cs 1901-1906): a build that did not
    // succeed keeps one hull of the mesher's points, which the caller's
    // fallback builds.
    if !build.success {
        return None;
    }
    let Some(winner) = build.winner else {
        // An internal invariant: `accept` carries a winner exactly when the
        // build succeeded.
        return None;
    };
    // `CookPrimCells` (JoltScene.cs 1907-1908) rejects a one-cell set: a
    // convex prim keeps its one hull, which the caller's fallback builds
    // from the mesher's points, and weighs no mass volume.
    if winner.cells.len() < 2 {
        return None;
    }
    // Build keeps nothing it cooks (117-121): the caller cooks the chosen
    // cells itself (`CookPrimCells` 1910).
    let base = compound(&winner.cells)?;
    let scaled = if scale == [1.; 3] {
        base
    } else {
        // SAFETY: the owner thread holds the base until Create retains it. The three
        // finite positive scale components are copied from the stack and all children
        // are hulls in the same local axes, admitting nonuniform scale.
        let scaled = unsafe {
            let scale = vec3(scale);
            if !JPH_Shape_IsValidScale(base.0.as_ptr(), &scale) {
                return None;
            }
            JPH_ScaledShape_Create(base.0.as_ptr(), &scale)
        };
        Shape(NonNull::new(scaled.cast())?)
    };
    // `RealVolumeOf` (`JoltScene.cs` 1934-1948): the mesh's signed volume
    // when the assessment trusts it and it is not above the cells' by more
    // than MeshOverCellsTolerance, else zero — and a zero weight falls back
    // to the shape's own cells (`OwnVolume`, `JoltPrim.cs` 1315-1322). The
    // method sets no magnitude floor: Pin9's empty refusal arrives through
    // the assessment's trust (`AssessMesh` marks an empty or open mesh
    // untrusted), which the port does not carry — the mesher's profile
    // meshes are closed and every recorded case is trusted (`hull-cells.txt`
    // `build assess`). The `1e-9` floor below is Ferroan's stand-in for that
    // empty refusal: a signed volume at or below it weighs nothing, as an
    // untrusted assessment's zero does, and no recorded mesh comes near it.
    // The trust of a twisted, self-crossing mesh stays with the row that
    // records one.
    let sides = scale.into_iter().map(f64::from).product::<f64>();
    let mass_volume = (signed > 1e-9
        && signed <= winner.cells_volume * (1.0 + MESH_OVER_CELLS_TOLERANCE))
        .then_some(signed * sides);
    Some((
        scaled,
        ShapeCost {
            count: winner.cells.len() as u32,
            mass_volume,
        },
    ))
}

impl FlagWorld {
    #[cfg(test)]
    pub(crate) fn shape_kind(&self, id: u32) -> Option<&'static str> {
        if id == INVALID_BODY {
            return None;
        }
        // SAFETY: the owner thread borrows this live body's retained shape from
        // its system between steps. No ownership escapes and the id is checked.
        let kind = unsafe {
            let shape = NonNull::new(JPH_BodyInterface_GetShape(self.bodies, id).cast_mut())?;
            JPH_Shape_GetSubType(shape.as_ptr())
        };
        if kind == JPH_ShapeSubType_Sphere {
            Some("sphere")
        } else if kind == JPH_ShapeSubType_Mesh {
            Some("mesh(mesher)")
        } else {
            None
        }
    }

    pub(crate) fn replace_ellipsoid(
        &mut self,
        id: u32,
        size: [f32; 3],
        dynamic: bool,
    ) -> Option<ShapeCost> {
        if id == INVALID_BODY || !size.iter().all(|x| x.is_finite() && *x > 0.0) {
            return None;
        }
        let shared = dynamic && size.iter().all(|&x| x >= 0.01);
        let ring_size = if shared { [1.; 3] } else { size };
        let mesh_size = ring_size.map(|x| x.max(0.01));
        let rings = sphere_rings(ring_size)?;
        let clamped = if mesh_size != ring_size {
            Some(sphere_rings(mesh_size)?)
        } else {
            None
        };
        let surface = clamped.as_ref().unwrap_or(&rings);
        if !surface.vertices.iter().flatten().all(|x| x.is_finite()) {
            return None;
        }
        let cooked = if dynamic {
            let scale = if shared { size } else { [1.; 3] };
            physical(&rings, volume(surface), signed_volume(surface), scale).or_else(|| {
                let scaled: Vec<_> = surface
                    .vertices
                    .iter()
                    .map(|v| std::array::from_fn(|i| v[i] * scale[i]))
                    .collect();
                hull(&scaled).map(|s| (s, ShapeCost::SIMPLE))
            })
        } else {
            // Never give a dynamic native body a triangle mesh, including when
            // a caller's requested physical flag differs from its current motion.
            // SAFETY: the owner thread borrows its own body's interface between
            // steps. This scalar query takes a live issued id and retains nothing.
            let motion = unsafe { JPH_BodyInterface_GetMotionType(self.bodies, id) };
            if motion == JPH_MotionType_Dynamic {
                return None;
            }
            let shape = if size.iter().all(|&x| x < 0.2) {
                {
                    let (points, faces) = crate::prim_rings::bounding_box_mesh(&surface.vertices);
                    mesh(&points, &faces, self.two_sided_meshes)
                }
            } else {
                mesh(&surface.vertices, &surface.faces, self.two_sided_meshes)
            };
            shape.map(|s| (s, ShapeCost::SIMPLE))
        };
        let Some((shape, cost)) = cooked else {
            return self
                .replace_box(id, size.map(|x| x * 0.5))
                .then_some(ShapeCost::SIMPLE);
        };
        // SAFETY: the exclusive owner is between steps. The id belongs to this
        // system. SetShape retains the cooked shape before our live reference drops.
        // Static triangle meshes are installed only on nonphysical bodies.
        unsafe {
            JPH_BodyInterface_SetShape(
                self.bodies,
                id,
                shape.0.as_ptr(),
                false,
                JPH_Activation_DontActivate,
            );
        }
        Some(cost)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::{
        ProfileCook, accept, cook_profile, physical, profile_rings, signed_volume, volume,
    };
    use crate::prim_rings::{
        CircularPrim, PrimRings, StraightPrim, circular_rings, straight_rings,
    };
    use oxijolt_sys::{
        JPH_Shape_Destroy, JPH_Shape_GetSubType, JPH_Shape_GetVolume, JPH_ShapeSubType_ConvexHull,
        JPH_ShapeSubType_StaticCompound,
    };

    /// The C# recording of `PrimHullCells.Build`'s acceptance at Pin9: the
    /// five shapes' mesh and signed volumes, the winning candidate's identity,
    /// cells, digest and volume bits, the pairs cooked and the coarsened flag
    /// (`tools/jolt-config-oracle/HullCellsOracle.cs`).
    const HULL_CELLS: &str = include_str!("../../../../fixtures/jolt-record/hull-cells.txt");

    /// The C# recording of the four scene prims at Pin9: their mass bits and
    /// the rays each answers (`tools/jolt-config-oracle/PrimCellsOracle.cs`).
    const PRIM_CELLS: &str = include_str!("../../../../fixtures/jolt-record/prim-cells.txt");

    /// The C# recording of the cells linkset at Pin9: the two parts' shape
    /// lines, their mass bits before and after the weld, the shape densities
    /// and the rays their compound answers
    /// (`tools/jolt-config-oracle/LinksetCellsOracle.cs`, Q143).
    const LINKSET_CELLS: &str = include_str!("../../../../fixtures/jolt-record/linkset-cells.txt");

    /// The C# recording of the single-hull fallback after failed cells
    /// (P3.72): three one-metre convex prims whose `Build` wins one cell and
    /// `CookPrimCells` refuses, and the cut box whose two cells cook, with
    /// the mass bits, kinds and rays each answers
    /// (`tools/jolt-config-oracle/HullFallbackOracle.cs`).
    const HULL_FALLBACK: &str = include_str!("../../../../fixtures/jolt-record/hull-fallback.txt");

    /// Held on the calling thread for a whole cook test, like the shapes and
    /// native tests' locks. The physics thread does not take it.
    fn hold_cooks() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `work` on a physics thread, where Jolt shapes are created. The
    /// thread's own [`PhysicsSystem`] brings the process foundation shape
    /// creation needs (`JPH_Init` runs once per process); the shapes `work`
    /// makes are standalone and destroyed inside it.
    fn on_physics<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        physics
            .on_thread(move || {
                let _system =
                    crate::native::PhysicsSystem::new().expect("physics system on the thread");
                work()
            })
            .expect("physics thread")
    }

    /// One case's lines, from its `case <name>` line to the next.
    fn case_text(name: &str) -> String {
        let mut out = String::new();
        let mut inside = false;
        for line in HULL_CELLS.lines() {
            if let Some(rest) = line.strip_prefix("case ") {
                inside = rest == name;
                continue;
            }
            if inside {
                out.push_str(line);
                out.push('\n');
            }
        }
        assert!(!out.is_empty(), "the recording has no case {name}");
        out
    }

    /// The first `key value` line's value. A key never matches a longer key
    /// that starts with it, because the space is required.
    fn field(text: &str, key: &str) -> String {
        for line in text.lines() {
            if let Some(value) = line
                .strip_prefix(key)
                .and_then(|rest| rest.strip_prefix(' '))
            {
                return value.to_string();
            }
        }
        panic!("{key} is missing from the recording");
    }

    fn hex(value: &str) -> u32 {
        u32::from_str_radix(value, 16).unwrap_or_else(|error| panic!("{value}: {error}"))
    }

    fn hex64(value: &str) -> u64 {
        u64::from_str_radix(value, 16).unwrap_or_else(|error| panic!("{value}: {error}"))
    }

    /// The rings the recorded parameters name: a straight sweep (path curve
    /// 16 or 128) or the circular arm, as [`profile_rings`] tells them
    /// apart. Every recorded case is a `CreateBox` variant or one of the two
    /// builder shapes, so the shear, twist, taper, skew, radius offset and
    /// revolutions are zero.
    fn case_rings(text: &str) -> PrimRings {
        let size_word = field(text, "size");
        let words: Vec<u32> = size_word.split_whitespace().map(hex).collect();
        assert_eq!(words.len(), 3, "the recorded size is not three words");
        let size = [
            f32::from_bits(words[0]),
            f32::from_bits(words[1]),
            f32::from_bits(words[2]),
        ];
        let lod = field(text, "lod").parse::<i32>().expect("lod") as f32;
        let profile_begin = field(text, "profile_begin").parse().expect("profile_begin");
        let profile_end = field(text, "profile_end").parse().expect("profile_end");
        let path_begin = field(text, "path_begin").parse().expect("path_begin");
        let path_end = field(text, "path_end").parse().expect("path_end");
        let profile_curve = field(text, "profile_curve").parse().expect("profile_curve");
        let path_curve = field(text, "path_curve").parse().expect("path_curve");
        let hollow = field(text, "hollow").parse().expect("hollow");
        let scale_x = field(text, "path_scale_x").parse().expect("path_scale_x");
        let scale_y = field(text, "path_scale_y").parse().expect("path_scale_y");
        if path_curve == 16 || path_curve == 128 {
            straight_rings(&StraightPrim {
                profile_begin,
                profile_end,
                path_begin,
                path_end,
                profile_curve,
                path_curve,
                profile_hollow: hollow,
                path_scale_x: scale_x,
                path_scale_y: scale_y,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                size,
                lod,
            })
            .expect("straight rings")
        } else {
            circular_rings(&CircularPrim {
                profile_begin,
                profile_end,
                path_begin,
                path_end,
                profile_curve,
                path_curve,
                path_scale_x: scale_x,
                path_scale_y: scale_y,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_skew: 0,
                path_radius_offset: 0,
                path_revolutions: 0,
                profile_hollow: hollow,
                size,
                lod,
            })
            .expect("circular rings")
        }
    }

    /// The digest scheme the recorder writes (`HullCellsOracle`'s
    /// `CellsDigest`, which `hull_cells`'s test proves equal on both sides).
    fn cells_digest(candidates: &[Vec<Vec<[f32; 3]>>]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for cells in candidates {
            put_i32(&mut hasher, cells.len());
            for cell in cells {
                put_i32(&mut hasher, cell.len());
                for point in cell {
                    for value in point {
                        hasher.update(value.to_le_bytes());
                    }
                }
            }
        }
        format!("{:X}", hasher.finalize())
    }

    fn put_i32(hasher: &mut impl sha2::Digest, value: usize) {
        let value = i32::try_from(value).expect("len");
        hasher.update(value.to_le_bytes());
    }

    /// Q191's acceptance evidence: [`accept`] against the recording's five
    /// `Build` cases, every line bit for bit. The mesher's `MeshVolume` and
    /// `AssessMesh` signed volume are checked first — the hollow box's two
    /// differ by two ulps, and `Build` measures its candidates against the
    /// `MeshVolume` while the mass rule weighs the signed one. Then the
    /// winning candidate's identity (sector, span, pieces, spans), its cells
    /// and digest, the volume bits, the pairs the loop cooked and the
    /// coarsened flag: the circle with a square hole wins its fine split at
    /// once (one pair), the torus coarsens and its six coarse candidates
    /// compete (six pairs, the 60-degree, 45-degree winner).
    #[test]
    fn build_acceptance_matches_the_recording() {
        let _hold = hold_cooks();
        let mut cases = Vec::new();
        for name in [
            "box",
            "cut-box",
            "box-hollow",
            "circle-square-hollow",
            "torus-hollow",
        ] {
            let text = case_text(name);
            // The port carries the volume gate and the empty refusal. The
            // assessment's trust is the recording's: every recorded mesh is
            // trusted, which is what the mass rule's gate assumes.
            let trust_line = field(&text, "build assess trusted");
            let trust: Vec<&str> = trust_line.split_whitespace().collect();
            assert_eq!(trust[0], "1", "{name}: the recording trusts the mesh");
            cases.push((name, case_rings(&text), text));
        }
        on_physics(move || {
            for (name, rings, text) in cases {
                let mesh = volume(&rings);
                assert_eq!(
                    mesh.to_bits(),
                    hex64(&field(&text, "build mesh_volume")),
                    "{name}: MeshVolume bits"
                );
                assert_eq!(
                    signed_volume(&rings).to_bits(),
                    hex64(&field(&text, "build signed_volume")),
                    "{name}: AssessMesh signed volume bits"
                );
                let build = accept(&rings, mesh);
                let success = field(&text, "build success");
                let row: Vec<&str> = success.split_whitespace().collect();
                assert_eq!(row[0], "1", "{name}: recorded a failed build");
                assert!(build.success, "{name}: Build failed with {}", build.failure);
                assert!(build.failure.is_empty(), "{name}: failure text");
                assert_eq!(
                    build.mesh_volume.to_bits(),
                    hex64(&field(&text, "build mesh_volume")),
                    "{name}: build mesh volume"
                );
                assert_eq!(
                    build.pairs_cooked,
                    field(&text, "build pairs_cooked")
                        .parse::<usize>()
                        .expect("pairs"),
                    "{name}: pairs cooked"
                );
                assert_eq!(
                    build.coarsened,
                    field(&text, "build coarsened") == "1",
                    "{name}: coarsened"
                );
                let winner = build.winner.expect("winner");
                let winner_row = field(&text, "build winner");
                let row: Vec<&str> = winner_row.split_whitespace().collect();
                assert_eq!(
                    winner.sector_degrees.to_bits(),
                    hex64(row[1]),
                    "{name}: winner sector"
                );
                assert_eq!(
                    winner.span_degrees.to_bits(),
                    hex64(row[3]),
                    "{name}: winner span"
                );
                assert_eq!(
                    winner.pieces,
                    row[5].parse::<usize>().expect("pieces"),
                    "{name}: pieces"
                );
                assert_eq!(
                    winner.spans,
                    row[7].parse::<usize>().expect("spans"),
                    "{name}: spans"
                );
                assert_eq!(
                    winner.cells.len(),
                    row[9].parse::<usize>().expect("cells"),
                    "{name}: cells"
                );
                assert_eq!(
                    cells_digest(std::slice::from_ref(&winner.cells)),
                    field(&text, "build cells_digest"),
                    "{name}: winner cells"
                );
                let volume_row = field(&text, "build cells_volume");
                let row: Vec<&str> = volume_row.split_whitespace().collect();
                assert_eq!(
                    winner.cells_volume.to_bits(),
                    hex64(row[0]),
                    "{name}: cells volume bits"
                );
                assert_eq!(
                    hex64(row[2]),
                    hex64(&field(&text, "build mesh_volume")),
                    "{name}: volume row mesh"
                );
                assert_eq!(
                    winner.volume_ratio.to_bits(),
                    hex64(row[4]),
                    "{name}: volume ratio bits"
                );
            }
        });
    }

    /// `CookPrimCells`'s one-cell refusal (JoltScene.cs 1907-1908) and the
    /// mass rule's gate: the box's winning candidate is the one hull, which a
    /// cells cook refuses and its prim keeps; the cut box and the hollow box
    /// weigh their mesh's signed volume — the hollow box's `MeshVolume` and
    /// signed volume differ by two ulps and only the signed one is the
    /// weight, bits and all.
    #[test]
    fn a_one_cell_winner_is_refused_and_cells_weigh_their_signed_mesh() {
        let _hold = hold_cooks();
        let mut cases = Vec::new();
        for name in ["box", "cut-box", "box-hollow"] {
            let text = case_text(name);
            let rings = case_rings(&text);
            let mesh = hex64(&field(&text, "build mesh_volume"));
            let signed = hex64(&field(&text, "build signed_volume"));
            let winner_row = field(&text, "build winner");
            let row: Vec<&str> = winner_row.split_whitespace().collect();
            let cells = row[9].parse::<usize>().expect("cells");
            cases.push((name, rings, mesh, signed, cells));
        }
        on_physics(move || {
            for (name, rings, mesh, signed, cells) in cases {
                let mesh = f64::from_bits(mesh);
                let signed = f64::from_bits(signed);
                let build = accept(&rings, mesh);
                assert_eq!(
                    build.winner.expect("winner").cells.len(),
                    cells,
                    "{name}: winner cells"
                );
                let cooked = physical(&rings, mesh, signed, [1.0; 3]);
                if cells > 1 {
                    let (_shape, cost) = cooked.expect("the cells cook");
                    assert_eq!(cost.count as usize, cells, "{name}: cost count");
                    assert_eq!(
                        cost.mass_volume.map(f64::to_bits),
                        Some(signed.to_bits()),
                        "{name}: the weight is the signed mesh volume"
                    );
                } else {
                    assert!(
                        cooked.is_none(),
                        "{name}: a one-cell winner is no cells cook"
                    );
                }
            }
        });
    }

    /// The four scene prims' mass bits (prim-cells.txt), through the scene's
    /// own cook: each prim's `_massVolume` double bits, `_massFactor` float
    /// bits and hull count. The two PRIM parts weigh the unit mesh's signed
    /// volume times the sides and take their winning candidate's cell count
    /// as their hulls; the two CONVEX parts are one hull of the mesher's
    /// points and weigh nothing. The kind strings the recording carries are
    /// Pin9's own labels; the count and the bits are what it reads them from.
    #[test]
    fn scene_mass_bits_match_the_recording() {
        let _hold = hold_cooks();
        let mut prims = Vec::new();
        for line in PRIM_CELLS.lines() {
            let Some(rest) = line.strip_prefix("shape ") else {
                continue;
            };
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
            let word = |name: &str| f32::from_bits(hex(tokens[at(name)]));
            let triple = |name: &str| {
                [
                    word(name),
                    f32::from_bits(hex(tokens[at(name) + 1])),
                    f32::from_bits(hex(tokens[at(name) + 2])),
                ]
            };
            let u8_at = |name: &str| tokens[at(name)].parse().expect(name);
            let u16_at = |name: &str| tokens[at(name)].parse().expect(name);
            let local: u32 = tokens[0].parse().expect("local");
            let profile = super::super::ProfilePrim {
                profile_begin: u16_at("begin"),
                profile_end: u16_at("end"),
                path_begin: 0,
                path_end: 0,
                profile_curve: u8_at("profile"),
                path_curve: u8_at("path"),
                profile_hollow: u16_at("hollow"),
                path_scale_x: u8_at("scale"),
                path_scale_y: tokens[at("scale") + 1].parse().expect("scale y"),
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_skew: 0,
                path_radius_offset: 0,
                path_revolutions: 0,
                size: triple("size"),
            };
            prims.push((local, profile, tokens[at("convex")] == "1"));
        }
        assert_eq!(prims.len(), 4, "the recording has four prims");
        // Each mass line's tokens: local, hulls, the count, volume, the
        // double bits, factor, the float bits, then the kind's words.
        let masses: Vec<Vec<&str>> = PRIM_CELLS
            .lines()
            .filter_map(|line| line.strip_prefix("mass "))
            .map(|rest| rest.split_whitespace().collect())
            .collect();
        assert_eq!(masses.len(), 4, "the recording has four mass lines");
        on_physics(move || {
            for (local, profile, convex) in prims {
                let row = masses
                    .iter()
                    .find(|tokens| tokens[0] == local.to_string())
                    .unwrap_or_else(|| panic!("no mass line for {local}"));
                assert_eq!(row[1], "hulls");
                assert_eq!(row[3], "volume");
                assert_eq!(row[5], "factor");
                let hulls: usize = row[2].parse().expect("hulls");
                let volume_bits = hex64(row[4]);
                let factor_bits = hex(row[6]);
                let cook = if convex {
                    ProfileCook::Hull
                } else {
                    ProfileCook::Cells
                };
                let (shape, mass, cell_count, _kind) =
                    cook_profile(&profile, cook).expect("the scene cook gives a shape");
                assert_eq!(cell_count as usize, hulls, "{local}: hull count");
                assert_eq!(
                    mass.map(f64::to_bits).unwrap_or(0),
                    volume_bits,
                    "{local}: _massVolume bits"
                );
                // The ported `_massFactor` itself (`ShapeMassFactorOf`,
                // JoltPrim.cs 1339-1343), so the recorded bits are checked
                // against the scene's rule and not a copy of it in the test.
                // SAFETY: the owner thread calls this on the cook's live
                // shape, which it owns and destroys below and no body holds
                // yet; the call takes no reference and no indices.
                let factor = unsafe { super::super::mass_factor(shape, mass.unwrap_or(0.0)) };
                assert_eq!(factor.to_bits(), factor_bits, "{local}: _massFactor bits");
                let got = if convex {
                    assert_eq!(hulls, 1, "{local}: the convex hull count");
                    1
                } else {
                    // The winning candidate's cell count, the unit cook the
                    // shared path basis carries (JoltScene.cs 1425-1431).
                    let unit = profile_rings(&profile, [1.0; 3]).expect("unit rings");
                    let build = accept(&unit, volume(&unit));
                    assert!(build.success, "{local}: unit build failed");
                    build.winner.expect("unit winner").cells.len()
                };
                assert_eq!(got, hulls, "{local}: hull count");
                // SAFETY: this wrapper owns the one native reference the cook
                // returned and nothing else borrows it. The owner thread
                // destroys it here, before this test returns.
                unsafe { JPH_Shape_Destroy(shape) };
            }
        });
    }

    /// Q143: the cells linkset's two parts' mass bits
    /// (linkset-cells.txt), through the scene's own cooks. The root is the
    /// pin's analytic fast path for an uncut box (`CookPrimShape`
    /// 1231-1239): one hull, no mass volume, the factor 1, and the shape's
    /// own volume as its `shapevol`. The child is the cells cook: the
    /// winning candidate's cell count as its hulls, the unit mesh's signed
    /// volume times the sides as its `_massVolume`, the ported
    /// `_massFactor`, and the compound's volume as its `shapevol`. The
    /// recording carries each part's mass line twice, before and after the
    /// weld, and the oracle only writes the pair when the re-cook kept the
    /// cook's identity (`MakeShapePrivate`, JoltPrim.cs 389-399), so this
    /// test checks the two lines are the one line and compares it once. The
    /// kind strings are Pin9's own labels and are not reproduced, as
    /// `scene_mass_bits_match_the_recording` says of prim-cells.txt.
    #[test]
    fn linkset_cells_mass_bits_match_the_recording() {
        let _hold = hold_cooks();
        /// One part as its `shape` line gives it: the local, the kind, the
        /// cut fields, the size and the profile's curves and scales.
        struct Part {
            local: u32,
            kind: String,
            begin: u16,
            hollow: u16,
            size: [f32; 3],
            profile_curve: u8,
            path_curve: u8,
            scale_x: u8,
            scale_y: u8,
        }
        /// One `mass` line, parsed: the local, the whole line's words (to
        /// compare the before and after copies), and the four measured
        /// fields' bits.
        struct MassRow {
            local: u32,
            words: Vec<String>,
            hulls: usize,
            volume_bits: u64,
            factor_bits: u32,
            shapevol_bits: u32,
        }
        let hex = |word: &str| u32::from_str_radix(word, 16).expect("hex bits");
        let mut parts: Vec<Part> = Vec::new();
        let mut masses: Vec<MassRow> = Vec::new();
        for line in LINKSET_CELLS.lines() {
            if let Some(rest) = line.strip_prefix("shape ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let real = |name: &str| f32::from_bits(hex(tokens[at(name)]));
                parts.push(Part {
                    local: tokens[0].parse().expect("local"),
                    kind: tokens[at("kind")].to_owned(),
                    begin: tokens[at("begin")].parse().expect("begin"),
                    hollow: tokens[at("hollow")].parse().expect("hollow"),
                    size: [
                        real("size"),
                        f32::from_bits(hex(tokens[at("size") + 1])),
                        f32::from_bits(hex(tokens[at("size") + 2])),
                    ],
                    profile_curve: tokens[at("profile")].parse().expect("profile"),
                    path_curve: tokens[at("path")].parse().expect("path"),
                    scale_x: tokens[at("scale")].parse().expect("scale x"),
                    scale_y: tokens[at("scale") + 1].parse().expect("scale y"),
                });
            } else if let Some(rest) = line.strip_prefix("mass ") {
                let words: Vec<String> = rest.split_whitespace().map(str::to_owned).collect();
                // mass <local> hulls <n> volume <d16> factor <f8> shapevol <f8> kind ...
                assert_eq!(words[1], "hulls");
                assert_eq!(words[3], "volume");
                assert_eq!(words[5], "factor");
                assert_eq!(words[7], "shapevol");
                masses.push(MassRow {
                    local: words[0].parse().expect("local"),
                    hulls: words[2].parse().expect("hulls"),
                    volume_bits: hex64(&words[4]),
                    factor_bits: hex(&words[6]),
                    shapevol_bits: hex(&words[8]),
                    words,
                });
            }
        }
        assert_eq!(parts.len(), 2, "the recording places two parts");
        assert_eq!(masses.len(), 4, "two mass lines per part");
        on_physics(move || {
            for part in parts {
                let rows: Vec<&MassRow> = masses
                    .iter()
                    .filter(|row| row.local == part.local)
                    .collect();
                assert_eq!(
                    rows.len(),
                    2,
                    "{}: a mass line before and after",
                    part.local
                );
                assert_eq!(
                    rows[0].words, rows[1].words,
                    "{}: the weld changed the cook's identity",
                    part.local
                );
                let row = rows[0];
                let Part {
                    local,
                    kind,
                    begin,
                    hollow,
                    size,
                    profile_curve,
                    path_curve,
                    scale_x,
                    scale_y,
                } = part;
                if kind == "box" {
                    // The analytic fast path (JoltScene.cs 1231-1239): the
                    // uncut box is one convex hull, weighs no mass volume
                    // and carries the factor 1, and its shape volume is the
                    // box's own.
                    assert_eq!((begin, hollow), (0, 0), "{local}: the box is uncut");
                    assert_eq!(row.hulls, 1, "{local}: the box's hull count");
                    assert_eq!(
                        row.volume_bits, 0,
                        "{local}: the fast path weighs no volume"
                    );
                    // SAFETY: the owner thread runs this cook and owns the
                    // shape it returns; nothing borrows it until the destroy
                    // below, and no body holds it yet.
                    let (shape, _) =
                        unsafe { super::super::cook_analytic(crate::AnalyticKind::Box, size) }
                            .expect("the analytic cook gives a shape");
                    // SAFETY: the cook's own reference, read here on the
                    // owner thread before the destroy below.
                    let factor = unsafe { super::super::mass_factor(shape, 0.0) };
                    assert_eq!(factor.to_bits(), row.factor_bits, "{local}: factor bits");
                    // SAFETY: as above; the volume read takes no reference.
                    let volume = unsafe { oxijolt_sys::JPH_Shape_GetVolume(shape) };
                    assert_eq!(
                        volume.to_bits(),
                        row.shapevol_bits,
                        "{local}: shapevol bits"
                    );
                    // SAFETY: this wrapper owns the one native reference the
                    // cook returned; the owner thread destroys it here.
                    unsafe { JPH_Shape_Destroy(shape) };
                } else {
                    assert_eq!(kind, "cut-box", "{local}: the only other part");
                    assert_eq!((begin, hollow), (9375, 0), "{local}: the Q191 wedge");
                    let profile = super::super::ProfilePrim {
                        profile_begin: begin,
                        profile_end: 0,
                        path_begin: 0,
                        path_end: 0,
                        profile_curve,
                        path_curve,
                        profile_hollow: hollow,
                        path_scale_x: scale_x,
                        path_scale_y: scale_y,
                        path_shear_x: 0,
                        path_shear_y: 0,
                        path_twist: 0,
                        path_twist_begin: 0,
                        path_taper_x: 0,
                        path_taper_y: 0,
                        path_skew: 0,
                        path_radius_offset: 0,
                        path_revolutions: 0,
                        size,
                    };
                    let (shape, mass, _hulls, _kind) =
                        cook_profile(&profile, ProfileCook::Cells).expect("the cells cook");
                    assert_eq!(
                        mass.map(f64::to_bits).unwrap_or(0),
                        row.volume_bits,
                        "{local}: _massVolume bits"
                    );
                    // SAFETY: the cook's own reference, read here on the
                    // owner thread before the destroy below.
                    let factor = unsafe { super::super::mass_factor(shape, mass.unwrap_or(0.0)) };
                    assert_eq!(factor.to_bits(), row.factor_bits, "{local}: factor bits");
                    // The winning candidate's cell count, as the shared
                    // basis carries it (JoltScene.cs 1425-1431).
                    let unit = profile_rings(&profile, [1.0; 3]).expect("unit rings");
                    let build = accept(&unit, volume(&unit));
                    assert!(build.success, "{local}: unit build failed");
                    assert_eq!(
                        build.winner.expect("unit winner").cells.len(),
                        row.hulls,
                        "{local}: hull count"
                    );
                    // SAFETY: as above; the volume read takes no reference.
                    let shape_volume = unsafe { oxijolt_sys::JPH_Shape_GetVolume(shape) };
                    assert_eq!(
                        shape_volume.to_bits(),
                        row.shapevol_bits,
                        "{local}: shapevol bits"
                    );
                    // SAFETY: this wrapper owns the one native reference the
                    // cook returned; the owner thread destroys it here.
                    unsafe { JPH_Shape_Destroy(shape) };
                }
            }
        });
    }

    /// Q143: the gate the weld's private re-cook reads, on the recorded part's
    /// own cooked shape — `OwnDensityMargin` and `NeedsOwnDensity`
    /// (`JoltPrim.cs` 382-385) and `MakeShapePrivate` (389-397).
    ///
    /// No recording reaches the arm, and this test says why. The gate turns on
    /// the part's `_massFactor`, its real volume over its cells', and the cells
    /// stand in for the solid to within `MESH_OVER_CELLS_TOLERANCE`
    /// (`JoltScene.cs` 1934-1948), so every part in `fixtures/jolt-record`
    /// weighs its cells' volume: the eight `mass` lines across all of them
    /// carry the factor `3F800000` and `3F800001`, and this row's 2 m cut
    /// child — the one part whose shape the weld has to replace, because a
    /// scaled record takes no density — carries `3F800000` too. The recorded
    /// child therefore answers `NeedsOwnDensity` false and its `MayShareShape`
    /// (378-380) turns on the density comparison alone, which is why dropping
    /// the root's re-cook or the child's leaves the replay green: the arm
    /// cannot be reached from the scene the recording describes.
    ///
    /// So this reads the gate itself, on the shape the production cells cook
    /// leaves that part — the scaled record over the unit cells, a decorated
    /// type, the one shape the pin's `IsSharedShape` (`JoltScene.cs`
    /// 1842-1846) gives back and re-cooks — with the recorded weight and then
    /// with weights either side of the margin. It checks the re-cook against
    /// the identity the recording says it keeps: the same hulls, the same real
    /// volume, the same factor and the same weight
    /// (`LinksetCellsOracle.cs` 295-296, and the fixture's two `mass 7602`
    /// lines are the one line), and that a part which may share comes back the
    /// shape it has. The one-metre leg is the same part at the unit size, the
    /// basis `CookPrimCellsShared` registers (`prim-cells.txt` 7501 records it
    /// as two hulls); its cells compound is already the part's own, so the
    /// guard that reads the type leaves it alone however the weight stands.
    #[test]
    fn the_welds_recook_gate_reads_its_margin_on_the_recorded_part() {
        let _hold = hold_cooks();
        /// One `mass` line's four measured fields, as their bits.
        #[derive(Clone, Copy, Debug, PartialEq)]
        struct MassBits {
            hulls: usize,
            volume_bits: u64,
            factor_bits: u32,
            shapevol_bits: u32,
        }
        /// The recorded cut child's placement and its two identical mass lines.
        #[derive(Clone, Copy)]
        struct Recorded {
            size: [f32; 3],
            begin: u16,
            hollow: u16,
            profile_curve: u8,
            path_curve: u8,
            scale_x: u8,
            scale_y: u8,
            hulls: usize,
            volume_bits: u64,
            factor_bits: u32,
            shapevol_bits: u32,
        }
        let recorded = {
            let mut local = 0u32;
            let mut size = [0.0f32; 3];
            let mut begin = 0u16;
            let mut hollow = 0u16;
            let mut profile_curve = 0u8;
            let mut path_curve = 0u8;
            let mut scale_x = 0u8;
            let mut scale_y = 0u8;
            let mut saw_shape = false;
            // The child's own `mass` lines, so the root's are not read as
            // theirs: the recording writes the pair after both placements.
            let mut masses: Vec<MassBits> = Vec::new();
            for line in LINKSET_CELLS.lines() {
                if let Some(rest) = line.strip_prefix("shape ") {
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    let at = |name: &str| words.iter().position(|w| *w == name).expect(name) + 1;
                    if words[at("kind")] != "cut-box" {
                        continue;
                    }
                    assert!(!saw_shape, "the recording places one cut child");
                    saw_shape = true;
                    local = words[0].parse().expect("local");
                    size = [
                        f32::from_bits(hex(words[at("size")])),
                        f32::from_bits(hex(words[at("size") + 1])),
                        f32::from_bits(hex(words[at("size") + 2])),
                    ];
                    begin = words[at("begin")].parse().expect("begin");
                    hollow = words[at("hollow")].parse().expect("hollow");
                    profile_curve = words[at("profile")].parse().expect("profile");
                    path_curve = words[at("path")].parse().expect("path");
                    scale_x = words[at("scale")].parse().expect("scale x");
                    scale_y = words[at("scale") + 1].parse().expect("scale y");
                } else if let Some(rest) = line.strip_prefix("mass ") {
                    // mass <local> hulls <n> volume <d16> factor <f8> shapevol <f8> kind ...
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    if words[0].parse::<u32>().expect("local") != local {
                        continue;
                    }
                    masses.push(MassBits {
                        hulls: words[2].parse().expect("hulls"),
                        volume_bits: hex64(words[4]),
                        factor_bits: hex(words[6]),
                        shapevol_bits: hex(words[8]),
                    });
                }
            }
            assert!(saw_shape, "the recording places a cut child");
            assert_eq!(masses.len(), 2, "a mass line before and after");
            assert_eq!(masses[0], masses[1], "the weld kept its identity");
            Recorded {
                size,
                begin,
                hollow,
                profile_curve,
                path_curve,
                scale_x,
                scale_y,
                hulls: masses[0].hulls,
                volume_bits: masses[0].volume_bits,
                factor_bits: masses[0].factor_bits,
                shapevol_bits: masses[0].shapevol_bits,
            }
        };
        assert_eq!((recorded.begin, recorded.hollow), (9375, 0));
        assert_eq!(recorded.hulls, 2, "the Q191 wedge splits into two cells");
        assert_eq!(
            recorded.size,
            [2.0, 2.0, 2.0],
            "twice the root on every side"
        );
        on_physics(move || {
            let profile = super::super::ProfilePrim {
                profile_begin: recorded.begin,
                profile_end: 0,
                path_begin: 0,
                path_end: 0,
                profile_curve: recorded.profile_curve,
                path_curve: recorded.path_curve,
                profile_hollow: recorded.hollow,
                path_scale_x: recorded.scale_x,
                path_scale_y: recorded.scale_y,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_skew: 0,
                path_radius_offset: 0,
                path_revolutions: 0,
                size: recorded.size,
            };
            // The production cells cook at the recorded size. The shared path
            // leaves a part whose sides are at least `MesherMinSide` the unit
            // cells scaled to it (`CookPrimCellsShared`, `JoltScene.cs`
            // 1418-1431), and two metres is one of those.
            let (shape, mass, _hulls, _kind) =
                cook_profile(&profile, ProfileCook::Cells).expect("the cells cook");
            let mass = mass.expect("the recorded part weighs a volume");
            assert_eq!(mass.to_bits(), recorded.volume_bits, "_massVolume bits");
            // SAFETY:
            // Ownership: this wrapper owns the one native reference the cook
            // returned and nothing else holds it; the re-cook far below is its
            // one destroy.
            // Lifetime: the owner thread runs this, `shape` outlives the read,
            // and no body holds it yet.
            // Threading: the physics thread this runs on owns the shapes it
            // cooks and no step runs against them here.
            // Bounds: the type read takes no reference and no index.
            let cooked_type = unsafe { oxijolt_sys::JPH_Shape_GetType(shape) };
            assert_eq!(
                cooked_type,
                oxijolt_sys::JPH_ShapeType_Decorated,
                "the shared cook left the scaled record the weld may not keep"
            );
            // SAFETY: as above; the volume read takes no reference and no
            // index, and returns a stack local Jolt fills before it returns.
            let cooked_volume = unsafe { oxijolt_sys::JPH_Shape_GetVolume(shape) };
            assert_eq!(
                cooked_volume.to_bits(),
                recorded.shapevol_bits,
                "shapevol bits"
            );
            // The pin's own literal (`JoltPrim.cs` 381: `OwnDensityMargin =
            // 0.02f`), so a ported margin that drifts from it is red here and
            // not only in the two legs below.
            assert_eq!(
                super::super::OWN_DENSITY_MARGIN.to_bits(),
                0.02f32.to_bits(),
                "the pin's OwnDensityMargin"
            );
            // The recorded part does not need a density of its own: its cells
            // stand in for its solid, which is the whole reason no recording
            // reaches the arm.
            // SAFETY:
            // Ownership: this wrapper owns the one reference the cook returned;
            // neither read takes one or frees one.
            // Lifetime: `shape` is live until the re-cook below destroys it and
            // outlives both calls.
            // Threading: the physics thread owns these shapes and no step runs
            // against them here.
            // Bounds: the factor is the shape's own volume against a `double`
            // the cook returned; no index and no length.
            let factor = unsafe { super::super::mass_factor(shape, mass) };
            assert_eq!(factor.to_bits(), recorded.factor_bits, "factor bits");
            // SAFETY: as above; `NeedsOwnDensity` (382-385) is that reading
            // against the margin.
            let recorded_needs = unsafe { super::super::needs_own_density(shape, mass) };
            assert!(
                !recorded_needs,
                "the recorded child weighs its cells' volume"
            );
            // Either side of the margin, on the one shape and the one set of
            // cells: half of it in is the same place in the linkset's compound,
            // one and a half times it out is a part that needs hulls of its own
            // for its density to land on.
            let inside = mass * f64::from(1.0 + super::super::OWN_DENSITY_MARGIN * 0.5);
            let outside = mass * f64::from(1.0 + super::super::OWN_DENSITY_MARGIN * 1.5);
            // SAFETY: as above; both weigh the shape's own volume against a
            // `double` this scope computed from the cook's, taking no
            // reference.
            let inside_needs = unsafe { super::super::needs_own_density(shape, inside) };
            assert!(
                !inside_needs,
                "inside the margin the part keeps the shared shape"
            );
            // SAFETY: as above.
            let outside_needs = unsafe { super::super::needs_own_density(shape, outside) };
            assert!(
                outside_needs,
                "outside the margin the part needs a density of its own"
            );
            // A part that may share comes back the shape it has, untouched:
            // `MakeShapePrivate` returns at 390-391 before it cooks, so nothing
            // is destroyed and the record's second shape is still the part's.
            // SAFETY:
            // Ownership: the guard returns before any destroy, so this scope
            // still owns the one reference `shape` holds and the call takes no
            // second one.
            // Lifetime: `shape`, `mass` and `profile` all outlive the call and
            // the tuple it returns is copied scalars and the pointer back.
            // Threading: the physics thread holds these shapes and no step,
            // weld or destroy runs against them here.
            // Bounds: the cook is not reached on this leg; on the legs below it
            // bounds the cells by `MAX_CELLS` and every point by the ring
            // generator, and the size is the recorded one, finite and positive.
            let (shared, shared_mass, shared_scaled) = unsafe {
                super::super::make_shape_private(
                    shape,
                    mass,
                    /* scaled_base = */ true,
                    /* may_share = */ true,
                    Some(&profile),
                )
            };
            assert!(
                std::ptr::eq(shared, shape),
                "a part that may share keeps the shape it has"
            );
            assert_eq!(shared_mass.to_bits(), mass.to_bits(), "and its weight");
            assert!(shared_scaled, "and keeps the record's second shape");
            // A part that may not share takes cells of its own at its own size
            // (`CookPrimCellsCopy`, `JoltScene.cs` 1463-1495), and the
            // recording says the re-cook keeps the cook's identity.
            // SAFETY:
            // Ownership: the re-cook destroys the record `shape` held exactly
            // once, after the new compound exists, and the compound takes its
            // own reference to each hull it is built from, so `own` is the one
            // live shape this scope owns afterwards and `shape` is not read
            // again.
            // Lifetime: `shape`, `profile` and the size live until `Drop`; the
            // tuple the call returns is a pointer and two copied scalars.
            // Threading: the physics thread holds `system_lock` in production
            // and owns these shapes; no step, weld or destroy runs against them
            // here, and no body holds either.
            // Bounds: the cells are bounded by `MAX_CELLS`, every point by the
            // ring generator, and the size is the recorded one — finite and
            // positive, which `cook_cells_copy` checks before it cooks.
            let (own, own_mass, own_scaled) = unsafe {
                super::super::make_shape_private(
                    shape,
                    outside,
                    /* scaled_base = */ true,
                    /* may_share = */ false,
                    Some(&profile),
                )
            };
            assert!(
                !std::ptr::eq(own, shape),
                "the re-cook replaced the scaled record"
            );
            // SAFETY:
            // Ownership: `own` is the one reference the re-cook returned; the
            // record it replaced was destroyed inside the call, and nothing
            // else points at either.
            // Lifetime: the owner thread owns it until the destroy below, and
            // the out values are stack locals Jolt fills before the call
            // returns.
            // Threading: the physics thread owns these shapes and no step runs
            // against them here.
            // Bounds: the type and volume reads take no reference and no index;
            // the sub-shape count is the compound's own, bounded by
            // `MAX_CELLS`, and the cast is the shape's true type once the type
            // read has said it is a compound.
            let own_type = unsafe { oxijolt_sys::JPH_Shape_GetType(own) };
            // SAFETY: as above; the volume read takes no reference and no
            // index.
            let own_volume = unsafe { oxijolt_sys::JPH_Shape_GetVolume(own) };
            // SAFETY: as above; the count is the compound's own, bounded by
            // `MAX_CELLS`, and the cast is the shape's true type once `own_type`
            // has said it is a compound.
            let own_hulls =
                unsafe { oxijolt_sys::JPH_CompoundShape_GetNumSubShapes(own.cast()) } as usize;
            assert_eq!(
                own_type,
                oxijolt_sys::JPH_ShapeType_Compound,
                "the cells copy is a compound of hulls, not a record"
            );
            assert_eq!(
                own_volume.to_bits(),
                recorded.shapevol_bits,
                "the re-cook keeps the cells' volume"
            );
            assert_eq!(
                own_hulls, recorded.hulls,
                "the re-cook keeps the hull count"
            );
            assert_eq!(
                own_mass.to_bits(),
                recorded.volume_bits,
                "the re-cook keeps the part's weight"
            );
            assert!(!own_scaled, "a cells compound is one live shape");
            // SAFETY: as above; the factor is the re-cook's own reading of the
            // shape it left, as `CookOwnShape` gives the pin's, and takes no
            // reference.
            let own_factor = unsafe { super::super::mass_factor(own, own_mass) };
            assert_eq!(
                own_factor.to_bits(),
                recorded.factor_bits,
                "the re-cook keeps the factor"
            );
            // SAFETY: this scope owns the one reference the re-cook returned,
            // and the record it replaced was destroyed inside the call; the
            // owner thread destroys it here and no body holds it.
            unsafe { JPH_Shape_Destroy(own) };
            // The unit-size leg: the same part at the size the basis is cooked
            // at. Its cells compound is not a record, so the guard that reads
            // the type leaves it alone however the weight stands — a density
            // write on it is what the pin's hull-list path does anyway.
            let unit_profile = super::super::ProfilePrim {
                size: [1.0; 3],
                ..profile
            };
            let (unit, unit_mass, _hulls, _kind) =
                cook_profile(&unit_profile, ProfileCook::Cells).expect("the unit cells cook");
            // SAFETY:
            // Ownership: this wrapper owns the one reference the cook returned
            // and nothing else holds it; the guard below does not reach a cook
            // and the destroy at the end is its one destroy.
            // Lifetime: the owner thread owns it until that destroy, and the
            // read fills a stack local.
            // Threading: the physics thread owns these shapes and no step runs
            // against them here; no body holds it.
            // Bounds: the type read takes no reference and no index.
            let unit_type = unsafe { oxijolt_sys::JPH_Shape_GetType(unit) };
            assert_ne!(
                unit_type,
                oxijolt_sys::JPH_ShapeType_Decorated,
                "one metre is the basis, which no scale wraps"
            );
            // The weight is eight times the part's own, so its factor is far
            // outside the margin and the guard that answers is the type's, not
            // the weight's.
            let unit_weight = unit_mass.unwrap_or(0.0);
            // SAFETY:
            // Ownership: the type guard returns before any cook or destroy, so
            // this scope still owns the one reference `unit` holds and the call
            // takes no second one.
            // Lifetime: `unit` and `unit_profile` outlive the call, which
            // returns the pointer back and two copied scalars.
            // Threading: as above; the physics thread owns the shape and no
            // step or destroy runs against it here.
            // Bounds: as above; the cook is not reached on this leg.
            let (kept, kept_mass, kept_scaled) = unsafe {
                super::super::make_shape_private(
                    unit,
                    unit_weight * 8.0,
                    /* scaled_base = */ false,
                    /* may_share = */ false,
                    Some(&unit_profile),
                )
            };
            assert!(
                std::ptr::eq(kept, unit),
                "a part whose shape is not a record keeps it"
            );
            assert!(
                !kept_scaled,
                "and still costs the one live shape its cook gave"
            );
            assert_eq!(
                kept_mass.to_bits(),
                (unit_weight * 8.0).to_bits(),
                "and keeps the weight the guard handed it"
            );
            // SAFETY: this scope owns the one reference the cook returned; the
            // owner thread destroys it here.
            unsafe { JPH_Shape_Destroy(unit) };
        });
    }

    /// Q192 (P3.72): the refused one-cell winners and the fallback hulls
    /// after them, through the scene's own cook. Each recorded part's unit
    /// rings win the cells `Build` recorded — one cell for the prism, the
    /// path-scaled box and the sheared box, two for the cut box — and
    /// [`physical`] refuses the one-cell set exactly as `CookPrimCells` does
    /// (`JoltScene.cs` 1907–1908), while the cut box cooks its cells and
    /// weighs its mesh's signed volume. Then [`cook_profile`]'s cells arm:
    /// the three fallback parts fall to its one hull of the mesher's points
    /// and weigh nothing (`_massVolume` 0, factor 1), the cut box keeps its
    /// cells compound. The cooked shape's own volume bits are the recording's
    /// — the fallback hull's geometry is the mesher's, not a box's and not a
    /// triangle mesh's — and its joltc subtype is the hull the fallback made,
    /// or the compound the cells cooked. The recorded point counts are not
    /// compared: the C# mesher welds the seam vertices away (six, eight,
    /// eight) while the Rust rings keep the exact duplicates (eight, ten,
    /// ten), and a hull's volume, mass and rays do not see the difference —
    /// which is what the bits above and the ray test in `native` prove.
    #[test]
    fn the_refused_one_cell_wins_the_fallback_hull() {
        let _hold = hold_cooks();
        struct FallbackCase {
            local: u32,
            name: String,
            profile: super::super::ProfilePrim,
            cells: usize,
            hulls: usize,
            mass_volume_bits: u64,
            factor_bits: u32,
            kind: String,
            cook_volume_bits: u32,
        }
        let mut cases: Vec<FallbackCase> = Vec::new();
        for line in HULL_FALLBACK.lines() {
            if let Some(rest) = line.strip_prefix("shape ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let at = |name: &str| tokens.iter().position(|w| *w == name).expect(name) + 1;
                let u8_at = |name: &str| tokens[at(name)].parse().expect(name);
                let u16_at = |name: &str| tokens[at(name)].parse().expect(name);
                let i8_at = |name: &str| tokens[at(name)].parse().expect(name);
                let triple = |name: &str| {
                    [
                        f32::from_bits(hex(tokens[at(name)])),
                        f32::from_bits(hex(tokens[at(name) + 1])),
                        f32::from_bits(hex(tokens[at(name) + 2])),
                    ]
                };
                cases.push(FallbackCase {
                    local: tokens[0].parse().expect("local"),
                    name: tokens[at("kind")].to_owned(),
                    profile: super::super::ProfilePrim {
                        profile_begin: u16_at("begin"),
                        profile_end: u16_at("end"),
                        path_begin: u16_at("path_begin"),
                        path_end: u16_at("path_end"),
                        profile_curve: u8_at("profile"),
                        path_curve: u8_at("path"),
                        profile_hollow: u16_at("hollow"),
                        path_scale_x: u8_at("scale"),
                        path_scale_y: tokens[at("scale") + 1].parse().expect("scale y"),
                        path_shear_x: u8_at("shear"),
                        path_shear_y: tokens[at("shear") + 1].parse().expect("shear y"),
                        path_twist: i8_at("twist"),
                        path_twist_begin: tokens[at("twist") + 1].parse().expect("twist begin"),
                        path_taper_x: i8_at("taper"),
                        path_taper_y: tokens[at("taper") + 1].parse().expect("taper y"),
                        path_skew: i8_at("skew"),
                        path_radius_offset: i8_at("radius"),
                        path_revolutions: u8_at("rev"),
                        size: triple("size"),
                    },
                    cells: 0,
                    hulls: 0,
                    mass_volume_bits: 0,
                    factor_bits: 0,
                    kind: String::new(),
                    cook_volume_bits: 0,
                });
            } else if let Some(rest) = line.strip_prefix("build ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let local: u32 = tokens[0].parse().expect("local");
                let case = cases
                    .iter_mut()
                    .find(|case| case.local == local)
                    .expect("a shape line precedes the build");
                // The winning candidate's cells: the `cells` token after
                // `winner`, not the `cells_volume` that follows it.
                let winner = tokens.iter().position(|w| *w == "winner").expect("winner");
                case.cells = tokens[winner..]
                    .iter()
                    .position(|w| *w == "cells")
                    .map(|offset| tokens[winner + offset + 1].parse().expect("cells"))
                    .expect("the winning candidate carries its cells");
            } else if let Some(rest) = line.strip_prefix("mass ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let local: u32 = tokens[0].parse().expect("local");
                let case = cases
                    .iter_mut()
                    .find(|case| case.local == local)
                    .expect("a shape line precedes the mass");
                assert_eq!(tokens[1], "hulls");
                assert_eq!(tokens[3], "volume");
                assert_eq!(tokens[5], "factor");
                assert_eq!(tokens[7], "kind");
                case.hulls = tokens[2].parse().expect("hulls");
                case.mass_volume_bits = hex64(tokens[4]);
                case.factor_bits = hex(tokens[6]);
                case.kind = tokens[8..].join(" ");
            } else if let Some(rest) = line.strip_prefix("cook ") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                let local: u32 = tokens[0].parse().expect("local");
                let case = cases
                    .iter_mut()
                    .find(|case| case.local == local)
                    .expect("a shape line precedes the cook");
                assert_eq!(tokens[1], "points");
                assert_eq!(tokens[3], "volume");
                assert_eq!(tokens[5], "mass");
                case.cook_volume_bits = hex(tokens[4]);
            }
        }
        assert_eq!(cases.len(), 4, "the recording has four parts");
        on_physics(move || {
            for case in cases {
                let unit = profile_rings(&case.profile, [1.0; 3]).expect("unit rings");
                let mesh = volume(&unit);
                let build = accept(&unit, mesh);
                assert!(
                    build.success,
                    "{}: Build failed with {}",
                    case.name, build.failure
                );
                assert_eq!(
                    build.winner.expect("winner").cells.len(),
                    case.cells,
                    "{}: the recorded winning cells",
                    case.name
                );
                let cooked = physical(&unit, mesh, signed_volume(&unit), case.profile.size);
                if case.cells > 1 {
                    let (_shape, cost) = cooked.expect("the cells cook");
                    assert_eq!(
                        cost.count as usize, case.cells,
                        "{}: the cost count",
                        case.name
                    );
                    assert_eq!(
                        cost.mass_volume.map(f64::to_bits),
                        Some(case.mass_volume_bits),
                        "{}: the weight is the signed mesh volume",
                        case.name
                    );
                } else {
                    assert!(
                        cooked.is_none(),
                        "{}: a one-cell winner is no cells cook",
                        case.name
                    );
                }
                let (shape, mass, _hulls, _kind) = cook_profile(&case.profile, ProfileCook::Cells)
                    .expect("the scene cook gives a shape");
                assert_eq!(
                    mass.map(f64::to_bits).unwrap_or(0),
                    case.mass_volume_bits,
                    "{}: _massVolume bits",
                    case.name
                );
                // SAFETY: the owner thread calls this on the cook's live
                // shape, which it owns and destroys below and no body holds
                // yet; the call takes no reference and no indices.
                let factor = unsafe { super::super::mass_factor(shape, mass.unwrap_or(0.0)) };
                assert_eq!(
                    factor.to_bits(),
                    case.factor_bits,
                    "{}: _massFactor bits",
                    case.name
                );
                // SAFETY: the shape is the owner's live cook, read as a
                // copied scalar; the call takes no reference and no indices.
                let shape_volume = unsafe { JPH_Shape_GetVolume(shape) };
                assert_eq!(
                    shape_volume.to_bits(),
                    case.cook_volume_bits,
                    "{}: the cooked shape's volume",
                    case.name
                );
                // SAFETY: as above — the subtype is the shape's own copied
                // field.
                let sub_type = unsafe { JPH_Shape_GetSubType(shape) };
                let want = if case.cells > 1 {
                    JPH_ShapeSubType_StaticCompound
                } else {
                    JPH_ShapeSubType_ConvexHull
                };
                assert_eq!(sub_type, want, "{}: the shape's subtype", case.name);
                let want_kind = if case.cells > 1 {
                    "hulls(prim x2)"
                } else {
                    "hull(mesher)"
                };
                assert_eq!(case.kind, want_kind, "{}: the recorded kind", case.name);
                assert_eq!(
                    case.hulls,
                    if case.cells > 1 { 2 } else { 1 },
                    "{}: the recorded hull count",
                    case.name
                );
                // SAFETY: this wrapper owns the one native reference the cook
                // returned and nothing else borrows it. The owner thread
                // destroys it here, before this test returns.
                unsafe { JPH_Shape_Destroy(shape) };
            }
        });
    }
}

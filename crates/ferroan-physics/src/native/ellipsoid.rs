// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported from JoltScene.cs (CookPrimShape, CookMeshShapeCore, CookPrimCellsShared),
// PrimHullCells.cs (Build, MeshVolume) and JoltPhysicsBackend.cs (CreateMeshShape,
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
/// other cook.
pub(super) fn cook_profile(
    prim: &super::ProfilePrim,
    cook: ProfileCook,
) -> Option<(*mut JPH_Shape, Option<f32>)> {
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
        ProfileCook::Mesh { two_sided } => {
            mesh(&points, &faces, two_sided).map(|shape| (shape, None))
        }
        ProfileCook::Hull => hull(&points).map(|shape| (shape, None)),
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
            physical(&unit, volume(&unit), scale)
                .map(|(shape, cost)| (shape, cost.mass_volume))
                .or_else(|| hull(&points).map(|shape| (shape, None)))
        }
    };
    shape.map(|(shape, mass_volume)| (shape.into_raw(), mass_volume))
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

fn physical(rings: &PrimRings, mesh_volume: f64, scale: [f32; 3]) -> Option<(Shape, ShapeCost)> {
    use crate::hull_cells::{build_candidates, fine_candidate, materialize_cells};
    let fine = fine_candidate(rings)?;
    let mut best = None;
    let mut error = f64::INFINITY;
    let mut count = 0;
    for candidate in build_candidates(rings) {
        let Some(cells) = materialize_cells(rings, &candidate) else {
            continue;
        };
        let Some(shape) = compound(&cells) else {
            continue;
        };
        // SAFETY: the owner thread reads one scalar from its live, owned compound.
        // There are no borrowed outputs or indices and the read takes no reference.
        let cells_volume = f64::from(unsafe { JPH_Shape_GetVolume(shape.0.as_ptr()) });
        if !(cells_volume > 0.0 && mesh_volume > 0.0) {
            continue;
        }
        let distance = (cells_volume / mesh_volume - 1.).abs();
        if distance < error - 1e-9 || ((distance - error).abs() <= 1e-9 && cells.len() < count) {
            count = cells.len();
            error = distance;
            best = Some((shape, cells_volume));
        }
        if candidate == fine {
            break;
        }
    }
    let (base, cells_volume) = best?;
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
    // An uncut sphere has a closed, consistently wound surface. Pin9 uses its
    // signed volume unless it exceeds the volume of the cooked cells.
    let sides = scale.into_iter().map(f64::from).product::<f64>();
    let mass_volume = (mesh_volume <= cells_volume * 1.005).then_some((mesh_volume * sides) as f32);
    Some((
        scaled,
        ShapeCost {
            count: count as u32,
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
            physical(&rings, volume(surface), scale).or_else(|| {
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

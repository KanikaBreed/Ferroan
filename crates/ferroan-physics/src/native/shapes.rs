// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported from JoltPhysicsBackend.cs (Dispose 1364-1372,
// CreateConvexHullShape 1743-1756, CreateMeshShape 1758-1790,
// CreateCompoundShape 1792-1834, CreateHullCompoundShape 1836-1864,
// AddShapeRef 1991-1995, ReleaseShape 1997-2014, RequireCooked
// 2016-2027, IsLive 2029-2031, RegisterShape 2047-2052,
// GetShapeVolume 2693-2701, HandleTable 5388-5486 and JoltShapeRecord
// 5517-5528), IPhysicsBackend.cs (ShapeId 64-76 and CompoundChild
// 236-243) and PrimHullCells.cs (CookCompound 445-473, the release
// order the cell tests follow), KanikaBreed/OpenSim-Tranquillity
// at 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The shape table and the backend's cook methods:
//! [`ShapeStore::create_convex_hull_shape`], [`ShapeStore::create_mesh_shape`],
//! [`ShapeStore::create_compound_shape`] (the compound a linkset builds),
//! [`ShapeStore::create_hull_compound_shape`] and
//! [`ShapeStore::get_shape_volume`], with `AddShapeRef` and
//! `ReleaseShape`'s reference count (P3.3e, Q391). The region scene will
//! wire them into prim placement in the cook rows (P3.71, Q134, Q142); this
//! module ports them and proves the cooked shapes — volume bits, registry
//! state and the native sub-shape readback of every compound's children —
//! against `fixtures/jolt-record/hull-cells.txt`.
//!
//! Pin9 cooks without the step's lock and locks only its table
//! (`JoltScene.cs` 1875-1878: the native hull builds take no lock the step
//! holds, and `GetShapeVolume` is a read that waits for the step). Ferroan
//! keeps every Jolt call on the physics thread (D6), so the table and the
//! cooks share that one thread and need no lock of their own.
//! [`ShapeStore::new`] checks the thread, and the value holds raw pointers,
//! so it is neither `Send` nor `Sync`.
//!
//! `HandleTable` (5388-5486) packs a generation into the high 8 bits of a
//! 24-bit slot index; generation 0 is reserved so a zeroed handle is never
//! valid, and a removed slot's generation bumps (255 wraps to 1). The
//! record's `InnerShape` and `BaseShape` belong to the heightfield wrapper
//! and `CreateScaledShape`, which no method here cooks; they stay with
//! those rows, as does the table's `Clear` and `TakeAll`, which the scene
//! teardown rows use. C# `CreateMeshShape` reads `_settings.TwoSidedMeshes`
//! (1777); the store holds no settings, so the flag is a parameter.

use std::collections::VecDeque;
use std::ptr::NonNull;

use ferroan_diag::{
    Kind, MAX_LINKSET_PRIMS, PHYSICS_ASSET_HULL_LIMIT, PHYSICS_MESH_POINTS, PHYSICS_PRIM_POINTS,
    PHYSICS_SHAPE_SLOTS, REGION_LINKSET_PRIMS, refuse,
};
use oxijolt_sys::{
    JPH_CompoundShapeSettings_AddShape2, JPH_ConvexHullShapeSettings_Create,
    JPH_ConvexHullShapeSettings_CreateShape, JPH_IndexedTriangle, JPH_MeshShapeSettings_Create2,
    JPH_MeshShapeSettings_CreateShape, JPH_Shape, JPH_Shape_Destroy, JPH_Shape_GetType,
    JPH_Shape_GetVolume, JPH_ShapeSettings_Destroy, JPH_ShapeType_Convex,
    JPH_StaticCompoundShape_Create, JPH_StaticCompoundShapeSettings_Create,
};

use super::{NativeError, ensure_foundation, quat_of, vec3_of};
use crate::cook_select::ASSET_HULL_LIMIT;
use crate::mesh::MESH_POINTS;
use crate::prim_rings::PRIM_POINTS;

/// `DefaultConvexRadius` (`JoltPhysicsBackend.cs` 718): the convex radius of
/// a cooked hull, the same 0.05 the profile cook in [`super::ellipsoid`]
/// passes.
const DEFAULT_CONVEX_RADIUS: f32 = 0.05;

/// `HandleTable.IndexBits` (5390): the low bits of a handle are the slot.
const INDEX_BITS: u32 = 24;
const INDEX_MASK: u32 = (1 << INDEX_BITS) - 1;
/// `HandleTable._slots` starts at 1024 and doubles (5394, 5414-5419).
const INITIAL_SLOTS: usize = 1024;
/// The 24-bit handle format names at most `1 << INDEX_BITS` distinct slots.
/// C# doubles past that with no check (5423); a slot at or past the field
/// would overlap the generation bits of a handle, so the table refuses the
/// next registration at the cap and reports `physics.shape-slots`.
const MAX_SLOTS: usize = 1 << INDEX_BITS;

/// Test-only: the number of `JPH_Shape_Destroy` calls this module has made.
/// joltc exposes no shape reference count to read back, so the call itself
/// is the observable: a test reads this before and after the release, the
/// refusal or the drain whose give-up it asserts, and the count proves the
/// reference was given up exactly once. Production builds carry no counter.
/// Each site's count line sits above the block's SAFETY comment: clippy's
/// undocumented-unsafe-blocks reads the source line directly before the
/// `unsafe` in both builds, so a line between the comment and the block —
/// even a `#[cfg(test)]` one stripped from production — fails the lint.
#[cfg(test)]
static DESTROYS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `ShapeId` (`IPhysicsBackend.cs` 64-76): an opaque handle into the shape
/// table. `Invalid` is zero and never live.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ShapeId(u32);

impl ShapeId {
    /// `ShapeId.Invalid`.
    pub const INVALID: Self = Self(0);

    /// `ShapeId.IsValid`.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.0 != 0
    }
}

/// `CompoundChild` (`IPhysicsBackend.cs` 236-243): one child of a compound
/// shape, in parent-local space. The user data is copied into contact
/// reports so a linkset hit knows which prim.
#[derive(Clone, Copy, Debug)]
pub struct CompoundChild {
    /// The child's registered shape.
    pub shape: ShapeId,
    /// The child's position in the parent's frame.
    pub position: [f32; 3],
    /// The child's rotation in the parent's frame.
    pub orientation: [f32; 4],
    /// The child's local id, reported with a hit on it.
    pub user_data: u32,
}

/// `JoltShapeRecord` (5517-5528) for the five cook methods. One native
/// reference per record: the store's, dropped by `ReleaseShape` at a count
/// of zero or less. A body or a compound that `Create`d with the shape holds
/// its own native reference, so the native survives the store's release
/// (2003-2006).
struct ShapeRecord {
    /// The registered native shape. Live for as long as the record is in
    /// the table: a failed cook is never registered (`RequireCooked`
    /// 2016-2027, `IsLive` 2029-2031).
    shape: NonNull<JPH_Shape>,
    /// `RefCount`: the creator's reference is 1 (`RegisterShape`
    /// 2047-2052).
    ref_count: i32,
    /// `IsWrapper`: a compound over other shapes (1829, 1860). This row's
    /// tests check it; no production reader yet.
    #[cfg_attr(not(test), allow(dead_code))]
    is_wrapper: bool,
    /// `CompoundChildUserData`: the ordered child user data of a
    /// `StaticCompound`, in child order (1807, 1818, 1830). This row's tests
    /// check it. The dispatch row that names a contact report's struck part
    /// (C# `ResolveStruckPart`, 1677-1678, through `ResolveChildUserData`,
    /// 2273-2284) reads it; Q392's contact row closes on the report's point,
    /// normal, relative speed and impulse estimate only, and the ray row
    /// resolves a struck child through the law's parts table instead.
    #[cfg_attr(not(test), allow(dead_code))]
    child_user_data: Option<Vec<u32>>,
    /// `CompoundIndexBits` (1821-1823, 1831): the smallest `b` with
    /// `(1 << b) >= childCount`. C# keeps it an `int`; the formula never
    /// goes negative, so it is stored unsigned. This row's tests check it;
    /// `ResolveChildUserData`'s mask (2280-2283) is its reader, which the
    /// dispatch row above carries.
    #[cfg_attr(not(test), allow(dead_code))]
    index_bits: u32,
    /// `HullHandles` (1844, 1853, 1861): the native hulls of a hull
    /// compound, for `SetShapeDensity`. They stay live while the compound
    /// holds its own reference to each; the density row reads them, and this
    /// row's tests check the count and the order.
    #[cfg_attr(not(test), allow(dead_code))]
    hull_handles: Option<Vec<NonNull<JPH_Shape>>>,
}

/// The shape table (`HandleTable<JoltShapeRecord>`, 5388-5486) and the five
/// cook methods that register into it.
///
/// C# locks the table only (`_gate`) and cooks without the step's lock.
/// Ferroan confines the whole table to the physics thread: every method runs
/// there (D6), between steps or inside one on that thread, and no lock is
/// taken. The table grows by doubling like C#'s. The cooks bound their
/// input counts before any allocation, at the caps their producers already
/// enforce and report: a hull's points stop at `physics.prim-points`
/// (65,536), a mesh's vertices and triangles at `physics.mesh-points`
/// (65,536 counted together), a linkset compound's children at
/// `region.linkset-prims` (10,000, D42) and a hull compound's hulls at
/// `physics.asset-hull-limit` (256). When the scene wires these methods,
/// the point and index counts arrive from the mesher and the asset hull
/// list, and the cell count from `physics.prim-cells`; the cook bounds are
/// the outer bound a caller past any of those meets. The table itself
/// stops at the 24-bit handle format: the next registration at
/// `physics.shape-slots` (16,777,216 slots) is refused and reported,
/// destroys the shape it just cooked and keeps every existing handle
/// valid. C# doubles past the cap with no check (`JoltPhysicsBackend.cs`
/// 5423); a slot at or past the field would overlap the generation bits.
///
/// Dropping the store drains the table and gives up the store's one
/// reference on every live record, as `Dispose` does
/// (`JoltPhysicsBackend.cs` 1364-1372): a cook followed by an early return
/// does not leak the shape, and a leaked compound does not keep its children
/// alive either. `release_shape` and the drain each relinquish a record's
/// reference exactly once, because a released record leaves the table.
pub struct ShapeStore {
    slots: Vec<Option<ShapeRecord>>,
    generations: Vec<u8>,
    free: VecDeque<usize>,
    high_water: usize,
    /// The slot the next registration is refused at: always [`MAX_SLOTS`]
    /// for a table [`ShapeStore::new`] opens. A test-only table may carry a
    /// smaller cap so the cap test reaches the refusal through the public
    /// cooks in a handful of registrations instead of `MAX_SLOTS` of them.
    max_slots: usize,
}

impl ShapeStore {
    /// Opens a table on the physics thread. `JPH_Init` runs once, as for
    /// [`super::PhysicsSystem`]. C# reaches the same state through
    /// `new JoltPhysicsBackend()` and `Initialize`; no setting changes a
    /// cook here.
    ///
    /// # Errors
    /// [`NativeError::OffThread`] away from the physics thread,
    /// [`NativeError::Init`] when `JPH_Init` fails.
    pub fn new() -> Result<Self, NativeError> {
        Self::open(INITIAL_SLOTS, MAX_SLOTS)
    }

    /// Test-only: opens a table whose arrays start at `initial_slots` and
    /// whose next-registration cap is `max_slots`, through the same open
    /// path [`ShapeStore::new`] takes. Production tables always carry
    /// [`MAX_SLOTS`]; only the cap test seeds a smaller table, so the
    /// doubling path, the last legal slot and the refusal are walked
    /// through the public cooks.
    ///
    /// # Errors
    /// [`NativeError::OffThread`] away from the physics thread,
    /// [`NativeError::Init`] when `JPH_Init` fails.
    #[cfg(test)]
    fn with_test_cap(initial_slots: usize, max_slots: usize) -> Result<Self, NativeError> {
        assert!(
            (1..=max_slots).contains(&initial_slots),
            "a seeded table names at least one slot and no more than its cap"
        );
        Self::open(initial_slots, max_slots)
    }

    fn open(initial_slots: usize, max_slots: usize) -> Result<Self, NativeError> {
        if !crate::thread::on_physics_thread() {
            return Err(NativeError::OffThread);
        }
        ensure_foundation()?;
        let mut slots: Vec<Option<ShapeRecord>> = Vec::with_capacity(initial_slots);
        slots.resize_with(initial_slots, || None);
        Ok(Self {
            slots,
            generations: vec![0; initial_slots],
            free: VecDeque::new(),
            high_water: 0,
            max_slots,
        })
    }

    /// `CreateConvexHullShape` (1743-1756): at least four points, every
    /// component finite, cooked with `DefaultConvexRadius`. A non-finite
    /// point never reaches the native hull builder (1747-1750).
    ///
    /// # Errors
    /// [`NativeError::Invalid`] for fewer than four points, a non-finite
    /// point or a list past `physics.prim-points` (65,536, the cap the
    /// mesher and the asset decoder already enforce), reported before the
    /// copy grows, as C#'s `ArgumentException`; [`NativeError::Cook`] when
    /// joltc returns no shape, which `RequireCooked` turns into the same
    /// exception; [`NativeError::ShapeTable`] when the table is at its slot
    /// cap. The cook itself refuses too few, coplanar, collinear or
    /// coincident points, or a point error above 4x tolerance (1753-1754).
    pub fn create_convex_hull_shape(
        &mut self,
        points: &[[f32; 3]],
    ) -> Result<ShapeId, NativeError> {
        // The points are one extrusion's output vertices or one decoded
        // asset's hull points; both producers stop at their caps before a
        // cook (`physics.prim-points`, `physics.mesh-points`), so the copy
        // is bounded before it grows.
        if points.len() > PRIM_POINTS {
            refuse(
                PHYSICS_PRIM_POINTS,
                Kind::Hard,
                PRIM_POINTS as u64,
                points.len() as u64,
                "physics.hull-cook",
            );
            return Err(NativeError::Invalid);
        }
        if points.len() < 4 {
            return Err(NativeError::Invalid);
        }
        if !points.iter().flatten().all(|value| value.is_finite()) {
            return Err(NativeError::Invalid);
        }
        let count = u32::try_from(points.len()).map_err(|_| NativeError::Invalid)?;
        let vertices: Vec<oxijolt_sys::JPH_Vec3> = points.iter().copied().map(vec3_of).collect();
        // SAFETY:
        // Ownership: the settings object is this block's one reference; it is
        // destroyed before the call returns and the cooked shape is handed
        // on as the store's one reference. A null from either create owns
        // nothing and is destroyed by nothing.
        // Lifetime: `vertices` is a local the settings copy out of while it
        // lives. The shape pointer outlives this block only through the
        // store.
        // Threading: the caller is the physics thread; joltc's cook takes no
        // lock the step holds (Pin9 cooks outside `_simLock`).
        // Bounds: `count` is the checked vector length, so it equals the
        // buffer; the radius is the constant above.
        let shape = unsafe {
            let settings = match NonNull::new(JPH_ConvexHullShapeSettings_Create(
                vertices.as_ptr(),
                count,
                DEFAULT_CONVEX_RADIUS,
            )) {
                Some(settings) => settings,
                None => return Err(NativeError::Cook),
            };
            let cooked = JPH_ConvexHullShapeSettings_CreateShape(settings.as_ptr());
            JPH_ShapeSettings_Destroy(settings.as_ptr().cast());
            NonNull::new(cooked.cast())
        };
        let Some(shape) = shape else {
            return Err(NativeError::Cook);
        };
        self.register(shape)
    }

    /// `CreateMeshShape` (1758-1790): the mesh is cooked as given and no
    /// cache is kept (1760-1761). The index count is a multiple of three,
    /// every vertex is finite and every index is inside the vertex list,
    /// because Sanitize's `IndexedTriangle::IsDegenerate` indexes the vertex
    /// list with no bounds check (1766-1767). Each triangle is followed by
    /// its reverse, the same corners in the opposite order, when
    /// `two_sided` (1775-1784).
    ///
    /// A mesh shape reports volume 0 (1762-1763): Jolt does not integrate
    /// triangle-soup volume.
    ///
    /// # Errors
    /// [`NativeError::Invalid`] for an index count past a triangle, a
    /// non-finite vertex, an index outside `[0, vertices.len())` or a mesh
    /// past `physics.mesh-points` (65,536 vertices and triangles counted
    /// together, the cap the decoder already enforces), reported before the
    /// lists grow, as C#'s `ArgumentException`; [`NativeError::Cook`] when
    /// joltc returns no shape, which includes an empty triangle list after
    /// Sanitize (1788); [`NativeError::ShapeTable`] when the table is at
    /// its slot cap.
    pub fn create_mesh_shape(
        &mut self,
        vertices: &[[f32; 3]],
        indices: &[i32],
        two_sided: bool,
    ) -> Result<ShapeId, NativeError> {
        if !indices.len().is_multiple_of(3) {
            return Err(NativeError::Invalid);
        }
        // A decoded asset counts its vertices and triangles together against
        // `physics.mesh-points` before the lists reach a cook (`mesh.rs`'s
        // budget). The bound is the asset's counts, not the two-sided copies
        // below, and it stops the index copy and the triangle list before
        // they grow.
        let Some(used) = vertices.len().checked_add(indices.len() / 3) else {
            refuse(
                PHYSICS_MESH_POINTS,
                Kind::Hard,
                MESH_POINTS as u64,
                u64::MAX,
                "physics.mesh-cook",
            );
            return Err(NativeError::Invalid);
        };
        if used > MESH_POINTS {
            refuse(
                PHYSICS_MESH_POINTS,
                Kind::Hard,
                MESH_POINTS as u64,
                used as u64,
                "physics.mesh-cook",
            );
            return Err(NativeError::Invalid);
        }
        if !vertices.iter().flatten().all(|value| value.is_finite()) {
            return Err(NativeError::Invalid);
        }
        let count = u32::try_from(vertices.len()).map_err(|_| NativeError::Invalid)?;
        // The C# order validates every index before the settings are built
        // (1771-1773). A negative index is outside the list, as C#'s
        // unsigned comparison reads it.
        let mut checked = Vec::with_capacity(indices.len());
        for &index in indices {
            let Ok(slot) = u32::try_from(index) else {
                return Err(NativeError::Invalid);
            };
            if slot >= count {
                return Err(NativeError::Invalid);
            }
            checked.push(slot);
        }
        let copies = if two_sided { 2 } else { 1 };
        let mut triangles: Vec<JPH_IndexedTriangle> =
            Vec::with_capacity(checked.len().div_ceil(3) * copies);
        // The count is a multiple of three, so each step's three indices
        // exist.
        for step in (0..checked.len()).step_by(3) {
            let (a, b, c) = (checked[step], checked[step + 1], checked[step + 2]);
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
        let vertex_list: Vec<oxijolt_sys::JPH_Vec3> =
            vertices.iter().copied().map(vec3_of).collect();
        let triangle_count = u32::try_from(triangles.len()).map_err(|_| NativeError::Invalid)?;
        // SAFETY:
        // Ownership: the settings object is this block's one reference; it is
        // destroyed before the call returns and the cooked shape is handed
        // on as the store's one reference. A null from either create owns
        // nothing.
        // Lifetime: `vertex_list` and `triangles` are locals the settings
        // copy out of while they live.
        // Threading: the caller is the physics thread; the cook takes no
        // lock the step holds.
        // Bounds: both counts are the checked buffer lengths. Every triangle
        // index was checked against `count` above, so Sanitize's unchecked
        // indexing stays inside the vertex list. Jolt sanitizes degenerate
        // triangles.
        let shape = unsafe {
            let settings = match NonNull::new(JPH_MeshShapeSettings_Create2(
                vertex_list.as_ptr(),
                count,
                triangles.as_ptr(),
                triangle_count,
            )) {
                Some(settings) => settings,
                None => return Err(NativeError::Cook),
            };
            let cooked = JPH_MeshShapeSettings_CreateShape(settings.as_ptr());
            JPH_ShapeSettings_Destroy(settings.as_ptr().cast());
            NonNull::new(cooked.cast())
        };
        let Some(shape) = shape else {
            return Err(NativeError::Cook);
        };
        self.register(shape)
    }

    /// `CreateCompoundShape` (1792-1834): the compound a linkset builds. A
    /// `StaticCompoundShape` access-violates with fewer than two sub-shapes,
    /// so the call is refused (1799-1805); a single member keeps its own
    /// shape. Every child must be a live registered shape (1813-1814).
    /// `Create` AddRefs each child, so a child native survives the compound
    /// after the caller releases the child's handle (1815-1816). The child
    /// user data is kept in order (1807, 1818) and the compound's own index
    /// bits are the smallest `b` with `(1 << b) >= childCount` (1821-1823).
    ///
    /// # Errors
    /// [`NativeError::Invalid`] for fewer than two children, a child that
    /// is not a live registered shape or a list past `region.linkset-prims`
    /// (10,000 prims in one linkset, D42), reported before the list grows,
    /// as C#'s `ArgumentException`; [`NativeError::Cook`] when joltc returns
    /// no shape; [`NativeError::ShapeTable`] when the table is at its slot
    /// cap.
    pub fn create_compound_shape(
        &mut self,
        children: &[CompoundChild],
    ) -> Result<ShapeId, NativeError> {
        if children.len() < 2 {
            return Err(NativeError::Invalid);
        }
        // A linkset holds at most 10,000 prims including the root
        // (`region.linkset-prims`, D42); the link path refuses past it
        // (`body_flags.rs`), so the child list is bounded before it grows.
        if children.len() > MAX_LINKSET_PRIMS as usize {
            refuse(
                REGION_LINKSET_PRIMS,
                Kind::Hard,
                MAX_LINKSET_PRIMS,
                children.len() as u64,
                "physics.linkset-cook",
            );
            return Err(NativeError::Invalid);
        }
        // C# checks each child as it adds it; a later refusal discards the
        // settings with everything added so far and registers nothing.
        // Resolving every child first is the same observable refusal.
        let mut natives = Vec::with_capacity(children.len());
        for child in children {
            natives.push(self.live_shape(child.shape)?);
        }
        // SAFETY:
        // Ownership: joltc returns one heap settings object this block owns;
        // it is destroyed before the call returns whatever the cook gives,
        // and the cooked compound is handed on as the store's one reference.
        // A null from either create owns nothing and is destroyed by
        // nothing. Each child's native is AddRef'd by the create, so the
        // children survive the store's later releases.
        // Lifetime: the positions, rotations and user data are stack values
        // the settings copy before the call returns. The child pointers come
        // from this store's live records and stay live through the create.
        // Threading: the caller is the physics thread; the cook takes no lock
        // the step holds.
        // Bounds: every child is a resolved live handle; there are at least
        // two of them, which `StaticCompoundShape` needs (1799-1805). The
        // settings call takes no buffer and no index.
        let compound = unsafe {
            let settings = match NonNull::new(JPH_StaticCompoundShapeSettings_Create()) {
                Some(settings) => settings,
                None => return Err(NativeError::Cook),
            };
            for (child, native) in children.iter().zip(&natives) {
                JPH_CompoundShapeSettings_AddShape2(
                    settings.as_ptr().cast(),
                    &vec3_of(child.position),
                    &quat_of(child.orientation),
                    native.as_ptr(),
                    child.user_data,
                );
            }
            let created = JPH_StaticCompoundShape_Create(settings.as_ptr());
            JPH_ShapeSettings_Destroy(settings.as_ptr().cast());
            NonNull::new(created.cast())
        };
        let Some(compound) = compound else {
            return Err(NativeError::Cook);
        };
        self.add(ShapeRecord {
            shape: compound,
            ref_count: 1,
            is_wrapper: true,
            child_user_data: Some(children.iter().map(|child| child.user_data).collect()),
            index_bits: compound_index_bits(children.len()),
            hull_handles: None,
        })
    }

    /// `CreateHullCompoundShape` (1836-1864): one shape made of convex hulls
    /// that already exist, each at the shape's origin with identity rotation
    /// and zero user data (1852) — how a mesh asset's hull list and a prim's
    /// cell compound are cooked (`PrimHullCells.CookCompound` 445-473). Fewer
    /// than two hulls access-violate and are refused (1838-1840). Every hull
    /// must be a live registered convex shape (1847-1850). `Create` AddRefs
    /// each hull, so it lives on in the compound after the caller releases
    /// its handle (1851); the record keeps the hull handles for
    /// `SetShapeDensity` (1861). A hit on any hull is a hit on the body: the
    /// record carries no child user data (1861).
    ///
    /// # Errors
    /// [`NativeError::Invalid`] for fewer than two hulls, a hull that is not
    /// a live registered shape, a hull whose native type is not convex or a
    /// list past `physics.asset-hull-limit` (256 hulls, the cap the asset
    /// path already enforces), reported before the list grows, as C#'s
    /// `ArgumentException`; [`NativeError::Cook`] when joltc returns no
    /// shape; [`NativeError::ShapeTable`] when the table is at its slot
    /// cap.
    pub fn create_hull_compound_shape(
        &mut self,
        hulls: &[ShapeId],
    ) -> Result<ShapeId, NativeError> {
        if hulls.len() < 2 {
            return Err(NativeError::Invalid);
        }
        // An asset hull list holds at most `ASSET_HULL_LIMIT` hulls
        // (`physics.asset-hull-limit`, the same value `cook_select.rs`
        // refuses the asset list at) and a prim's cells at most 64
        // (`physics.prim-cells`), so the hull list is bounded before it
        // grows.
        if hulls.len() > ASSET_HULL_LIMIT {
            refuse(
                PHYSICS_ASSET_HULL_LIMIT,
                Kind::Hard,
                ASSET_HULL_LIMIT as u64,
                hulls.len() as u64,
                "physics.hull-compound",
            );
            return Err(NativeError::Invalid);
        }
        let mut natives = Vec::with_capacity(hulls.len());
        for &hull in hulls {
            let native = self.live_shape(hull)?;
            // SAFETY:
            // Ownership: the type read takes no reference.
            // Lifetime: the pointer is this store's live record's shape.
            // Threading: the physics thread owns the store and no step runs
            // against this shape.
            // Bounds: the id was resolved through the table above.
            if unsafe { JPH_Shape_GetType(native.as_ptr()) } != JPH_ShapeType_Convex {
                return Err(NativeError::Invalid);
            }
            natives.push(native);
        }
        let origin = vec3_of([0.0; 3]);
        let identity = quat_of([0.0, 0.0, 0.0, 1.0]);
        // SAFETY:
        // Ownership: joltc returns one heap settings object this block owns;
        // it is destroyed before the call returns whatever the cook gives,
        // and the cooked compound is handed on as the store's one reference.
        // A null from either create owns nothing and is destroyed by
        // nothing. Each hull's native is AddRef'd by the create, so the hulls
        // survive the store's later releases; the `hull_handles` record field
        // points at those natives while the compound lives.
        // Lifetime: the origin, the identity rotation and the zero user data
        // are stack values the settings copy before the call returns.
        // Threading: the caller is the physics thread; the cook takes no lock
        // the step holds.
        // Bounds: every hull is a resolved live convex handle; there are at
        // least two of them, which `StaticCompoundShape` needs (1838-1840).
        // The settings call takes no buffer and no index.
        let compound = unsafe {
            let settings = match NonNull::new(JPH_StaticCompoundShapeSettings_Create()) {
                Some(settings) => settings,
                None => return Err(NativeError::Cook),
            };
            for native in &natives {
                JPH_CompoundShapeSettings_AddShape2(
                    settings.as_ptr().cast(),
                    &origin,
                    &identity,
                    native.as_ptr(),
                    0,
                );
            }
            let created = JPH_StaticCompoundShape_Create(settings.as_ptr());
            JPH_ShapeSettings_Destroy(settings.as_ptr().cast());
            NonNull::new(created.cast())
        };
        let Some(compound) = compound else {
            return Err(NativeError::Cook);
        };
        self.add(ShapeRecord {
            shape: compound,
            ref_count: 1,
            is_wrapper: true,
            child_user_data: None,
            index_bits: 0,
            hull_handles: Some(natives),
        })
    }

    /// `GetShapeVolume` (2693-2701): 0 for a disposed backend, a handle the
    /// table does not know, or a dead record; otherwise the native shape's
    /// volume. C# takes `_simLock` for the read; on the physics thread the
    /// read happens between steps or inside one on that thread, and the
    /// record cannot die under it.
    #[must_use]
    pub fn get_shape_volume(&self, shape: ShapeId) -> f32 {
        let Some(record) = self.try_get(shape) else {
            return 0.0;
        };
        // SAFETY:
        // Ownership: the read takes no reference.
        // Lifetime: the record is live in the table for the duration of the
        // call; nothing on this thread releases it inside the read.
        // Threading: the physics thread owns the store.
        // Bounds: the read is one scalar of the native shape.
        unsafe { JPH_Shape_GetVolume(record.shape.as_ptr()) }
    }

    /// `AddShapeRef` (1991-1995): one more caller reference on a live
    /// handle. A handle the table does not know is ignored. C# increments
    /// without a check; the count saturates, which no reachable count
    /// notices.
    pub fn add_shape_ref(&mut self, shape: ShapeId) {
        if let Some(record) = self.try_get_mut(shape) {
            record.ref_count = record.ref_count.saturating_add(1);
        }
    }

    /// `ReleaseShape` (1997-2014): one caller reference off. At a count of
    /// zero or less the native shape is destroyed — the store's one
    /// reference — and the handle removed, its generation bumped so a stale
    /// handle never resolves. A body or a compound holding its own native
    /// reference keeps the native alive; the store's destroy does not free
    /// it early (2003-2006).
    pub fn release_shape(&mut self, shape: ShapeId) {
        let Some(index) = self.index_of(shape) else {
            return;
        };
        let spent = {
            let Some(record) = self.slots[index].as_mut() else {
                return;
            };
            record.ref_count = record.ref_count.saturating_sub(1);
            record.ref_count <= 0
        };
        if !spent {
            return;
        }
        // The count reached zero: this is the one destroy of the store's
        // reference, and the entry leaves the table in the same step, as
        // C#'s `Dispose` plus `Remove` do under the table's gate.
        if let Some(record) = self.slots[index].take() {
            #[cfg(test)]
            DESTROYS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            // SAFETY:
            // Ownership: the record owned the one native reference this
            // store held; a compound or body that AddRef'd the native at
            // Create holds its own, so the native survives until they
            // release it. The hull handles of a hull compound die with it.
            // Lifetime: the pointer is not used again after this call, and
            // the entry is removed below, so no read can reach it.
            // Threading: the physics thread owns the store; no step runs
            // against a shape this release just gave up.
            // Bounds: the call takes that one pointer.
            unsafe { JPH_Shape_Destroy(record.shape.as_ptr()) }
        }
        self.remove_at(index);
    }

    /// `RegisterShape` (2047-2052): a freshly created shape, `RefCount` 1,
    /// the creator's reference, not a wrapper.
    ///
    /// # Errors
    /// [`NativeError::ShapeTable`] when the table is at its slot cap; the
    /// shape is destroyed there, its one reference given up exactly once.
    fn register(&mut self, shape: NonNull<JPH_Shape>) -> Result<ShapeId, NativeError> {
        self.add(ShapeRecord {
            shape,
            ref_count: 1,
            is_wrapper: false,
            child_user_data: None,
            index_bits: 0,
            hull_handles: None,
        })
    }

    /// The native shape of a live registered handle, or
    /// [`NativeError::Invalid`]. Every record in the table is live: a failed
    /// cook is never registered and a released record is removed, so the
    /// `IsLive` check (2029-2031) has nothing left to refuse here.
    fn live_shape(&self, shape: ShapeId) -> Result<NonNull<JPH_Shape>, NativeError> {
        self.try_get(shape)
            .map(|record| record.shape)
            .ok_or(NativeError::Invalid)
    }

    /// `HandleTable.Add` (5402-5424): a free slot when one exists, else the
    /// next slot, doubling the arrays at the end. Generation 0 is reserved
    /// so a zeroed handle is never valid (5421). C# packs the slot into 24
    /// bits with no check (5423); a slot at or past that field would
    /// overlap the generation bits of a handle, so the table refuses the
    /// next registration at the cap instead of growing past it. The refusal
    /// destroys the freshly cooked shape — the store's one reference, its
    /// one destroy — stores nothing and removes nothing, so every existing
    /// handle stays valid.
    ///
    /// # Errors
    /// [`NativeError::ShapeTable`] when the table holds every slot the
    /// 24-bit handle format can name and none is free.
    fn add(&mut self, record: ShapeRecord) -> Result<ShapeId, NativeError> {
        let slot = match self.free.pop_front() {
            Some(slot) => slot,
            None => {
                if self.high_water >= self.max_slots {
                    #[cfg(test)]
                    DESTROYS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    // SAFETY:
                    // Ownership: the record owns the store's one reference
                    // to the freshly cooked native shape; this call releases
                    // it exactly once. The record was never stored, so no
                    // read can reach it again and the drop drain does not
                    // see it.
                    // Lifetime: the pointer is not used again after this
                    // call.
                    // Threading: the physics thread owns the store; the
                    // store is neither `Send` nor `Sync`, so no other
                    // thread holds it.
                    // Bounds: the call takes that one pointer.
                    unsafe { JPH_Shape_Destroy(record.shape.as_ptr()) }
                    refuse(
                        PHYSICS_SHAPE_SLOTS,
                        Kind::Hard,
                        self.max_slots as u64,
                        self.max_slots as u64,
                        "physics.shape-table",
                    );
                    return Err(NativeError::ShapeTable);
                }
                if self.high_water == self.slots.len() {
                    self.slots.resize_with(self.slots.len() * 2, || None);
                    self.generations.resize(self.generations.len() * 2, 0);
                }
                let slot = self.high_water;
                self.high_water += 1;
                slot
            }
        };
        // The cap above keeps the slot below the 24-bit field, so it never
        // overlaps the generation bits of the handle.
        self.slots[slot] = Some(record);
        if self.generations[slot] == 0 {
            self.generations[slot] = 1;
        }
        let generation = u32::from(self.generations[slot]);
        Ok(ShapeId((generation << INDEX_BITS) | (slot as u32)))
    }

    /// `HandleTable.TryGet` (5426-5440): the generation must match and the
    /// slot must hold a record.
    fn try_get(&self, shape: ShapeId) -> Option<&ShapeRecord> {
        let index = self.index_of(shape)?;
        self.slots[index].as_ref()
    }

    fn try_get_mut(&mut self, shape: ShapeId) -> Option<&mut ShapeRecord> {
        let index = self.index_of(shape)?;
        self.slots[index].as_mut()
    }

    /// The slot a handle resolves to, or `None` for a zero generation, an
    /// out-of-range slot, a bumped generation or an empty slot (5426-5440).
    fn index_of(&self, shape: ShapeId) -> Option<usize> {
        let slot = shape.0 & INDEX_MASK;
        let generation = (shape.0 >> INDEX_BITS) as u8;
        if generation == 0 {
            return None;
        }
        let index = slot as usize;
        if index >= self.generations.len() || self.generations[index] != generation {
            return None;
        }
        self.slots[index].as_ref().map(|_| index)
    }

    /// `HandleTable.Remove` (5442-5458): the slot empties, its generation
    /// bumps (255 wraps to 1) and it joins the free list.
    fn remove_at(&mut self, index: usize) {
        self.slots[index] = None;
        self.generations[index] = if self.generations[index] == 255 {
            1
        } else {
            self.generations[index] + 1
        };
        self.free.push_back(index);
    }
}

impl Drop for ShapeStore {
    /// `Dispose` empties the shape table and disposes every record left in
    /// it — "Shapes the callers never released" (`JoltPhysicsBackend.cs`
    /// 1364-1372). The store holds one reference per record, so the drain
    /// gives that one up exactly once, the same destroy `release_shape`
    /// does at a count of zero or less. A body or a compound that `Create`d
    /// with the shape holds its own native reference, so the native survives
    /// the drain until it releases that reference (2003-2006); the hull
    /// handles of a hull compound die with the compound's own destroy, not
    /// here.
    fn drop(&mut self) {
        for slot in &mut self.slots {
            if let Some(record) = slot.take() {
                #[cfg(test)]
                DESTROYS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // SAFETY:
                // Ownership: the record owns the store's one reference to the
                // native shape; this call releases it exactly once. A body or
                // a compound that AddRef'd the native at Create holds its own
                // reference and keeps the native alive. The slot is emptied
                // first, so no later read — and no second drain — reaches the
                // record again, and a record a release already destroyed is
                // not in the table.
                // Lifetime: the pointer is not used again after this call.
                // Threading: the physics thread owns the store; the store is
                // neither `Send` nor `Sync`, so no other thread holds it
                // while it drops.
                // Bounds: the call takes that one pointer.
                unsafe { JPH_Shape_Destroy(record.shape.as_ptr()) }
            }
        }
    }
}

/// The compound's own index bits (1821-1823): the smallest `b` with
/// `(1 << b) >= childCount`. The C# `int` shift cannot overflow at a count
/// the mesher or an asset hull list produces; the 64-bit shift here cannot
/// overflow at any `usize`.
fn compound_index_bits(count: usize) -> u32 {
    let mut bits = 0u32;
    while (1u64 << bits) < count as u64 {
        bits += 1;
    }
    bits
}

#[cfg(test)]
mod tests {
    use std::ptr::NonNull;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use ferroan_diag::{
        MAX_LINKSET_PRIMS, PHYSICS_ASSET_HULL_LIMIT, PHYSICS_MESH_POINTS, PHYSICS_PRIM_POINTS,
        PHYSICS_SHAPE_SLOTS, REGION_LINKSET_PRIMS,
    };

    use crate::hull_cells::{build_candidates, materialize_cells};
    use crate::mesh::MESH_POINTS;
    use crate::prim_rings::{PRIM_POINTS, PrimRings, StraightPrim, straight_rings};

    use super::{
        CompoundChild, DESTROYS, INDEX_BITS, INDEX_MASK, INITIAL_SLOTS, MAX_SLOTS, NativeError,
        ShapeId, ShapeStore,
    };
    use crate::cook_select::ASSET_HULL_LIMIT;

    /// The C# recording of the five cook methods at Pin9: the box, cut box
    /// and hollow box cells, one unit-cube mesh and a two-hull linkset
    /// compound (`tools/jolt-config-oracle/HullCellsOracle.cs`).
    const FIXTURE: &str = include_str!("../../../../fixtures/jolt-record/hull-cells.txt");

    /// Held on the calling thread for a whole cook test, like the native
    /// tests' lock. The physics thread does not take it.
    fn hold_cooks() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens a store on the physics thread and runs `work` against it.
    fn run_on_physics<T: Send + 'static>(
        work: impl FnOnce(&mut ShapeStore) -> Result<T, NativeError> + Send + 'static,
    ) -> T {
        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        physics
            .on_thread(move || {
                let mut store = ShapeStore::new()?;
                work(&mut store)
            })
            .expect("physics thread")
            .expect("shape store")
    }

    /// One case's lines, from its `case <name>` line to the next.
    fn case_text(name: &str) -> String {
        let mut out = String::new();
        let mut inside = false;
        for line in FIXTURE.lines() {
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

    /// Every `key value` line's value, in file order.
    fn fields(text: &str, key: &str) -> Vec<String> {
        text.lines()
            .filter_map(|line| {
                line.strip_prefix(key)
                    .and_then(|rest| rest.strip_prefix(' '))
                    .map(str::to_string)
            })
            .collect()
    }

    fn hex(value: &str) -> u32 {
        u32::from_str_radix(value, 16).unwrap_or_else(|error| panic!("{value}: {error}"))
    }

    fn bits(value: &str) -> f32 {
        f32::from_bits(hex(value))
    }

    /// The fine build candidate's cells of one recorded cell case, and the
    /// digest of every build candidate's cells.
    fn recorded_cells(text: &str, name: &str) -> (Vec<Vec<[f32; 3]>>, String) {
        let rings = rings_for(text);
        let build = build_candidates(&rings);
        assert!(!build.is_empty(), "{name} has no build candidate");
        let groups: Vec<Vec<Vec<[f32; 3]>>> = build
            .iter()
            .map(|candidate| materialize_cells(&rings, candidate).expect("cells"))
            .collect();
        let digest = cells_digest(&groups);
        assert_eq!(
            digest,
            field(text, "cells_digest"),
            "{name} cells differ from the recording"
        );
        let cells = groups.first().expect("fine candidate").clone();
        assert_eq!(
            cells.len(),
            field(text, "cells").parse::<usize>().expect("cell count"),
            "{name} cell count"
        );
        (cells, digest)
    }

    /// The rings the recorded parameters name. Every recorded case is a
    /// straight sweep (path curve 16), the shape `CreateBox` and its cut and
    /// hollow variants give.
    fn rings_for(text: &str) -> PrimRings {
        let size = field(text, "size");
        let size: Vec<u32> = size.split_whitespace().map(hex).collect();
        assert_eq!(size.len(), 3, "the recorded size is not three words");
        let lod = field(text, "lod");
        straight_rings(&StraightPrim {
            profile_begin: field(text, "profile_begin").parse().expect("profile_begin"),
            profile_end: field(text, "profile_end").parse().expect("profile_end"),
            path_begin: field(text, "path_begin").parse().expect("path_begin"),
            path_end: field(text, "path_end").parse().expect("path_end"),
            profile_curve: field(text, "profile_curve").parse().expect("profile_curve"),
            path_curve: field(text, "path_curve").parse().expect("path_curve"),
            profile_hollow: field(text, "hollow").parse().expect("hollow"),
            path_scale_x: field(text, "path_scale_x").parse().expect("path_scale_x"),
            path_scale_y: field(text, "path_scale_y").parse().expect("path_scale_y"),
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            size: [
                bits_size(&size, 0),
                bits_size(&size, 1),
                bits_size(&size, 2),
            ],
            lod: lod.parse::<i32>().expect("lod") as f32,
        })
        .expect("straight rings")
    }

    fn bits_size(size: &[u32], index: usize) -> f32 {
        f32::from_bits(size[index])
    }

    /// The same digest scheme the recorder writes (`RingsOracle`'s cells
    /// digest, which `hull_cells`'s test proves equal on both sides).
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

    /// Three bit words of one recorded value line.
    fn words3(row: &str) -> [f32; 3] {
        let words: Vec<&str> = row.split_whitespace().collect();
        assert_eq!(words.len(), 3, "a position is not three words");
        [bits(words[0]), bits(words[1]), bits(words[2])]
    }

    /// Four bit words of one recorded value line.
    fn words4(row: &str) -> [f32; 4] {
        let words: Vec<&str> = row.split_whitespace().collect();
        assert_eq!(words.len(), 4, "an orientation is not four words");
        [
            bits(words[0]),
            bits(words[1]),
            bits(words[2]),
            bits(words[3]),
        ]
    }

    /// The child hull points one linkset case records: eight lines of three
    /// bit words, two children of four points.
    fn recorded_child_points(text: &str) -> Vec<[f32; 3]> {
        let rows = fields(text, "point");
        assert_eq!(rows.len(), 8, "the recording has eight child points");
        rows.iter()
            .map(|row| {
                let words: Vec<&str> = row.split_whitespace().collect();
                assert_eq!(words.len(), 3, "a child point is not three words");
                [bits(words[0]), bits(words[1]), bits(words[2])]
            })
            .collect()
    }

    /// The two children one linkset case hands `create_compound_shape`: the
    /// recorded position, orientation and user data of each, in child order.
    fn recorded_child_inputs(text: &str) -> [([f32; 3], [f32; 4], u32); 2] {
        let position_rows = fields(text, "position");
        let orientation_rows = fields(text, "orientation");
        let user_data_rows = fields(text, "user_data");
        assert_eq!(position_rows.len(), 2);
        assert_eq!(orientation_rows.len(), 2);
        assert_eq!(user_data_rows.len(), 2);
        [
            (
                words3(&position_rows[0]),
                words4(&orientation_rows[0]),
                user_data_rows[0].parse().expect("user data"),
            ),
            (
                words3(&position_rows[1]),
                words4(&orientation_rows[1]),
                user_data_rows[1].parse().expect("user data"),
            ),
        ]
    }

    /// The compound's recorded native sub-shape readback: the child count and
    /// each child's stored position, orientation and user data, in the order
    /// the compound was built. The oracle reads these through the loaded
    /// joltc's `JPH_CompoundShape_GetSubShape` at the pin, so they are what
    /// the native compound holds for the recorded inputs — not what the
    /// store's record copies: `StaticCompoundShape` shifts every child by
    /// the mass-weighted center of mass it computes at construction, so the
    /// stored positions are the passed ones relative to that center, and the
    /// user data is stored as passed.
    fn recorded_sub_shapes(text: &str, children: usize) -> Vec<([f32; 3], [f32; 4], u32)> {
        assert_eq!(
            field(text, "native_children")
                .parse::<usize>()
                .expect("native child count"),
            children,
            "the recording's native child count differs"
        );
        (0..children)
            .map(|index| {
                (
                    words3(&field(text, &format!("native_child {index} position"))),
                    words4(&field(text, &format!("native_child {index} orientation"))),
                    field(text, &format!("native_child {index} user_data"))
                        .parse()
                        .expect("native child user data"),
                )
            })
            .collect()
    }

    /// The native compound's sub-shapes, read back through joltc: each child's
    /// stored pointer, the transform the compound holds for it and its user
    /// data. This is the only window onto what
    /// `JPH_CompoundShapeSettings_AddShape2` received: the record's copies
    /// are made from the same arguments the cook passes, so a cook that
    /// handed the settings the origin, the identity or zero user data instead
    /// of the child's own would leave every record-based assert green — and
    /// the volume bits cannot see it either, because a compound's volume is
    /// the sum of its children wherever they sit. The recording carries the
    /// same readback the pin's native produced for the same inputs.
    fn native_sub_shapes(
        native: NonNull<oxijolt_sys::JPH_Shape>,
        children: usize,
    ) -> Vec<(usize, [f32; 3], [f32; 4], u32)> {
        // SAFETY:
        // Ownership: both reads take no reference; the out values are this
        // block's own scalars and one pointer joltc fills from the compound.
        // Lifetime: `native` is this store's live record's shape and nothing
        // on this thread releases it inside the reads.
        // Threading: the physics thread owns the store; no step runs against
        // this shape.
        // Bounds: the count is the compound's own and the assert ties it to
        // `children`, the count the cook added; every index stays below it
        // and GetSubShape writes four out values and reads no buffer.
        unsafe {
            let compound = native.as_ptr().cast::<oxijolt_sys::JPH_CompoundShape>();
            let count = oxijolt_sys::JPH_CompoundShape_GetNumSubShapes(compound) as usize;
            assert_eq!(count, children, "the compound's native child count differs");
            let mut shapes = Vec::with_capacity(count);
            for index in 0..count {
                let mut sub: *const oxijolt_sys::JPH_Shape = std::ptr::null();
                let mut position = oxijolt_sys::JPH_Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                };
                let mut rotation = oxijolt_sys::JPH_Quat {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 0.0,
                };
                let mut user_data = 0u32;
                oxijolt_sys::JPH_CompoundShape_GetSubShape(
                    compound,
                    index as u32,
                    &mut sub,
                    &mut position,
                    &mut rotation,
                    &mut user_data,
                );
                assert!(!sub.is_null(), "the compound's sub-shape {index} is null");
                shapes.push((
                    sub as usize,
                    [position.x, position.y, position.z],
                    [rotation.x, rotation.y, rotation.z, rotation.w],
                    user_data,
                ));
            }
            shapes
        }
    }

    /// The close test: the Q135 candidate cells of the box, the cut box and
    /// the hollow box, cooked the way `PrimHullCells` cooks them. The cells
    /// are regenerated from the recorded parameters and checked against the
    /// recorded digest first, so a divergence in the cells is named before
    /// the cook. Then every cell is cooked on its own and measured, and the
    /// cells go through `CookCompound`'s exact path (445-473): one hull per
    /// cell, the lone hull returned as is, otherwise a hull compound with
    /// the hulls released into it, then the compound measured and released.
    /// Every volume is compared bit for bit; the first differing call is the
    /// first failing assert. The cell compounds' native sub-shapes are read
    /// back through joltc and compared against the readback the recording
    /// carries: each hull's pointer in order, its stored transform — the
    /// origin and identity 1852 hands every hull, relative to the compound's
    /// computed center of mass — and its zero user data, so a cook that
    /// placed a hull anywhere else fails where the volume bits cannot see it.
    #[test]
    fn hull_cell_cooks_match_the_recording() {
        let _hold = hold_cooks();
        let mut expected = Vec::new();
        for name in ["box", "cut-box", "box-hollow"] {
            let text = case_text(name);
            let (cells, _digest) = recorded_cells(&text, name);
            let mut hull_bits = Vec::new();
            for (index, cell) in cells.iter().enumerate() {
                assert_eq!(
                    field(&text, &format!("hull {index} points"))
                        .parse::<usize>()
                        .expect("points"),
                    cell.len(),
                    "{name} hull {index} points differ from the recording"
                );
                hull_bits.push(hex(&field(&text, &format!("hull {index} volume"))));
            }
            assert_eq!(
                field(&text, "failed"),
                "0",
                "{name} recorded a failed cell cook"
            );
            // CookCompound returns a lone hull for one cell and the hull
            // compound otherwise; the recording carries the compound's
            // native sub-shape readback for the cases that build one.
            let sub_shapes = if cells.len() > 1 {
                Some(recorded_sub_shapes(&text, cells.len()))
            } else {
                None
            };
            expected.push((
                name,
                cells,
                hull_bits,
                hex(&field(&text, "compound_volume")),
                sub_shapes,
            ));
        }
        run_on_physics(move |store| {
            for (name, cells, hull_bits, compound_want, sub_shapes) in expected {
                // The recorder's per-cell loop: cook one cell, measure, release.
                for (index, cell) in cells.iter().enumerate() {
                    let hull = store
                        .create_convex_hull_shape(cell)
                        .unwrap_or_else(|error| {
                            panic!("{name} hull {index} did not cook: {error}")
                        });
                    assert_eq!(
                        store.get_shape_volume(hull).to_bits(),
                        hull_bits[index],
                        "{name} hull {index} volume differs from the recording"
                    );
                    store.release_shape(hull);
                    assert_eq!(
                        store.get_shape_volume(hull),
                        0.0,
                        "{name} hull {index} survived its release"
                    );
                }
                // `CookCompound` (PrimHullCells.cs 445-473), with its release
                // order: the hulls into the compound, then the compound.
                let mut hulls = Vec::new();
                let mut failed = 0usize;
                for cell in &cells {
                    match store.create_convex_hull_shape(cell) {
                        Ok(hull) => hulls.push(hull),
                        Err(_) => failed += 1,
                    }
                }
                assert_eq!(failed, 0, "{name} a cell did not cook");
                assert!(!hulls.is_empty(), "{name} no cell cooked");
                let compound = if hulls.len() == 1 {
                    hulls[0]
                } else {
                    let compound = store
                        .create_hull_compound_shape(&hulls)
                        .unwrap_or_else(|error| panic!("{name} compound did not cook: {error}"));
                    // The record keeps the compound's hulls for
                    // `SetShapeDensity` (1853, 1861): one native per child,
                    // in the order the compound was built.
                    let record = store.try_get(compound).expect("the compound record");
                    let handles = record
                        .hull_handles
                        .as_deref()
                        .expect("a hull compound records its hulls");
                    assert_eq!(
                        handles.len(),
                        hulls.len(),
                        "{name} the hull compound's handle count differs"
                    );
                    for (index, hull) in hulls.iter().enumerate() {
                        let native = store.try_get(*hull).expect("a child hull is live").shape;
                        assert_eq!(
                            handles[index].as_ptr() as usize,
                            native.as_ptr() as usize,
                            "{name} hull handle {index} is not the child's native"
                        );
                    }
                    // The native compound itself (1852 hands every hull the
                    // origin, the identity rotation and the zero user data):
                    // the recording carries the readback the pin's native
                    // produced for these cells — the center-of-mass shift
                    // StaticCompoundShape applies at construction included —
                    // so a cook that placed a hull anywhere else, or handed
                    // it a rotation or user data, fails here, where the
                    // volume bits and the record's own copies cannot see it.
                    let recorded = sub_shapes
                        .as_ref()
                        .expect("a cell compound has a recorded native readback");
                    let subs = native_sub_shapes(record.shape, hulls.len());
                    for (
                        index,
                        (
                            (want_position, want_orientation, want_user_data),
                            (sub, position, orientation, user_data),
                        ),
                    ) in recorded.iter().zip(&subs).enumerate()
                    {
                        let native = store
                            .try_get(hulls[index])
                            .expect("a child hull is live")
                            .shape;
                        assert_eq!(
                            *sub,
                            native.as_ptr() as usize,
                            "{name} native sub-shape {index} is not the child's hull"
                        );
                        assert_eq!(
                            position.map(f32::to_bits),
                            want_position.map(f32::to_bits),
                            "{name} native sub-shape {index} position differs from the recording"
                        );
                        assert_eq!(
                            orientation.map(f32::to_bits),
                            want_orientation.map(f32::to_bits),
                            "{name} native sub-shape {index} orientation differs from the recording"
                        );
                        assert_eq!(
                            *user_data, *want_user_data,
                            "{name} native sub-shape {index} user data differs from the recording"
                        );
                    }
                    for hull in hulls {
                        store.release_shape(hull);
                    }
                    compound
                };
                assert_eq!(
                    store.get_shape_volume(compound).to_bits(),
                    compound_want,
                    "{name} compound volume differs from the recording"
                );
                store.release_shape(compound);
                assert_eq!(
                    store.get_shape_volume(compound),
                    0.0,
                    "{name} compound survived its release"
                );
            }
            Ok(())
        });
    }

    /// The unit-cube mesh and the two-hull linkset compound. The mesh is
    /// cooked from the recorded vertices and triangles with the recorded
    /// two-sided flag; a mesh shape reports volume 0. A two-sided cook of
    /// the same mesh is read back through the shape's surface triangles:
    /// twice the recorded triangle count, and every reverse entry the
    /// original with its last two corners swapped — the duplication the pin
    /// writes at 1775-1784, which no volume bit can carry. The linkset
    /// compound is cooked from the recorded child points, positions,
    /// orientations and user data; the registry state the recorder read
    /// back through the C# handle table (index bits, wrapper flag,
    /// reference count, ordered child user data) is checked against the
    /// record, then the native compound's own sub-shape readback — each
    /// child's pointer in order, its stored transform relative to the
    /// compound's computed center of mass and its user data — then the
    /// recorded volume, then the release order CookCompound's callers use.
    /// The rotated variant cooks the same hulls with the child a quarter
    /// turn about Z; its recorded readback carries the non-identity
    /// orientation, so a cook that handed `AddShape2` the identity instead
    /// of the child's orientation fails here — the base case's identity
    /// orientations cannot tell the two apart.
    #[test]
    fn mesh_and_linkset_compound_match_the_recording() {
        let _hold = hold_cooks();
        let header: String = FIXTURE
            .lines()
            .take_while(|line| !line.starts_with("case "))
            .collect::<Vec<_>>()
            .join("\n");
        let two_sided = field(&header, "two_sided") == "1";

        let mesh = case_text("mesh");
        let vertex_rows = fields(&mesh, "vertex");
        let mut vertices = Vec::with_capacity(vertex_rows.len());
        for (index, row) in vertex_rows.iter().enumerate() {
            let words: Vec<&str> = row.split_whitespace().collect();
            assert_eq!(words.len(), 4, "vertex {index} is not four words");
            assert_eq!(words[0].parse::<usize>().expect("index"), index);
            vertices.push([bits(words[1]), bits(words[2]), bits(words[3])]);
        }
        let mut indices = Vec::new();
        for (index, row) in fields(&mesh, "triangle").iter().enumerate() {
            let words: Vec<&str> = row.split_whitespace().collect();
            assert_eq!(words.len(), 4, "triangle {index} is not four words");
            assert_eq!(words[0].parse::<usize>().expect("index"), index);
            indices.push(words[1].parse::<i32>().expect("index"));
            indices.push(words[2].parse::<i32>().expect("index"));
            indices.push(words[3].parse::<i32>().expect("index"));
        }
        let mesh_volume = hex(&field(&mesh, "volume"));
        assert_eq!(
            field(&mesh, "vertices").parse::<usize>().expect("vertices"),
            vertices.len()
        );
        assert_eq!(
            field(&mesh, "triangles")
                .parse::<usize>()
                .expect("triangles"),
            indices.len() / 3
        );

        let linkset = case_text("linkset-compound");
        let child_points = recorded_child_points(&linkset);
        let [
            (root_position, root_orientation, root_user_data),
            (child_position, child_orientation, child_user_data),
        ] = recorded_child_inputs(&linkset);
        let children = [
            CompoundChild {
                shape: ShapeId::INVALID,
                position: root_position,
                orientation: root_orientation,
                user_data: root_user_data,
            },
            CompoundChild {
                shape: ShapeId::INVALID,
                position: child_position,
                orientation: child_orientation,
                user_data: child_user_data,
            },
        ];
        let recorded_subs = recorded_sub_shapes(&linkset, 2);
        let recorded_user_data: Vec<u32> = field(&linkset, "child_user_data")
            .split_whitespace()
            .map(|value| value.parse().expect("child user data"))
            .collect();
        let index_bits = field(&linkset, "index_bits")
            .parse::<u32>()
            .expect("index bits");
        let wrapper = field(&linkset, "wrapper");
        let ref_count = field(&linkset, "ref_count")
            .parse::<i32>()
            .expect("ref count");
        let linkset_volume = hex(&field(&linkset, "volume"));
        assert_eq!(field(&linkset, "child 0 points").trim(), "4");
        assert_eq!(field(&linkset, "child 1 points").trim(), "4");

        let rotated = case_text("linkset-compound-rotated");
        let rotated_points = recorded_child_points(&rotated);
        let [
            (rotated_root_position, rotated_root_orientation, rotated_root_user_data),
            (rotated_child_position, rotated_child_orientation, rotated_child_user_data),
        ] = recorded_child_inputs(&rotated);
        let rotated_children = [
            CompoundChild {
                shape: ShapeId::INVALID,
                position: rotated_root_position,
                orientation: rotated_root_orientation,
                user_data: rotated_root_user_data,
            },
            CompoundChild {
                shape: ShapeId::INVALID,
                position: rotated_child_position,
                orientation: rotated_child_orientation,
                user_data: rotated_child_user_data,
            },
        ];
        let rotated_recorded_subs = recorded_sub_shapes(&rotated, 2);
        let rotated_volume = hex(&field(&rotated, "volume"));
        assert_eq!(field(&rotated, "child 0 points").trim(), "4");
        assert_eq!(field(&rotated, "child 1 points").trim(), "4");

        run_on_physics(move |store| {
            let mesh_shape = store
                .create_mesh_shape(&vertices, &indices, two_sided)
                .expect("the cube mesh did not cook");
            assert_eq!(
                store.get_shape_volume(mesh_shape).to_bits(),
                mesh_volume,
                "mesh volume differs from the recording"
            );
            store.release_shape(mesh_shape);

            // The pin's setting is false, so no recording carries the
            // two-sided case; the duplication the C# specifies (1775-1784:
            // each triangle followed by its reverse, the same corners in the
            // opposite order) is read back from a two-sided cook of the same
            // mesh instead: twice the recorded triangle count, and every
            // second surface triangle the previous one with its last two
            // corners swapped. The cube's eight corners are distinct
            // positions, so a reversed entry that merely repeated its
            // original fails the swap check.
            let two_sided_mesh = store
                .create_mesh_shape(&vertices, &indices, true)
                .expect("the two-sided mesh did not cook");
            assert_eq!(store.get_shape_volume(two_sided_mesh), 0.0);
            let native = store
                .try_get(two_sided_mesh)
                .expect("the two-sided mesh is live")
                .shape;
            let triangles = indices.len() / 3 * 2;
            let mut surface: Vec<oxijolt_sys::JPH_Vec3> = vec![
                oxijolt_sys::JPH_Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                };
                triangles * 3
            ];
            // SAFETY:
            // Ownership: the buffer is this block's own; the extension writes
            // into it and takes no reference to it or to the shape.
            // Lifetime: the pointer is valid for the call; the shape is this
            // store's live record's native, and nothing on this thread
            // releases it inside the call.
            // Threading: the physics thread owns the store; no step runs
            // against this shape.
            // Bounds: the extension writes at most `triangles` surface
            // triangles' three vertices each — exactly the buffer's length —
            // and returns the count it found, truncating its writes at the
            // bound.
            let found = unsafe {
                oxijolt_sys::JPH_Shape_GetTriangles(
                    native.as_ptr(),
                    surface.as_mut_ptr(),
                    triangles as u32,
                )
            };
            assert_eq!(
                found as usize, triangles,
                "the two-sided mesh did not double the recorded triangle count"
            );
            for pair in 0..triangles / 2 {
                let original = &surface[pair * 6..pair * 6 + 3];
                let reverse = &surface[pair * 6 + 3..pair * 6 + 6];
                let corner = |v: &oxijolt_sys::JPH_Vec3| (v.x, v.y, v.z);
                assert_eq!(
                    corner(&reverse[0]),
                    corner(&original[0]),
                    "two-sided triangle {pair} lost its first corner"
                );
                assert_eq!(
                    (corner(&reverse[1]), corner(&reverse[2])),
                    (corner(&original[2]), corner(&original[1])),
                    "two-sided triangle {pair} is not its original reversed"
                );
            }
            store.release_shape(two_sided_mesh);

            let mut kids = children;
            kids[0].shape = store
                .create_convex_hull_shape(&child_points[0..4])
                .expect("the root hull did not cook");
            kids[1].shape = store
                .create_convex_hull_shape(&child_points[4..8])
                .expect("the child hull did not cook");
            let root = kids[0].shape;
            let child = kids[1].shape;
            let compound = store
                .create_compound_shape(&kids)
                .expect("the linkset compound did not cook");
            let record = store.try_get(compound).expect("the compound record");
            assert_eq!(
                record.index_bits, index_bits,
                "the compound's index bits differ from the recording"
            );
            assert_eq!(
                record.is_wrapper,
                wrapper == "true",
                "the compound's wrapper flag differs from the recording"
            );
            assert_eq!(
                record.ref_count, ref_count,
                "the compound's reference count differs from the recording"
            );
            assert_eq!(
                record.child_user_data.as_deref(),
                Some(recorded_user_data.as_slice()),
                "the compound's child user data differs from the recording"
            );
            assert!(
                record.hull_handles.is_none(),
                "a linkset compound carries no hull handles"
            );
            // The native compound itself: the recording's readback is what
            // the pin's native stored for these exact inputs — each child's
            // pointer in order, its transform relative to the compound's
            // computed center of mass, and its user data — so a cook that
            // handed `AddShape2` the origin, the identity or zero instead of
            // the child's own fails here, where the record's copies and the
            // placement-blind volume bits cannot see it.
            let subs = native_sub_shapes(record.shape, kids.len());
            for index in 0..2 {
                let native = store
                    .try_get(kids[index].shape)
                    .expect("a child hull is live")
                    .shape;
                assert_eq!(
                    subs[index].0,
                    native.as_ptr() as usize,
                    "native sub-shape {index} is not the child's hull"
                );
                assert_eq!(
                    subs[index].1.map(f32::to_bits),
                    recorded_subs[index].0.map(f32::to_bits),
                    "native sub-shape {index} position differs from the recording"
                );
                assert_eq!(
                    subs[index].2.map(f32::to_bits),
                    recorded_subs[index].1.map(f32::to_bits),
                    "native sub-shape {index} orientation differs from the recording"
                );
                assert_eq!(
                    subs[index].3, recorded_subs[index].2,
                    "native sub-shape {index} user data differs from the recording"
                );
            }
            assert_eq!(
                store.get_shape_volume(compound).to_bits(),
                linkset_volume,
                "linkset compound volume differs from the recording"
            );
            // The release order the recorder uses: the hulls, then the
            // compound. The compound holds its own reference to each hull,
            // so it stays live and readable after the hull handles die.
            store.release_shape(root);
            store.release_shape(child);
            store.release_shape(compound);
            assert_eq!(store.get_shape_volume(root), 0.0, "the root hull survived");
            assert_eq!(
                store.get_shape_volume(child),
                0.0,
                "the child hull survived"
            );
            assert_eq!(
                store.get_shape_volume(compound),
                0.0,
                "the compound survived its release"
            );

            // The rotated variant, end to end: the same two hulls from the
            // recorded points, the child's recorded quarter-turn orientation,
            // the native readback and the volume.
            let mut rotated_kids = rotated_children;
            rotated_kids[0].shape = store
                .create_convex_hull_shape(&rotated_points[0..4])
                .expect("the rotated root hull did not cook");
            rotated_kids[1].shape = store
                .create_convex_hull_shape(&rotated_points[4..8])
                .expect("the rotated child hull did not cook");
            let rotated_root = rotated_kids[0].shape;
            let rotated_child = rotated_kids[1].shape;
            let rotated_compound = store
                .create_compound_shape(&rotated_kids)
                .expect("the rotated linkset compound did not cook");
            let rotated_record = store
                .try_get(rotated_compound)
                .expect("the rotated compound record");
            let rotated_subs = native_sub_shapes(rotated_record.shape, rotated_kids.len());
            for index in 0..2 {
                let native = store
                    .try_get(rotated_kids[index].shape)
                    .expect("a rotated child hull is live")
                    .shape;
                assert_eq!(
                    rotated_subs[index].0,
                    native.as_ptr() as usize,
                    "rotated native sub-shape {index} is not the child's hull"
                );
                assert_eq!(
                    rotated_subs[index].1.map(f32::to_bits),
                    rotated_recorded_subs[index].0.map(f32::to_bits),
                    "rotated native sub-shape {index} position differs from the recording"
                );
                assert_eq!(
                    rotated_subs[index].2.map(f32::to_bits),
                    rotated_recorded_subs[index].1.map(f32::to_bits),
                    "rotated native sub-shape {index} orientation differs from the recording"
                );
                assert_eq!(
                    rotated_subs[index].3, rotated_recorded_subs[index].2,
                    "rotated native sub-shape {index} user data differs from the recording"
                );
            }
            assert_eq!(
                store.get_shape_volume(rotated_compound).to_bits(),
                rotated_volume,
                "rotated linkset compound volume differs from the recording"
            );
            store.release_shape(rotated_root);
            store.release_shape(rotated_child);
            store.release_shape(rotated_compound);
            assert_eq!(
                store.get_shape_volume(rotated_root),
                0.0,
                "the rotated root hull survived"
            );
            assert_eq!(
                store.get_shape_volume(rotated_child),
                0.0,
                "the rotated child hull survived"
            );
            assert_eq!(
                store.get_shape_volume(rotated_compound),
                0.0,
                "the rotated compound survived its release"
            );
            Ok(())
        });
    }

    /// The refusals and the table semantics the C# code gives: fewer points
    /// than a hull needs, a non-finite point, an index count past a
    /// triangle, an index outside the vertex list, a negative index, fewer
    /// children than a compound needs, a child that is not a live registered
    /// shape, a hull that is not convex, a volume of 0 for a handle the
    /// table does not know or that is dead, a stale handle that never
    /// resolves after its generation bumps, `AddShapeRef` keeping a shape
    /// alive one more release, and the two-sided mesh branch cooking.
    #[test]
    fn shape_table_refuses_what_csharp_refuses() {
        let _hold = hold_cooks();
        // Away from the physics thread the store does not open (D6).
        assert!(matches!(ShapeStore::new(), Err(NativeError::OffThread)));
        run_on_physics(|store| {
            let tetra = [
                [0.0f32, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ];
            let kid = |shape: ShapeId| CompoundChild {
                shape,
                position: [0.0; 3],
                orientation: [0.0, 0.0, 0.0, 1.0],
                user_data: 0,
            };

            // Hull refusals: fewer than four points, a NaN and an infinity.
            assert!(matches!(
                store.create_convex_hull_shape(&tetra[..3]),
                Err(NativeError::Invalid)
            ));
            let mut nan = tetra;
            nan[1][0] = f32::NAN;
            assert!(matches!(
                store.create_convex_hull_shape(&nan),
                Err(NativeError::Invalid)
            ));
            let mut infinite = tetra;
            infinite[2][1] = f32::INFINITY;
            assert!(matches!(
                store.create_convex_hull_shape(&infinite),
                Err(NativeError::Invalid)
            ));

            // Mesh refusals: an index count past a triangle, an index past
            // the vertex list and a negative index, as C#'s unsigned read of
            // it.
            let verts = [
                [0.0f32, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ];
            assert!(matches!(
                store.create_mesh_shape(&verts, &[0, 1, 2, 0], false),
                Err(NativeError::Invalid)
            ));
            assert!(matches!(
                store.create_mesh_shape(&verts, &[0, 1, 2, 0, 0, 4], false),
                Err(NativeError::Invalid)
            ));
            assert!(matches!(
                store.create_mesh_shape(&verts, &[0, 1, 2, -1, 0, 0], false),
                Err(NativeError::Invalid)
            ));

            // Compound refusals: one child, an invalid child, a dead child.
            let hull = store.create_convex_hull_shape(&tetra).expect("hull");
            assert!(matches!(
                store.create_compound_shape(&[kid(hull)]),
                Err(NativeError::Invalid)
            ));
            assert!(matches!(
                store.create_compound_shape(&[kid(hull), kid(ShapeId::INVALID)]),
                Err(NativeError::Invalid)
            ));
            store.release_shape(hull);
            assert!(matches!(
                store.create_compound_shape(&[kid(hull), kid(hull)]),
                Err(NativeError::Invalid)
            ));

            // Hull compound refusals: one hull, a non-convex member, an
            // invalid member.
            let first = store.create_convex_hull_shape(&tetra).expect("hull");
            let second = store.create_convex_hull_shape(&tetra).expect("hull");
            assert!(matches!(
                store.create_hull_compound_shape(&[first]),
                Err(NativeError::Invalid)
            ));
            let mesh = store
                .create_mesh_shape(&verts, &[0, 1, 2, 0, 1, 3, 0, 3, 2, 0, 2, 1], false)
                .expect("mesh");
            assert!(matches!(
                store.create_hull_compound_shape(&[first, mesh]),
                Err(NativeError::Invalid)
            ));
            assert!(matches!(
                store.create_hull_compound_shape(&[first, ShapeId::INVALID]),
                Err(NativeError::Invalid)
            ));

            // Volumes: 0 for an unknown handle and for a dead one.
            assert_eq!(store.get_shape_volume(ShapeId::INVALID), 0.0);
            assert!(store.get_shape_volume(first) > 0.0);
            store.release_shape(second);
            assert_eq!(store.get_shape_volume(second), 0.0);
            store.release_shape(mesh);

            // The two-sided branch cooks as well. The pin's setting is
            // false, so no recording carries it, and a mesh reports volume
            // 0 either way (1762-1763); the duplication itself is read back
            // from the cooked shape in
            // mesh_and_linkset_compound_match_the_recording.
            let two_sided = store
                .create_mesh_shape(&verts, &[0, 1, 2, 0, 1, 3, 0, 3, 2, 0, 2, 1], true)
                .expect("the two-sided mesh did not cook");
            assert_eq!(store.get_shape_volume(two_sided), 0.0);
            store.release_shape(two_sided);

            // A stale handle never resolves: the slot's generation bumped
            // when the shape died, and a new shape in that slot gets the new
            // generation.
            let stale = store.create_convex_hull_shape(&tetra).expect("hull");
            store.release_shape(stale);
            let fresh = store.create_convex_hull_shape(&tetra).expect("hull");
            assert_ne!(stale, fresh, "the handle did not change generation");
            assert_eq!(
                store.get_shape_volume(stale),
                0.0,
                "the stale handle resolved"
            );
            assert!(store.get_shape_volume(fresh) > 0.0);

            // `AddShapeRef` keeps a shape alive one more release, and a
            // handle the table does not know is ignored.
            store.add_shape_ref(fresh);
            store.release_shape(fresh);
            assert!(
                store.get_shape_volume(fresh) > 0.0,
                "the extra ref ended the shape"
            );
            store.release_shape(fresh);
            assert_eq!(store.get_shape_volume(fresh), 0.0);
            store.add_shape_ref(ShapeId::INVALID);
            store.add_shape_ref(fresh);
            store.add_shape_ref(stale);
            store.release_shape(first);
            Ok(())
        });
    }

    /// The teardown drain: `Dispose` empties the shape table and disposes
    /// every record left in it (`JoltPhysicsBackend.cs` 1364-1372), so a
    /// shape a caller never released does not outlive the store. Phase 1
    /// drops a store with a hull, a hull compound whose two hulls stay live
    /// and a linkset compound whose children stay live — and one record
    /// already released, so the drain must not destroy a record a release
    /// already gave up. Every give-up is counted by the test-only destroy
    /// counter: the release gives the mesh's reference up exactly once, the
    /// drain gives the six live records' references up exactly once each,
    /// and phase 2's compound release gives its own up once. Phase 2 opens
    /// a fresh store on the same thread: the
    /// drain left the native state consistent, so the hull compound answers
    /// the recorded bits in both phases and a normal release still ends the
    /// shape. The lone tetrahedron's own bits are not in the recording (the
    /// oracle records the compound, not a lone hull), so phase 2 checks the
    /// lone hull cooks to a positive volume; the recording still pins the
    /// tetrahedron cook exactly, because the two bit-identical hulls' sum
    /// is compared against the recorded volume and doubling is exact in
    /// f32, so the sum pins each hull to half the recorded bits.
    #[test]
    fn a_store_dropped_with_live_shapes_releases_them() {
        let _hold = hold_cooks();
        // The recording fixes the bits both phases compare against: the
        // linkset-compound case is the same two unit-tetrahedron hulls
        // (its child points are this tetrahedron), a compound's volume is
        // the sum of its children with no subtraction for the overlap (the
        // cut-box compound records 7.5000005 + 12.000001 = 19.500002), and
        // a sum does not depend on where the children sit — so the hull
        // compound of the two tetrahedra answers the recorded volume
        // whatever the placement, and
        // mesh_and_linkset_compound_match_the_recording proves the Rust
        // cook of the recorded case matches those bits.
        let recorded = bits(&field(&case_text("linkset-compound"), "volume"));
        run_on_physics(move |_store| {
            let tetra = [
                [0.0f32, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ];
            // Phase 1: a store with shapes left live, then dropped. The six
            // live records' give-ups are counted across the block's drop.
            let before_drain = {
                let mut store = ShapeStore::new()?;
                let hull = store.create_convex_hull_shape(&tetra).expect("hull");
                assert!(store.get_shape_volume(hull) > 0.0);
                let mesh = store
                    .create_mesh_shape(&tetra, &[0, 1, 2, 0, 2, 3], false)
                    .expect("mesh");
                // The mesh is released before the drop: the drain must skip
                // the record the release already gave up, and the give-up
                // is counted once.
                let before_release = destroys();
                store.release_shape(mesh);
                assert_eq!(
                    destroys() - before_release,
                    1,
                    "the release did not give up the record's reference exactly once"
                );
                let second = store.create_convex_hull_shape(&tetra).expect("hull");
                let compound = store
                    .create_hull_compound_shape(&[hull, second])
                    .expect("hull compound");
                assert_eq!(
                    store.get_shape_volume(compound).to_bits(),
                    recorded.to_bits(),
                    "phase 1's hull compound differs from the recording"
                );
                let mut kids = [
                    CompoundChild {
                        shape: ShapeId::INVALID,
                        position: [0.0; 3],
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        user_data: 1,
                    },
                    CompoundChild {
                        shape: ShapeId::INVALID,
                        position: [0.0; 3],
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        user_data: 2,
                    },
                ];
                kids[0].shape = store.create_convex_hull_shape(&tetra).expect("root hull");
                kids[1].shape = store.create_convex_hull_shape(&tetra).expect("child hull");
                let linkset = store
                    .create_compound_shape(&kids)
                    .expect("linkset compound");
                // The hulls, the compound and the linkset stay live; the
                // store drops at the end of this block and the drain
                // releases every one of them. The count is read here, before
                // the drop, so the assertion below reads across it.
                assert!(store.get_shape_volume(linkset) > 0.0);
                destroys()
            };
            assert_eq!(
                destroys() - before_drain,
                6,
                "the drain did not give up every live record's reference exactly once"
            );
            // Phase 2: a fresh store cooks the same inputs. The drain left
            // the native state consistent, so the hull compound answers the
            // recorded bits again, and a normal release still ends it,
            // counted once.
            let mut store = ShapeStore::new()?;
            let hull = store.create_convex_hull_shape(&tetra).expect("hull");
            assert!(store.get_shape_volume(hull) > 0.0);
            let second = store.create_convex_hull_shape(&tetra).expect("hull");
            let compound = store
                .create_hull_compound_shape(&[hull, second])
                .expect("hull compound");
            assert_eq!(
                store.get_shape_volume(compound).to_bits(),
                recorded.to_bits(),
                "the hull compound after a drained drop differs from the recording"
            );
            let before_final = destroys();
            store.release_shape(compound);
            assert_eq!(
                destroys() - before_final,
                1,
                "the final release did not give up the compound's reference exactly once"
            );
            assert_eq!(store.get_shape_volume(compound), 0.0);
            Ok(())
        });
    }

    /// The `JPH_Shape_Destroy` calls the module has made so far. The shapes
    /// tests hold the crate-wide lock and only this module destroys shapes,
    /// so no test's destroys interleave with another's.
    fn destroys() -> u64 {
        DESTROYS.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Refusals counted for `id` so far, from the process-wide metrics text.
    fn limit_hits(id: &str) -> u64 {
        let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle)?.parse().ok())
            .unwrap_or(0)
    }

    /// The bounds the cooks enforce before they allocate: the point, vertex,
    /// child and hull counts stop at the caps their producers already
    /// enforce (`physics.prim-points`, `physics.mesh-points`,
    /// `region.linkset-prims`, `physics.asset-hull-limit`) and report
    /// through `ferroan_diag`. A list past its cap is refused before any
    /// cook; a list at the cap is not a bound refusal — a linkset or hull
    /// compound at the cap fails resolving its children, as C# does, and a
    /// mesh at the cap cooks. The refusals count against ids other
    /// modules' tests count too, so this test takes the crate-wide
    /// limit-test lock.
    #[test]
    fn the_cook_methods_bound_their_inputs_before_allocating() {
        let _hold = hold_cooks();
        let _limits = crate::terrain::test_refusal_lock();
        run_on_physics(|store| {
            let kid = |shape: ShapeId| CompoundChild {
                shape,
                position: [0.0; 3],
                orientation: [0.0, 0.0, 0.0, 1.0],
                user_data: 0,
            };

            // A hull past 65,536 points is refused and reported.
            let before = limit_hits(PHYSICS_PRIM_POINTS);
            let points = vec![[0.0f32; 3]; PRIM_POINTS + 1];
            assert!(matches!(
                store.create_convex_hull_shape(&points),
                Err(NativeError::Invalid)
            ));
            assert!(limit_hits(PHYSICS_PRIM_POINTS) > before);

            // A mesh past 65,536 vertices and triangles is refused and
            // reported.
            let before = limit_hits(PHYSICS_MESH_POINTS);
            let vertices = vec![[0.0f32; 3]; MESH_POINTS];
            assert!(matches!(
                store.create_mesh_shape(&vertices, &[0, 1, 2], false),
                Err(NativeError::Invalid)
            ));
            assert!(limit_hits(PHYSICS_MESH_POINTS) > before);

            // A mesh at the cap is not a bound refusal: it passes the bound
            // and cooks, reporting volume 0 as every mesh shape does.
            let mut vertices: Vec<[f32; 3]> = (0..MESH_POINTS - 1)
                .map(|index| [index as f32, 0.0, 0.0])
                .collect();
            vertices[1] = [1.0, 0.0, 0.0];
            vertices[2] = [0.0, 1.0, 0.0];
            let mesh = store
                .create_mesh_shape(&vertices, &[0, 1, 2], false)
                .expect("a mesh at the point cap cooks");
            assert_eq!(store.get_shape_volume(mesh), 0.0);
            store.release_shape(mesh);

            // A linkset compound past 10,000 children is refused and
            // reported; one at the cap is not a bound refusal — it fails
            // resolving the child, as C# does.
            let before = limit_hits(REGION_LINKSET_PRIMS);
            let children = vec![kid(ShapeId::INVALID); MAX_LINKSET_PRIMS as usize + 1];
            assert!(matches!(
                store.create_compound_shape(&children),
                Err(NativeError::Invalid)
            ));
            let over_cap = limit_hits(REGION_LINKSET_PRIMS);
            assert!(over_cap > before);
            let children = vec![kid(ShapeId::INVALID); MAX_LINKSET_PRIMS as usize];
            assert!(matches!(
                store.create_compound_shape(&children),
                Err(NativeError::Invalid)
            ));
            assert_eq!(limit_hits(REGION_LINKSET_PRIMS), over_cap);

            // A hull compound past 256 hulls is refused and reported; one at
            // the cap is not a bound refusal.
            let before = limit_hits(PHYSICS_ASSET_HULL_LIMIT);
            assert!(matches!(
                store.create_hull_compound_shape(&vec![ShapeId::INVALID; ASSET_HULL_LIMIT + 1]),
                Err(NativeError::Invalid)
            ));
            let over_cap = limit_hits(PHYSICS_ASSET_HULL_LIMIT);
            assert!(over_cap > before);
            assert!(matches!(
                store.create_hull_compound_shape(&vec![ShapeId::INVALID; ASSET_HULL_LIMIT]),
                Err(NativeError::Invalid)
            ));
            assert_eq!(limit_hits(PHYSICS_ASSET_HULL_LIMIT), over_cap);
            Ok(())
        });
    }

    /// The registry cap: a 24-bit handle names at most 16,777,216 slots, so
    /// the table refuses the next registration at the cap instead of
    /// doubling past it and packing a slot into the generation bits. The
    /// cap is a constant no test can reach by cooking — 16 million
    /// registrations are not a test — so the test opens a table through
    /// the same open path [`ShapeStore::new`] takes, with a seeded size and
    /// a small cap, and walks it to the cap through the public cooks: the
    /// arrays double from the seeded size, the handle at the last legal
    /// slot keeps the generation bits clear, the next cook is refused with
    /// a structured, reported error, every existing handle stays valid, and
    /// a released slot is reused before the cap refuses again. The refusal
    /// gives up the shape it just cooked exactly once — counted by the
    /// test-only destroy counter, joltc exposing no shape reference count
    /// to read back (docs/found/Q391.md) — on top of its error, its report
    /// and the table it leaves behind.
    #[test]
    fn the_registry_refuses_at_its_slot_cap() {
        let _hold = hold_cooks();
        // The production cap is exactly one past the largest slot the
        // handle format can name, so the mechanism walked below with a
        // small cap is the mechanism at the real boundary.
        assert_eq!(INDEX_MASK as usize + 1, MAX_SLOTS);
        let physics = crate::thread::Physics::for_frame(0.0909).expect("physics thread");
        physics
            .on_thread(move || -> Result<(), NativeError> {
                // A production table carries the real cap from the real
                // start size, and its drain finds an empty table.
                let production = ShapeStore::new()?;
                assert_eq!(production.max_slots, MAX_SLOTS);
                assert_eq!(production.slots.len(), INITIAL_SLOTS);
                drop(production);

                // The test table: seeded with four slots, capped at six.
                let mut store = ShapeStore::with_test_cap(4, 6)?;
                let tetra = [
                    [0.0f32, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [0.0, 0.0, 1.0],
                ];
                let mut handles = Vec::new();
                for _ in 0..6 {
                    let hull = store
                        .create_convex_hull_shape(&tetra)
                        .expect("a hull under the cap cooks");
                    assert!(store.get_shape_volume(hull) > 0.0);
                    handles.push(hull);
                }
                // The arrays doubled on the way, from the seeded four slots
                // to eight, so the last two handles name the doubled half's
                // slots — and the handle at the last legal slot packs the
                // slot below the generation bits.
                assert_eq!(store.slots.len(), 8);
                assert_eq!(handles[4].0 & INDEX_MASK, 4);
                assert_eq!(handles[5].0 & INDEX_MASK, 5);
                assert_eq!(handles[5].0 >> INDEX_BITS, 1);

                // The next cook is refused: structured, reported, its
                // cooked shape given up exactly once, and the table keeps
                // every existing handle, including the one at the last
                // legal slot.
                let before = limit_hits(PHYSICS_SHAPE_SLOTS);
                let before_destroys = destroys();
                assert!(matches!(
                    store.create_convex_hull_shape(&tetra),
                    Err(NativeError::ShapeTable)
                ));
                assert_eq!(
                    destroys() - before_destroys,
                    1,
                    "the refusal did not give up the cooked shape's reference exactly once"
                );
                assert!(limit_hits(PHYSICS_SHAPE_SLOTS) > before);
                for &hull in &handles {
                    assert!(store.get_shape_volume(hull) > 0.0);
                }

                // The cap counts occupied slots, not registrations: a
                // released slot joins the free list and is reused, on the
                // next generation, before any refusal.
                let released = handles.remove(0);
                store.release_shape(released);
                assert_eq!(store.get_shape_volume(released), 0.0);
                let reused = store
                    .create_convex_hull_shape(&tetra)
                    .expect("a freed slot is reused at the cap");
                assert_eq!(reused.0 & INDEX_MASK, released.0 & INDEX_MASK);
                assert_eq!(reused.0 >> INDEX_BITS, 2);
                assert!(store.get_shape_volume(reused) > 0.0);

                // The table is full again and the cap still refuses, with
                // the reused slot's neighbours untouched.
                assert!(matches!(
                    store.create_convex_hull_shape(&tetra),
                    Err(NativeError::ShapeTable)
                ));
                for &hull in handles.iter().chain(std::iter::once(&reused)) {
                    assert!(store.get_shape_volume(hull) > 0.0);
                }
                Ok(())
            })
            .expect("physics thread")
            .expect("shape store");
    }
}

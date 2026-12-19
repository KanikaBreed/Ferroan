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
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from SceneGraph.AddSceneObject, SceneObjectGroup.AttachToScene,
// SendFullAnimUpdateToClient and DeleteGroupFromScene, Scene.Inventory.cs
// DeRezObjects, and SceneObjectPart.ApplyPhysics, AddToPhysics, ClampScale
// and SendUpdateToClient at Tranquillity
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b, and Utils.Clamp at libopenmetaverse
// a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.

// SceneObjectPart.PhysicsCost at Tranquillity 41f18f983bb2bfc82e033fed410d361ba57d5aa4.

//! Restored world objects share one set of local IDs and cache revisions across viewers.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

use ferroan_diag::{Kind, OBJECT_MEDIA_LLSD, OBJECT_TASK_ITEMS, REGION_OBJECTS, refuse};
use ferroan_scripting::ItemFacts;
use ferroan_types::TextureEntry;

use crate::PhysicsInertia;
use crate::entity_queue::{FULL_UPDATE, FULL_UPDATE_WITH_ANIM, MATERIAL_OVR};
use crate::motion::rotate_by_quat;
use crate::obb::{quat_mul, rotate_vec};
use crate::object_change::{self, Applied, Change, EditDecision, LinkPart, ScaleLimits};
use crate::objects::{InventoryItem, MAX_REGION_OBJECTS, MAX_TASK_ITEMS};
use crate::prim_update::{LinksetUpdateFlags, PrimUpdateError, StoredPrimUpdate};
use crate::viewer_cache::{self, CacheView};
use crate::{KeyframeMotion, ObjectAnimation, ObjectGroup, ObjectPart, PriorityEntity};

const PHYSICS: u32 = 1; // PrimFlags.Physics
const PHANTOM: u32 = 0x400; // PrimFlags.Phantom
/// `PrimFlags.Scripted`: the bit `CreateScriptInstance` adds to a part whose
/// inventory gains a script (`SceneObjectPartInventory.cs` 492 at Pin10) and
/// `RemoveInventoryItem` takes back when the last script item leaves
/// (1487). `AddFlag` sets the bit and schedules nothing
/// (`SceneObjectPart.cs` 2158-2169), so the write rides the block the
/// replacement's own schedule revises.
const SCRIPTED: u32 = 0x40;
pub(crate) const VOLUME_DETECT: u32 = 0x4000; // PrimFlags.JointLP2P, read by VolumeDetectActive
const PHYS_SHAPE_NONE: u8 = 1; // PhysShapeType.none
const PHYS_SHAPE_CONVEX: u8 = 2; // PhysShapeType.convex
const FLEXIBLE: u8 = 0x80; // Extrusion.Flexible
const TEMPORARY_ON_REZ: u32 = 0x2000_0000; // PrimFlags.TemporaryOnRez
/// `SceneObjectPart` cuts Description to 127 UTF-8 bytes on assignment.
const DESCRIPTION_LIMIT: usize = 127;
/// `AssetType.LSLText`: the asset type a script's own inventory item carries,
/// the check the pin makes on the item it finds in `GetInventorySelf`
/// (`TaskInventoryItem.Type`, `LSLSystemAPI.cs` 544 at Pin10 — Q476) and in
/// `DrainPrimLane`'s link-message walk (`PhloxEngine.cs` 2042 — Q243). It is
/// the **asset-type** column (`TaskInventoryItem.Type`, filled from the
/// `assetType` column at `SQLiteSimulationData.cs` 1979), not the
/// inventory-type column beside it, and the two are independent: the object
/// XML carries `<InvType>` and `<Type>` as separate elements
/// (`SceneObjectSerializer.cs` 557, 569). The value is `AssetType.LSLText`
/// itself, read from the OpenMetaverse assembly the harness links (Q476's
/// probe; `fixtures/script-oracle/animation.txt`'s `atype lsltext 10` head
/// line).
pub(crate) const ASSET_TYPE_LSL_TEXT: i32 = 10;

/// The grant one task-inventory row carries, as the pin's `GetInventorySelf`
/// reads it (Q476): the row with the given item id whose asset type is
/// `AssetType.LSLText`, and nothing else — an item the part does not hold, or
/// one that is not a script item, is the pin's null item.
fn script_item_grant(items: &[InventoryItem], item_id: Uuid) -> Option<(Uuid, i32)> {
    items
        .iter()
        .find(|item| item.item_id == item_id && item.asset_type == ASSET_TYPE_LSL_TEXT)
        .map(|item| (item.perms_granter, item.perms_mask))
}

/// The OSSL gate's item facts off the row the given item id names (Q533's
/// review round): the four `TaskInventoryItem` fields the pin's
/// `OsslGate.Test` reads — `OwnerID`, `CreatorID`, `GroupID` and
/// `CurrentPermissions` (`OsslGate.cs` 216, 224-245 at Pin10) — the creator
/// read as the pin's `TaskInventoryItem.CreatorID` carries it, the
/// `CreatorIdentification` text through
/// [`crate::object_properties::creator_uuid`]. Unlike [`script_item_grant`]'s
/// read this makes no asset-type check: the `Type == 10` test belongs to the
/// pin's `GetInventorySelf` — the permission path, Q476 — and the gate's own
/// resolution, `OsslItem => m_host?.Inventory?.GetInventoryItem(m_itemID)`
/// (`LSLSystemAPI.cs` 11746 at Pin10), has no counterpart of it.
fn gate_item_facts(items: &[InventoryItem], item_id: Uuid) -> Option<ItemFacts> {
    items
        .iter()
        .find(|item| item.item_id == item_id)
        .map(|item| ItemFacts {
            owner_id: item.owner_id,
            creator_id: crate::object_properties::creator_uuid(&item.creator_id),
            group_id: item.group_id,
            current_permissions: item.current_permissions,
        })
}

/// `region.object-media-llsd`, the reply cap `ObjectMedia::handle` enforces
/// (`crates/ferroan-region/src/object_media.rs` `MAX_LLSD`). The read bounds
/// the stored media list against it before `live_part` copies the part, so a
/// get on a column too long to answer never spends the copy. The two numbers
/// this and `object_media.rs` each hold are the same; the cap and the smallest
/// face are measured there from the recording, and
/// `the_read_pre_filter_matches_the_reply_cap` ties them so neither can move
/// alone.
pub const MEDIA_REPLY_CAP: usize = 2 * 1024 * 1024;
/// The smallest face the reply's face list can write: a nulled one, `<undef />`
/// in the spaced form the pin uses (`MoapModule.cs` 335), which is what
/// `object_media.rs` measures as `UNDEF_FACE_BYTES`. Every entry of a stored
/// list writes at least this many bytes into the reply, so a list whose count
/// times it cannot fit [`MEDIA_REPLY_CAP`] cannot answer inside the cap.
pub const MEDIA_MIN_FACE_BYTES: usize = b"<undef />".len();

/// `region.objects`. A derived default stays at the production cap.
struct ObjectCap(AtomicU64);

impl Default for ObjectCap {
    fn default() -> Self {
        Self(AtomicU64::new(MAX_REGION_OBJECTS))
    }
}

/// One packet pass's `region.objects` budget: the bound and the kept count
/// read once, then every listed group's prims taken against them. A
/// duplicate packet re-checks the updated count per listed id
/// (`a_duplicate_packet_counts_each_copy_against_the_updated_bound`), and
/// between the checks only the packet's own commits move the kept count, so
/// one read answers every id — a packet naming thousands of ids would
/// otherwise pay the runtime scan and the hidden-set clone per id, on the
/// frame thread (Q71).
pub(crate) struct RoomBudget {
    cap: u64,
    kept: u64,
}

impl RoomBudget {
    /// Takes `count` prims against the budget, refusing and reporting when
    /// the take would pass the bound. A refusal does not spend the budget:
    /// a later id in the same packet still sees the prims it kept.
    pub(crate) fn take(&mut self, count: u64, route: &str) -> bool {
        if self.kept.saturating_add(count) > self.cap {
            refuse(
                REGION_OBJECTS,
                Kind::Hard,
                self.cap,
                self.kept.saturating_add(count),
                route,
            );
            return false;
        }
        self.kept = self.kept.saturating_add(count);
        true
    }
}

/// `GroupRotation * OffsetPosition`. Identity rotation leaves the offset.
fn rotate_offset(rotation: [f32; 4], offset: [f32; 3]) -> [f32; 3] {
    let [x, y, z, w] = rotation;
    let [vx, vy, vz] = offset;
    let tx = 2.0 * (y * vz - z * vy);
    let ty = 2.0 * (z * vx - x * vz);
    let tz = 2.0 * (x * vy - y * vx);
    [
        vx + w * tx + (y * tz - z * ty),
        vy + w * ty + (z * tx - x * tz),
        vz + w * tz + (x * ty - y * tx),
    ]
}

/// World position, name and owner of a live part against its linkset root:
/// the root's group position for the root itself, the root position plus the
/// root-turned offset for a member (Q71).
/// `SceneObjectPart.AbsolutePosition`: the root's group position for a root
/// (`_parentID == 0`), and the root's group position plus the turned offset
/// for a child. [`StoredScene::speaker`] reads it for a chat speaker; a sound
/// reads it for the position it sends.
pub(crate) fn absolute_position(part: &ObjectPart, root: &ObjectPart) -> [f32; 3] {
    world_speaker(part, root).0
}

fn world_speaker(part: &ObjectPart, root: &ObjectPart) -> ([f32; 3], String, Uuid) {
    let position = if part.local_id == root.local_id {
        root.group_position
    } else {
        let turned = rotate_offset(root.rotation, part.offset);
        [
            root.group_position[0] + turned[0],
            root.group_position[1] + turned[1],
            root.group_position[2] + turned[2],
        ]
    };
    (position, part.name.clone(), part.owner_id)
}

impl ObjectPart {
    /// Physics cost reported by this scene part. A Jolt actor supplies a shape count.
    /// A missing actor uses SceneObjectPart's default cost and physical scale factor.
    pub fn physics_cost(
        &self,
        actor: Option<(&ferroan_physics::Physics, usize)>,
    ) -> Result<f32, ferroan_physics::Refusal> {
        if self.physics_shape_type == PHYS_SHAPE_NONE {
            return Ok(0.0);
        }
        if let Some((worker, index)) = actor
            && let Some(count) = worker.shape_count(index)?
        {
            return Ok(count);
        }
        let cost = if self.flags & PHYSICS != 0 {
            0.1 * (1.0 + 0.01333 * self.shape.scale.iter().map(|v| v * v).sum::<f32>())
        } else {
            0.1
        };
        Ok(cost)
    }
}

/// Effective nonphysical scale limits when ClampPrimSize is enabled.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PrimScaleLimits {
    pub min: f32,
    pub max: f32,
}

impl PrimScaleLimits {
    fn apply(self, scale: &mut [f32; 3]) {
        for axis in scale {
            // Utils.Clamp tests the upper bound first, including for reversed limits.
            *axis = if *axis < self.max {
                axis.max(self.min)
            } else {
                self.max
            };
        }
    }
}

/// Physical and nonphysical size limits from Scene's fields.
///
/// [`Default`] is those fields before configuration is read: nonphysical
/// 0.001 to 256, physical 0.01 to 10.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PhysicsScaleLimits {
    pub nonphys_min: f32,
    pub nonphys_max: f32,
    pub phys_min: f32,
    pub phys_max: f32,
}

impl Default for PhysicsScaleLimits {
    fn default() -> Self {
        Self {
            nonphys_min: 0.001,
            nonphys_max: 256.0,
            phys_min: 0.01,
            phys_max: 10.0,
        }
    }
}

/// ClampScale assigns an axis below `min` to `min`, else an axis above `max` to `max`.
fn pose_of(part: &ObjectPart, root: &ObjectPart) -> crate::obb::TracePart {
    crate::obb::world_pose(
        part.group_position,
        part.rotation,
        part.offset,
        part.shape.scale,
        part.parent_id,
        root.group_position,
        root.rotation,
    )
}

fn clamp_scale(scale: &mut [f32; 3], min: f32, max: f32) {
    for axis in scale {
        if *axis < min {
            *axis = min;
        } else if *axis > max {
            *axis = max;
        }
    }
}

/// AddToPhysics runs ClampScale only for a part that would receive an actor.
fn actor_clamps_scale(
    part: &ObjectPart,
    is_root: bool,
    root_flags: u32,
    attachment: bool,
    collidable: bool,
) -> bool {
    if !collidable {
        return false;
    }
    // A root stored as none is replaced with the default shape and still clamped.
    // A child stored as none returns before ClampScale.
    if part.physics_shape_type == PHYS_SHAPE_NONE && !is_root {
        return false;
    }
    let physical = root_flags & PHYSICS != 0;
    let phantom = root_flags & PHANTOM != 0;
    // The column and the JointLP2P bit are the same VolumeDetectActive flag after a load.
    let volume = part.volume_detect || part.flags & VOLUME_DETECT != 0;
    (!phantom || physical || volume) && !attachment && part.shape.path_curve != FLEXIBLE
}

/// `SceneObjectPart.ApplyPhysics` then `AddPrimShape` for one part, with
/// what `CookPrimShape` builds (`JoltScene.cs` 1217–1290). A part that gets
/// no actor has no body. An uncut box, sphere or cylinder is the analytic
/// fast path. Any other part made from its own profile and path goes to the
/// mesher. A mesh or sculpt part is its bounding box: its shape is its
/// asset's, which the region scene does not hold.
fn scene_prim(
    part: &ObjectPart,
    root: &ObjectPart,
    collidable: bool,
) -> Option<ferroan_physics::ScenePrim> {
    let is_root = part.local_id == root.local_id;
    // `IsAttachmentCheckFull`, as admission reads it.
    let attachment = root.shape.pcode == 9 && root.shape.state != 0;
    if !actor_clamps_scale(part, is_root, root.flags, attachment, collidable) {
        return None;
    }
    let shape = &part.shape;
    let size = shape.scale;
    let cuts = ferroan_physics::PrimCuts {
        profile_begin: shape.profile_begin,
        profile_end: shape.profile_end,
        profile_hollow: shape.profile_hollow,
        path_twist: shape.path_twist,
        path_twist_begin: shape.path_twist_begin,
        path_begin: shape.path_begin,
        path_end: shape.path_end,
        path_taper_x: shape.path_taper_x,
        path_taper_y: shape.path_taper_y,
        path_scale_x: shape.path_scale_x,
        path_scale_y: shape.path_scale_y,
        path_shear_x: shape.path_shear_x,
        path_shear_y: shape.path_shear_y,
    };
    let cooked = if crate::xml::extra_sculpt(&shape.extra_params).is_some() {
        ferroan_physics::ScenePrimShape::Bounds {
            half: size.map(|side| side * 0.5),
        }
    } else if let Some(analytic) =
        // `ProfileShape` is the low nibble of `ProfileCurve`.
        ferroan_physics::analytic_shape(
            shape.profile_curve & 0x0F,
            shape.path_curve,
            cuts,
            size,
        )
    {
        ferroan_physics::ScenePrimShape::Analytic(analytic)
    } else {
        ferroan_physics::ScenePrimShape::Profile(ferroan_physics::ProfilePrim {
            profile_begin: shape.profile_begin,
            profile_end: shape.profile_end,
            path_begin: shape.path_begin,
            path_end: shape.path_end,
            profile_curve: shape.profile_curve,
            path_curve: shape.path_curve,
            profile_hollow: shape.profile_hollow,
            path_scale_x: shape.path_scale_x,
            path_scale_y: shape.path_scale_y,
            path_shear_x: shape.path_shear_x,
            path_shear_y: shape.path_shear_y,
            path_twist: shape.path_twist,
            path_twist_begin: shape.path_twist_begin,
            path_taper_x: shape.path_taper_x,
            path_taper_y: shape.path_taper_y,
            path_skew: shape.path_skew,
            path_radius_offset: shape.path_radius_offset,
            path_revolutions: shape.path_revolutions,
            size,
        })
    };
    let pose = pose_of(part, root);
    let physical = root.flags & PHYSICS != 0;
    Some(ferroan_physics::ScenePrim {
        local: part.local_id,
        shape: cooked,
        position: pose.position,
        rotation: pose.rotation,
        // `AddToPhysics` sets `SetVolumeDetect(1)`. The column and the
        // JointLP2P bit are the same flag after a load.
        sensor: part.volume_detect || part.flags & VOLUME_DETECT != 0,
        // The group's flags are the root's.
        phantom: root.flags & PHANTOM != 0,
        physical,
        convex: part.physics_shape_type == PHYS_SHAPE_CONVEX,
        // `PRIM_PHYSICS_SHAPE_NONE`: the part counts nothing toward the
        // object's complexity (`JoltPrim.ComplexityCount`, `JoltPrim.cs`
        // 269–277). What a NONE part's body is stays with the shape-type
        // row (P3.51).
        shape_none: part.physics_shape_type == PHYS_SHAPE_NONE,
        // Every part of a physical group is a dynamic body: a lone part its
        // own, a linkset's parts welded into their root's compound. The
        // region scene steps it, so a camera ray meets it where it has
        // fallen. `Buoyancy` is not a region store column in Pin9, so a
        // restored part's actor starts at 0; the OAR reader skips the element.
        dynamics: physical.then_some(ferroan_physics::PrimDynamics {
            density: part.density,
            gravity_modifier: part.gravity_modifier,
            buoyancy: 0.0,
        }),
        link_root: root.local_id,
        // `pa.Friction = Friction; pa.Restitution = Restitution`
        // (`SceneObjectPart.cs` 5074–5075).
        friction: part.friction,
        restitution: part.restitution,
        // `AddToPhysics` hands the byte to the root part only
        // (`SceneObjectPart.cs` 5078–5082), and `SetAxisRotation` writes the
        // root's part only (`SceneObjectGroup.cs` 6147–6183), so a child
        // never carries locks of its own: the stored byte is the root's
        // (`ObjectPart.rotation_axis_locks`, the `RotationAxisLocks` column),
        // and the scene masks it as `LockAngularMotion` masks it.
        rotation_axis_locks: if part.local_id == root.local_id {
            part.rotation_axis_locks
        } else {
            0
        },
    })
}

/// Held across a rez, a removal or an edit, which may change the physical
/// part count. Dropping it on any return clears the cached count, after the
/// change, so a count taken meanwhile is not kept.
struct PhysicalRecount<'a>(&'a Mutex<Option<u64>>);

impl Drop for PhysicalRecount<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
    }
}

/// `ApplyPhysics` with the root's flags, then `AddToPhysics` counting a
/// physical actor: `actor_clamps_scale` is the actor test.
fn gets_physical_actor(
    part: &ObjectPart,
    is_root: bool,
    root: &ObjectPart,
    collidable: bool,
) -> bool {
    let attachment = root.shape.pcode == 9 && root.shape.state != 0;
    root.flags & PHYSICS != 0
        && actor_clamps_scale(part, is_root, root.flags, attachment, collidable)
}

/// A part's physics actor as `UpdatePrimFlags` sees it: none, nonphysical,
/// or physical with the actor's own phantom state (`PhysicsActor.Phantom`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Actor {
    None,
    Nonphysical,
    Physical { phantom: bool },
}

/// Parts whose actor no longer follows their flags after a flag edit. A part
/// is in at most one set, so the region object cap bounds them all.
#[derive(Default)]
struct ActorOverrides {
    /// The flags ask for physics; the actor stayed nonphysical because
    /// `physical_prim` is off. Not counted.
    held: HashSet<u32>,
    /// The flags give an actor; a cleared physics flag removed it. Not
    /// counted, and the next edit that keeps an actor makes a new one.
    removed: HashSet<u32>,
    /// A physical actor whose phantom state is not the flag's, because
    /// `DoPhysicsPropertyUpdate` returned before copying it.
    phantom: HashMap<u32, bool>,
}

impl ActorOverrides {
    fn forget(&mut self, id: u32) {
        self.held.remove(&id);
        self.removed.remove(&id);
        self.phantom.remove(&id);
    }

    /// The actor before an edit of `part`, from the flags and what this
    /// tracked.
    fn actor(&self, part: &ObjectPart, has_actor: bool, root_flags: u32) -> Actor {
        let id = part.local_id;
        if !has_actor || self.removed.contains(&id) {
            Actor::None
        } else if root_flags & PHYSICS == 0 || self.held.contains(&id) {
            Actor::Nonphysical
        } else {
            let phantom = self
                .phantom
                .get(&id)
                .copied()
                .unwrap_or_else(|| actor_phantom(part, root_flags));
            Actor::Physical { phantom }
        }
    }

    /// Keeps where `actor` differs from what flags `root_flags` give `part`
    /// when it has an actor.
    fn record(&mut self, part: &ObjectPart, actor: Actor, root_flags: u32) {
        let id = part.local_id;
        self.forget(id);
        let physical = root_flags & PHYSICS != 0;
        match actor {
            Actor::None => {
                self.removed.insert(id);
            }
            Actor::Nonphysical if physical => {
                self.held.insert(id);
            }
            Actor::Physical { phantom } if phantom != actor_phantom(part, root_flags) => {
                self.phantom.insert(id, phantom);
            }
            _ => {}
        }
    }

    /// Parts with no physical actor whatever their flags say.
    fn uncounted(&self) -> impl Iterator<Item = u32> + '_ {
        self.held.iter().chain(self.removed.iter()).copied()
    }
}

/// `UpdatePrimFlags` returns before touching the actor when the physics,
/// temporary, phantom and volume-detect states are all unchanged
/// (`SceneObjectPart.cs` 4937–4941).
fn flag_edit_changes(before: &ObjectPart, after: &ObjectPart) -> bool {
    const WATCHED: u32 = PHYSICS | PHANTOM | TEMPORARY_ON_REZ;
    before.flags & WATCHED != after.flags & WATCHED || prim_volume(before) != prim_volume(after)
}

/// `VolumeDetectActive`: the column, or the JointLP2P bit after a load.
fn prim_volume(part: &ObjectPart) -> bool {
    part.volume_detect || part.flags & VOLUME_DETECT != 0
}

/// The phantom state the flags give `part`'s actor. `ApplyPhysics` makes a
/// volume detector's actor phantom even when the stored Phantom flag is clear
/// (`SceneObjectPart.cs` 2350–2360); an edit that sets volume detection also
/// sets the flag (4943–4959), so the flag alone is short only after a load.
fn actor_phantom(part: &ObjectPart, root_flags: u32) -> bool {
    root_flags & PHANTOM != 0 || prim_volume(part)
}

struct PreparedPart {
    group: usize,
    part: usize,
    flags: u32,
    physical_root: bool,
    update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
    snapshot: Arc<ObjectPart>,
}

/// The queue flags of a part rezzed from inventory, as admission gives a
/// stored root: `ScheduleGroupForUpdate(FullUpdatewithAnimMatOvr)`
/// (`InventoryAccessModule.cs` 1117) sends the animations of an animated mesh
/// root and the material overrides only where the part has them.
pub(crate) fn rezzed_update_flags(part: &ObjectPart) -> u32 {
    let (mesh_flags, probe) = crate::xml::shape_update_entries(&part.shape.extra_params);
    let mut flags = if part.animations.is_some() && mesh_flags {
        FULL_UPDATE_WITH_ANIM
    } else {
        FULL_UPDATE
    };
    let overrides = part
        .shape
        .materials
        .as_ref()
        .and_then(|materials| materials.overrides.as_ref())
        .is_some_and(|entries| !entries.is_empty());
    if overrides && !probe {
        flags |= MATERIAL_OVR;
    }
    flags
}

/// One rezzed prim for the parcel tally. The sitting set and the attachment
/// registry are keyed by [`Self::root`] (Q656).
pub(crate) struct LiveCount {
    /// The root's local id: the key the sitting and attachment sets use.
    pub root: u32,
    /// The root's local id. The tally ignores it; the parcel selection (Q705)
    /// forces it onto a viewer.
    pub local_id: u32,
    pub position: [f32; 3],
    pub owner: Uuid,
    pub group: Uuid,
    /// Prims the record stands for: one for a solo, the member count for a
    /// runtime linkset counted at its root (Q71).
    pub parts: i32,
    pub temporary: bool,
    pub selected: bool,
}

/// The look-at a script has running on one root part (Q467): the pin's
/// `m_APIDTarget`, `m_APIDStrength`, `m_APIDDamp` and `m_APIDActive` on
/// `SceneObjectPart` (332-335 at Pin10), which `TryGetLookAt` (770-776) reads
/// and `RotLookAt` (3345-3358) and `StopLookAt` (3389-3393) write. The
/// defaults are the fields' own initializers: the identity target, zero
/// strength and damping, and the inactive flag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LookAtArm {
    pub target: [f32; 4],
    pub strength: f32,
    pub damping: f32,
    pub active: bool,
}

impl Default for LookAtArm {
    fn default() -> Self {
        Self {
            target: [0.0, 0.0, 0.0, 1.0],
            strength: 0.0,
            damping: 0.0,
            active: false,
        }
    }
}

/// A prim rezzed after startup. The admitted groups stay the startup set.
struct RuntimePrim {
    part: ObjectPart,
    update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
    flags: u32,
    selected: bool,
}

#[derive(Default)]
struct RuntimeObjects {
    parts: HashMap<u32, RuntimePrim>,
    /// A part of a runtime linkset and the local id of that linkset's root
    /// (`SceneObjectPart.ParentID` after `LinkToGroup`). The live state of a
    /// member stays in `parts` even when the part was admitted with the region,
    /// so every reader resolves a member here before the admitted structure.
    link_of: HashMap<u32, u32>,
    /// A runtime linkset root and its member local ids in link order, root
    /// first. Solo runtime prims and delinked parts have no entry. Every
    /// member, the root included, maps to the root in `link_of`.
    link_order: HashMap<u32, Vec<u32>>,
    /// A runtime linkset root's group inventory metadata (`FromItemID`,
    /// rez parameters). The C# group object carries these through a merge and
    /// a new group around a delinked part starts without them, so a commit
    /// supplies them and a solo drops them (Q71).
    link_meta: HashMap<u32, (Uuid, Option<String>)>,
    /// Selection for admitted parts. Their groups stay immutable.
    selected: HashSet<u32>,
    /// Name and description written onto an admitted part.
    text: HashMap<u32, (Option<String>, Option<String>)>,
    /// Sale type and price written onto an admitted root
    /// (`BuySellModule.ObjectSaleInfo`). Keyed by the root's local id: the
    /// pin re-reads `RootPart` before the write, so a child's address lands
    /// on the root.
    sale: HashMap<u32, (u8, i32)>,
    /// The pin's `Animations`/`AnimationsNames` pair on a part after a
    /// script touched it (Q477): the slot-structured set the materialized
    /// `ObjectPart.animations` list is projected from. Keyed by the part's
    /// local id — the pair lives on the part, as `m_host`'s does — and
    /// retired with it at every site that drops a part's runtime state,
    /// because local ids come from one region-wide allocator.
    anims: HashMap<u32, AnimationSet>,
    /// `SoundRadius` written onto an admitted part by `SoundModule.TriggerSound`
    /// when the part held 0 (`SoundModule.cs` 192–196). No column carries it,
    /// so a restored part is 0 again, and XML2 and the compressed sound block
    /// read what a trigger left here.
    sound_radius: HashMap<u32, f64>,
    /// The look-at a script has running on a root (Q467): the pin's APID
    /// fields, which only the root is ever armed — a child's `RotLookAt`
    /// delegates through the group (3339-3343), and a child's own fields
    /// answer the defaults. No column carries it and no update block does: a
    /// transient controller state, as `sound_radius` carries the triggered
    /// sound radius. It retires with the part's runtime state at every site
    /// that drops one — `commit_link`, `commit_solo` and the three paths
    /// through `remove_group` — because local ids come from one region-wide
    /// allocator: a root that leaves and another that takes its id must not
    /// inherit the first one's active flag, target, strength and damping, and
    /// the map would otherwise grow by one entry per armed-then-removed root
    /// with no bound of its own.
    look_at: HashMap<u32, LookAtArm>,
    /// `timeLastChanged` for a root. Absent means the group has not been edited.
    changed: HashMap<u32, i64>,
    /// `RootPart.Rezzed` in `DateTime` ticks (Q707): stamped when the region
    /// admits a part this session ([`Self::insert_runtime`], the pin's part
    /// constructor at `SceneObjectPart.cs` 461, which every new part chains to),
    /// when a duplicate stamps its copy's root (`SceneGraph.cs` 2202, via
    /// [`Self::stamp_rezzed`]) and after a non-root shape edit
    /// (`SceneObjectPart.cs` 5237). Absent means the group arrived with the
    /// region: a restored part's `Rezzed` is its restore time (the same
    /// constructor), which the frame answers with its start — the autoreturn
    /// sweep reads the pair. A delinked solo carries the old root's value the
    /// way the pin's `DelinkFromGroup` hands it over (`SceneObjectGroup.cs`
    /// 4632, via [`Self::carry_rezzed`]); a stored group's root carries no
    /// session stamp, so its delinked solo falls back to the start like a
    /// restored group (docs/found/Q71.md).
    rezzed: HashMap<u32, i64>,
    /// An admitted part after a move, rotation or scale. The startup snapshot stays.
    posed: HashMap<u32, PosedPart>,
    /// Roots `HasGroupChanged` has marked since the last queued backup.
    dirty: HashSet<u32>,
    /// `timeFirstChanged` and the window captured when the root became dirty.
    windows: HashMap<u32, (i64, i64, i64)>,
    /// Root uuids `DeleteFromStorage` still has to remove.
    pending_delete: Vec<Uuid>,
    /// Roots whose physics bodies the frame has not yet brought up to date.
    /// At most one entry per live or removed root.
    physics_dirty: BTreeSet<u32>,
    /// An admitted part's keyframed motion, written by its own script
    /// (Q470's `llSetKeyframedMotion`). The admitted group stays immutable, so
    /// a script's motion rides here and [`StoredScene::part_keyframe`] reads it
    /// over the stored blob; a runtime part carries its motion on its own live
    /// part and has no entry. Retired with its owner, beside `text` and `sale`.
    keyframe: HashMap<u32, Option<KeyframeMotion>>,
    /// `SceneObjectGroup.IsAttachment` (`m_isAttachment`), the group-side flag
    /// the readers read, by root local id, with the attachment point the
    /// `AttachmentPoint` setter wrote into the root's one-byte `Shape.State`.
    /// `ScenePresence.m_attachments` is the presence-side list (Q571a); this is
    /// the group-side half a presence query cannot answer for an admitted group.
    /// Its only writer is [`StoredScene::set_attachment`], reached from the one
    /// attach path. The bound is one id, `region.attachments` — 38 per presence,
    /// the pin's `Constants.MaxAgentAttachments` (`OpenSim.Framework/Constants.cs`
    /// 33); the refusal, its `docs/LIMITS.md` row and its diag const belong to
    /// P2.13c, the first part that can hit the bound, so this map names the id
    /// and grows only through `set_attachment`. It is retired with its owner:
    /// `remove_group` drops a leaving group's entry beside the rest of its
    /// runtime state, so no entry outlives the root it marks (Q571a).
    attachments: HashMap<u32, u8>,
}

impl RuntimeObjects {
    /// Take `id` out of its current linkset structure: a member leaves its
    /// root's order, and a root dissolves its whole order, freeing every
    /// member. A solo is untouched (Q71).
    fn dissolve(&mut self, id: u32) {
        if let Some(order) = self.link_order.remove(&id) {
            for member in order {
                self.link_of.remove(&member);
            }
        }
        if let Some(&root) = self.link_of.get(&id) {
            self.link_of.remove(&id);
            if root == id {
                return;
            }
            if let Some(order) = self.link_order.get_mut(&root) {
                order.retain(|member| *member != id);
                if order.is_empty() {
                    self.link_order.remove(&root);
                }
            }
        }
    }
}

/// The pin's `Animations`/`AnimationsNames` dictionary pair on one part
/// (`SceneObjectPart.cs` 5996-6076 at Pin10 7dbaf74dd6), as Ferroan holds
/// it once a script has touched it (Q477): the live entries in the .NET
/// `Dictionary`'s enumeration order — insertion order, deleted slots
/// skipped — plus the LIFO free list .NET reuses, the most recently
/// deleted slot first. The probes that settled the order are in
/// docs/found/Q477.md; a plain `Vec` would append a re-added entry where
/// the pin reuses the deleted slot, and the recording's order cases tell
/// the two apart. A deleted slot is `None`; the sequence number rides the
/// entry, as `Animations`' value does, and the name is `AnimationsNames`'
/// value. The pair is written and read together under one lock in the pin
/// (6006, 6047), and here too: one set, never two.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AnimationSet {
    /// The part's slots in array order.
    slots: Vec<Option<ObjectAnimation>>,
    /// Deleted slot indices, most recently deleted first.
    free: Vec<usize>,
}

impl AnimationSet {
    /// The set the load leaves: every stored entry live in blob order and no
    /// deleted slot, as `DeSerializeAnimations` (`SceneObjectPart.cs`
    /// 6152-6197) inserts them.
    fn from_entries(entries: &[ObjectAnimation]) -> Self {
        Self {
            slots: entries.iter().cloned().map(Some).collect(),
            free: Vec::new(),
        }
    }

    /// `Animations.ContainsKey` (6011): any live entry carries the id.
    fn contains(&self, id: Uuid) -> bool {
        self.entries().any(|entry| entry.id == id)
    }

    /// The set plays nothing: `Animations.Count == 0` (6049), the live
    /// entries' absence whether the dictionaries are null or emptied.
    fn plays_nothing(&self) -> bool {
        self.slots.iter().flatten().next().is_none()
    }

    /// `AddAnimation`'s insert (6014-6016): a duplicate id answers false and
    /// changes nothing; otherwise the most recently freed slot takes the
    /// entry, and a set with none freed appends.
    fn add(&mut self, anim: ObjectAnimation) -> bool {
        if self.contains(anim.id) {
            return false;
        }
        match self.free.pop() {
            Some(index) => self.slots[index] = Some(anim),
            None => self.slots.push(Some(anim)),
        }
        true
    }

    /// `RemoveAnimation`'s removal (6031-6036, 6067-6072): the live slot the
    /// id holds becomes a deleted slot and joins the free list's head.
    fn remove(&mut self, id: Uuid) -> bool {
        let Some(index) = self
            .slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|entry| entry.id == id))
        else {
            return false;
        };
        self.slots[index] = None;
        self.free.push(index);
        true
    }

    /// `RemoveAnimation(string)`'s name scan (6057-6064): the first live
    /// slot in enumeration order whose name matches case-insensitively.
    fn find_name(&self, name: &str) -> Option<Uuid> {
        self.slots
            .iter()
            .flatten()
            .find(|entry| same_anim_name(&entry.name, name))
            .map(|entry| entry.id)
    }

    /// The live entries in enumeration order — what `GetAnimations` (6096)
    /// copies out for the packet, what `SerializeAnimations` (6118) writes
    /// to the store, and what `llGetObjectAnimationNames` (16985-16993)
    /// reads the names of.
    fn entries(&self) -> impl Iterator<Item = &ObjectAnimation> + '_ {
        self.slots.iter().flatten()
    }
}

/// `StringComparison.InvariantCultureIgnoreCase` on two animation names
/// (`SceneObjectPart.cs` 6059). ASCII folds exactly; beyond it the lowercase
/// fold is the closest Rust gives to the invariant culture's simple casing,
/// and the residual the Q477 probe records is the U+0130 class, where .NET's
/// invariant fold lowercases to one `i` and Rust's full casing to `i` plus a
/// combining dot (docs/found/Q477.md).
fn same_anim_name(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
}

/// The pin's `UUID.TryParse` on the stop argument (`SceneObjectPart.cs`
/// 6052), the libopenmetaverse grammar the Q477 probes settled
/// (docs/found/Q477.md): surrounding spaces only — a tab, a newline or a
/// non-breaking space is not a space to this parser — then either 32 hex
/// digits or the dashed 8-4-4-4-12 form, in either case. A braced, urn or
/// otherwise styled text answers `None`, as the pin's does, and a parsed id
/// the part does not play stops the call without the name scan (6067-6072),
/// which is why the distinction between a miss and a failed parse matters.
fn parse_stop_key(text: &str) -> Option<Uuid> {
    let text = text.trim_matches(' ');
    let hex = |span: &str| span.bytes().all(|byte| byte.is_ascii_hexdigit());
    let simple = text.len() == 32 && hex(text);
    let dashed = text.len() == 36
        && text.as_bytes()[8] == b'-'
        && text.as_bytes()[13] == b'-'
        && text.as_bytes()[18] == b'-'
        && text.as_bytes()[23] == b'-'
        && hex(&text[..8])
        && hex(&text[9..13])
        && hex(&text[14..18])
        && hex(&text[19..23])
        && hex(&text[24..]);
    if simple || dashed {
        Uuid::parse_str(text).ok()
    } else {
        None
    }
}

/// Where a committed animation list rides: the runtime prim's own field, or
/// a posed insert over the admitted entry the way `store_edit`'s stored
/// branch (3016-3022) writes one. The update block carries no animation, so
/// the block the part already holds rides along unrevised — as the `Stored`
/// variant's `base`, the part the insert revises, which only that branch
/// reads. The box keeps the enum a pair of pointers: `ObjectPart` is wide
/// and the runtime variant carries nothing.
enum AnimTarget {
    Runtime,
    Stored {
        update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
        base: Box<ObjectPart>,
    },
}

/// The names of a part's materialized list, in enumeration order; the null
/// and empty collections both read as the empty list
/// (`LSLSystemAPI.cs` 16988-16989).
fn animation_names_of(animations: Option<&[ObjectAnimation]>) -> Vec<String> {
    animations.map_or_else(Vec::new, |entries| {
        entries.iter().map(|entry| entry.name.clone()).collect()
    })
}

struct PosedPart {
    part: Arc<ObjectPart>,
    update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
}

/// The group a crossing sends, taken when the crossing starts.
pub(crate) struct CrossStart {
    pub root_id: Uuid,
    pub die_at_edge: bool,
    /// `HasGroupChanged`, sent as `modified`.
    pub modified: bool,
    pub group: ObjectGroup,
    /// Every part's local id, root first.
    pub ids: Vec<u32>,
}

/// The region's X and Y size, for `CrossAsyncCompleted`'s clamp.
const REGION_EDGE: [f32; 2] = [256.0, 256.0];

/// `Utils.Clamp(value, 0.5f, size - 0.5f)`. A NaN stays NaN, as in C#.
fn clamp_inside(value: f32, size: f32) -> f32 {
    let max = size - 0.5;
    if value < 0.5 {
        0.5
    } else if value > max {
        max
    } else {
        value
    }
}

/// What [`StoredScene::take_copy_prepare`] computed for one admitted root:
/// the snapshot the copy worker serializes, and the live write the frame
/// applies only once the job is queued. C# narrows the live `RootPart` inside
/// the copy that always runs (`InventoryAccessModule.cs` 538–545), so a job a
/// refused take queue never delivers must narrow nothing.
pub(crate) struct TakePrepare {
    pub group: crate::ObjectGroup,
    commit: Option<TakeCommit>,
}

/// The deferred live write: the narrowed root part and its full update
/// revised at the CRC the adjust already advanced.
struct TakeCommit {
    root: u32,
    part: ObjectPart,
    update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
}

/// What [`StoredScene::add_task_item`] did with one item, as the pin's
/// `AddInventoryItemExclusive` and its caller read the outcome
/// (`SceneObjectPartInventory.cs` 1041-1108 at Pin10, cited by Q452's
/// remote-load handler). The frame answers the trampoline's codes from this:
/// [`TaskItemAdd::Added`] is the passing path's copy landing,
/// [`TaskItemAdd::Cap`] the Ferroan-only refusal code 11, and
/// [`TaskItemAdd::Silent`] the pin's own silent no-add — the item the script
/// asked for never lands, the start the pin's `CreateScriptInstance` would
/// have posted finds no item to rez (`StoreScriptError` "TaskItem ID … could
/// not be found", `SceneObjectPartInventory.cs` 504), no chat is spoken,
/// and the LSL call still reports the pin's success.
pub(crate) enum TaskItemAdd {
    /// The pin's `TryAdd` accepted the item: it is in the part's inventory
    /// under the name `FindAvailableInventoryName` chose, the inventory
    /// serial stepped once for the add and once more for the removal, the
    /// `Scripted` bit set for a script item, the group marked changed and
    /// the addressed part's block revised. The exclusive removal the pin ran
    /// first — and with it the one CRC step the pin's `RemoveInventoryItem`
    /// schedules (1494) — is part of the write; a fresh part adds with none.
    Added,
    /// Ferroan's own cap, the one the pin does not have: the part's task
    /// inventory is at [`MAX_TASK_ITEMS`] and the add would pass it. The
    /// count is reported on `object.task-items` with the remote-load route
    /// before the refusal answers, past the cap as the store load's own
    /// count reads it (`objects.rs` 507-524). An exclusive removal that ran
    /// stands committed, as the pin's removal commits before every abort of
    /// the add (1053 before 1058); the copy is what the cap refuses.
    Cap,
    /// The pin's silent no-add, after any exclusive removal already ran and
    /// committed: `AddInventoryItem`'s length gate
    /// (`SceneObjectPartInventory.cs` 1074-1076) dropped the empty name —
    /// the 256 suffixes ran out (1011-1024) or a free `""` original passed
    /// through unchanged (1012-1013) — or `TryAdd` found the random item id
    /// already taken. Neither is a refusal the script hears; the frame
    /// answers the pin's passing code and posts no start.
    Silent,
}

/// One part's live state as a link or delink commit installs it (Q71). The
/// frame computes the three fields from the C# schedules: the part after the
/// merge or split, its full-update block revised at the CRC the schedules
/// advanced, and the entity-queue flags word the last schedule left. The
/// selection carries over from the part's current state.
pub(crate) struct LinkMember {
    pub part: ObjectPart,
    pub update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
    pub flags: u32,
}

enum EditBack {
    Runtime {
        part: Box<ObjectPart>,
        update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
    },
    Stored {
        parts: Vec<ObjectPart>,
        updates: Vec<Arc<Result<StoredPrimUpdate, PrimUpdateError>>>,
    },
    /// A runtime linkset (Q71): every member's live state stays in the
    /// runtime set, root first as `link_order`.
    Linkset {
        parts: Vec<ObjectPart>,
        updates: Vec<Arc<Result<StoredPrimUpdate, PrimUpdateError>>>,
    },
}

impl EditBack {
    fn root_part_mut(&mut self) -> Option<&mut ObjectPart> {
        match self {
            Self::Runtime { part, .. } => Some(part),
            Self::Stored { parts, .. } | Self::Linkset { parts, .. } => parts.first_mut(),
        }
    }

    /// The gathered part one script write addresses (Q467): the runtime
    /// variant holds the part itself, the linkset variants hold the group with
    /// the root first.
    fn part_mut(&mut self, local_id: u32) -> Option<&mut ObjectPart> {
        match self {
            Self::Runtime { part, .. } => {
                if part.local_id == local_id {
                    Some(part.as_mut())
                } else {
                    None
                }
            }
            Self::Stored { parts, .. } | Self::Linkset { parts, .. } => {
                parts.iter_mut().find(|part| part.local_id == local_id)
            }
        }
    }

    fn root_local(&self) -> u32 {
        match self {
            Self::Runtime { part, .. } => part.local_id,
            Self::Stored { parts, .. } | Self::Linkset { parts, .. } => {
                parts.first().map(|part| part.local_id).unwrap_or(0)
            }
        }
    }

    fn paint(&mut self, links: &[LinkPart]) {
        match self {
            Self::Runtime { part, .. } => {
                if let Some(link) = links.first() {
                    paint_part(part, link, true);
                }
            }
            Self::Stored { parts, .. } | Self::Linkset { parts, .. } => {
                for (part, link) in parts.iter_mut().zip(links) {
                    paint_part(part, link, part.local_id == links[0].local_id);
                }
            }
        }
    }
}

fn paint_part(part: &mut ObjectPart, link: &LinkPart, root: bool) {
    if root {
        part.group_position = link.position;
    }
    part.offset = link.offset;
    part.rotation = link.rotation;
    part.shape.scale = link.scale;
}

fn link_of(part: &ObjectPart) -> LinkPart {
    LinkPart {
        local_id: part.local_id,
        position: part.group_position,
        offset: part.offset,
        rotation: part.rotation,
        scale: part.shape.scale,
    }
}

fn untouched() -> Applied {
    Applied {
        offers: Vec::new(),
        changed: false,
        cross: None,
    }
}

pub(crate) fn copy_update_error(err: &PrimUpdateError) -> PrimUpdateError {
    PrimUpdateError {
        field: err.field,
        length: err.length,
        maximum: err.maximum,
    }
}

/// One part and its shared full-update block, after the runtime lock is dropped.
pub(crate) struct PartView {
    flags: u32,
    pub part: Arc<ObjectPart>,
    pub update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
}

/// Facts the frame needs after it drops the part borrow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PartFacts {
    pub root_local_id: u32,
    /// Owner of the root. `CanDeleteObject` matches the agent against that owner.
    pub owner_id: Uuid,
    pub is_root: bool,
    /// `SceneObjectGroup.IsAttachment` (`m_isAttachment`). The setter is the
    /// only writer, and a group restored from the store never calls it.
    pub attachment: bool,
}

/// The pose facts Q497's position and rotation scene calls read: the addressed
/// part and its group's root, resolved through the same layers — runtime, then
/// the posed overlay, then the admitted snapshot — as [`Self::part_scale`] and
/// [`Self::script_part`], so a pose the part's own script wrote reads back. A
/// hidden or unknown part is absent, and the null host answers for it (Q432c).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PartPose {
    /// The addressed part's `AbsolutePosition` (`SceneObjectPart.cs` 1367): a
    /// root's group position, a child's group position plus its offset turned
    /// by the root's rotation.
    pub world_position: [f32; 3],
    /// The addressed part's `PartLocalPos` (`LSLSystemAPI.cs` 7606): a root's
    /// region position — an attachment's, its `AttachedPos` — a child's
    /// offset.
    pub local_position: [f32; 3],
    /// The addressed part's `GetWorldRotation` (`SceneObjectPart.cs` 2760): a
    /// root's own rotation, a child's the root's times its own.
    pub world_rotation: [f32; 4],
    /// The addressed part's `RotationOffset` (`SceneObjectPart.cs` 997): its
    /// local rotation, a child's relative to the root.
    pub local_rotation: [f32; 4],
    /// The group's region position, `ParentGroup.AbsolutePosition` — the root's
    /// `GroupPosition`.
    pub root_position: [f32; 3],
    /// The root's `GetWorldRotation`, the root's own rotation.
    pub root_rotation: [f32; 4],
    /// Whether the addressed part is the group's root.
    pub is_root: bool,
    /// `SceneObjectGroup.IsAttachment` (`m_isAttachment`).
    pub attachment: bool,
    /// The root's `AttachedPos` (`SceneObjectPart.cs` 302), an attachment's
    /// offset from the attach point.
    pub attached_pos: [f32; 3],
    /// The group's owner id, which `CanRezObject` matches the parcel against.
    pub owner_id: Uuid,
}

/// The [`PartPose`] one part and its root report. `part` is the addressed
/// part, `root` its group's root, and the two are the same part for a root.
fn part_pose_of(part: &ObjectPart, root: &ObjectPart, attachment: bool) -> PartPose {
    let is_root = part.local_id == root.local_id;
    // `AbsolutePosition` (1367): a root stands at its group position, a member
    // at the root's group position plus its offset turned by the root's
    // rotation. The turn is `OffsetPosition * RootPart.RotationOffset`
    // (`Vector3.cs` 1557-1583, the matrix form `obb::rotate_vec` transcribes
    // bit for bit), not the `v + 2w(q×v) + 2(q×(q×v))` rewrite `rotate_offset`
    // makes: the two are equal in exact arithmetic and round differently in
    // float, and `rotate_vec` is the one the pin's operator produces.
    let world_position = if is_root {
        root.group_position
    } else {
        let turned = crate::obb::rotate_vec(part.offset, root.rotation);
        [
            root.group_position[0] + turned[0],
            root.group_position[1] + turned[1],
            root.group_position[2] + turned[2],
        ]
    };
    // `GetWorldRotation` (2760): a root's own, a member's the root's times its
    // own.
    let world_rotation = if is_root {
        part.rotation
    } else {
        crate::obb::quat_mul(root.rotation, part.rotation)
    };
    // `PartLocalPos` (7606): a root's region position — an attachment's, its
    // `AttachedPos` — a member's offset.
    let local_position = if is_root {
        if attachment {
            root.attached_pos
        } else {
            world_position
        }
    } else {
        part.offset
    };
    PartPose {
        world_position,
        local_position,
        world_rotation,
        // `RotationOffset` (997): the part's own local rotation, a member's
        // relative to the root.
        local_rotation: part.rotation,
        root_position: root.group_position,
        root_rotation: root.rotation,
        is_root,
        attachment,
        attached_pos: root.attached_pos,
        owner_id: root.owner_id,
    }
}

/// What the NPC sit paths read from the part a sit names (Q629): the columns
/// of `SceneObjectPart` and of its group that `FindNextAvailableSitTarget`
/// (`ScenePresence.cs` 3438–3481), `PhysicsSit` (3672–3701),
/// `SendSitResponse` (3483–3567), `HandleAgentSit` (3795–3941) and `StandUp`
/// (3334–3436) read at Pin10.
///
/// The read is a copy, not the admitted `Arc`: an admitted group is shared with
/// the simulation service, so a write would copy every group in the region per
/// sit, as [docs/found/Q608.md](../../../docs/found/Q608.md) records for the
/// media read. The sit paths write nothing here either — the occupancy a sit
/// leaves rides the scene, not the part, as `AddSittingAvatar`'s
/// `SitTargetAvatar` write (5863–5875) does in the pin.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SitFacts {
    /// `part.LocalId` (1619's neighbour), the occupancy key and what
    /// `m_requestedSitTargetID` carries (3560).
    pub local_id: u32,
    /// `part.UUID`, which the already-sitting-here check compares (3586–3588).
    pub uuid: Uuid,
    /// `part.IsRoot` (144–147): the reference equality with the group root.
    pub is_root: bool,
    /// `part.LinkNum`, the `LinkNum < 2` fast path of the linkset walk
    /// (3465–3467).
    pub link_num: i32,
    /// `part.IsSitTargetSet` (159–172).
    pub sit_target_set: bool,
    /// `part.SitTargetPosition` (1403–1414), raw and unrotated.
    pub sit_target_position: [f32; 3],
    /// `part.SitTargetOrientation` (1390–1401).
    pub sit_target_rotation: [f32; 4],
    /// `part.SitActiveRange` (1469): negative refuses, above `1e-5` bounds the
    /// sit distance (3489–3498).
    pub sit_active_range: f32,
    /// `part.StandOffset`, which picks `StandUp`'s two pose paths (3368–3412).
    pub stand_offset: [f32; 3],
    /// `part.ScriptedSitOnly`, which a manual sit refuses (3579–3583) and the
    /// linkset walk skips (3459–3460).
    pub scripted_sit_only: bool,
    /// `part.PhysicsShapeType` (1929–1947), which `PhysicsSit`'s no-actor
    /// branch compares against `PhysShapeType.none` = 1 (3683–3685).
    pub physics_shape_type: u8,
    /// `part.AbsolutePosition` (1367–1374), the world position: the root's
    /// group position, and a child's group position plus its offset turned by
    /// the root rotation. `part.GetWorldPosition()` (2747–2753) is the same
    /// read, which `StandUp`'s stand-offset path takes at 3390.
    pub position: [f32; 3],
    /// `part.GroupPosition` (873–897): the group's position, the root's own for
    /// a root and the root's for a child. The no-sit-target pose subtracts it
    /// from `m_pos` (3919).
    pub group_position: [f32; 3],
    /// `part.OffsetPosition` (933–936), added to the pose at 3909.
    pub offset: [f32; 3],
    /// `part.RotationOffset` (997–1010), which turns a child's pose (3905–3906).
    pub rotation: [f32; 4],
    /// `part.GetWorldRotation()` (2760–2765), the stand-offset path's rotation
    /// base (3392).
    pub world_rotation: [f32; 4],
    /// `part.ParentGroup.IsAttachment`, which `HandleAgentSit` refuses
    /// (3808–3815) and `PhysicsSit` refuses (3672–3673). [`Self::describe`]
    /// answers false for every part Ferroan holds — `ObjectAdd` never sets the
    /// flag and a group restored from the store never calls its setter — so the
    /// refusal stands unread until the attachments rows (P2.13a–g, Q571) rez
    /// one.
    pub attachment: bool,
    /// `part.ParentGroup.LocalId` (2026–2029): the root's local id, which the
    /// avatar block's `ParentID` field carries (`LLClientView.cs` 7537–7539).
    pub group_local_id: u32,
    /// `part.ParentGroup.RootPart.RotationOffset` (3361), the stand rotation
    /// base (3362), and the seated world position the `AbsolutePosition`
    /// getter recomposes from it (812–819).
    pub root_rotation: [f32; 4],
    /// `part.ParentGroup.AbsolutePosition` (3362) — `SceneObjectGroup.cs`
    /// 931–934: the root's group position.
    pub group_absolute: [f32; 3],
    /// `part.ParentGroup.Parts` (695–699), root first: the linkset walk at
    /// 3451–3480 and `ScriptedSitOnlyRefusesManualSit` (3636–3647).
    pub group: Vec<GroupSitFacts>,
}

/// One member of the group walk `FindNextAvailableSitTarget` and
/// `ScriptedSitOnlyRefusesManualSit` scan (`ScenePresence.cs` 3451–3480,
/// 3636–3647).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GroupSitFacts {
    /// `LocalId`, the key `SitTargetAvatar` is stored under (5863–5875), so
    /// the walk can read the occupancy of every member it scans.
    pub local_id: u32,
    /// `UUID`, what a walk answers when this member wins (3468, 3480).
    pub uuid: Uuid,
    /// `LinkNum` (3465).
    pub link_num: i32,
    /// `IsSitTargetSet` (3461).
    pub sit_target_set: bool,
    /// `ScriptedSitOnly` (3459–3460), which a manual sit skips.
    pub scripted_sit_only: bool,
    /// `SitActiveRange` (3461), which an available target must not refuse.
    pub sit_active_range: f32,
}

/// One part's stored media, as the `ObjectMedia` capability get reads it
/// (`MoapModule.cs` 295–333 at Pin10). The capability does the face filter,
/// the version choice and the LLSD; this is the scene's half of the read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFacts {
    /// `part.GetNumberOfSides()` (`MoapModule.cs` 295). Not a count read from
    /// stored data: `prim_appearance::number_of_sides` computes it from the
    /// prim type and the cut, hollow and path fields, and the only wide inputs
    /// those are — the two `u16` profile cuts — are divided by 12 500 or
    /// compared with two fixed thresholds, so the result cannot leave −4..=9
    /// whatever a stored row or an archive holds. Nine is a box or an opened
    /// tube with both profile cuts plus the hollow face; eight is the pin's
    /// fixed mesh-sculpt answer; −4 is a closed tube whose two cuts each divide
    /// to five, which this read answers as no faces and the pin answers with an
    /// exception from `new MediaEntry[nsides]` (323) that its handler turns into
    /// the bad request. The test `the_side_count_is_bounded` in
    /// `prim_appearance` enumerates every equivalence class of those inputs
    /// and reaches both ends, so the bound is measured rather than argued and
    /// `region.object-media-llsd` needs no separate id for it.
    pub sides: i32,
    /// `part.Shape.Media` (`MoapModule.cs` 297). `None` is the pin's null
    /// list. An entry is the pin's `MediaEntry`, and `None` inside the list is
    /// its null entry: the object reader never stores one, but a media update
    /// or a `SetMediaEntry` does. The get's reply writes `<undef />` for every
    /// face that is not a stored entry with its `MediaFlags` on: 299 keeps the
    /// array's own nulls and 311 nulls the unflagged faces, so a null entry
    /// answers `<undef />` whatever its flag says.
    pub entries: Option<Vec<Option<crate::payloads::MediaFace>>>,
    /// `TextureEntry.GetFace(face).MediaFlags` for every face below `sides`
    /// (`MoapModule.cs` 307–314), in face order.
    pub flags: Vec<bool>,
    /// `part.MediaUrl` (`MoapModule.cs` 330). Empty when the stored cell is null.
    pub media_url: String,
}

/// What `SoundModule.TriggerSound` and `TriggerSoundLimited` read off
/// `Scene.TryGetSceneObjectPart`'s result. [`StoredScene::sound_target`]
/// builds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SoundTarget {
    /// The addressed part's own local id. A radius write-back names this, not
    /// the root, because `SceneObjectPart.SoundRadius` is a field of the part.
    pub local_id: u32,
    /// `SceneObjectPart.OwnerID`, which `TriggerSoundLimited` sends.
    pub owner_id: Uuid,
    /// `SceneObjectPart.UUID`, the `objectID` `TriggerSoundLimited` sends.
    pub uuid: Uuid,
    /// `SceneObjectPart.ParentGroup.UUID`, the `parentID` it sends.
    pub parent_id: Uuid,
    /// `SceneObjectPart.AbsolutePosition`: the position the distance tests use
    /// and the packet carries.
    pub position: [f32; 3],
    /// `SceneObjectPart.SoundRadius`.
    pub sound_radius: f64,
    /// `SceneObjectGroup.IsAttachment`.
    pub attachment: bool,
    /// `SceneObjectPart.SoundQueueing` (`SceneObjectPart.cs` 278), which
    /// `LoopSound` 335–336 and 357–358 reads to set the `QUEUE` flag bit.
    pub sound_queueing: bool,
}

/// A live linkset's root and the rest of it, children in link order. Owned
/// because a runtime linkset member lives behind the runtime lock (Q71).
/// Test builds only: the production delete and take checks resolve through
/// `link_children` and `with_target`, and the link tests read this.
#[cfg(test)]
pub(crate) struct LiveLinkset {
    pub root: ObjectPart,
    pub children: Vec<ObjectPart>,
}

/// A hidden part of a removed group, for the deleted-update kill conversion.
pub(crate) struct RemovedPart {
    pub root_local_id: u32,
    pub is_root: bool,
}

/// One admitted linkset. Members are the contiguous `parts` slice in link order.
/// Bounds are fixed at admission: a restored part does not move.
#[derive(Clone, Copy)]
pub(crate) struct GroupSpan {
    pub root_local_id: u32,
    pub attachment: bool,
    pub radius: f32,
    pub center: [f32; 3],
    start: usize,
    len: usize,
}

#[derive(Default)]
pub(crate) struct StoredScene {
    pub(crate) groups: Arc<Vec<ObjectGroup>>,
    // Allocation and initial viewer delivery both use this stable link order.
    parts: Vec<PreparedPart>,
    by_local_id: HashMap<u32, usize>,
    by_uuid: HashMap<Uuid, u32>,
    /// Group index → member range. Empty groups stay absent.
    spans: Vec<Option<GroupSpan>>,
    /// In-memory hide. The store row stays. A lookup pretends the part is gone.
    removed: Mutex<HashSet<u32>>,
    /// Every part of a group a crossing has taken (`SceneObjectGroup.inTransit`).
    /// A viewer pass drops their queued updates (`LLClientView.cs` 5070) and
    /// backup skips the root. Its own lock: a viewer pass reads it under the
    /// entity-queue lock.
    transit: Mutex<HashSet<u32>>,
    runtime: Mutex<RuntimeObjects>,
    prim_limits: Option<PrimScaleLimits>,
    physics_limits: PhysicsScaleLimits,
    collidable_prims: bool,
    object_cap: ObjectCap,
    /// `GetRootAgentCount() == 0`. The frame sets this before it stamps a change.
    empty_region: AtomicBool,
    /// Scene persistence window, in ticks. Zero is the refill inside `isTimeToPersist`.
    backup_min: AtomicI64,
    backup_max: AtomicI64,
    /// `m_physicalPrim` as of the last count. A rez, a removal or an edit
    /// clears it, and the next read counts again.
    physical_parts: Mutex<Option<u64>>,
    /// `[Startup] physical_prim = false` (`Scene.PhysicalPrims`, `Scene.cs`
    /// 1010). False, the default, lets a flag edit make an actor physical.
    physical_prims_disabled: AtomicBool,
    /// `Scene.m_linksetCapacity`: the configured `[Startup] LinksetPrims`
    /// (`Scene.cs` 1048). Zero, the default, leaves the D42 hard cap as the
    /// only bound a link runs into (Q71).
    linkset_capacity: AtomicU32,
    /// `Permissions.PropagatePermissions()` for a duplicate's inventory, the
    /// region's resolved value: the `propagate_permissions` key under
    /// enforcement, false under bypass, true without the permissions module
    /// (Q71).
    propagate_permissions: AtomicBool,
    /// `Permissions.BypassPermissions()` for the buy's `SetOwner` fold gate
    /// (`SceneObjectGroup.cs` 3934): the module's `m_bypassPermissions`
    /// (`PermissionsModule.cs` 158), true while server-side object
    /// permissions are off, and true with no module at all, where
    /// `Scene.Permissions.BypassPermissions` finds no handler and answers
    /// true (`Scene.Permissions.cs` 221–233). The region resolves the config
    /// and calls [`Self::set_bypass_permissions`] once at startup (Q711).
    bypass_permissions: AtomicBool,
    /// Parts whose actor a flag edit left apart from their flags
    /// ([`Self::track_actor_edits`]).
    actor_overrides: Mutex<ActorOverrides>,
    /// `DateTime.UtcNow` for `HasGroupChanged` and `IsViewerCachable`.
    clock: viewer_cache::Clock,
    /// How many times [`Self::take_copy_prepare`] ran. Test builds only: the
    /// take refusal tests read it to prove a refused call copies no group.
    #[cfg(test)]
    take_prepared: std::sync::atomic::AtomicUsize,
}

/// One part `GetBoundsRadius` reads. A re-entry enqueues `CancelKill`, so the
/// stored flags are not part of this view.
pub(crate) struct CullMember {
    pub local_id: u32,
    pub uuid: Uuid,
    pub is_root: bool,
}

/// A live linkset in link order, for `CheckGroupsInView`.
pub(crate) struct CullGroup {
    pub root_local_id: u32,
    pub root_uuid: Uuid,
    pub group_position: [f32; 3],
    /// `IsAttachmentCheckFull`'s shape half: primitive pcode and a nonzero state.
    /// The group flag is not in it; see the construction site.
    pub attachment: bool,
    pub physical: bool,
    /// `GetBoundsRadius`, cached at admission.
    pub radius: f32,
    /// `getCenterOffset`, cached at admission.
    pub center: [f32; 3],
    pub members: Vec<CullMember>,
}

/// One part of `GetBoundsRadius`: offset, scale, and whether it is the root.
pub(crate) struct BoundsPart {
    pub offset: [f32; 3],
    pub scale: [f32; 3],
    pub root: bool,
}

/// `GetBoundsRadius` and `getCenterOffset`. The root contributes nothing to
/// the offset sum and still counts in the average. The center is the root
/// position plus that offset rotated by the root rotation.
pub(crate) fn bounds_radius_and_center(
    root_position: [f32; 3],
    root_rotation: [f32; 4],
    parts: &[BoundsPart],
) -> (f32, [f32; 3]) {
    let mut radius = 0.0f32;
    let mut offset = [0.0f32; 3];
    for part in parts {
        let mut part_r = 0.5 * length3(part.scale);
        if !part.root {
            part_r += length3(part.offset);
            offset[0] += part.offset[0];
            offset[1] += part.offset[1];
            offset[2] += part.offset[2];
        }
        if part_r > radius {
            radius = part_r;
        }
    }
    if parts.len() > 1 {
        let count = parts.len() as f32;
        offset[0] /= count;
        offset[1] /= count;
        offset[2] /= count;
    }
    let rotated = rotate_by_quat(offset, root_rotation);
    (
        radius,
        [
            root_position[0] + rotated[0],
            root_position[1] + rotated[1],
            root_position[2] + rotated[2],
        ],
    )
}

fn length3(value: [f32; 3]) -> f32 {
    (value[0] * value[0] + value[1] * value[1] + value[2] * value[2]).sqrt()
}

/// `SceneObjectGroup.GetGeometricCenter` (`SceneObjectGroup.cs`
/// 6481-6502), which `llGetGeometricCenter` reaches through
/// `SceneObjectPart.GetGeometricCenter` (`SceneObjectPart.cs` 2703-2710):
/// the average of every non-root part's offset, the root contributing
/// nothing to the sum and still counting in the divisor, and zero below two
/// parts. Root-relative and unrotated, which is the `getCenterOffset` half
/// of [`bounds_radius_and_center`] before that function turns it by the root
/// rotation and adds the root position. `parts` is the group's live parts,
/// root first; the root is found by local id, as the pin finds it by
/// reference to `RootPart`.
pub(crate) fn geometric_center(parts: &[ObjectPart]) -> [f32; 3] {
    let Some(root_id) = parts.first().map(|root| root.local_id) else {
        return [0.0; 3];
    };
    if parts.len() < 2 {
        return [0.0; 3];
    }
    let mut centre = [0.0f32; 3];
    for part in parts {
        if part.local_id == root_id {
            continue;
        }
        centre[0] += part.offset[0];
        centre[1] += part.offset[1];
        centre[2] += part.offset[2];
    }
    // The pin divides by `parts.Length`, the root included, so the average
    // is over every part and not over the ones it summed.
    let count = parts.len() as f32;
    for value in centre.iter_mut() {
        *value /= count;
    }
    centre
}

/// `SceneObjectGroup.GetBoundingBox` (`SceneObjectGroup.cs` 2461-2526), the
/// box `llGetBoundingBox` answers (`LSLSystemAPI.cs` 11578). A third
/// algorithm beside [`bounds_radius_and_center`]'s sphere and centre and
/// `coalesced`'s world box: it seeds from the root's own half scale,
/// axis-aligned and unrotated, then extends for every other part by that
/// part's offset plus its half scale dotted with the absolute values of its
/// **own** rotation axes — `RotationOffset`, not the world rotation, so a
/// linkset is measured in the root's frame and the root's rotation never
/// enters. `ObjectPart`'s offset, scale and rotation are the pin's
/// `OffsetPosition`, `Scale` and `RotationOffset`, and the axes are
/// `Matrix4.CreateFromQuaternion`'s `AtAxis`, `LeftAxis` and `UpAxis` as
/// [`crate::inventory_rez::matrix_axes`] reads them, the same three
/// `GetAxisAlignedBoundingBoxRaw` uses. `parts` is the group's live parts,
/// root first.
pub(crate) fn group_bounding_box(root: &ObjectPart, parts: &[ObjectPart]) -> ([f32; 3], [f32; 3]) {
    let root_half = [
        root.shape.scale[0] * 0.5,
        root.shape.scale[1] * 0.5,
        root.shape.scale[2] * 0.5,
    ];
    let mut low = [-root_half[0], -root_half[1], -root_half[2]];
    let mut high = root_half;
    for part in parts {
        if part.local_id == root.local_id {
            continue;
        }
        let half = [
            part.shape.scale[0] * 0.5,
            part.shape.scale[1] * 0.5,
            part.shape.scale[2] * 0.5,
        ];
        for (index, axis) in crate::inventory_rez::matrix_axes(part.rotation)
            .into_iter()
            .enumerate()
        {
            let extent =
                axis[0].abs() * half[0] + axis[1].abs() * half[1] + axis[2].abs() * half[2];
            let centre = part.offset[index];
            if centre - extent < low[index] {
                low[index] = centre - extent;
            }
            if centre + extent > high[index] {
                high[index] = centre + extent;
            }
        }
    }
    (low, high)
}

/// .NET's `Math.Min` for floats, as the pin's two factor folds read it
/// (Q498). The probe is committed: `tools/scale-fold-oracle` transcribes
/// the pin's two fold expressions, hard-checks the runtime, reproduces
/// the recording's eight fold answers bit for bit, and then prints the
/// corners below (`dotnet run --project tools/scale-fold-oracle --
/// fixtures/script-oracle`). Probed on .NET 10.0.14 — the runtime the
/// script oracle builds against — on 14 December 2026, and in agreement
/// with Q345's probe of the two zeros (`docs/found/Q345.md`) and with
/// `vehicle_math`'s `dotnet_min_f`: a NaN operand passes through with its
/// payload and its sign, the first NaN argument answering when both are
/// NaN; a min of two zeros answers `-0` when either argument carries the
/// negative sign and `+0` only when both are `+0`; otherwise the smaller.
/// It is not IEEE `minNum`, which answers the non-NaN operand, and not
/// Rust's `min`, which answers the non-NaN operand too — the zero-tie
/// `-0` alone the two share (probed: Rust 1.100.0's `min` answers `-0`
/// for both zero orders). The folds below keep the pin's own argument
/// order regardless.
fn net_min(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if a == 0.0 && b == 0.0 {
        return if a.is_sign_negative() || b.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    if a < b { a } else { b }
}

/// `(float)Math.Round(value, 5)` (`LSLSystemAPI.cs` 2090 and 2108 at Pin10,
/// Q498): the float widens to the double .NET rounds, to the nearest value
/// at five decimal places with ties to even — .NET's default
/// `MidpointRounding.ToEven` — and the double casts back. A NaN and an
/// infinity pass through, as `Math.Round` answers them. The scaled product
/// of the pin's own shape; no recorded value lands on a tie, so the tie rule
/// and the scale-then-round error both stay unreachable from a recording
/// (`docs/found/Q498.md`) — the unit test pins the tie rule directly instead,
/// with probe-confirmed ties (0.015625 → 0.01562, -0.015625 → -0.01562).
fn round5(value: f32) -> f32 {
    let wide = f64::from(value);
    if wide.is_nan() || wide.is_infinite() {
        return value;
    }
    let scaled = wide * 1e5;
    let rounded = scaled.round_ties_even();
    let unscaled = rounded / 1e5;
    unscaled as f32
}

/// The pin's `llGetMaxScaleFactor` fold (`LSLSystemAPI.cs` 2077-2091 at
/// Pin10, Q498): the smallest maximum factor `llScaleByFactor` could use —
/// `64 / axis` folded over every part with [`net_min`], the pin's own nesting
/// — and the fold rounded to five places. The untouched maximum is the
/// sentinel: a group whose every axis is zero divides to infinity, which
/// `Math.Min` never takes below `float.MaxValue`, and the pin answers 1. A
/// NaN axis divides to NaN, which [`net_min`] passes through, so the
/// part's fold — and with it the answer — is NaN, exactly as the probe of
/// the pin's own fold expression answers; the sentinel survives only while
/// the fold stays at `float.MaxValue`, and NaN never does.
pub(crate) fn max_scale_factor(parts: &[ObjectPart]) -> f32 {
    let mut max_factor = f32::MAX;
    for part in parts {
        let scale = part.shape.scale;
        let fx = 64.0 / scale[0];
        let fy = 64.0 / scale[1];
        let fz = 64.0 / scale[2];
        let part_min = net_min(fx, net_min(fy, fz));
        max_factor = net_min(max_factor, part_min);
    }
    if max_factor == f32::MAX {
        1.0
    } else {
        round5(max_factor)
    }
}

/// The pin's `llGetMinScaleFactor` fold (`LSLSystemAPI.cs` 2092-2109 at
/// Pin10, Q498): the smallest factor `llScaleByFactor` could use before some
/// axis drops under 0.01 — `axis / 0.01` folded over every part with
/// [`net_min`], and the fold's reciprocal rounded to five places. The
/// untouched maximum, and any fold at or below zero — a zero or negative axis
/// lands there — answer 1, as the pin's guard does; a NaN axis folds to NaN
/// through [`net_min`], passes the guard (both of its tests are false) and
/// answers the rounded reciprocal's NaN, exactly as the probe of the pin's
/// own fold expression answers.
pub(crate) fn min_scale_factor(parts: &[ObjectPart]) -> f32 {
    let mut min_factor = f32::MAX;
    for part in parts {
        let scale = part.shape.scale;
        let fx = scale[0] / 0.01;
        let fy = scale[1] / 0.01;
        let fz = scale[2] / 0.01;
        let part_min = net_min(fx, net_min(fy, fz));
        min_factor = net_min(min_factor, part_min);
    }
    if min_factor == f32::MAX || min_factor <= 0.0 {
        1.0
    } else {
        round5(1.0 / min_factor)
    }
}

fn group_spans(groups: &[ObjectGroup], parts: &[PreparedPart]) -> Vec<Option<GroupSpan>> {
    let mut spans = vec![None; groups.len()];
    let mut index = 0;
    while index < parts.len() {
        let group_index = parts[index].group;
        let start = index;
        while index < parts.len() && parts[index].group == group_index {
            index += 1;
        }
        let Some(group) = groups.get(group_index) else {
            continue;
        };
        let Some(root) = group.parts.first() else {
            continue;
        };
        let slice = &parts[start..index];
        let bounds: Vec<BoundsPart> = slice
            .iter()
            .filter_map(|prepared| {
                let part = group.parts.get(prepared.part)?;
                Some(BoundsPart {
                    offset: part.offset,
                    scale: part.shape.scale,
                    root: prepared.part == 0,
                })
            })
            .collect();
        let (radius, center) =
            bounds_radius_and_center(root.group_position, root.rotation, &bounds);
        spans[group_index] = Some(GroupSpan {
            root_local_id: root.local_id,
            attachment: root.shape.pcode == 9 && root.shape.state != 0,
            radius,
            center,
            start,
            len: slice.len(),
        });
    }
    spans
}

/// One script field write, as the pin's `Prim*` helpers and sit-flag setter
/// leave it (Q506). The float text's cut to the 254-byte cap (the
/// `osUTF8(254)` the setter builds) happens in [`StoredScene::apply_script_field`];
/// the color arrives packed as the ARGB `SetText` computes, because its clamp
/// and packing are `PrimSetText`'s and `SetText`'s argument work, not the
/// stored field's.
pub(crate) enum ScriptFieldEdit {
    /// `PrimSetText` + `SceneObjectPart.SetText`: the floating text and its
    /// ARGB color.
    Text { text: String, color: u32 },
    /// `llSetTouchText`: the context-menu touch label.
    TouchText { text: String },
    /// `llSetSitText`: the context-menu sit label.
    SitText { text: String },
    /// `PrimSetClickAction`, the PAY fallback already applied by the frame
    /// (Ferroan has no declared-event mask to check).
    ClickAction { action: u8 },
    /// `AddNewParticleSystem`'s bytes — or the empty vector
    /// `RemoveParticleSystem` stores for the empty rules list.
    Particles { blob: Vec<u8> },
    /// `PartSetSitFlags`: the two property bits and the stored mask.
    SitFlags { flags: i32 },
    /// `SoundModule.LoopSound` (`SoundModule.cs` 338–342, 360–364): the part's
    /// `Sound`, `SoundGain` and `SoundFlags`, and its `SoundRadius` when the
    /// pin wrote `MaxDistance` back over a zero. `radius` is `None` when the
    /// part's radius was not zero and the pin left it standing.
    ///
    /// The gain arrives already as the `double` the pin stores — `LoopSound`
    /// clamps nothing — and the flags are the word [`crate::sound`] built from
    /// the pin's own enum.
    Sound {
        sound: Uuid,
        gain: f64,
        flags: u8,
        radius: Option<f64>,
    },
}

/// What one script field write did: the `ScheduleFullUpdate` counts as CRC
/// steps and the `SendPropertiesToAllClients` parts. Empty when the part was
/// gone or hidden — the pin's null host runs nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScriptWriteEffect {
    /// `(local id, ScheduleFullUpdate increments)` — the frame offers a full
    /// update where the count is non-zero, as `offer_flag_effect` does for
    /// the flag path.
    pub crc_delta: Vec<(u32, u32)>,
    /// Parts whose `SendPropertiesToAllClients` runs (the two labels).
    pub properties: Vec<u32>,
}

impl ScriptWriteEffect {
    fn none() -> Self {
        Self {
            crc_delta: Vec::new(),
            properties: Vec::new(),
        }
    }
}

/// The part state Q506's replay test reads back through the frame: the fields
/// the recording compares, with the sit flags computed as `llGetLinkSitFlags`
/// would answer them.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PartState {
    pub text: Vec<u8>,
    pub color: u32,
    pub touch_name: Vec<u8>,
    pub sit_name: Vec<u8>,
    pub click_action: u8,
    pub particles: Vec<u8>,
    /// The part's texture-animation blob (Q432d's worked example, Q500's
    /// row): the 16 bytes the pin's `AddTextureAnimation` stores, empty
    /// when the mode is `ANIM_OFF` — the recording reads the pin's own
    /// `TextureAnimation` property, the replay this.
    pub texture_animation: Vec<u8>,
    pub allow_unsit: bool,
    pub scripted_sit_only: bool,
    pub sit_flags_stored: i32,
    pub sit_target_active: bool,
    pub sit_flags: i32,
    /// The live wire CRC — the pin's `PseudoCRC` counterpart, advanced by
    /// every scheduled full update (`ScheduleFullUpdate` 3402-3408 counts
    /// them; `revise_steps` carries the same steps here). `None` when the
    /// part's update block could not be built, which no recording section
    /// produces.
    pub crc: Option<u32>,
}

/// The rotation, spin and look-at state Q467's replay test reads back through
/// the frame: the fields the recording compares — the stored rotation bits,
/// the stored angular velocity bits and the addressed part's look-at arm,
/// which a child answers as the defaults, as the pin's `TryGetLookAt` does for
/// the part itself (770-776). Tests only.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PartLookAtState {
    pub rotation: [f32; 4],
    pub angular_velocity: [f32; 3],
    pub look_at: LookAtArm,
}

impl StoredScene {
    pub(crate) fn admit(
        mut groups: Arc<Vec<ObjectGroup>>,
        limits: Option<PrimScaleLimits>,
        physics: PhysicsScaleLimits,
        collidable_prims: bool,
        compress: bool,
        mut allocate: impl FnMut() -> u32,
    ) -> Self {
        let mut parts = Vec::new();
        let mut by_local_id = HashMap::new();
        let mut by_uuid = HashMap::new();
        let mut link_order = Vec::new();
        for (group_index, group) in Arc::make_mut(&mut groups).iter_mut().enumerate() {
            // `IsAttachmentCheckFull()`'s flag half is false here: a group
            // admitted from storage has no `m_isAttachment` yet, and the registry
            // this would read is built after `admit` (Q571a). The shape half is
            // inside `viewer_cachable`. P2.13f's crossing receiver is the path
            // that seats a restored group and will pass the live fact.
            let cachable = crate::compressed_update::viewer_cachable(group, false);
            let Some((root, children)) = group.parts.split_first() else {
                continue;
            };
            let permissions = LinksetUpdateFlags::from_parts(root, children);
            // IsAttachmentCheckFull recognizes a stored primitive with a nonzero
            // attachment state. Vegetation uses State to identify its species.
            let attachment = root.shape.pcode == 9 && root.shape.state != 0;
            let root_flags = root.flags;
            let physical_root = collidable_prims
                && root_flags & PHYSICS != 0
                && root.shape.path_curve != FLEXIBLE
                && !attachment;
            let root_id = allocate();
            let mut full = FULL_UPDATE;
            // PartsInLinkOrder keeps the root first and breaks ties by storage
            // order. The store-facing group retains its original array.
            link_order.clear();
            link_order.extend(0..group.parts.len());
            link_order.sort_by_key(|&index| (index != 0, group.parts[index].link_num));
            for &index in &link_order {
                let part = &mut group.parts[index];
                // ClampPrimSize, when enabled, clamps every part to the nonphysical
                // limits. AttachToScene then ClampScales each part that would get an actor.
                if let Some(limits) = limits {
                    limits.apply(&mut part.shape.scale);
                }
                if actor_clamps_scale(part, index == 0, root_flags, attachment, collidable_prims) {
                    let physical = root_flags & PHYSICS != 0;
                    let (min, max) = if physical {
                        (physics.phys_min, physics.phys_max)
                    } else {
                        (physics.nonphys_min, physics.nonphys_max)
                    };
                    clamp_scale(&mut part.shape.scale, min, max);
                }
                let (mesh_flags, probe) =
                    crate::xml::shape_update_entries(&part.shape.extra_params);
                if index == 0 {
                    part.local_id = root_id;
                    part.parent_id = 0;
                    if mesh_flags {
                        full = FULL_UPDATE_WITH_ANIM;
                    }
                } else {
                    part.local_id = allocate();
                    part.parent_id = root_id;
                }
                let overrides = part
                    .shape
                    .materials
                    .as_ref()
                    .and_then(|m| m.overrides.as_ref())
                    .is_some_and(|entries| !entries.is_empty());
                let update_flags = if part.animations.is_some() {
                    full
                } else {
                    FULL_UPDATE
                };
                let flags = if overrides && !probe {
                    update_flags | MATERIAL_OVR
                } else {
                    update_flags
                };
                let update = Arc::new(StoredPrimUpdate::from_stored_part(
                    part,
                    &permissions,
                    part.local_id,
                    root_id,
                    compress,
                    compress && cachable,
                    // A group admitted from storage has no `m_isAttachment`: the
                    // registry this reads is built after `admit`, and nothing
                    // marks a restored group until the attach writer does
                    // (Q571a). P2.13f's crossing receiver is the path that will
                    // seat a restored group, and it will pass the live fact.
                    false,
                ));
                let snapshot = Arc::new(part.clone());
                by_uuid.insert(part.uuid, part.local_id);
                by_local_id.insert(part.local_id, parts.len());
                parts.push(PreparedPart {
                    group: group_index,
                    part: index,
                    flags,
                    physical_root,
                    update,
                    snapshot,
                });
            }
        }
        let spans = group_spans(&groups, &parts);
        Self {
            groups,
            parts,
            by_local_id,
            by_uuid,
            spans,
            removed: Mutex::new(HashSet::new()),
            transit: Mutex::new(HashSet::new()),
            runtime: Mutex::new(RuntimeObjects::default()),
            prim_limits: limits,
            physics_limits: physics,
            collidable_prims,
            object_cap: ObjectCap::default(),
            empty_region: AtomicBool::new(false),
            backup_min: AtomicI64::new(0),
            backup_max: AtomicI64::new(0),
            physical_parts: Mutex::new(None),
            physical_prims_disabled: AtomicBool::new(false),
            linkset_capacity: AtomicU32::new(0),
            propagate_permissions: AtomicBool::new(true),
            bypass_permissions: AtomicBool::new(true),
            actor_overrides: Mutex::new(ActorOverrides::default()),
            clock: viewer_cache::Clock::default(),
            #[cfg(test)]
            take_prepared: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// The ticks `IsViewerCachable` compares against and `HasGroupChanged`
    /// stamps: one clock for both sides of the five-minute eligibility.
    pub(crate) fn now_ticks(&self) -> i64 {
        self.clock.now()
    }

    /// Pin the cache clock so a test drives the eligibility age across the
    /// five-minute boundary. `0` reads the real clock again.
    #[cfg(test)]
    pub(crate) fn pin_clock_ticks(&self, ticks: i64) {
        self.clock.pin(ticks);
    }

    /// `Scene.PhysicalPrims`, from `[Startup] physical_prim` (default true).
    /// Off, a flag edit still stores the physics flag, but
    /// `DoPhysicsPropertyUpdate` returns before the actor turns physical and
    /// before `AddPhysicalPrim` (`SceneObjectPart.cs` 2499–2500). A restore or
    /// a rez still gives a physical actor (`AddToPhysics`, 5115–5119).
    pub(crate) fn set_physical_prims(&self, enabled: bool) {
        let _recount = PhysicalRecount(&self.physical_parts);
        self.physical_prims_disabled
            .store(!enabled, Ordering::Relaxed);
    }

    /// `Scene.m_linksetCapacity`, from `[Startup] LinksetPrims` (default 0).
    /// The region calls this once at startup, before logins. Zero leaves the
    /// D42 hard cap as the only bound (Q71).
    pub(crate) fn set_linkset_capacity(&self, capacity: u32) {
        self.linkset_capacity.store(capacity, Ordering::Relaxed);
    }

    /// The configured linkset capacity a link plan reads.
    pub(crate) fn linkset_capacity(&self) -> u32 {
        self.linkset_capacity.load(Ordering::Relaxed)
    }

    /// `Permissions.PropagatePermissions()` for a duplicate's inventory. The
    /// region resolves the config key, the bypass flag and the missing
    /// permissions module, and calls this once at startup (Q71).
    pub(crate) fn set_propagate_permissions(&self, propagate: bool) {
        self.propagate_permissions
            .store(propagate, Ordering::Relaxed);
    }

    /// The resolved `PropagatePermissions()` a duplicate plan reads.
    pub(crate) fn propagate_permissions(&self) -> bool {
        self.propagate_permissions.load(Ordering::Relaxed)
    }

    /// `Permissions.BypassPermissions()` for the buy's `SetOwner` fold gate
    /// and the contents move's removal gate. The region resolves the config
    /// and calls this once at startup, before logins (Q711).
    pub(crate) fn set_bypass_permissions(&self, bypass: bool) {
        self.bypass_permissions.store(bypass, Ordering::Relaxed);
    }

    /// The resolved `BypassPermissions()` the buy path reads.
    pub(crate) fn bypass_permissions(&self) -> bool {
        self.bypass_permissions.load(Ordering::Relaxed)
    }

    fn actor_overrides(&self) -> MutexGuard<'_, ActorOverrides> {
        self.actor_overrides
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `UpdatePrimFlags` for each part of an edited group
    /// (`SceneObjectPart.cs` 4930–5020), tracked where the actor stops
    /// following the flags:
    ///
    /// - A part whose flags did not change returns at once (4937–4941).
    /// - A part the flags leave without an actor loses it (4974–4983).
    /// - A part with no actor gets one through `AddToPhysics(UsePhysics)`,
    ///   physical when the edit asks for physics (4988–4998, 5115–5119).
    /// - With `physical_prim` off, `DoPhysicsPropertyUpdate` returns before
    ///   an existing actor turns physical, and before its phantom state is
    ///   copied from the flags (2499–2500, 2564–2566).
    /// - Clearing physics on a physical actor whose own phantom state is set
    ///   removes the actor unless it detects volume (2513–2523), whatever the
    ///   flags now say. The next edit that keeps an actor makes a new one.
    ///   A restored volume detector's actor is phantom even with the Phantom
    ///   flag clear (2350–2360), so clearing physics and volume detection
    ///   together removes it too.
    fn track_actor_edits(&self, before: &[ObjectPart], after: &[ObjectPart]) {
        let (Some(before_root), Some(after_root)) = (before.first(), after.first()) else {
            return;
        };
        let collidable = self.collidable_prims;
        let disabled = self.physical_prims_disabled.load(Ordering::Relaxed);
        let attachment = |root: &ObjectPart| root.shape.pcode == 9 && root.shape.state != 0;
        let (before_attachment, after_attachment) =
            (attachment(before_root), attachment(after_root));
        let use_physics = after_root.flags & PHYSICS != 0;
        let set_phantom = after_root.flags & PHANTOM != 0;
        let mut overrides = self.actor_overrides();
        for (index, (previous, part)) in before.iter().zip(after.iter()).enumerate() {
            let is_root = index == 0;
            let id = part.local_id;
            let keeps_actor = actor_clamps_scale(
                part,
                is_root,
                after_root.flags,
                after_attachment,
                collidable,
            );
            if !keeps_actor {
                overrides.forget(id);
                continue;
            }
            if !flag_edit_changes(previous, part) {
                continue;
            }
            let had_actor = actor_clamps_scale(
                previous,
                is_root,
                before_root.flags,
                before_attachment,
                collidable,
            );
            let actor = overrides.actor(previous, had_actor, before_root.flags);
            let next = match actor {
                Actor::None if use_physics => Actor::Physical {
                    phantom: set_phantom,
                },
                Actor::None => Actor::Nonphysical,
                current if disabled && use_physics => current,
                Actor::Physical { phantom } if !use_physics => {
                    if phantom && !prim_volume(part) {
                        Actor::None
                    } else {
                        Actor::Nonphysical
                    }
                }
                _ if use_physics => Actor::Physical {
                    phantom: set_phantom,
                },
                _ => Actor::Nonphysical,
            };
            overrides.record(part, next, after_root.flags);
        }
    }

    /// Link-order parts of every live group, for `CheckGroupsInView`.
    ///
    /// A hidden group is omitted. Restored groups have no sitters and no
    /// crossing hide, so those C# skips do not apply here. The walk is one
    /// slice per admitted group.
    pub(crate) fn cull_groups(&self) -> Vec<CullGroup> {
        let mut groups = Vec::new();
        for index in 0..self.spans.len() {
            if let Some(group) = self.cull_group_at(index) {
                groups.push(group);
            }
        }
        groups
    }

    /// Admission bounds for the linkset that contains `local_id`. A runtime
    /// prim or linkset member has none: a runtime linkset is not culled, as a
    /// rezzed group is not (Q71).
    pub(crate) fn group_span(&self, local_id: u32) -> Option<GroupSpan> {
        if self.hidden(local_id) {
            return None;
        }
        if self.runtime().parts.contains_key(&local_id) {
            return None;
        }
        let entry = self.parts.get(*self.by_local_id.get(&local_id)?)?;
        self.spans.get(entry.group)?.as_ref().copied()
    }

    /// The linkset that contains `local_id`, or nothing when that part is hidden.
    pub(crate) fn cull_group(&self, local_id: u32) -> Option<CullGroup> {
        if self.hidden(local_id) {
            return None;
        }
        let entry = self.parts.get(*self.by_local_id.get(&local_id)?)?;
        self.cull_group_at(entry.group)
    }

    fn cull_group_at(&self, group_index: usize) -> Option<CullGroup> {
        let span = self.spans.get(group_index)?.as_ref()?;
        let group = self.groups.get(group_index)?;
        let root = group.parts.first()?;
        if self.hidden(root.local_id) {
            return None;
        }
        if self.runtime().parts.contains_key(&root.local_id) {
            // The group was merged into a runtime linkset or delinked into
            // runtime solos, so every part left the admitted structure. A
            // runtime linkset is not culled, as a rezzed group is not (Q71).
            return None;
        }
        let mut members = Vec::with_capacity(span.len);
        let mut physical = false;
        for prepared in &self.parts[span.start..span.start + span.len] {
            let Some(part) = group.parts.get(prepared.part) else {
                continue;
            };
            if prepared.part == 0 {
                physical = prepared.physical_root;
            }
            members.push(CullMember {
                local_id: part.local_id,
                uuid: part.uuid,
                is_root: prepared.part == 0,
            });
        }
        Some(CullGroup {
            root_local_id: span.root_local_id,
            root_uuid: root.uuid,
            group_position: root.group_position,
            // `IsAttachmentCheckFull()`'s shape half alone (816–820). The group
            // flag is deliberately not folded in here: this field feeds
            // `member_entity` (`terse.rs`), whose `PriorityEntity::Prim` is what
            // `best_avatar_responsiveness` answers from (`Prioritizer.cs` 100, 233
            // and 257), and P2.13a's row names eight readers and not that one.
            // `CheckGroupsInView`'s skip and `cull_dequeued` each read the registry
            // themselves. Recorded in `docs/found/Q571a.md`. (Q571a)
            attachment: span.attachment,
            physical,
            radius: span.radius,
            center: span.center,
            members,
        })
    }

    pub(crate) fn initial_parts(&self) -> impl Iterator<Item = (PriorityEntity, u32, u32)> {
        let hidden = self
            .removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let runtime = self.runtime();
        let mut out = Vec::new();
        for prepared in &self.parts {
            let group = &self.groups[prepared.group];
            let root = &group.parts[0];
            let part = &group.parts[prepared.part];
            if hidden.contains(&part.local_id) {
                continue;
            }
            if runtime.parts.contains_key(&part.local_id) {
                // Shadowed by a runtime linkset or a delinked solo: queued
                // through the runtime set below, once (Q71).
                continue;
            }
            let position = runtime
                .posed
                .get(&root.local_id)
                .map(|posed| posed.part.group_position)
                .unwrap_or(root.group_position);
            out.push((
                PriorityEntity::Prim {
                    id: part.uuid,
                    linkset: root.uuid,
                    position,
                    attachment: false,
                    physical: prepared.physical_root,
                },
                part.local_id,
                prepared.flags,
            ));
        }
        for (id, prim) in &runtime.parts {
            // A runtime linkset member queues under its linkset root, as an
            // admitted part queues under its group root (Q71).
            let root_id = runtime.link_of.get(id).copied().unwrap_or(*id);
            let root = runtime
                .parts
                .get(&root_id)
                .map(|root| &root.part)
                .unwrap_or(&prim.part);
            out.push((
                PriorityEntity::Prim {
                    id: prim.part.uuid,
                    linkset: root.uuid,
                    position: root.group_position,
                    attachment: false,
                    physical: false,
                },
                prim.part.local_id,
                prim.flags,
            ));
        }
        out.into_iter()
    }

    /// The priority entity for one queued local id. A stored part uses its
    /// root. A moved root uses the posed group position, the same position
    /// `initial_parts` and the edit offer read. A runtime prim uses its own
    /// id, and a runtime linkset member the linkset root's uuid and position,
    /// the same fields `initial_parts` queues (Q71).
    /// Attachments are not in this store. An unknown id is absent so the
    /// queue walk can continue. Hidden stored parts stay visible to this
    /// walk: the queue already holds them.
    pub(crate) fn priority_entity(&self, local_id: u32) -> Option<PriorityEntity> {
        {
            // A runtime prim, and every member of a runtime linkset, keeps
            // its live state here: a member queues under its linkset root
            // (Q71).
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                let root_id = runtime.link_of.get(&local_id).copied().unwrap_or(local_id);
                let root = runtime.parts.get(&root_id).map(|root| &root.part);
                return Some(PriorityEntity::Prim {
                    id: prim.part.uuid,
                    linkset: root.map_or(prim.part.uuid, |root| root.uuid),
                    position: root.map_or(prim.part.group_position, |root| root.group_position),
                    attachment: false,
                    physical: false,
                });
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let prepared = &self.parts[index];
            let group = &self.groups[prepared.group];
            let root = &group.parts[0];
            let part = &group.parts[prepared.part];
            let root_local = root.local_id;
            let stored_position = root.group_position;
            let id = part.uuid;
            let linkset = root.uuid;
            let physical = prepared.physical_root;
            let position = self
                .runtime()
                .posed
                .get(&root_local)
                .map(|posed| posed.part.group_position)
                .unwrap_or(stored_position);
            return Some(PriorityEntity::Prim {
                id,
                linkset,
                position,
                attachment: false,
                physical,
            });
        }
        None
    }

    /// The full-update flags `RequestPrim` queues. An unknown local id is absent.
    /// `Scene.PacketHandlers.cs` 177–181 adds `MaterialOvr` whenever
    /// `RenderMaterials` is not null, including an empty override list and a
    /// reflection probe. Arrival's flags omit that bit for those parts.
    pub(crate) fn request_update(&self, id: u32) -> Option<(PriorityEntity, u32)> {
        let view = self.view(id)?;
        let mut flags = view.flags & !MATERIAL_OVR;
        if view.part.shape.materials.is_some() {
            flags |= MATERIAL_OVR;
        }
        Some((self.priority_entity(id)?, flags))
    }

    pub(crate) fn view(&self, id: u32) -> Option<PartView> {
        if self.hidden(id) {
            return None;
        }
        // A runtime prim, and every member of a runtime linkset, keeps its
        // live state here. The admitted entry of a shadowed part stays for the
        // counts and the spans; this view wins over it (Q71).
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&id) {
                return Some(PartView {
                    flags: prim.flags,
                    part: Arc::new(prim.part.clone()),
                    update: Arc::clone(&prim.update),
                });
            }
        }
        if let Some(&index) = self.by_local_id.get(&id) {
            // A posed stored part keeps the flags it was admitted with.
            let posed = self.runtime().posed.get(&id).map(|posed| PartView {
                flags: self.parts[index].flags,
                part: Arc::clone(&posed.part),
                update: Arc::clone(&posed.update),
            });
            if let Some(view) = posed {
                return Some(view);
            }
            let entry = &self.parts[index];
            return Some(PartView {
                flags: entry.flags,
                part: Arc::clone(&entry.snapshot),
                update: Arc::clone(&entry.update),
            });
        }
        None
    }

    pub(crate) fn contains(&self, id: u32) -> bool {
        self.view(id).is_some()
    }

    /// The part and its root. A removed id is absent. The root stays `parts[0]`.
    /// A member of a runtime linkset reports the linkset's root (Q71).
    pub(crate) fn parts_of(&self, local_id: u32) -> Option<(Arc<ObjectPart>, Arc<ObjectPart>)> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                let part = Arc::new(prim.part.clone());
                if let Some(&root_id) = runtime.link_of.get(&local_id) {
                    let root = runtime.parts.get(&root_id)?;
                    return Some((Arc::clone(&part), Arc::new(root.part.clone())));
                }
                return Some((Arc::clone(&part), part));
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let entry = self.parts.get(index)?;
            let root_local = self.groups[entry.group].parts[0].local_id;
            let &root_index = self.by_local_id.get(&root_local)?;
            let root = &self.parts[root_index];
            let part = self
                .runtime()
                .posed
                .get(&local_id)
                .map(|posed| Arc::clone(&posed.part))
                .unwrap_or_else(|| Arc::clone(&entry.snapshot));
            let root_part = self
                .runtime()
                .posed
                .get(&root_local)
                .map(|posed| Arc::clone(&posed.part))
                .unwrap_or_else(|| Arc::clone(&root.snapshot));
            return Some((self.with_edits(part), self.with_edits(root_part)));
        }
        None
    }

    /// The group's part local ids, root first, for one worker state read. A
    /// hidden or unknown address is absent, as in [`Self::parts_of`]. A
    /// runtime linkset member resolves to the link order, root first (Q71),
    /// as [`Self::group_local_ids`] does: the pin's group method walks the
    /// whole group its address sits in, and the runtime layer wins over the
    /// admitted entry a merged member still keeps for the counts.
    pub(crate) fn group_locals(&self, local_id: u32) -> Option<Vec<u32>> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(&root_id) = runtime.link_of.get(&local_id) {
                return runtime.link_order.get(&root_id).cloned();
            }
            if runtime.parts.contains_key(&local_id) {
                return Some(vec![local_id]);
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let group = &self.groups[self.parts[index].group];
            return Some(group.parts.iter().map(|part| part.local_id).collect());
        }
        None
    }

    /// The addressed part's group with the root first: the live (posed) part
    /// for each store position, the runtime linkset's live parts in link
    /// order for a member (Q71), or the rezzed prim alone. A hidden or
    /// unknown address is absent.
    ///
    /// The sit walk reads it (Q629): `FindNextAvailableSitTarget` scans
    /// `ParentGroup.Parts` (`ScenePresence.cs` 3451–3480) and
    /// `ScriptedSitOnlyRefusesManualSit` the same array (3636–3647), so a
    /// group is enumerated per sit rather than per viewer update.
    fn group_parts(&self, local_id: u32) -> Option<(Arc<ObjectPart>, Vec<Arc<ObjectPart>>)> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(&root_id) = runtime.link_of.get(&local_id) {
                // A runtime linkset member: the live parts in link order,
                // root first, as the pin's group walk sees them (Q71). The
                // admitted entry of a merged member stays for the counts and
                // the spans; this resolution wins over it.
                let order = runtime.link_order.get(&root_id)?;
                let mut parts = Vec::with_capacity(order.len());
                for id in order {
                    let prim = runtime.parts.get(id)?;
                    parts.push(Arc::new(prim.part.clone()));
                }
                let root = parts.first().cloned()?;
                return Some((root, parts));
            }
            if let Some(prim) = runtime.parts.get(&local_id) {
                let part = Arc::new(prim.part.clone());
                return Some((Arc::clone(&part), vec![part]));
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let group_index = self.parts[index].group;
            let runtime = self.runtime();
            let group = &self.groups[group_index];
            let mut parts = Vec::with_capacity(group.parts.len());
            for stored in &group.parts {
                let part = match runtime.posed.get(&stored.local_id) {
                    Some(posed) => Arc::clone(&posed.part),
                    None => {
                        let part_index = *self.by_local_id.get(&stored.local_id)?;
                        Arc::clone(&self.parts[part_index].snapshot)
                    }
                };
                parts.push(part);
            }
            let root = parts.first().cloned()?;
            return Some((root, parts));
        }
        None
    }

    /// `SceneObjectGroup.GetInertiaData` (`SceneObjectGroup.cs` 6547–6571).
    /// The physical branch — the root carries the `Physics` flag and the
    /// worker reports its actor — forwards the actor's base data: the mass,
    /// the centre of mass minus the position, and zero inertia and aux, as
    /// `PhysicsActor.GetInertiaData` (`PhysicsActor.cs` 631–641) does and the
    /// Jolt module never overrides. The computed branch walks the group's
    /// parts in store order: each part's mass is its actor's mass or zero,
    /// each part's centre is its actor's or its absolute position, the sum is
    /// weighted by `1/total` when the total is not zero (C#'s `Ptot *=
    /// totmass`, which zeroes a massless group without dividing), the group
    /// position comes off, and the result rotates by the conjugate of the
    /// root rotation — the `Vector3 * Quaternion` matrix form
    /// ([`crate::obb::rotate_vec`]), whose association order the recorded
    /// centre bits in `fixtures/regionstore/inertia.json` pin. `states` holds
    /// what the worker reports for the group's part locals.
    pub(crate) fn inertia_data(
        &self,
        local_id: u32,
        states: &HashMap<u32, ferroan_physics::ScenePrimState>,
    ) -> Option<PhysicsInertia> {
        let (root, parts) = self.group_parts(local_id)?;
        let root_state = states.get(&root.local_id);
        if root.flags & PHYSICS != 0
            && let Some(state) = root_state
        {
            return Some(PhysicsInertia {
                mass: state.mass,
                center: [
                    state.center_of_mass[0] - state.position[0],
                    state.center_of_mass[1] - state.position[1],
                    state.center_of_mass[2] - state.position[2],
                ],
                inertia: [0.0; 3],
                rotation: [0.0; 4],
            });
        }
        // The root rotation the C# getter reads (`SceneObjectPart.cs`
        // 997–1010): the live orientation for a root with an actor, unless
        // the shape is the one exception (`Shape.PCode != 9 || Shape.State ==
        // 0`), and the stored rotation otherwise.
        let root_rotation = match root_state {
            Some(state) if root.shape.pcode != 9 || root.shape.state == 0 => state.rotation,
            _ => root.rotation,
        };
        let mut ptot = [0.0f32; 3];
        let mut totmass = 0.0f32;
        for part in &parts {
            let state = states.get(&part.local_id);
            let mass = state.map(|state| state.mass).unwrap_or(0.0);
            let center = state.map(|state| state.center_of_mass).unwrap_or_else(|| {
                // `AbsolutePosition` (`SceneObjectPart.cs` 1367–1374):
                // the root's group position, and a child's group position
                // plus its offset turned by the root rotation.
                if part.local_id == root.local_id {
                    part.group_position
                } else {
                    let turned = rotate_vec(part.offset, root_rotation);
                    [
                        root.group_position[0] + turned[0],
                        root.group_position[1] + turned[1],
                        root.group_position[2] + turned[2],
                    ]
                }
            });
            ptot = [
                ptot[0] + center[0] * mass,
                ptot[1] + center[1] * mass,
                ptot[2] + center[2] * mass,
            ];
            totmass += mass;
        }
        // `TotalMass = GetMass()` sums the same masses before the weight, and
        // `if (totmass == 0) totmass = 0; else totmass = 1 / totmass;` keeps
        // a massless group's sum at zero without dividing.
        let total = totmass;
        let divisor = if totmass == 0.0 { 0.0 } else { 1.0 / totmass };
        ptot = [ptot[0] * divisor, ptot[1] * divisor, ptot[2] * divisor];
        let mut center = [
            ptot[0] - root.group_position[0],
            ptot[1] - root.group_position[1],
            ptot[2] - root.group_position[2],
        ];
        // `CenterOfMass *= Quaternion.Conjugate(in rootRotation)`: the
        // conjugate is the pure sign flip, and the multiply is the matrix
        // form above.
        center = rotate_vec(
            center,
            [
                -root_rotation[0],
                -root_rotation[1],
                -root_rotation[2],
                root_rotation[3],
            ],
        );
        Some(PhysicsInertia {
            mass: total,
            center,
            inertia: [0.0; 3],
            rotation: [0.0; 4],
        })
    }

    pub(crate) fn describe(&self, local_id: u32) -> Option<PartFacts> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if runtime.parts.contains_key(&local_id) {
                // A member reports the linkset's root and owner; a solo runtime
                // prim is its own root (Q71).
                let root_id = runtime.link_of.get(&local_id).copied().unwrap_or(local_id);
                let root = runtime.parts.get(&root_id)?;
                return Some(PartFacts {
                    root_local_id: root_id,
                    owner_id: root.part.owner_id,
                    is_root: local_id == root_id,
                    // `IsAttachment` is `m_isAttachment` (Q571a): the registry the
                    // attach writer fills, read here under the runtime lock already
                    // held. `IsAttachmentCheckFull` (primitive, nonzero state) stays
                    // the physics test.
                    attachment: runtime.attachments.contains_key(&root_id),
                });
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let entry = self.parts.get(index)?;
            let group = &self.groups[entry.group];
            let root = &group.parts[0];
            return Some(PartFacts {
                root_local_id: root.local_id,
                owner_id: root.owner_id,
                is_root: entry.part == 0,
                // `IsAttachment` is `m_isAttachment` (Q571a). A group restored from
                // the store is never an attachment until the attach writer marks it.
                attachment: self.is_attachment(root.local_id),
            });
        }
        None
    }

    /// The addressed part, with the root first in `parts`. A removed id is
    /// absent. A runtime linkset member resolves through the runtime layer (Q71).
    #[cfg(test)]
    pub(crate) fn live_linkset(&self, local_id: u32) -> Option<LiveLinkset> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                if let Some(&root_id) = runtime.link_of.get(&local_id) {
                    let root = runtime.parts.get(&root_id)?.part.clone();
                    let order = runtime.link_order.get(&root_id)?;
                    let children = order
                        .iter()
                        .filter(|id| **id != root_id)
                        .filter_map(|id| runtime.parts.get(id))
                        .map(|prim| prim.part.clone())
                        .collect();
                    return Some(LiveLinkset { root, children });
                }
                let part = prim.part.clone();
                return Some(LiveLinkset {
                    root: part,
                    children: Vec::new(),
                });
            }
        }
        let index = *self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let group = &self.groups[entry.group];
        // The admitted entry must still resolve; a stale index answers None,
        // as the delete check's `?` did before Q213 replaced it.
        group.parts.get(entry.part)?;
        let root = group.parts.first()?.clone();
        let children = group.parts.iter().skip(1).cloned().collect();
        Some(LiveLinkset { root, children })
    }

    /// A queued update whose part was hidden with its group. `ProcessEntityUpdates`
    /// turns the root's update into one kill and drops a child.
    pub(crate) fn removed_part(&self, local_id: u32) -> Option<RemovedPart> {
        if !self.hidden(local_id) {
            return None;
        }
        let index = *self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let root = self.groups[entry.group].parts.first()?;
        Some(RemovedPart {
            root_local_id: root.local_id,
            is_root: entry.part == 0,
        })
    }

    /// Name, owner and world position of a live part. A root is its group
    /// position, including when that part stores a nonzero offset. A child is
    /// the group position plus the root rotation of its offset. A removed id
    /// is absent.
    ///
    /// The uuid resolves as [`Self::local_of_uuid`] does — the stored map
    /// first, the runtime layer second — because the pin's object say reads
    /// the speaker off the script's own host part as it says
    /// (`LSLSystemAPI.cs` 670-677, `HostSimChat`: `m_host.AbsolutePosition`,
    /// `m_host.Name`, `m_host.UUID`), and a prim rezzed in this session is a
    /// live part whose script says under it, existing only in the runtime
    /// layer until the next backup. Before Q450b no say could come from such
    /// a part: region starts ran stored items only, and the rez worker's
    /// first rezzed script say reached nobody through a lookup that answered
    /// `None` for it.
    pub(crate) fn speaker(&self, uuid: Uuid) -> Option<([f32; 3], String, Uuid)> {
        let local_id = self.local_of_uuid(uuid)?;
        {
            // A runtime linkset member or solo reports its live state against
            // its live root (Q71).
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                let root_id = runtime.link_of.get(&local_id).copied().unwrap_or(local_id);
                if let Some(root) = runtime.parts.get(&root_id) {
                    return Some(world_speaker(&prim.part, &root.part));
                }
            }
        }
        let entry = self.parts.get(*self.by_local_id.get(&local_id)?)?;
        let group = &self.groups[entry.group];
        let root = group.parts.first()?;
        let part = group.parts.get(entry.part)?;
        // Pin9 AbsolutePosition returns GroupPosition for a root (`_parentID == 0`).
        let position = if entry.part == 0 {
            root.group_position
        } else {
            let turned = rotate_offset(root.rotation, part.offset);
            [
                root.group_position[0] + turned[0],
                root.group_position[1] + turned[1],
                root.group_position[2] + turned[2],
            ]
        };
        Some((position, part.name.clone(), part.owner_id))
    }

    /// Root local id of a live part. A child and its root share that id, in
    /// either layer: the stored map answers through [`Self::describe`], and the
    /// runtime layer walks `link_of` the way `describe`'s runtime branch does.
    /// A prim rezzed or duplicated this session is absent from `by_uuid` —
    /// [`Self::admit`] is the map's only insert — so answering the part's own
    /// local id names a link member as its own group's root, and the reads that
    /// would miss every runtime link child are the autoreturn sitter set, the
    /// three removal stand-up walks, the properties family's root, the
    /// pay-price lookup (Q707) and the parcel tally's sitting roots (Q656). A
    /// runtime part with no `link_of` entry is a solo and answers its own id,
    /// the reading [`Self::return_candidates`] takes.
    ///
    /// The hidden mark stays out of the runtime branch, although [`Self::describe`]
    /// applies it at its head: the stand-up walks read a seat's part while its
    /// group is leaving, and dropping a hidden part's seat would leave the
    /// sitter the pin stands up (`DeleteGroupFromScene` 3014-3032) seated on a
    /// part that has gone.
    pub(crate) fn root_of_uuid(&self, uuid: Uuid) -> Option<u32> {
        if let Some(local_id) = self.by_uuid.get(&uuid).copied() {
            return self.describe(local_id).map(|facts| facts.root_local_id);
        }
        let runtime = self.runtime();
        let local_id = runtime
            .parts
            .values()
            .find(|prim| prim.part.uuid == uuid)?
            .part
            .local_id;
        Some(runtime.link_of.get(&local_id).copied().unwrap_or(local_id))
    }

    /// What the NPC sit paths read from the part a sit names (Q629), as
    /// [`SitFacts`]. `None` is the pin's missing part: `Scene.GetSceneObjectPart`
    /// (3575) answers null and `HandleAgentRequestSit` returns at 3576,
    /// so an unknown uuid, a removed part and a group the store no longer holds
    /// all refuse the sit without a word.
    pub(crate) fn sit_facts(&self, uuid: Uuid) -> Option<SitFacts> {
        // The uuid resolution, as `media_facts` reads it: the stored map
        // first, the runtime layer second. `describe` refuses a removed part
        // and answers the group root for either layer.
        let local_id = match self.by_uuid.get(&uuid) {
            Some(local_id) => *local_id,
            None => {
                let runtime = self.runtime();
                runtime
                    .parts
                    .values()
                    .find(|prim| prim.part.uuid == uuid)?
                    .part
                    .local_id
            }
        };
        let facts = self.describe(local_id)?;
        let part = self.live_part(local_id)?;
        let root = self.live_part(facts.root_local_id)?;
        let (_, group) = self.group_parts(local_id)?;
        let is_root = root.local_id == part.local_id;
        // `SceneObjectPart.AbsolutePosition` (1367–1374), the read
        // `GetWorldPosition` (2747–2753) gives and `StandUp` takes at 3390.
        let position = if is_root {
            part.group_position
        } else {
            let turned = rotate_vec(part.offset, root.rotation);
            [
                root.group_position[0] + turned[0],
                root.group_position[1] + turned[1],
                root.group_position[2] + turned[2],
            ]
        };
        // `GetWorldRotation` (2760–2765): a root's own offset rotation, a
        // child's turned by the root's.
        let world_rotation = if is_root {
            part.rotation
        } else {
            quat_mul(root.rotation, part.rotation)
        };
        // `GroupPosition` (873–897): the root's own for a root, the root's for
        // a child, and the physics actor's position overrides both when one is
        // held — Ferroan's parts hold none.
        let group_position = if is_root {
            part.group_position
        } else {
            root.group_position
        };
        Some(SitFacts {
            local_id: part.local_id,
            uuid: part.uuid,
            is_root,
            link_num: part.link_num,
            sit_target_set: part.sit_target_active,
            sit_target_position: part.sit_target_position,
            sit_target_rotation: part.sit_target_rotation,
            sit_active_range: part.sit_active_range,
            stand_offset: part.stand_offset,
            scripted_sit_only: part.scripted_sit_only,
            physics_shape_type: part.physics_shape_type,
            position,
            group_position,
            offset: part.offset,
            rotation: part.rotation,
            world_rotation,
            attachment: facts.attachment,
            group_local_id: root.local_id,
            root_rotation: root.rotation,
            group_absolute: root.group_position,
            group: group
                .iter()
                .map(|member| GroupSitFacts {
                    local_id: member.local_id,
                    uuid: member.uuid,
                    link_num: member.link_num,
                    sit_target_set: member.sit_target_active,
                    scripted_sit_only: member.scripted_sit_only,
                    sit_active_range: member.sit_active_range,
                })
                .collect(),
        })
    }

    /// The local id a live part answers to by UUID, `None` when no live part
    /// carries it. A removed part is hidden, as [`Self::speaker`] reads it,
    /// and answers `None`: the scene call's part owner resolves through this
    /// and the null host answers for it (Q432c). A region-start session's
    /// part is an admitted part, which this index covers; a runtime-only
    /// part answers through its local id instead.
    pub(crate) fn local_id_of_uuid(&self, uuid: Uuid) -> Option<u32> {
        let local_id = *self.by_uuid.get(&uuid)?;
        (!self.hidden(local_id)).then_some(local_id)
    }

    /// The scale the addressed part reports to its own script (Q432c's
    /// `llGetScale`: `m_host.Scale`, `LSLSystemAPI.cs` 2033 — the pin's
    /// `m_host` is the part itself, so a child answers the child's scale).
    /// A runtime part reports its live scale; a stored part the state the
    /// edit authority reads and writes (`gather_edit`: the posed overlay
    /// over the admitted snapshot), so a scale the part's own script wrote
    /// reads back. A hidden part is absent, as every live-state read is.
    pub(crate) fn part_scale(&self, local_id: u32) -> Option<[f32; 3]> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return Some(prim.part.shape.scale);
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let part = self
            .runtime()
            .posed
            .get(&local_id)
            .map(|posed| Arc::clone(&posed.part))
            .unwrap_or_else(|| Arc::clone(&entry.snapshot));
        Some(part.shape.scale)
    }

    /// The side count and the parsed texture entry of the addressed part, for
    /// a scene call's colour and alpha reads and writes (Q499):
    /// `GetNumberOfSides` (`SceneObjectPart.cs` 4031 at Pin10 7dbaf74dd6)
    /// through [`crate::prim_appearance::number_of_sides`], and
    /// `Shape.Textures` through [`crate::prim_appearance::parsed_entry`], which
    /// is what the part's own getter answers for bytes that do not parse. The
    /// read is the view the edit authority writes — runtime, then posed, then
    /// snapshot — as [`Self::part_scale`] does, so a colour or an alpha the
    /// part's own script wrote reads back. A hidden part is absent, as every
    /// live-state read is.
    pub(crate) fn part_texture(&self, local_id: u32) -> Option<(i32, TextureEntry)> {
        if self.hidden(local_id) {
            return None;
        }
        let view = self.view(local_id)?;
        Some((
            crate::prim_appearance::number_of_sides(&view.part.shape),
            crate::prim_appearance::parsed_entry(&view.part.shape.texture),
        ))
    }

    /// The side count alone, for the two side-count reads (Q499): the count
    /// `GetNumberOfSides` (`SceneObjectPart.cs` 4031 at Pin10 7dbaf74dd6)
    /// gives without the texture entry those reads do not parse. A hidden or
    /// unknown part is absent, as every live-state read is.
    pub(crate) fn part_sides(&self, local_id: u32) -> Option<i32> {
        if self.hidden(local_id) {
            return None;
        }
        let view = self.view(local_id)?;
        Some(crate::prim_appearance::number_of_sides(&view.part.shape))
    }

    /// The addressed part's `OffsetPosition` (`SceneObjectPart.cs` 928-936
    /// at Pin10), the field `llScaleByFactor` scales on every non-root part
    /// (`LSLSystemAPI.cs` 2070-2071, Q498). The same read authority
    /// [`Self::part_scale`] runs — a runtime part's live state, a stored part
    /// the posed overlay over its admitted snapshot — so a scale the part's
    /// own script wrote reads back, and a hidden part is absent. Tests only:
    /// the Q498 replay compares the recording's child-offset lines through it.
    #[cfg(test)]
    pub(crate) fn part_offset(&self, local_id: u32) -> Option<[f32; 3]> {
        self.view(local_id).map(|view| view.part.offset)
    }

    /// `m_host.AbsolutePosition` and `m_host.GetWorldPosition()` of the
    /// addressed part, the two properties the ground functions read
    /// (`SceneObjectPart.cs` 1367-1374 and 2747-2753 at Pin10, cited by
    /// `llGround` at `LSLSystemAPI.cs` 10133 and by `GroundPoint` at 10202).
    /// For a root and a linkset child the two are the same point. A root
    /// answers its group position for both — its own offset is not read —
    /// and a child's `GroupPosition` getter overwrites the part's own stored
    /// value with the root's before returning it (`SceneObjectPart.cs`
    /// 873-897: `m_groupPosition = ParentGroup.RootPart.GroupPosition`), so
    /// `AbsolutePosition` (the root's group position plus the root-turned
    /// offset) and `GetWorldPosition` (the group's absolute position,
    /// `SceneObjectGroup.cs` 931-934, plus the same turned offset) agree. A
    /// child whose own stored group position differs from the root's — the
    /// link absorb's `LinkNonRootPart` path leaves one — still answers at
    /// the root-relative position, as the pin does; the part's own field is
    /// dead state for both reads. A runtime part reports its live state and
    /// a stored part the state the edit authority reads, as
    /// [`Self::part_scale`] does, and a hidden part is absent.
    ///
    /// The pin's rotation for both is `ParentGroup.RootPart.RotationOffset`,
    /// which for a root without a physics actor is its `GroupRotation` — the
    /// rotation this scene holds. No row of this family places a physical
    /// prim, and the recording carries none.
    ///
    /// The pair is `(absolute, world)`; the two entries are equal for every
    /// part, and each handler reads the entry its pin body names.
    pub(crate) fn part_positions(&self, local_id: u32) -> Option<([f32; 3], [f32; 3])> {
        let (part, root) = self.parts_of(local_id)?;
        if part.local_id == root.local_id {
            return Some((root.group_position, root.group_position));
        }
        let turned = rotate_offset(root.rotation, part.offset);
        let position = [
            root.group_position[0] + turned[0],
            root.group_position[1] + turned[1],
            root.group_position[2] + turned[2],
        ];
        Some((position, position))
    }

    /// The keyframed motion the addressed part carries right now (Q470's
    /// `llSetKeyframedMotion`). The pin holds it on `SceneObjectPart
    /// .KeyframeMotion` (`SceneObjectPart.cs` 434-437, a plain auto-property):
    /// the field the region store persists as a KFM1 blob and the viewer cache
    /// refuses to cache a group with (`compressed_update.rs` 92's
    /// `root.keyframe.is_none()`). A runtime part reports its live motion; an
    /// admitted part reports the motion its own script wrote
    /// (`runtime.keyframe`), over the stored blob the region load read. The
    /// posed overlay is not consulted: a keyframe motion is not a viewer edit,
    /// so no `apply_change` writes one. A hidden part is absent, as every
    /// live-state read is.
    pub(crate) fn part_keyframe(&self, local_id: u32) -> Option<KeyframeMotion> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return prim.part.keyframe.clone();
            }
            if let Some(motion) = runtime.keyframe.get(&local_id) {
                return motion.clone();
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        entry.snapshot.keyframe.clone()
    }

    /// One part's keyframed motion, as `llSetKeyframedMotion` leaves it
    /// (Q470). The pin assigns `SceneObjectPart.KeyframeMotion` and marks no
    /// group changed, so this stamps nothing either and the write reaches a
    /// backup with the next edit that does dirty the root, as in C#. A runtime
    /// part takes the motion on its live part; an admitted part takes it on the
    /// runtime overlay [`Self::part_keyframe`] reads back, the admitted group
    /// staying immutable. A hidden or unknown part changes nothing and answers
    /// false, the pin's null host.
    pub(crate) fn set_keyframe(&self, local_id: u32, motion: Option<KeyframeMotion>) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let stored = self.by_local_id.contains_key(&local_id);
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part.keyframe = motion;
            return true;
        }
        if !stored {
            return false;
        }
        runtime.keyframe.insert(local_id, motion);
        true
    }

    // ── The Q467 look-at and spin writes ─────────────────────────────────
    //
    // The pin's bodies these run: `SceneObjectPart.RotLookAt` (3329-3359 at
    // Pin10) arms the root's APID fields, `SceneObjectGroup.StopLookAt`
    // (3846-3859) and `SceneObjectPart.StopLookAt` (3377-3394) switch a
    // running look-at off and zero the root's spin only when it was active,
    // `SceneObjectPart.UpdateRotation` (5188-5199) through the
    // `RotationOffset` setter (1011-1042) is the script's own rotation write,
    // and `UpdateAngularVelocity`/`ApplyAngularVelocity` (1076-1094) is the
    // spin write. The frame's handlers own the guards the pin runs before
    // them — the null host, the deleted group, `UsesPhysics`,
    // `IsAttachment` — because those read the root's flags and the attach
    // registry, not the part.

    /// `RotLookAt`'s field writes (3345-3358): damping, strength and target
    /// go in whatever they are, and the activation rides the refusal's own
    /// comparison — the pin returns at `APIDStrength <= 0` (3349-3353) after
    /// the fields are written, so a part armed before keeps its active flag,
    /// one never armed stays inactive, and a NaN strength falls through the
    /// comparison and arms with the NaN standing in its field. The actor
    /// writes the pin comments out (3820-3828) have no counterpart, and
    /// `QueueForUpdateCheck` (3358) feeds the per-frame `UpdateLookAt` pump
    /// (5659) this turn does not run: [docs/found/Q467.md] records both
    /// gaps.
    pub(crate) fn arm_look_at(&self, root_id: u32, target: [f32; 4], strength: f32, damping: f32) {
        let mut runtime = self.runtime();
        let arm = runtime.look_at.entry(root_id).or_default();
        arm.damping = damping;
        arm.strength = strength;
        arm.target = target;
        // The pin's own refusal (3349-3353), in the pin's own shape: return
        // at `<= 0` after the fields are written. A NaN strength is
        // incomparable - the comparison false for it - and falls through to
        // the activation, which a `> 0` test would leave below.
        if strength <= 0.0 {
            return;
        }
        arm.active = true;
    }

    /// `StopLookAt`'s switch-off (3389-3393): answers whether the root's
    /// look-at was active and lowers the flag either way. The pin zeroes the
    /// angular velocity only when the part was active, no rotate-drag holds
    /// a spin and no actor-held target was released; the drag never exists
    /// here, and the release answers false every turn — no per-frame pump
    /// gives an actor a rotation target, so `ReleaseRotationTarget` (5783-
    /// 5795) always finds nothing — which leaves the active flag as the
    /// whole condition. The group-level actor switch (3852-3855) is inert
    /// the same turn: no `PhysActor` holds a target.
    pub(crate) fn stop_look_at(&self, root_id: u32) -> bool {
        let mut runtime = self.runtime();
        let Some(arm) = runtime.look_at.get_mut(&root_id) else {
            return false;
        };
        let active = arm.active;
        arm.active = false;
        active
    }

    /// The arm one part's own look-at state reads as, for Q467's replay
    /// read-back: the pin's `TryGetLookAt` (770-776) answers the addressed
    /// part's fields, and only the root is ever armed, so a child answers
    /// the defaults.
    #[cfg(test)]
    pub(crate) fn look_at_arm(&self, local_id: u32) -> LookAtArm {
        self.runtime()
            .look_at
            .get(&local_id)
            .copied()
            .unwrap_or_default()
    }

    /// `UpdateRotation` (5188-5199) through the `RotationOffset` setter
    /// (1011-1042): the raw target is gated against the stored rotation with
    /// C#'s component `!=` — a NaN target differs from anything, a positive
    /// zero does not differ from a negative one — and the stored rotation is
    /// the target normalized by the library's own formula
    /// ([`crate::look_at::normalize_quat`], the setter's `Normalize` at
    /// 1014-1015). The write revises the held block at the CRC
    /// `ScheduleTerseUpdate` (3442-3469) advances and stamps the root the
    /// way `HasGroupChanged` does; the actor writes (1017-1035) have no
    /// counterpart this turn. `false` is the pin's no-write: a hidden or
    /// unknown part, or the gate refusing an equal target.
    pub(crate) fn script_update_rotation(&self, local_id: u32, rot: [f32; 4]) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let Some((_links, mut back)) = self.gather_edit(local_id) else {
            return false;
        };
        let Some(part) = back.part_mut(local_id) else {
            return false;
        };
        if part.rotation == rot {
            return false;
        }
        part.rotation = crate::look_at::normalize_quat(rot);
        self.store_edit(back);
        true
    }

    /// `ApplyAngularVelocity` (1089-1094): the guarded store — the setter's
    /// `IsNanOrInfinity` zeroing (1110-1113, `Util.cs` 673) — and the block
    /// revision and root stamp the pin's `ScheduleTerseUpdate` and
    /// `HasGroupChanged` ride with. The `NotEqual` gate at 1081 and the
    /// rotate-drag's `RecordScriptOmega` refusal (5165-5177) belong to the
    /// caller and to a drag this scene never holds; the actor write
    /// (1109-1113) has no counterpart this turn. `false` is the pin's null
    /// host: a hidden or unknown part.
    pub(crate) fn script_angular_velocity(&self, local_id: u32, omega: [f32; 3]) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let Some((_links, mut back)) = self.gather_edit(local_id) else {
            return false;
        };
        let Some(part) = back.part_mut(local_id) else {
            return false;
        };
        part.angular_velocity = if crate::look_at::is_nan_or_infinity(omega) {
            [0.0, 0.0, 0.0]
        } else {
            omega
        };
        self.store_edit(back);
        true
    }

    /// `StopLookAt`'s zeroing (3391): `AngularVelocity = Vector3.Zero` is a
    /// direct property set — no `ScheduleTerseUpdate`, no `HasGroupChanged` —
    /// so this writes the state and revises, offers and stamps nothing. The
    /// held block keeps the omega it was last revised with, and the next edit
    /// that revises a block carries the zero, as the pin's next scheduled
    /// update does. A runtime part takes the zero on its live field; an
    /// admitted part takes it on the posed overlay over the block it already
    /// holds, the way the animation insert rides one. The setter's actor
    /// write (1109-1113) has no counterpart this turn.
    pub(crate) fn zero_angular_velocity_silent(&self, local_id: u32) {
        if self.hidden(local_id) {
            return;
        }
        {
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&local_id) {
                prim.part.angular_velocity = [0.0; 3];
                return;
            }
        }
        let Some(&index) = self.by_local_id.get(&local_id) else {
            return;
        };
        let Some(entry) = self.parts.get(index) else {
            return;
        };
        let mut runtime = self.runtime();
        let mut part = (*entry.snapshot).clone();
        let mut update = Arc::clone(&entry.update);
        if let Some(posed) = runtime.posed.get(&local_id) {
            part = (*posed.part).clone();
            update = Arc::clone(&posed.update);
        }
        part.angular_velocity = [0.0; 3];
        runtime.posed.insert(
            local_id,
            PosedPart {
                part: Arc::new(part),
                update,
            },
        );
    }

    /// The rotation, spin and look-at state Q467's replay reads back after
    /// the script's calls landed: the part through [`Self::script_part`]'s
    /// resolution, the arm through the runtime map. A hidden or unknown part
    /// is absent, as every live-state read is.
    #[cfg(test)]
    pub(crate) fn part_look_at_state(&self, local_id: u32) -> Option<PartLookAtState> {
        let part = self.script_part(local_id)?;
        Some(PartLookAtState {
            rotation: part.rotation,
            angular_velocity: part.angular_velocity,
            look_at: self.look_at_arm(local_id),
        })
    }

    /// The part a scene call reads render materials and overrides from
    /// (Q505), and the live part Q506's sit-flag, UUID and part-state reads
    /// see: the live runtime part, the posed overlay over the admitted
    /// snapshot, or the snapshot — the resolution [`Self::part_scale`] runs for
    /// `llGetScale`, so a render material or override the part's own script
    /// wrote reads back. A hidden or unknown part is absent, and the null host
    /// answers for it.
    pub(crate) fn script_part(&self, local_id: u32) -> Option<ObjectPart> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return Some(prim.part.clone());
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let part = self
            .runtime()
            .posed
            .get(&local_id)
            .map(|posed| Arc::clone(&posed.part))
            .unwrap_or_else(|| Arc::clone(&entry.snapshot));
        Some((*part).clone())
    }

    /// The grant one script item of the addressed part carries (Q476): the
    /// `TaskInventoryItem.PermsGranter` and `PermsMask` the pin's
    /// `GetInventorySelf` hands to the permission-gated calls
    /// (`LSLSystemAPI.cs` 527-554 at Pin10 — the item the script is stored
    /// in, and only an item whose asset type is `AssetType.LSLText`). `None`
    /// when the part is hidden or unknown, the item is not the part's, or the
    /// item is not a script item: the pin's null item, whose branches the
    /// gated calls answer silent. The resolution is [`Self::script_part`]'s —
    /// runtime first, then the posed overlay over the admitted snapshot, then
    /// the snapshot — without cloning the part: the two words read here are
    /// runtime-only state the stores never keep (`objects::InventoryItem`).
    pub(crate) fn part_item_grant(&self, local_id: u32, item_id: Uuid) -> Option<(Uuid, i32)> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return script_item_grant(&prim.part.items, item_id);
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        {
            let runtime = self.runtime();
            if let Some(posed) = runtime.posed.get(&local_id) {
                return script_item_grant(&posed.part.items, item_id);
            }
        }
        script_item_grant(&entry.snapshot.items, item_id)
    }

    /// The OSSL gate's item facts for one inventory row of the addressed
    /// part (Q533's review round): the row the pin's `OsslItem` names —
    /// `m_host?.Inventory?.GetInventoryItem(m_itemID)` (`LSLSystemAPI.cs`
    /// 11746 at Pin10), the host's inventory row under the item id the
    /// drive's context carries (Q476) — resolved with
    /// [`Self::script_part`]'s order: runtime first, then the posed overlay
    /// over the admitted snapshot, then the snapshot. The four fields are
    /// [`gate_item_facts`]'s, and as there the read makes no asset-type
    /// check — the pin's gate path goes through `GetInventoryItem`, whose
    /// only refusal is a row the part does not hold. `None` when the part is
    /// hidden or unknown or holds no such row: the pin's null item, whose
    /// branches the gate refuses.
    pub(crate) fn script_item_facts(&self, local_id: u32, item_id: Uuid) -> Option<ItemFacts> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return gate_item_facts(&prim.part.items, item_id);
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        {
            let runtime = self.runtime();
            if let Some(posed) = runtime.posed.get(&local_id) {
                return gate_item_facts(&posed.part.items, item_id);
            }
        }
        gate_item_facts(&entry.snapshot.items, item_id)
    }

    /// The root's `PrimFlags.Physics` bit for the addressed part, as
    /// `ParentGroup.UsesPhysics` reads it (`SceneObjectGroup.cs`
    /// 510-514, cited by `llSetScale`'s physical-prim no-op,
    /// `LSLSystemAPI.cs` 2043). A runtime member reports its live root and
    /// a stored child its group's root, resolving exactly as
    /// [`Self::describe`] does. A hidden part is absent.
    pub(crate) fn root_uses_physics(&self, local_id: u32) -> Option<bool> {
        self.root_flag_bit(local_id, PHYSICS)
    }

    /// `SceneObjectGroup.IsPhantom` (`SceneObjectGroup.cs` 498-501): the root
    /// part's `PrimFlags.Phantom` bit, read through the resolution
    /// [`Self::root_flag_bit`] runs. `OBJECT_PHANTOM` answers it (Q496).
    pub(crate) fn root_is_phantom(&self, local_id: u32) -> Option<bool> {
        self.root_flag_bit(local_id, PHANTOM)
    }

    /// `SceneObjectGroup.IsTemporary` (`SceneObjectGroup.cs` 523-526): the
    /// root part's `PrimFlags.TemporaryOnRez` bit, read the same way.
    /// `OBJECT_TEMP_ON_REZ` answers it (Q496).
    pub(crate) fn root_is_temporary(&self, local_id: u32) -> Option<bool> {
        self.root_flag_bit(local_id, TEMPORARY_ON_REZ)
    }

    /// One bit of the addressed part's group root's `PrimFlags`, as
    /// `ParentGroup.UsesPhysics`, `IsPhantom` and `IsTemporary` read theirs
    /// (`SceneObjectGroup.cs` 510-514, 498-501, 523-526). A runtime member
    /// reports its live root and a stored child its group's root, resolving
    /// exactly as [`Self::describe`] does. A hidden part is absent.
    fn root_flag_bit(&self, local_id: u32, bit: u32) -> Option<bool> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if runtime.parts.contains_key(&local_id) {
                // A member reports the linkset's root; a solo runtime prim
                // is its own root (Q71).
                let root_id = runtime.link_of.get(&local_id).copied().unwrap_or(local_id);
                let root = runtime.parts.get(&root_id)?;
                return Some(root.part.flags & bit != 0);
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        // The group index is admitted and immutable, so this `.get` cannot
        // miss today; on a corrupt one it answers the missing part as `None`
        // — the pin's null host — instead of panicking the frame thread, as
        // `local_id_of_uuid` and `part_scale` beside it do.
        let group = self.groups.get(entry.group)?;
        let root = group.parts.first()?;
        // The admitted root's bit goes stale once a viewer toggles physics on
        // a stored group: the edit lands in the posed overlay
        // (`apply_flag_edit`), not the admitted group, while the pin's
        // `UsesPhysics` reads the live `RootPart.Flags`
        // (`SceneObjectGroup.cs` 510-514). Resolve the root's local id as
        // `describe` does and read the view the edit authority writes —
        // runtime, then posed, then snapshot — as `part_scale` and
        // `group_parts` beside it do.
        let view = self.view(root.local_id)?;
        Some(view.part.flags & bit != 0)
    }

    /// The pose the addressed part and its group's root report to their own
    /// scripts (Q497's position and rotation reads). The part resolves through
    /// the same layers as [`Self::part_scale`] — runtime, then the posed
    /// overlay, then the admitted snapshot — and the root through
    /// [`Self::view`], the view the edit authority writes, so a pose the part's
    /// own script wrote reads back. A hidden or unknown part is absent, and the
    /// null host answers for it (Q432c).
    pub(crate) fn part_pose(&self, local_id: u32) -> Option<PartPose> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                // A member reports its live part against its live root; a solo
                // runtime prim is its own root (Q71). The attachment fact is
                // read under the lock already held, as `describe` reads it —
                // `is_attachment` takes this same mutex and is not reentrant.
                let root_id = runtime.link_of.get(&local_id).copied().unwrap_or(local_id);
                let root = runtime.parts.get(&root_id)?;
                let attachment = runtime.attachments.contains_key(&root_id);
                return Some(part_pose_of(&prim.part, &root.part, attachment));
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let part = self
            .runtime()
            .posed
            .get(&local_id)
            .map(|posed| Arc::clone(&posed.part))
            .unwrap_or_else(|| Arc::clone(&entry.snapshot));
        // The root resolves through the view the edit authority writes, as
        // `root_uses_physics` reads it: a stored group's root edit lands in the
        // posed overlay, not the admitted snapshot. The attachment fact is read
        // after the view's lock is dropped, for the same reentrance reason.
        let root = {
            let group = self.groups.get(entry.group)?;
            let root = group.parts.first()?;
            self.view(root.local_id)?.part
        };
        let attachment = self.is_attachment(root.local_id);
        Some(part_pose_of(&part, &root, attachment))
    }

    /// The local id a media read or write resolves its uuid to: the admitted
    /// rows first, then the runtime parts, a removed part answering `None`
    /// like a missing one. `GetSceneObjectPart` (351, 471, and the script
    /// doors' callers) finds every part in the region, and the get's missing
    /// part (286–292) is the same answer the update and the navigate give
    /// their bad request for.
    pub(crate) fn media_local_id(&self, uuid: Uuid) -> Option<u32> {
        if let Some(local_id) = self.by_uuid.get(&uuid) {
            let local_id = *local_id;
            if self.hidden(local_id) {
                return None;
            }
            return Some(local_id);
        }
        let runtime = self.runtime();
        runtime
            .parts
            .values()
            .find(|prim| prim.part.uuid == uuid)
            .map(|prim| prim.part.local_id)
    }

    /// What `MoapModule.HandleObjectMediaRequest` reads from one part
    /// (`MoapModule.cs` 284–333 at Pin10): the side count, the stored media
    /// list, the `MediaFlags` bit of every face below that count, and the
    /// stored `MediaUrl`. `None` is the pin's missing part (286–292), which the
    /// capability answers with its bad request.
    ///
    /// The read does not apply the pin's own clearing at 315–319. That writes
    /// `part.Shape.Media = null`, and the admitted groups are one `Arc` shared
    /// with the simulation service, so a write would copy every group in the
    /// region per request. [docs/found/Q608.md](../../../docs/found/Q608.md)
    /// records the difference and the one stored shape where it shows.
    pub(crate) fn media_facts(&self, uuid: Uuid) -> Option<MediaFacts> {
        let local_id = self.media_local_id(uuid)?;
        // The reply cap bounds the reply, not this read: a stored list whose
        // entry count alone cannot fit it — every entry writes at least one
        // nulled face, [`MEDIA_MIN_FACE_BYTES`], into the face list — is
        // refused here, before `live_part` copies the part, so a repeatable
        // get never spends a deep copy of a column too long to answer. The
        // count times the smallest face is a lower bound on the body, so this
        // refuses nothing `ObjectMedia::handle`'s floor would have accepted,
        // and both report `region.object-media-llsd` (docs/LIMITS.md).
        if let Some(count) = self.live_media_count(local_id) {
            let floor = count.saturating_mul(MEDIA_MIN_FACE_BYTES);
            if floor > MEDIA_REPLY_CAP {
                refuse(
                    OBJECT_MEDIA_LLSD,
                    Kind::Hard,
                    MEDIA_REPLY_CAP as u64,
                    floor as u64,
                    "ObjectMedia",
                );
                return None;
            }
        }
        let part = self.live_part(local_id)?;
        let sides = crate::prim_appearance::number_of_sides(&part.shape);
        let textures = crate::prim_appearance::parsed_entry(&part.shape.texture);
        // The side count is computed from the shape rather than read as one, so
        // it cannot leave −4..=9 whatever a stored row or an archive holds and
        // neither this loop nor the `Vec<bool>` needs a bound of its own: the
        // widest is a box or tube with both profile cuts plus the hollow face.
        // `MediaFacts::sides` says where that is proved, and a negative count —
        // a box or a closed tube whose two cuts each reach 62 500 — answers no
        // faces here, where the pin throws on `new MediaEntry[nsides]` and its
        // handler answers the bad request.
        let limit = if sides < 0 { 0 } else { sides as usize };
        let flags = (0..limit)
            .map(|face| crate::prim_appearance::face_media_flags(&textures, face))
            .collect();
        Some(MediaFacts {
            sides,
            // `part` is owned here, so the list moves out of it instead of
            // being deep-copied a second time: `live_part` already gave this
            // read its own copy of the part, and the facts hand that copy to
            // the capability.
            entries: part.shape.media_entries,
            flags,
            media_url: part.media_url.clone(),
        })
    }

    /// One live part by local id, from the runtime layer first — the runtime
    /// set, then the posed overlay an admitted part's edits land in, the same
    /// two layers [`Self::view`] reads — and then from the admitted groups.
    /// A read on the frame thread sees every edit the frame has applied (D6),
    /// so a media write to an admitted part shows up here the way it shows up
    /// in `view`.
    fn live_part(&self, local_id: u32) -> Option<ObjectPart> {
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return Some(prim.part.clone());
            }
            if let Some(posed) = runtime.posed.get(&local_id) {
                return Some((*posed.part).clone());
            }
        }
        let entry = self.parts.get(*self.by_local_id.get(&local_id)?)?;
        self.groups.get(entry.group)?.parts.get(entry.part).cloned()
    }

    /// One task-inventory item, the part that holds it and the group's root,
    /// as the live layers hold them now (Q450b): [`Self::live_part`]'s own
    /// order — the runtime set first, a rezzed object's script among them,
    /// then the posed overlay and the admitted groups the region start
    /// walks. The root is the part itself when it is one (`parent_id` 0),
    /// else the live part its `parent_id` names, and `None` when no layer
    /// holds that root — a linkset member whose root is gone, which the
    /// start's gate facts then answer with the nil host: the frame maps
    /// `crate::region_start::gate_facts_from` over that root, and a
    /// rootless part carries no facts — the start drives with the nil
    /// host, as the pin's rootless group refuses.
    /// `None` overall when no layer holds the part, a hidden one, or an item
    /// the part no longer carries: the pin re-reads the item at the start
    /// (`m_items.TryGetValue`, `SceneObjectPartInventory.cs` 500-513) and
    /// the frame answers `Stopped` for what that finds nothing.
    pub(crate) fn live_item(
        &self,
        part_id: Uuid,
        item_id: Uuid,
    ) -> Option<(ObjectPart, Option<ObjectPart>, InventoryItem)> {
        let local_id = self.local_of_uuid(part_id)?;
        let part = self.live_part(local_id)?;
        let item = part
            .items
            .iter()
            .find(|item| item.item_id == item_id)?
            .clone();
        let root = if part.parent_id == 0 {
            Some(part.clone())
        } else {
            self.live_part(part.parent_id)
        };
        Some((part, root, item))
    }

    /// The stored media list length of one live part, read by reference so a
    /// get can bound the list before [`Self::live_part`] copies it. The
    /// runtime layers are checked first, in the order `live_part` checks
    /// them; `None` is a part no layer holds and `Some(0)` a part with no
    /// stored list.
    fn live_media_count(&self, local_id: u32) -> Option<usize> {
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return Some(prim.part.shape.media_entries.as_ref().map_or(0, Vec::len));
            }
            if let Some(posed) = runtime.posed.get(&local_id) {
                return Some(posed.part.shape.media_entries.as_ref().map_or(0, Vec::len));
            }
        }
        let entry = self.parts.get(*self.by_local_id.get(&local_id)?)?;
        self.groups
            .get(entry.group)?
            .parts
            .get(entry.part)
            .map(|part| part.shape.media_entries.as_ref().map_or(0, Vec::len))
    }

    /// The part's own local id for a full UUID, as `GetSceneObjectPart` resolves
    /// it (`Scene.cs` 5894), which the sit's clicked target needs: a child part
    /// is a valid sit target in its own right. A removed group is absent, as
    /// [`Self::root_of_uuid`] is.
    pub(crate) fn local_of_uuid(&self, uuid: Uuid) -> Option<u32> {
        if let Some(local_id) = self.by_uuid.get(&uuid).copied() {
            return if self.hidden(local_id) {
                None
            } else {
                Some(local_id)
            };
        }
        let runtime = self.runtime();
        runtime
            .parts
            .values()
            .find(|prim| prim.part.uuid == uuid)
            .map(|prim| prim.part.local_id)
    }
    /// `Scene.TryGetSceneObjectPart(objectID)` with the seven things the two
    /// sound methods read off the result: the part's own local id, owner, uuid
    /// and `AbsolutePosition`, its root's uuid (`ParentGroup.UUID`), its
    /// `SoundRadius`, and `SceneObjectGroup.IsAttachment`. The uuid resolution
    /// is [`Self::local_of_uuid`]'s — the stored map first, the runtime layer
    /// second, because a prim rezzed in this session is live for the pin's
    /// lookup and exists only there — and the overlays [`Self::with_edits`]
    /// applies are already in the part, so a radius a trigger wrote back
    /// reads as the pin reads it.
    pub(crate) fn sound_target(&self, uuid: Uuid) -> Option<SoundTarget> {
        let local_id = self.local_of_uuid(uuid)?;
        let (part, root) = self.parts_of(local_id)?;
        let facts = self.describe(local_id)?;
        Some(SoundTarget {
            local_id,
            owner_id: part.owner_id,
            uuid: part.uuid,
            parent_id: root.uuid,
            position: absolute_position(&part, &root),
            sound_radius: part.sound_radius,
            attachment: facts.attachment,
            sound_queueing: part.sound_queueing,
        })
    }

    pub(crate) fn insert_runtime(
        &self,
        part: ObjectPart,
        update: Result<StoredPrimUpdate, PrimUpdateError>,
        flags: u32,
        selected: bool,
    ) {
        let _recount = PhysicalRecount(&self.physical_parts);
        let local_id = part.local_id;
        let temporary = part.flags & TEMPORARY_ON_REZ != 0;
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if temporary {
            runtime.changed.insert(local_id, self.clock.now());
        } else {
            self.stamp_changed(&mut runtime, local_id, window);
        }
        // `SceneObjectPart.cs` 461: every constructed part carries
        // `Rezzed = DateTime.UtcNow`, the main constructor chaining to the
        // no-arg one, and the autoreturn age reads it (`persist.rs`), so a
        // part admitted this session ages from its admission. The wall clock,
        // as the shape-edit stamp above the map reads it (Q387).
        runtime.rezzed.insert(local_id, viewer_cache::utc_ticks());
        runtime.parts.insert(
            local_id,
            RuntimePrim {
                part,
                update: Arc::new(update),
                flags,
                selected,
            },
        );
        runtime.physics_dirty.insert(local_id);
    }

    /// Install `members` as the runtime linkset rooted at the first member
    /// (`SceneGraph.LinkObjects` merging whole groups, Q71). The list is link
    /// order, root first, with at least two members, and it must carry every
    /// part of every group being merged: a member left out keeps a stale
    /// parent id with no structure behind it.
    ///
    /// Every member leaves any structure it was in. Admitted members are
    /// shadowed: their live state moves into the runtime set, their posed,
    /// text and selection overlays fold away, and the admitted entries stay
    /// for the counts. `meta` is the inventory metadata the merged C# group
    /// object carries; the root takes the `HasGroupChanged` dirty mark the
    /// merge leaves. A malformed list or a hidden member returns false and
    /// changes nothing. A member still inside another linkset leaves it
    /// through the dissolve: the delink re-link commits a remainder whose old
    /// root is not in the list, and whatever the list does not take stays
    /// behind consistently (Q71).
    pub(crate) fn commit_link(
        &self,
        members: Vec<LinkMember>,
        meta: (Uuid, Option<String>),
    ) -> bool {
        let _recount = PhysicalRecount(&self.physical_parts);
        if members.len() < 2 {
            return false;
        }
        let root = members[0].part.local_id;
        if root == 0 || members.iter().any(|member| member.part.local_id == 0) {
            return false;
        }
        if self.hidden(root)
            || members
                .iter()
                .any(|member| self.hidden(member.part.local_id))
        {
            return false;
        }
        let ids: Vec<u32> = members.iter().map(|member| member.part.local_id).collect();
        let mut runtime = self.runtime();
        for id in &ids {
            runtime.dissolve(*id);
        }
        let mut overrides = self.actor_overrides();
        for (id, member) in ids.iter().zip(members) {
            if *id != root {
                // An absorbed part is no longer a root of its own.
                runtime.changed.remove(id);
                runtime.dirty.remove(id);
                runtime.windows.remove(id);
                runtime.rezzed.remove(id);
                runtime.link_meta.remove(id);
            }
            // The selection carries over: the runtime prim's when the part
            // already had one, the admitted set's otherwise (Q71).
            let selected = match runtime.parts.get(id) {
                Some(prim) => prim.selected,
                None => runtime.selected.contains(id),
            };
            runtime.text.remove(id);
            runtime.sale.remove(id);
            runtime.keyframe.remove(id);
            runtime.sound_radius.remove(id);
            runtime.selected.remove(id);
            runtime.posed.remove(id);
            runtime.anims.remove(id);
            runtime.look_at.remove(id);
            overrides.forget(*id);
            runtime.parts.insert(
                *id,
                RuntimePrim {
                    part: member.part,
                    update: member.update,
                    flags: member.flags,
                    selected,
                },
            );
        }
        for id in &ids {
            runtime.link_of.insert(*id, root);
        }
        runtime.link_order.insert(root, ids);
        runtime.link_meta.insert(root, meta);
        let window = self.persist_sample();
        self.stamp_changed(&mut runtime, root, window);
        runtime.physics_dirty.insert(root);
        true
    }

    /// Install `member` as a solo runtime prim: the delinked part of a split
    /// (`DelinkFromGroup` making a new group around it, Q71), a delink
    /// remainder group (`SceneGraph.DelinkObjects` keeping the C# group
    /// object), or a rezzed prim. The part leaves any linkset structure — as
    /// a member, or by dissolving its own order — and takes the dirty mark
    /// the C# schedules leave on the group. `meta` is the inventory metadata
    /// the C# group object carries: a remainder keeps the original group's,
    /// a new group around a delinked part passes the nil metadata a fresh C#
    /// group starts with. A hidden part returns false and changes nothing.
    pub(crate) fn commit_solo(&self, member: LinkMember, meta: (Uuid, Option<String>)) -> bool {
        let _recount = PhysicalRecount(&self.physical_parts);
        let id = member.part.local_id;
        if id == 0 || self.hidden(id) {
            return false;
        }
        let mut runtime = self.runtime();
        runtime.dissolve(id);
        runtime.changed.remove(&id);
        runtime.dirty.remove(&id);
        runtime.windows.remove(&id);
        runtime.rezzed.remove(&id);
        runtime.link_meta.insert(id, meta);
        // The selection carries over (Q71).
        let selected = match runtime.parts.get(&id) {
            Some(prim) => prim.selected,
            None => runtime.selected.contains(&id),
        };
        runtime.text.remove(&id);
        runtime.sale.remove(&id);
        runtime.keyframe.remove(&id);
        runtime.sound_radius.remove(&id);
        runtime.selected.remove(&id);
        runtime.posed.remove(&id);
        runtime.anims.remove(&id);
        runtime.look_at.remove(&id);
        self.actor_overrides().forget(id);
        runtime.parts.insert(
            id,
            RuntimePrim {
                part: member.part,
                update: member.update,
                flags: member.flags,
                selected,
            },
        );
        let window = self.persist_sample();
        self.stamp_changed(&mut runtime, id, window);
        runtime.physics_dirty.insert(id);
        true
    }

    /// The queue flags word a runtime prim was admitted with — the word
    /// [`rezzed_update_flags`] handed [`Self::insert_runtime`]. Tests read it
    /// to pin what a rez leaves on the part.
    #[cfg(test)]
    pub(crate) fn runtime_flags(&self, local_id: u32) -> Option<u32> {
        self.runtime().parts.get(&local_id).map(|prim| prim.flags)
    }

    /// `ClampPrimSize`, then `ClampScale` for a part that would receive an actor.
    pub(crate) fn clamp_new_part(&self, part: &mut ObjectPart) {
        if let Some(limits) = self.prim_limits {
            limits.apply(&mut part.shape.scale);
        }
        let attachment = part.shape.pcode == 9 && part.shape.state != 0;
        if actor_clamps_scale(part, true, part.flags, attachment, self.collidable_prims) {
            let physical = part.flags & PHYSICS != 0;
            let (min, max) = if physical {
                (self.physics_limits.phys_min, self.physics_limits.phys_max)
            } else {
                (
                    self.physics_limits.nonphys_min,
                    self.physics_limits.nonphys_max,
                )
            };
            clamp_scale(&mut part.shape.scale, min, max);
        }
    }

    /// Refuse an operation that would add `count` prims once stored plus
    /// runtime prims plus those prims pass `region.objects`. A rez adds one
    /// part, so a count of 1 keeps the original reading: refuse once the kept
    /// prims reach the cap. A duplicate counts its whole copy (Q71). Pin8's
    /// default modules have no prim-limit check. This is the bound. A pass
    /// that lists several ids takes [`Self::room_budget`], so the scan behind
    /// `live_prim_count` runs once per packet, not once per id.
    pub(crate) fn room_for(&self, count: u64, route: &str) -> bool {
        self.room_budget().take(count, route)
    }

    /// One [`RoomBudget`] pass: the bound and the kept count, read once for
    /// the entries that check several listed ids in a single packet.
    pub(crate) fn room_budget(&self) -> RoomBudget {
        RoomBudget {
            cap: self.object_cap.0.load(Ordering::Relaxed),
            kept: self.live_prim_count(),
        }
    }

    /// The rez bound for `count` new parts: refused when the kept prims plus
    /// `count` would pass `region.objects`. A count of zero, the asset that
    /// held no object, always has room.
    pub(crate) fn room_for_parts(&self, count: usize) -> bool {
        let cap = self.object_cap.0.load(Ordering::Relaxed);
        let kept = self.live_prim_count();
        let wanted = kept.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        if count > 0 && wanted > cap {
            refuse(REGION_OBJECTS, Kind::Hard, cap, wanted, "rez");
            return false;
        }
        true
    }

    /// `SceneGraph.GetActiveObjectsCount`: the live parts with a physical
    /// actor. Pin9 keeps `m_physicalPrim` as actors become physical or stop
    /// being so (`AddPhysicalPrim`, `RemovePhysicalPrim`). Ferroan does not
    /// make those actors yet, so this counts the parts `ApplyPhysics` would
    /// give one with the root's physical flag (`SceneObjectPart.cs`
    /// 2335–2368, 5115–5119): collidable prims, a root or a part whose shape
    /// type is not none, not an attachment and not flexible. A part whose
    /// actor a flag edit left nonphysical or removed is left out
    /// ([`Self::track_actor_edits`]).
    pub(crate) fn physical_part_count(&self) -> u64 {
        let mut cached = self
            .physical_parts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(count) = *cached {
            return count;
        }
        let count = self.count_physical_parts();
        *cached = Some(count);
        count
    }

    fn count_physical_parts(&self) -> u64 {
        if !self.collidable_prims {
            return 0;
        }
        let mut hidden = self
            .removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        hidden.extend(self.actor_overrides().uncounted());
        let runtime = self.runtime();
        let current = |entry: &PreparedPart| -> Arc<ObjectPart> {
            runtime.posed.get(&entry.snapshot.local_id).map_or_else(
                || Arc::clone(&entry.snapshot),
                |posed| Arc::clone(&posed.part),
            )
        };
        let mut count = 0_u64;
        for entry in &self.parts {
            let id = entry.snapshot.local_id;
            if hidden.contains(&id) {
                continue;
            }
            if runtime.parts.contains_key(&id) {
                // Shadowed by a runtime linkset or a delinked solo: counted
                // through the runtime set below, against the live root (Q71).
                continue;
            }
            let root_id = self.groups[entry.group].parts[0].local_id;
            let Some(&root_index) = self.by_local_id.get(&root_id) else {
                continue;
            };
            let root = current(&self.parts[root_index]);
            let part = current(entry);
            if gets_physical_actor(&part, entry.part == 0, &root, self.collidable_prims) {
                count = count.saturating_add(1);
            }
        }
        for (id, prim) in &runtime.parts {
            if hidden.contains(id) {
                continue;
            }
            // A member is counted against its linkset root's flags, as the
            // admitted loop counts a child against its root (Q71).
            let root_id = runtime.link_of.get(id).copied().unwrap_or(*id);
            let root = if root_id == *id {
                &prim.part
            } else {
                runtime.parts.get(&root_id).map_or(&prim.part, |r| &r.part)
            };
            if gets_physical_actor(&prim.part, root_id == *id, root, self.collidable_prims) {
                count = count.saturating_add(1);
            }
        }
        count
    }

    pub(crate) fn live_prim_count(&self) -> u64 {
        let hidden = self
            .removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let runtime = self.runtime();
        // A shadowed admitted part is counted once, through the runtime set
        // that holds its live state (Q71). The scan runs over the runtime
        // set and answers the admitted side through `by_local_id`, so its
        // cost follows the runtime prims rather than the stored region; the
        // two formulas intersect the same ids, hidden ones excluded.
        let shadowed = runtime
            .parts
            .keys()
            .filter(|id| self.by_local_id.contains_key(id) && !hidden.contains(id))
            .count();
        let live = (self.parts.len() as u64)
            .saturating_sub(hidden.len() as u64)
            .saturating_sub(shadowed as u64);
        live + runtime.parts.len() as u64
    }

    #[cfg(test)]
    pub(crate) fn set_object_cap(&self, cap: u64) {
        self.object_cap.0.store(cap, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn runtime_ids(&self) -> Vec<u32> {
        let mut ids: Vec<_> = self.runtime().parts.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// `IsViewerCachable` for the group that contains `local_id`.
    /// P2.5b1 is the production reader. Rez, selection and edits stamp the clock.
    pub(crate) fn viewer_cachable(&self, local_id: u32, now: i64) -> bool {
        let Some(root_id) = self.root_local(local_id) else {
            return false;
        };
        let Some((part, _)) = self.parts_of(root_id) else {
            return false;
        };
        let (mesh, _) = crate::xml::shape_update_entries(&part.shape.extra_params);
        // `IsAttachmentCheckFull()` (816–820): the group flag (Q571a) or the
        // stored primitive shape test. A non-primitive attachment is caught by the
        // flag half, which the shape test alone misses.
        let attachment =
            self.is_attachment(root_id) || (part.shape.pcode == 9 && part.shape.state != 0);
        CacheView {
            backup: !attachment,
            temporary: part.flags & TEMPORARY_ON_REZ != 0,
            in_transit: self.in_transit(root_id),
            physical: part.flags & PHYSICS != 0,
            selected: self.group_selected(root_id),
            attachment,
            mesh,
            keyframe: part.keyframe.is_some(),
            changed: self.changed_ticks(root_id),
        }
        .cachable_at(now)
    }

    /// Mesh-flags entry on the root after `edited` has taken this extra write.
    pub(crate) fn root_mesh_flags(&self, local_id: u32, edited: &ObjectPart) -> bool {
        let root_id = self.root_local(local_id).unwrap_or(local_id);
        if root_id == local_id {
            return crate::xml::shape_update_entries(&edited.shape.extra_params).0;
        }
        self.parts_of(root_id)
            .is_some_and(|(root, _)| crate::xml::shape_update_entries(&root.shape.extra_params).0)
    }

    /// Mesh-flags entry on the stored root right now. `ProcessEntityUpdates`
    /// checks this again immediately before `ObjectAnimation`
    /// (`LLClientView.cs` 5698–5700).
    pub(crate) fn root_has_mesh_flags(&self, local_id: u32) -> bool {
        let Some(root_id) = self.root_local(local_id) else {
            return false;
        };
        self.parts_of(root_id)
            .is_some_and(|(root, _)| crate::xml::shape_update_entries(&root.shape.extra_params).0)
    }

    pub(crate) fn root_local(&self, local_id: u32) -> Option<u32> {
        {
            let runtime = self.runtime();
            if let Some(&root_id) = runtime.link_of.get(&local_id) {
                return runtime.parts.contains_key(&root_id).then_some(root_id);
            }
            if runtime.parts.contains_key(&local_id) {
                return Some(local_id);
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let group = self.parts[index].group;
            return Some(self.groups[group].parts[0].local_id);
        }
        None
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn changed_ticks(&self, root: u32) -> i64 {
        self.runtime().changed.get(&root).copied().unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn group_selected_for_test(&self, local_id: u32) -> bool {
        self.root_local(local_id)
            .is_some_and(|root| self.group_selected(root))
    }

    /// `timeLastChanged` for the group that contains `local_id`. Zero means unset.
    #[cfg(test)]
    pub(crate) fn changed_ticks_for_test(&self, local_id: u32) -> i64 {
        self.root_local(local_id)
            .map(|root| self.changed_ticks(root))
            .unwrap_or(0)
    }

    /// Write `timeLastChanged` and nothing else: no revision, no dirty mark.
    /// The oracle sets `SceneObjectGroup.timeLastChanged` by reflection to stand
    /// on either side of the five-minute eligibility, and a replay of that
    /// record needs the same write (Q387).
    #[cfg(test)]
    pub(crate) fn set_changed_ticks_for_test(&self, local_id: u32, ticks: i64) {
        let Some(root) = self.root_local(local_id) else {
            return;
        };
        self.runtime().changed.insert(root, ticks);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn group_selected(&self, root: u32) -> bool {
        let runtime = self.runtime();
        if let Some(prim) = runtime.parts.get(&root) {
            return prim.selected;
        }
        let Some(&index) = self.by_local_id.get(&root) else {
            return false;
        };
        let group = self.parts[index].group;
        self.groups[group]
            .parts
            .iter()
            .any(|part| runtime.selected.contains(&part.local_id))
    }

    fn persist_sample(&self) -> (i64, i64, bool) {
        (
            self.backup_min.load(Ordering::Relaxed),
            self.backup_max.load(Ordering::Relaxed),
            self.empty_region.load(Ordering::Relaxed),
        )
    }

    /// `HasGroupChanged`. The first dirty timestamp stays. Every later edit
    /// refreshes the minimum and maximum from the region at that edit.
    fn stamp_changed(&self, runtime: &mut RuntimeObjects, root: u32, window: (i64, i64, bool)) {
        let now = self.clock.now();
        runtime.changed.insert(root, now);
        let first = runtime
            .windows
            .get(&root)
            .map(|(first, _, _)| *first)
            .unwrap_or(now);
        let (min, max) = crate::persist::persist_window(window.0, window.1, window.2);
        runtime.windows.insert(root, (first, min, max));
        runtime.dirty.insert(root);
        runtime.physics_dirty.insert(root);
    }

    /// Write a name, a description, or both. A missing part is left alone.
    /// The description is cut to 127 UTF-8 bytes. A name keeps its full text.
    /// Either edit sets `HasGroupChanged` on the root.
    pub(crate) fn set_text(
        &self,
        local_id: u32,
        name: Option<String>,
        description: Option<String>,
    ) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let description = description.map(|text| cut_description(&text));
        let Some(root) = self.root_local(local_id) else {
            return false;
        };
        let stored = self.by_local_id.contains_key(&local_id);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if runtime.parts.contains_key(&local_id) {
            if let Some(prim) = runtime.parts.get_mut(&local_id) {
                if let Some(name) = name {
                    prim.part.name = name;
                }
                if let Some(description) = description {
                    prim.part.description = description;
                }
            }
            self.stamp_changed(&mut runtime, root, window);
            return true;
        }
        if !stored {
            return false;
        }
        {
            let slot = runtime.text.entry(local_id).or_default();
            if let Some(name) = name {
                slot.0 = Some(name);
            }
            if let Some(description) = description {
                slot.1 = Some(description);
            }
        }
        self.stamp_changed(&mut runtime, root, window);
        true
    }

    /// `BuySellModule.ObjectSaleInfo` (`BuySellModule.cs` 97–102) on the
    /// group root: the sale type and price are stored as they arrive — the
    /// pin's `SalePrice` and `ObjectSaleType` are plain fields, so a negative
    /// price and every sale-type byte land unchanged — and `HasGroupChanged`
    /// marks the root, which stamps `timeLastChanged` and the backup window
    /// the way the other viewer edits do. The caller resolves the root: a
    /// child's address lands on the root, as the pin's `RootPart` re-read
    /// does. A runtime part takes the write on its live part; an admitted
    /// root takes it on the overlay [`Self::with_edits`] applies, so the
    /// properties reply, the backup and the later rebuilds all carry it.
    /// A hidden or unknown root returns false and changes nothing.
    pub(crate) fn set_sale(&self, root: u32, sale_type: u8, sale_price: i32) -> bool {
        if self.hidden(root) {
            return false;
        }
        let stored = self.by_local_id.contains_key(&root);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&root) {
            prim.part.sale_type = sale_type;
            prim.part.sale_price = sale_price;
            self.stamp_changed(&mut runtime, root, window);
            return true;
        }
        if !stored {
            return false;
        }
        runtime.sale.insert(root, (sale_type, sale_price));
        self.stamp_changed(&mut runtime, root, window);
        true
    }

    /// The names the part plays, for `llGetObjectAnimationNames` (Q477;
    /// `LSLSystemAPI.cs` 16985-16993 at Pin10): the live entries in the
    /// dictionary's enumeration order, `None` for the gone or hidden part —
    /// the pin's null host reads `m_host?.AnimationsNames` as null and
    /// answers the empty list, which the handler turns into it. The read is
    /// the resolved part's own, runtime first as every live-state read is
    /// (Q71): a committed mutation materializes the enumeration order onto
    /// the part, so the overlay and the part never disagree here.
    pub(crate) fn object_animation_names(&self, local_id: u32) -> Option<Vec<String>> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return Some(animation_names_of(prim.part.animations.as_deref()));
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let part = self
            .runtime()
            .posed
            .get(&local_id)
            .map(|posed| Arc::clone(&posed.part))
            .unwrap_or_else(|| Arc::clone(&entry.snapshot));
        Some(animation_names_of(part.animations.as_deref()))
    }

    /// `SceneObjectPart.AddAnimation` (`SceneObjectPart.cs` 6000-6019 at
    /// Pin10), the mutation behind `llStartObjectAnimation` (Q477): a zero
    /// id, an empty name, a gone or hidden part, a group in transit and a
    /// duplicate id all answer false and change nothing; otherwise the entry
    /// joins the set with the next animation sequence number
    /// (`NextObjectAnimationSequenceNumber`, 5981-5994 — the same static
    /// counter the load's `DeSerializeAnimations` draws on), the part's
    /// materialized list takes the enumeration order, and the root takes
    /// `HasGroupChanged` as `ScheduleUpdate` gives it (3471-3500). The wire
    /// offer is the frame's, after this answers true (D39: the frame owns
    /// the scene state, and the pin schedules the part, not a viewer edit —
    /// this write does not ride `apply_change`, which is the viewer's
    /// `ClientChangeObject` path).
    pub(crate) fn add_object_animation(&self, local_id: u32, id: Uuid, name: &str) -> bool {
        // The pin's guards (6002-6004): a zero id or an empty name, and a
        // group that is null, deleted (`ParentGroup == null || IsDeleted`,
        // the gone or hidden part here) or `inTransit`.
        if self.hidden(local_id) || id.is_nil() || name.is_empty() || self.in_transit(local_id) {
            return false;
        }
        let Some(root) = self.root_local(local_id) else {
            return false;
        };
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        let Some((mut set, target)) = self.animation_part(&mut runtime, local_id) else {
            return false;
        };
        if set.contains(id) {
            // The pin's duplicate refusal (6011-6012): the id already
            // plays, and nothing was assigned — `NextObjectAnimationSequenceNumber`
            // is drawn only after the refusal (6014), so a refused start
            // leaves the counter untouched.
            return false;
        }
        if !set.add(ObjectAnimation {
            id,
            name: name.to_owned(),
            sequence: crate::payloads::next_object_animation_sequence(),
        }) {
            return false;
        }
        self.commit_animations(&mut runtime, local_id, set, target, root, window);
        true
    }

    /// `SceneObjectPart.RemoveAnimation(string)` (`SceneObjectPart.cs`
    /// 6042-6076 at Pin10), behind `llStopObjectAnimation` (Q477): a null or
    /// whitespace argument, a gone or hidden part, a group in transit, and a
    /// part that plays nothing (the dictionaries null or empty, 6049-6050)
    /// answer false and change nothing. The argument parses as the pin's
    /// `UUID.TryParse` first (6052, [`parse_stop_key`]); a parsed id the
    /// part does not play answers false without the name scan (6067-6072),
    /// and a miss scans the playing names case-insensitively (6057-6064). A
    /// removal deletes the slot, joins the free list, materializes the
    /// enumeration order — an emptied collection still materializes, as the
    /// pin's non-null empty dictionary still schedules and still sends its
    /// zero-count packet — and marks the root, as [`Self::add_object_animation`]
    /// does.
    pub(crate) fn remove_object_animation(&self, local_id: u32, arg: &str) -> bool {
        if self.hidden(local_id) || arg.trim().is_empty() || self.in_transit(local_id) {
            return false;
        }
        let Some(root) = self.root_local(local_id) else {
            return false;
        };
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        let Some((mut set, target)) = self.animation_part(&mut runtime, local_id) else {
            return false;
        };
        if set.plays_nothing() {
            return false;
        }
        // The pin's order (6052-6064): the parse first, and a parse that
        // succeeded answers on its own — the name scan below runs only for
        // an argument that is not a key.
        let played = match parse_stop_key(arg) {
            Some(id) => {
                if set.contains(id) {
                    Some(id)
                } else {
                    return false;
                }
            }
            None => set.find_name(arg),
        };
        let Some(played) = played else {
            return false;
        };
        if !set.remove(played) {
            return false;
        }
        self.commit_animations(&mut runtime, local_id, set, target, root, window);
        true
    }

    /// The set the pin's dictionaries hold for the part right now — the
    /// runtime overlay once a script touched it, else the set seeded from
    /// the resolved part's materialized state — with the write-back target,
    /// which carries the base part the stored branch revises. `None` when
    /// the part resolves to nothing, the gone or hidden part the pin's null
    /// host is.
    fn animation_part(
        &self,
        runtime: &mut RuntimeObjects,
        local_id: u32,
    ) -> Option<(AnimationSet, AnimTarget)> {
        if let Some(prim) = runtime.parts.get(&local_id) {
            let set = runtime.anims.get(&local_id).cloned().unwrap_or_else(|| {
                AnimationSet::from_entries(prim.part.animations.as_deref().unwrap_or(&[]))
            });
            return Some((set, AnimTarget::Runtime));
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let posed = runtime.posed.get(&local_id);
        let animations = posed
            .map(|posed| posed.part.animations.as_deref())
            .unwrap_or(entry.snapshot.animations.as_deref())
            .unwrap_or(&[]);
        let set = runtime
            .anims
            .get(&local_id)
            .cloned()
            .unwrap_or_else(|| AnimationSet::from_entries(animations));
        let base: ObjectPart = match posed {
            Some(posed) => (*posed.part).clone(),
            None => (*entry.snapshot).clone(),
        };
        Some((
            set,
            AnimTarget::Stored {
                update: Arc::clone(posed.map(|posed| &posed.update).unwrap_or(&entry.update)),
                base: Box::new(base),
            },
        ))
    }

    /// The commit half of the pin's `ScheduleUpdate(PrimUpdateFlags.Animations)`
    /// (3471-3500) that lives in the stored scene: the overlay in place, the
    /// materialized enumeration order onto the part every reader resolves,
    /// and `HasGroupChanged` on the root. The wire offer is the frame's
    /// (D39), after the mutation answers true.
    fn commit_animations(
        &self,
        runtime: &mut RuntimeObjects,
        local_id: u32,
        set: AnimationSet,
        target: AnimTarget,
        root: u32,
        window: (i64, i64, bool),
    ) {
        let entries: Vec<ObjectAnimation> = set.entries().cloned().collect();
        runtime.anims.insert(local_id, set);
        match target {
            AnimTarget::Runtime => {
                if let Some(prim) = runtime.parts.get_mut(&local_id) {
                    prim.part.animations = Some(entries);
                }
            }
            AnimTarget::Stored { update, base } => {
                let mut part = *base;
                part.animations = Some(entries);
                runtime.posed.insert(
                    local_id,
                    PosedPart {
                        part: Arc::new(part),
                        update,
                    },
                );
            }
        }
        self.stamp_changed(runtime, root, window);
    }

    /// `SceneObjectGroup.SetInertiaData` (`SceneObjectGroup.cs` 6573–6590):
    /// a negative `TotalMass` nulls the root part's `PhysicsInertia`, any
    /// other value stores it, and `HasGroupChanged` stays false — the probe in
    /// `fixtures/regionstore/inertia.json` records the flag false for every
    /// case, cleared included. This edit therefore does not stamp the dirty
    /// set: the value reaches a backup only once another edit dirties the
    /// root, as in C#. The address may be any part of the group, and the
    /// override always lands on the group root's part, as the pin's
    /// `RootPart.PhysicsInertia` does: the root of an admitted group takes it
    /// on its stored part, posed the way the other stored edits are, and a
    /// rezzed prim or a runtime linkset member takes it on the root's live
    /// part — Q71's `ObjectLink` made a runtime linkset reachable, so a
    /// member's address resolves to the linkset root here as `root_local`
    /// does. The field rides on the part from there: the take, copy,
    /// duplicate, crossing and backup all serialize it the way
    /// `SceneObjectSerializer.cs` 1766 does for every part, and the wire
    /// block it rides on is untouched — the wire carries no inertia.
    /// `docs/found/Q573.md` records the evidence. The answer is that root's
    /// local id, or `None` for a hidden or unknown part.
    pub(crate) fn set_inertia_data(&self, local_id: u32, data: &PhysicsInertia) -> Option<u32> {
        if data.mass < 0.0 {
            self.write_inertia(local_id, None)
        } else {
            self.write_inertia(local_id, Some(data))
        }
    }

    fn write_inertia(&self, local_id: u32, data: Option<&PhysicsInertia>) -> Option<u32> {
        if self.hidden(local_id) {
            return None;
        }
        let root = self.root_local(local_id)?;
        {
            let mut runtime = self.runtime();
            if runtime.parts.contains_key(&root) {
                // A rezzed prim and every runtime linkset member keeps its
                // live state here; the pin's group method writes
                // `RootPart.PhysicsInertia`, so the value lands on the
                // root's live part even when the address named a member.
                if let Some(prim) = runtime.parts.get_mut(&root) {
                    prim.part.phys_inertia = data.cloned();
                    prim.part.raw.phys_inertia = data.map(crate::xml::inertia_cell);
                }
                return Some(root);
            }
        }
        if !self.by_local_id.contains_key(&local_id) {
            return None;
        }
        // The pin's field is a plain part field every serializer carries —
        // `SceneObjectSerializer.cs` 1766 writes `sop.PhysicsInertia?.ToXml2(writer)`
        // for the take, copy and OAR, and `SceneObjectPart.Copy`'s
        // MemberwiseClone carries it to duplicates — so the override lands on
        // the root's stored part the way the posed edits do. `view`, the
        // take, the crossing, the backup and Q71's link and duplicate all
        // carry it from there; the posed entry keeps the current wire block,
        // which the inertia never touches.
        let current = self.view(root)?;
        let mut part = (*current.part).clone();
        part.phys_inertia = data.cloned();
        part.raw.phys_inertia = data.map(crate::xml::inertia_cell);
        let mut runtime = self.runtime();
        runtime.posed.insert(
            root,
            PosedPart {
                part: Arc::new(part),
                update: Arc::clone(&current.update),
            },
        );
        Some(root)
    }

    /// Tests only: the root's stored `SetInertiaData` override as its part
    /// carries it — parsed and as the exact cell text the backup writer
    /// persists. `None` is a hidden or unknown root; the inner `None`s a
    /// cleared override or one never set.
    #[cfg(test)]
    pub(crate) fn inertia_stored_for_test(
        &self,
        root: u32,
    ) -> Option<(Option<PhysicsInertia>, Option<String>)> {
        let part = self.view(root)?.part;
        Some((part.phys_inertia.clone(), part.raw.phys_inertia.clone()))
    }

    pub(crate) fn set_selected(&self, local_id: u32, selected: bool) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let stored = self.by_local_id.contains_key(&local_id);
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.selected = selected;
            return true;
        }
        if !stored {
            return false;
        }
        if selected {
            runtime.selected.insert(local_id);
        } else {
            runtime.selected.remove(&local_id);
        }
        true
    }

    /// `part.SoundRadius = value` (`SoundModule.cs` 195), the write-back a
    /// zero radius gets. A runtime part takes it directly; an admitted part
    /// keeps it in the overlay [`Self::with_edits`] applies, because its
    /// group is immutable. A removed or hidden part refuses, as
    /// `TryGetSceneObjectPart` would not have found it.
    pub(crate) fn set_sound_radius(&self, local_id: u32, radius: f64) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let stored = self.by_local_id.contains_key(&local_id);
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part.sound_radius = radius;
            return true;
        }
        if !stored {
            return false;
        }
        runtime.sound_radius.insert(local_id, radius);
        true
    }

    /// `ClientChangeObject` and `doChangeObject` for one live part.
    /// A rezzed prim has no physics actor, so the scale clamp is the nonphysical limit.
    pub(crate) fn apply_change(
        &self,
        local_id: u32,
        change: Change,
        decision: EditDecision,
    ) -> Applied {
        let _recount = PhysicalRecount(&self.physical_parts);
        if self.hidden(local_id) {
            return untouched();
        }
        let Some((mut links, mut back)) = self.gather_edit(local_id) else {
            return untouched();
        };
        // `IsAttachment` is `m_isAttachment` (Q571a): the registry the attach
        // writer fills, read for the group the edit addresses. `doChangeObject`
        // and `ScheduleTerseUpdate` take this branch for a worn group.
        let attachment = self.is_attachment(local_id);
        let limits = ScaleLimits {
            min: self.physics_limits.nonphys_min,
            max: self.physics_limits.nonphys_max,
        };
        let applied = object_change::apply(
            &mut links,
            local_id,
            change,
            decision,
            limits,
            [256.0, 256.0],
            attachment,
        );
        if applied.changed {
            back.paint(&links);
            self.store_edit(back);
        }
        applied
    }

    /// The pin's `llScaleByFactor` write (`LSLSystemAPI.cs` 2049-2076 at
    /// Pin10, Q498): the whole group the addressed part sits in scales by one
    /// factor, or nothing does. The pin's null host, deleted group and
    /// at-or-below-zero factor all answer 0 before a part is read — the frame
    /// handler carries the host's own answers — and its part check, the
    /// resize of every part, the non-root offset scaling and the full-update
    /// schedules run in [`object_change::scale_by_factor`], which the write
    /// applies through the same `gather_edit`/`store_edit` path
    /// [`Self::apply_change`] runs, in frame order (D39). `None` is the pin's
    /// 0: the group stays exactly as it was.
    ///
    /// The clamp is the nonphysical limit the recording verifies: the pin's
    /// `Resize` (`SceneObjectPart.cs` 3304-3327) reads the part's physics
    /// actor and takes `m_minPhys`/`m_maxPhys` for one that is physical, but
    /// the harness that records the row makes no actors ("the scene never sees
    /// a physical part here", `tools/script-oracle/Sets/Scale.cs`), so every
    /// recorded part takes the nonphysical limit, and the pin's factor check
    /// already holds every written axis inside [0.01, 64] — within the
    /// nonphysical [0.001, 256] — so the clamp only ever acts on a NaN factor,
    /// which rides to the maximum exactly as `llSetScale`'s does. `docs/found/
    /// Q498.md` records the actor branch as unreachable from a recording, and D244 records the live-region divergence it leaves and the physical-prim check that would see it.
    pub(crate) fn apply_scale_by_factor(&self, local_id: u32, factor: f32) -> Option<Applied> {
        let _recount = PhysicalRecount(&self.physical_parts);
        if self.hidden(local_id) {
            return None;
        }
        let (mut links, mut back) = self.gather_edit(local_id)?;
        let limits = ScaleLimits {
            min: self.physics_limits.nonphys_min,
            max: self.physics_limits.nonphys_max,
        };
        let applied = object_change::scale_by_factor(&mut links, factor, limits)?;
        back.paint(&links);
        self.store_edit(back);
        Some(applied)
    }

    fn gather_edit(&self, local_id: u32) -> Option<(Vec<LinkPart>, EditBack)> {
        {
            // The runtime set is the authority for the ids it holds: a member
            // edits its whole linkset, root first, and a solo — including a
            // delinked part whose admitted entry stays behind — edits itself
            // (Q71).
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                if let Some(&root_id) = runtime.link_of.get(&local_id) {
                    let order = runtime.link_order.get(&root_id)?;
                    let mut seeds = Vec::with_capacity(order.len());
                    for id in order {
                        let prim = runtime.parts.get(id)?;
                        seeds.push((prim.part.clone(), Arc::clone(&prim.update)));
                    }
                    let links = seeds.iter().map(|(part, _)| link_of(part)).collect();
                    return Some((
                        links,
                        EditBack::Linkset {
                            parts: seeds.iter().map(|(part, _)| part.clone()).collect(),
                            updates: seeds.into_iter().map(|(_, update)| update).collect(),
                        },
                    ));
                }
                let part = prim.part.clone();
                let update = Arc::clone(&prim.update);
                return Some((
                    vec![link_of(&part)],
                    EditBack::Runtime {
                        part: Box::new(part),
                        update,
                    },
                ));
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let group = self.parts[index].group;
            let mut seeds = Vec::new();
            for entry in self.parts.iter().filter(|entry| entry.group == group) {
                seeds.push(((*entry.snapshot).clone(), Arc::clone(&entry.update)));
            }
            let runtime = self.runtime();
            for (part, update) in &mut seeds {
                if let Some(posed) = runtime.posed.get(&part.local_id) {
                    *part = (*posed.part).clone();
                    *update = Arc::clone(&posed.update);
                }
            }
            drop(runtime);
            let links = seeds.iter().map(|(part, _)| link_of(part)).collect();
            return Some((
                links,
                EditBack::Stored {
                    parts: seeds.iter().map(|(part, _)| part.clone()).collect(),
                    updates: seeds.into_iter().map(|(_, update)| update).collect(),
                },
            ));
        }
        None
    }

    fn store_edit(&self, back: EditBack) {
        let window = self.persist_sample();
        let root = back.root_local();
        // Read the attachment fact before the guard below: `is_attachment` takes
        // the same mutex and `std::sync::Mutex` is not reentrant, so calling it
        // under the guard deadlocks the frame thread. All three branches ask
        // about this same root, so one read serves them (Q571a).
        let attachment = self.is_attachment(root);
        let mut runtime = self.runtime();
        match back {
            EditBack::Runtime { part, update } => {
                let local_id = part.local_id;
                let Some(prim) = runtime.parts.get_mut(&local_id) else {
                    return;
                };
                prim.part = *part;
                let linkset = LinksetUpdateFlags::from_parts(&prim.part, &[]);
                let revised = match update.as_ref() {
                    Ok(block) => block.revise(&prim.part, &linkset, local_id, attachment),
                    Err(err) => Err(copy_update_error(err)),
                };
                prim.update = Arc::new(revised);
            }
            EditBack::Stored { parts, updates } => {
                let Some(root_part) = parts.first() else {
                    return;
                };
                let root_id = root_part.local_id;
                let linkset = LinksetUpdateFlags::from_parts(root_part, &parts[1..]);
                for (part, update) in parts.into_iter().zip(updates) {
                    let revised = match update.as_ref() {
                        Ok(block) => block.revise(&part, &linkset, root_id, attachment),
                        Err(err) => Err(copy_update_error(err)),
                    };
                    runtime.posed.insert(
                        part.local_id,
                        PosedPart {
                            part: Arc::new(part),
                            update: Arc::new(revised),
                        },
                    );
                }
            }
            EditBack::Linkset { parts, updates } => {
                let Some(root_part) = parts.first() else {
                    return;
                };
                let root_id = root_part.local_id;
                let linkset = LinksetUpdateFlags::from_parts(root_part, &parts[1..]);
                for (part, update) in parts.into_iter().zip(updates) {
                    let revised = match update.as_ref() {
                        Ok(block) => block.revise(&part, &linkset, root_id, attachment),
                        Err(err) => Err(copy_update_error(err)),
                    };
                    // A runtime linkset member keeps its live state in the
                    // runtime set (Q71).
                    if let Some(prim) = runtime.parts.get_mut(&part.local_id) {
                        prim.part = part;
                        prim.update = Arc::new(revised);
                    }
                }
            }
        }
        self.stamp_changed(&mut runtime, root, window);
    }

    /// Texture, shape, extra parameters, click action or material.
    /// A denied size and a texture that did not change leave the part alone.
    /// A child shape edit stamps the root rez clock.
    pub(crate) fn apply_appearance(
        &self,
        local_id: u32,
        edit: &crate::prim_appearance::AppearanceEdit,
    ) -> crate::prim_appearance::AppearanceEffect {
        let _recount = PhysicalRecount(&self.physical_parts);
        let none = crate::prim_appearance::AppearanceEffect {
            stored: false,
            full: false,
            anim: false,
            physics: false,
            child_shape: false,
        };
        if self.hidden(local_id) {
            return none;
        }
        let Some(view) = self.view(local_id) else {
            return none;
        };
        let mut part = (*self.with_edits(Arc::clone(&view.part))).clone();
        let mut effect = crate::prim_appearance::apply_edit(&mut part, edit);
        // `UpdateExtraParam` calls `ScheduleFullAnimUpdate` after the shape write.
        if matches!(edit, crate::prim_appearance::AppearanceEdit::Extra { .. }) && effect.full {
            effect.anim = crate::prim_appearance::extra_full_with_anim(
                part.animations.is_some(),
                self.root_mesh_flags(local_id, &part),
            );
        }
        if !effect.stored {
            return none;
        }
        let root = self.root_local(local_id).unwrap_or(local_id);
        let linkset = self.linkset_for_edit(local_id, &part);
        let revised = match view.update.as_ref() {
            Ok(block) => block.revise(&part, &linkset, root, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part = part;
            prim.update = revised;
        } else if self.by_local_id.contains_key(&local_id) {
            runtime.posed.insert(
                local_id,
                PosedPart {
                    part: Arc::new(part),
                    update: revised,
                },
            );
        } else {
            return none;
        }
        if effect.child_shape && local_id != root {
            runtime.rezzed.insert(root, viewer_cache::utc_ticks());
        }
        self.stamp_changed(&mut runtime, root, window);
        effect
    }

    /// One prim media write — an UPDATE, a navigate or a script-driven set —
    /// applied the way [`Self::apply_appearance`] applies an appearance edit:
    /// the live part is cloned, `mutate` runs the pin's write against the
    /// clone, and a clone the write changed replaces the live part with its
    /// revised update block. A write that changed nothing — a refusal before
    /// its first face, or the `SetMediaEntry` no-op a null entry on a
    /// listless prim takes — leaves the part alone.
    ///
    /// A refused write that had already changed something keeps those
    /// changes: the pin mutates the live part in place and an exception cut
    /// short keeps whatever was written before it (docs/found/Q609.md), so
    /// the clone writes back and the change stamps the cache clock like any
    /// other edit. The one difference is the save: the pin's own `HasGroupChanged`
    /// never runs for a write that threw, and its in-memory partial state is
    /// lost at a region restart, while Ferroan's persists. The viewer offer
    /// is the frame's to make, and it offers only on success — the pin's
    /// schedule never runs for a throw either.
    ///
    /// `None` is the pin's missing part: a part that left between the
    /// caller's resolve and this write, or one the hidden set already holds.
    pub(crate) fn apply_media(
        &self,
        local_id: u32,
        mutate: impl FnOnce(&mut ObjectPart) -> crate::media_write::MediaRun,
    ) -> Option<crate::media_write::MediaRun> {
        let _recount = PhysicalRecount(&self.physical_parts);
        if self.hidden(local_id) {
            return None;
        }
        let view = self.view(local_id)?;
        let mut part = (*self.with_edits(Arc::clone(&view.part))).clone();
        let run = mutate(&mut part);
        if !run.wrote {
            return Some(run);
        }
        let root = self.root_local(local_id).unwrap_or(local_id);
        let linkset = self.linkset_for_edit(local_id, &part);
        let revised = match view.update.as_ref() {
            Ok(block) => block.revise(&part, &linkset, root, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part = part;
            prim.update = revised;
        } else if self.by_local_id.contains_key(&local_id) {
            runtime.posed.insert(
                local_id,
                PosedPart {
                    part: Arc::new(part),
                    update: revised,
                },
            );
        } else {
            // The part left between the resolve and this write; the pin's
            // request would have missed it too.
            return None;
        }
        self.stamp_changed(&mut runtime, root, window);
        Some(run)
    }

    /// Applies one render-material edit to a part (Q505): the entries and the
    /// overrides [`crate::gltf`] moved, then the `MatOvrd` column re-serialized
    /// from the override list the edit left, so the runtime part and the stored
    /// column agree. A hidden or gone part is left alone, and an edit that
    /// changed nothing leaves the part alone. `true` when the part changed, so
    /// the caller offers the `MaterialOvr | FullUpdate` the pin's
    /// `ScheduleOverrideUpdate` schedules. Render materials move no physics, so
    /// this does not run the physical recount an appearance edit does.
    pub(crate) fn apply_render_materials(
        &self,
        local_id: u32,
        op: impl FnOnce(&mut ObjectPart) -> bool,
    ) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let Some(view) = self.view(local_id) else {
            return false;
        };
        let mut part = (*self.with_edits(Arc::clone(&view.part))).clone();
        if !op(&mut part) {
            return false;
        }
        part.raw.mat_ovrd = crate::xml::materials_mat_ovrd(&part.shape.materials);
        let root = self.root_local(local_id).unwrap_or(local_id);
        let linkset = self.linkset_for_edit(local_id, &part);
        let revised = match view.update.as_ref() {
            Ok(block) => block.revise(&part, &linkset, root, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part = part;
            prim.update = revised;
        } else if self.by_local_id.contains_key(&local_id) {
            runtime.posed.insert(
                local_id,
                PosedPart {
                    part: Arc::new(part),
                    update: revised,
                },
            );
        } else {
            return false;
        }
        self.stamp_changed(&mut runtime, root, window);
        true
    }

    /// One part's dynamic-texture face write (Q604):
    /// [`crate::dynamic_texture::update_part`] runs against a clone of the
    /// live part, and the clone replaces it with its revised update block
    /// only when the pin's dirty gate let the stored entry change. A write
    /// the gate refused leaves the part alone. Texture writes move no
    /// physics, so this does not run the physical recount. `None` is the
    /// hidden or gone part; the caller then answers without a write.
    pub(crate) fn apply_dynamic_texture(
        &self,
        local_id: u32,
        texture_id: Uuid,
        face: i32,
    ) -> Option<crate::dynamic_texture::PartTextureUpdate> {
        if self.hidden(local_id) {
            return None;
        }
        let view = self.view(local_id)?;
        let mut part = (*self.with_edits(Arc::clone(&view.part))).clone();
        let update = crate::dynamic_texture::update_part(&mut part, texture_id, face);
        if !update.changed {
            return Some(update);
        }
        let root = self.root_local(local_id).unwrap_or(local_id);
        let linkset = self.linkset_for_edit(local_id, &part);
        let revised = match view.update.as_ref() {
            Ok(block) => block.revise(&part, &linkset, root, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part = part;
            prim.update = revised;
        } else if self.by_local_id.contains_key(&local_id) {
            runtime.posed.insert(
                local_id,
                PosedPart {
                    part: Arc::new(part),
                    update: revised,
                },
            );
        } else {
            return None;
        }
        self.stamp_changed(&mut runtime, root, window);
        Some(update)
    }

    /// Applies one part's texture-animation blob (Q432d's worked example,
    /// Q500's row): the 16 bytes the pin's `AddTextureAnimation` writes —
    /// empty when the mode is `ANIM_OFF` — onto the part, the update block
    /// re-serialized from it (`TextureAnim` column, prim_update's own
    /// clone). A hidden or gone part is left alone. The pin fires the part's
    /// full update for every prim its selection wrote, even when the bytes
    /// are the part already carried (`SceneObjectPart.cs` 7544-7546), so
    /// this does not gate on equality: `true` when the part existed and the
    /// write landed, and the caller offers the full update as the pin's
    /// `ScheduleUpdate(PrimUpdateFlags.FullUpdate)` does. Texture animation
    /// moves no physics, so this does not run the physical recount an
    /// appearance edit does.
    pub(crate) fn apply_texture_anim(&self, local_id: u32, blob: Vec<u8>) -> bool {
        if self.hidden(local_id) {
            return false;
        }
        let Some(view) = self.view(local_id) else {
            return false;
        };
        let mut part = (*self.with_edits(Arc::clone(&view.part))).clone();
        part.texture_animation = blob;
        let root = self.root_local(local_id).unwrap_or(local_id);
        let linkset = self.linkset_for_edit(local_id, &part);
        let revised = match view.update.as_ref() {
            Ok(block) => block.revise(&part, &linkset, root, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part = part;
            prim.update = revised;
        } else if self.by_local_id.contains_key(&local_id) {
            runtime.posed.insert(
                local_id,
                PosedPart {
                    part: Arc::new(part),
                    update: revised,
                },
            );
        } else {
            // The part left between the resolve and this write; the pin's
            // request would have missed it too.
            return false;
        }
        self.stamp_changed(&mut runtime, root, window);
        true
    }

    /// Flags, extra physics columns, a permission-mask edit, or a transfer.
    /// A missing part is left alone. A permission edit revises the root and
    /// stamps the cache clock even when no mask changes (`ScheduleFullUpdate`).
    pub(crate) fn apply_flag_edit(
        &self,
        edit: &crate::prim_flags::PrimFlagEdit,
    ) -> crate::prim_flags::FlagEffect {
        let _recount = PhysicalRecount(&self.physical_parts);
        let local_id = edit.local_id();
        if local_id == 0 || self.hidden(local_id) {
            return crate::prim_flags::FlagEffect::none();
        }
        let Some(ids) = self.group_local_ids(local_id) else {
            return crate::prim_flags::FlagEffect::none();
        };
        let Some(views) = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()
        else {
            return crate::prim_flags::FlagEffect::none();
        };
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let before = parts.clone();
        let effect = crate::prim_flags::apply_group(&mut parts, edit);
        self.track_actor_edits(&before, &parts);
        self.note_temporary_storage(&parts, edit);
        if !effect.stored && effect.crc_delta.iter().all(|(_, steps)| *steps == 0) {
            return effect;
        }
        let root = ids[0];
        let Some((root_part, children)) = parts.split_first() else {
            return effect;
        };
        let linkset = LinksetUpdateFlags::from_parts(root_part, children);
        for (view, (part, previous)) in views.iter().zip(parts.iter().zip(before.iter())) {
            let steps = effect
                .crc_delta
                .iter()
                .find(|(id, _)| *id == part.local_id)
                .map(|(_, steps)| *steps)
                .unwrap_or(0);
            if part == previous && steps == 0 {
                continue;
            }
            let revised = match view.update.as_ref() {
                Ok(block) => {
                    block.revise_steps(part, &linkset, root, steps, self.is_attachment(root))
                }
                Err(err) => Err(copy_update_error(err)),
            };
            let revised = Arc::new(revised);
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&part.local_id) {
                prim.part = part.clone();
                prim.update = revised;
            } else if self.by_local_id.contains_key(&part.local_id) {
                runtime.posed.insert(
                    part.local_id,
                    PosedPart {
                        part: Arc::new(part.clone()),
                        update: revised,
                    },
                );
            }
        }
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
        effect
    }

    /// `llSetObjectPermMask`'s write (`LSLSystemAPI.cs` 11641-11650 at
    /// Pin10): the **addressed part's** own mask field, set verbatim to
    /// `(uint)value`. No masking against the base, no god fold and no child
    /// adjustment — those are `prim_flags::apply_permissions`'s, the
    /// viewer's `ClientChangeObjectPermissions` edit, and this function is
    /// not it. `field` is the pin's switch index: 0 Base, 1 Owner, 2 Group,
    /// 3 Everyone, 4 NextOwner; any other index answers without writing, as
    /// the pin's `default: return` does. `None` is the gone or hidden part,
    /// which the pin's null-host return covers.
    ///
    /// The pin ends the write with `m_host.ParentGroup?.InvalidateDeepEffectivePerms()`
    /// (`SceneObjectGroup.Inventory.cs` 281-288), which flips the group's two
    /// cached-aggregate flags under its lock and **schedules no update**: the
    /// masks change in the scene and the viewers learn them at whatever full
    /// update comes next. Ferroan caches no aggregate to flip —
    /// `client_flags::LinksetPermissions::from_parts` folds on read — so its
    /// counterpart is the half that is observable here: the write lands on
    /// the live part, the part's stored update block is rebuilt from it so
    /// the scene's own state carries the new masks, the CRC takes no steps
    /// because the pin calls `ScheduleFullUpdate` nowhere on this path, and
    /// the persistence window is stamped so the change is saved. The frame
    /// offers nothing, as the pin sends nothing. docs/found/Q496.md records
    /// the shape (D222).
    pub(crate) fn set_object_perm_mask(&self, local_id: u32, field: u8, value: u32) -> Option<()> {
        if local_id == 0 || self.hidden(local_id) {
            return None;
        }
        let ids = self.group_local_ids(local_id)?;
        let views = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()?;
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let before = parts.clone();
        // The pin writes `m_host`, the calling part itself, so the addressed
        // part is the one the call names and not the group's root.
        let addressed = parts.iter_mut().find(|part| part.local_id == local_id)?;
        match field {
            0 => addressed.base_mask = value,
            1 => addressed.owner_mask = value,
            2 => addressed.group_mask = value,
            3 => addressed.everyone_mask = value,
            4 => addressed.next_owner_mask = value,
            _ => return None,
        }
        let root = ids[0];
        let (root_part, children) = parts.split_first()?;
        let linkset = LinksetUpdateFlags::from_parts(root_part, children);
        let is_attachment = self.is_attachment(root);
        for (view, (part, previous)) in views.iter().zip(parts.iter().zip(before.iter())) {
            if part == previous {
                continue;
            }
            let revised = match view.update.as_ref() {
                Ok(block) => block.revise_steps(part, &linkset, root, 0, is_attachment),
                Err(err) => Err(copy_update_error(err)),
            };
            let revised = Arc::new(revised);
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&part.local_id) {
                prim.part = part.clone();
                prim.update = revised;
            } else if self.by_local_id.contains_key(&part.local_id) {
                runtime.posed.insert(
                    part.local_id,
                    PosedPart {
                        part: Arc::new(part.clone()),
                        update: revised,
                    },
                );
            }
        }
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
        Some(())
    }

    // ── The script field writes (Q506) ────────────────────────────────────
    //
    // The eight P4.G12.9 functions write part fields the pin's
    // `LSLSystemAPI` reaches through `SceneObjectPart`'s setters and the
    // `Prim*` helpers: the floating text and its color, the two context-menu
    // labels, the click action, the particle blob and the sit flags. The
    // writes follow [`Self::apply_appearance`]'s shape — hidden check, view,
    // `with_edits` clone, mutate, revise, runtime write, stamp — with the
    // pin's own `ScheduleFullUpdate` counts as the CRC steps and the pin's
    // `SendPropertiesToAllClients` as the properties the frame pushes. The
    // link-number selection is [`Self::link_parts`], `GetLinkParts`'s port.

    /// The link-number constants (`SlConst.cs` 134-138).
    const LINK_SET: i32 = -1;
    const LINK_ALL_OTHERS: i32 = -2;
    const LINK_ALL_CHILDREN: i32 = -3;
    const LINK_THIS: i32 = -4;
    const LINK_ROOT: i32 = 1;

    /// The sit-flag bits (`SlConst.cs` 378-382). `SIT_FLAG_SIT_TARGET` is
    /// derived, never stored; the two stored bits are the mask
    /// `SitFlagsStored` keeps.
    const SIT_FLAG_SIT_TARGET: i32 = 1;
    const SIT_FLAG_ALLOW_UNSIT: i32 = 2;
    const SIT_FLAG_SCRIPTED_ONLY: i32 = 4;
    const SIT_FLAG_NO_COLLIDE: i32 = 16;
    const SIT_FLAG_NO_DAMAGE: i32 = 32;

    /// One script field write on one part. Every edit marks the group changed
    /// — the pin's `HasGroupChanged = true` runs unconditionally on every
    /// path that reaches a part — and the schedule counts are the pin's: the
    /// floating text only when its color or bytes changed
    /// (`SceneObjectPart.cs` 4321/4330), the touch label and the click action
    /// and the particle blob always (`LSLSystemAPI.cs` 4151, 4181, 10093 —
    /// the particle schedule runs on both the empty and the rules branch),
    /// and the sit label and the sit flags never (`4128-4138` schedules
    /// nothing; `PartSetSitFlags`'s property setters mark the group without
    /// scheduling). The sit and touch labels also push the part's object
    /// properties, which carry both names (`object_properties.rs`).
    pub(crate) fn apply_script_field(
        &self,
        local_id: u32,
        edit: &ScriptFieldEdit,
    ) -> ScriptWriteEffect {
        let _recount = PhysicalRecount(&self.physical_parts);
        if self.hidden(local_id) {
            return ScriptWriteEffect::none();
        }
        let Some(view) = self.view(local_id) else {
            return ScriptWriteEffect::none();
        };
        let mut part = (*self.with_edits(Arc::clone(&view.part))).clone();
        let (steps, properties) = match edit {
            ScriptFieldEdit::Text { text, color } => {
                let stored = crate::object_properties::cut_stored_text(
                    "Text",
                    text.clone(),
                    crate::object_properties::TEXT_LIMIT,
                );
                let changed = part.text != stored || part.color != *color;
                part.text = stored;
                part.color = *color;
                (u32::from(changed), false)
            }
            ScriptFieldEdit::TouchText { text } => {
                part.touch_name = crate::object_properties::cut_stored_text(
                    "TouchName",
                    text.clone(),
                    crate::object_properties::TOUCH_LIMIT,
                );
                (1, true)
            }
            ScriptFieldEdit::SitText { text } => {
                part.sit_name = crate::object_properties::cut_stored_text(
                    "SitName",
                    text.clone(),
                    crate::object_properties::SIT_LIMIT,
                );
                (0, true)
            }
            ScriptFieldEdit::ClickAction { action } => {
                part.click_action = *action;
                (1, false)
            }
            ScriptFieldEdit::Particles { blob } => {
                part.particles = blob.clone();
                (1, false)
            }
            ScriptFieldEdit::SitFlags { flags } => {
                part.allow_unsit = flags & Self::SIT_FLAG_ALLOW_UNSIT != 0;
                part.scripted_sit_only = flags & Self::SIT_FLAG_SCRIPTED_ONLY != 0;
                part.sit_flags_stored =
                    flags & (Self::SIT_FLAG_NO_COLLIDE | Self::SIT_FLAG_NO_DAMAGE);
                (0, false)
            }
            ScriptFieldEdit::Sound {
                sound,
                gain,
                flags,
                radius,
            } => {
                part.sound = *sound;
                part.sound_gain = *gain;
                part.sound_flags = *flags;
                if let Some(radius) = radius {
                    part.sound_radius = *radius;
                }
                // `LoopSound` 344–345 and 366–367 calls
                // `ScheduleFullUpdate` and then `SendFullUpdateToAllClients`,
                // and each increments `PseudoCRC` on its own way past the null
                // group (`SceneObjectPart.cs` 3404 and 3581). A part this
                // method reached has a group — `view` and the hidden check
                // above already answered — so both increments land and the
                // count is two. `ScheduleFullUpdate`'s zero-client early return
                // at 3405–3406 sits after its increment, so the count does not
                // depend on who is logged in; its null-group guard at
                // 3401–3402 sits before one, and this method never reaches a
                // part whose group is gone.
                (2, false)
            }
        };
        let root = self.root_local(local_id).unwrap_or(local_id);
        let linkset = self.linkset_for_edit(local_id, &part);
        let revised = match view.update.as_ref() {
            Ok(block) => block.revise_steps(&part, &linkset, root, steps, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let window = self.persist_sample();
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part = part;
            prim.update = revised;
        } else if self.by_local_id.contains_key(&local_id) {
            runtime.posed.insert(
                local_id,
                PosedPart {
                    part: Arc::new(part.clone()),
                    update: revised,
                },
            );
        } else {
            return ScriptWriteEffect::none();
        }
        self.stamp_changed(&mut runtime, root, window);
        ScriptWriteEffect {
            crc_delta: vec![(local_id, steps)],
            properties: if properties {
                vec![local_id]
            } else {
                Vec::new()
            },
        }
    }

    /// `GetLinkParts` (LSLSystemAPI.cs 7050-7079): the parts a link number
    /// selects, or empty when the host resolves no group. The pin keeps two
    /// orders apart and so does this: the set-shaped cases walk
    /// `group.Parts.OrderBy(p => p.LinkNum)` (LSLSystemAPI.cs 7057-7064) and
    /// sort, while `GetLinkNumPart` reads `m_parts.GetArray()` and stays in
    /// storage order. `LINK_SET` is every prim including the script's own;
    /// `LINK_ALL_OTHERS` every prim but it; `LINK_ALL_CHILDREN` every prim but
    /// the root; `LINK_THIS` the script's own prim; `0` and `LINK_ROOT` the
    /// root. The group's own order is link order root-first (Q71), and the
    /// stable sort by the resolved link number keeps that answer even where a
    /// stored order and the link numbers disagree. A positive number takes the
    /// default branch's `1 < n <= PrimCount` guard (LSLSystemAPI.cs
    /// 7072-7077) and then — inside that guard only — `GetLinkNumPart`'s
    /// position-then-scan lookup (SceneObjectGroup.cs 4192-4215) in storage
    /// order: a number past the part count selects nothing even where a stored
    /// part carries that LinkNum, as the pin's script path never calls the
    /// scan outside the guard, and two stored parts sharing a link number
    /// resolve to the one the storage order puts at the index or at the scan's
    /// hit, not to the one the sorted order puts there. An unknown negative
    /// number selects nothing, as the pin's default branch does.
    pub(crate) fn link_parts(&self, host: u32, link_number: i32) -> Vec<u32> {
        // Storage order: the admitted rows for a stored group, `link_order`
        // for a runtime one. This is the order `m_parts.GetArray()` gives the
        // pin (MapAndArray.cs 168-179 copies `m_dict.Values`), and the order
        // `GetLinkNumPart`'s position check and its scan both read
        // (SceneObjectGroup.cs 4201-4213).
        let Some(stored) = self.group_local_ids(host) else {
            return Vec::new();
        };
        let mut ordered: Vec<(i32, u32)> = stored
            .iter()
            .map(|&id| (self.part_link_num(id).unwrap_or(0), id))
            .collect();
        ordered.sort_by_key(|(link_num, _)| *link_num);
        let ids: Vec<u32> = ordered.into_iter().map(|(_, id)| id).collect();
        let Some(&first) = ids.first() else {
            return Vec::new();
        };
        let root = self.root_local(host).unwrap_or(first);
        match link_number {
            Self::LINK_SET => ids,
            Self::LINK_ALL_OTHERS => ids.into_iter().filter(|&id| id != host).collect(),
            Self::LINK_ALL_CHILDREN => ids.into_iter().filter(|&id| id != root).collect(),
            Self::LINK_THIS => vec![host],
            0 | Self::LINK_ROOT => vec![root],
            n if n > Self::LINK_ROOT => {
                let Some(n) = usize::try_from(n).ok() else {
                    return Vec::new();
                };
                // The guard is the pin's own: GetLinkParts' default branch
                // resolves a positive number only inside
                // `1 < n <= PrimCount` (LSLSystemAPI.cs 7072-7077,
                // PrimCount = m_parts.Count, SceneObjectGroup.cs 620-624),
                // and the comment at 7047 says a number past the last prim
                // selects nothing. GetLinkNumPart's scan (4192-4215) would
                // not bounds-check, but the script path never calls it
                // outside the guard — and a stored child can carry a LinkNum
                // past the part count: the OAR read keeps it (finish_parts'
                // original branch) and the MySQL loader keeps it (objects.rs'
                // group build), where the pin's script path still selects
                // nothing for it.
                // Both of `GetLinkNumPart`'s reads are in storage order: the
                // position check `parts[linknum - 1]` (SceneObjectGroup.cs
                // 4201-4207) and the scan under it (4209-4213). Sorting before
                // either answers a different part wherever two stored parts
                // share a link number — for `[2, 2, 1]` in storage order the
                // pin's `parts[1]` is the second 2 while the sorted vector
                // puts the first at index 1, and for `[2, 3, 2]` the pin's
                // scan reaches the first 2 while the sorted vector's index 1
                // holds the later one — so `llSetLinkColor` and
                // `llSetLinkAlpha` would paint the other part. The two vectors
                // hold the same count, so the guard above reads the same
                // either way.
                if n > stored.len() {
                    return Vec::new();
                }
                let at = stored[n - 1];
                if self.part_link_num(at) == Some(n as i32) {
                    return vec![at];
                }
                stored
                    .into_iter()
                    .find(|&id| self.part_link_num(id) == Some(n as i32))
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// A part's `LinkNum` (SceneObjectPart.cs 1204): the runtime part's own,
    /// else the stored group's row for it — the position the prepared part
    /// carries. Admission builds the local-id index, the position and the
    /// snapshot together from the same row and the group's array stays
    /// immutable, so the position is the row's own and the lookup is the
    /// media count's, not a scan: `link_parts` asks about every member of
    /// every group, and the stored-only state is the steady one — the
    /// runtime starts empty at region startup and only the rez and link
    /// commits fill it. The link number never changes at runtime, so the
    /// stored row answers for a part the runtime does not hold; a part
    /// nowhere answers `None`, which [`Self::link_parts`] sorts as the
    /// lowest — the position a group Ferroan builds never reaches.
    pub(crate) fn part_link_num(&self, local_id: u32) -> Option<i32> {
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                return Some(prim.part.link_num);
            }
        }
        let &index = self.by_local_id.get(&local_id)?;
        let entry = self.parts.get(index)?;
        let group = self.groups.get(entry.group)?;
        group.parts.get(entry.part).map(|part| part.link_num)
    }

    /// `PartSitFlags` (LSLSystemAPI.cs 17034-17041): the stored NO_COLLIDE
    /// and NO_DAMAGE bits, then the derived sit-target, allow-unsit and
    /// scripted-only bits. `None` for a gone or hidden part — the read
    /// answers the missing part as the pin's null host answers 0.
    pub(crate) fn part_sit_flags(&self, local_id: u32) -> Option<i32> {
        self.script_part(local_id)
            .map(|part| Self::sit_flags_of(&part))
    }

    fn sit_flags_of(part: &ObjectPart) -> i32 {
        let mut flags =
            part.sit_flags_stored & (Self::SIT_FLAG_NO_COLLIDE | Self::SIT_FLAG_NO_DAMAGE);
        if part.sit_target_active {
            flags |= Self::SIT_FLAG_SIT_TARGET;
        }
        if part.allow_unsit {
            flags |= Self::SIT_FLAG_ALLOW_UNSIT;
        }
        if part.scripted_sit_only {
            flags |= Self::SIT_FLAG_SCRIPTED_ONLY;
        }
        flags
    }

    /// A part's `UUID`. The `SRC_TARGET_KEY` fallback names the part the
    /// rules apply to (`LSLSystemAPI.cs` 10055-10060), so the link particle
    /// write resolves it per part; a gone or hidden part answers `None`.
    pub(crate) fn part_uuid(&self, local_id: u32) -> Option<Uuid> {
        Some(self.script_part(local_id)?.uuid)
    }

    /// A part's `LastOwnerID` (SceneObjectPart.cs 1547-1555), which
    /// `iwGetLastOwner` (`LSLSystemAPI.cs` 5125 at Pin10) answers whole: the
    /// field a transfer writes, seeded from the owner when the part is built
    /// (486) and kept apart from `OwnerID`, the creator's and every task
    /// item's own last owner. A part the store does not hold answers `None`,
    /// and the read answers that with the zero key — the pin has no null-host
    /// arm and `m_host.` would throw there, the divergence `docs/found/Q557.md`
    /// records.
    pub(crate) fn part_last_owner(&self, local_id: u32) -> Option<Uuid> {
        Some(self.script_part(local_id)?.last_owner_id)
    }

    #[cfg(test)]
    pub(crate) fn part_state(&self, local_id: u32) -> Option<PartState> {
        let part = self.script_part(local_id)?;
        // The live wire CRC off the view's update block: the admitted entry
        // carries the restored baseline before any write, the runtime entry
        // the revised one after.
        let crc = self
            .view(local_id)
            .and_then(|view| match view.update.as_ref() {
                Ok(update) => Some(update.crc()),
                Err(_) => None,
            });
        Some(PartState {
            text: part.text.clone().into_bytes(),
            color: part.color,
            touch_name: part.touch_name.clone().into_bytes(),
            sit_name: part.sit_name.clone().into_bytes(),
            click_action: part.click_action,
            particles: part.particles.clone(),
            texture_animation: part.texture_animation.clone(),
            allow_unsit: part.allow_unsit,
            scripted_sit_only: part.scripted_sit_only,
            sit_flags_stored: part.sit_flags_stored,
            sit_target_active: part.sit_target_active,
            sit_flags: Self::sit_flags_of(&part),
            crc,
        })
    }

    /// P3.61 (Q181): the `PhysicsTooComplex` guard (`SceneObjectGroup.cs`
    /// 3462–3465) for one complexity refusal: a deleted group (`hidden`) or
    /// a group that is already non-physical (`!UsesPhysics`, 510–514) carries
    /// nothing out, and the frame alerts nobody for it. `Some` is the owner
    /// the alert goes to; `None` is the guard and an id that names no group.
    pub(crate) fn refusal_target(&self, root: u32) -> Option<Uuid> {
        if root == 0 || self.hidden(root) {
            return None;
        }
        self.group_local_ids(root)?;
        let view = self.view(root)?;
        (view.part.flags & PHYSICS != 0).then_some(view.part.owner_id)
    }

    /// P3.61 (Q181): the engine-driven non-physical result —
    /// `CarryOutPhysicsRefusal`'s `ScriptSetPhysicsStatus(false)`
    /// (`SceneObjectGroup.cs` 3528–3534, 3536–3544), which is
    /// `UpdateFlags(false, IsTemporary, IsPhantom, IsVolumeDetect)`: the
    /// PHYSICS bit clears through the same stored path a viewer's flag edit
    /// takes, so the changed parts advance their wire CRC and the frame
    /// offers their full updates, and the root is marked physics dirty so
    /// the frame's sync gives every part its static body. The temporary and
    /// phantom bits ride along as the group holds them (498–502, 523–527),
    /// as C# passes `IsTemporary` and `IsPhantom` unchanged.
    ///
    /// The guard is [`Self::refusal_target`]: a group it refuses is left
    /// alone, so a second refusal for the same object raises nothing.
    pub(crate) fn clear_physics_refusal(&self, root: u32) -> Option<crate::prim_flags::FlagEffect> {
        let _recount = PhysicalRecount(&self.physical_parts);
        self.refusal_target(root)?;
        let view = self.view(root)?;
        let edit = crate::prim_flags::PrimFlagEdit::Flags {
            local_id: root,
            use_physics: false,
            temporary: view.part.flags & TEMPORARY_ON_REZ != 0,
            phantom: view.part.flags & PHANTOM != 0,
            extra: None,
        };
        let effect = self.apply_flag_edit(&edit);
        // `DoPhysicsPropertyUpdate` takes the parts out of physics
        // (`SceneObjectPart.cs` 2494+). The frame's sync is this port's
        // actor path, and it re-syncs the roots marked dirty; the frame
        // calls it again in the same tick, so the static bodies land there.
        self.runtime().physics_dirty.insert(root);
        Some(effect)
    }

    /// `BuySellModule.BuyObject`'s original branch (123–156) over one
    /// admitted or rezzed group: [`crate::buy::apply_set_owner`] for the
    /// ownership and the fold, [`crate::buy::apply_propagate_inventory`] for
    /// the propagate loop, the root's sale reset to Not, 10 and click action
    /// 0, `HasGroupChanged`, and the two `ScheduleFullUpdate` steps the
    /// branch leaves on the root — `SetOwner`'s and the branch's own, each
    /// stepping the wire CRC once and taking the `FullUpdate` word when a
    /// client is connected (the frame offers the full update per open
    /// viewer, as the schedules do elsewhere). The sale overlay the
    /// `ObjectSaleInfo` writes leaves the root here: the reset lands on the
    /// part itself, and a stale overlay would reapply over it.
    /// `cgroup` is the packet-less group id the module passes
    /// (`remoteClient.ActiveGroupId`, zero by default). A hidden or unknown
    /// root changes nothing and answers false.
    pub(crate) fn buy_original(
        &self,
        root: u32,
        buyer: Uuid,
        cgroup: Uuid,
        propagate: bool,
        bypass: bool,
    ) -> bool {
        if root == 0 || self.hidden(root) {
            return false;
        }
        let Some(ids) = self.group_local_ids(root) else {
            return false;
        };
        let Some(views) = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let before = parts.clone();
        crate::buy::apply_set_owner(&mut parts, buyer, cgroup, bypass);
        if propagate {
            crate::buy::apply_propagate_inventory(&mut parts, buyer);
        }
        // The root's sale reset (148–150).
        if let Some(root_part) = parts.first_mut() {
            root_part.sale_type = crate::buy::SALE_TYPE_NOT;
            root_part.sale_price = 10;
            root_part.click_action = 0;
        }
        // The two schedules both land on the root (154 and `SetOwner`'s
        // 3941); no child part is scheduled.
        let mut steps: Vec<(u32, u32)> = Vec::new();
        if let Some(root_part) = parts.first() {
            steps.push((root_part.local_id, 2));
        }
        let Some((root_part, children)) = parts.split_first() else {
            return false;
        };
        let linkset = LinksetUpdateFlags::from_parts(root_part, children);
        for (view, (part, previous)) in views.iter().zip(parts.iter().zip(before.iter())) {
            let taken = steps
                .iter()
                .find(|(id, _)| *id == part.local_id)
                .map(|(_, steps)| *steps)
                .unwrap_or(0);
            if part == previous && taken == 0 {
                continue;
            }
            let revised = match view.update.as_ref() {
                Ok(block) => {
                    block.revise_steps(part, &linkset, root, taken, self.is_attachment(root))
                }
                Err(err) => Err(copy_update_error(err)),
            };
            let revised = Arc::new(revised);
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&part.local_id) {
                prim.part = part.clone();
                prim.update = revised;
            } else if self.by_local_id.contains_key(&part.local_id) {
                runtime.posed.insert(
                    part.local_id,
                    PosedPart {
                        part: Arc::new(part.clone()),
                        update: revised,
                    },
                );
            }
            if part.local_id == root {
                // The reset owns the sale now.
                runtime.sale.remove(&root);
            }
        }
        // `HasGroupChanged = true` (152).
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
        true
    }

    /// The group's live parts for the buy's readings: the root first, then the
    /// children, each with the pending text and sale overlays applied — the
    /// state `BuyObject` reads off the group it holds (`EffectiveOwnerPerms`
    /// at `BuySellModule.cs` 124 and 159, the sale fields the module's checks
    /// compare, and the task inventory the contents branch walks). A missing,
    /// hidden or shadowed root is absent, as [`Self::parts_of`] is.
    pub(crate) fn buy_parts(&self, root: u32) -> Option<(ObjectPart, Vec<ObjectPart>)> {
        let ids = self.group_local_ids(root)?;
        let views = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()?;
        let parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let (root_part, children) = parts.split_first()?;
        Some((root_part.clone(), children.to_vec()))
    }

    /// The copy branch's snapshot (`BuySellModule.cs` 176–188): the live group
    /// with the sale reset the serializer sees already applied — the root's
    /// sale type Not, price 10 and click action 0. The reset is not written
    /// back: C# restores the sale fields before the branch ends, so the live
    /// object keeps its sale and only the copy sees the reset.
    pub(crate) fn buy_copy_snapshot(&self, root: u32) -> Option<crate::ObjectGroup> {
        let mut group = self.snapshot_group(root)?;
        if let Some(part) = group.parts.first_mut() {
            part.sale_type = crate::buy::SALE_TYPE_NOT;
            part.sale_price = 10;
            part.click_action = 0;
        }
        Some(group)
    }

    /// `RemoveInventoryItem`'s scene half (`SceneObjectPartInventory.cs`
    /// 1472–1495), run once the region's buy worker has the move queued
    /// (`RemoveNonCopyTaskItemFromPrim` 2028–2047 over the bought group's
    /// root) or the frame places a script rez (`Scene.RezObject` 3364–3368
    /// takes a no-copy row out of the calling part's own
    /// `sourcePart.Inventory`): each id leaves the task inventory of the part `part`
    /// names — the item gone, that part's inventory serial stepped, the
    /// group's changed flag stamped on the group's root as
    /// `ParentGroup.HasGroupChanged` stamps it — and each removal's
    /// `ScheduleFullUpdate` steps that part's wire CRC once and takes the
    /// `FullUpdate` word. The answer is the number of items that left, which
    /// is the holder's step count for the frame's full-update offer. An id
    /// the part does not hold is skipped, as the C# null-item return
    /// (2030–2031) is. `HasInventoryChanged` is the pin's scene-side
    /// inventory dirty flag; Ferroan keeps no counterpart, and the changed
    /// flag and schedules are the whole of what the wire sees.
    pub(crate) fn remove_task_items(&self, part: u32, item_ids: &[Uuid]) -> usize {
        if part == 0 || self.hidden(part) || item_ids.is_empty() {
            return 0;
        }
        // The group the part belongs to: the rows leave the part itself and
        // the group's changed flag lands on its root, as the pin's
        // `m_part.Inventory` and `ParentGroup.HasGroupChanged` split them.
        let Some(root) = self.root_local(part) else {
            return 0;
        };
        // The holder's block rebuilds with the group's linkset flags, as the
        // flag edits do; only the holder's block is revised and scheduled,
        // the removals all landing on it.
        let Some(ids) = self.group_local_ids(part) else {
            return 0;
        };
        let Some(views) = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()
        else {
            return 0;
        };
        // The group's ids run root first, so the holder is wherever the part
        // sits in it; a part the group does not place has no block to revise.
        let Some(held) = ids.iter().position(|id| *id == part) else {
            return 0;
        };
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let mut removed = 0usize;
        {
            let holder = &mut parts[held];
            for item_id in item_ids {
                if let Some(position) = holder
                    .items
                    .iter()
                    .position(|item| &item.item_id == item_id)
                {
                    holder.items.remove(position);
                    removed += 1;
                }
            }
            if removed == 0 {
                return 0;
            }
            // The serial steps once per removal (1490), and the wire reading
            // of an unset serial over items is the 1 the C# counter reaches
            // after its first step from zero.
            holder.inventory_serial = Some(
                holder
                    .inventory_serial
                    .unwrap_or(0)
                    .wrapping_add(removed as u32),
            );
        }
        let linkset = LinksetUpdateFlags::from_parts(&parts[0], &parts[1..]);
        let revised = match views[held].update.as_ref() {
            Ok(block) => block.revise_steps(
                &parts[held],
                &linkset,
                root,
                removed as u32,
                self.is_attachment(root),
            ),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let holder = parts[held].clone();
        {
            // The guard scopes to the write: `stamp_changed` takes the same
            // lock below, and it is not reentrant.
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&part) {
                prim.part = holder;
                prim.update = revised;
            } else if self.by_local_id.contains_key(&part) {
                runtime.posed.insert(
                    part,
                    PosedPart {
                        part: Arc::new(holder),
                        update: revised,
                    },
                );
            }
        }
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
        removed
    }

    /// `llSetRemoteScriptAccessPin` (Q452): the pin's whole body is the one
    /// statement `m_host.ScriptAccessPin = pin` (`LSLSystemAPI.cs`
    /// 2961-2964 at Pin10), and the property is a plain field set
    /// (`SceneObjectPart.cs` 813-816) — no `HasGroupChanged`, no scheduled
    /// update, no viewer offer, and the pin is not a wire field: no update
    /// block carries it. The write therefore lands on the part the call names
    /// (`m_host`, the calling script's own part and not the group's root, as
    /// [`Self::set_object_perm_mask`] writes), revises the stored block with
    /// zero CRC steps — the posed layer takes a block, and the revised block
    /// is the bytes the pin's unscheduled state leaves — and stamps nothing
    /// changed: as in the pin, the column reaches the store on the group's
    /// next edit or full save, and `timeLastChanged` stays. A hidden, unknown
    /// or unresolvable part answers no write, the null-host shape the other
    /// scene writes answer.
    pub(crate) fn set_script_access_pin(&self, local_id: u32, pin: i32) -> bool {
        if local_id == 0 || self.hidden(local_id) {
            return false;
        }
        let Some(view) = self.view(local_id) else {
            return false;
        };
        let mut part = (*self.with_edits(Arc::clone(&view.part))).clone();
        part.script_access_pin = pin;
        let root = self.root_local(local_id).unwrap_or(local_id);
        let linkset = self.linkset_for_edit(local_id, &part);
        let revised = match view.update.as_ref() {
            Ok(block) => block.revise_steps(&part, &linkset, root, 0, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&local_id) {
            prim.part = part;
            prim.update = revised;
        } else if self.by_local_id.contains_key(&local_id) {
            runtime.posed.insert(
                local_id,
                PosedPart {
                    part: Arc::new(part),
                    update: revised,
                },
            );
        } else {
            return false;
        }
        true
    }

    /// The commit the pin's exclusive removal leaves standing when the add
    /// that follows it aborts: `RemoveInventoryItem` (1472-1500 at Pin10) has
    /// already run when `AddInventoryItem` answers the empty name (1075-1076),
    /// Ferroan's cap or a taken item id (1098-1099), so the removal's own
    /// effects answer with it — the item gone, the inventory serial stepped
    /// once (1490), the group's changed flag stamped (1493) and the removal's
    /// `ScheduleFullUpdate` (1494) stepping the addressed part's wire CRC once
    /// and revising the block. This is the same commit
    /// [`Self::remove_task_items`] performs for the removal flows, for the one
    /// removal; the pin's other removal effects — the replaced item's script
    /// stop (`RemoveScriptInstance`, 1050-1051), the `Scripted` bit reclaim
    /// (1487) and the deep permission invalidation (1489) — are the
    /// no-counterpart set docs/found/Q452.md records.
    fn commit_exclusive_removal(
        &self,
        local_id: u32,
        part: &mut ObjectPart,
        update: &Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
        root: u32,
    ) {
        // The serial steps once per removal (1490), and the wire reading of
        // an unset serial over items is the 1 the C# counter reaches after
        // its first step from zero, as in [`Self::remove_task_items`].
        part.inventory_serial = Some(part.inventory_serial.unwrap_or(0).wrapping_add(1));
        let linkset = self.linkset_for_edit(local_id, part);
        let revised = match update.as_ref() {
            Ok(block) => block.revise_steps(part, &linkset, root, 1, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let part = part.clone();
        {
            // The guard scopes to the write: `stamp_changed` takes the same
            // lock below, and it is not reentrant.
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&local_id) {
                prim.part = part;
                prim.update = revised;
            } else if self.by_local_id.contains_key(&local_id) {
                runtime.posed.insert(
                    local_id,
                    PosedPart {
                        part: Arc::new(part),
                        update: revised,
                    },
                );
            }
        }
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
    }

    /// The scene half of the pin's `RezScriptFromPrim` copy
    /// (`Scene.Inventory.cs` 2753-2856 at Pin10): one item lands in the
    /// addressed part's task inventory as `AddInventoryItemExclusive`
    /// (`SceneObjectPartInventory.cs` 1041-1059) lands it. The pin's
    /// exclusive removal of the first same-name item (1046-1056) runs first —
    /// its `RemoveInventoryItem` (1472-1500) commits before the add — then
    /// `AddInventoryItem` (1072-1108): the name
    /// `FindAvailableInventoryName` (1011-1024) chooses, `ParentID`,
    /// `ParentPartID` and `GroupID` from the part (1078-1081), the random id
    /// in under `TryAdd` (1085), the inventory serial stepped once for the add
    /// (1093) and once more for the removal (1490), so a same-name
    /// replacement steps it twice, the `Scripted` bit set for a script item
    /// (492 — the pin sets it in `CreateScriptInstance`, which the frame
    /// defers to its worker and the worker cannot write part state, so the
    /// bit rides the item's landing), the group marked changed (1107) and the
    /// addressed part's block revised at the CRC steps the pin's removal
    /// scheduled (1494) — the add itself schedules nothing.
    ///
    /// An add that aborts at its own gate — the empty name (1075-1076),
    /// Ferroan's cap, the taken item id (1098-1099) — answers with the
    /// removal standing: the pin's removal committed before the add ran (1053
    /// before 1058), so [`Self::commit_exclusive_removal`] carries the gap to
    /// the part, the serial and the wire block, and the group's changed flag,
    /// and only the copy fails to land.
    ///
    /// Four things the pin runs here have no Ferroan counterpart, and each is
    /// recorded in docs/found/Q452.md: the exclusive removal stops the
    /// replaced item's running script (`RemoveScriptInstance`, 1050-1051),
    /// and Ferroan has no stop path for a replaced item's session; the
    /// removal takes the `Scripted` bit back when the last script leaves
    /// (1487), which this add's own bit-setting masks wherever the add lands
    /// and which has no counterpart on the abort paths the removal now stands
    /// on, as in [`Self::remove_task_items`]; `HasInventoryChanged` (1094) is
    /// the pin's scene-side dirty flag, as in [`Self::remove_task_items`];
    /// and `TriggerScriptChangedEvent(Changed.INVENTORY)` with
    /// `AggregateInnerPerms` (1104-1106) have no delivery or permission
    /// recompute path yet.
    ///
    /// The handler's check chain resolves the part before the call, so a
    /// hidden, unknown or partless destination here answers
    /// [`TaskItemAdd::Silent`] — the pin's own no-chat shape — rather than
    /// invent a refusal the pin cannot speak.
    pub(crate) fn add_task_item(&self, local_id: u32, mut item: InventoryItem) -> TaskItemAdd {
        if local_id == 0 || self.hidden(local_id) {
            return TaskItemAdd::Silent;
        }
        let Some(ids) = self.group_local_ids(local_id) else {
            return TaskItemAdd::Silent;
        };
        let Some(views) = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()
        else {
            return TaskItemAdd::Silent;
        };
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let Some(index) = parts.iter().position(|part| part.local_id == local_id) else {
            return TaskItemAdd::Silent;
        };
        // The exclusive removal (1046-1056): the first item of the same name
        // leaves before the add. The pin's dictionary enumeration order is
        // its insertion order for a dictionary without removals, which is the
        // stored order the vector keeps.
        let part = &mut parts[index];
        let wanted = item.name.clone();
        let mut replaced = false;
        if let Some(position) = part.items.iter().position(|i| i.name == wanted) {
            part.items.remove(position);
            replaced = true;
        }
        // The add's gates, in the pin's order. The pin's removal has already
        // committed when they run (1053 before the add at 1058), so an abort
        // at any of them answers with the removal standing —
        // [`Self::commit_exclusive_removal`] carries its item, serial, wire
        // CRC step and changed stamps — and only the copy fails to land.
        let mut abort: Option<TaskItemAdd> = None;
        // `FindAvailableInventoryName` (1011-1024, called at 1074): the name
        // as it stands when free, else the original with the next free
        // numeric suffix, "name 1" through "name 255", and `String.Empty`
        // (1023) when the suffixes run out.
        let mut name = wanted;
        if part.items.iter().any(|i| i.name == name) {
            let mut chosen = None;
            let mut suffix = 1;
            while suffix < 256 {
                let try_name = format!("{name} {suffix}");
                if !part.items.iter().any(|i| i.name == try_name) {
                    chosen = Some(try_name);
                    break;
                }
                suffix += 1;
            }
            match chosen {
                Some(chosen) => name = chosen,
                None => name = String::new(),
            }
        }
        // `AddInventoryItem`'s length gate (1074-1076), the one place the
        // pin drops the add, and it catches both producers of the empty
        // string: the exhausted search above, and a free `""` original —
        // `FindAvailableInventoryName` returns a free name unchanged
        // (1012-1013), so a free `""` reaches the gate as `""` (a taken
        // `""` runs its " 1" through " 255" suffixes out and ends at the
        // same empty string). The add returns before `TryAdd`, after the
        // removal above has already run and committed, as the pin's does:
        // `CreateScriptInstance` then finds no item (500-509) and the call
        // posts no start.
        if name.is_empty() {
            abort = Some(TaskItemAdd::Silent);
        }
        // Ferroan's own cap, the one the pin does not have: the observed
        // count is the length the add would make, past the cap as the store
        // load's own count reads it (`objects.rs` 507-524), reported on
        // `object.task-items` with this row's route.
        if abort.is_none() {
            let observed = part.items.len() as u64 + 1;
            if observed > MAX_TASK_ITEMS {
                refuse(
                    OBJECT_TASK_ITEMS,
                    Kind::Hard,
                    MAX_TASK_ITEMS,
                    observed,
                    "remote-load",
                );
                abort = Some(TaskItemAdd::Cap);
            } else if part.items.iter().any(|i| i.item_id == item.item_id) {
                // `TryAdd`'s refusal (1085, 1098-1099): the random item id
                // already taken adds nothing and marks nothing. The pin's
                // `UUID.Random()` makes this all but unreachable; the shape
                // is the pin's.
                abort = Some(TaskItemAdd::Silent);
            }
        }
        if let Some(abort) = abort {
            if replaced {
                self.commit_exclusive_removal(local_id, part, &views[index].update, ids[0]);
            }
            return abort;
        }
        let is_script = item.asset_type == ASSET_TYPE_LSL_TEXT;
        // `AddInventoryItem`'s overwrites (1078-1081): the part's own ids
        // and group, and the name `FindAvailableInventoryName` chose.
        item.parent_id = part.uuid;
        item.parent_part_id = part.uuid;
        item.name = name;
        item.group_id = part.group_id;
        part.items.push(item);
        if is_script {
            part.flags |= SCRIPTED;
        }
        // The serial steps once per add (1093) and once more for the removal's
        // own step (1490): a same-name replacement steps it twice. The wire
        // reading of an unset serial over items is the 1 the C# counter
        // reaches after its first step from zero, as in
        // [`Self::remove_task_items`].
        part.inventory_serial = Some(
            part.inventory_serial
                .unwrap_or(0)
                .wrapping_add(1 + u32::from(replaced)),
        );
        let root = ids[0];
        let linkset = self.linkset_for_edit(local_id, part);
        let revised = match views[index].update.as_ref() {
            Ok(block) => block.revise_steps(
                part,
                &linkset,
                root,
                u32::from(replaced),
                self.is_attachment(root),
            ),
            Err(err) => Err(copy_update_error(err)),
        };
        let revised = Arc::new(revised);
        let part = part.clone();
        {
            // The guard scopes to the write: `stamp_changed` takes the same
            // lock below, and it is not reentrant.
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&local_id) {
                prim.part = part;
                prim.update = revised;
            } else if self.by_local_id.contains_key(&local_id) {
                runtime.posed.insert(
                    local_id,
                    PosedPart {
                        part: Arc::new(part),
                        update: revised,
                    },
                );
            }
        }
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
        TaskItemAdd::Added
    }

    /// `osMakeNotecard`'s item write (`SceneObjectPartInventory.cs`
    /// 1072-1108 `AddInventoryItem` with `allowedDrop` false, at Pin10): the
    /// addressed part's own task inventory gains one notecard item, the
    /// requested name taking [`crate::notecard::find_available_name`]'s next
    /// free `"name 1"` through `"name 255"` when the prim already holds it,
    /// and nothing at all when the resolved name is empty — the pin's
    /// `if (name.Length == 0) return;` (1074-1076), the one check that
    /// refuses both an empty request the prim does not hold and the
    /// exhausted scan, with the call still answering void and the asset the
    /// pin stored before the add staying orphaned there exactly as it stays
    /// here.
    ///
    /// The write follows [`Self::set_object_perm_mask`]'s shape — hidden
    /// check, views, `with_edits` clones, the addressed part mutated, revised
    /// blocks, runtime write, stamp — with the pin's own zero
    /// `ScheduleFullUpdate` count as the CRC steps: `AddInventoryItem`
    /// schedules nothing, its `TriggerScriptChangedEvent` (1101-1104) reaching
    /// scripts and no wire, and `AggregateInnerPerms` and
    /// `InvalidateDeepEffectivePerms` (1108 and `SceneObjectPart.cs`
    /// 2661-2680) flipping cached aggregates Ferroan caches none of
    /// (`client_flags::LinksetPermissions::from_parts` folds on read). The
    /// addressed part's stored update block rebuilds from it — the part's
    /// inventory serial steps once per add (1093), wrapping as the pin's
    /// unchecked increment does, the way [`Self::remove_task_items`] steps it
    /// per removal — and the persistence window is stamped so the change is
    /// saved. The frame offers nothing, as the pin sends nothing.
    ///
    /// The item's fields are the pin's `TaskInventoryItem` initializer
    /// (`OSSL_Api.cs` 2289-2310, `LSLSystemAPI.cs` 12256-12276) with
    /// `AddInventoryItem`'s own overrides (1078-1081) and `ResetIDs`
    /// (`TaskInventoryItem.cs` 163-170): a random item id where the pin draws
    /// `UUID.Random()`, the part's uuid as parent and parent-part, the
    /// notecard type codes, the description the call passes, the part's owner
    /// as owner and creator and the part's group, and `All|Export` for base
    /// and current with `All` for next. `running: true` is the pin's
    /// constructor's, not a Ferroan default: `TaskInventoryItem`'s
    /// parameterless constructor (`TaskInventoryItem.cs` 172-176) sets
    /// `ScriptRunning = true` and the initializer never touches `Running` or
    /// `ScriptRunning` — no mention of either occurs in `OSSL_Api.cs` — so
    /// the pin's notecard items carry `ScriptRunning = true` too. `None` is
    /// the gone or hidden part, which the pin's null-host return
    /// (`LSLSystemAPI.cs` 12237) covers, and the full name scan.
    pub(crate) fn add_notecard_item(
        &self,
        local_id: u32,
        spec: &crate::notecard::NotecardSpec,
    ) -> Option<crate::notecard::AddedNotecard> {
        if local_id == 0 || self.hidden(local_id) {
            return None;
        }
        let ids = self.group_local_ids(local_id)?;
        let views = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()?;
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let before = parts.clone();
        // The pin adds to `m_host`, the part the call addresses, so the item
        // lands on the addressed part and not the group's root.
        let addressed = parts.iter_mut().find(|part| part.local_id == local_id)?;
        let owner_id = addressed.owner_id;
        let group_id = addressed.group_id;
        let names = addressed.items.iter().map(|item| item.name.as_str());
        let name = crate::notecard::find_available_name(names, &spec.name)?;
        let item_id = Uuid::new_v4();
        addressed.items.push(InventoryItem {
            item_id,
            parent_part_id: addressed.uuid,
            asset_id: spec.asset_id,
            parent_id: addressed.uuid,
            inv_type: crate::notecard::INV_TYPE_NOTECARD,
            asset_type: crate::notecard::ASSET_TYPE_NOTECARD,
            name: name.clone(),
            description: spec.description.clone(),
            creation_date: spec.creation_date,
            creator_id: owner_id.to_string(),
            xml_creator_data: None,
            owner_id,
            last_owner_id: Uuid::nil(),
            group_id,
            next_permissions: ferroan_types::PERM_ALL,
            current_permissions: ferroan_types::PERM_ALL_AND_EXPORT,
            base_permissions: ferroan_types::PERM_ALL_AND_EXPORT,
            everyone_permissions: 0,
            group_permissions: 0,
            flags: 0,
            experience_id: Uuid::nil(),
            running: true,
            perms_granter: Uuid::nil(),
            perms_mask: 0,
        });
        // The serial steps once per add (1093), and the wire reading of an
        // unset serial over items is the 1 the C# counter reaches after its
        // first step from zero, as the removals read it.
        addressed.inventory_serial = Some(addressed.inventory_serial.unwrap_or(0).wrapping_add(1));
        let root = ids[0];
        let (root_part, children) = parts.split_first()?;
        let linkset = LinksetUpdateFlags::from_parts(root_part, children);
        let is_attachment = self.is_attachment(root);
        for (view, (part, previous)) in views.iter().zip(parts.iter().zip(before.iter())) {
            if part == previous {
                continue;
            }
            let revised = match view.update.as_ref() {
                Ok(block) => block.revise_steps(part, &linkset, root, 0, is_attachment),
                Err(err) => Err(copy_update_error(err)),
            };
            let revised = Arc::new(revised);
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&part.local_id) {
                prim.part = part.clone();
                prim.update = revised;
            } else if self.by_local_id.contains_key(&part.local_id) {
                runtime.posed.insert(
                    part.local_id,
                    PosedPart {
                        part: Arc::new(part.clone()),
                        update: revised,
                    },
                );
            }
        }
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
        Some(crate::notecard::AddedNotecard {
            item_id,
            name,
            owner_id,
            group_id,
        })
    }

    /// The `CopyBundleToInventory` preparation for one admitted group
    /// (`InventoryAccessModule.cs` 538–545): narrow the root's next-owner mask
    /// to Copy, Transfer, Modify and Export plus Move, and snapshot the group
    /// for the serialization the region task runs. The narrowing stays on the
    /// group; C# restores only the position and rotation afterwards, and for a
    /// non-attachment group those restores change nothing.
    ///
    /// The C# worker mutates the live group before the frame that builds the
    /// scheduled full update reads it, so the update carries the narrowed mask.
    /// The root's block is revised at the CRC the adjust already advanced
    /// (zero extra steps); the mutation itself schedules nothing, as C#'s
    /// direct field write does not.
    ///
    /// The live write is deferred into [`TakePrepare`]: C# narrows inside the
    /// copy that always runs, and a job a refused take queue never delivers
    /// must leave the live part and its pending update alone. The frame applies
    /// the write with [`Self::take_copy_commit`] once the job is queued. A
    /// `None` is a missing or hidden root, or a group whose stored parts are
    /// empty: it has no root to narrow, and the frame skips it whole as it
    /// skips a vanished one — no copy, and for a Take no kill either.
    pub(crate) fn take_copy_prepare(&self, root: u32) -> Option<TakePrepare> {
        let _recount = PhysicalRecount(&self.physical_parts);
        #[cfg(test)]
        self.take_prepared.fetch_add(1, Ordering::AcqRel);
        if root == 0 || self.hidden(root) {
            return None;
        }
        let ids = self.group_local_ids(root)?;
        let views = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()?;
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        // The split below guards this same list; an empty one would index past
        // its end on a database-derived id. `admit` prepares no part for an
        // empty group and a removal only hides, so the list is never empty
        // today; the guard keeps the function total regardless, as
        // `group_spans` and `rewrite_attach_state` keep theirs.
        let (root_part, _) = parts.split_first_mut()?;
        let before = root_part.clone();
        crate::take::copy_next_owner_mask(root_part);
        let mut group = self.snapshot_group(root)?;
        if *root_part == before {
            return Some(TakePrepare {
                group,
                commit: None,
            });
        }
        let (root_part, children) = parts.split_first()?;
        let linkset = LinksetUpdateFlags::from_parts(root_part, children);
        let revised = match views[0].update.as_ref() {
            Ok(block) => block.revise_steps(root_part, &linkset, root, 0, self.is_attachment(root)),
            Err(err) => Err(copy_update_error(err)),
        };
        // The snapshot reads the same stored list the parts above came from,
        // so it carries the root too; the guard keeps the write total.
        let group_root = group.parts.first_mut()?;
        *group_root = (*root_part).clone();
        Some(TakePrepare {
            group,
            commit: Some(TakeCommit {
                root,
                part: (*root_part).clone(),
                update: Arc::new(revised),
            }),
        })
    }

    /// How many times [`Self::take_copy_prepare`] ran. Test builds only: the
    /// take refusal tests read it to prove a refused call copies no group.
    #[cfg(test)]
    pub(crate) fn take_prepared(&self) -> usize {
        self.take_prepared.load(Ordering::Acquire)
    }

    /// Applies the live write [`Self::take_copy_prepare`] deferred: the
    /// narrowed root part and its full update revised at the CRC the adjust
    /// already advanced. The frame calls this for each job the take queue
    /// admitted, and only for those; a refused job narrows nothing.
    pub(crate) fn take_copy_commit(&self, prepare: &TakePrepare) {
        let Some(commit) = &prepare.commit else {
            return;
        };
        let mut runtime = self.runtime();
        if let Some(prim) = runtime.parts.get_mut(&commit.root) {
            prim.part = commit.part.clone();
            prim.update = Arc::clone(&commit.update);
        } else if self.by_local_id.contains_key(&commit.root) {
            runtime.posed.insert(
                commit.root,
                PosedPart {
                    part: Arc::new(commit.part.clone()),
                    update: Arc::clone(&commit.update),
                },
            );
        }
    }

    pub(crate) fn group_local_ids(&self, local_id: u32) -> Option<Vec<u32>> {
        {
            let runtime = self.runtime();
            if let Some(&root_id) = runtime.link_of.get(&local_id) {
                // A runtime linkset member: the link order, root first (Q71).
                return runtime.link_order.get(&root_id).cloned();
            }
            if runtime.parts.contains_key(&local_id) {
                return Some(vec![local_id]);
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let group = self.parts[index].group;
            return Some(
                self.groups[group]
                    .parts
                    .iter()
                    .map(|part| part.local_id)
                    .collect(),
            );
        }
        None
    }

    /// The inventory metadata of the group that contains `root` now: a runtime
    /// prim carries what its commit supplied — the linkset metadata or the
    /// solo's own — and an admitted group its startup metadata. A runtime solo
    /// a delink made around a part passes the nil metadata a fresh C# group
    /// starts with (Q71).
    pub(crate) fn group_meta(&self, root: u32) -> (Uuid, Option<String>) {
        {
            let runtime = self.runtime();
            if runtime.parts.contains_key(&root) {
                return runtime
                    .link_meta
                    .get(&root)
                    .cloned()
                    .unwrap_or((Uuid::nil(), None));
            }
        }
        if let Some(&index) = self.by_local_id.get(&root)
            && let Some(stored) = self.groups.get(self.parts[index].group)
        {
            return (stored.from_item_id, stored.rez_parameter.clone());
        }
        (Uuid::nil(), None)
    }

    fn linkset_for_edit(&self, local_id: u32, edited: &ObjectPart) -> LinksetUpdateFlags {
        {
            let runtime = self.runtime();
            if let Some(&root_id) = runtime.link_of.get(&local_id) {
                // A runtime linkset member: the live members, root first, with
                // the edited part in place (Q71).
                let mut parts: Vec<ObjectPart> = Vec::new();
                if let Some(order) = runtime.link_order.get(&root_id) {
                    for id in order {
                        if *id == local_id {
                            parts.push(edited.clone());
                        } else if let Some(prim) = runtime.parts.get(id) {
                            parts.push(prim.part.clone());
                        }
                    }
                }
                return match parts.split_first() {
                    Some((root, children)) => LinksetUpdateFlags::from_parts(root, children),
                    None => LinksetUpdateFlags::from_parts(edited, &[]),
                };
            }
        }
        let Some(&index) = self.by_local_id.get(&local_id) else {
            return LinksetUpdateFlags::from_parts(edited, &[]);
        };
        let group = self.parts[index].group;
        let borrowed: Vec<(u32, Arc<ObjectPart>)> = {
            let runtime = self.runtime();
            self.parts
                .iter()
                .filter(|entry| entry.group == group)
                .map(|entry| {
                    let id = entry.snapshot.local_id;
                    let part = if id == local_id {
                        Arc::new(edited.clone())
                    } else if let Some(posed) = runtime.posed.get(&id) {
                        Arc::clone(&posed.part)
                    } else {
                        Arc::clone(&entry.snapshot)
                    };
                    (id, part)
                })
                .collect()
        };
        let mut parts = Vec::with_capacity(borrowed.len());
        for (id, part) in borrowed {
            if id == local_id {
                parts.push((*part).clone());
            } else {
                parts.push((*self.with_edits(part)).clone());
            }
        }
        let Some((root, children)) = parts.split_first() else {
            return LinksetUpdateFlags::from_parts(edited, &[]);
        };
        LinksetUpdateFlags::from_parts(root, children)
    }

    /// `RootPart.Rezzed` for the group `local_id` belongs to, in ticks, the
    /// autoreturn sweep's read (Q707). `None` is the group the region admitted
    /// at startup — a restored part's `Rezzed` is its restore time — and the
    /// caller answers it with its own start.
    pub(crate) fn rezzed_ticks(&self, local_id: u32) -> Option<i64> {
        let root = self.root_local(local_id).unwrap_or(local_id);
        self.runtime().rezzed.get(&root).copied()
    }

    /// Stamps `RootPart.Rezzed` for a root the region just made this session:
    /// `SceneGraph.DuplicateObject` 2202's `copy.RootPart.Rezzed =
    /// DateTime.UtcNow` on the duplicate's copy (Q707). The wall clock, as the
    /// map's other writers read it (Q387).
    pub(crate) fn stamp_rezzed(&self, root: u32) {
        self.runtime()
            .rezzed
            .insert(root, viewer_cache::utc_ticks());
    }

    /// Hands a part the `RootPart.Rezzed` the group it left carried: the
    /// delink's `DelinkFromGroup` writes the old root's value onto the
    /// unlinked part once the scene has stood the new group up around it
    /// (`SceneObjectGroup.cs` 4632 in the part overload, which
    /// `SceneGraph.DelinkObjects` calls at 2071 and 2094; the list overload's
    /// 4735 sits inside the commented-out block that runs 4678-4781 and does
    /// not compile), so a delinked solo ages from the group it left and not
    /// from the region's start (Q707). The delink's commits retire the entries
    /// first — [`Self::commit_link`] drops a member's and [`Self::commit_solo`]
    /// the part it installs as a solo's — and the frame writes them back with
    /// the old root's stamp.
    pub(crate) fn carry_rezzed(&self, local_id: u32, ticks: i64) {
        self.runtime().rezzed.insert(local_id, ticks);
    }

    /// `RootPart.Rezzed` for the group `local_id` belongs to. Zero means the
    /// group has not had one.
    #[cfg(test)]
    pub(crate) fn rezzed_for_test(&self, local_id: u32) -> i64 {
        let root = self.root_local(local_id).unwrap_or(local_id);
        self.runtime().rezzed.get(&root).copied().unwrap_or(0)
    }

    /// Writes the `RootPart.Rezzed` entry the production writers would have
    /// written — [`Self::stamp_rezzed`] and the shape-edit stamp write the wall
    /// clock at the rez or the edit — at a tick the test picks, so the
    /// autoreturn sweep tests (Q707) age a box across the `OtherCleanTime`
    /// threshold inside one run instead of waiting out the minutes the pin's
    /// block compares.
    #[cfg(test)]
    pub(crate) fn set_rezzed_for_test(&self, root: u32, ticks: i64) {
        self.runtime().rezzed.insert(root, ticks);
    }

    /// Hide every part of the group whose root has `root_local_id`.
    /// A child id, an unknown id, and a second call return false.
    /// A runtime linkset root or a rezzed prim leaves the runtime set instead;
    /// its admitted-origin members are hidden with it, so the startup entries
    /// do not resurface (Q71).
    ///
    /// Every per-root runtime map is retired here, the attachment registry
    /// included (Q571a). A group that leaves the region must not leave its
    /// `IsAttachment` mark behind: local ids come from one region-wide
    /// allocator (`frame.rs` `LocalIds`), so an entry outliving its group would
    /// mark the next group handed that id as an attachment. The middle branch —
    /// a root in neither `runtime.parts` nor `by_local_id` — needs no entry of
    /// its own: the writer's gate is [`Self::parts_of`], which resolves neither,
    /// so no mark can exist for an id that reaches it.
    pub(crate) fn remove_group(&self, root_local_id: u32) -> bool {
        let _recount = PhysicalRecount(&self.physical_parts);
        {
            let mut runtime = self.runtime();
            if runtime.parts.contains_key(&root_local_id) {
                // A member is not a root: its linkset leaves at the root.
                if runtime
                    .link_of
                    .get(&root_local_id)
                    .is_some_and(|root| *root != root_local_id)
                {
                    return false;
                }
                let members: Vec<u32> = runtime
                    .link_order
                    .get(&root_local_id)
                    .cloned()
                    .unwrap_or_else(|| vec![root_local_id]);
                let mut overrides = self.actor_overrides();
                for id in &members {
                    if self.by_local_id.contains_key(id) {
                        self.removed
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .insert(*id);
                    }
                    runtime.changed.remove(id);
                    runtime.dirty.remove(id);
                    runtime.windows.remove(id);
                    runtime.rezzed.remove(id);
                    runtime.link_meta.remove(id);
                    runtime.text.remove(id);
                    runtime.sale.remove(id);
                    runtime.keyframe.remove(id);
                    runtime.sound_radius.remove(id);
                    runtime.selected.remove(id);
                    runtime.posed.remove(id);
                    runtime.anims.remove(id);
                    runtime.look_at.remove(id);
                    runtime.link_of.remove(id);
                    runtime.attachments.remove(id);
                    overrides.forget(*id);
                }
                runtime.link_order.remove(&root_local_id);
                for id in &members {
                    runtime.parts.remove(id);
                }
                runtime.physics_dirty.insert(root_local_id);
                return true;
            }
        }
        let Some(&index) = self.by_local_id.get(&root_local_id) else {
            let mut runtime = self.runtime();
            runtime.changed.remove(&root_local_id);
            runtime.dirty.remove(&root_local_id);
            runtime.windows.remove(&root_local_id);
            runtime.rezzed.remove(&root_local_id);
            runtime.link_meta.remove(&root_local_id);
            runtime.anims.remove(&root_local_id);
            runtime.look_at.remove(&root_local_id);
            self.actor_overrides().forget(root_local_id);
            let removed = runtime.parts.remove(&root_local_id).is_some();
            if removed {
                runtime.physics_dirty.insert(root_local_id);
            }
            return removed;
        };
        if self.parts[index].part != 0 {
            return false;
        }
        let group = self.parts[index].group;
        let mut ids = Vec::new();
        for entry in &self.parts {
            if entry.group == group {
                ids.push(entry.part);
            }
        }
        let ids: Vec<u32> = ids
            .into_iter()
            .map(|part| self.groups[group].parts[part].local_id)
            .collect();
        let mut removed = self
            .removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if removed.contains(&root_local_id) {
            return false;
        }
        removed.extend(ids.iter().copied());
        drop(removed);
        {
            let mut overrides = self.actor_overrides();
            for id in &ids {
                overrides.forget(*id);
            }
        }
        let mut runtime = self.runtime();
        for id in ids {
            runtime.posed.remove(&id);
            runtime.anims.remove(&id);
            runtime.look_at.remove(&id);
            runtime.attachments.remove(&id);
        }
        runtime.dirty.remove(&root_local_id);
        runtime.windows.remove(&root_local_id);
        runtime.rezzed.remove(&root_local_id);
        runtime.physics_dirty.insert(root_local_id);
        true
    }

    /// Every live root, for the frame's first physics sync. An admitted group
    /// merged into a runtime linkset or delinked leaves at its root; a runtime
    /// linkset member is not a root, and its linkset syncs once at the root
    /// (Q71).
    pub(crate) fn physics_roots(&self) -> Vec<u32> {
        let runtime = self.runtime();
        let mut roots: Vec<u32> = self
            .spans
            .iter()
            .flatten()
            .map(|span| span.root_local_id)
            .filter(|root| !self.hidden(*root))
            .filter(|root| !runtime.parts.contains_key(root))
            .collect();
        roots.extend(
            runtime
                .parts
                .keys()
                .copied()
                .filter(|id| runtime.link_of.get(id).is_none_or(|root| *root == *id)),
        );
        roots
    }

    /// Roots edited, rezzed or removed since the last call.
    pub(crate) fn take_physics_dirty(&self) -> Vec<u32> {
        std::mem::take(&mut self.runtime().physics_dirty)
            .into_iter()
            .collect()
    }

    /// The region-scene bodies for the live group whose root is `root`, as
    /// `SceneObjectGroup.ApplyPhysics` would make them now. A removed or
    /// unknown root has none.
    pub(crate) fn physics_prims(&self, root: u32) -> Vec<ferroan_physics::ScenePrim> {
        if self.hidden(root) {
            return Vec::new();
        }
        let collidable = self.collidable_prims;
        {
            // The runtime set is the authority for the ids it holds: a runtime
            // linkset root builds the prims of every member against the live
            // root, as the admitted branch does, and a member id resolves to
            // its linkset (Q71). A solo is its own only prim.
            let runtime = self.runtime();
            if runtime.parts.contains_key(&root) {
                let root_id = runtime.link_of.get(&root).copied().unwrap_or(root);
                let Some(root_prim) = runtime.parts.get(&root_id) else {
                    return Vec::new();
                };
                let members: Vec<u32> = runtime
                    .link_order
                    .get(&root_id)
                    .cloned()
                    .unwrap_or_else(|| vec![root_id]);
                return members
                    .iter()
                    .filter_map(|id| runtime.parts.get(id))
                    .filter_map(|member| scene_prim(&member.part, &root_prim.part, collidable))
                    .collect();
            }
        }
        if let Some(&index) = self.by_local_id.get(&root) {
            let group = &self.groups[self.parts[index].group];
            let posed = {
                let runtime = self.runtime();
                group
                    .parts
                    .iter()
                    .map(|part| {
                        runtime
                            .posed
                            .get(&part.local_id)
                            .map(|posed| Arc::clone(&posed.part))
                    })
                    .collect::<Vec<_>>()
            };
            let live: Vec<&ObjectPart> = group
                .parts
                .iter()
                .zip(&posed)
                .map(|(part, posed)| posed.as_deref().unwrap_or(part))
                .collect();
            let Some(root_part) = live.first().copied() else {
                return Vec::new();
            };
            return live
                .iter()
                .filter_map(|part| scene_prim(part, root_part, collidable))
                .collect();
        }
        Vec::new()
    }

    /// World poses for the geometric rez ray. Hidden parts are skipped.
    /// Runtime prims pose against their linkset root; a stored part shadowed
    /// by the runtime set poses there instead. A stored part that has been
    /// moved uses its posed overlay. The arcs are cloned under the runtime
    /// lock, and that lock is dropped before the stored walk.
    pub(crate) fn trace_parts(&self) -> Vec<crate::obb::TracePart> {
        let hidden = self
            .removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let mut out = Vec::with_capacity(self.parts.len());
        let (posed, shadowed) = {
            let runtime = self.runtime();
            out.reserve(runtime.parts.len());
            for (id, prim) in &runtime.parts {
                // A runtime linkset member poses against its live root (Q71).
                let root_id = runtime.link_of.get(id).copied().unwrap_or(*id);
                let root = if root_id == *id {
                    &prim.part
                } else {
                    runtime.parts.get(&root_id).map_or(&prim.part, |r| &r.part)
                };
                out.push(pose_of(&prim.part, root));
            }
            let posed = runtime
                .posed
                .iter()
                .map(|(id, posed)| (*id, Arc::clone(&posed.part)))
                .collect::<HashMap<_, _>>();
            let shadowed = runtime.parts.keys().copied().collect::<HashSet<_>>();
            (posed, shadowed)
        };
        for group in self.groups.iter() {
            let Some(root) = group.parts.first() else {
                continue;
            };
            let root_part = posed.get(&root.local_id).map(Arc::as_ref).unwrap_or(root);
            for part in &group.parts {
                if hidden.contains(&part.local_id) || shadowed.contains(&part.local_id) {
                    // A shadowed part posed through the runtime set above.
                    continue;
                }
                let part_ref = posed.get(&part.local_id).map(Arc::as_ref).unwrap_or(part);
                out.push(pose_of(part_ref, root_part));
            }
        }
        out
    }

    /// World poses per group for the follow path's sight test
    /// (`SomethingBetween`, `BotManager.cs` 1247–1261, Q634): the pin walks
    /// `scene.GetSceneObjectGroups()`, skips a deleted, attachment or phantom
    /// group (`SceneObjectGroup.IsDeleted` and its two flags), and asks each
    /// group for its closest part hit (`SceneObjectGroup.TestIntersection`,
    /// `SceneObjectGroup.cs` 2415–2460, no distance bound of its own). The
    /// walk mirrors [`Self::trace_parts`] — hidden parts and shadowed runtime
    /// members stay out, a moved stored part poses through its overlay — but
    /// keeps the parts per group, so the closest-hit rule holds inside each
    /// group and a low part nearer than a tall one behind it is the hit the
    /// pin's group answers. A group whose root is removed or phantom is
    /// skipped whole, as the pin's two group flags skip it, and the runtime
    /// pass reads the same root-level rule: a hidden member stays out of its
    /// group and a hidden child never drops the root's live group. Ferroan
    /// holds no attachment — every `describe` answers false (docs/found/Q629.md)
    /// — so `sog.IsAttachment` has nothing to skip here.
    pub(crate) fn sight_groups(&self) -> Vec<Vec<crate::obb::TracePart>> {
        let hidden = self
            .removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let mut out = Vec::new();
        let (posed, shadowed) = {
            let runtime = self.runtime();
            // A runtime linkset is one group under its root and a solo prim a
            // group of one, as `trace_parts` resolves each part's root.
            let mut by_root: HashMap<u32, Vec<crate::obb::TracePart>> = HashMap::new();
            let mut group_root: HashMap<u32, (bool, bool)> = HashMap::new();
            for (id, prim) in &runtime.parts {
                let root_id = runtime.link_of.get(id).copied().unwrap_or(*id);
                let root = if root_id == *id {
                    &prim.part
                } else {
                    runtime.parts.get(&root_id).map_or(&prim.part, |r| &r.part)
                };
                let entry = group_root.entry(root_id).or_default();
                if root_id == *id {
                    entry.0 |= hidden.contains(id);
                }
                entry.1 = root.flags & PHANTOM != 0;
                if hidden.contains(id) {
                    // A hidden member stays out of its group and a hidden
                    // child never drops the group: the skip reads the root's
                    // own flags, as the pin's two group flags do and as the
                    // stored walk below reads them.
                    continue;
                }
                by_root
                    .entry(root_id)
                    .or_default()
                    .push(pose_of(&prim.part, root));
            }
            let posed = runtime
                .posed
                .iter()
                .map(|(id, posed)| (*id, Arc::clone(&posed.part)))
                .collect::<HashMap<_, _>>();
            let shadowed = runtime.parts.keys().copied().collect::<HashSet<_>>();
            for (root_id, parts) in by_root {
                let (removed, phantom) = group_root[&root_id];
                if !removed && !phantom {
                    out.push(parts);
                }
            }
            (posed, shadowed)
        };
        for group in self.groups.iter() {
            let Some(root) = group.parts.first() else {
                continue;
            };
            if hidden.contains(&root.local_id) || root.flags & PHANTOM != 0 {
                continue;
            }
            let root_part = posed.get(&root.local_id).map(Arc::as_ref).unwrap_or(root);
            let mut parts = Vec::with_capacity(group.parts.len());
            for part in &group.parts {
                if hidden.contains(&part.local_id) || shadowed.contains(&part.local_id) {
                    // A shadowed part posed through the runtime set above.
                    continue;
                }
                let part_ref = posed.get(&part.local_id).map(Arc::as_ref).unwrap_or(part);
                parts.push(pose_of(part_ref, root_part));
            }
            out.push(parts);
        }
        out
    }

    /// World pose of one part, when the scene still has it. A moved stored
    /// part uses the posed overlay, including its root.
    pub(crate) fn trace_of(&self, uuid: Uuid) -> Option<crate::obb::TracePart> {
        if uuid.is_nil() {
            return None;
        }
        if let Some(local_id) = self.by_uuid.get(&uuid).copied() {
            if self.hidden(local_id) {
                return None;
            }
            {
                // A runtime linkset member or solo poses against its live root
                // (Q71).
                let runtime = self.runtime();
                if let Some(prim) = runtime.parts.get(&local_id) {
                    let root_id = runtime.link_of.get(&local_id).copied().unwrap_or(local_id);
                    let root = runtime
                        .parts
                        .get(&root_id)
                        .map_or(&prim.part, |root| &root.part);
                    return Some(pose_of(&prim.part, root));
                }
            }
            let &index = self.by_local_id.get(&local_id)?;
            let entry = &self.parts[index];
            let group = &self.groups[entry.group];
            let root_id = group.parts[0].local_id;
            let runtime = self.runtime();
            let posed_part = runtime
                .posed
                .get(&local_id)
                .map(|posed| Arc::clone(&posed.part));
            let posed_root = runtime
                .posed
                .get(&root_id)
                .map(|posed| Arc::clone(&posed.part));
            drop(runtime);
            let part = posed_part.as_deref().unwrap_or(&group.parts[entry.part]);
            let root = posed_root.as_deref().unwrap_or(&group.parts[0]);
            return Some(pose_of(part, root));
        }
        let runtime = self.runtime();
        let prim = runtime.parts.values().find(|prim| prim.part.uuid == uuid)?;
        let root_id = runtime
            .link_of
            .get(&prim.part.local_id)
            .copied()
            .unwrap_or(prim.part.local_id);
        let root = runtime
            .parts
            .get(&root_id)
            .map_or(&prim.part, |root| &root.part);
        Some(pose_of(&prim.part, root))
    }

    /// `ParentGroup.AttachmentPoint`: the seated point when the registry holds
    /// one, else the root's shape state, for every part. Only those are read.
    /// The part is not cloned. The registry answers first because
    /// [`Self::set_attachment`] writes it for every root but the state byte
    /// only for a runtime root, and the pin's getter reads `m_rootPart.Shape
    /// .State` (`SceneObjectGroup.cs` 448–451) — the byte the pin's setter
    /// wrote on a mutable part (453–457), so the two agree there and the
    /// registry is Ferroan's mutable half for an admitted root. An unseated
    /// root keeps reading its byte, as the pin's getter does for every group,
    /// worn or not. (Q571a)
    pub(crate) fn attachment_point(&self, local_id: u32) -> u8 {
        if self.hidden(local_id) {
            return 0;
        }
        {
            // A runtime linkset member or solo: its root's entry, else the
            // root's live shape state (Q71).
            let runtime = self.runtime();
            let root_local = match runtime.link_of.get(&local_id) {
                Some(&root) => Some(root),
                None if runtime.parts.contains_key(&local_id) => Some(local_id),
                None => None,
            };
            if let Some(root_local) = root_local {
                if let Some(&point) = runtime.attachments.get(&root_local) {
                    return point;
                }
                if let Some(prim) = runtime.parts.get(&root_local) {
                    return prim.part.shape.state;
                }
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let Some(entry) = self.parts.get(index) else {
                return 0;
            };
            let Some(root_local) = self
                .groups
                .get(entry.group)
                .and_then(|group| group.parts.first())
                .map(|root| root.local_id)
            else {
                return 0;
            };
            {
                let runtime = self.runtime();
                if let Some(&point) = runtime.attachments.get(&root_local) {
                    return point;
                }
                if let Some(posed) = runtime.posed.get(&root_local) {
                    return posed.part.shape.state;
                }
            }
            return self
                .by_local_id
                .get(&root_local)
                .and_then(|root_index| self.parts.get(*root_index))
                .map(|root| root.snapshot.shape.state)
                .unwrap_or(0);
        }
        self.runtime()
            .parts
            .get(&local_id)
            .map(|prim| prim.part.shape.state)
            .unwrap_or(0)
    }

    /// `SceneObjectGroup.IsAttachment` (`m_isAttachment`,
    /// `SceneObjectGroup.cs` 319–331) for the group that contains `local_id`.
    /// The presence-side list (`ScenePresence.m_attachments`) answers for a
    /// presence; this answers for the group, an admitted one included, which a
    /// presence query cannot see (Q571a). A member resolves to its root, the
    /// only part the C# setter writes.
    pub(crate) fn is_attachment(&self, local_id: u32) -> bool {
        let root = self.root_local(local_id).unwrap_or(local_id);
        self.runtime().attachments.contains_key(&root)
    }

    /// `SceneObjectGroup.IsAttachmentCheckFull()` (816–820): the group flag, or
    /// the stored primitive shape test `PCode == Primitive && State != 0`. The
    /// shape half is what admission and the compressed block already compute;
    /// the flag half is the registry, so a non-primitive attachment is caught
    /// too (Q571a).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn attachment_check_full(&self, local_id: u32) -> bool {
        if self.is_attachment(local_id) {
            return true;
        }
        let root = self.root_local(local_id).unwrap_or(local_id);
        self.parts_of(root)
            .is_some_and(|(part, _)| part.shape.pcode == 9 && part.shape.state != 0)
    }

    /// The group-side half of the attach writer: mark `root` an attachment at
    /// `point` — the registry every reader queries and
    /// [`Self::attachment_point`] answers the seated point from — and — when
    /// the root is a live runtime prim — write that same point into its
    /// one-byte `Shape.State`. Those two are the `AttachmentPoint` setter's
    /// whole body (`SceneObjectGroup.cs` 453–457). The pin's getter reads that
    /// byte off a mutable part, where the setter always wrote it; an admitted
    /// root's stored byte is immutable here, so the registry is the one source
    /// of the seated point for every root, and the byte is what an unseated
    /// root reads back.
    ///
    /// Both halves then rebuild the group's cached update blocks with the live
    /// fact ([`Self::revise_attachment_blocks`]): the permission word every
    /// part's block carries comes from `IsAttachment` (`PermissionsModule.cs`
    /// 961 and 1014 return 0 for a worn group that is not the viewer's), and
    /// the root's `State` byte changed with the seat — a runtime root's live
    /// byte is rewritten here, and an admitted root's block is revised from a
    /// clone carrying the registry's point, its stored byte being immutable —
    /// so the next full update — which the pin schedules at `AttachToAgent`
    /// 1175, and P2.13c's attach path schedules here — must not carry the
    /// world prim's word or the old byte.
    ///
    /// The attach's other field writes are **not** this part's: the parent,
    /// `AttachedPos`, the group position, `AttachedAvatar` and the experience id
    /// are `AttachToAgent`'s (`AttachmentsModule.cs` 1144–1150, P2.13c), the
    /// full-update schedule is 1175's, and `LastAttachPoint` is the *detach's*
    /// save (863), read by the attach point-resolution chain at 637–668
    /// (P2.13c/d). An admitted root is immutable here, so the registry and the
    /// presence list carry the fact and the pose lands with P2.13c.
    ///
    /// `Scene::add_attachment` is the one caller, and the bound is one id,
    /// `region.attachments` (38 per presence); P2.13c adds the refusal. A
    /// deleted group's entry is retired with it: [`Self::remove_group`] drops
    /// every per-root runtime map, this one included (Q571a). The wearer-logout
    /// half is not here and cannot be: the pin lifts the list only inside
    /// `DeRezAttachments` (`AttachmentsModule.cs` 546, whose
    /// `sp.ClearAttachments()` is at 572) and `DeleteAttachmentsFromScene`
    /// (576, at 591), and each deletes the groups in the same call, so lifting
    /// the marks alone would leave attachment groups in the region that no
    /// longer reports itself as one. Those two are wired at `Scene.cs` 4083 and
    /// `ScenePresence.cs` 7590 and 7626, which are P2.13c's detach and P2.13f's
    /// logout derez. Recorded in `docs/found/Q571a.md`. Clearing is
    /// [`Self::clear_attachment`]. (Q571a)
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn set_attachment(&self, root: u32, point: u8) {
        {
            let mut runtime = self.runtime();
            runtime.attachments.insert(root, point);
            if let Some(prim) = runtime.parts.get_mut(&root) {
                prim.part.shape.state = point;
            }
        }
        // The guard above is dropped first: the rebuild reads views and the
        // fact through locks that are not reentrant (Q571a).
        self.revise_attachment_blocks(root);
    }

    /// Lift an attachment mark and undo the point byte [`Self::set_attachment`]
    /// wrote, as `AttachmentPoint = 0` does (`SceneObjectGroup.cs` 453–457) and
    /// `ClearPartAttachmentData` (476–490) completes. The physics, inventory,
    /// parcel and `AttachedPos` halves of a detach are P2.13d's, and
    /// `ClearPartAttachmentData` zeroes every part's state byte where this
    /// zeroes only the root's, matching what `set_attachment` wrote. The
    /// registry is the group-side half of `ScenePresence.m_attachments`, and
    /// the lift rebuilds the group's cached blocks the way the seat does, so
    /// the next full update carries the world prim's permission word and the
    /// zeroed byte again. (Q571a)
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn clear_attachment(&self, root: u32) {
        {
            let mut runtime = self.runtime();
            runtime.attachments.remove(&root);
            if let Some(prim) = runtime.parts.get_mut(&root) {
                prim.part.shape.state = 0;
            }
        }
        self.revise_attachment_blocks(root);
    }

    /// Rebuild every part of `root`'s group cached update block with the live
    /// attachment fact, the way [`Self::rewrite_attach_state`] does after the
    /// backup's state rewrite: a runtime part is revised in place, an admitted
    /// part takes a posed entry carrying the revised block, exactly as
    /// `store_edit`'s stored branch does, and a part without a view — hidden
    /// or removed — is left alone because no update can leave for it. The
    /// fact is re-read from the registry at this point, not carried from the
    /// caller, as every other revise site reads it. The root's block is
    /// revised from a clone carrying the registry's seated point — 0 on the
    /// lift — because an admitted root's stored byte is immutable and the pin
    /// reads `Shape.State`, which its setter wrote on a mutable part
    /// (`SceneObjectGroup.cs` 453–457); the clone is what the posed entry
    /// stores (Q571a).
    fn revise_attachment_blocks(&self, root: u32) {
        let Some(ids) = self.group_local_ids(root) else {
            return;
        };
        // `view` takes the runtime lock, which is not reentrant, so every
        // part is collected before any write-back takes it.
        let mut views: Vec<(u32, PartView)> = Vec::with_capacity(ids.len());
        for id in &ids {
            if let Some(view) = self.view(*id) {
                views.push((*id, view));
            }
        }
        // The group's root leads the list; when it has no view the group is
        // hidden or gone, and there is no root to fold the linkset around.
        let Some(&(root_local, _)) = views.first() else {
            return;
        };
        if root_local != ids[0] {
            return;
        }
        let parts: Vec<ObjectPart> = views.iter().map(|(_, view)| (*view.part).clone()).collect();
        let Some((root_part, children)) = parts.split_first() else {
            return;
        };
        let linkset = LinksetUpdateFlags::from_parts(root_part, children);
        let attachment = self.is_attachment(root_local);
        // The root's block carries the seated point, not the stored byte. At
        // the pin both halves read `Shape.State`, which the setter wrote on a
        // mutable part (`SceneObjectGroup.cs` 453–457); an admitted root's
        // stored byte is immutable here, so the registry — written before this
        // call on a seat and lifted before it on a clear — is the mutable
        // half, and the root's block is revised from a clone carrying it: the
        // seated point while the registry holds the root, 0 on the lift, where
        // the pin's setter wrote 0. A runtime root's live byte already holds
        // the same value, so the clone changes nothing there. The clone is
        // what the posed entry stores, as `rewrite_attach_state` stores its
        // modified part, and the compressed payload is rebuilt from the same
        // part (`StoredPrimUpdate::revise_steps`).
        let seated = {
            let runtime = self.runtime();
            runtime.attachments.get(&root_local).copied().unwrap_or(0)
        };
        for (id, view) in views {
            let block_part = if id == root_local {
                let mut part = (*view.part).clone();
                part.shape.state = seated;
                Arc::new(part)
            } else {
                Arc::clone(&view.part)
            };
            let revised = match view.update.as_ref() {
                Ok(block) => block.revise(&block_part, &linkset, root_local, attachment),
                Err(err) => Err(copy_update_error(err)),
            };
            let revised = Arc::new(revised);
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&id) {
                prim.update = revised;
            } else if self.by_local_id.contains_key(&id) {
                runtime.posed.insert(
                    id,
                    PosedPart {
                        part: block_part,
                        update: revised,
                    },
                );
            }
        }
    }

    /// Posed roots for the parcel tally: position, owner and group an admitted
    /// root carries in the runtime set, used instead of the startup snapshot.
    /// `SceneObjectGroup.SetOwner` writes no taint, so the owner a buy leaves
    /// here is the one the tally must count (Q656). A part the runtime set
    /// holds has left the admitted structure, so its posed entry is stale and
    /// stays out (Q71).
    pub(crate) fn posed_roots(&self) -> HashMap<u32, crate::parcels::PosedRoot> {
        let runtime = self.runtime();
        runtime
            .posed
            .iter()
            .filter(|(id, _)| !runtime.parts.contains_key(id))
            .filter(|(_, posed)| posed.part.parent_id == 0)
            .map(|(id, posed)| {
                (
                    *id,
                    crate::parcels::PosedRoot {
                        position: posed.part.group_position,
                        owner: posed.part.owner_id,
                        group: posed.part.group_id,
                    },
                )
            })
            .collect()
    }

    /// The addressed part, its root, and every other part of the linkset.
    /// `LinksetPermissions` folds inventory on all of them.
    pub(crate) fn link_children(
        &self,
        local_id: u32,
    ) -> Option<(Arc<ObjectPart>, Arc<ObjectPart>, Vec<ObjectPart>)> {
        if self.hidden(local_id) {
            return None;
        }
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&local_id) {
                let part = Arc::new(prim.part.clone());
                if let Some(&root_id) = runtime.link_of.get(&local_id) {
                    let root = runtime.parts.get(&root_id)?;
                    let order = runtime.link_order.get(&root_id)?;
                    let children = order
                        .iter()
                        .filter(|id| **id != root_id)
                        .filter_map(|id| runtime.parts.get(id))
                        .map(|prim| prim.part.clone())
                        .collect();
                    return Some((part, Arc::new(root.part.clone()), children));
                }
                return Some((Arc::clone(&part), part, Vec::new()));
            }
        }
        if let Some(&index) = self.by_local_id.get(&local_id) {
            let group = self.parts[index].group;
            let root_local = self.groups[group].parts[0].local_id;
            let &root_index = self.by_local_id.get(&root_local)?;
            let part = self.with_edits(Arc::clone(&self.parts[index].snapshot));
            let root = self.with_edits(Arc::clone(&self.parts[root_index].snapshot));
            let mut children = Vec::new();
            for prepared in &self.parts {
                if prepared.group != group || prepared.part == 0 {
                    continue;
                }
                if self.hidden(prepared.snapshot.local_id) {
                    continue;
                }
                children.push((*self.with_edits(Arc::clone(&prepared.snapshot))).clone());
            }
            return Some((part, root, children));
        }
        None
    }

    /// Selected stored parts, one record per rezzed prim and per runtime
    /// linkset, the admitted group roots the runtime set has shadowed, and the
    /// roots the attachment registry carries, for `PrimCountModule` (Q71,
    /// Q656). A runtime linkset counts once, at its root and with its member
    /// count, as an admitted group counts; a member has no record of its own.
    /// The `attached` set is keyed by root local id, as the sitting set the
    /// frame layer builds is (Q656).
    pub(crate) fn count_inputs(
        &self,
    ) -> (HashSet<u32>, Vec<LiveCount>, HashSet<u32>, HashSet<u32>) {
        let runtime = self.runtime();
        let selected = runtime.selected.clone();
        let mut live = Vec::new();
        for (id, prim) in &runtime.parts {
            if runtime.link_of.get(id).is_some_and(|root| *root != *id) {
                continue;
            }
            let (parts, selected_flag) = match runtime.link_order.get(id) {
                Some(order) => {
                    let members = order
                        .iter()
                        .filter_map(|member| runtime.parts.get(member))
                        .collect::<Vec<_>>();
                    let any_selected = members.iter().any(|member| member.selected);
                    (members.len() as i32, any_selected)
                }
                None => (1, prim.selected),
            };
            live.push(LiveCount {
                root: *id,
                local_id: prim.part.local_id,
                position: prim.part.group_position,
                owner: prim.part.owner_id,
                group: prim.part.group_id,
                parts,
                temporary: prim.part.flags & TEMPORARY_ON_REZ != 0,
                selected: selected_flag,
            });
        }
        let shadowed = self
            .groups
            .iter()
            .filter(|group| {
                group
                    .parts
                    .first()
                    .is_some_and(|root| runtime.parts.contains_key(&root.local_id))
            })
            .filter_map(|group| group.parts.first())
            .map(|root| root.local_id)
            .collect();
        let attached = runtime.attachments.keys().copied().collect();
        (selected, live, shadowed, attached)
    }

    /// The roots the return selection reads (Q657): the `SceneObjectGroup`
    /// fields `ReturnLandObjects` (`LandObject.cs` 1913-1980) and
    /// `CanReturnObjects` (`PermissionsModule.cs` 1684-1787) read, for the
    /// stored groups and the runtime roots alike. The enumeration mirrors
    /// [`Self::count_inputs`]: a shadowed stored root counts through its live
    /// record, a link member stays with its root, and a hidden root is gone.
    /// A position reads the posed override the way the parcel tally reads it.
    ///
    /// The pin answers the same set from `LandObject.primsOverMe`, the list
    /// its land module maintains from the scene's own events; Ferroan holds no
    /// table and reads the steady state here, as
    /// [docs/found/Q657.md](../../../docs/found/Q657.md) records. Unlike the
    /// prim tally, a temporary-on-rez root stays in: the pin's rebuild
    /// (`LandManagementModule.cs` 1195-1207) drops only the deleted and the
    /// attached, and `PrimCountModule`'s temporary skip has no counterpart in
    /// `primsOverMe`.
    pub(crate) fn return_candidates(&self) -> Vec<crate::parcels::returning::ReturnCandidate> {
        use crate::parcels::returning::ReturnCandidate;
        let runtime = self.runtime();
        let mut candidates = Vec::new();
        for group in self.groups.iter() {
            let Some(root) = group.parts.first() else {
                continue;
            };
            if runtime.parts.contains_key(&root.local_id) {
                // Shadowed: the live record carries this group.
                continue;
            }
            if self.hidden(root.local_id) {
                continue;
            }
            let position = runtime
                .posed
                .get(&root.local_id)
                .map(|posed| posed.part.group_position)
                .unwrap_or(root.group_position);
            candidates.push(ReturnCandidate {
                root: root.local_id,
                owner: root.owner_id,
                group: root.group_id,
                position,
                attachment: runtime.attachments.contains_key(&root.local_id),
            });
        }
        let mut ids: Vec<u32> = runtime
            .parts
            .keys()
            .copied()
            .filter(|id| !runtime.link_of.get(id).is_some_and(|root| *root != *id))
            .collect();
        ids.sort_unstable();
        for id in ids {
            if self.hidden(id) {
                continue;
            }
            let Some(prim) = runtime.parts.get(&id) else {
                continue;
            };
            candidates.push(ReturnCandidate {
                root: id,
                owner: prim.part.owner_id,
                group: prim.part.group_id,
                position: prim.part.group_position,
                attachment: runtime.attachments.contains_key(&id),
            });
        }
        candidates
    }

    /// One root by its uuid, for the `LocalID == -1` branch's task ids
    /// (Q657): `Scene.GetSceneObjectGroup` (`Scene.cs` 5823) reads the
    /// graph's entity map, which holds groups and presences and no parts —
    /// `SceneGraph.GetSceneObjectGroup` (`SceneGraph.cs` 1228-1233) answers
    /// the uuid's entity only when that entity *is* the `SceneObjectGroup`,
    /// and a group enters the map under its root's uuid (501-508) — so a
    /// link child's uuid answers `None` exactly as an unknown uuid does,
    /// and the handler logs an unknown object and skips the id
    /// (`LandManagementModule.cs` 2019-2035, the log at 2033). A hidden
    /// part answers `None` the same way. The facts are the root's, as
    /// [`Self::return_candidates`] reads them.
    pub(crate) fn return_candidate_of_uuid(
        &self,
        full_id: Uuid,
    ) -> Option<crate::parcels::returning::ReturnCandidate> {
        // The addressed part's own id, as `local_of_uuid` resolves it across
        // both layers: the pin's lookup is a test on the entity the uuid
        // names, and a child part is not the group its root would answer —
        // the task ids are packet input, so the assumption that only group
        // uuids ever arrive is not one the pin makes either.
        let local_id = self.local_of_uuid(full_id)?;
        let facts = self.describe(local_id)?;
        if !facts.is_root {
            return None;
        }
        let view = self.view(local_id)?;
        Some(crate::parcels::returning::ReturnCandidate {
            root: local_id,
            owner: view.part.owner_id,
            group: view.part.group_id,
            position: view.part.group_position,
            attachment: facts.attachment,
        })
    }

    /// `SceneObjectGroup.inTransit` for the group that holds `local_id`.
    pub(crate) fn in_transit(&self, local_id: u32) -> bool {
        self.transit
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains(&local_id)
    }

    fn transit(&self) -> std::sync::MutexGuard<'_, HashSet<u32>> {
        self.transit
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The `AbsolutePosition` setter's `inTransit = true`, then the snapshot
    /// `CreateObject` serializes (`SimulationServiceConnector.cs` 499–519 at
    /// Pin10): the group as it is now, the extra field, and `HasGroupChanged`.
    /// `None` is a missing or hidden root, a child id, or a group already in
    /// transit: the setter ignores a second crossing (943–945).
    pub(crate) fn begin_crossing(&self, root: u32) -> Option<CrossStart> {
        if root == 0 || self.hidden(root) || self.root_local(root) != Some(root) {
            return None;
        }
        let ids = self.group_local_ids(root)?;
        let group = self.snapshot_group(root)?;
        let root_part = group.parts.first()?;
        let start = CrossStart {
            root_id: root_part.uuid,
            die_at_edge: root_part.die_at_edge,
            modified: self.runtime().dirty.contains(&root),
            group,
            ids: ids.clone(),
        };
        let mut transit = self.transit();
        if transit.contains(&root) {
            return None;
        }
        transit.extend(ids);
        Some(start)
    }

    /// `CrossAsyncCompleted` for a group that stays (`SceneObjectGroup.cs`
    /// 1840–1880 at Pin10): the root is put back 0.5 m inside the border and
    /// stopped, `inTransit` is cleared, and the group is attached to backup
    /// again. The frame then offers every part a full update. Returns the
    /// part ids, root first, or nothing when the group has gone.
    pub(crate) fn end_crossing_kept(&self, root: u32, ids: &[u32]) -> Vec<u32> {
        {
            let mut transit = self.transit();
            for id in ids {
                transit.remove(id);
            }
        }
        if self.hidden(root) {
            return Vec::new();
        }
        let Some((mut links, mut back)) = self.gather_edit(root) else {
            return Vec::new();
        };
        let Some(first) = links.first_mut() else {
            return Vec::new();
        };
        let before = first.position;
        first.position[0] = clamp_inside(first.position[0], REGION_EDGE[0]);
        first.position[1] = clamp_inside(first.position[1], REGION_EDGE[1]);
        let moved = first.position != before;
        back.paint(&links);
        let stopped = back.root_part_mut().is_some_and(|part| {
            let moving = part.velocity != [0.0; 3]
                || part.angular_velocity != [0.0; 3]
                || part.acceleration != [0.0; 3];
            part.velocity = [0.0; 3];
            part.angular_velocity = [0.0; 3];
            part.acceleration = [0.0; 3];
            moving
        });
        if moved || stopped {
            self.store_edit(back);
        }
        self.group_local_ids(root).unwrap_or_default()
    }

    /// `DeleteSceneObject` after a successful `CreateObject`
    /// (`EntityTransferModule.cs` 2988 at Pin9): the group leaves the scene
    /// and `RemoveObject` deletes its row. The crossing passes `silent`, so no
    /// viewer is sent a kill. `inTransit` stays set until the frame has
    /// dropped every queued update for the group ([`Self::clear_transit`]).
    pub(crate) fn end_crossing_left(&self, root: u32, root_id: Uuid) -> bool {
        if !self.remove_group(root) {
            return false;
        }
        self.queue_storage_delete(root_id);
        true
    }

    /// Forget the transit mark of a group that left once no viewer queue
    /// holds an update for it.
    pub(crate) fn clear_transit(&self, ids: &[u32]) {
        let mut transit = self.transit();
        for id in ids {
            transit.remove(id);
        }
    }

    /// `DIE_AT_EDGE` (`SceneObjectGroup.cs` 1192–1204 at Pin10): the group
    /// is deleted where it is, with a kill, instead of crossing.
    pub(crate) fn delete_at_edge(&self, root: u32, root_id: Uuid, ids: &[u32]) -> bool {
        self.clear_transit(ids);
        if !self.remove_group(root) {
            return false;
        }
        self.queue_storage_delete(root_id);
        true
    }

    fn hidden(&self, local_id: u32) -> bool {
        self.removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains(&local_id)
    }

    pub(crate) fn set_empty_region(&self, empty: bool) {
        self.empty_region.store(empty, Ordering::Relaxed);
    }

    pub(crate) fn set_persist_window(&self, min_ticks: i64, max_ticks: i64) {
        self.backup_min.store(min_ticks, Ordering::Relaxed);
        self.backup_max.store(max_ticks, Ordering::Relaxed);
    }

    /// Ordinary flag path only. A valid extra-physics block does not queue or
    /// cancel a delete. Returning to permanent drops a delete that has not
    /// been written, so a later save is not erased.
    fn note_temporary_storage(&self, parts: &[ObjectPart], edit: &crate::prim_flags::PrimFlagEdit) {
        // The temporary state the storage dance reads: the flag packet's own
        // bit, or — Q531's root path — the root part's current bit, the value
        // `UpdatePartFlags` receives from `UpdateFlags(UsesPhysics,
        // IsTemporary, ...)` (`SceneObjectGroup.cs` 3621-3625 at the pin).
        // The dance is the pin's own on that path: `UpdatePartFlags`
        // detaches from the backup and deletes from storage while
        // `SetTemporary` stands, and attaches a part not backed up again
        // otherwise (5394-5405), so the root's volume-detect write
        // re-asserts its temporary state here as the flag packet's does. A
        // child's volume-detect write runs the part's own `UpdatePrimFlags`
        // and never reaches the group's dance (`SceneObjectPart.cs`
        // 5972-5978), so it notes nothing.
        let temporary = match *edit {
            crate::prim_flags::PrimFlagEdit::Flags {
                temporary, extra, ..
            } => {
                let ordinary = match extra {
                    Some(extra) => extra.shape_type == crate::prim_flags::PHYS_INVALID,
                    None => true,
                };
                if !ordinary {
                    return;
                }
                temporary
            }
            crate::prim_flags::PrimFlagEdit::ScriptVolumeDetect { local_id, .. }
                if parts.first().is_some_and(|root| root.local_id == local_id) =>
            {
                parts[0].flags & crate::prim_flags::TEMPORARY_ON_REZ != 0
            }
            _ => return,
        };
        let Some(uuid) = parts.first().map(|part| part.uuid) else {
            return;
        };
        if temporary {
            self.queue_storage_delete(uuid);
        } else {
            self.cancel_storage_delete(uuid);
        }
    }

    /// `DeleteFromStorage` for a group that `UpdatePartFlags` marked temporary,
    /// or that a Delete without trash removed (`Scene.Inventory.cs` 3027–3030,
    /// whose `RemoveObject` this queues for the backup batch).
    pub(crate) fn queue_storage_delete(&self, uuid: Uuid) {
        if uuid.is_nil() {
            return;
        }
        let mut runtime = self.runtime();
        if runtime.pending_delete.contains(&uuid) {
            return;
        }
        if runtime.pending_delete.len() as u64 >= MAX_REGION_OBJECTS {
            refuse(
                REGION_OBJECTS,
                Kind::Hard,
                MAX_REGION_OBJECTS,
                (runtime.pending_delete.len() as u64).saturating_add(1),
                "backup",
            );
            return;
        }
        runtime.pending_delete.push(uuid);
    }

    fn cancel_storage_delete(&self, uuid: Uuid) {
        self.runtime()
            .pending_delete
            .retain(|queued| *queued != uuid);
    }

    pub(crate) fn take_pending_deletes(&self) -> Vec<Uuid> {
        std::mem::take(&mut self.runtime().pending_delete)
    }

    /// Groups due for `ProcessBackup`, plus any temporary-group deletes.
    /// A state rewrite is applied to the live part and to the saved copy.
    /// Dirty bits stay set until [`Self::commit_backup`].
    pub(crate) fn collect_backup(
        &self,
        now: i64,
        policy: &crate::persist::BackupPolicy,
        forced: bool,
        shutting_down: bool,
        clock: &mut impl FnMut() -> i64,
    ) -> crate::persist::PreparedBackup {
        let (roots, deletes) = {
            let mut runtime = self.runtime();
            let deletes = std::mem::take(&mut runtime.pending_delete);
            let mut roots: Vec<u32> = runtime.dirty.iter().copied().collect();
            roots.sort_unstable();
            (roots, deletes)
        };
        let mut prepared = crate::persist::PreparedBackup {
            batch: crate::persist::BackupBatch {
                save: Vec::new(),
                delete: deletes,
            },
            full: Vec::new(),
            roots: Vec::new(),
        };
        if !policy.use_backup {
            return prepared;
        }
        for root in roots {
            if self.hidden(root) {
                self.drop_dirty(root);
                continue;
            }
            let Some(mut group) = self.snapshot_group(root) else {
                self.drop_dirty(root);
                continue;
            };
            let Some(root_part) = group.parts.first() else {
                continue;
            };
            let (first, min_ticks, max_ticks, last) = {
                let runtime = self.runtime();
                let window = runtime.windows.get(&root).copied().unwrap_or((0, 0, 0));
                let last = runtime.changed.get(&root).copied().unwrap_or(0);
                (window.0, window.1, window.2, last)
            };
            // The pin's `Backup` flag and `IsAttachment`, both read from the
            // registry. The seat takes the group out of backup: the only path
            // to `AttachToAgent` is `AttachObjectInternal`, which first calls
            // `group.DetachFromBackup()` (`AttachmentsModule.cs` 709 — a rez
            // from inventory arrives through 1359 into the same method), and
            // that unsubscribes `ProcessBackup` and sets `Backup = false`
            // (`SceneObjectGroup.cs` 4786–4795), so `ProcessBackup` returns at
            // 3224–3229 on `!Backup` before its `isTimeToPersist() ||
            // forcedBackup` test (3294): the pin never stores a worn group,
            // forced or not. Ferroan carries no per-group flag, so the
            // registry — the group-side `IsAttachment` — answers for it here;
            // the drop-to-ground path's `AttachToBackup`
            // (`AttachmentsModule.cs` 885) is the lift, which for Ferroan is
            // `clear_attachment`. No runtime guard is held here, which
            // `is_attachment`'s own lock needs (Q571a).
            let attached = self.is_attachment(root);
            let facts = crate::persist::BackupFacts {
                backup: !attached,
                deleted: false,
                in_transit: self.in_transit(root),
                uuid_zero: root_part.uuid.is_nil(),
                temporary: root_part.flags & TEMPORARY_ON_REZ != 0,
                selected: self.group_selected(root),
                // `isTimeToPersist` returns false for `IsAttachment`
                // (`SceneObjectGroup.cs` 293–296), and the attach already took
                // the group out of the store (`DeleteFromStorage`,
                // `AttachmentsModule.cs` 1130), so a seated group's later
                // edits do not reach the region store. The forced save does
                // not either: the seat's `DetachFromBackup` (709) is what the
                // `backup` fact above reads, and `ProcessBackup` returns on
                // `!Backup` (3224–3229) before the forced test (3294).
                attachment: attached,
                dirty: true,
                use_backup: policy.use_backup,
                forced,
                shutting_down,
                min_ticks,
                max_ticks,
                now,
                last_changed: last,
                first_changed: first,
            };
            if !crate::persist::persists(&facts) {
                continue;
            }
            let rewritten = self.rewrite_attach_state(root, &mut group);
            crate::persist::stamp_backup_copy(&mut group, &mut *clock);
            prepared.full.extend(rewritten);
            prepared.batch.save.push(group);
            prepared.roots.push(root);
        }
        prepared.batch.delete.retain(|uuid| {
            !prepared
                .batch
                .save
                .iter()
                .any(|group| group.parts.first().is_some_and(|part| part.uuid == *uuid))
        });
        prepared
    }

    pub(crate) fn commit_backup(&self, roots: &[u32]) {
        let mut runtime = self.runtime();
        for root in roots {
            runtime.dirty.remove(root);
            runtime.windows.remove(root);
        }
    }

    pub(crate) fn restore_deletes(&self, deletes: &[Uuid]) {
        for uuid in deletes {
            self.queue_storage_delete(*uuid);
        }
    }

    fn drop_dirty(&self, root: u32) {
        let mut runtime = self.runtime();
        runtime.dirty.remove(&root);
        runtime.windows.remove(&root);
    }

    /// The group the backup would save for `root`: a runtime linkset merged
    /// in link order with the metadata its commit carried, a runtime solo, or
    /// the admitted group with the text overlay applied (Q71). A child id and
    /// a hidden part have none. A `SetInertiaData` override rides on its
    /// part through `view` in the admitted branch and through the live parts
    /// in the runtime one, so every serialized row carries it as the pin's
    /// per-part serializer does (`SceneObjectSerializer.cs` 1766).
    fn snapshot_group(&self, root: u32) -> Option<crate::ObjectGroup> {
        {
            let runtime = self.runtime();
            if let Some(prim) = runtime.parts.get(&root) {
                // A member of a runtime linkset has no snapshot of its own:
                // the backup and the take save the group its root carries,
                // mirroring the admitted branch's child refusal below (Q71).
                if runtime
                    .link_of
                    .get(&root)
                    .is_some_and(|group_root| *group_root != root)
                {
                    return None;
                }
                let parts: Vec<ObjectPart> = match runtime.link_order.get(&root) {
                    Some(order) => order
                        .iter()
                        .filter_map(|id| runtime.parts.get(id))
                        .map(|member| member.part.clone())
                        .collect(),
                    None => vec![prim.part.clone()],
                };
                let (from_item_id, rez_parameter) = runtime
                    .link_meta
                    .get(&root)
                    .cloned()
                    .unwrap_or((Uuid::nil(), None));
                return Some(crate::ObjectGroup {
                    from_item_id,
                    rez_parameter,
                    parts,
                });
            }
        }
        if let Some(&index) = self.by_local_id.get(&root) {
            if self.parts[index].part != 0 {
                return None;
            }
            let group_index = self.parts[index].group;
            let stored = &self.groups[group_index];
            let mut parts = Vec::with_capacity(stored.parts.len());
            for part in stored.parts.iter() {
                if self.hidden(part.local_id) {
                    return None;
                }
                let view = self.view(part.local_id)?;
                parts.push((*self.with_edits(Arc::clone(&view.part))).clone());
            }
            return Some(crate::ObjectGroup {
                from_item_id: stored.from_item_id,
                rez_parameter: stored.rez_parameter.clone(),
                parts,
            });
        }
        None
    }

    /// `ProcessBackup`: a primitive root with a nonzero state is saved with
    /// `LastAttachPoint = State` and `State = 0`, and every part is scheduled.
    fn rewrite_attach_state(&self, root: u32, group: &mut crate::ObjectGroup) -> Vec<u32> {
        let Some(part) = group.parts.first_mut() else {
            return Vec::new();
        };
        if part.shape.pcode != 9 || part.shape.state == 0 {
            return Vec::new();
        }
        let state = part.shape.state;
        part.shape.last_attach_point = state;
        part.shape.state = 0;
        let Some((root_part, children)) = group.parts.split_first() else {
            return Vec::new();
        };
        let linkset = LinksetUpdateFlags::from_parts(root_part, children);
        let mut full = Vec::new();
        for part in &group.parts {
            let Some(view) = self.view(part.local_id) else {
                continue;
            };
            let revised = match view.update.as_ref() {
                Ok(block) => block.revise(part, &linkset, root, self.is_attachment(root)),
                Err(err) => Err(copy_update_error(err)),
            };
            let revised = Arc::new(revised);
            let mut runtime = self.runtime();
            if let Some(prim) = runtime.parts.get_mut(&part.local_id) {
                prim.part = part.clone();
                prim.update = revised;
            } else if self.by_local_id.contains_key(&part.local_id) {
                runtime.posed.insert(
                    part.local_id,
                    PosedPart {
                        part: Arc::new(part.clone()),
                        update: revised,
                    },
                );
            }
            full.push(part.local_id);
        }
        full
    }

    fn runtime(&self) -> MutexGuard<'_, RuntimeObjects> {
        self.runtime
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The part with the admitted-part overlays applied: the name, the
    /// description and the sale, and a `SoundRadius` a trigger wrote back. A
    /// link commit bakes the overlays into the live part and drops the entries
    /// (Q71, Q710).
    pub(crate) fn with_edits(&self, part: Arc<ObjectPart>) -> Arc<ObjectPart> {
        let runtime = self.runtime();
        let text = runtime.text.get(&part.local_id);
        let sale = runtime.sale.get(&part.local_id);
        let radius = runtime.sound_radius.get(&part.local_id).copied();
        if text.is_none() && sale.is_none() && radius.is_none() {
            return part;
        }
        let mut owned = (*part).clone();
        if let Some((name, description)) = text {
            if let Some(name) = name {
                owned.name.clone_from(name);
            }
            if let Some(description) = description {
                owned.description.clone_from(description);
            }
        }
        if let Some((sale_type, sale_price)) = sale {
            owned.sale_type = *sale_type;
            owned.sale_price = *sale_price;
        }
        if let Some(radius) = radius {
            owned.sound_radius = radius;
        }
        Arc::new(owned)
    }
}

fn cut_description(text: &str) -> String {
    if text.len() <= DESCRIPTION_LIMIT {
        return text.to_owned();
    }
    text[..text.floor_char_boundary(DESCRIPTION_LIMIT)].to_owned()
}

#[cfg(test)]
mod media_read_tests {
    use std::sync::Arc;

    use ferroan_diag::OBJECT_MEDIA_LLSD;
    use uuid::Uuid;

    use super::{MEDIA_MIN_FACE_BYTES, MEDIA_REPLY_CAP, StoredScene};
    use crate::PhysicsScaleLimits;
    use crate::payloads::MediaFace;

    /// One stored face, the shape `parse_media` gives a default entry.
    fn face() -> MediaFace {
        MediaFace {
            alt_image_enable: false,
            auto_loop: false,
            auto_play: false,
            auto_scale: false,
            auto_zoom: false,
            controls: 0,
            current_url: Some("https://one.example/a".to_owned()),
            first_click_interact: false,
            height_pixels: 0,
            home_url: None,
            perms_control: 0,
            perms_interact: 0,
            whitelist: None,
            whitelist_enable: false,
            width_pixels: 0,
        }
    }

    /// The `refuse` counter `ferroan_diag` keeps for one limit id, read from
    /// the same metrics text the region's status serves. No other test in this
    /// crate raises `region.object-media-llsd` — the capability's own tests are
    /// in another crate's binary — so a delta over it is sound here.
    fn refuse_count(snapshot: &str, limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
        snapshot
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    /// The read refuses a stored list too long to answer before it copies the
    /// part, and reads one that just fits. The two parts straddle the cap at
    /// the smallest face the reply writes: one entry more is refused with
    /// `region.object-media-llsd` reported, one entry fewer is read with its
    /// list intact. This is the observable that separates the pre-filter from
    /// the capability's floor — through `ObjectMedia::handle` both answer the
    /// same bad request, and only the read returning `None` here says the copy
    /// was spared. Without the pre-filter the long part would be copied and
    /// answered and this test would be red.
    #[test]
    fn a_stored_list_too_long_to_answer_is_refused_before_the_read_copies_it() {
        let under = MEDIA_REPLY_CAP / MEDIA_MIN_FACE_BYTES;
        let over = under + 1;
        assert!(under.saturating_mul(MEDIA_MIN_FACE_BYTES) <= MEDIA_REPLY_CAP);
        assert!(over.saturating_mul(MEDIA_MIN_FACE_BYTES) > MEDIA_REPLY_CAP);

        let mut long = crate::xml::blank_part();
        long.uuid = Uuid::from_u128(0x6081);
        long.owner_id = Uuid::from_u128(0x210);
        long.shape.media_entries = Some(vec![Some(face()); over]);
        let mut short = crate::xml::blank_part();
        short.uuid = Uuid::from_u128(0x6082);
        short.owner_id = Uuid::from_u128(0x210);
        short.shape.media_entries = Some(vec![Some(face()); under]);

        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![long, short],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );

        let before = ferroan_diag::metrics();
        assert!(
            scene.media_facts(Uuid::from_u128(0x6081)).is_none(),
            "a list whose count cannot fit the cap must be refused before the copy"
        );
        let after = ferroan_diag::metrics();
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_LLSD),
            refuse_count(&before, OBJECT_MEDIA_LLSD) + 1,
            "the refusal must report region.object-media-llsd"
        );

        let facts = scene
            .media_facts(Uuid::from_u128(0x6082))
            .expect("a list that just fits the cap is read");
        assert_eq!(facts.entries.as_ref().map(Vec::len), Some(under));
    }
}

#[cfg(test)]
mod appearance_tests {
    use std::sync::Arc;

    use super::StoredScene;
    use crate::PhysicsScaleLimits;
    use crate::prim_appearance::{AppearanceEdit, shape_fields};

    fn linkset() -> (StoredScene, u32, u32) {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(1);
        let mut child = crate::xml::blank_part();
        child.uuid = uuid::Uuid::from_u128(2);
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        (scene, root_id, child_id)
    }

    /// A group admitted from storage with the given `LinkNum`s, in storage
    /// order, and the local ids in that same order.
    fn numbered_linkset(link_nums: &[i32]) -> (StoredScene, Vec<u32>) {
        let mut parts: Vec<crate::ObjectPart> = Vec::new();
        for (index, link_num) in link_nums.iter().enumerate() {
            let mut part = crate::xml::blank_part();
            part.uuid = uuid::Uuid::from_u128(100 + u128::try_from(index).unwrap_or(0));
            part.link_num = *link_num;
            parts.push(part);
        }
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts,
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let ids: Vec<u32> = scene.groups[0]
            .parts
            .iter()
            .map(|part| part.local_id)
            .collect();
        (scene, ids)
    }

    /// `GetLinkParts`' `default` branch guards its `GetLinkNumPart` call with
    /// `linknumber > 1 && linknumber <= group.PrimCount` (`LSLSystemAPI.cs`
    /// 7072-7077 at Pin10), so a number past the group's part count selects
    /// nothing even when a part carries that stored number — the fallback scan
    /// inside `GetLinkNumPart` (`SceneObjectGroup.cs` 4209-4213) is never
    /// reached for it. Without the guard in [`StoredScene::link_parts`] the
    /// scan answers that part, and a script writes to a prim the pin does not
    /// address.
    #[test]
    fn a_link_number_past_the_part_count_selects_nothing() {
        // Two parts, the child's stored link number past the count.
        let (scene, ids) = numbered_linkset(&[1, 5]);
        assert_eq!(
            scene.link_parts(ids[0], 5),
            Vec::<u32>::new(),
            "5 is past a two-part group, however that part is numbered"
        );
        assert_eq!(
            scene.link_parts(ids[0], 2),
            Vec::<u32>::new(),
            "no part carries link number 2"
        );

        // The guard does not close the path: three parts numbered 1, 2 and 3,
        // and 3 is the part at that index.
        let (scene, ids) = numbered_linkset(&[1, 2, 3]);
        assert_eq!(scene.link_parts(ids[0], 3), vec![ids[2]]);

        // A number inside the count whose index does not carry it still reaches
        // the pin's fallback scan, which finds the part by its link number.
        let (scene, ids) = numbered_linkset(&[1, 1, 2]);
        assert_eq!(
            scene.link_parts(ids[0], 2),
            vec![ids[2]],
            "the index test fails and the scan answers"
        );

        // 0 and LINK_ROOT are the root, and a negative number that is not one
        // of the four selectors is nothing.
        let (scene, ids) = numbered_linkset(&[1, 2]);
        assert_eq!(scene.link_parts(ids[0], 0), vec![ids[0]]);
        assert_eq!(scene.link_parts(ids[0], 1), vec![ids[0]]);
        assert_eq!(scene.link_parts(ids[0], -5), Vec::<u32>::new());
    }

    /// `GetLinkNumPart` reads `m_parts.GetArray()` twice — the position check
    /// at `parts[linknum - 1]` and the scan under it (`SceneObjectGroup.cs`
    /// 4201-4213) — and that array is the group's storage order
    /// (`MapAndArray.cs` 168-179 copies `m_dict.Values`), never the
    /// `OrderBy(p => p.LinkNum)` order the set-shaped selectors walk
    /// (`LSLSystemAPI.cs` 7057-7064). Admission keeps the two apart the same
    /// way: `PartsInLinkOrder` sorts only the runtime list and "the
    /// store-facing group retains its original array" (Q71). Where two stored
    /// parts share a link number the two orders name different parts, and the
    /// default branch must read the storage one, because `llSetLinkColor` and
    /// `llSetLinkAlpha` paint whatever it answers. The last assert of each
    /// case holds the set-shaped selectors to the sorted order, so a change
    /// that sorted everything, or stopped sorting, fails here too.
    #[test]
    fn a_repeated_link_number_resolves_in_storage_order() {
        // The fixture's own premise, read before the answer it is asked for:
        // the stored numbers are the ones given, in the order given, and the
        // ids come back in that same storage order.
        let premise = |scene: &StoredScene, ids: &[u32], want: &[i32]| {
            let got: Vec<Option<i32>> = ids.iter().map(|&id| scene.part_link_num(id)).collect();
            assert_eq!(got, want.iter().copied().map(Some).collect::<Vec<_>>());
        };

        // `[2, 2, 1]` in storage order: the pin's index is 1 and `parts[1]`
        // carries 2, so link 2 is the *second* of the two 2s. Sorting first
        // moves the trailing 1 in front and puts the first 2 at index 1, where
        // its own position check then succeeds.
        let (scene, ids) = numbered_linkset(&[2, 2, 1]);
        premise(&scene, &ids, &[2, 2, 1]);
        assert_eq!(
            scene.link_parts(ids[0], 2),
            vec![ids[1]],
            "the pin indexes m_parts in storage order, so parts[1] is the second 2"
        );
        assert_eq!(
            scene.link_parts(ids[0], 3),
            Vec::<u32>::new(),
            "no part carries 3, past the position check and the scan alike"
        );
        assert_eq!(
            scene.link_parts(ids[0], StoredScene::LINK_SET),
            vec![ids[2], ids[0], ids[1]],
            "LINK_SET still orders by LinkNum, stable within one number"
        );

        // `[2, 3, 2]` in storage order: the position check reads `parts[1]`,
        // which carries 3, so the pin falls to its scan and answers the first
        // 2 in storage order. The sorted vector puts the later 2 at index 1,
        // where its own position check then succeeds on the wrong part.
        let (scene, ids) = numbered_linkset(&[2, 3, 2]);
        premise(&scene, &ids, &[2, 3, 2]);
        assert_eq!(
            scene.link_parts(ids[0], 2),
            vec![ids[0]],
            "the pin's scan reaches the first 2 in storage order"
        );
        assert_eq!(
            scene.link_parts(ids[0], 3),
            vec![ids[1]],
            "link 3 is the part at the pin's index, and its number matches"
        );

        // `[3, 2, 2]`: the position check hits in storage order and names the
        // second slot, while the sorted vector's index 1 holds the other 2.
        // LINK_ALL_CHILDREN keeps the sorted order and drops the root, which
        // is the part at storage index 0 however it is numbered.
        let (scene, ids) = numbered_linkset(&[3, 2, 2]);
        premise(&scene, &ids, &[3, 2, 2]);
        assert_eq!(
            scene.link_parts(ids[0], 2),
            vec![ids[1]],
            "the pin's parts[1] carries 2 and answers there"
        );
        assert_eq!(
            scene.link_parts(ids[0], StoredScene::LINK_ALL_CHILDREN),
            vec![ids[1], ids[2]],
            "LINK_ALL_CHILDREN still orders by LinkNum and drops the root"
        );
    }

    #[test]
    fn a_child_shape_edit_restarts_the_root_rez_clock() {
        let (scene, root_id, child_id) = linkset();
        let before = scene.view(child_id).expect("child").part.shape.clone();
        let mut fields = shape_fields(&before);
        fields.path_begin = 1000;
        let effect = scene.apply_appearance(
            child_id,
            &AppearanceEdit::Shape {
                local_id: child_id,
                fields,
            },
        );
        assert!(effect.stored && effect.full && effect.child_shape);
        assert!(scene.rezzed_for_test(root_id) > 0);
        assert_eq!(
            scene
                .view(child_id)
                .expect("posed child")
                .part
                .shape
                .path_begin,
            1000
        );

        let (scene, root_id, _) = linkset();
        let mut fields = shape_fields(&scene.view(root_id).expect("root").part.shape);
        fields.path_begin = 500;
        let effect = scene.apply_appearance(
            root_id,
            &AppearanceEdit::Shape {
                local_id: root_id,
                fields,
            },
        );
        assert!(effect.stored && effect.child_shape);
        assert_eq!(scene.rezzed_for_test(root_id), 0);
    }

    fn light_edit(local_id: u32) -> AppearanceEdit {
        AppearanceEdit::Extra {
            local_id,
            kind: 0x20,
            in_use: true,
            data: vec![0; 16],
        }
    }

    #[test]
    fn an_extra_edit_carries_animations_only_for_an_animesh_root() {
        let mesh = vec![1, 0x70, 0, 4, 0, 0, 0, 1, 0, 0, 0];
        let (scene, root_id, _) = linkset();
        let effect = scene.apply_appearance(root_id, &light_edit(root_id));
        assert!(effect.full && !effect.anim);

        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(1);
        root.animations = Some(Vec::new());
        root.shape.extra_params = mesh.clone();
        let mut child = crate::xml::blank_part();
        child.uuid = uuid::Uuid::from_u128(2);
        child.animations = Some(Vec::new());
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let root_effect = scene.apply_appearance(root_id, &light_edit(root_id));
        assert!(root_effect.full && root_effect.anim);
        let child_effect = scene.apply_appearance(child_id, &light_edit(child_id));
        assert!(child_effect.full && child_effect.anim);

        let mut plain = crate::xml::blank_part();
        plain.uuid = uuid::Uuid::from_u128(3);
        plain.animations = Some(Vec::new());
        let mut next = 20u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![plain],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let id = scene.groups[0].parts[0].local_id;
        let effect = scene.apply_appearance(id, &light_edit(id));
        assert!(effect.full && !effect.anim);
    }
}

#[cfg(test)]
mod flag_tests {
    use std::sync::Arc;

    use ferroan_types::{
        PERM_ALL_AND_EXPORT, PERM_COPY, PERM_EXPORT, PERM_MODIFY, PERM_MOVE, PERM_TRANSFER,
    };

    use super::StoredScene;
    use crate::PhysicsScaleLimits;
    use crate::prim_flags::PrimFlagEdit;

    fn owned_linkset() -> (StoredScene, u32, u32) {
        let owner = uuid::Uuid::from_u128(0x210);
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(1);
        root.owner_id = owner;
        root.base_mask = PERM_ALL_AND_EXPORT;
        root.owner_mask = PERM_ALL_AND_EXPORT;
        root.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        let mut child = root.clone();
        child.uuid = uuid::Uuid::from_u128(2);
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        (scene, root_id, child_id)
    }

    /// A cache-on region keeps the compressed payload through an edit. The
    /// child's texture animation is past the full block's u8 prefix, so it
    /// can only leave compressed once the edit window closes.
    #[test]
    fn an_edited_cached_part_keeps_its_compressed_payload() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(1);
        root.owner_id = uuid::Uuid::from_u128(0x210);
        root.base_mask = PERM_ALL_AND_EXPORT;
        root.owner_mask = PERM_ALL_AND_EXPORT;
        let mut child = root.clone();
        child.uuid = uuid::Uuid::from_u128(2);
        child.texture_animation = vec![3; 300];
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            true,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let before = wire_crc(&scene, child_id);
        let effect = scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics: false,
            temporary: false,
            phantom: true,
            extra: None,
        });
        assert!(effect.stored);
        let view = scene.view(child_id).expect("child");
        let update = view.update.as_ref().as_ref().expect("update");
        assert!(!update.sends_full());
        let crc = update.wire_crc();
        assert_ne!(crc, before);
        let (_, data) = update
            .compressed_for(uuid::Uuid::nil())
            .expect("compressed payload");
        assert_eq!(
            data,
            crate::compressed_update::payload(&view.part, child_id, root_id, crc)
        );
        assert!(!scene.viewer_cachable(root_id, 0));
        assert!(scene.viewer_cachable(root_id, i64::MAX));
    }

    /// `IsAttachment` read through every group-side reader, with the mark
    /// injected by the writer the attach path drives (Q571a). The shape half of
    /// `IsAttachmentCheckFull` is false throughout — `blank_part` carries no
    /// primitive state — so each assertion below can only pass on the registry,
    /// and each fails on an implementation that keeps reading the shape alone.
    #[test]
    fn an_injected_attachment_is_read_by_every_group_side_reader() {
        let (scene, root_id, child_id) = owned_linkset();
        let later = i64::MAX;
        // Before the mark: not an attachment, and on the cachable side.
        assert!(!scene.is_attachment(root_id));
        assert!(
            !scene.is_attachment(child_id),
            "a member resolves to its root"
        );
        assert!(!scene.attachment_check_full(root_id));
        assert!(scene.viewer_cachable(root_id, later));
        assert!(!scene.describe(root_id).expect("facts").attachment);

        scene.set_attachment(root_id, 4);

        assert!(scene.is_attachment(root_id));
        assert!(
            scene.is_attachment(child_id),
            "a member resolves to its root"
        );
        assert!(scene.attachment_check_full(root_id));
        // `IsViewerCachable` (`SceneObjectGroup.cs` 199–210) reads
        // `!IsAttachmentCheckFull()`, so a worn group is never cached.
        assert!(!scene.viewer_cachable(root_id, later));
        // `PartFacts.attachment` is the one field the delete-all skip
        // (`Scene.DeleteAllSceneObjects`, `Scene.cs` 2895), the two delete
        // refusals (`PermissionsModule.CanDeleteObject` 1266 and
        // `CanDeleteObjectByIDs` 1305) and the archive and backup skips
        // (`ArchiveWriteRequest.cs` 238 and `SceneObjectGroup.isTimeToPersist`,
        // `SceneObjectGroup.cs` 293–296) all read.
        assert!(scene.describe(root_id).expect("facts").attachment);
        assert!(
            scene.describe(child_id).expect("child facts").attachment,
            "a member reports its root's flag"
        );

        scene.clear_attachment(root_id);
        assert!(!scene.is_attachment(root_id));
        assert!(scene.viewer_cachable(root_id, later));
        assert!(!scene.describe(root_id).expect("facts").attachment);
    }

    /// The registry answers the seated point and the stored byte answers the
    /// unseated root (Q571a, the review's third finding). The pin's
    /// `AttachmentPoint` getter reads `m_rootPart.Shape.State`
    /// (`SceneObjectGroup.cs` 448–451) and its setter writes that byte on a
    /// mutable part (453–457), so at the pin the flag and the byte are always
    /// written together and the getter never disagrees with the seat. An
    /// admitted root here is immutable, so `set_attachment` writes the
    /// registry only: seated at 4 over a zero stored byte, the point the
    /// terse block's byte 4 is built from must answer 4, and before the
    /// registry read this leg answered the stored 0 — "worn, at point 0" —
    /// while `is_attachment` said worn. The control legs pin both sources:
    /// an unseated root reads its stored byte, as the pin's getter does for
    /// every group, and the lift restores that read.
    #[test]
    fn an_admitted_root_seated_at_a_point_reads_its_point_back() {
        let (scene, root_id, child_id) = owned_linkset();
        // An unseated root reads its stored byte.
        assert_eq!(scene.attachment_point(root_id), 0);
        assert_eq!(scene.attachment_point(child_id), 0);

        scene.set_attachment(root_id, 4);
        assert!(scene.is_attachment(root_id));
        assert_eq!(
            scene.attachment_point(root_id),
            4,
            "the seated point answers from the registry, not the stored byte"
        );
        assert_eq!(
            scene.attachment_point(child_id),
            4,
            "a member reads its root's entry"
        );

        scene.clear_attachment(root_id);
        assert!(!scene.is_attachment(root_id));
        assert_eq!(
            scene.attachment_point(root_id),
            0,
            "the lift restores the byte read"
        );

        // The byte source keeps answering an unseated root with a nonzero
        // stored byte, the half of `IsAttachmentCheckFull` the admission-time
        // span test reads.
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(51);
        root.shape.pcode = 9;
        root.shape.state = 7;
        let mut next = 10u32;
        let stored = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let stored_id = stored.groups[0].parts[0].local_id;
        assert!(!stored.is_attachment(stored_id));
        assert_eq!(
            stored.attachment_point(stored_id),
            7,
            "an unseated root still reads its stored byte"
        );
    }

    /// Reader 8's word must be the seated word in the block the writer sends,
    /// not only in the builder (Q571a, the review's second finding: the flip
    /// was tested at `client_flags.rs`'s builder, never through the writer).
    /// At the pin `GetObjectPermissions` returns 0 for a worn group that is
    /// not the viewer's, before any friend, group or everyone path
    /// (`PermissionsModule.cs` 961 and 1014), while an unseated friend gets
    /// the owner's word (969–970). The expected words are the pin's, not this
    /// crate's: the committed permissions oracle records the friend's word for
    /// this group unseated (`friend-with-modify-rights`) and seated
    /// (`attachment-friend`), and the scene below carries the same inputs that
    /// case carries — the same masks, the case's flags, the owner-and-friend
    /// relationship — so the cached block's word must equal the recorded word
    /// at every step. The word bits `client_flags.rs` holds privately are the
    /// code under test and are not copied here. A seat that revises nothing
    /// leaves the friend's word in both cached blocks and the seated legs go
    /// red.
    #[test]
    fn seating_rebuilds_the_permission_word_the_full_update_sends() {
        use crate::client_flags::{PermissionMode, ViewerPermissions};

        // The two recorded words for the friend case, seated and unseated.
        #[derive(serde::Deserialize)]
        struct Permissions {
            cases: Vec<Case>,
        }
        #[derive(serde::Deserialize)]
        struct Case {
            input: CaseInput,
            expected: CaseExpected,
        }
        #[derive(serde::Deserialize)]
        struct CaseInput {
            name: String,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct CaseExpected {
            generate_client_flags: u32,
        }
        let fixture: Permissions =
            serde_json::from_str(include_str!("../../../fixtures/permissions/objects.json"))
                .unwrap();
        let recorded = |name: &str| {
            fixture
                .cases
                .iter()
                .find(|case| case.input.name == name)
                .map(|case| case.expected.generate_client_flags)
                .unwrap_or_else(|| panic!("the fixture carries {name}"))
        };
        let unseated_word = recorded("friend-with-modify-rights");
        let seated_word = recorded("attachment-friend");

        // The oracle case's inputs: the owner's word with the friend grant,
        // the case's flags, and a member to rebuild with.
        let owner = uuid::Uuid::from_u128(0x210);
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(1);
        root.owner_id = owner;
        root.base_mask = PERM_ALL_AND_EXPORT;
        root.owner_mask = PERM_ALL_AND_EXPORT;
        root.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        root.flags = 1024;
        root.group_id = uuid::Uuid::from_u128(3);
        let mut child = root.clone();
        child.uuid = uuid::Uuid::from_u128(2);
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let friend = ViewerPermissions {
            agent: uuid::Uuid::from_u128(0x999),
            is_god: false,
            mode: PermissionMode::Enforce,
            friend_grant_from: Some(owner),
            membership: None,
        };
        let word = |id: u32| {
            let view = scene.view(id).expect("view");
            view.update
                .as_ref()
                .as_ref()
                .expect("update")
                .viewer_update_flags(friend)
        };

        // Control: the unseated friend gets the owner's word, root and member.
        assert_eq!(
            word(root_id),
            unseated_word,
            "the friend path returns the owner's word while unseated"
        );
        assert_eq!(word(child_id), unseated_word);

        scene.set_attachment(root_id, 4);
        assert_eq!(
            word(root_id),
            seated_word,
            "a worn group is not the viewer's to edit (PermissionsModule.cs 961)"
        );
        assert_eq!(
            word(child_id),
            seated_word,
            "the member's block is rebuilt with the group's fact"
        );

        scene.clear_attachment(root_id);
        assert_eq!(word(root_id), unseated_word, "the lift restores the word");
        assert_eq!(word(child_id), unseated_word, "the member's word is back");
    }

    /// A group that leaves the region leaves no mark behind. `remove_group` is
    /// the one root-removal path — `delete_at_edge` (3680) and the transit
    /// delete both reach it — and it retires every other per-root runtime map
    /// there, so the attachment registry is retired with them. This is the
    /// admitted branch: the root is in `by_local_id` and not in `runtime.parts`,
    /// which is the shape `set_attachment` takes for an admitted root, the one
    /// whose fact a presence query cannot answer. The local ids come from one
    /// region-wide allocator (`frame.rs` `LocalIds`), so an entry left behind
    /// would mark whatever group is later handed that id as an attachment
    /// (Q571a).
    #[test]
    fn a_removed_admitted_group_leaves_no_attachment_mark() {
        let (scene, root_id, child_id) = owned_linkset();
        scene.set_attachment(root_id, 4);
        assert!(scene.is_attachment(root_id));
        assert!(scene.is_attachment(child_id), "a member reads its root");

        assert!(scene.remove_group(root_id));

        assert!(
            !scene.is_attachment(root_id),
            "the mark is retired with the group, not left for the next id"
        );
        assert!(
            !scene.is_attachment(child_id),
            "a member resolves to its root, and the root holds nothing"
        );
        assert!(
            !scene.attachment_check_full(root_id),
            "neither half of the check survives the group"
        );
    }

    /// The change path reads the registry: `apply_change` takes `IsAttachment`
    /// from it, and `object_change`'s `schedule` then sends a worn group's terse
    /// update as a full one (`doChangeObject` and `ScheduleTerseUpdate`). The
    /// same edit on the same group schedules differently once it is seated, so a
    /// wrong implementation that keeps reading the admitted shape alone — which
    /// is false for this group — schedules terse both times (Q571a).
    #[test]
    fn a_seated_group_schedules_its_edit_as_a_full_update() {
        use crate::object_change::{Change, EditDecision, Offer};

        let (scene, root_id, _child_id) = owned_linkset();
        let decision = EditDecision {
            can_edit: true,
            can_move: true,
            can_entry: true,
        };
        let move_to = |x: f32| Change {
            kind: 0x01,
            position: [x, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0, 1.0],
        };
        let plain = scene.apply_change(root_id, move_to(4.0), decision);
        assert!(plain.changed);
        assert!(
            plain.offers.contains(&Offer::Terse(root_id)),
            "an unseated group's edit schedules terse: {:?}",
            plain.offers
        );

        scene.set_attachment(root_id, 4);
        let worn = scene.apply_change(root_id, move_to(8.0), decision);
        assert!(worn.changed);
        assert!(
            !worn.offers.contains(&Offer::Terse(root_id)),
            "a worn group's terse offer is sent as full: {:?}",
            worn.offers
        );
        assert!(
            worn.offers.contains(&Offer::Full(root_id)),
            "the full offer is there: {:?}",
            worn.offers
        );
        // An attachment never crosses (`IsAttachmentCheckFull`).
        assert_eq!(worn.cross, None);
    }

    #[test]
    fn physics_and_temporary_flags_change_viewer_cache_eligibility() {
        let (scene, root_id, child_id) = owned_linkset();
        let later = i64::MAX;
        assert!(scene.viewer_cachable(root_id, later));
        let effect = scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics: true,
            temporary: false,
            phantom: false,
            extra: None,
        });
        assert!(effect.stored && effect.full);
        assert!(effect.updated.contains(&root_id) && effect.updated.contains(&child_id));
        assert!(!effect.physics && !effect.root_always);
        assert_ne!(scene.view(root_id).expect("root").part.flags & 1, 0);
        assert_ne!(scene.view(child_id).expect("child").part.flags & 1, 0);
        assert!(!scene.viewer_cachable(root_id, later));

        let effect = scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: child_id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: None,
        });
        assert!(effect.stored);
        assert!(!scene.viewer_cachable(root_id, later));
        scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics: false,
            temporary: false,
            phantom: true,
            extra: None,
        });
        assert!(scene.viewer_cachable(root_id, later));
        assert_ne!(scene.view(root_id).expect("root").part.flags & 0x400, 0);
    }

    /// `GetActiveObjectsCount` counts each part a physical root gives an
    /// actor, apart from the part count, and follows a flag edit and a
    /// removal. A child whose shape type is none gets no actor.
    #[test]
    fn the_physical_part_count_follows_the_root_flag() {
        let (scene, root_id, child_id) = owned_linkset();
        let physics = |use_physics| PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics,
            temporary: false,
            phantom: false,
            extra: None,
        };
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&physics(true));
        assert_eq!(scene.physical_part_count(), 2);
        assert_eq!(scene.live_prim_count(), 2);
        scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: child_id,
            use_physics: true,
            temporary: false,
            phantom: false,
            extra: Some(crate::prim_flags::ExtraPhysics {
                shape_type: super::PHYS_SHAPE_NONE,
                density: 1000.0,
                friction: 0.6,
                restitution: 0.5,
                gravity_multiplier: 1.0,
            }),
        });
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&physics(false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&physics(true));
        assert_eq!(scene.physical_part_count(), 1);
        assert!(scene.remove_group(root_id));
        assert_eq!(scene.physical_part_count(), 0);
    }

    /// `[Startup] physical_prim = false`: a flag edit stores the physics flag
    /// on a restored nonphysical linkset, but `DoPhysicsPropertyUpdate`
    /// returns before `AddPhysicalPrim` (`SceneObjectPart.cs` 2499–2500), so
    /// the count stays 0. Clearing the flag and setting it again changes
    /// nothing. With the setting on, the same edit counts both parts.
    #[test]
    fn a_flag_edit_with_physical_prims_off_leaves_the_count_alone() {
        let (scene, root_id, _child_id) = owned_linkset();
        let physics = |use_physics| PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics,
            temporary: false,
            phantom: false,
            extra: None,
        };
        scene.set_physical_prims(false);
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&physics(true));
        let root = scene.view(root_id).expect("root").part.clone();
        assert_ne!(root.flags & super::PHYSICS, 0, "the flag is stored");
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&physics(false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&physics(true));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&physics(false));
        scene.set_physical_prims(true);
        scene.apply_flag_edit(&physics(true));
        assert_eq!(scene.physical_part_count(), 2);
    }

    /// A linkset whose actors are already physical stands in for a restored
    /// physical one, which `ApplyPhysics` makes physical whatever
    /// `physical_prim` says (`AddToPhysics`, `SceneObjectPart.cs` 5115–5119).
    /// With the setting off, clearing physics still removes them
    /// (`RemovePhysicalPrim`, 2511–2515), and setting it again does not bring
    /// them back.
    #[test]
    fn a_physical_actor_with_physical_prims_off_can_only_stop() {
        let (scene, root_id, _child_id) = owned_linkset();
        let physics = |use_physics| PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics,
            temporary: false,
            phantom: false,
            extra: None,
        };
        scene.apply_flag_edit(&physics(true));
        assert_eq!(scene.physical_part_count(), 2);
        scene.set_physical_prims(false);
        assert_eq!(scene.physical_part_count(), 2);
        scene.apply_flag_edit(&physics(false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&physics(true));
        assert_eq!(scene.physical_part_count(), 0);
        assert!(scene.remove_group(root_id));
        assert_eq!(scene.actor_overrides().uncounted().count(), 0);
    }

    /// One restored box with `flags`, the single part of its group.
    fn restored_box(flags: u32) -> (StoredScene, u32) {
        let mut part = crate::xml::blank_part();
        part.uuid = uuid::Uuid::from_u128(1);
        part.owner_id = uuid::Uuid::from_u128(0x210);
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.flags = flags;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || 10,
        );
        let id = scene.groups[0].parts[0].local_id;
        (scene, id)
    }

    fn flags_edit(local_id: u32, use_physics: bool, phantom: bool) -> PrimFlagEdit {
        PrimFlagEdit::Flags {
            local_id,
            use_physics,
            temporary: false,
            phantom,
            extra: None,
        }
    }

    /// `root_uses_physics` reads the posed overlay, as `llSetScale`'s physical
    /// no-op needs. The pin gates on `ParentGroup.UsesPhysics`, the live
    /// `RootPart.Flags` bit (`SceneObjectGroup.cs` 510-514,
    /// `LSLSystemAPI.cs` 2042). A viewer's physics toggle on a restored group
    /// lands in the posed overlay (`apply_flag_edit`), not the admitted group,
    /// so the admitted root's bit is stale: it must not decide the answer.
    /// Both directions, on a linkset and a single restored part.
    #[test]
    fn root_uses_physics_follows_the_posed_overlay() {
        // A restored linkset admitted non-physical: toggling physics on the
        // root must read back as physical through the overlay, and a child
        // resolves to that same posed root.
        let (scene, root_id, child_id) = owned_linkset();
        assert!(!scene.root_uses_physics(root_id).expect("root"));
        assert!(
            !scene
                .root_uses_physics(child_id)
                .expect("child resolves to root")
        );
        scene.apply_flag_edit(&flags_edit(root_id, true, false));
        assert!(
            scene.root_uses_physics(root_id).expect("root"),
            "physical after the toggle, not the admitted bit"
        );
        assert!(
            scene.root_uses_physics(child_id).expect("child"),
            "the child follows the posed root"
        );
        // ... and back off again.
        scene.apply_flag_edit(&flags_edit(root_id, false, false));
        assert!(!scene.root_uses_physics(root_id).expect("root"));

        // A restored single part admitted physical: toggling physics off must
        // read back as non-physical, the other stale direction.
        let (scene, id) = restored_box(super::PHYSICS);
        assert!(scene.root_uses_physics(id).expect("root"));
        scene.apply_flag_edit(&flags_edit(id, false, false));
        assert!(
            !scene.root_uses_physics(id).expect("root"),
            "non-physical after the toggle, not the admitted bit"
        );
    }

    /// `physical_prim = false`, a restored physical phantom box. Clearing
    /// both flags runs `DoPhysicsPropertyUpdate(false)` on a physical actor
    /// whose phantom state is set, which removes it (`SceneObjectPart.cs`
    /// 2513–2523). Asking for physics alone then finds no actor and
    /// `AddToPhysics(true)` makes a physical one (4988–4998, 5115–5119), so
    /// the count reads 1 → 0 → 1, as the reviewed Pin9 run did. Clearing
    /// physics on that solid actor keeps it, nonphysical, and asking again is
    /// refused.
    #[test]
    fn a_removed_phantom_actor_comes_back_physical_with_physical_prims_off() {
        let (scene, id) = restored_box(super::PHYSICS | super::PHANTOM);
        scene.set_physical_prims(false);
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&flags_edit(id, false, false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&flags_edit(id, true, false));
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&flags_edit(id, false, false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&flags_edit(id, true, false));
        assert_eq!(scene.physical_part_count(), 0);
        assert!(scene.remove_group(id));
        assert_eq!(scene.actor_overrides().uncounted().count(), 0);
    }

    /// `physical_prim = false`, a restored physical solid box. Making it
    /// phantom keeps physics, so `DoPhysicsPropertyUpdate(true)` returns
    /// before the actor's phantom state follows the flag (2499–2500,
    /// 2564–2566). Clearing both flags then finds a solid physical actor,
    /// which stops but stays, and asking for physics again is refused.
    #[test]
    fn a_phantom_edit_refused_with_physical_prims_off_keeps_the_actor_solid() {
        let (scene, id) = restored_box(super::PHYSICS);
        scene.set_physical_prims(false);
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&flags_edit(id, true, true));
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&flags_edit(id, false, false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&flags_edit(id, true, false));
        assert_eq!(scene.physical_part_count(), 0);
    }

    /// `physical_prim = false`, a restored physical volume detector whose
    /// Phantom flag is clear. `ApplyPhysics` made its actor phantom
    /// (`SceneObjectPart.cs` 2350–2360), so clearing physics and volume
    /// detection removes it (2513–2523) and asking for physics alone makes a
    /// physical one (4988–4998, 5115–5119): 1 → 0 → 1, as the reviewed Pin9
    /// run did.
    #[test]
    fn a_removed_volume_detector_actor_comes_back_physical_with_physical_prims_off() {
        let (scene, id) = restored_box(super::PHYSICS | super::VOLUME_DETECT);
        scene.set_physical_prims(false);
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&flags_edit(id, false, false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&flags_edit(id, true, false));
        assert_eq!(scene.physical_part_count(), 1);
        assert!(scene.remove_group(id));
        assert_eq!(scene.actor_overrides().uncounted().count(), 0);
    }

    /// `physical_prim` on: a removed phantom actor comes back the same way,
    /// and the count follows the flags throughout.
    #[test]
    fn a_removed_phantom_actor_comes_back_physical_with_physical_prims_on() {
        let (scene, id) = restored_box(super::PHYSICS | super::PHANTOM);
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&flags_edit(id, false, false));
        assert_eq!(scene.physical_part_count(), 0);
        scene.apply_flag_edit(&flags_edit(id, true, false));
        assert_eq!(scene.physical_part_count(), 1);
        scene.apply_flag_edit(&flags_edit(id, false, false));
        scene.apply_flag_edit(&flags_edit(id, true, false));
        assert_eq!(scene.physical_part_count(), 1);
    }

    #[test]
    fn a_denied_permission_edit_leaves_the_masks_and_a_next_owner_edit_sticks() {
        let (scene, root_id, child_id) = owned_linkset();
        let before = scene.view(root_id).expect("root").part.clone();
        let root_crc = wire_crc(&scene, root_id);
        let child_crc = wire_crc(&scene, child_id);
        assert_eq!(scene.changed_ticks_for_test(root_id), 0);
        let denied = scene.apply_flag_edit(&PrimFlagEdit::Permissions {
            local_id: root_id,
            field: 2,
            set: 0,
            mask: PERM_COPY,
            god: false,
            can_change: false,
        });
        assert!(!denied.stored);
        assert!(denied.root_always && denied.properties && denied.updated.is_empty());
        assert_eq!(wire_crc(&scene, root_id), root_crc.wrapping_add(1));
        assert_eq!(wire_crc(&scene, child_id), child_crc);
        assert_ne!(scene.changed_ticks_for_test(root_id), 0);
        assert_eq!(
            scene.view(root_id).expect("root").part.owner_mask,
            before.owner_mask
        );
        assert_eq!(
            scene.view(root_id).expect("root").part.next_owner_mask,
            before.next_owner_mask
        );

        let edited = scene.apply_flag_edit(&PrimFlagEdit::Permissions {
            local_id: root_id,
            field: 16,
            set: 1,
            mask: PERM_MODIFY,
            god: false,
            can_change: true,
        });
        assert!(edited.stored && edited.full);
        assert!(edited.updated.contains(&root_id));
        assert_eq!(
            edited
                .crc_delta
                .iter()
                .find(|(id, _)| *id == root_id)
                .map(|(_, steps)| *steps),
            Some(2)
        );
        // Denial schedules the root once. An allowed edit sends a full update
        // and then schedules the root again, so the two edits advance it by three.
        assert_eq!(wire_crc(&scene, root_id), root_crc.wrapping_add(3));
        let next = scene.view(root_id).expect("root").part.next_owner_mask;
        assert_ne!(next & PERM_MODIFY, 0);
        assert_eq!(next & PERM_COPY, 0);
        assert_ne!(next & PERM_TRANSFER, 0);
        assert_ne!(next & PERM_MOVE, 0);
    }

    #[test]
    fn a_shape_change_keeps_the_wire_crc_and_two_scalars_advance_it_by_two() {
        use crate::prim_flags::ExtraPhysics;

        let (scene, root_id, child_id) = owned_linkset();
        let root_crc = wire_crc(&scene, root_id);
        let child_crc = wire_crc(&scene, child_id);
        let same = scene.view(root_id).expect("root").part.clone();
        let shape = scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics: false,
            temporary: false,
            phantom: false,
            extra: Some(ExtraPhysics {
                shape_type: 2,
                density: same.density,
                friction: same.friction,
                restitution: same.restitution,
                gravity_multiplier: same.gravity_modifier,
            }),
        });
        assert!(shape.stored && shape.physics && !shape.full);
        assert_eq!(wire_crc(&scene, root_id), root_crc);
        assert_eq!(wire_crc(&scene, child_id), child_crc);
        assert_eq!(
            scene.view(root_id).expect("root").part.physics_shape_type,
            2
        );

        let scalars = scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics: false,
            temporary: false,
            phantom: false,
            extra: Some(ExtraPhysics {
                shape_type: 2,
                density: 2.0,
                friction: 0.5,
                restitution: same.restitution,
                gravity_multiplier: same.gravity_modifier,
            }),
        });
        assert!(scalars.stored && scalars.physics && scalars.full);
        assert_eq!(
            scalars
                .crc_delta
                .iter()
                .find(|(id, _)| *id == root_id)
                .map(|(_, steps)| *steps),
            Some(2)
        );
        assert_eq!(wire_crc(&scene, root_id), root_crc.wrapping_add(2));
        assert_eq!(wire_crc(&scene, child_id), child_crc);
    }

    /// A god base-mask edit on a cache-on linkset revises the root twice and
    /// leaves the child's CRC alone (`SceneObjectGroup.cs` 5452–5462,
    /// `SceneObjectPart.cs` 4883–4899). The child still keeps its compressed
    /// payload: its texture animation is past the full block's u8 prefix, so
    /// it can only leave compressed once the edit window closes
    /// (`LLClientView.cs` 5206–5207).
    #[test]
    fn a_permission_edit_keeps_a_cached_childs_compressed_payload() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(1);
        root.owner_id = uuid::Uuid::from_u128(0x211);
        root.base_mask = PERM_ALL_AND_EXPORT;
        // No export bit on the owner mask, so the base edit changes none of
        // the four masks that schedule the child.
        root.owner_mask = PERM_ALL_AND_EXPORT & !PERM_EXPORT;
        let mut child = root.clone();
        child.uuid = uuid::Uuid::from_u128(2);
        child.texture_animation = vec![3; 300];
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            true,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let root_crc = wire_crc(&scene, root_id);
        let child_crc = wire_crc(&scene, child_id);
        let effect = scene.apply_flag_edit(&PrimFlagEdit::Permissions {
            local_id: root_id,
            field: 1,
            set: 0,
            mask: PERM_EXPORT,
            god: true,
            can_change: true,
        });
        assert!(effect.stored);
        assert_eq!(wire_crc(&scene, root_id), root_crc.wrapping_add(2));
        assert_eq!(wire_crc(&scene, child_id), child_crc);
        let view = scene.view(child_id).expect("child");
        assert_eq!(view.part.base_mask, 581_632);
        let update = view.update.as_ref().as_ref().expect("revised child");
        assert!(!update.sends_full());
        let (_, data) = update
            .compressed_for(uuid::Uuid::nil())
            .expect("compressed payload");
        assert_eq!(
            data,
            crate::compressed_update::payload(&view.part, child_id, root_id, child_crc)
        );
        assert!(!scene.viewer_cachable(root_id, crate::viewer_cache::utc_ticks()));
        assert!(scene.viewer_cachable(root_id, i64::MAX));
    }

    fn wire_crc(scene: &StoredScene, local_id: u32) -> u32 {
        scene
            .view(local_id)
            .expect("part")
            .update
            .as_ref()
            .as_ref()
            .expect("update")
            .wire_crc()
    }

    /// The empty-group guard of `take_copy_prepare`: a stored part whose group
    /// holds no parts has no root to narrow, and the prepare returns `None`
    /// instead of indexing past the end of the list the split below it guards.
    /// `admit` prepares no part for an empty group and a removal only hides,
    /// so the test empties the admitted group behind the part's back.
    #[test]
    fn take_copy_prepare_refuses_a_group_whose_parts_vanished() {
        let (mut scene, root_id, _child_id) = owned_linkset();
        let mut groups = (*scene.groups).clone();
        groups[0].parts.clear();
        scene.groups = Arc::new(groups);
        assert!(scene.take_copy_prepare(root_id).is_none());
        assert_eq!(
            scene
                .take_prepared
                .load(std::sync::atomic::Ordering::Acquire),
            1,
            "the call ran and was refused, not skipped before it"
        );
    }
}

#[cfg(test)]
mod backup_tests {
    use std::sync::Arc;

    use super::StoredScene;
    use crate::PhysicsScaleLimits;
    use crate::persist::BackupPolicy;
    use crate::prim_flags::PrimFlagEdit;

    fn policy() -> BackupPolicy {
        BackupPolicy {
            use_backup: true,
            periodic: true,
            every_n_frames: 200,
            min_ticks: 1,
            max_ticks: 1,
        }
    }

    fn admit(parts: Vec<crate::ObjectPart>) -> StoredScene {
        let mut next = 10u32;
        StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: uuid::Uuid::nil(),
                rez_parameter: None,
                parts,
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        )
    }

    fn box_part(id: u128, scale: [f32; 3]) -> crate::ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid = uuid::Uuid::from_u128(id);
        part.shape.scale = scale;
        part.shape.profile_curve = 1;
        part.shape.path_curve = 16;
        part.shape.path_scale_x = 100;
        part.shape.path_scale_y = 100;
        part
    }

    /// `ApplyPhysics` and `CookPrimShape` for each part: a box child at its
    /// world pose, a volume-detect part on the sensor layer, a hollow part
    /// for the mesher, a sculpt part as its bounding box, no body for a
    /// static phantom, and a physical group's parts marked physical.
    #[test]
    fn restored_parts_make_the_bodies_apply_physics_would() {
        use ferroan_physics::ScenePrimShape;
        let quarter_z = [
            0.0,
            0.0,
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
        ];
        let mut root = box_part(1, [1.0, 2.0, 3.0]);
        root.group_position = [10.0, 20.0, 30.0];
        root.rotation = quarter_z;
        let mut child = box_part(2, [1.0, 1.0, 1.0]);
        child.offset = [2.0, 0.0, 0.0];
        let linked_child = child.clone();
        let mut detector = box_part(3, [1.0, 1.0, 1.0]);
        detector.volume_detect = true;
        let mut hollow = box_part(4, [1.0, 1.0, 1.0]);
        hollow.shape.profile_hollow = 5000;
        hollow.physics_shape_type = super::PHYS_SHAPE_CONVEX;
        let mut sculpt = box_part(5, [1.0, 2.0, 4.0]);
        // One extra parameter: sculpt (0x30), 17 bytes, a texture and type 1.
        sculpt.shape.extra_params = [&[1u8, 0x30, 0, 17, 0, 0, 0][..], &[0; 16], &[1]].concat();
        let scene = admit(vec![root.clone(), child, detector, hollow, sculpt]);
        let root_id = scene.groups[0].parts[0].local_id;
        let prims = scene.physics_prims(root_id);
        let locals: Vec<u32> = prims.iter().map(|prim| prim.local).collect();
        let ids: Vec<u32> = scene.groups[0]
            .parts
            .iter()
            .map(|part| part.local_id)
            .collect();
        assert_eq!(locals, ids);
        assert_eq!(
            prims[0].shape,
            ScenePrimShape::Analytic(ferroan_physics::AnalyticShape::Box {
                half: [0.5, 1.0, 1.5]
            })
        );
        assert_eq!(prims[0].position, [10.0, 20.0, 30.0]);
        assert_eq!(prims[0].rotation, quarter_z);
        assert!(!prims[0].sensor);
        // The root's quarter turn carries the child's offset onto +Y.
        let [x, y, z] = prims[1].position;
        assert!((x - 10.0).abs() < 1e-5 && (y - 22.0).abs() < 1e-5 && z == 30.0);
        assert!(prims[2].sensor);
        let ScenePrimShape::Profile(profile) = prims[3].shape else {
            panic!("the hollow box goes to the mesher: {:?}", prims[3].shape);
        };
        assert_eq!(profile.profile_hollow, 5000);
        assert_eq!(profile.size, [1.0; 3]);
        assert!(prims[3].convex && !prims[0].convex);
        assert_eq!(
            prims[4].shape,
            ScenePrimShape::Bounds {
                half: [0.5, 1.0, 2.0]
            }
        );
        assert!(prims.iter().all(|prim| !prim.physical && !prim.phantom));
        assert!(prims.iter().all(|prim| prim.dynamics.is_none()));
        assert_eq!(scene.physics_roots(), vec![root_id]);

        let mut phantom = root.clone();
        phantom.flags = super::PHANTOM;
        let scene = admit(vec![phantom]);
        assert!(
            scene
                .physics_prims(scene.groups[0].parts[0].local_id)
                .is_empty()
        );
        let mut physical = root.clone();
        physical.flags = super::PHYSICS;
        let scene = admit(vec![physical]);
        let prims = scene.physics_prims(scene.groups[0].parts[0].local_id);
        assert_eq!(prims.len(), 1);
        assert!(prims[0].physical && !prims[0].phantom);
        // A lone physical part is a dynamic body with its part's density
        // and gravity modifier; its buoyancy starts at 0.
        assert_eq!(
            prims[0].dynamics,
            Some(ferroan_physics::PrimDynamics {
                density: root.density,
                gravity_modifier: root.gravity_modifier,
                buoyancy: 0.0,
            })
        );
        assert_eq!(prims[0].link_root, prims[0].local);
        // A physical linkset's parts are all dynamic and name their root,
        // so the region scene welds them into one body. Each hands over its
        // own friction and restitution (`SceneObjectPart.cs` 5074–5075).
        let mut linked = root.clone();
        linked.flags = super::PHYSICS;
        let mut linked_child = linked_child;
        linked_child.friction = 0.25;
        linked_child.restitution = 0.9;
        let scene = admit(vec![linked, linked_child]);
        let root_id = scene.groups[0].parts[0].local_id;
        let prims = scene.physics_prims(root_id);
        assert_eq!(prims.len(), 2);
        assert!(
            prims
                .iter()
                .all(|prim| prim.physical && prim.dynamics.is_some() && prim.link_root == root_id)
        );
        assert_eq!(
            (prims[0].friction, prims[0].restitution),
            (root.friction, root.restitution)
        );
        assert_eq!((prims[1].friction, prims[1].restitution), (0.25, 0.9));
        let mut floating = root;
        floating.flags = super::PHYSICS | super::PHANTOM;
        let scene = admit(vec![floating]);
        let prims = scene.physics_prims(scene.groups[0].parts[0].local_id);
        assert!(prims[0].physical && prims[0].phantom);
    }

    /// P3.61 (Q181): the stored part's shape type becomes the two flags the
    /// worker's complexity count reads: `PRIM_PHYSICS_SHAPE_NONE` is
    /// `shape_none` — the part counts nothing toward the object's complexity
    /// (`JoltPrim.ComplexityCount`, `JoltPrim.cs` 269–277; the recorded
    /// NONE part keeps its flags and its group stays physical) — and
    /// `PhysShapeType.convex` is `convex`, with neither for a plain part.
    /// This is the one production path from storage to a `ScenePrim`; the
    /// worker's own cases build the prim by hand and would not see an
    /// inverted comparison or a wrong constant here. A NONE part stored as
    /// the root keeps a body under the default shape; a NONE child gets no
    /// body at all, which is P3.51's and not asserted here.
    #[test]
    fn the_stored_parts_shape_type_becomes_the_workers_convex_and_shape_none_flags() {
        let mut plain = box_part(1, [1.0; 3]);
        plain.flags = super::PHYSICS;
        let mut convex = box_part(2, [1.0; 3]);
        convex.physics_shape_type = super::PHYS_SHAPE_CONVEX;
        let scene = admit(vec![plain, convex]);
        let root_id = scene.groups[0].parts[0].local_id;
        let prims = scene.physics_prims(root_id);
        assert_eq!(prims.len(), 2);
        assert!(prims.iter().all(|prim| prim.physical));
        assert!(!prims[0].convex && !prims[0].shape_none);
        assert!(prims[1].convex && !prims[1].shape_none);
        let mut none = box_part(3, [1.0; 3]);
        none.flags = super::PHYSICS;
        none.physics_shape_type = super::PHYS_SHAPE_NONE;
        let scene = admit(vec![none]);
        let prims = scene.physics_prims(scene.groups[0].parts[0].local_id);
        assert_eq!(prims.len(), 1);
        assert!(prims[0].physical && prims[0].shape_none && !prims[0].convex);
    }

    /// Q125 (P3.44): the stored `RotationAxisLocks` byte reaches physics on
    /// the root alone. `AddToPhysics` hands the locks to the root only
    /// (`SceneObjectPart.cs` 5078–5082), and `SetAxisRotation` writes the
    /// byte to `RootPart` and nowhere else (`SceneObjectGroup.cs`
    /// 6147–6183), so a child never holds one in the pin: its physics entry
    /// stays at zero whatever the stored part says, and the worker's
    /// forwarding has no child byte to find.
    #[test]
    fn stored_locks_reach_the_root_prim_only() {
        let mut root = box_part(1, [1.0; 3]);
        root.flags = super::PHYSICS;
        root.rotation_axis_locks = 0x0E;
        let mut child = box_part(2, [1.0; 3]);
        child.offset = [2.0, 0.0, 0.0];
        child.rotation_axis_locks = 0x04;
        let scene = admit(vec![root, child]);
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let prims = scene.physics_prims(root_id);
        assert_eq!(prims.len(), 2);
        let root_prim = prims
            .iter()
            .find(|prim| prim.local == root_id)
            .expect("the root's prim");
        let child_prim = prims
            .iter()
            .find(|prim| prim.local == child_id)
            .expect("the child's prim");
        assert_eq!(
            root_prim.rotation_axis_locks, 0x0E,
            "the root did not carry its stored byte"
        );
        assert_eq!(
            child_prim.rotation_axis_locks, 0,
            "a child carried a byte to physics"
        );
    }

    /// A deleted group is marked for the frame's next physics sync, and then
    /// makes no bodies.
    #[test]
    fn a_removed_group_is_dirty_and_has_no_bodies() {
        let scene = admit(vec![box_part(1, [1.0; 3])]);
        let root_id = scene.groups[0].parts[0].local_id;
        assert!(scene.take_physics_dirty().is_empty());
        assert_eq!(scene.physics_prims(root_id).len(), 1);
        assert!(scene.remove_group(root_id));
        assert_eq!(scene.take_physics_dirty(), vec![root_id]);
        assert!(scene.take_physics_dirty().is_empty());
        assert!(scene.physics_prims(root_id).is_empty());
        assert!(scene.physics_roots().is_empty());
    }

    #[test]
    fn a_forced_backup_includes_a_name_edit() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(1);
        root.name = "before".to_owned();
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        assert!(scene.set_text(id, Some("after".to_owned()), None));
        let prepared = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || 0);
        assert_eq!(prepared.batch.save.len(), 1);
        assert_eq!(prepared.batch.save[0].parts[0].name, "after");
        assert_eq!(prepared.roots, vec![id]);
        scene.commit_backup(&prepared.roots);
        let again = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || 0);
        assert!(again.batch.save.is_empty());
    }

    /// A seated group is out of the region store, periodic and forced alike.
    /// The seat takes it out three times over: `DeleteFromStorage` at the
    /// attach (`AttachmentsModule.cs` 1130), `isTimeToPersist`'s attachment
    /// term (`SceneObjectGroup.cs` 293–296), and the only path to
    /// `AttachToAgent` first calling `group.DetachFromBackup()`
    /// (`AttachmentsModule.cs` 709 — a rez from inventory arrives through
    /// 1359 into the same method), which unsubscribes `ProcessBackup` and
    /// sets `Backup = false` (`SceneObjectGroup.cs` 4786–4795), so
    /// `ProcessBackup` returns at 3224–3229 on `!Backup` before its
    /// `isTimeToPersist() || forcedBackup` test (3294). The control leg is
    /// the same call on the same group before it is seated, so the skip can
    /// only be the registry read; a builder that keeps hardcoding
    /// `attachment: false` or `backup: true` saves the seated group and this
    /// test goes red (Q571a).
    #[test]
    fn a_seated_group_is_skipped_by_the_periodic_backup() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(41);
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        assert!(scene.set_text(id, Some("due".to_owned()), None));

        // Control: dirty and due, the unseated group is saved.
        let control = scene.collect_backup(i64::MAX, &policy(), false, false, &mut || 0);
        assert_eq!(
            control.batch.save.len(),
            1,
            "the dirty group is due without the mark"
        );
        scene.commit_backup(&control.roots);

        // Seated, then dirty again: the periodic backup skips it and leaves
        // the mark, and the forced save does not store it either — the seat
        // took the group out of backup (709), and `ProcessBackup` returns on
        // `!Backup` (3224–3229) before the forced test (3294).
        scene.set_attachment(id, 4);
        assert!(scene.set_text(id, Some("worn".to_owned()), None));
        let skipped = scene.collect_backup(i64::MAX, &policy(), false, false, &mut || 0);
        assert!(
            skipped.batch.save.is_empty(),
            "isTimeToPersist is false for an attachment"
        );
        assert!(skipped.roots.is_empty());
        assert!(
            scene.runtime().dirty.contains(&id),
            "the skip leaves the mark"
        );
        let forced = scene.collect_backup(i64::MAX, &policy(), true, false, &mut || 0);
        assert!(
            forced.batch.save.is_empty(),
            "the pin never stores a worn group, forced or not (709, 3224)"
        );
        assert!(forced.roots.is_empty());
        // The state rewrite never runs for a skipped group either: it lives
        // inside the branch the `!Backup` return skips, so a worn group's
        // live `State` is not moved into `LastAttachPoint` while the registry
        // still says worn.
        assert!(
            forced.full.is_empty(),
            "the rewrite does not run for a group out of backup"
        );
        assert!(
            scene.runtime().dirty.contains(&id),
            "the forced skip leaves the mark too"
        );

        // Lifted and dirty again: the periodic path is back.
        scene.clear_attachment(id);
        assert!(scene.set_text(id, Some("lifted".to_owned()), None));
        let lifted = scene.collect_backup(i64::MAX, &policy(), false, false, &mut || 0);
        assert_eq!(
            lifted.batch.save.len(),
            1,
            "the lift restores the periodic path"
        );
        assert_eq!(lifted.batch.save[0].parts[0].name, "lifted");
    }

    /// A removed root stays out of the backup even with a dirty mark on it.
    /// The state is constructed, not one the derez path leaves behind:
    /// `remove_group` clears the mark itself (2189–2190), so the region's
    /// shutdown-backup test never reaches this skip. What the skip guarantees
    /// is that a root the scene has unlinked is not saved whatever its marks
    /// say, and that skipping it also clears the mark.
    #[test]
    fn a_removed_root_is_not_saved_while_it_still_carries_a_dirty_mark() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(31);
        root.name = "gone".to_owned();
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        assert!(scene.remove_group(id));
        scene.runtime().dirty.insert(id);

        let prepared = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || 0);
        assert!(
            prepared.batch.save.is_empty(),
            "the removed root is not saved, dirty or not"
        );
        assert!(prepared.roots.is_empty());
        assert!(
            !scene.runtime().dirty.contains(&id),
            "the skip drops the mark, as `drop_dirty` does"
        );
        let again = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || 0);
        assert!(again.batch.save.is_empty());
    }

    #[test]
    fn a_backup_copy_reads_the_clock_once_per_part_and_leaves_the_live_revision() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(21);
        root.pseudo_crc = Some(7401);
        let mut child = root.clone();
        child.uuid = uuid::Uuid::from_u128(22);
        child.pseudo_crc = Some(7402);
        let scene = admit(vec![root, child]);
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        assert!(scene.set_text(root_id, Some("edited root".to_owned()), None));
        let first = 6_380_000_000_000_740_200_i64;
        let mut step = 0i64;
        let prepared = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || {
            let tick = first + step;
            step += 1;
            tick
        });
        assert_eq!(step, 2);
        let saved = &prepared.batch.save[0].parts;
        assert_eq!(
            saved[0].pseudo_crc,
            Some(crate::persist::backup_copy_crc(first))
        );
        assert_eq!(
            saved[1].pseudo_crc,
            Some(crate::persist::backup_copy_crc(first + 1))
        );
        assert_ne!(saved[0].pseudo_crc, saved[1].pseudo_crc);
        assert_eq!(
            scene.view(root_id).expect("root").part.pseudo_crc,
            Some(7401)
        );
        assert_eq!(
            scene.view(child_id).expect("child").part.pseudo_crc,
            Some(7402)
        );
    }

    #[test]
    fn a_primitive_root_state_becomes_the_last_attach_point() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(4);
        root.shape.pcode = 9;
        root.shape.state = 4;
        let mut child = root.clone();
        child.uuid = uuid::Uuid::from_u128(5);
        child.shape.state = 0;
        let scene = admit(vec![root, child]);
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        assert!(scene.set_text(root_id, Some("worn".to_owned()), None));
        let prepared = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || 0);
        assert_eq!(prepared.full, vec![root_id, child_id]);
        let live = scene.view(root_id).expect("root");
        assert_eq!(live.part.shape.state, 0);
        assert_eq!(live.part.shape.last_attach_point, 4);
        assert_eq!(prepared.batch.save[0].parts[0].shape.state, 0);
        assert_eq!(prepared.batch.save[0].parts[0].shape.last_attach_point, 4);
        assert_eq!(prepared.batch.save[0].parts[0].name, "worn");
    }

    #[test]
    fn a_temporary_group_is_queued_for_deletion_and_not_saved() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(8);
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        assert!(scene.set_text(id, Some("temp".to_owned()), None));
        let effect = scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: None,
        });
        assert!(effect.stored);
        assert_eq!(scene.take_pending_deletes(), vec![uuid::Uuid::from_u128(8)]);
        let prepared = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || 0);
        assert!(prepared.batch.save.is_empty());
        assert!(prepared.batch.delete.is_empty());

        scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: None,
        });
        assert_eq!(scene.take_pending_deletes(), vec![uuid::Uuid::from_u128(8)]);
    }

    #[test]
    fn an_unchanged_extra_physics_block_does_not_queue_a_delete() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(11);
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        let effect = scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: Some(crate::prim_flags::ExtraPhysics {
                shape_type: 0,
                density: 1000.0,
                friction: 0.6,
                restitution: 0.5,
                gravity_multiplier: 1.0,
            }),
        });
        assert!(!effect.stored);
        assert!(scene.take_pending_deletes().is_empty());
        let flags = scene.view(id).expect("root").part.flags;
        assert_eq!(flags & 0x2000_0000, 0);
    }

    #[test]
    fn a_return_to_permanent_drops_a_delete_that_has_not_been_written() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(12);
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: None,
        });
        let queued = scene.take_pending_deletes();
        scene.restore_deletes(&queued);
        scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: false,
            phantom: false,
            extra: None,
        });
        assert!(scene.take_pending_deletes().is_empty());
        scene.restore_deletes(&queued);
        assert!(scene.set_text(id, Some("permanent".to_owned()), None));
        let prepared = scene.collect_backup(i64::MAX, &policy(), true, true, &mut || 0);
        assert!(prepared.batch.delete.is_empty());
        assert_eq!(prepared.batch.save.len(), 1);
        assert_eq!(prepared.batch.save[0].parts[0].name, "permanent");
        assert_eq!(prepared.batch.save[0].parts[0].flags & 0x2000_0000, 0);
    }

    #[test]
    fn a_later_edit_refreshes_the_persistence_window() {
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(13);
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        scene.set_persist_window(100, 1_000_000);
        scene.set_empty_region(true);
        assert!(scene.set_text(id, Some("one".to_owned()), None));
        let first = scene.changed_ticks_for_test(id);
        let withheld = scene.collect_backup(first + 150, &policy(), false, false, &mut || 0);
        assert!(withheld.batch.save.is_empty());
        scene.set_empty_region(false);
        assert!(scene.set_text(id, Some("two".to_owned()), None));
        let last = scene.changed_ticks_for_test(id);
        let saved = scene.collect_backup(last + 150, &policy(), false, false, &mut || 0);
        assert_eq!(saved.batch.save.len(), 1);
        assert_eq!(saved.batch.save[0].parts[0].name, "two");
    }

    /// The pin's `UpdatePartFlags` runs its storage dance on every group
    /// write — `SetTemporary` detaches from the backup and deletes from
    /// storage, otherwise a part not backed up attaches again
    /// (`SceneObjectGroup.cs` 5394-5405 at the pin) — and Q531's root
    /// volume-detect write goes through that dance (`SceneObjectPart.cs`
    /// 5972-5978: the root's `UpdatePrimFlags`, then `UpdateFlags` back
    /// into the group). The arm re-asserts the root's temporary bit: a
    /// temporary root whose delete has already been taken queues it again,
    /// a non-temporary root queues nothing, and a child's write — the part's
    /// own `UpdatePrimFlags`, never the group's dance — notes nothing.
    #[test]
    fn a_volume_detect_write_re_asserts_the_root_storage_state() {
        // The temporary root: the flag packet queues its delete, a backup
        // pass takes it, and the volume-detect write puts it back — the
        // pin's DeleteFromStorage re-asserted on the group path.
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(32);
        let scene = admit(vec![root]);
        let id = scene.groups[0].parts[0].local_id;
        scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: None,
        });
        assert_eq!(
            scene.take_pending_deletes(),
            vec![uuid::Uuid::from_u128(32)]
        );
        scene.apply_flag_edit(&PrimFlagEdit::ScriptVolumeDetect {
            local_id: id,
            set_volume: true,
        });
        assert_eq!(
            scene.take_pending_deletes(),
            vec![uuid::Uuid::from_u128(32)],
            "the root's volume-detect write re-asserts its temporary delete"
        );

        // The non-temporary root: the write notes nothing to queue.
        let mut plain = crate::xml::blank_part();
        plain.uuid = uuid::Uuid::from_u128(33);
        let scene = admit(vec![plain]);
        let id = scene.groups[0].parts[0].local_id;
        scene.apply_flag_edit(&PrimFlagEdit::ScriptVolumeDetect {
            local_id: id,
            set_volume: true,
        });
        assert!(scene.take_pending_deletes().is_empty());

        // The child's write in a temporary linkset: the part's own
        // `UpdatePrimFlags`, never the group's dance, so the root's delete
        // state stands untouched — even with its queue drained.
        let mut root = crate::xml::blank_part();
        root.uuid = uuid::Uuid::from_u128(34);
        let mut child = crate::xml::blank_part();
        child.uuid = uuid::Uuid::from_u128(35);
        let scene = admit(vec![root, child]);
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        scene.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: root_id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: None,
        });
        assert_eq!(
            scene.take_pending_deletes(),
            vec![uuid::Uuid::from_u128(34)]
        );
        scene.apply_flag_edit(&PrimFlagEdit::ScriptVolumeDetect {
            local_id: child_id,
            set_volume: true,
        });
        assert!(
            scene.take_pending_deletes().is_empty(),
            "a child's volume-detect write never reaches the group's storage dance"
        );
    }
}

#[cfg(test)]
mod physics_cost_tests {
    use super::*;
    use ferroan_physics::{BodyEdit, FlagBody, Physics, PlacedBody};
    #[test]
    fn part_cost_uses_its_shape_type_and_the_live_actor_count() {
        let trace = include_str!("../../../fixtures/jolt-record/resize.txt");
        let expected = |name: &str| {
            let prefix = format!("cost {name} ");
            let value = trace
                .lines()
                .find_map(|line| line.strip_prefix(&prefix))
                .unwrap();
            u32::from_str_radix(value, 16).unwrap()
        };
        let worker = Physics::for_frame(1.0 / 11.0).unwrap();
        worker
            .create_placed(PlacedBody {
                position: [0., 0., 30.],
                half: [0.5; 3],
                flags: FlagBody {
                    physical: true,
                    selected: false,
                    phantom: false,
                    volume_detect: false,
                    kinematic: false,
                },
            })
            .unwrap();
        let mut part = crate::xml::blank_part();
        part.physics_shape_type = 0;
        let actor = Some((&worker, 0));
        assert_eq!(
            part.physics_cost(actor).unwrap().to_bits(),
            expected("prim")
        );
        worker.edit_body(0, BodyEdit::Sphere).unwrap();
        worker.edit_body(0, BodyEdit::Size([2., 1., 1.])).unwrap();
        assert_eq!(
            part.physics_cost(actor).unwrap().to_bits(),
            expected("ellipsoid")
        );
        part.physics_shape_type = PHYS_SHAPE_NONE;
        assert_eq!(
            part.physics_cost(actor).unwrap().to_bits(),
            expected("none")
        );
    }
}

/// Q573: `SceneObjectGroup.SetInertiaData` / `GetInertiaData` at the stored
/// scene. The recorded reference is `fixtures/regionstore/inertia.json`: the
/// pin's probe set the seven cases, read the cell text and the stored value
/// back, and read `GetInertiaData` for the ten non-physical cases. Float
/// fields are little-endian hex, as the fixture's `conventions` states.
#[cfg(test)]
mod inertia_tests {
    use super::*;
    use ferroan_physics::ScenePrimState;

    fn fixture() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/regionstore/inertia.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// The fixture's little-endian float hex, exactly as recorded.
    fn le(hex: &str) -> f32 {
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        f32::from_bits(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn le3(values: &serde_json::Value) -> [f32; 3] {
        let array = values.as_array().unwrap();
        [
            le(array[0].as_str().unwrap()),
            le(array[1].as_str().unwrap()),
            le(array[2].as_str().unwrap()),
        ]
    }

    fn le4(values: &serde_json::Value) -> [f32; 4] {
        let array = values.as_array().unwrap();
        [
            le(array[0].as_str().unwrap()),
            le(array[1].as_str().unwrap()),
            le(array[2].as_str().unwrap()),
            le(array[3].as_str().unwrap()),
        ]
    }

    fn bits(v: f32) -> u32 {
        v.to_bits()
    }

    /// The fixture spells small integers as decimal strings.
    fn json_u32(value: &serde_json::Value) -> u32 {
        match value {
            serde_json::Value::String(text) => text.parse().unwrap(),
            other => other.as_u64().unwrap() as u32,
        }
    }

    /// A stored group of one root (and any children), admitted with the same
    /// shape the appearance tests use.
    fn admit(parts: Vec<ObjectPart>) -> (StoredScene, u32) {
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts,
            }]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root = scene.groups[0].parts[0].local_id;
        (scene, root)
    }

    fn case_part(position: [f32; 3], rotation: [f32; 4], flags: u32) -> ObjectPart {
        let mut part = crate::xml::blank_part();
        part.group_position = position;
        part.rotation = rotation;
        part.flags = flags;
        part
    }

    /// The ten recorded `GetInertiaData` reads — five hand-picked and five
    /// seeded-random: every part without an actor,
    /// so the computed branch. The centre bits are the ones the pin's
    /// `Ptot -= group position`, weighted by `1/totmass` when it is not zero,
    /// turned by the conjugate of the root rotation — the exact matrix-form
    /// multiply the recorded values pin.
    #[test]
    fn the_computed_branch_matches_the_recorded_gets() {
        let fixture = fixture();
        let cases = fixture["gets"].as_array().unwrap();
        assert_eq!(cases.len(), 10, "the probe recorded ten gets");
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let root_facts = &case["root"];
            let position = le3(&root_facts["position"]);
            let rotation = le4(&root_facts["rotation"]);
            let flags = json_u32(&root_facts["flags"]);
            let children = case["children"].as_array().unwrap();
            let mut parts = vec![case_part(position, rotation, flags)];
            for (index, child) in children.iter().enumerate() {
                let mut part = crate::xml::blank_part();
                part.offset = le3(&child["offset"]);
                part.parent_id = json_u32(&child["parent_id"]);
                part.link_num = index as i32 + 1;
                parts.push(part);
            }
            let (scene, root) = admit(parts);
            let states = HashMap::new();
            let got = scene
                .inertia_data(root, &states)
                .unwrap_or_else(|| panic!("{name}: the stored group must answer"));
            let result = &case["result"];
            assert_eq!(
                bits(got.mass),
                bits(le(result["mass"].as_str().unwrap())),
                "{name}: mass"
            );
            assert_eq!(
                got.center.map(bits),
                le3(&result["center"]).map(bits),
                "{name}: centre"
            );
            assert_eq!(
                got.inertia.map(bits),
                le3(&result["inertia"]).map(bits),
                "{name}: inertia"
            );
            assert_eq!(
                got.rotation.map(bits),
                le4(&result["aux"]).map(bits),
                "{name}: aux"
            );
        }
    }

    /// The physical branch: the root carries the `Physics` flag and the worker
    /// reports its actor, so the answer is the actor's base data —
    /// `PhysicsActor.GetInertiaData` (`PhysicsActor.cs` 631–641): the mass,
    /// the centre of mass minus the position, and zero inertia and aux. The
    /// stored override plays no part; the masses the pin recorded for a real
    /// body are `fixtures/jolt-record/inertia.txt`'s `created_mass`.
    #[test]
    fn the_physical_branch_forwards_the_actors_base_data() {
        let mut part = case_part([40.0, 40.0, 30.5], [0.0, 0.0, 0.0, 1.0], PHYSICS);
        part.phys_inertia = Some(PhysicsInertia {
            mass: 500.0,
            center: [0.25, 0.5, 0.75],
            inertia: [2.0, 3.0, 4.0],
            rotation: [0.1, 0.2, 0.3, 0.9],
        });
        let (scene, root) = admit(vec![part]);
        let mut states = HashMap::new();
        states.insert(
            root,
            ScenePrimState {
                body: true,
                welded: false,
                position: [40.0, 40.0, 30.5],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 10.0,
                body_mass: 10.0,
                center_of_mass: [40.5, 39.75, 30.25],
            },
        );
        let got = scene.inertia_data(root, &states).expect("physical root");
        // 10.0 kg is the recorded created mass of the pin's 1 m box at
        // density 1000; the answer is the actor's mass, not the override's.
        let created = include_str!("../../../fixtures/jolt-record/inertia.txt")
            .lines()
            .find_map(|line| line.strip_prefix("created_mass "))
            .expect("the recorded created mass");
        assert_eq!(bits(got.mass), u32::from_str_radix(created, 16).unwrap());
        assert_eq!(
            got.center,
            [0.5, -0.25, -0.25],
            "centre of mass minus position"
        );
        assert_eq!(got.inertia, [0.0; 3]);
        assert_eq!(got.rotation, [0.0; 4]);
    }

    /// The weighted computed branch with a non-zero total mass. The ten
    /// recorded gets all run with every part actor-less, so there the
    /// weighting and the division answer as an unweighted sum does and no
    /// recorded case exercises them; this case follows the pin's lines
    /// directly — `Ptot += GetPartCenterOfMass() * m`, `totmass += m`, the
    /// `1 / totmass` division with its zero guard, `TotalMass = GetMass()`,
    /// minus `AbsolutePosition` and the conjugate turn (`SceneObjectGroup.cs`
    /// 6526–6544 and 6565–6568 at Pin10). An actor-less root at (10, 20, 30)
    /// under the identity stored rotation, two children whose worker states
    /// carry mass 3.0 at (14, 20, 30) and 1.0 at (18, 20, 30) — each state
    /// centre deliberately different from that child's absolute position, so
    /// reading the fallback instead of the actor's centre moves the answer
    /// too. The masses sum to exactly 4.0 and 1/4 is exact in f32: Ptot
    /// (60, 80, 120) quarters to (15, 20, 30), the group position comes off
    /// and the identity conjugate turns nothing, so every expected value is
    /// exact and no bit noise can mask a weighting error.
    #[test]
    fn a_nonzero_mass_group_weights_the_centers_and_totals_the_mass() {
        let mut root_part = case_part([10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0], 0);
        root_part.uuid = Uuid::from_u128(0x5730_0004);
        let mut child_a = crate::xml::blank_part();
        child_a.uuid = Uuid::from_u128(0x5730_0005);
        child_a.parent_id = 1;
        let mut child_b = crate::xml::blank_part();
        child_b.uuid = Uuid::from_u128(0x5730_0006);
        child_b.parent_id = 1;
        child_b.offset = [0.0, 8.0, 0.0];
        let (scene, root) = admit(vec![root_part, child_a, child_b]);
        let child_a_id = scene.groups[0].parts[1].local_id;
        let child_b_id = scene.groups[0].parts[2].local_id;
        let mut states = HashMap::new();
        states.insert(
            child_a_id,
            ScenePrimState {
                body: true,
                welded: false,
                position: [14.0, 20.0, 30.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 3.0,
                body_mass: 3.0,
                center_of_mass: [14.0, 20.0, 30.0],
            },
        );
        states.insert(
            child_b_id,
            ScenePrimState {
                body: true,
                welded: false,
                position: [10.0, 28.0, 30.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 1.0,
                body_mass: 1.0,
                center_of_mass: [18.0, 20.0, 30.0],
            },
        );
        let got = scene.inertia_data(root, &states).expect("computed root");
        assert_eq!(bits(got.mass), bits(4.0), "TotalMass is the summed mass");
        assert_eq!(
            got.center.map(bits),
            [5.0f32, 0.0, 0.0].map(bits),
            "the weighted sum over the actor centres, minus the group position"
        );
        assert_eq!(got.inertia, [0.0; 3]);
        assert_eq!(got.rotation, [0.0; 4]);
    }

    /// A root whose `Physics` flag is off takes the computed branch even when
    /// the worker reports an actor — and its rotation then comes from the
    /// actor, because the C# getter returns `actor.Orientation` for a root
    /// with one (`SceneObjectPart.cs` 997–1010) whatever the branch. The
    /// stored z90 rotation must not touch the answer: with a massless group
    /// the centre is exactly the negated group position under the identity
    /// conjugate.
    #[test]
    fn a_nonphysical_root_with_an_actor_reads_the_live_rotation() {
        let z90 = [0.0f32, 0.0, 0.70710677, 0.70710677];
        let (scene, root) = admit(vec![case_part([1.0, 2.0, 3.0], z90, 0)]);
        let mut states = HashMap::new();
        states.insert(
            root,
            ScenePrimState {
                body: true,
                welded: false,
                position: [1.0, 2.0, 3.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 0.0,
                body_mass: 0.0,
                center_of_mass: [1.0, 2.0, 3.0],
            },
        );
        let got = scene.inertia_data(root, &states).expect("computed root");
        assert_eq!(bits(got.mass), bits(0.0));
        assert_eq!(
            got.center.map(bits),
            [-1.0f32, -2.0, -3.0].map(bits),
            "the live (identity) rotation, not the stored z90"
        );
    }

    /// The `RotationOffset` getter's one exception: a prim shape carrying a
    /// state (`Shape.PCode == 9 && Shape.State != 0`, the attachment-point
    /// check) keeps its stored rotation even with an actor, so the live
    /// orientation rule applies to every other root (`SceneObjectPart.cs`
    /// 997–1010). The recorded `z90-root` get answers for exactly this stored
    /// geometry without an actor, so the same group under a massless
    /// identity-rotation actor must still answer the recorded centre bits —
    /// the conjugate of the stored z90, not of the actor's identity. Clearing
    /// the state on the same shape lets the actor win, and the centre becomes
    /// the exactly negated group position, the mirror of the recorded
    /// identity get.
    #[test]
    fn a_prim_shape_with_a_state_keeps_the_stored_rotation_despite_the_actor() {
        let fixture = fixture();
        let case = fixture["gets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "z90-root")
            .expect("the recorded z90-root get");
        let position = le3(&case["root"]["position"]);
        let rotation = le4(&case["root"]["rotation"]);
        let recorded = le3(&case["result"]["center"]);

        let mut part = case_part(position, rotation, 0);
        part.shape.pcode = 9;
        part.shape.state = 1;
        let (scene, root) = admit(vec![part]);
        let mut states = HashMap::new();
        states.insert(
            root,
            ScenePrimState {
                body: true,
                welded: false,
                position,
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 0.0,
                body_mass: 0.0,
                center_of_mass: position,
            },
        );
        let got = scene.inertia_data(root, &states).expect("computed root");
        assert_eq!(bits(got.mass), bits(0.0));
        assert_eq!(
            got.center.map(bits),
            recorded.map(bits),
            "the stored z90 under the exception, the recorded bits"
        );

        // The mirror arm: the same shape with the state cleared takes the
        // actor's identity rotation.
        let mut part = case_part(position, rotation, 0);
        part.shape.pcode = 9;
        part.shape.state = 0;
        let (scene, root) = admit(vec![part]);
        let mut states = HashMap::new();
        states.insert(
            root,
            ScenePrimState {
                body: true,
                welded: false,
                position,
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 0.0,
                body_mass: 0.0,
                center_of_mass: position,
            },
        );
        let got = scene.inertia_data(root, &states).expect("computed root");
        assert_eq!(
            got.center.map(bits),
            [-position[0], -position[1], -position[2]].map(bits),
            "the actor's identity rotation once the state is cleared"
        );
    }

    /// `SetInertiaData` from any part of the group lands on the root; the
    /// group stays clean (`HasGroupChanged` false, as the probe recorded for
    /// every case), the physics-dirty set stays empty, and no viewer view
    /// carries the value — the wire has no inertia in it.
    #[test]
    fn a_set_stores_on_the_root_and_leaves_the_group_clean_and_the_wire_empty() {
        let mut root_part = case_part([128.0, 128.0, 25.0], [0.0, 0.0, 0.0, 1.0], 0);
        root_part.uuid = Uuid::from_u128(0x5730_0001);
        let mut child = crate::xml::blank_part();
        child.uuid = Uuid::from_u128(0x5730_0002);
        child.parent_id = 1;
        let (scene, root) = admit(vec![root_part, child]);
        let child_id = scene.groups[0].parts[1].local_id;
        let data = PhysicsInertia {
            mass: 500.0,
            center: [0.25, 0.5, 0.75],
            inertia: [2.0, 3.0, 4.0],
            rotation: [0.1, 0.2, 0.3, 0.9],
        };
        // The admitted wire block first: the set must leave it untouched.
        let before_update = scene.view(root).expect("root view").update;
        // A child's address still lands on the root, as the group-level C#
        // method does.
        assert_eq!(scene.set_inertia_data(child_id, &data), Some(root));
        assert_eq!(
            scene.changed_ticks_for_test(root),
            0,
            "the set does not dirty"
        );
        assert!(
            scene.take_physics_dirty().is_empty(),
            "nor mark physics dirty"
        );
        let view = scene.view(root).expect("root view").part;
        // The override sits on the root's part, as the pin's plain
        // `RootPart.PhysicsInertia` field does: parsed, and as the pin's
        // recorded `ToXml2` cell text for these very values (the fixture's
        // `row-values` input is these literals). The take, the backup and
        // the link all carry it from the part.
        assert_eq!(view.phys_inertia, Some(data.clone()));
        let fixture = fixture();
        let row = fixture["sets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|set| set["name"] == "row-values")
            .expect("the fixture records the row-values set");
        assert_eq!(
            view.raw.phys_inertia.as_deref(),
            Some(row["store_cell"].as_str().unwrap()),
            "the cell text is the recorded ToXml2"
        );
        // The wire stays empty: the posed entry keeps the admitted update
        // block's exact allocation, and the wire carries no inertia in it.
        assert!(
            Arc::ptr_eq(&before_update, &scene.view(root).expect("root view").update),
            "the wire block is untouched"
        );
        // An unknown part is refused, and so is a clear's own return: the
        // cleared root is still answered with its local id.
        assert_eq!(scene.set_inertia_data(9999, &data), None);
        let cleared = PhysicsInertia {
            mass: -1.0,
            ..data.clone()
        };
        assert_eq!(scene.set_inertia_data(root, &cleared), Some(root));
        // The clear nulls the part's field: parsed and cell text both gone.
        let cleared_view = scene.view(root).expect("root view").part;
        assert!(cleared_view.phys_inertia.is_none(), "the cleared override");
        assert!(cleared_view.raw.phys_inertia.is_none());
    }

    /// The store/clear boundary is the pin's strict `TotalMass < 0`
    /// (`SceneObjectGroup.SetInertiaData`, `SceneObjectGroup.cs` 6583–6586):
    /// a zero mass stores, and only a negative mass nulls. The other set
    /// tests use 500.0 and −1.0, on which `<` and `<=` answer identically, so
    /// the boundary at exactly zero needs its own case. This test replays the
    /// probe's `zero-mass` and `negative-half` sets from the fixture at
    /// runtime: the stored value is read from each case's recorded `stored`
    /// (the zero value, and null) and the cell text from the recorded
    /// `store_cell` (the zero mass's full cell, and the empty string).
    #[test]
    fn a_zero_mass_set_stores_and_a_negative_half_set_clears() {
        let mut root_part = case_part([40.0, 40.0, 30.5], [0.0, 0.0, 0.0, 1.0], 0);
        root_part.uuid = Uuid::from_u128(0x5730_0009);
        let (scene, root) = admit(vec![root_part]);
        let fixture = fixture();
        let sets = fixture["sets"].as_array().unwrap();
        let zero = sets
            .iter()
            .find(|set| set["name"] == "zero-mass")
            .expect("the probe recorded a zero-mass set");
        let half = sets
            .iter()
            .find(|set| set["name"] == "negative-half")
            .expect("the probe recorded a negative-half set");
        let from_input = |case: &serde_json::Value| PhysicsInertia {
            mass: le(case["input"]["mass"].as_str().unwrap()),
            center: le3(&case["input"]["center"]),
            inertia: le3(&case["input"]["inertia"]),
            rotation: le4(&case["input"]["aux"]),
        };
        // A zero mass stores: the pin nulled only below zero, and the probe
        // recorded the value and the full cell for it.
        let zero_data = from_input(zero);
        assert_eq!(scene.set_inertia_data(root, &zero_data), Some(root));
        assert_eq!(
            scene.changed_ticks_for_test(root),
            0,
            "neither set dirties the group, as the recorded flag says"
        );
        let view = scene.view(root).expect("root view").part;
        let stored = &zero["stored"];
        assert_eq!(
            view.phys_inertia,
            Some(PhysicsInertia {
                mass: le(stored["mass"].as_str().unwrap()),
                center: le3(&stored["center"]),
                inertia: le3(&stored["inertia"]),
                rotation: le4(&stored["aux"]),
            }),
            "the zero-mass set stores the recorded value — the boundary is `< 0`, not `<= 0`"
        );
        assert_eq!(
            view.raw.phys_inertia.as_deref(),
            Some(zero["store_cell"].as_str().unwrap()),
            "the stored cell is the pin's recorded ToXml2 for the zero mass"
        );
        // A negative mass clears: the recorded `negative-half` (mass −0.5)
        // stored null and the empty cell.
        let half_data = from_input(half);
        assert!(
            half_data.mass < 0.0,
            "the fixture's negative-half input is the clearing mass"
        );
        assert_eq!(scene.set_inertia_data(root, &half_data), Some(root));
        let cleared = scene.view(root).expect("root view").part;
        assert!(
            cleared.phys_inertia.is_none(),
            "the negative-half set clears"
        );
        assert!(cleared.raw.phys_inertia.is_none());
        assert!(half["stored"].is_null(), "the fixture recorded the clear");
        assert_eq!(half["store_cell"].as_str().unwrap(), "");
        assert_eq!(scene.changed_ticks_for_test(root), 0);
    }

    /// The take and copy paths serialize the group the pin serializes:
    /// `SceneObjectSerializer.cs` 1766 writes `sop.PhysicsInertia?.ToXml2(writer)`
    /// for every part of the take, copy and OAR, and `SceneObjectPart.Copy`'s
    /// MemberwiseClone carries the field to duplicates. The override lives on
    /// the root's part, so a take whose next-owner mask narrows the root —
    /// the branch that replaces the snapshot's root with the view-built part,
    /// where the old root-keyed overlay was lost — carries it, and the
    /// narrowed live root the take commits carries it too.
    #[test]
    fn a_take_snapshot_keeps_the_stored_override() {
        let mut root_part = case_part([128.0, 128.0, 27.0], [0.0, 0.0, 0.0, 1.0], 0);
        root_part.uuid = Uuid::from_u128(0x5730_0004);
        // Mask 0 makes the take narrow the root: PERM_MOVE lands, the part
        // changes, and the replace branch runs.
        root_part.next_owner_mask = 0;
        let (scene, root) = admit(vec![root_part]);
        let fixture = fixture();
        let row = fixture["sets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|set| set["name"] == "row-values")
            .expect("the fixture records the row-values set");
        let data = PhysicsInertia {
            mass: le(row["input"]["mass"].as_str().unwrap()),
            center: le3(&row["input"]["center"]),
            inertia: le3(&row["input"]["inertia"]),
            rotation: le4(&row["input"]["aux"]),
        };
        assert_eq!(scene.set_inertia_data(root, &data), Some(root));
        let prepared = scene.take_copy_prepare(root).expect("the take prepares");
        assert_eq!(prepared.group.parts.len(), 1);
        let part = &prepared.group.parts[0];
        assert_eq!(part.local_id, root);
        assert_eq!(
            part.phys_inertia,
            Some(data.clone()),
            "the take snapshot keeps the override"
        );
        assert_eq!(
            part.raw.phys_inertia.as_deref(),
            Some(row["store_cell"].as_str().unwrap()),
            "as the pin's recorded cell text"
        );
        let commit = prepared
            .commit
            .as_ref()
            .expect("the narrowed mask takes the replace branch");
        assert_eq!(commit.root, root);
        assert_eq!(
            commit.part.phys_inertia,
            Some(data),
            "the committed live root keeps it"
        );
    }

    /// The pin's `GetInertiaData` is a group method (`SceneObjectGroup.cs`
    /// 6547–6571): an address inside a runtime linkset resolves to the group
    /// and the computed branch walks every member. Q71's `ObjectLink` made
    /// that state reachable, and the third-pass self-review found the read
    /// helpers still answering the addressed member alone — the set path
    /// resolved the member to the group root in the same round while this
    /// one did not. The link is committed the way Q71's `link_runtime_tests`
    /// commits one: members built from the live views, as the frame's commit
    /// path builds them from a plan. Both members carry an actor mass, so
    /// the whole-group answer differs from any single-part read: the
    /// member-alone answer would be the 1.0 mass and the 8.0 metre offset
    /// centre, and the root-alone one the 3.0 mass and the 4.0 metre
    /// centre, against the group's 4.0 and 5.0.
    #[test]
    fn a_get_on_a_linkset_member_answers_the_whole_group() {
        let mut first = case_part([10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0], 0);
        first.uuid = Uuid::from_u128(0x5730_0007);
        let mut second = case_part([10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0], 0);
        second.uuid = Uuid::from_u128(0x5730_0008);
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![
                ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![first],
                },
                ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![second],
                },
            ]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let member_id = scene.groups[1].parts[0].local_id;
        let member = |id: u32| {
            let view = scene.view(id).expect("live view");
            LinkMember {
                part: (*view.part).clone(),
                update: Arc::clone(&view.update),
                flags: FULL_UPDATE,
            }
        };
        assert!(scene.commit_link(
            vec![member(root_id), member(member_id)],
            (Uuid::nil(), None)
        ));
        assert_eq!(
            scene.group_locals(member_id).as_deref(),
            Some([root_id, member_id].as_slice()),
            "the worker-read list is the link order, root first"
        );
        let mut states = HashMap::new();
        states.insert(
            root_id,
            ScenePrimState {
                body: true,
                welded: false,
                position: [10.0, 20.0, 30.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 3.0,
                body_mass: 3.0,
                center_of_mass: [14.0, 20.0, 30.0],
            },
        );
        states.insert(
            member_id,
            ScenePrimState {
                body: true,
                welded: false,
                position: [10.0, 20.0, 30.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                angular: [0.0; 3],
                mass: 1.0,
                body_mass: 1.0,
                center_of_mass: [18.0, 20.0, 30.0],
            },
        );
        // The member address resolves the group: the whole-group weighted
        // answer, and the same answer the root address gives.
        let got = scene
            .inertia_data(member_id, &states)
            .expect("the member resolves its group");
        let at_root = scene.inertia_data(root_id, &states).expect("the root");
        assert_eq!(got, at_root, "one group, one answer");
        assert_eq!(
            bits(got.mass),
            bits(4.0),
            "the summed mass over both members"
        );
        assert_eq!(
            got.center.map(bits),
            [5.0f32, 0.0, 0.0].map(bits),
            "the weighted sum over both actor centres, minus the group position"
        );
        assert_eq!(got.inertia, [0.0; 3]);
        assert_eq!(got.rotation, [0.0; 4]);
    }

    /// A rezzed part has no stored copy: the edit lands on the part itself,
    /// parsed and as the exact `ToXml2` cell text the backup writer persists.
    #[test]
    fn a_rezzed_part_takes_the_edit_directly() {
        let mut part = case_part([128.0, 128.0, 26.0], [0.0, 0.0, 0.0, 1.0], 0);
        part.uuid = Uuid::from_u128(0x5730_0003);
        part.local_id = 0x5730_0003;
        let linkset = LinksetUpdateFlags::from_parts(&part, &[]);
        let update = StoredPrimUpdate::from_rez(&part, &linkset, part.local_id, false);
        let mut next = 20u32;
        let scene = StoredScene::admit(
            Arc::new(Vec::new()),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        scene.insert_runtime(part, update, FULL_UPDATE, false);
        let data = PhysicsInertia {
            mass: 2.5,
            center: [1.0, 2.0, 3.0],
            inertia: [0.0; 3],
            rotation: [0.0; 4],
        };
        assert_eq!(
            scene.set_inertia_data(0x5730_0003, &data),
            Some(0x5730_0003)
        );
        let view = scene.view(0x5730_0003).expect("rezzed part").part;
        assert_eq!(view.phys_inertia, Some(data));
        // The recorded showcase cell, byte for byte.
        let fixture = fixture();
        let showcase = fixture["xml"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "showcase")
            .unwrap();
        assert_eq!(
            view.raw.phys_inertia.as_deref(),
            showcase["text"].as_str(),
            "the cell text is the recorded ToXml2"
        );
    }

    /// `live_item` (Q450b), the frame's start re-read: a part rezzed in this
    /// session reads from the runtime set, with the live root carried beside
    /// it — the part itself for a root, the layer's part for a child — and
    /// `None` as its root for a child whose root no layer holds. A part no
    /// layer holds, and an item the held part no longer carries, answer
    /// `None`, as the pin's `TryGetValue` finds nothing
    /// (`SceneObjectPartInventory.cs` 500-513).
    #[test]
    fn the_live_item_reads_the_rezzed_part_and_its_root() {
        let mut root = case_part([128.0, 128.0, 26.0], [0.0, 0.0, 0.0, 1.0], 0);
        root.uuid = Uuid::from_u128(0x5730_0101);
        root.local_id = 0x5730_0101;
        let mut item = crate::xml::blank_item(1);
        item.item_id = Uuid::from_u128(0x5730_0102);
        item.inv_type = crate::region_start::INV_TYPE_LSL;
        root.items.push(item);
        let linkset = LinksetUpdateFlags::from_parts(&root, &[]);
        let update = StoredPrimUpdate::from_rez(&root, &linkset, root.local_id, false);
        let mut next = 20u32;
        let scene = StoredScene::admit(
            Arc::new(Vec::new()),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        scene.insert_runtime(root, update, FULL_UPDATE, false);

        // The root itself: the root is the part.
        let (part, live_root, found) = scene
            .live_item(Uuid::from_u128(0x5730_0101), Uuid::from_u128(0x5730_0102))
            .expect("the rezzed part and its item are live");
        assert_eq!(part.uuid, Uuid::from_u128(0x5730_0101));
        assert_eq!(found.item_id, Uuid::from_u128(0x5730_0102));
        assert_eq!(live_root.map(|root| root.uuid), Some(part.uuid));

        // A child part resolves its root through the live layers.
        let mut child = case_part([130.0, 128.0, 26.0], [0.0, 0.0, 0.0, 1.0], 0);
        child.uuid = Uuid::from_u128(0x5730_0103);
        child.local_id = 0x5730_0103;
        child.parent_id = 0x5730_0101;
        let mut child_item = crate::xml::blank_item(1);
        child_item.item_id = Uuid::from_u128(0x5730_0104);
        child_item.inv_type = crate::region_start::INV_TYPE_LSL;
        child.items.push(child_item);
        let child_linkset = LinksetUpdateFlags::from_parts(&child, &[]);
        let child_update =
            StoredPrimUpdate::from_rez(&child, &child_linkset, child.local_id, false);
        scene.insert_runtime(child, child_update, FULL_UPDATE, false);
        let (part, live_root, found) = scene
            .live_item(Uuid::from_u128(0x5730_0103), Uuid::from_u128(0x5730_0104))
            .expect("the rezzed child and its item are live");
        assert_eq!(part.uuid, Uuid::from_u128(0x5730_0103));
        assert_eq!(found.item_id, Uuid::from_u128(0x5730_0104));
        assert_eq!(
            live_root.map(|root| root.uuid),
            Some(Uuid::from_u128(0x5730_0101)),
            "the child's root comes from the live layer"
        );

        // A child whose root no layer holds: the part and the item still
        // answer, the root answers `None` — the gate then drives the session
        // with the nil host, as the pin's rootless group refuses.
        let mut rootless = case_part([132.0, 128.0, 26.0], [0.0, 0.0, 0.0, 1.0], 0);
        rootless.uuid = Uuid::from_u128(0x5730_0105);
        rootless.local_id = 0x5730_0105;
        rootless.parent_id = 0x5730_01FF;
        let mut rootless_item = crate::xml::blank_item(1);
        rootless_item.item_id = Uuid::from_u128(0x5730_0106);
        rootless.items.push(rootless_item);
        let rootless_linkset = LinksetUpdateFlags::from_parts(&rootless, &[]);
        let rootless_update =
            StoredPrimUpdate::from_rez(&rootless, &rootless_linkset, rootless.local_id, false);
        scene.insert_runtime(rootless, rootless_update, FULL_UPDATE, false);
        let (_, live_root, _) = scene
            .live_item(Uuid::from_u128(0x5730_0105), Uuid::from_u128(0x5730_0106))
            .expect("the rootless child answers its own part");
        assert_eq!(live_root, None, "no layer holds the root");

        // A part no layer holds, and an item the held part no longer carries.
        assert!(
            scene
                .live_item(Uuid::from_u128(0x5730_01FF), Uuid::from_u128(0x5730_0102))
                .is_none()
        );
        assert!(
            scene
                .live_item(Uuid::from_u128(0x5730_0101), Uuid::from_u128(0x5730_010F))
                .is_none()
        );
    }
}

#[cfg(test)]
mod link_runtime_tests {
    use super::*;

    /// A two-part group and a solo, admitted with sequential local ids from
    /// 10: the group owns 10 and 11, the solo owns 12.
    fn scene_with_linkset_and_solo() -> (StoredScene, u32, u32, u32) {
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(1);
        let mut child = crate::xml::blank_part();
        child.uuid = Uuid::from_u128(2);
        let mut solo = crate::xml::blank_part();
        solo.uuid = Uuid::from_u128(3);
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![
                ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![root, child],
                },
                ObjectGroup {
                    from_item_id: Uuid::from_u128(0xF1),
                    rez_parameter: Some("rez param".to_owned()),
                    parts: vec![solo],
                },
            ]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let solo_id = scene.groups[1].parts[0].local_id;
        (scene, root_id, child_id, solo_id)
    }

    /// A commit member from the live view: the part with its block and word,
    /// as the frame's commit path builds it from a plan.
    fn member(scene: &StoredScene, local_id: u32) -> LinkMember {
        let view = scene.view(local_id).expect("live view");
        LinkMember {
            part: (*view.part).clone(),
            update: Arc::clone(&view.update),
            flags: FULL_UPDATE,
        }
    }

    /// A commit member carrying live edits to the admitted part: what a frame
    /// commit holds once an update has landed on the part (Q71).
    fn live_member(
        scene: &StoredScene,
        local_id: u32,
        edit: impl FnOnce(&mut ObjectPart),
    ) -> LinkMember {
        let mut live = member(scene, local_id);
        edit(&mut live.part);
        live
    }

    /// The cap-scale figure Q506's review pass asked for: `link_parts`
    /// resolving a stored-only linkset at the `region.linkset-prims` cap —
    /// the steady state every persisted group is in, the runtime starting
    /// empty at region startup and only the rez and link commits filling it.
    /// Both `llLinkParticleSystem(LINK_SET, …)` and `llGetLinkSitFlags(LINK_SET)`
    /// delegate their selection to this one call; the positive row exercises
    /// the position check `GetLinkNumPart` tries first. Run it under the
    /// release profile, where the figure is honest:
    ///
    /// ```sh
    /// cargo test -p ferroan-scene --release the_cap_scale -- --ignored --nocapture
    /// ```
    ///
    /// It prints the elapsed times and asserts only the answers.
    #[test]
    #[ignore]
    fn the_cap_scale_stored_link_set_lookup_times() {
        const CAP: usize = 10_000;
        let parts: Vec<ObjectPart> = (0..CAP)
            .map(|index| {
                let mut part = crate::xml::blank_part();
                part.link_num = index as i32 + 1;
                part
            })
            .collect();
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts,
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root = scene.groups[0].parts[0].local_id;
        let start = std::time::Instant::now();
        let selected = scene.link_parts(root, StoredScene::LINK_SET);
        let link_set = start.elapsed();
        assert_eq!(selected.len(), CAP, "the link set is every prim");
        assert_eq!(selected[0], root, "the link order runs root first");
        let start = std::time::Instant::now();
        let one = scene.link_parts(root, 5_000);
        let positive = start.elapsed();
        assert_eq!(one.len(), 1, "the positive number selects one prim");
        println!("link_parts(LINK_SET) over {CAP} stored-only prims: {link_set:?}");
        println!("link_parts(5000)    over {CAP} stored-only prims: {positive:?}");
    }

    #[test]
    fn a_committed_linkset_shadows_its_admitted_groups() {
        let (scene, root_id, child_id, _) = scene_with_linkset_and_solo();
        assert_eq!(scene.live_prim_count(), 3);
        let meta = (Uuid::from_u128(0xB0), Some("rez param".to_owned()));
        let members = vec![member(&scene, root_id), member(&scene, child_id)];
        assert!(scene.commit_link(members, (meta.0, meta.1.clone())));

        // Every reader resolves through the runtime layer.
        let facts = scene.describe(child_id).expect("child facts");
        assert_eq!(facts.root_local_id, root_id);
        assert!(!facts.is_root);
        assert!(scene.describe(root_id).expect("root facts").is_root);
        assert_eq!(
            scene.group_local_ids(child_id).expect("child ids"),
            vec![root_id, child_id]
        );
        let live = scene.live_linkset(root_id).expect("live linkset");
        assert_eq!(live.root.local_id, root_id);
        assert_eq!(live.children.len(), 1);
        assert_eq!(live.children[0].local_id, child_id);

        // The snapshot merges the runtime order with the commit metadata, and
        // the metadata reads back for the root.
        let snapshot = scene.snapshot_group(root_id).expect("snapshot");
        assert_eq!(snapshot.parts.len(), 2);
        assert_eq!(snapshot.parts[0].local_id, root_id);
        assert_eq!(snapshot.parts[1].local_id, child_id);
        assert_eq!(snapshot.from_item_id, meta.0);
        assert_eq!(snapshot.rez_parameter.as_deref(), meta.1.as_deref());
        assert_eq!(scene.group_meta(root_id), meta);

        // The counts read the runtime set once: the shadowed admitted entries
        // do not double.
        assert_eq!(scene.live_prim_count(), 3);

        // A runtime linkset is not culled, as a rezzed group is not; the
        // untouched admitted group still culls.
        assert!(scene.cull_group_at(0).is_none());
        assert!(scene.cull_group_at(1).is_some());
    }

    #[test]
    fn a_committed_solo_leaves_its_linkset() {
        let (scene, root_id, child_id, _) = scene_with_linkset_and_solo();
        let members = vec![member(&scene, root_id), member(&scene, child_id)];
        assert!(scene.commit_link(members, (Uuid::nil(), None)));

        // Then take the child out: the delink commit makes it a solo carrying
        // the nil metadata a fresh C# group starts with.
        assert!(scene.commit_solo(member(&scene, child_id), (Uuid::nil(), None)));
        let facts = scene.describe(child_id).expect("child facts");
        assert!(facts.is_root);
        assert_eq!(facts.root_local_id, child_id);
        assert_eq!(
            scene.group_local_ids(child_id).expect("ids"),
            vec![child_id]
        );
        assert_eq!(scene.group_meta(child_id), (Uuid::nil(), None));

        // The old linkset keeps only its root, and the counts stay at three.
        let live = scene.live_linkset(root_id).expect("root live");
        assert!(live.children.is_empty());
        assert_eq!(scene.live_prim_count(), 3);
    }

    /// The backup's snapshot belongs to a group's own root: a committed
    /// runtime linkset member has none, as an admitted member has none, so a
    /// member id can never write its part out as a standalone prim (Q71).
    #[test]
    fn a_runtime_linkset_member_has_no_snapshot_of_its_own() {
        let (scene, root_id, child_id, solo_id) = scene_with_linkset_and_solo();
        assert!(scene.commit_link(
            vec![member(&scene, root_id), member(&scene, child_id)],
            (Uuid::nil(), None)
        ));

        let snapshot = scene.snapshot_group(root_id).expect("the root's snapshot");
        assert_eq!(snapshot.parts.len(), 2);
        // The member addresses the root's group, never a solo of its own.
        assert!(scene.snapshot_group(child_id).is_none());
        // The untouched solo still snapshots, as its admitted branch reads.
        let solo = scene.snapshot_group(solo_id).expect("the solo's snapshot");
        assert_eq!(solo.parts.len(), 1);
    }

    /// A rezzed part admitted nowhere: the runtime layer's own prim, carrying
    /// the uuid and local id a rez gives it, as [`Self::insert_runtime`] leaves
    /// it while no store row exists for it.
    fn rezzed_part(uuid: u128, local_id: u32) -> ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(uuid);
        part.local_id = local_id;
        part.group_position = [128.0, 128.0, 25.0];
        part.shape.pcode = 9;
        part.shape.scale = [0.5, 0.5, 0.5];
        part
    }

    /// The link commit member a rez and a link leave behind for a rezzed part:
    /// the part with the update its own rez wrote.
    fn rezzed_member(part: &ObjectPart) -> LinkMember {
        let linkset = LinksetUpdateFlags::from_parts(part, &[]);
        LinkMember {
            update: Arc::new(StoredPrimUpdate::from_rez(
                part,
                &linkset,
                part.local_id,
                false,
            )),
            part: part.clone(),
            flags: FULL_UPDATE,
        }
    }

    /// A rezzed part lives only in the runtime layer, so [`Self::root_of_uuid`]
    /// answers it there: a link child gives its group's root, as the stored map
    /// gives it through [`Self::describe`], a solo gives its own id, and a child
    /// delinked out of the set gives its own id again (Q707).
    ///
    /// This is the helper's own witness for the runtime branch, the level the
    /// fix was made at, and the branch six production readers share: the
    /// autoreturn sitter set, the three removal stand-up walks, the properties
    /// family's root and the pay-price lookup. Two of those readers are carried
    /// end to end at the frame — the sitter set by
    /// `a_sitter_on_a_session_linkset_child_keeps_the_group` and the stand-up by
    /// `a_removal_under_a_session_linkset_child_stands_its_sitter_up`.
    #[test]
    fn a_runtime_link_child_answers_its_group_root() {
        let mut next = 20u32;
        let scene = StoredScene::admit(
            Arc::new(Vec::new()),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let (root, child, solo) = (
            rezzed_part(0x7070_0001, 20),
            rezzed_part(0x7070_0002, 21),
            rezzed_part(0x7070_0003, 22),
        );
        assert!(scene.commit_link(
            vec![rezzed_member(&root), rezzed_member(&child)],
            (Uuid::nil(), None)
        ));
        scene.insert_runtime(
            solo.clone(),
            StoredPrimUpdate::from_rez(
                &solo,
                &LinksetUpdateFlags::from_parts(&solo, &[]),
                solo.local_id,
                false,
            ),
            FULL_UPDATE,
            false,
        );

        // The premise of the runtime branch: not one of the three uuids is in
        // the store's map, whose only insert is the load.
        for part in [&root, &child, &solo] {
            assert!(
                !scene.by_uuid.contains_key(&part.uuid),
                "the rezzed part {} is runtime-only",
                part.local_id
            );
        }

        assert_eq!(scene.root_of_uuid(root.uuid), Some(20));
        assert_eq!(
            scene.root_of_uuid(child.uuid),
            Some(20),
            "a rezzed link child answers its group's root"
        );
        assert_eq!(
            scene.describe(21).map(|facts| facts.root_local_id),
            Some(20),
            "and the runtime layer's own describe walks link_of the same way"
        );
        assert_eq!(
            scene.root_of_uuid(solo.uuid),
            Some(22),
            "a runtime solo with no link_of entry answers its own id"
        );
        assert_eq!(scene.root_of_uuid(Uuid::from_u128(9)), None);

        // The delink takes the child out of the set, and it answers its own id
        // again — the reading [`Self::return_candidates`] takes for a runtime
        // part with no `link_of` entry.
        assert!(scene.commit_solo(rezzed_member(&child), (Uuid::nil(), None)));
        assert_eq!(scene.root_of_uuid(child.uuid), Some(21));
        assert_eq!(scene.root_of_uuid(root.uuid), Some(20));
        assert_eq!(scene.group_local_ids(20), Some(vec![20]));
    }

    #[test]
    fn a_link_commit_splits_a_linkset_it_no_longer_holds() {
        let (scene, root_id, child_id, solo_id) = scene_with_linkset_and_solo();
        let members = vec![
            member(&scene, root_id),
            member(&scene, child_id),
            member(&scene, solo_id),
        ];
        assert!(scene.commit_link(members, (Uuid::nil(), None)));
        assert_eq!(scene.live_prim_count(), 3);

        // The delink re-link commits the remainder whose old root is not in
        // the list: the commit dissolves the old structure and the root stays
        // behind as a solo (Q71).
        assert!(scene.commit_link(
            vec![member(&scene, child_id), member(&scene, solo_id)],
            (Uuid::nil(), None)
        ));
        let live = scene.live_linkset(child_id).expect("remainder live");
        assert_eq!(live.root.local_id, child_id);
        assert_eq!(live.children.len(), 1);
        assert_eq!(live.children[0].local_id, solo_id);
        let facts = scene.describe(root_id).expect("left-behind root");
        assert!(facts.is_root);
        assert_eq!(scene.live_prim_count(), 3);

        // The affected-group commit then takes the left-behind root as a solo
        // carrying the group's metadata.
        let meta = (Uuid::from_u128(0xC0), None);
        assert!(scene.commit_solo(member(&scene, root_id), (meta.0, meta.1.clone())));
        assert_eq!(scene.group_meta(root_id), meta);
        assert_eq!(scene.live_prim_count(), 3);
    }

    /// The look-at arm is transient runtime state keyed by the root's local
    /// id, and local ids come from one region-wide allocator, so an arm must
    /// not outlive the root that holds it: the next root the allocator hands
    /// that id would inherit the previous one's active flag, target, strength
    /// and damping, and the map would grow by one entry per armed-then-removed
    /// root with no bound of its own. Every path that drops a root's runtime
    /// state retires the entry beside `anims` and `sound_radius`, and this
    /// drives three of them — the removal, the solo commit and the linkset
    /// commit — reading the arm back through the reader the replay uses.
    #[test]
    fn a_leaving_root_retires_its_look_at_arm() {
        // The removal: an armed root leaves and answers the defaults.
        let (scene, root_id, child_id, _solo_id) = scene_with_linkset_and_solo();
        scene.arm_look_at(root_id, [1.0, 0.0, 0.0, 0.0], 1.5, 0.25);
        assert!(scene.look_at_arm(root_id).active, "the arm did not take");
        assert!(scene.remove_group(root_id));
        let arm = scene.look_at_arm(root_id);
        assert!(!arm.active, "the removed root's arm is still active");
        // The four fields the pin's own initializers carry: the identity
        // target, zero strength and damping, the inactive flag.
        assert_eq!(
            arm,
            LookAtArm::default(),
            "the removed root left its arm fields behind"
        );
        // A child never carries one: only the root is armed (3339-3343).
        assert!(!scene.look_at_arm(child_id).active);

        // The solo commit retires it beside the other runtime state.
        let (scene, root_id, _child_id, _solo_id) = scene_with_linkset_and_solo();
        scene.arm_look_at(root_id, [0.0, 1.0, 0.0, 0.0], 2.0, 0.5);
        assert!(
            scene.commit_solo(member(&scene, root_id), (Uuid::nil(), None)),
            "the solo commit refused"
        );
        assert!(
            !scene.look_at_arm(root_id).active,
            "the solo commit left the arm behind"
        );

        // The linkset commit does too, for every member id it re-admits.
        let (scene, root_id, child_id, _solo_id) = scene_with_linkset_and_solo();
        scene.arm_look_at(root_id, [0.0, 0.0, 1.0, 0.0], 3.0, 0.75);
        assert!(
            scene.commit_link(
                vec![member(&scene, root_id), member(&scene, child_id)],
                (Uuid::nil(), None)
            ),
            "the linkset commit refused"
        );
        assert!(
            !scene.look_at_arm(root_id).active,
            "the linkset commit left the arm behind"
        );

        // The runtime root that commit leaves retires it again at the removal,
        // through the path a live root takes: the arm the commit's own root
        // keeps is the one the removal drops.
        scene.arm_look_at(root_id, [1.0, 0.0, 0.0, 0.0], 4.0, 1.0);
        assert!(scene.look_at_arm(root_id).active, "the re-arm did not take");
        assert!(scene.remove_group(root_id));
        assert_eq!(
            scene.look_at_arm(root_id),
            LookAtArm::default(),
            "the runtime root's removal left the arm behind"
        );
    }

    /// The point byte a seated runtime root carries, and the lift that clears
    /// it. `AttachmentPoint`'s setter writes `IsAttachment` and `Shape.State`
    /// together (`SceneObjectGroup.cs` 453–457), and `attachment_point` reads
    /// that byte back as `ParentGroup.AttachmentPoint` — the terse block's byte
    /// 4 — for a member as well as for its root. The attach's other field writes
    /// are P2.13c's (`AttachToAgent` 1144–1150) and `LastAttachPoint` is the
    /// detach's save (863), so this test asserts those two do not move either.
    #[test]
    fn seating_a_runtime_root_writes_the_point_byte_and_lifting_it_clears_it() {
        let (scene, root_id, child_id, _solo_id) = scene_with_linkset_and_solo();
        assert_eq!(scene.attachment_point(root_id), 0);
        assert!(scene.commit_link(
            vec![member(&scene, root_id), member(&scene, child_id)],
            (Uuid::nil(), None)
        ));

        scene.set_attachment(root_id, 4);
        let root = scene.view(root_id).expect("root").part;
        assert_eq!(root.shape.state, 4, "the setter's one-byte write");
        assert_eq!(scene.attachment_point(root_id), 4);
        assert_eq!(
            scene.attachment_point(child_id),
            4,
            "a member reads its root's byte"
        );
        assert_eq!(
            root.shape.last_attach_point, 0,
            "the detach saves it (863), the attach does not"
        );
        assert_eq!(
            root.attached_pos,
            [0.0, 0.0, 0.0],
            "AttachToAgent writes it (1147), which is P2.13c's"
        );

        scene.clear_attachment(root_id);
        assert!(!scene.is_attachment(root_id));
        assert!(!scene.is_attachment(child_id));
        assert_eq!(scene.attachment_point(root_id), 0);
        assert_eq!(scene.attachment_point(child_id), 0);
        assert_eq!(
            scene.view(root_id).expect("root").part.shape.state,
            0,
            "the lift undoes the byte the setter wrote"
        );
    }

    /// The writer's full update carries the cached block, so the seat and the
    /// lift must rebuild it with the live fact (Q571a, the review's second
    /// finding). The pin schedules a group update right after the seat
    /// (`AttachmentsModule.cs` 1175) and its full update reads the live part
    /// whose `Shape.State` 1146 just wrote; Ferroan's full update reads the
    /// cache, so `set_attachment` and `clear_attachment` revise it. Driven
    /// through the real dequeue — the block `ViewerUpdate::Full` carries —
    /// because a seat that revises nothing leaves the pre-seat state byte in
    /// the block the next full update sends, and the seated leg here reads 0
    /// instead of 4.
    #[test]
    fn seating_rebuilds_the_block_the_full_update_sends() {
        use crate::client_flags::{PermissionMode, ViewerPermissions};
        use crate::terse::{AvatarBoard, ViewerFeed, ViewerUpdate};

        let (scene, root_id, child_id, _solo_id) = scene_with_linkset_and_solo();
        assert!(scene.commit_link(
            vec![member(&scene, root_id), member(&scene, child_id)],
            (Uuid::nil(), None)
        ));
        let scene = Arc::new(scene);
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&scene));
        feed.set_viewer(Uuid::from_u128(7));
        feed.publish_pose([0.0, 0.0, 0.0], 16.0);
        let viewer = ViewerPermissions {
            agent: Uuid::from_u128(0x999),
            is_god: false,
            mode: PermissionMode::Enforce,
            friend_grant_from: None,
            membership: None,
        };

        // Control: the block the commit left carries the admitted state byte.
        feed.begin_update_pass();
        feed.offer_full(4, root_id);
        let Some(ViewerUpdate::Full { update, .. }) = feed.take_update() else {
            panic!("the root's full update is missing");
        };
        assert_eq!(
            update
                .as_ref()
                .as_ref()
                .expect("update")
                .block_for(viewer)
                .state,
            0,
            "the unseated block carries the world prim's byte"
        );

        // Seated: the byte the writer sends is the seated point.
        scene.set_attachment(root_id, 4);
        feed.begin_update_pass();
        feed.offer_full(4, root_id);
        let Some(ViewerUpdate::Full { update, .. }) = feed.take_update() else {
            panic!("the root's full update is missing");
        };
        assert_eq!(
            update
                .as_ref()
                .as_ref()
                .expect("update")
                .block_for(viewer)
                .state,
            4,
            "the writer's block follows the seat"
        );

        // Lifted: the world prim's byte is back.
        scene.clear_attachment(root_id);
        feed.begin_update_pass();
        feed.offer_full(4, root_id);
        let Some(ViewerUpdate::Full { update, .. }) = feed.take_update() else {
            panic!("the root's full update is missing");
        };
        assert_eq!(
            update
                .as_ref()
                .as_ref()
                .expect("update")
                .block_for(viewer)
                .state,
            0,
            "the lift restores the world prim's byte"
        );
    }

    /// The same rebuild on an admitted root, whose stored byte is immutable:
    /// the block must carry the registry's seated point, not the stored zero,
    /// because at the pin both halves read `Shape.State`, which the setter
    /// wrote on a mutable part (`SceneObjectGroup.cs` 453–457). The runtime
    /// writer test above cannot see this — a runtime root's byte is rewritten
    /// in place by `set_attachment` — while an admitted root's block is
    /// revised from the stored snapshot, so without the registry read the
    /// seated leg here sends the stored 0 while the terse block already sends
    /// the registry's 4 (Q571a, the review's second finding).
    #[test]
    fn seating_an_admitted_root_rebuilds_the_block_with_the_seated_point() {
        use crate::client_flags::{PermissionMode, ViewerPermissions};
        use crate::terse::{AvatarBoard, ViewerFeed, ViewerUpdate};

        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(57);
        root.shape.pcode = 9;
        root.shape.state = 0;
        let mut next = 10u32;
        let scene = Arc::new(StoredScene::admit(
            Arc::new(vec![ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        ));
        let root_id = scene.groups[0].parts[0].local_id;
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&scene));
        feed.set_viewer(Uuid::from_u128(7));
        feed.publish_pose([0.0, 0.0, 0.0], 16.0);
        let viewer = ViewerPermissions {
            agent: Uuid::from_u128(0x999),
            is_god: false,
            mode: PermissionMode::Enforce,
            friend_grant_from: None,
            membership: None,
        };

        // Control: the admitted block carries the stored zero byte.
        feed.begin_update_pass();
        feed.offer_full(4, root_id);
        let Some(ViewerUpdate::Full { update, .. }) = feed.take_update() else {
            panic!("the root's full update is missing");
        };
        assert_eq!(
            update
                .as_ref()
                .as_ref()
                .expect("update")
                .block_for(viewer)
                .state,
            0,
            "the unseated block carries the stored byte"
        );

        // Seated: the byte the writer sends is the registry's seated point,
        // over the stored zero the admitted half can never write.
        scene.set_attachment(root_id, 4);
        feed.begin_update_pass();
        feed.offer_full(4, root_id);
        let Some(ViewerUpdate::Full { update, .. }) = feed.take_update() else {
            panic!("the root's full update is missing");
        };
        assert_eq!(
            update
                .as_ref()
                .as_ref()
                .expect("update")
                .block_for(viewer)
                .state,
            4,
            "the writer's block follows the seat on an admitted root"
        );

        // Lifted: the stored byte is back.
        scene.clear_attachment(root_id);
        feed.begin_update_pass();
        feed.offer_full(4, root_id);
        let Some(ViewerUpdate::Full { update, .. }) = feed.take_update() else {
            panic!("the root's full update is missing");
        };
        assert_eq!(
            update
                .as_ref()
                .as_ref()
                .expect("update")
                .block_for(viewer)
                .state,
            0,
            "the lift restores the stored byte"
        );
    }

    /// The runtime branch of `describe` reads the same registry the admitted
    /// branch does (Q571a). A group seated once it is a runtime prim reports
    /// `IsAttachment` through the facts the deletor refusal and the backup
    /// suppression read, and a member reports its root's.
    #[test]
    fn the_runtime_branch_of_describe_reports_an_injected_attachment() {
        let (scene, root_id, child_id, _solo_id) = scene_with_linkset_and_solo();
        assert!(!scene.describe(root_id).expect("admitted facts").attachment);
        assert!(scene.commit_link(
            vec![member(&scene, root_id), member(&scene, child_id)],
            (Uuid::nil(), None)
        ));
        assert!(!scene.describe(root_id).expect("runtime facts").attachment);
        scene.set_attachment(root_id, 4);
        assert!(scene.is_attachment(root_id));
        assert!(
            scene.is_attachment(child_id),
            "a member resolves to its root"
        );
        assert!(scene.describe(root_id).expect("runtime facts").attachment);
        assert!(
            scene.describe(child_id).expect("member facts").attachment,
            "a member reports its root's flag"
        );
        scene.clear_attachment(root_id);
        assert!(!scene.describe(root_id).expect("runtime facts").attachment);
    }

    #[test]
    fn removing_a_runtime_linkset_drops_every_member() {
        let (scene, root_id, child_id, solo_id) = scene_with_linkset_and_solo();
        let members = vec![member(&scene, root_id), member(&scene, child_id)];
        assert!(scene.commit_link(members, (Uuid::nil(), None)));

        // A member id alone is not a root: the removal refuses.
        assert!(!scene.remove_group(child_id));
        // The root leaves the whole runtime linkset, and its admitted-origin
        // members hide with it so the startup entries do not resurface.
        assert!(scene.remove_group(root_id));
        assert!(scene.view(root_id).is_none());
        assert!(scene.view(child_id).is_none());
        // The untouched admitted solo stays.
        assert!(scene.view(solo_id).is_some());
        assert_eq!(scene.live_prim_count(), 1);
    }

    /// The runtime branch retires the mark too, and with it the point byte the
    /// setter wrote into the root's `Shape.State` (Q571a). A seated runtime root
    /// that leaves the region must not leave an `IsAttachment` entry behind for
    /// the next group handed that local id: the ids come from one region-wide
    /// allocator (`frame.rs` `LocalIds`), and the readers — `is_attachment`,
    /// `attachment_check_full`, `describe` and the terse block's byte 4 — all
    /// read that one map.
    #[test]
    fn removing_a_seated_runtime_root_leaves_no_attachment_mark() {
        let (scene, root_id, child_id, solo_id) = scene_with_linkset_and_solo();
        assert!(scene.commit_link(
            vec![member(&scene, root_id), member(&scene, child_id)],
            (Uuid::nil(), None)
        ));
        scene.set_attachment(root_id, 4);
        assert!(scene.is_attachment(root_id));
        assert!(scene.is_attachment(child_id), "a member reads its root");

        assert!(scene.remove_group(root_id));

        assert!(
            !scene.is_attachment(root_id),
            "the runtime branch retires the mark with the part"
        );
        assert!(
            !scene.is_attachment(child_id),
            "a member resolves to its root, and the root holds nothing"
        );
        assert!(
            !scene.is_attachment(solo_id),
            "the untouched solo never held a mark"
        );
    }

    #[test]
    fn a_malformed_link_commit_changes_nothing() {
        let (scene, root_id, child_id, solo_id) = scene_with_linkset_and_solo();

        // A single member is not a linkset.
        assert!(!scene.commit_link(vec![member(&scene, root_id)], (Uuid::nil(), None)));
        // A hidden member refuses the whole commit: the removed solo is hidden.
        let blocked = vec![member(&scene, root_id), member(&scene, solo_id)];
        assert!(scene.remove_group(solo_id));
        assert!(!scene.commit_link(blocked, (Uuid::nil(), None)));
        // The refused commits left the admitted groups alone.
        let live = scene.live_linkset(root_id).expect("root live");
        assert_eq!(live.children.len(), 1);
        assert_eq!(live.children[0].local_id, child_id);
        assert_eq!(scene.live_prim_count(), 2);
    }

    /// A committed runtime member or solo answers the speaker lookup with its
    /// live state — the root-turned position against the live root, the live
    /// name and the live owner — not the stale admitted part (Q71).
    #[test]
    fn a_speaker_reads_the_committed_runtime_state() {
        let (scene, root_id, child_id, solo_id) = scene_with_linkset_and_solo();

        // Live values differ from the admitted blanks at every field the
        // tuple reads. The member's own group position is a value its answer
        // must never use: the member resolves against the linkset root.
        let live_root = live_member(&scene, root_id, |part| {
            part.group_position = [70.0, 70.0, 42.0];
            // 180° about z turns the member's [1, 0, 0] offset to [-1, 0, 0]
            // exactly in f32.
            part.rotation = [0.0, 0.0, 1.0, 0.0];
            part.name = "live root".to_owned();
            part.owner_id = Uuid::from_u128(77);
        });
        let live_child = live_member(&scene, child_id, |part| {
            part.group_position = [900.0, 900.0, 900.0];
            part.offset = [1.0, 0.0, 0.0];
            part.name = "live child".to_owned();
            part.owner_id = Uuid::from_u128(88);
        });
        let live_solo = live_member(&scene, solo_id, |part| {
            part.group_position = [80.0, 80.0, 43.0];
            part.name = "live solo".to_owned();
            part.owner_id = Uuid::from_u128(99);
        });
        assert!(scene.commit_link(vec![live_root, live_child], (Uuid::nil(), None)));
        assert!(scene.commit_solo(live_solo, (Uuid::nil(), None)));

        // The member: the live root's group position plus the root-turned
        // offset — never its own [900, 900, 900], never the unturned
        // [71, 70, 42], and the live name and owner.
        let (position, name, owner) = scene.speaker(Uuid::from_u128(2)).expect("child speaker");
        assert_eq!(position, [69.0, 70.0, 42.0]);
        assert_eq!(name, "live child");
        assert_eq!(owner, Uuid::from_u128(88));
        // The root: its own live group position, name and owner.
        let (position, name, owner) = scene.speaker(Uuid::from_u128(1)).expect("root speaker");
        assert_eq!(position, [70.0, 70.0, 42.0]);
        assert_eq!(name, "live root");
        assert_eq!(owner, Uuid::from_u128(77));
        // The solo: its own live values, where the admitted part is blank.
        let (position, name, owner) = scene.speaker(Uuid::from_u128(3)).expect("solo speaker");
        assert_eq!(position, [80.0, 80.0, 43.0]);
        assert_eq!(name, "live solo");
        assert_eq!(owner, Uuid::from_u128(99));
    }

    /// A part only the runtime layer holds — one rezzed in this session, with
    /// a fresh `ResetIDs` uuid the stored map never saw and `insert_runtime`
    /// never registers — answers the speaker lookup with its live state
    /// (Q450b). The rez worker's first rezzed script says ride
    /// `object_say` → this lookup, and the stored map alone answered `None`
    /// for such a part, so no say of a fresh rez ever built a packet.
    #[test]
    fn a_speaker_reads_a_part_only_the_runtime_layer_holds() {
        let mut rezzed = crate::xml::blank_part();
        rezzed.uuid = Uuid::from_u128(0x5730_0201);
        rezzed.local_id = 0x5730_0201;
        rezzed.group_position = [128.0, 128.0, 26.0];
        rezzed.name = "fresh rez".to_owned();
        rezzed.owner_id = Uuid::from_u128(77);
        let mut next = 30u32;
        let scene = StoredScene::admit(
            Arc::new(Vec::new()),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let linkset = LinksetUpdateFlags::from_parts(&rezzed, &[]);
        let update = StoredPrimUpdate::from_rez(&rezzed, &linkset, rezzed.local_id, false);
        scene.insert_runtime(rezzed, update, FULL_UPDATE, false);

        // The runtime-only part answers with its live group position, name
        // and owner — the values the say packet carries.
        let (position, name, owner) = scene
            .speaker(Uuid::from_u128(0x5730_0201))
            .expect("the rezzed part speaks");
        assert_eq!(position, [128.0, 128.0, 26.0]);
        assert_eq!(name, "fresh rez");
        assert_eq!(owner, Uuid::from_u128(77));

        // A uuid no layer holds still answers `None`.
        assert!(scene.speaker(Uuid::from_u128(0x5730_02FF)).is_none());
    }

    /// A hidden stored part's say reaches nobody even after the resolution
    /// widened (Q450b): the stored layer of [`Self::local_of_uuid`] carries
    /// the same `hidden` check the speaker lookup carried before it, so a
    /// removed part answers `None` exactly as it did — the widening to the
    /// runtime set changed nothing about it, and a removed group's runtime
    /// members leave `runtime.parts` with the removal, so no layer resolves
    /// a removed part after it either.
    #[test]
    fn a_hidden_stored_part_speaks_to_nobody() {
        let (scene, _root_id, _child_id, solo_id) = scene_with_linkset_and_solo();

        // The solo speaks before its removal: the admitted part is what the
        // stored layer holds, and the region start's says rode it.
        assert!(
            scene.speaker(Uuid::from_u128(3)).is_some(),
            "the admitted solo speaks before its removal"
        );
        assert!(scene.remove_group(solo_id), "the solo's group is removed");

        // The hidden part answers `None`: its uuid still resolves through
        // the stored map, and the hidden check refuses it — the same answer
        // the pre-Q450b lookup gave for it.
        assert!(
            scene.speaker(Uuid::from_u128(3)).is_none(),
            "the hidden solo speaks to nobody"
        );

        // The rest of the scene is untouched by the removal.
        assert!(
            scene.speaker(Uuid::from_u128(1)).is_some(),
            "the root speaks"
        );
        assert!(
            scene.speaker(Uuid::from_u128(2)).is_some(),
            "the child speaks"
        );
    }
}

#[cfg(test)]
mod animation_tests {
    use super::*;
    use crate::PhysicsScaleLimits;

    fn anim(id: u128, name: &str) -> ObjectAnimation {
        ObjectAnimation {
            id: Uuid::from_u128(id),
            name: name.to_owned(),
            sequence: 0,
        }
    }

    /// One admitted part carrying the given stored animation list, as the
    /// load leaves it (`DeSerializeAnimations` inserts in blob order).
    fn scene_with_animations(animations: Option<Vec<ObjectAnimation>>) -> (StoredScene, u32) {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(1);
        part.animations = animations;
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        (scene, root_id)
    }

    fn names(scene: &StoredScene, local_id: u32) -> Option<Vec<String>> {
        scene.object_animation_names(local_id)
    }

    fn id_names(entries: Option<&Vec<ObjectAnimation>>) -> Vec<(u128, String)> {
        entries
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| (entry.id.as_u128(), entry.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    // ── The set itself: the .NET Dictionary's enumeration order ────────────

    #[test]
    fn entries_keep_insertion_order() {
        let mut set = AnimationSet::from_entries(&[anim(1, "a"), anim(2, "b"), anim(3, "c")]);
        assert!(set.add(anim(4, "d")));
        let live: Vec<&str> = set.entries().map(|entry| entry.name.as_str()).collect();
        assert_eq!(live, ["a", "b", "c", "d"]);
    }

    #[test]
    fn a_deleted_slot_is_reused_most_recently_freed_first() {
        let mut set = AnimationSet::from_entries(&[anim(1, "a"), anim(2, "b"), anim(3, "c")]);
        // The probe in docs/found/Q477.md: a deleted slot is skipped by the
        // enumeration and reused by the next insert, most recently freed
        // first — a plain Vec would append where the pin reuses.
        assert!(set.remove(Uuid::from_u128(2)));
        assert!(set.add(anim(4, "d")));
        let live: Vec<&str> = set.entries().map(|entry| entry.name.as_str()).collect();
        assert_eq!(live, ["a", "d", "c"]);
        assert!(set.remove(Uuid::from_u128(1)));
        assert!(set.add(anim(5, "e")));
        let live: Vec<&str> = set.entries().map(|entry| entry.name.as_str()).collect();
        assert_eq!(live, ["e", "d", "c"]);
    }

    #[test]
    fn an_emptied_set_reuses_its_slots_in_reverse_of_insertion_order() {
        let mut set = AnimationSet::from_entries(&[anim(1, "a"), anim(2, "b"), anim(3, "c")]);
        // The pin's `Dictionary` keeps its freed slots across an emptying and
        // the next inserts take them most recently freed first, so two starts
        // after a full stop enumerate in reverse of the order they were
        // started. The committed probe measures both histories this case
        // rests on: `tools/object-animation-oracle`'s "dictionary slot model:
        // emptied and restarted" section runs this shape — insert three,
        // remove all three, start two — and the two-entry variant — insert
        // two, remove both, restart both — printing Count and Capacity
        // beside the emptying; docs/found/Q477.md quotes the measured
        // transcript, which answers [e,d] and [y,x] where a fresh dictionary
        // with no history answers [x,y]. A `remove` that cleared `slots` and
        // `free` once the last live slot went would answer the insertion pair
        // here and leave every other test, both recordings and the committed
        // probe histories passing, because nothing else in the tree starts
        // after an emptying.
        assert!(set.remove(Uuid::from_u128(1)));
        assert!(set.remove(Uuid::from_u128(2)));
        assert!(set.remove(Uuid::from_u128(3)));
        assert!(set.plays_nothing());
        assert!(set.add(anim(4, "d")));
        assert!(set.add(anim(5, "e")));
        // The free list is [0, 1, 2] with its head at 2, so d takes slot 2 and
        // e slot 1, and the enumeration walks the slots in array order.
        let live: Vec<&str> = set.entries().map(|entry| entry.name.as_str()).collect();
        assert_eq!(live, ["e", "d"]);
    }

    #[test]
    fn a_duplicate_id_is_refused_and_changes_nothing() {
        let mut set = AnimationSet::from_entries(&[anim(1, "a")]);
        assert!(!set.add(anim(1, "renamed")));
        let live: Vec<&str> = set.entries().map(|entry| entry.name.as_str()).collect();
        assert_eq!(live, ["a"]);
        assert!(set.contains(Uuid::from_u128(1)));
    }

    #[test]
    fn find_name_takes_the_first_live_match_case_insensitively() {
        let mut set = AnimationSet::from_entries(&[anim(1, "Sit"), anim(2, "sit")]);
        assert_eq!(set.find_name("SIT"), Some(Uuid::from_u128(1)));
        assert!(set.remove(Uuid::from_u128(1)));
        // The deleted slot is skipped by the scan, as a deleted dictionary
        // entry is.
        assert_eq!(set.find_name("sIt"), Some(Uuid::from_u128(2)));
        assert_eq!(set.find_name("stand"), None);
    }

    // ── The stop key: the probed UUID.TryParse grammar ─────────────────────

    #[test]
    fn stop_key_follows_the_probed_try_parse_grammar() {
        let dashed = "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef";
        let simple = "3c59f7fe9dc847f98aafa9dd1fbc3bef";
        let want = Uuid::parse_str(dashed).expect("the fixture uuid");
        assert_eq!(parse_stop_key(dashed), Some(want));
        assert_eq!(parse_stop_key(simple), Some(want));
        assert_eq!(parse_stop_key(&dashed.to_uppercase()), Some(want));
        // Spaces trim, and only spaces: a tab, a newline and a non-breaking
        // space are not spaces to this parser (docs/found/Q477.md).
        assert_eq!(parse_stop_key(&format!("  {dashed}  ")), Some(want));
        assert_eq!(parse_stop_key(&format!("\t{dashed}")), None);
        assert_eq!(parse_stop_key(&format!("{dashed}\n")), None);
        assert_eq!(parse_stop_key(&format!("{dashed}\u{a0}")), None);
        // The styled forms the pin refuses.
        assert_eq!(parse_stop_key(&format!("{{{dashed}}}")), None);
        assert_eq!(parse_stop_key(&format!("urn:uuid:{dashed}")), None);
        // Lengths, an inner space, a misplaced dash and a non-hex digit.
        assert_eq!(parse_stop_key("3c59f7fe9dc847f98aafa9dd1fbc3be"), None);
        assert_eq!(parse_stop_key("3c59f7fe9dc847f98aafa9dd1fbc3befx"), None);
        assert_eq!(parse_stop_key("3c59f7fe 9dc8-47f9-8aaf-a9dd1fbc3bef"), None);
        assert_eq!(parse_stop_key("3c59f7fe-9dc8-47f98aaf-a9dd1fbc3bef"), None);
        assert_eq!(parse_stop_key("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3beg"), None);
        assert_eq!(parse_stop_key(""), None);
        assert_eq!(parse_stop_key("   "), None);
        // The nil id parses: `AddAnimation` refuses it, and the stop path
        // must tell a parse that succeeded from one that failed.
        assert_eq!(parse_stop_key(&"0".repeat(32)), Some(Uuid::nil()));
    }

    // ── The mutators: AddAnimation and RemoveAnimation(string) ─────────────

    #[test]
    fn start_materializes_the_order_onto_the_part() {
        let (scene, root_id) = scene_with_animations(None);
        // The null collection reads as the empty list, as the pin's
        // `m_host?.AnimationsNames` does.
        assert_eq!(names(&scene, root_id), Some(Vec::new()));
        assert!(scene.add_object_animation(root_id, Uuid::from_u128(0xA1), "walk"));
        assert!(scene.add_object_animation(root_id, Uuid::from_u128(0xA2), "sit"));
        assert_eq!(
            names(&scene, root_id),
            Some(vec!["walk".to_owned(), "sit".to_owned()])
        );
        // The part's own list carries the enumeration order, which is what
        // the packet and the backup read.
        let view = scene.view(root_id).expect("view");
        let live = id_names(view.part.animations.as_ref());
        assert_eq!(
            live,
            vec![(0xA1, "walk".to_owned()), (0xA2, "sit".to_owned())]
        );
        // The sequence numbers rise across the adds, as the pin's static
        // counter does (the counter is region-wide, so only the rise is
        // asserted, never the values).
        let sequences: Vec<i32> = view
            .part
            .animations
            .as_ref()
            .expect("materialized")
            .iter()
            .map(|entry| entry.sequence)
            .collect();
        assert!(sequences[0] < sequences[1], "{sequences:?}");
    }

    #[test]
    fn start_refuses_a_duplicate_id_and_leaves_the_list_alone() {
        let (scene, root_id) = scene_with_animations(Some(vec![anim(1, "walk")]));
        assert!(!scene.add_object_animation(root_id, Uuid::from_u128(1), "walk2"));
        assert_eq!(names(&scene, root_id), Some(vec!["walk".to_owned()]));
        // The refusal changed nothing: the admitted snapshot still holds the
        // seed, and no posed overlay was written.
        let &index = scene.by_local_id.get(&root_id).expect("index");
        assert_eq!(
            scene.parts[index].snapshot.animations,
            Some(vec![anim(1, "walk")])
        );
        assert!(!scene.runtime().posed.contains_key(&root_id));
    }

    #[test]
    fn start_refuses_a_nil_id_an_empty_name_a_gone_part() {
        let (scene, root_id) = scene_with_animations(None);
        assert!(!scene.add_object_animation(root_id, Uuid::nil(), "walk"));
        assert!(!scene.add_object_animation(root_id, Uuid::from_u128(1), ""));
        assert!(!scene.add_object_animation(root_id + 999, Uuid::from_u128(1), "walk"));
        assert_eq!(names(&scene, root_id), Some(Vec::new()));
        assert!(scene.object_animation_names(root_id + 999).is_none());
    }

    #[test]
    fn stop_by_name_folds_case_and_frees_the_slot() {
        let (scene, root_id) = scene_with_animations(Some(vec![anim(1, "Walk"), anim(2, "run")]));
        assert!(scene.remove_object_animation(root_id, "wALK"));
        assert_eq!(names(&scene, root_id), Some(vec!["run".to_owned()]));
        // The freed slot is reused: the next start lands where "Walk" was and
        // the order shows it — the case a plain Vec append fails.
        assert!(scene.add_object_animation(root_id, Uuid::from_u128(3), "sit"));
        assert_eq!(
            names(&scene, root_id),
            Some(vec!["sit".to_owned(), "run".to_owned()])
        );
    }

    #[test]
    fn stop_by_uuid_never_scans_names() {
        let (scene, root_id) = scene_with_animations(Some(vec![anim(1, "walk")]));
        // A key the part does not play answers false without the name scan:
        // the pin's `TryParse` success path skips the scan (6052-6064).
        assert!(!scene.remove_object_animation(root_id, "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef"));
        // The nil key never plays, and a parse that succeeded answers on its
        // own even though "walk" is playing.
        assert!(!scene.remove_object_animation(root_id, &"0".repeat(32)));
        // The played id stops by key, in either spelling.
        assert!(scene.remove_object_animation(root_id, &Uuid::from_u128(1).simple().to_string()));
        assert_eq!(names(&scene, root_id), Some(Vec::new()));
    }

    #[test]
    fn stop_of_a_part_that_plays_nothing_is_false() {
        let (scene, root_id) = scene_with_animations(None);
        assert!(!scene.remove_object_animation(root_id, "walk"));
        let (scene, root_id) = scene_with_animations(Some(vec![anim(1, "walk")]));
        // A null or whitespace argument, as `IsNullOrWhiteSpace` refuses.
        assert!(!scene.remove_object_animation(root_id, "  \t "));
        assert!(scene.remove_object_animation(root_id, "walk"));
        // Emptied: still false — the pin's `Animations.Count == 0` check —
        // and the emptied list materializes, as the pin's non-null empty
        // dictionary does (it still schedules, and still sends its
        // zero-count packet).
        assert!(!scene.remove_object_animation(root_id, "walk"));
        let view = scene.view(root_id).expect("view");
        assert_eq!(view.part.animations.as_deref(), Some(&[][..]));
    }

    #[test]
    fn a_removed_part_is_gone_and_an_in_transit_group_refuses() {
        let (scene, root_id) = scene_with_animations(Some(vec![anim(1, "walk")]));
        // `ParentGroup.inTransit` refuses both writes (6004, 6045).
        scene.transit().insert(root_id);
        assert!(!scene.add_object_animation(root_id, Uuid::from_u128(2), "sit"));
        assert!(!scene.remove_object_animation(root_id, "walk"));
        {
            scene.transit().remove(&root_id);
        }
        // The removed (hidden) part is the pin's deleted group: the read
        // answers the null host's none, the writes run nothing.
        scene
            .removed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(root_id);
        assert!(scene.object_animation_names(root_id).is_none());
        assert!(!scene.add_object_animation(root_id, Uuid::from_u128(2), "sit"));
        assert!(!scene.remove_object_animation(root_id, "walk"));
    }

    #[test]
    fn the_seed_is_the_stored_blob_and_a_stored_write_rides_the_overlay() {
        let seed = vec![anim(1, "walk"), anim(2, "run")];
        let (scene, root_id) = scene_with_animations(Some(seed.clone()));
        assert_eq!(
            names(&scene, root_id),
            Some(vec!["walk".to_owned(), "run".to_owned()])
        );
        assert!(scene.add_object_animation(root_id, Uuid::from_u128(3), "sit"));
        assert_eq!(
            names(&scene, root_id),
            Some(vec!["walk".to_owned(), "run".to_owned(), "sit".to_owned()])
        );
        // The posed overlay carries the write, as every stored edit's does.
        let view = scene.view(root_id).expect("view");
        assert_eq!(
            id_names(view.part.animations.as_ref()),
            vec![
                (1, "walk".to_owned()),
                (2, "run".to_owned()),
                (3, "sit".to_owned())
            ]
        );
        // The admitted snapshot stays the seed until the backup takes it.
        let &index = scene.by_local_id.get(&root_id).expect("index");
        assert_eq!(scene.parts[index].snapshot.animations, Some(seed));
    }

    #[test]
    fn a_runtime_write_lands_on_the_live_part() {
        let (scene, root_id) = scene_with_animations(None);
        // The rezzed part: the runtime layer holds it, as a frame rez does
        // (Q71), and the write materializes onto the live part.
        let view = scene.view(root_id).expect("view");
        let mut part = (*view.part).clone();
        part.animations = None;
        let update = Arc::clone(&view.update);
        scene.runtime().parts.insert(
            root_id,
            RuntimePrim {
                part,
                update,
                flags: FULL_UPDATE,
                selected: false,
            },
        );
        assert!(scene.add_object_animation(root_id, Uuid::from_u128(7), "hover"));
        // The guard is scoped: the read below goes through the scene's own
        // lock, and a second lock of the runtime mutex on this thread would
        // deadlock — the mutex is not reentrant.
        let live = {
            let runtime = scene.runtime();
            let live = runtime.parts.get(&root_id).expect("live");
            live.part
                .animations
                .as_deref()
                .map_or_else(Vec::new, |entries| {
                    entries
                        .iter()
                        .map(|entry| (entry.id.as_u128(), entry.name.clone()))
                        .collect()
                })
        };
        assert_eq!(live, vec![(7, "hover".to_owned())]);
        assert_eq!(names(&scene, root_id), Some(vec!["hover".to_owned()]));
        assert!(scene.remove_object_animation(root_id, "hover"));
        assert_eq!(names(&scene, root_id), Some(Vec::new()));
        // The overlay is retired with the part, as the text and sale maps
        // are: a group removal drops the entry beside the rest of the
        // runtime state (local ids come from one region-wide allocator).
        assert!(scene.remove_group(root_id));
        assert!(!scene.runtime().anims.contains_key(&root_id));
    }

    // ── The write/read invariant across stored edits ───────────────────────

    /// A second stored edit landing between a script's animation write and
    /// the next read parts nothing: the write materializes the enumeration
    /// order onto the resolved part and sets the overlay together under one
    /// lock (`commit_animations` is the only writer of the animations
    /// field), and every other writer of the resolved part clones it
    /// view-first — `view` is posed-first and `with_edits` layers only the
    /// text and sale overlays — so the materialized list rides through the
    /// edit and the readers still see it: the names read and the resolved
    /// part's own list, which is what the offered word takes. This landing
    /// between a write and a read is the invariant's demonstration; the
    /// overlay assertion beside it is the write's other half — a commit that
    /// set only the part and dropped the overlay fails here, where the
    /// list-level tests cannot see it.
    #[test]
    fn the_names_and_the_overlay_survive_a_second_stored_edit() {
        let (scene, root_id) = scene_with_animations(None);
        assert!(scene.add_object_animation(root_id, Uuid::from_u128(0xB1), "walk"));
        assert_eq!(names(&scene, root_id), Some(vec!["walk".to_owned()]));
        // The write's two halves: the overlay holds the set…
        assert!(scene.runtime().anims.contains_key(&root_id));
        // …and the resolved part carries the materialized order, which is
        // what the names read and the offered word both take.
        let view = scene.view(root_id).expect("view");
        assert_eq!(
            id_names(view.part.animations.as_ref()),
            vec![(0xB1, "walk".to_owned())]
        );

        // The second stored edit: an Extra appearance edit on the same part —
        // the write class that clones the resolved part and installs it as
        // posed, the class the invariant must survive.
        let edit = crate::prim_appearance::AppearanceEdit::Extra {
            local_id: root_id,
            kind: 0x20,
            in_use: true,
            data: vec![0; 16],
        };
        let effect = scene.apply_appearance(root_id, &edit);
        assert!(effect.stored, "the edit did not land: {effect:?}");

        // The write survived the edit: the names read still answers it, the
        // resolved part still carries it, and the overlay is still in place.
        assert_eq!(names(&scene, root_id), Some(vec!["walk".to_owned()]));
        let view = scene.view(root_id).expect("view");
        assert_eq!(
            id_names(view.part.animations.as_ref()),
            vec![(0xB1, "walk".to_owned())]
        );
        assert!(scene.runtime().anims.contains_key(&root_id));

        // The mutators still resolve the same set after the edit: a second
        // entry joins it and the first leaves it, names tracking both.
        assert!(scene.add_object_animation(root_id, Uuid::from_u128(0xB2), "sit"));
        assert_eq!(
            names(&scene, root_id),
            Some(vec!["walk".to_owned(), "sit".to_owned()])
        );
        assert!(scene.remove_object_animation(root_id, "walk"));
        assert_eq!(names(&scene, root_id), Some(vec!["sit".to_owned()]));
        let view = scene.view(root_id).expect("view");
        assert_eq!(
            id_names(view.part.animations.as_ref()),
            vec![(0xB2, "sit".to_owned())]
        );
    }
}
#[cfg(test)]
mod sound_tests {
    use super::*;

    /// A two-part group and a solo, admitted with local ids from 10: the group
    /// owns 10 and 11, the solo owns 12. The child sits four metres east of its
    /// root, so the two absolute positions differ and the root's uuid is the
    /// only `parentID` either answer can carry.
    fn admitted() -> (StoredScene, u32, u32, u32) {
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(1);
        root.owner_id = Uuid::from_u128(0xA1);
        root.group_position = [128.0, 128.0, 30.0];
        let mut child = crate::xml::blank_part();
        child.uuid = Uuid::from_u128(2);
        child.offset = [4.0, 0.0, 0.0];
        child.link_num = 2;
        let mut solo = crate::xml::blank_part();
        solo.uuid = Uuid::from_u128(3);
        solo.owner_id = Uuid::from_u128(0xB2);
        solo.group_position = [10.0, 20.0, 30.0];
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![
                ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![root, child],
                },
                ObjectGroup {
                    from_item_id: Uuid::from_u128(0xF1),
                    rez_parameter: Some("rez param".to_owned()),
                    parts: vec![solo],
                },
            ]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let solo_id = scene.groups[1].parts[0].local_id;
        (scene, root_id, child_id, solo_id)
    }

    /// `Scene.TryGetSceneObjectPart`'s seven sound reads, for a root, a child
    /// and a solo. The child's position is its root's turned offset and its
    /// `parentID` is the root's uuid, not its own; an unknown uuid answers
    /// nothing, which is the branch `TriggerSound` takes for an agent.
    #[test]
    fn sound_target_reads_the_part_and_its_root() {
        let (scene, root_id, child_id, solo_id) = admitted();
        let root = scene.sound_target(Uuid::from_u128(1)).expect("the root");
        assert_eq!(root.local_id, root_id);
        assert_eq!(root.uuid, Uuid::from_u128(1));
        assert_eq!(root.owner_id, Uuid::from_u128(0xA1));
        assert_eq!(
            root.parent_id,
            Uuid::from_u128(1),
            "a root is its own group"
        );
        assert_eq!(root.position, [128.0, 128.0, 30.0]);
        assert_eq!(root.sound_radius, 0.0, "every loader leaves it 0");
        assert!(!root.attachment);

        let child = scene.sound_target(Uuid::from_u128(2)).expect("the child");
        assert_eq!(child.local_id, child_id);
        assert_eq!(child.parent_id, Uuid::from_u128(1), "the root's uuid");
        assert_eq!(
            child.owner_id,
            Uuid::nil(),
            "a blank child part has no owner of its own"
        );
        assert_eq!(child.position, [132.0, 128.0, 30.0], "the turned offset");

        let solo = scene.sound_target(Uuid::from_u128(3)).expect("the solo");
        assert_eq!(solo.local_id, solo_id);
        assert_eq!(solo.owner_id, Uuid::from_u128(0xB2));
        assert_eq!(solo.parent_id, Uuid::from_u128(3));
        assert_eq!(solo.position, [10.0, 20.0, 30.0]);

        assert!(scene.sound_target(Uuid::from_u128(99)).is_none());
        assert!(scene.sound_target(Uuid::nil()).is_none());
    }

    /// `part.SoundRadius = value` on an admitted part, whose group is
    /// immutable: the radius lands in the overlay [`StoredScene::with_edits`]
    /// applies, and every sound read sees it. An unknown id and a removed group
    /// both refuse, as `TryGetSceneObjectPart` would not have found them.
    #[test]
    fn the_radius_overlay_is_applied_and_a_removed_group_refuses() {
        let (scene, root_id, child_id, _solo_id) = admitted();
        assert!(scene.set_sound_radius(root_id, 12.5));
        assert!(scene.set_sound_radius(child_id, 3.25));
        assert_eq!(
            scene
                .sound_target(Uuid::from_u128(1))
                .expect("the root")
                .sound_radius,
            12.5
        );
        assert_eq!(
            scene
                .sound_target(Uuid::from_u128(2))
                .expect("the child")
                .sound_radius,
            3.25,
            "the overlay is per part, not per group"
        );
        // The admitted snapshot itself is unchanged: the overlay is the only
        // writer, so a restore reads 0 again and no column carries it.
        assert_eq!(scene.groups[0].parts[0].sound_radius, 0.0);
        assert_eq!(scene.groups[0].parts[1].sound_radius, 0.0);
        // Overwriting the same part replaces the overlay rather than adding.
        assert!(scene.set_sound_radius(root_id, 40.0));
        assert_eq!(
            scene
                .sound_target(Uuid::from_u128(1))
                .expect("the root")
                .sound_radius,
            40.0
        );
        assert!(!scene.set_sound_radius(999, 1.0), "an unknown id");
        assert!(scene.remove_group(root_id));
        assert!(!scene.set_sound_radius(root_id, 1.0), "a removed group");
        assert!(scene.sound_target(Uuid::from_u128(1)).is_none());
        // The removal took the child's overlay with it, as it takes the name.
        assert!(scene.sound_target(Uuid::from_u128(2)).is_none());
    }

    /// A runtime part takes the radius in place, because its `ObjectPart` is
    /// mutable and there is no immutable group behind it. The admitted snapshot
    /// it shadows keeps its own 0.
    #[test]
    fn a_runtime_part_takes_the_radius_in_place() {
        let (scene, root_id, _child_id, _solo_id) = admitted();
        let part = scene.view(root_id).expect("the admitted root").part;
        let mut live = (*part).clone();
        live.group_position = [200.0, 100.0, 40.0];
        let update = StoredPrimUpdate::from_store(
            &live,
            &LinksetUpdateFlags::from_parts(&live, &[]),
            root_id,
            root_id,
            false,
            false,
        );
        scene.insert_runtime(live, update, FULL_UPDATE, false);
        assert!(scene.set_sound_radius(root_id, 7.5));
        let target = scene
            .sound_target(Uuid::from_u128(1))
            .expect("the runtime root");
        assert_eq!(target.sound_radius, 7.5);
        assert_eq!(target.position, [200.0, 100.0, 40.0]);
        assert_eq!(target.local_id, root_id);
        // The shadowed admitted entry is untouched, and so is the overlay,
        // which a runtime part never reads.
        assert_eq!(scene.groups[0].parts[0].sound_radius, 0.0);
    }
}

#[cfg(test)]
mod scale_factor_tests {
    use super::*;

    /// Bit equality of two floats, every NaN equal to every NaN: the folds
    /// answer the pin's exact bits, and the assertion names them.
    fn same(left: f32, right: f32) -> bool {
        (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
    }

    fn part(scale: [f32; 3], offset: [f32; 3]) -> ObjectPart {
        let mut part = crate::xml::blank_part();
        part.shape.scale = scale;
        part.offset = offset;
        part
    }

    #[test]
    fn net_min_is_the_pins_math_min_not_ieee_min_num() {
        // The probe of 14 December 2026 on .NET 10.0.14 — the runtime the
        // script oracle builds against — with Q345's zero-sign rule
        // (docs/found/Q345.md) agreeing: a NaN operand passes through with
        // its payload and sign, the first NaN argument answering when both
        // are NaN. IEEE `minNum` answers the non-NaN operand instead.
        assert!(same(net_min(f32::NAN, 5.0), f32::NAN));
        assert!(same(net_min(5.0, f32::NAN), f32::NAN));
        let payload = f32::from_bits(0x7FC00001);
        assert_eq!(net_min(payload, 5.0).to_bits(), 0x7FC00001);
        assert_eq!(net_min(5.0, payload).to_bits(), 0x7FC00001);
        assert_eq!(net_min(payload, f32::NAN).to_bits(), 0x7FC00001);
        assert_eq!(net_min(f32::NAN, payload).to_bits(), f32::NAN.to_bits());
        // The two zeros: `-0` when either argument carries the negative
        // sign, `+0` only when both are `+0`.
        assert_eq!(net_min(0.0, -0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(net_min(-0.0, 0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(net_min(-0.0, -0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(net_min(0.0, 0.0).to_bits(), 0.0f32.to_bits());
        // And the ordering the folds rely on.
        assert_eq!(net_min(1.0, 2.0), 1.0);
        assert_eq!(net_min(2.0, 1.0), 1.0);
        assert_eq!(net_min(-1.0, -2.0), -2.0);
        assert!(same(net_min(f32::MAX, f32::INFINITY), f32::MAX));
    }

    #[test]
    fn round5_rounds_to_five_places_and_passes_nan_and_infinity() {
        // The pin's `(float)Math.Round(value, 5)`: five decimal places,
        // ties to even, NaN and the infinities through.
        assert!(same(round5(85.333336), 85.33334));
        assert!(same(round5(33.68421), 33.68421));
        assert!(same(round5(0.02), 0.02));
        // The ties the recording cannot carry: 0.015625 is exact in f32
        // (2^-6), so its scaled product is exactly 1562.5 and ties-to-even
        // answers the even neighbour 1562 — 0.01562, where away-from-zero
        // rounding would answer 0.01563. The negative mirror kills
        // ties-toward-minus-infinity, which the positive case alone would
        // not. Both answers are the probe's (tools/scale-fold-oracle
        // section 5, docs/found/Q498.md), which also confirms the pin's
        // own Math.Round(value, 5) agrees with the scaled transcription
        // bit for bit on both.
        assert!(same(round5(0.015625), 0.01562));
        assert!(same(round5(-0.015625), -0.01562));
        assert!(same(round5(f32::NAN), f32::NAN));
        assert!(same(round5(f32::INFINITY), f32::INFINITY));
    }

    #[test]
    fn the_max_fold_takes_the_smallest_quotient_over_every_part() {
        // The pin's fold (2077-2091): `64 / axis` per part, the smallest
        // wins, five places. <64,1,2> bounds the factor at 64/64 = 1;
        // <2,0.5,1.25> at 64/2 = 32; the two parts together at 1.
        let one = part([64.0, 1.0, 2.0], [0.0; 3]);
        assert!(same(max_scale_factor(std::slice::from_ref(&one)), 1.0));
        let phys = part([2.0, 0.5, 1.25], [0.0; 3]);
        assert!(same(max_scale_factor(std::slice::from_ref(&phys)), 32.0));
        assert!(same(max_scale_factor(&[phys.clone(), one.clone()]), 1.0));
        // The rounding is the pin's, to the bit: 64/0.75f is 85.33333587...,
        // and the pin answers the five-place 85.33334, not the quotient.
        let awkward = part([0.75; 3], [0.0; 3]);
        assert!(same(
            max_scale_factor(std::slice::from_ref(&awkward)),
            85.33334
        ));
        assert!(!same(85.333336, max_scale_factor(&[awkward])));
    }

    #[test]
    fn the_max_fold_answers_its_sentinel_and_a_nan_axis_folds_to_nan() {
        // Every axis zero divides to infinity, which the fold never takes
        // below float.MaxValue, and the untouched maximum answers 1 (2090).
        let zero = part([0.0; 3], [0.0; 3]);
        assert!(same(max_scale_factor(&[zero]), 1.0));
        // One zero axis divides to infinity and leaves the finite axes to
        // bound the fold: 64/1 = 64.
        let one_zero = part([0.0, 1.0, 1.0], [0.0; 3]);
        assert!(same(max_scale_factor(&[one_zero]), 64.0));
        // A NaN axis divides to NaN, and .NET 10's Math.Min passes the NaN
        // through, so the fold — and the answer — is NaN in either axis
        // position, exactly as the probe of the pin's own fold expression
        // answers (2085-2090); the sentinel test is false against NaN, so
        // the sentinel does not survive it.
        let nan = part([f32::NAN, 1.0, 1.0], [0.0; 3]);
        assert!(same(max_scale_factor(&[nan]), f32::NAN));
        let nan_second = part([1.0, f32::NAN, 1.0], [0.0; 3]);
        assert!(same(max_scale_factor(&[nan_second]), f32::NAN));
        // A negative axis folds negatively, and the guard only answers 1 for
        // the untouched maximum: the pin answers the rounded negative.
        let neg = part([-1.0, 1.0, 1.0], [0.0; 3]);
        assert!(same(max_scale_factor(&[neg]), -64.0));
    }

    #[test]
    fn the_min_fold_takes_the_reciprocal_of_the_smallest_quotient() {
        // The pin's fold (2092-2109): `axis / 0.01` per part, the smallest
        // wins, the reciprocal answers, five places. <64,1,2> binds at
        // 1/0.01 = 100 and answers 0.01; <2,0.5,1.25> at 0.5/0.01 = 50 and
        // answers 0.02; the two parts together at the smaller, 0.02.
        let one = part([64.0, 1.0, 2.0], [0.0; 3]);
        assert!(same(min_scale_factor(std::slice::from_ref(&one)), 0.01));
        let phys = part([2.0, 0.5, 1.25], [0.0; 3]);
        assert!(same(min_scale_factor(std::slice::from_ref(&phys)), 0.02));
        assert!(same(min_scale_factor(&[phys, one]), 0.02));
        // The rounding is the pin's, to the bit: 1.9f/0.01f is 190 exactly,
        // its reciprocal 0.00526315..., and the pin answers 0.00526.
        let awkward = part([1.9; 3], [0.0; 3]);
        assert!(same(
            min_scale_factor(std::slice::from_ref(&awkward)),
            0.00526
        ));
        assert!(!same(0.005263158, min_scale_factor(&[awkward])));
    }

    #[test]
    fn the_min_fold_answers_its_guard_for_zero_and_negative_folds() {
        // The guard (2107): the untouched maximum, and any fold at or below
        // zero, answer 1. A zero axis folds to 0; a negative axis folds
        // negative; both land in the guard.
        let zero = part([0.0; 3], [0.0; 3]);
        assert!(same(min_scale_factor(&[zero]), 1.0));
        let one_zero = part([0.0, 1.0, 1.0], [0.0; 3]);
        assert!(same(min_scale_factor(&[one_zero]), 1.0));
        let neg = part([-1.0, 1.0, 1.0], [0.0; 3]);
        assert!(same(min_scale_factor(&[neg]), 1.0));
        // A NaN axis folds to NaN through net_min, the guard's two tests
        // are both false against it, and the fold answers the rounded
        // reciprocal's NaN, exactly as the probe of the pin's own fold
        // expression answers.
        let nan = part([f32::NAN, 1.0, 1.0], [0.0; 3]);
        assert!(same(min_scale_factor(&[nan]), f32::NAN));
    }

    #[test]
    fn apply_scale_by_factor_scales_the_group_or_leaves_it() {
        // A two-part group admitted with the scales the recording carries:
        // the root <2, 0.5, 1.25> at the origin, the child <1.9, 1.9, 1.9>
        // one metre east and two north of it. The root carries an
        // OffsetPosition of its own — the state the pin's guard keeps
        // (2070-2071 scales the non-root parts' offsets only), and the one
        // this test's last read witnesses.
        let mut root = part([2.0, 0.5, 1.25], [4.0, -2.0, 0.5]);
        root.uuid = Uuid::from_u128(1);
        let mut child = part([1.9, 1.9, 1.9], [1.0, 2.0, 0.5]);
        child.uuid = Uuid::from_u128(2);
        let mut next = 10u32;
        let scene = StoredScene::admit(
            Arc::new(vec![ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;

        // The refused factor: the root's 2 * 33 = 66 crosses 64, so nothing
        // is written anywhere and the call answers the pin's 0.
        assert!(scene.apply_scale_by_factor(child_id, 33.0).is_none());
        assert!(same(scene.part_scale(root_id).unwrap()[0], 2.0));
        assert!(same(scene.part_scale(child_id).unwrap()[0], 1.9));
        assert!(same(scene.part_offset(child_id).unwrap()[0], 1.0));

        // The accepted one: every part scales, the child's offset scales
        // with it, and the reads come back through the posed overlay.
        let applied = scene
            .apply_scale_by_factor(child_id, 0.5)
            .expect("the group scales");
        assert!(applied.changed);
        assert_eq!(
            applied.offers,
            vec![
                crate::object_change::Offer::Full(root_id),
                crate::object_change::Offer::Full(child_id),
            ]
        );
        assert!(same(scene.part_scale(root_id).unwrap()[0], 1.0));
        assert!(same(scene.part_scale(child_id).unwrap()[1], 0.95));
        assert!(same(scene.part_offset(child_id).unwrap()[0], 0.5));
        assert!(same(scene.part_offset(child_id).unwrap()[2], 0.25));
        // The root's own OffsetPosition is not its position and stays: 4.0
        // where a scaled root offset would answer 2.0.
        assert!(same(scene.part_offset(root_id).unwrap()[0], 4.0));
    }
}

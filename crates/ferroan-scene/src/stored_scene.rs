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

use ferroan_diag::{Kind, OBJECT_MEDIA_LLSD, REGION_OBJECTS, refuse};

#[cfg(test)]
use crate::PhysicsInertia;
use crate::entity_queue::{FULL_UPDATE, FULL_UPDATE_WITH_ANIM, MATERIAL_OVR};
use crate::motion::rotate_by_quat;
#[cfg(test)]
use crate::obb::rotate_vec;
use crate::object_change::{self, Applied, Change, EditDecision, LinkPart, ScaleLimits};
use crate::objects::MAX_REGION_OBJECTS;
use crate::prim_update::{LinksetUpdateFlags, PrimUpdateError, StoredPrimUpdate};
use crate::viewer_cache::{self, CacheView};
use crate::{ObjectGroup, ObjectPart, PriorityEntity};

const PHYSICS: u32 = 1; // PrimFlags.Physics
const PHANTOM: u32 = 0x400; // PrimFlags.Phantom
pub(crate) const VOLUME_DETECT: u32 = 0x4000; // PrimFlags.JointLP2P, read by VolumeDetectActive
const PHYS_SHAPE_NONE: u8 = 1; // PhysShapeType.none
const PHYS_SHAPE_CONVEX: u8 = 2; // PhysShapeType.convex
const FLEXIBLE: u8 = 0x80; // Extrusion.Flexible
const TEMPORARY_ON_REZ: u32 = 0x2000_0000; // PrimFlags.TemporaryOnRez
/// `SceneObjectPart` cuts Description to 127 UTF-8 bytes on assignment.
const DESCRIPTION_LIMIT: usize = 127;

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

/// One rezzed prim for the parcel tally. Sitting is not tracked.
pub(crate) struct LiveCount {
    pub position: [f32; 3],
    pub owner: Uuid,
    pub group: Uuid,
    /// Prims the record stands for: one for a solo, the member count for a
    /// runtime linkset counted at its root (Q71).
    pub parts: i32,
    pub temporary: bool,
    pub selected: bool,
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
    /// `timeLastChanged` for a root. Absent means the group has not been edited.
    changed: HashMap<u32, i64>,
    /// `RootPart.Rezzed` after a non-root shape edit. Absent means startup.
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
    #[cfg(test)]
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
    #[cfg(test)]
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
    #[cfg(test)]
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
    pub(crate) fn speaker(&self, uuid: Uuid) -> Option<([f32; 3], String, Uuid)> {
        let local_id = *self.by_uuid.get(&uuid)?;
        if self.hidden(local_id) {
            return None;
        }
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

    /// Root local id of a live part. A child and its root share that id.
    pub(crate) fn root_of_uuid(&self, uuid: Uuid) -> Option<u32> {
        if let Some(local_id) = self.by_uuid.get(&uuid).copied() {
            return self.describe(local_id).map(|facts| facts.root_local_id);
        }
        let runtime = self.runtime();
        runtime
            .parts
            .values()
            .find(|prim| prim.part.uuid == uuid)
            .map(|prim| prim.part.local_id)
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

    /// The part a scene call reads render materials and overrides from
    /// (Q505): the live runtime part, the posed overlay over the admitted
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

    /// The root's `PrimFlags.Physics` bit for the addressed part, as
    /// `ParentGroup.UsesPhysics` reads it (`SceneObjectGroup.cs`
    /// 510-514, cited by `llSetScale`'s physical-prim no-op,
    /// `LSLSystemAPI.cs` 2043). A runtime member reports its live root and
    /// a stored child its group's root, resolving exactly as
    /// [`Self::describe`] does. A hidden part is absent.
    pub(crate) fn root_uses_physics(&self, local_id: u32) -> Option<bool> {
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
                return Some(root.part.flags & PHYSICS != 0);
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
        Some(view.part.flags & PHYSICS != 0)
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
            runtime.selected.remove(id);
            runtime.posed.remove(id);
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
        runtime.selected.remove(&id);
        runtime.posed.remove(&id);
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
    #[cfg(test)]
    pub(crate) fn set_inertia_data(&self, local_id: u32, data: &PhysicsInertia) -> Option<u32> {
        if data.mass < 0.0 {
            self.write_inertia(local_id, None)
        } else {
            self.write_inertia(local_id, Some(data))
        }
    }

    #[cfg(test)]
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

    /// `RemoveNonCopyTaskItemFromPrim`'s scene half (2028–2047), run once
    /// the region's buy worker has the move queued: each id leaves the root
    /// part's task inventory as `RemoveInventoryItem` (1472–1495) leaves it —
    /// the item gone, the part's inventory serial stepped, the group's
    /// changed flag stamped — and each removal's `ScheduleFullUpdate` steps
    /// the part's wire CRC once and takes the `FullUpdate` word. The answer
    /// is the number of items that left, which is the root's step count for
    /// the frame's full-update offer. An id the part does not hold is
    /// skipped, as the C# null-item return (2030–2031) is. `HasInventory-
    /// Changed` is the pin's scene-side inventory dirty flag; Ferroan keeps
    /// no counterpart, and the changed flag and schedules are the whole of
    /// what the wire sees.
    pub(crate) fn remove_task_items(&self, root: u32, item_ids: &[Uuid]) -> usize {
        if root == 0 || self.hidden(root) || item_ids.is_empty() {
            return 0;
        }
        // The root's block rebuilds with the group's linkset flags, as the
        // flag edits do; only the root's block is revised and scheduled,
        // the removals all landing on it.
        let Some(ids) = self.group_local_ids(root) else {
            return 0;
        };
        let Some(views) = ids
            .iter()
            .map(|id| self.view(*id))
            .collect::<Option<Vec<_>>>()
        else {
            return 0;
        };
        let mut parts: Vec<ObjectPart> = views
            .iter()
            .map(|view| (*self.with_edits(Arc::clone(&view.part))).clone())
            .collect();
        let Some((part, children)) = parts.split_first_mut() else {
            return 0;
        };
        let mut removed = 0usize;
        for item_id in item_ids {
            if let Some(position) = part.items.iter().position(|item| &item.item_id == item_id) {
                part.items.remove(position);
                removed += 1;
            }
        }
        if removed == 0 {
            return 0;
        }
        // The serial steps once per removal (1490), and the wire reading of
        // an unset serial over items is the 1 the C# counter reaches after
        // its first step from zero.
        part.inventory_serial = Some(
            part.inventory_serial
                .unwrap_or(0)
                .wrapping_add(removed as u32),
        );
        let root = part.local_id;
        let linkset = LinksetUpdateFlags::from_parts(part, children);
        let revised = match views[0].update.as_ref() {
            Ok(block) => block.revise_steps(
                part,
                &linkset,
                root,
                removed as u32,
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
            if let Some(prim) = runtime.parts.get_mut(&root) {
                prim.part = part;
                prim.update = revised;
            } else if self.by_local_id.contains_key(&root) {
                runtime.posed.insert(
                    root,
                    PosedPart {
                        part: Arc::new(part),
                        update: revised,
                    },
                );
            }
        }
        let window = self.persist_sample();
        self.stamp_changed(&mut self.runtime(), root, window);
        removed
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

    /// `RootPart.Rezzed` after a child shape edit. Zero means the group has not had one.
    #[cfg(test)]
    pub(crate) fn rezzed_for_test(&self, local_id: u32) -> i64 {
        let root = self.root_local(local_id).unwrap_or(local_id);
        self.runtime().rezzed.get(&root).copied().unwrap_or(0)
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
                    runtime.selected.remove(id);
                    runtime.posed.remove(id);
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

    /// Posed root positions. Parcel counts use these instead of the startup
    /// snapshot. A part the runtime set holds has left the admitted structure,
    /// so its posed entry is stale and stays out (Q71).
    pub(crate) fn posed_root_positions(&self) -> HashMap<u32, [f32; 3]> {
        let runtime = self.runtime();
        runtime
            .posed
            .iter()
            .filter(|(id, _)| !runtime.parts.contains_key(id))
            .filter(|(_, posed)| posed.part.parent_id == 0)
            .map(|(id, posed)| (*id, posed.part.group_position))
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
    /// linkset, and the admitted group roots the runtime set has shadowed,
    /// for `PrimCountModule` (Q71). A runtime linkset counts once, at its
    /// root and with its member count, as an admitted group counts; a member
    /// has no record of its own.
    pub(crate) fn count_inputs(&self) -> (HashSet<u32>, Vec<LiveCount>, HashSet<u32>) {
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
        (selected, live, shadowed)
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
        let crate::prim_flags::PrimFlagEdit::Flags {
            temporary, extra, ..
        } = edit
        else {
            return;
        };
        let ordinary = match extra {
            Some(extra) => extra.shape_type == crate::prim_flags::PHYS_INVALID,
            None => true,
        };
        if !ordinary {
            return;
        }
        let Some(uuid) = parts.first().map(|part| part.uuid) else {
            return;
        };
        if *temporary {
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

    /// The part with the name, description and sale overlays applied. A link
    /// commit bakes the overlays into the live part and drops the entries
    /// (Q71, Q710).
    pub(crate) fn with_edits(&self, part: Arc<ObjectPart>) -> Arc<ObjectPart> {
        let runtime = self.runtime();
        let text = runtime.text.get(&part.local_id);
        let sale = runtime.sale.get(&part.local_id);
        if text.is_none() && sale.is_none() {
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
}

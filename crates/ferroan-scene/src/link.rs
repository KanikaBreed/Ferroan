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
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (HandleObjectLink, HandleObjectDelink, HandleObjectDuplicate)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (LinkObjects, DelinkObjects)
//   Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs
//     (LinkObjects, DelinkObjects, DuplicateObject, AddSceneObject)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (LinkToGroup, LinkPartsToGroup, LinkNonRootPart, DelinkFromGroup, Copy,
//      CopyRootPart, CopyPart, SetOwner, AdjustChildPrimPermissions,
//      ScheduleGroupForUpdate, ScheduleGroupForFullUpdate,
//      ScheduleGroupForFullAnimUpdate)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.Inventory.cs
//     (ApplyNextOwnerPermissions)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (UpdatePrimFlags, Copy, ResetIDs, TrimPermissions, ScheduleFullUpdate,
//      ScheduleFullAnimUpdate, ScheduleUpdate, ClearUpdateSchedule,
//      SendFullUpdateToAllClients, ClonePermissions, GetWorldPosition,
//      GetWorldRotation, ApplyNextOwnerPermissions)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//     (ResetInventoryIDs, ChangeInventoryOwner)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//     (DuplicateObject, AddNewSceneObject, m_linksetCapacity)
//   Source/OpenSim.Region.Framework/Scenes/LinksetData.cs
//     (MergeLinksetData, Clear, LinksetDataAccountingDelta, LinksetDataOverLimit)
//   Source/OpenSim.Framework/TaskInventoryItem.cs (ResetIDs)
//   Source/OpenSim.Framework/IClientAPI.cs (PrimUpdateFlags)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Linking, unlinking and duplicating whole linksets — the plans the frame
//! runs. [`plan_link`], [`plan_delink`] and [`plan_duplicate`] take the live
//! parts the frame resolved, port the C# group operations, and return the
//! parts every group ends as together with the wire-CRC steps and update-word
//! bits each part's schedules leave.
//!
//! The schedules follow the C# exactly. A part-level schedule
//! (`ScheduleFullUpdate`, `ScheduleFullAnimUpdate`, `ScheduleUpdate`) steps
//! the wire CRC even with no clients connected, and only the update word waits
//! for one; a group-level schedule skips both while `GetNumberOfClients()` is
//! zero. `clients` is the frame's open viewer set standing in for that count.
//!
//! These operations move no physics actors, run no scripts and send no alerts:
//! the complexity alert, `GiveDelinkedPartTheLinksetMotion`, the `LINK` and
//! `OWNER` script events and the physics-actor reshaping stay on their rows
//! (D147, scripts). The deeded-parent refusal, the sale reset that runs before
//! the owner check, the absorbed root's lost phantom and volume-detect, the
//! empty-remainder `break` in the delink re-link, the deduped double-merge and
//! the unread region-info capacity override are recorded in
//! docs/found/Q71.md.
//!
//! The script-side plans of Q507 — [`plan_create_link`], [`plan_lsl_break_part`],
//! [`plan_lsl_break_root`] and [`plan_lsl_break_all`] — port the three
//! `ll` link calls' bodies, which reach `LinkToGroup` and `DelinkFromGroup`
//! directly rather than through the viewer path's gates. They still move no
//! physics actors and run no scripts; the `LINK` events the pin fires inside
//! those bodies come back as [`LslDelinkPlan::changed`] and
//! [`CreateLinkPlan::changed`], for the frame to post over Q432d's changed
//! channel. The viewer path's own `LINK` events and every `OWNER` event stay
//! deferred.

use std::collections::HashMap;
use std::rc::Rc;

use ferroan_diag::{Kind, REGION_LINKSET_PRIMS, refuse};
use uuid::Uuid;

use crate::obb::{quat_mul, rotate_vec};
use crate::objects::{MAX_LINKSET_PRIMS, ObjectPart};
use crate::prim_flags::{
    PrimFlagEdit, apply_group, apply_next_owner, update_prim_flags, volume_on,
};

/// `PrimFlags.Physics`.
const PHYSICS: u32 = 1;
/// `PrimFlags.Phantom`.
const PHANTOM: u32 = 0x400;
/// `PrimFlags.TemporaryOnRez`.
const TEMPORARY_ON_REZ: u32 = 0x2000_0000;
/// `PrimUpdateFlags.FullUpdate`: every bit but `MaterialOvr` below
/// `0x0100_0000`.
const FULL: u32 = 0x00ff_ffff & !(1 << 1);
/// `PrimUpdateFlags.Animations`.
const ANIM: u32 = 1 << 24;
/// `PrimUpdateFlags.MaterialOvr`.
const MATERIAL_OVR: u32 = 1 << 1;
/// The sale price `SceneGraph.LinkObjects` resets a collected root to.
const SALE_RESET_PRICE: i32 = 10;

/// One part's wire outcome: the `++PseudoCRC` count and the `UpdateFlag` word
/// bits its schedules leave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartPlan {
    pub local_id: u32,
    pub steps: u32,
    /// The animations bit of the word: the offer is `FullUpdatewithAnim`.
    pub anim: bool,
    /// The word is not `None`, so `ProcessUpdateCheck` sends the part.
    pub sent: bool,
}

/// One group an operation leaves behind: its parts, root first, the schedule
/// plan of each, and whether the C# group object survives with its inventory
/// metadata. A delink remainder keeps the original group's; a new group around
/// a delinked part starts without any.
#[derive(Clone, Debug)]
pub struct GroupPlan {
    pub parts: Vec<ObjectPart>,
    pub schedules: Vec<PartPlan>,
    pub carries_meta: bool,
}

/// What linking leaves behind: the merged parent group, and the collected
/// children that did not merge — another owner, or the capacity bound — each
/// surviving with its sale cleared and no schedules of its own.
#[derive(Clone, Debug)]
pub struct LinkPlan {
    pub group: GroupPlan,
    pub refused: Vec<GroupPlan>,
}

/// One requested part with the live state of its group, root first, as the
/// frame resolved it. The group is shared by every requested id of one root:
/// the frame clones each distinct group once and hands the same parts to all
/// of its ids (Q71).
#[derive(Clone, Debug)]
pub struct DelinkInput {
    pub part: ObjectPart,
    pub group: Rc<[ObjectPart]>,
}

/// What duplicating one source group leaves behind: the copy's parts, root
/// first, their schedules, and the group's selection.
#[derive(Clone, Debug)]
pub struct DuplicatePlan {
    pub parts: Vec<ObjectPart>,
    pub schedules: Vec<PartPlan>,
    /// `copy.IsSelected = createSelected`.
    pub selected: bool,
}

/// The wire-CRC steps and update words the C# schedules leave on a group's
/// parts, accumulated across one operation.
#[derive(Default)]
struct Sched {
    /// Per part: the `++PseudoCRC` counts.
    steps: HashMap<u32, u32>,
    /// Per part: the `UpdateFlag` bits.
    words: HashMap<u32, u32>,
    /// `GetNumberOfClients() == 0`, from the frame's open viewers.
    clients: bool,
}

impl Sched {
    /// `SceneObjectPart.ScheduleFullUpdate` on each id: the CRC steps with no
    /// clients connected; the `FullUpdate` word only with one.
    fn schedule_full(&mut self, ids: &[u32]) {
        for id in ids {
            self.step(*id);
            if self.clients {
                self.word(*id, FULL);
            }
        }
    }

    /// `SceneObjectGroup.ScheduleGroupForFullUpdate`: the whole group skips
    /// while no client is connected, then every part runs
    /// `ScheduleFullUpdate`.
    fn schedule_group_full(&mut self, parts: &[ObjectPart]) {
        if !self.clients {
            return;
        }
        let ids: Vec<u32> = parts.iter().map(|part| part.local_id).collect();
        self.schedule_full(&ids);
    }

    /// `SceneObjectGroup.ScheduleGroupForFullAnimUpdate`, and the part-level
    /// `ScheduleFullAnimUpdate` it runs: the whole group skips while no client
    /// is connected; each part steps the CRC and takes the animations bit when
    /// the part has animations and the root carries the mesh-flags entry.
    fn schedule_group_full_anim(&mut self, parts: &[ObjectPart]) {
        if !self.clients {
            return;
        }
        let mesh = parts.first().is_some_and(mesh_entry);
        for part in parts {
            self.step(part.local_id);
            let word = if part.animations.is_some() && mesh {
                FULL | ANIM
            } else {
                FULL
            };
            self.word(part.local_id, word);
        }
    }

    /// `SceneObjectGroup.ScheduleGroupForUpdate` with
    /// `PrimUpdateFlags.FullUpdatewithAnimMatOvr`: the whole group skips while
    /// no client is connected. Each part strips the animations bit without the
    /// root mesh-flags entry or its own animations, and the material bit
    /// without render materials, then steps the CRC and takes the word.
    /// `FullUpdate` survives every strip, so the word is never `None`.
    fn schedule_group_update(&mut self, parts: &[ObjectPart]) {
        if !self.clients {
            return;
        }
        let mesh = parts.first().is_some_and(mesh_entry);
        for part in parts {
            let mut word = FULL | ANIM | MATERIAL_OVR;
            if !mesh || part.animations.is_none() {
                word &= !ANIM;
            }
            if part.shape.materials.is_none() {
                word &= !MATERIAL_OVR;
            }
            self.step(part.local_id);
            self.word(part.local_id, word);
        }
    }

    /// `SceneObjectPart.SendFullUpdateToAllClients`: the CRC steps and the
    /// `FullUpdate` bits clear — the block already went out. A child whose
    /// broadcast masks changed under `ClonePermissions` takes this instead of
    /// a schedule.
    fn direct_send(&mut self, id: u32) {
        self.step(id);
        let word = self.words.entry(id).or_insert(0);
        *word &= !FULL;
    }

    /// `SceneObjectPart.ClearUpdateSchedule`: the word clears; the CRC does
    /// not step.
    fn clear_word(&mut self, id: u32) {
        self.words.insert(id, 0);
    }

    /// A part whose flags `UpdatePrimFlags` changed takes `ScheduleFullUpdate`.
    fn step_if_changed(&mut self, before: &ObjectPart, after: &ObjectPart) {
        if before != after {
            self.schedule_full(&[after.local_id]);
        }
    }

    fn step(&mut self, id: u32) {
        *self.steps.entry(id).or_insert(0) += 1;
    }

    fn word(&mut self, id: u32, bits: u32) {
        *self.words.entry(id).or_insert(0) |= bits;
    }

    fn plans(&self, parts: &[ObjectPart]) -> Vec<PartPlan> {
        parts
            .iter()
            .map(|part| {
                let word = self.words.get(&part.local_id).copied().unwrap_or(0);
                PartPlan {
                    local_id: part.local_id,
                    steps: self.steps.get(&part.local_id).copied().unwrap_or(0),
                    anim: word & ANIM != 0,
                    sent: word != 0,
                }
            })
            .collect()
    }
}

/// Link the child groups into the parent, as `Scene.Inventory.LinkObjects`
/// runs `SceneGraph.LinkObjects` after its gates. The frame resolves the
/// parts, checks the permissions and the owners; `capacity` is the configured
/// linkset capacity — the region's own `LinksetPrims` over
/// `[Startup] LinksetPrims` (0 for none) — and `clients` stands in for
/// `GetNumberOfClients()`.
pub fn plan_link(
    parent: Vec<ObjectPart>,
    children: Vec<Vec<ObjectPart>>,
    capacity: u32,
    clients: bool,
) -> LinkPlan {
    let mut sched = Sched {
        clients,
        ..Sched::default()
    };
    let merged = link_merge(parent, children, capacity, &mut sched);
    let group = GroupPlan {
        schedules: sched.plans(&merged.group),
        parts: merged.group,
        // The merged C# group object survives with its inventory metadata.
        carries_meta: true,
    };
    let refused = merged
        .refused
        .into_iter()
        .map(|parts| GroupPlan {
            schedules: sched.plans(&parts),
            parts,
            // A skipped child keeps the group object it came in with.
            carries_meta: true,
        })
        .collect();
    LinkPlan { group, refused }
}

/// `SceneGraph.LinkObjects` after its entry. The deeded refusal returns the
/// parent with only its keyframe cleared and the children never collected; a
/// collected child that does not merge comes back in `refused`, sale cleared.
struct LinkMerge {
    group: Vec<ObjectPart>,
    refused: Vec<Vec<ObjectPart>>,
    deeded: bool,
}

fn link_merge(
    mut parent: Vec<ObjectPart>,
    children: Vec<Vec<ObjectPart>>,
    capacity: u32,
    sched: &mut Sched,
) -> LinkMerge {
    if parent.is_empty() {
        return LinkMerge {
            group: parent,
            refused: Vec::new(),
            deeded: false,
        };
    }
    // The parent root's keyframe stops and clears before anything else, the
    // deeded refusal included.
    parent[0].keyframe = None;
    // Cowardly refusal: a deeded group root leaves before the lock, so the
    // finally schedules never run and the children are never collected.
    if parent[0].owner_id == parent[0].group_id {
        return LinkMerge {
            group: parent,
            refused: Vec::new(),
            deeded: true,
        };
    }
    // Collect: the children's groups in listing order, the parent's own group
    // skipped, every collected root leaving the sale. C# collects per part, so
    // a group listed through two parts merges twice and the second
    // `LinkToGroup` throws on the duplicate map key; Ferroan dedupes by root
    // (docs/found/Q71.md).
    let mut collected: Vec<Vec<ObjectPart>> = Vec::new();
    for mut child in children {
        if child.is_empty() || child[0].local_id == parent[0].local_id {
            continue;
        }
        if collected
            .iter()
            .any(|group| group[0].local_id == child[0].local_id)
        {
            continue;
        }
        child[0].sale_type = 0;
        child[0].sale_price = SALE_RESET_PRICE;
        collected.push(child);
    }
    let mut refused = Vec::new();
    for child in collected {
        if parent[0].owner_id != child[0].owner_id {
            // A child of another owner is skipped: the group survives with its
            // sale cleared and no schedules of its own.
            refused.push(child);
            continue;
        }
        let cap = effective_capacity(capacity);
        let would_be = (parent.len() + child.len()) as u64;
        if would_be > cap {
            // `LinkPartsToGroup`'s capacity refusal: the group survives the
            // same way, and the bound reports through the diagnostics.
            refuse(REGION_LINKSET_PRIMS, Kind::Hard, cap, would_be, "link");
            refused.push(child);
            continue;
        }
        merge_one(&mut parent, child, sched, false);
    }
    // The finally block runs whatever merged: the child-mask adjust and the
    // group's anim update.
    adjust_group(&mut parent, sched);
    sched.schedule_group_full_anim(&parent);
    LinkMerge {
        group: parent,
        refused,
        deeded: false,
    }
}

/// The bound `LinkPartsToGroup` checks: the configured linkset capacity when
/// it is positive, clamped to the D42 hard cap, and the hard cap otherwise.
/// The pin's capacity is `[Startup] LinksetPrims` (`Scene.cs` 1048) replaced
/// by the region's own `LinksetPrims` from its Regions.ini section when that
/// reads positive (`RegionInfo.cs` 683, `Scene.cs` 1049–1051); the region
/// config resolves that override into `capacity` (Q71). A configured value
/// above the hard cap is clamped to it: the backup refuses to write such a
/// linkset (`persist.rs`'s `check_counts` — the whole batch carrying it
/// fails), the store refuses to load it (`objects.rs`'s `enforce`) and the
/// physics compound cook refuses it (`ferroan-physics`'s `shapes.rs`), so an
/// unclamped merge past the cap would leave the region running a linkset
/// every one of those layers refuses. The refusal reports the capped bound
/// through `region.linkset-prims`.
fn effective_capacity(capacity: u32) -> u64 {
    if capacity > 0 {
        u64::from(capacity).min(MAX_LINKSET_PRIMS)
    } else {
        MAX_LINKSET_PRIMS
    }
}

/// `LinkPartsToGroup`: absorb one collected child group into the merged list,
/// root first. The capacity check ran before the call. `insert` is the call's
/// second argument: the script path (`CreateLinkCore`, Q507) passes true and
/// the absorbed group's prims take link 2 with the parent's own children
/// moving up after them; the viewer path (`SceneGraph.LinkObjects`) passes
/// false and appends at the end.
fn merge_one(
    merged: &mut Vec<ObjectPart>,
    mut child: Vec<ObjectPart>,
    sched: &mut Sched,
    insert: bool,
) {
    let parent_pos = merged[0].group_position;
    let parent_rot = merged[0].rotation;
    // The physics flags the merged group carries into the absorbed parts.
    let grp_use_phys = merged[0].flags & PHYSICS != 0;
    let grp_temporary = merged[0].flags & TEMPORARY_ON_REZ != 0;
    let grp_phantom = merged[0].flags & PHANTOM != 0;
    let grp_volume = volume_on(&merged[0]);

    // LinksetData: the parent takes the child's store, and the child's clears.
    crate::payloads::merge_linkset_data(&mut merged[0].linkset, &mut child[0].linkset);

    // Remember where the child group thought it was.
    let old_group_position = child[0].group_position;
    let old_root_rotation = child[0].rotation;

    // The absorbed root turns into the new root's frame: its offset and group
    // position take the parent's, its rotation the conjugate product.
    let mut absorbed = child[0].clone();
    absorbed.offset = rotate_vec(sub(old_group_position, parent_pos), conj(parent_rot));
    absorbed.parent_id = merged[0].local_id;
    absorbed.group_position = parent_pos;
    absorbed.rotation = quat_mul(conj(parent_rot), old_root_rotation);

    // A solo root numbers 1 once its group holds more than one part.
    if merged[0].link_num == 0 {
        merged[0].link_num = 1;
    }
    // The `insert` branch of `LinkPartsToGroup` (SceneObjectGroup.cs
    // 4404-4413 at Pin10): the absorbed group's prims are inserted from link
    // 2 and the parent's own children move up after them, as the SL wiki's
    // llCreateLink documents and `CreateLinkOrderTests` pins
    // ("A1 P2", then "A1 P3 P2"). The parent's parts at this point are the
    // ones the merged list holds — the absorbed parts join it below, as
    // `m_parts.Add` does after the shift.
    let mut link_num;
    if insert {
        let insert_size = child.len() as i32;
        for part in merged.iter_mut().skip(1) {
            if part.link_num > 1 {
                part.link_num += insert_size;
            }
        }
        link_num = 2;
    } else {
        link_num = merged.len() as i32 + 1;
    }
    absorbed.link_num = link_num;
    link_num += 1;
    merged.push(absorbed);
    let index = merged.len() - 1;
    align_absorbed_root(
        &mut merged[index],
        grp_use_phys,
        grp_temporary,
        grp_phantom,
        grp_volume,
        sched,
    );

    // The child's other parts, in link order, through `LinkNonRootPart`.
    let mut others = child[1..].to_vec();
    others.sort_by_key(|part| part.link_num);
    for mut part in others {
        if part.uuid == child[0].uuid {
            // The absorbed root, already in the merged list.
            continue;
        }
        // `LinkNonRootPart`: the part takes the old group's frame, then the
        // new root's, keeping its world pose and taking its link number.
        let new_pos = add(
            old_group_position,
            rotate_vec(part.offset, old_root_rotation),
        );
        part.group_position = new_pos;
        part.offset = [0.0; 3];
        let world_rot = quat_mul(old_root_rotation, part.rotation);
        part.rotation = world_rot;
        part.parent_id = merged[0].local_id;
        part.link_num = link_num;
        link_num += 1;
        part.offset = rotate_vec(sub(new_pos, parent_pos), conj(parent_rot));
        part.rotation = quat_mul(conj(parent_rot), world_rot);
        merged.push(part);
        let index = merged.len() - 1;
        align_absorbed_child(
            &mut merged[index],
            grp_use_phys,
            grp_temporary,
            grp_phantom,
            sched,
        );
    }

    // `LinkPartsToGroup` ends with the child-mask adjust. The soft
    // `UnlinkSceneObject` leaves the child's admitted entries for the commit
    // to shadow; the physics reset, the bounds invalidation and
    // `AttachToBackup` stay on their rows (D147, backup).
    adjust_group(merged, sched);
}

/// `UpdatePrimFlags` on the absorbed root, as `LinkPartsToGroup` runs it
/// twice: the first call aligns physics and temporary to the parent group and
/// phantom and volume-detect to the parent or the part, the second aligns all
/// four to the parent root. A call that changes anything schedules the part's
/// full update. The absorbed phantom and volume-detect are lost when the
/// parent does not carry them (docs/found/Q71.md).
fn align_absorbed_root(
    part: &mut ObjectPart,
    grp_use_phys: bool,
    grp_temporary: bool,
    grp_phantom: bool,
    grp_volume: bool,
    sched: &mut Sched,
) {
    let before = part.clone();
    update_prim_flags(
        part,
        grp_use_phys,
        grp_temporary,
        grp_phantom || before.flags & PHANTOM != 0,
        volume_on(&before) || grp_volume,
    );
    sched.step_if_changed(&before, part);
    let before = part.clone();
    update_prim_flags(part, grp_use_phys, grp_temporary, grp_phantom, grp_volume);
    sched.step_if_changed(&before, part);
}

/// `UpdatePrimFlags` on an absorbed non-root: `LinkPartsToGroup` runs it once,
/// with physics and temporary from the parent group and phantom and
/// volume-detect keeping the part's own, coupled the way `UpdatePrimFlags`
/// couples them.
fn align_absorbed_child(
    part: &mut ObjectPart,
    grp_use_phys: bool,
    grp_temporary: bool,
    grp_phantom: bool,
    sched: &mut Sched,
) {
    let before = part.clone();
    update_prim_flags(
        part,
        grp_use_phys,
        grp_temporary,
        grp_phantom || before.flags & PHANTOM != 0,
        volume_on(&before),
    );
    sched.step_if_changed(&before, part);
}

/// `AdjustChildPrimPermissions(false)`: the child-mask adjust through the flag
/// row's port. The root runs `ScheduleFullUpdate` whatever changed; a child
/// whose broadcast masks changed runs `SendFullUpdateToAllClients` instead —
/// its CRC steps and its `FullUpdate` bits clear, the block having gone out.
fn adjust_group(parts: &mut [ObjectPart], sched: &mut Sched) {
    if parts.is_empty() {
        return;
    }
    let effect = apply_group(
        parts,
        &PrimFlagEdit::Adjust {
            local_id: parts[0].local_id,
        },
    );
    for (index, (id, steps)) in effect.crc_delta.iter().enumerate() {
        if *steps == 0 {
            continue;
        }
        if index == 0 {
            sched.schedule_full(&[*id]);
        } else {
            sched.direct_send(*id);
        }
    }
}

/// Delink the requested parts, as `Scene.Inventory.DelinkObjects` runs
/// `SceneGraph.DelinkObjects` after its permission gates. The frame resolves
/// each part's group and dedupes the requested ids; a part listed twice
/// delinks once, which the C# `break` quirk would otherwise turn into a
/// whole-loop abort (docs/found/Q71.md). The result is one plan per group the
/// operation leaves behind, in the C#'s commit order: the delinked children,
/// then the re-linked or soloed remainders of each root, then each affected
/// group's remainder.
pub fn plan_delink(inputs: &[DelinkInput], capacity: u32, clients: bool) -> Vec<GroupPlan> {
    let mut sched = Sched {
        clients,
        ..Sched::default()
    };
    // The working groups in first-listed order, deduped by root.
    let mut working: Vec<(u32, Vec<ObjectPart>)> = Vec::new();
    for input in inputs {
        let Some(root_id) = input.group.first().map(|part| part.local_id) else {
            continue;
        };
        if !working.iter().any(|(root, _)| *root == root_id) {
            // The working copy mutates, so it takes its own parts; the
            // shared input group stays untouched (Q71).
            working.push((root_id, input.group.to_vec()));
        }
    }
    let mut affected: Vec<u32> = Vec::new();
    let mut child_parts: Vec<u32> = Vec::new();
    let mut root_parts: Vec<u32> = Vec::new();
    // The first loop classifies: a solo group skips whole, every other part
    // marks its group affected, clears its keyframe, and takes the old root's
    // last owner and rezzer when it is a child.
    for input in inputs {
        let Some(index) = input
            .group
            .first()
            .and_then(|part| working.iter().position(|(root, _)| *root == part.local_id))
        else {
            continue;
        };
        let group = &mut working[index].1;
        // A solo group skips: no affected mark, no keyframe clear, no
        // schedules.
        if group.len() == 1 {
            continue;
        }
        let root_id = group[0].local_id;
        if !affected.contains(&root_id) {
            affected.push(root_id);
        }
        let Some(part_index) = group
            .iter()
            .position(|part| part.local_id == input.part.local_id)
        else {
            continue;
        };
        group[part_index].keyframe = None;
        if group[part_index].link_num < 2 {
            if !root_parts.contains(&group[part_index].local_id) {
                root_parts.push(group[part_index].local_id);
            }
        } else {
            group[part_index].last_owner_id = group[0].last_owner_id;
            group[part_index].rezzer_id = group[0].rezzer_id;
            if !child_parts.contains(&group[part_index].local_id) {
                child_parts.push(group[part_index].local_id);
            }
        }
    }

    // Groups the operation leaves behind, materialised at the end when every
    // schedule has run: `(parts, carries the group's metadata)`.
    let mut out: Vec<(Vec<ObjectPart>, bool)> = Vec::new();

    // The childParts loop: each child becomes the root of a new group.
    for id in &child_parts {
        let Some(index) = working_index(&working, *id) else {
            continue;
        };
        let group = &mut working[index].1;
        let Some(new_part) = delink_part(group, *id, &mut sched) else {
            continue;
        };
        // The new group takes `HasGroupChanged` and the anim update.
        sched.schedule_group_full_anim(std::slice::from_ref(&new_part));
        out.push((vec![new_part], false));
    }

    // The rootParts loop: the root's group loses everything but the root, and
    // the remainder either re-links or stays solo.
    'roots: for id in &root_parts {
        let Some(index) = working.iter().position(|(root, _)| root == id) else {
            continue;
        };
        let group = &mut working[index].1;
        // The new set: everything the group holds but the root.
        let new_set: Vec<u32> = group
            .iter()
            .filter(|part| part.local_id != *id)
            .map(|part| part.local_id)
            .collect();
        if new_set.is_empty() {
            // The C# quirk: an empty remainder breaks the whole loop, leaving
            // the remaining roots alone (docs/found/Q71.md).
            break 'roots;
        }
        // `DelinkFromGroup(p, false)` on each: no LINK event, and the new
        // group's schedule is the only one it takes here.
        let mut states: Vec<ObjectPart> = Vec::new();
        for part_id in &new_set {
            if let Some(part) = delink_part(group, *part_id, &mut sched) {
                states.push(part);
            }
        }
        let Some(new_root) = states.first() else {
            continue;
        };
        if states.len() > 1 {
            // `ClearUpdateSchedule` on the parts after the new root, then the
            // full re-link.
            for part in &states[1..] {
                sched.clear_word(part.local_id);
            }
            let children: Vec<Vec<ObjectPart>> =
                states[1..].iter().map(|part| vec![part.clone()]).collect();
            let merged = link_merge(vec![new_root.clone()], children, capacity, &mut sched);
            if merged.deeded {
                // The deeded refusal left before the collection: the new root
                // and the rest survive as the solos the delink made, their
                // words still cleared.
                out.push((merged.group, false));
                for part in &states[1..] {
                    out.push((vec![part.clone()], false));
                }
            } else {
                out.push((merged.group, false));
                for parts in merged.refused {
                    out.push((parts, false));
                }
            }
        } else {
            // The single remainder takes the LINK event (scripts deferred)
            // and the anim update.
            sched.schedule_group_full_anim(std::slice::from_ref(new_root));
            out.push((vec![new_root.clone()], false));
        }
    }

    // The affectedGroups loop: the child-mask adjust, the storage delete (the
    // backup rewrite covers Ferroan's rows), the LINK event (scripts deferred)
    // and the full update on what the group holds now.
    for root_id in &affected {
        let Some(index) = working.iter().position(|(root, _)| root == root_id) else {
            continue;
        };
        let group = &mut working[index].1;
        if group.is_empty() {
            continue;
        }
        adjust_group(group, &mut sched);
        sched.schedule_group_full(group);
        out.push((group.clone(), true));
    }

    out.into_iter()
        .map(|(parts, carries_meta)| GroupPlan {
            schedules: sched.plans(&parts),
            parts,
            carries_meta,
        })
        .collect()
}

/// The working group that holds `id`, as its root or as a member.
fn working_index(working: &[(u32, Vec<ObjectPart>)], id: u32) -> Option<usize> {
    working
        .iter()
        .position(|(root, group)| *root == id || group.iter().any(|part| part.local_id == id))
}

/// `DelinkFromGroup`: take one part out of its group and make it the root of
/// a new group at its world transform. The group's remaining parts renumber.
/// C# hands the part the old root's `Rezzed` here (`SceneObjectGroup.cs`
/// 4632); the frame carries that stamp back over the commits with
/// `StoredScene::carry_rezzed` (Q707), and the part keeps its own
/// `CreationDate` (docs/found/Q71.md).
/// `AddNewSceneObject(group, true)` schedules the new group's update here;
/// the physics actor removal, `GiveDelinkedPartTheLinksetMotion` and the LINK
/// event stay on their rows (D147, scripts).
fn delink_part(group: &mut Vec<ObjectPart>, part_id: u32, sched: &mut Sched) -> Option<ObjectPart> {
    // The old root's frame, read before the part leaves.
    let root = group.first()?.clone();
    let index = group.iter().position(|part| part.local_id == part_id)?;
    let removed = group.remove(index);
    let world_pos = world_position(&removed, &root);
    let world_rot = world_rotation(&removed, &root);
    if group.len() == 1 {
        // A single part left numbers its root 0 again.
        group[0].link_num = 0;
    } else {
        // The remaining parts close the gap the removal left.
        for part in group.iter_mut() {
            if part.link_num > removed.link_num {
                part.link_num -= 1;
            }
        }
    }
    let mut new_part = removed;
    new_part.parent_id = 0;
    new_part.link_num = 0;
    new_part.group_position = world_pos;
    new_part.offset = [0.0; 3];
    new_part.rotation = world_rot;
    // `AddNewSceneObject(newGroup, true)`: the new group's update schedule.
    sched.schedule_group_update(std::slice::from_ref(&new_part));
    Some(new_part)
}

/// The `changed` mask one of Q507's link or unlink fires carries, by the pin's
/// own name for it (`Changed`, `SceneObjectPart.cs` 47-65): the LINK event the
/// fires in these bodies carry, and the POSITION event the merge's
/// repositioning rides. `LinkPartsToGroup` sets the absorbed root's
/// `OffsetPosition` property (`SceneObjectGroup.cs` 4392) and each absorbed
/// non-root through `LinkNonRootPart` (4842), and that setter fires POSITION
/// on every assignment, an unchanged value included
/// (`SceneObjectPart.cs` 969) — so a merge posts a POSITION per absorbed part,
/// root first, before the LINK event the body fires on the merged group. A
/// delink posts none: `DelinkFromGroup` repositions through the plain setters
/// (4625-4627).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LslFire {
    /// `Changed.LINK` (32).
    Link,
    /// `Changed.POSITION` (32768).
    Position,
}

/// One part an LSL link operation posts a `changed` event to, in the order the
/// pin posts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LslPost {
    /// The posted part's local id.
    pub part: u32,
    /// The mask the post carries.
    pub fire: LslFire,
}

impl LslPost {
    /// A LINK post — the fire the link and unlink bodies' own events carry.
    pub const fn link(part: u32) -> Self {
        Self {
            part,
            fire: LslFire::Link,
        }
    }

    /// A POSITION post — the merge's repositioning fire on one absorbed part.
    pub const fn position(part: u32) -> Self {
        Self {
            part,
            fire: LslFire::Position,
        }
    }
}

/// What `CreateLinkCore`'s `LinkToGroup(group2, insert: true)` leaves behind
/// (Q507): the surviving group with its schedules, and the posts the merge and
/// the body's event make. `CreateLinkCore` runs the same tail whatever the merge did
/// — `LinkPartsToGroup`'s capacity refusal is a logged debug line at the pin,
/// not an error the caller sees, and the refusal reports through the
/// diagnostics bound inside this plan — so the plan carries no refusal flag
/// for the handler to branch on: it posts, commits, offers and answers from
/// the group and the changed list either way.
#[derive(Clone, Debug)]
pub struct CreateLinkPlan {
    /// The surviving group: root first, in the group's storage order with the
    /// absorbed group's parts appended root-first, and the schedules the merge
    /// and the group-level full update leave on each part. The C# group object
    /// survives with its inventory metadata either way. When the capacity
    /// bound refused the link, this is the untouched parent with the full
    /// update's schedules alone.
    pub group: GroupPlan,
    /// The posts `CreateLinkCore`'s link makes, in post order: a POSITION per
    /// absorbed part as the merge repositions it (root first, the absorbed
    /// group's own order after), then the surviving group's LINK events — the
    /// parent's own first, the absorbed group's appended root-first. When the
    /// capacity bound refused the merge no part repositions and no POSITION
    /// posts; `CreateLinkCore` fires the LINK event whatever `LinkToGroup`
    /// did, refusal included, because the bound is a logged debug line inside
    /// `LinkPartsToGroup`, not an error the caller sees.
    pub changed: Vec<LslPost>,
}

/// `llCreateLink`'s link (Q507): `CreateLinkCore`'s
/// `group1.LinkToGroup(group2, true)` — the absorbed group's prims inserted
/// from link 2, the parent's own children moving up after them — with
/// `LinkPartsToGroup`'s capacity bound and nothing else of the viewer path's:
/// the deeded refusal, the sale reset, the keyframe stop and the anim-update
/// finally belong to `SceneGraph.LinkObjects`, which this call bypasses. The
/// child-mask adjust inside `LinkPartsToGroup` runs, and the group-level
/// `ScheduleGroupForFullUpdate` `CreateLinkCore` runs after the link runs
/// whether the merge did or not.
pub fn plan_create_link(
    parent: Vec<ObjectPart>,
    child: Vec<ObjectPart>,
    capacity: u32,
    clients: bool,
) -> CreateLinkPlan {
    let mut sched = Sched {
        clients,
        ..Sched::default()
    };
    let mut merged = parent;
    // The absorbed parts' ids, in the order the merge repositions them: the
    // absorbed root first (`LinkPartsToGroup`'s own `OffsetPosition` set) and
    // the absorbed group's other parts after, as `LinkNonRootPart` walks them.
    let mut absorbed: Vec<u32> = Vec::new();
    if merged.is_empty() || child.is_empty() {
        // The handler resolves both groups before it calls; an empty side
        // never merges.
    } else {
        let cap = effective_capacity(capacity);
        let would_be = (merged.len() + child.len()) as u64;
        if would_be > cap {
            // The bound is the pin's logged debug line inside
            // `LinkPartsToGroup`: the merge does not run, and `CreateLinkCore`
            // runs its tail — the event, the full update, the second — on the
            // untouched parent all the same.
            refuse(
                REGION_LINKSET_PRIMS,
                Kind::Hard,
                cap,
                would_be,
                "create-link",
            );
        } else {
            absorbed = child.iter().map(|part| part.local_id).collect();
            merge_one(&mut merged, child, &mut sched, true);
        }
    }
    // `CreateLinkCore`'s group-level full update, on the surviving group.
    sched.schedule_group_full(&merged);
    // The merge's repositioning fires first — a POSITION per absorbed part —
    // then the surviving group's LINK event on all of it, refusal included, as
    // `CreateLinkCore` fires whatever `LinkToGroup` did. A refused merge
    // repositions nothing, so it posts no POSITION.
    let changed: Vec<LslPost> = absorbed
        .iter()
        .map(|part| LslPost::position(*part))
        .chain(merged.iter().map(|part| LslPost::link(part.local_id)))
        .collect();
    let group = GroupPlan {
        schedules: sched.plans(&merged),
        parts: merged,
        // The surviving C# group object keeps its inventory metadata.
        carries_meta: true,
    };
    CreateLinkPlan { group, changed }
}

/// One LSL unlink operation's outcome (Q507): the groups it leaves behind, in
/// the pin's commit order, and the parts it fired `TriggerScriptChangedEvent(
/// Changed.LINK)` on, in post order. The frame commits each group and posts
/// each part in this order; a part the operation delinked and then re-linked
/// is posted twice, once per firing, as the pin posts it twice. The answer and
/// any sleep are the bodies' own — `BreakLinkCore` and `BreakAllLinksCore`
/// sleep only on the permission-refusal paths, and those never reach a plan.
#[derive(Clone, Debug)]
pub struct LslDelinkPlan {
    /// The groups the operation leaves behind: each delinked part's new solo
    /// group, in delink order, then the re-linked group the `LINK_ROOT` path
    /// makes when more than one child left, then the untouched remainder of
    /// the broken group (root first). A delinked part's group is new and
    /// starts without inventory metadata; the remainder keeps the broken
    /// group's.
    pub groups: Vec<GroupPlan>,
    /// The posts the operation's fires make, in post order. The single-part
    /// path fires each delinked part as it leaves (`DelinkFromGroup`'s
    /// `sendEvents`), then the broken group's own event on the parts it holds
    /// after; the `LINK_ROOT` path adds the re-link merges' POSITION per
    /// absorbed part and the re-linked group's parts on its event;
    /// `llBreakAllLinks` fires once per child — the leaving part, then the
    /// broken group's still-held parts — so a part can appear here more than
    /// once, as the pin delivers it more than once. Every post here is a LINK
    /// but the re-link's POSITIONs: a delink repositions through the plain
    /// setters and fires none.
    pub changed: Vec<LslPost>,
}

/// `llBreakLink` on one non-root part (Q507): `BreakLinkCore`'s default and
/// `LINK_THIS` paths — `parentGroup.DelinkFromGroup(childPrim, true)` and the
/// broken group's own `TriggerScriptChangedEvent(Changed.LINK)` on what it
/// holds after the part leaves. The LSL path runs the delink and the event
/// directly, not through `SceneGraph.DelinkObjects`: no permission gate, no
/// affected-group loop, no full-update schedule and no anim update on the
/// remainder — those are the viewer path's (Q71). The remainder keeps the
/// broken group's parts with the gap closed and takes no schedule of its own.
pub fn plan_lsl_break_part(group: Vec<ObjectPart>, part_id: u32, clients: bool) -> LslDelinkPlan {
    let mut sched = Sched {
        clients,
        ..Sched::default()
    };
    let mut working = group;
    let Some(new_part) = delink_part(&mut working, part_id, &mut sched) else {
        return LslDelinkPlan {
            groups: Vec::new(),
            changed: Vec::new(),
        };
    };
    // The delinked part's own event first, then the broken group's own on the
    // parts it holds now. A delink repositions through the plain setters, so
    // every post here is the LINK the fires carry.
    let mut changed = vec![LslPost::link(new_part.local_id)];
    changed.extend(working.iter().map(|part| LslPost::link(part.local_id)));
    let solo_schedules = sched.plans(std::slice::from_ref(&new_part));
    let remainder_schedules = sched.plans(&working);
    LslDelinkPlan {
        groups: vec![
            GroupPlan {
                parts: vec![new_part],
                schedules: solo_schedules,
                // The new group around the delinked part starts without any.
                carries_meta: false,
            },
            GroupPlan {
                parts: working,
                schedules: remainder_schedules,
                // The remainder keeps the broken group's.
                carries_meta: true,
            },
        ],
        changed,
    }
}

/// `llBreakLink(LINK_ROOT)` (Q507): `BreakLinkCore`'s root path — every child
/// delinks in link-number order, the broken group's own LINK event fires on
/// the root that remains, and when more than one child left the first of them
/// becomes the new root and the rest link into it, `LinkToGroup`'s
/// single-argument form appending rather than inserting. The re-linked group's
/// LINK event fires on all of it and the group-level full update schedules.
/// The children sort by link number before the delinks run, as the pin's
/// `parts.Sort` does; each re-link merge carries `LinkPartsToGroup`'s capacity
/// bound, and a group the bound refuses stays a solo of its own while the
/// event still fires on what merged. A group whose root has no children
/// returns the empty plan: the pin's `parts.Count == 0` return runs before
/// any delink or event.
pub fn plan_lsl_break_root(group: Vec<ObjectPart>, capacity: u32, clients: bool) -> LslDelinkPlan {
    let mut sched = Sched {
        clients,
        ..Sched::default()
    };
    let mut working = group;
    if working.len() < 2 {
        return LslDelinkPlan {
            groups: Vec::new(),
            changed: Vec::new(),
        };
    }
    // The children's ids in link-number order, as the pin's `parts.Sort`
    // fixes them before the delinks run. `working` still holds every one:
    // each leaves it as its own `DelinkFromGroup` runs, renumbering the rest.
    let mut child_ids: Vec<(i32, u32)> = working[1..]
        .iter()
        .map(|part| (part.link_num, part.local_id))
        .collect();
    child_ids.sort_by_key(|(link_num, _)| *link_num);
    let mut solos: Vec<ObjectPart> = Vec::new();
    let mut changed: Vec<LslPost> = Vec::new();
    for (_, child_id) in &child_ids {
        if let Some(new_part) = delink_part(&mut working, *child_id, &mut sched) {
            // The leaving part's own event, as it leaves.
            changed.push(LslPost::link(new_part.local_id));
            solos.push(new_part);
        }
    }
    // The broken group's own event, on the root that remains.
    changed.extend(working.iter().map(|part| LslPost::link(part.local_id)));
    let remainder = GroupPlan {
        schedules: sched.plans(&working),
        parts: working,
        carries_meta: true,
    };
    if solos.len() <= 1 {
        // The two-prim set: the child's solo stands on its own and the re-link
        // never runs.
        let groups = solos
            .into_iter()
            .map(|part| solo_group(part, &sched))
            .chain(std::iter::once(remainder))
            .collect();
        return LslDelinkPlan { groups, changed };
    }
    // The re-link: the first delinked child is the new root and the rest link
    // into it one `LinkToGroup` at a time, each past the capacity bound.
    let mut merged: Vec<ObjectPart> = vec![solos[0].clone()];
    let mut unmerged: Vec<ObjectPart> = Vec::new();
    for solo in &solos[1..] {
        let cap = effective_capacity(capacity);
        let would_be = (merged.len() + 1) as u64;
        if would_be > cap {
            refuse(
                REGION_LINKSET_PRIMS,
                Kind::Hard,
                cap,
                would_be,
                "break-root",
            );
            unmerged.push(solo.clone());
            continue;
        }
        // The merge repositions the solo it absorbs — its `OffsetPosition` set
        // fires POSITION on it — and the refused merge above repositions
        // nothing, as the capacity bound stops the merge before that set.
        changed.push(LslPost::position(solo.local_id));
        merge_one(&mut merged, vec![solo.clone()], &mut sched, false);
    }
    // The re-linked group's own event, on all of it, then the group-level
    // full update.
    changed.extend(merged.iter().map(|part| LslPost::link(part.local_id)));
    sched.schedule_group_full(&merged);
    let mut groups = Vec::new();
    groups.push(GroupPlan {
        schedules: sched.plans(&merged),
        parts: merged,
        // The re-linked group grew out of the first delinked part's new group
        // object, which started without any.
        carries_meta: false,
    });
    for solo in unmerged {
        groups.push(solo_group(solo, &sched));
    }
    groups.push(remainder);
    LslDelinkPlan { groups, changed }
}

/// `llBreakAllLinks` (Q507): `BreakAllLinksCore` — every child of a group of
/// two or more delinks in the group's own order (`parentGroup.Parts` minus the
/// root, as the pin walks the array). Each round delinks one child — whose own
/// scripts take the LINK event from `DelinkFromGroup`'s `sendEvents` — and
/// then fires the broken group's own LINK event on the parts it still holds:
/// the root, then the children that have not left yet, in the group's order.
/// The pin runs both fires once per child, so the root fires once per child,
/// and a child that leaves late fires once from every earlier round's group
/// event plus once from its own delink. No group-level full update runs on
/// any part here, unlike the `LINK_ROOT` path: the delinks' own new-group
/// schedules are all the operation leaves.
pub fn plan_lsl_break_all(group: Vec<ObjectPart>, clients: bool) -> LslDelinkPlan {
    let mut sched = Sched {
        clients,
        ..Sched::default()
    };
    let mut working = group;
    if working.len() < 2 {
        return LslDelinkPlan {
            groups: Vec::new(),
            changed: Vec::new(),
        };
    }
    let root_id = working[0].local_id;
    // The children's ids in the group's own order, as the pin walks
    // `parentGroup.Parts` minus the root. `working` still holds every one:
    // each leaves it as its own `DelinkFromGroup` runs, renumbering the rest.
    let child_ids: Vec<u32> = working[1..].iter().map(|part| part.local_id).collect();
    let mut solos: Vec<ObjectPart> = Vec::new();
    let mut changed: Vec<LslPost> = Vec::new();
    for (index, child_id) in child_ids.iter().enumerate() {
        let Some(new_part) = delink_part(&mut working, *child_id, &mut sched) else {
            continue;
        };
        // `DelinkFromGroup`'s own event on the part as it leaves...
        changed.push(LslPost::link(new_part.local_id));
        // ...then the broken group's own event on the parts it holds now:
        // the root and the children that have not left yet.
        changed.push(LslPost::link(root_id));
        changed.extend(child_ids[index + 1..].iter().map(|id| LslPost::link(*id)));
        solos.push(new_part);
    }
    let mut groups: Vec<GroupPlan> = solos
        .into_iter()
        .map(|part| solo_group(part, &sched))
        .collect();
    groups.push(GroupPlan {
        schedules: sched.plans(&working),
        parts: working,
        carries_meta: true,
    });
    LslDelinkPlan { groups, changed }
}

/// One delinked part as the group the operation leaves around it: the new
/// group object `DelinkFromGroup`'s `AddNewSceneObject` stood up, with the
/// schedules accumulated on the part so far.
fn solo_group(part: ObjectPart, sched: &Sched) -> GroupPlan {
    let schedules = sched.plans(std::slice::from_ref(&part));
    GroupPlan {
        parts: vec![part],
        schedules,
        // A new group around a delinked part starts without any.
        carries_meta: false,
    }
}

/// What duplicating one source group leaves behind, as `Scene.DuplicateObject`
/// runs `SceneGraph.DuplicateObject` after `CanDuplicateObject` admitted it.
/// The frame resolves the source parts, checks the permission and the region
/// bound, and folds the packet's group id through its membership cache.
/// `propagate` is the configured `propagate_permissions` flag, `bypass` stands
/// in for `Permissions.BypassPermissions()`, and the id generators hand out
/// the `AllocateLocalId` and `UUID.Random` values in the C#'s order: the root's
/// local id and uuid, then the root's item ids, then each non-root in link
/// order. The copy persists: `Copy(true)` attaches it to the backup.
#[allow(clippy::too_many_arguments)]
pub fn plan_duplicate(
    source: &[ObjectPart],
    offset: [f32; 3],
    agent: Uuid,
    group_id: Uuid,
    create_selected: bool,
    propagate: bool,
    bypass: bool,
    mut uuid: impl FnMut() -> Uuid,
    mut local_id: impl FnMut() -> u32,
    clients: bool,
) -> DuplicatePlan {
    if source.is_empty() {
        return DuplicatePlan {
            parts: Vec::new(),
            schedules: Vec::new(),
            selected: false,
        };
    }
    let mut sched = Sched {
        clients,
        ..Sched::default()
    };
    let owner = source[0].owner_id;
    let group_of = source[0].group_id;
    // `CopyRootPart` first: the root's copy takes a fresh local id and uuid
    // and the group's owner and group, its velocity zeroes, and its masks
    // trim for a user-exposed copy.
    let mut root = copy_part(&source[0], owner, group_of, &mut uuid, &mut local_id);
    root.link_num = source[0].link_num;
    root.velocity = [0.0; 3];
    trim_permissions(&mut root);
    // `partList.Sort` by LinkNum: the non-roots follow in link order, each
    // taking the new root as its parent. The memberwise clone keeps the
    // source root's `ParentID`, zero on a root, and every other transform,
    // velocity, flag, sale and `Rezzed` value.
    let mut sorted = source.to_vec();
    sorted.sort_by_key(|part| part.link_num);
    let mut parts = vec![root];
    for part in &sorted {
        if part.uuid == source[0].uuid {
            continue;
        }
        let mut child = copy_part(part, owner, group_of, &mut uuid, &mut local_id);
        child.link_num = part.link_num;
        child.parent_id = parts[0].local_id;
        parts.push(child);
    }
    // `SceneObjectGroup.Copy` ends with the group's update schedule, the first
    // of the two the duplicate takes.
    sched.schedule_group_update(&parts);
    // `copy.AbsolutePosition += offset`: the root's group position moves; the
    // children ride along through the root. C# stamps the copy's root
    // `Rezzed = UtcNow` and `RezzerID = AgentID` here and keeps its
    // `CreationDate`; Ferroan models no rezzed date, so the rezzer lands and
    // the creation date stays the source's (docs/found/Q71.md).
    parts[0].group_position = add(parts[0].group_position, offset);
    parts[0].rezzer_id = agent;
    if owner != agent {
        // `SetOwner`: every part takes the agent and the folded rez group,
        // keeping the previous owner as the last owner when owner and group
        // differ; the next-owner masks apply unless permissions are bypassed;
        // and the root schedules its full update. `TriggerOwnerOrGroupChanged`
        // stays with the script events.
        for part in parts.iter_mut() {
            if part.group_id != part.owner_id {
                part.last_owner_id = part.owner_id;
            }
            part.owner_id = agent;
            part.group_id = group_id;
        }
        if !bypass {
            apply_next_owner(&mut parts);
        }
        sched.schedule_full(&[parts[0].local_id]);
        // `PropagatePermissions` sits inside the ownership change: an agent
        // duplicating their own prim keeps the copy's masks untouched
        // (fixtures/link, duplicate-own-solo). Every item takes the agent,
        // keeping the previous owner, and the next-owner masks apply per
        // part. The OWNER script events stay with scripts.
        if propagate && !bypass {
            for part in parts.iter_mut() {
                change_inventory_owner(part, agent);
                apply_next_owner(std::slice::from_mut(part));
            }
        }
    }
    // `SceneGraph.DuplicateObject` ends with the second schedule.
    sched.schedule_group_update(&parts);
    DuplicatePlan {
        schedules: sched.plans(&parts),
        parts,
        selected: create_selected,
    }
}

/// `SceneObjectPart.Copy` for one part: a fresh uuid and local id, the group's
/// owner and group, the sale and transforms and velocities kept, a new
/// inventory with fresh item ids, and a cloned linkset. The wire CRC lives in
/// the update block the frame builds; C# seeds it with raw ticks there too.
fn copy_part(
    part: &ObjectPart,
    owner: Uuid,
    group: Uuid,
    uuid: &mut impl FnMut() -> Uuid,
    local_id: &mut impl FnMut() -> u32,
) -> ObjectPart {
    let mut dupe = part.clone();
    // C# draws the part's uuid twice — once in `Copy` and once in `ResetIDs` —
    // and only the second draw survives, so one draw stands in. The local id
    // is allocated before `Copy` runs, as the C# argument evaluates first.
    dupe.local_id = local_id();
    dupe.uuid = uuid();
    dupe.owner_id = owner;
    dupe.group_id = group;
    // `LastOwnerID`: the owner when owner and group differ, the source's
    // otherwise. The selection clears on the copy; Ferroan keeps selection
    // outside the part.
    dupe.last_owner_id = if owner != group {
        owner
    } else {
        part.last_owner_id
    };
    // The new inventory starts at serial 0, which Ferroan spells `None`.
    dupe.inventory_serial = None;
    reset_item_ids(&mut dupe, uuid);
    dupe
}

/// `SceneObjectPartInventory.ResetInventoryIDs` through
/// `TaskInventoryItem.ResetIDs`: every item takes a fresh id with the new part
/// as its parent, and the inventory serial steps. The `OldItemID` and
/// `LoadedItemID` shuffle Ferroan's item record does not keep. The step wraps
/// at the type's maximum, as the pin's unchecked `uint` `++` does (Q71).
fn reset_item_ids(part: &mut ObjectPart, uuid: &mut impl FnMut() -> Uuid) {
    if part.items.is_empty() {
        return;
    }
    let part_id = part.uuid;
    for item in &mut part.items {
        item.item_id = uuid();
        item.parent_part_id = part_id;
        item.parent_id = part_id;
    }
    part.inventory_serial = Some(part.inventory_serial.unwrap_or(0).wrapping_add(1));
}

/// `SceneObjectPartInventory.ChangeInventoryOwner`: every item takes the new
/// owner, keeping the previous one, and the inventory serial steps, wrapping
/// as the pin's unchecked increment does (Q71).
fn change_inventory_owner(part: &mut ObjectPart, owner: Uuid) {
    if part.items.is_empty() {
        return;
    }
    for item in &mut part.items {
        if owner != item.owner_id {
            item.last_owner_id = item.owner_id;
        }
        item.owner_id = owner;
    }
    part.inventory_serial = Some(part.inventory_serial.unwrap_or(0).wrapping_add(1));
}

/// `SceneObjectPart.TrimPermissions` on the copied root: the masks keep only
/// what a user-exposed copy may carry.
fn trim_permissions(part: &mut ObjectPart) {
    use ferroan_types::{PERM_ALL, PERM_ALL_AND_EXPORT};
    part.base_mask &= PERM_ALL_AND_EXPORT;
    part.owner_mask &= PERM_ALL_AND_EXPORT;
    part.group_mask &= PERM_ALL;
    part.everyone_mask &= PERM_ALL_AND_EXPORT;
    part.next_owner_mask &= PERM_ALL;
}

/// `SceneObjectPart.GetWorldPosition`: a root stands at its group position, a
/// member at the root's group position plus its offset turned by the root's
/// rotation.
fn world_position(part: &ObjectPart, root: &ObjectPart) -> [f32; 3] {
    if part.parent_id == 0 {
        part.group_position
    } else {
        add(root.group_position, rotate_vec(part.offset, root.rotation))
    }
}

/// `SceneObjectPart.GetWorldRotation`.
fn world_rotation(part: &ObjectPart, root: &ObjectPart) -> [f32; 4] {
    if part.parent_id == 0 {
        part.rotation
    } else {
        quat_mul(root.rotation, part.rotation)
    }
}

/// `Shape.MeshFlagEntry`: the group root decides whether a full update carries
/// the animations bit.
fn mesh_entry(root: &ObjectPart) -> bool {
    crate::xml::shape_update_entries(&root.shape.extra_params).0
}

/// `Quaternion.Conjugate`.
fn conj(rotation: [f32; 4]) -> [f32; 4] {
    [-rotation[0], -rotation[1], -rotation[2], rotation[3]]
}

/// `Vector3 + Vector3`.
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `Vector3 - Vector3`.
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A blank part with a uuid and local id derived from `id`, owned by
    /// `owner`, at the origin.
    fn part(id: u32, owner: Uuid) -> ObjectPart {
        let mut built = crate::xml::blank_part();
        built.local_id = id;
        built.uuid = Uuid::from_u128(u128::from(id) * 7919);
        built.owner_id = owner;
        built
    }

    fn owner() -> Uuid {
        Uuid::from_u128(0xA11)
    }

    fn stranger() -> Uuid {
        Uuid::from_u128(0xB22)
    }

    /// A group around `ids[0]`, every part at the origin, numbered the way
    /// the C# leaves a live linkset: a solo root 0, a merged root 1 and the
    /// parts after it 2 up. `DelinkObjects` reads `LinkNum < 2` as the root.
    fn group(ids: &[u32], owner: Uuid) -> Vec<ObjectPart> {
        ids.iter()
            .enumerate()
            .map(|(index, id)| {
                let mut built = part(*id, owner);
                built.link_num = if ids.len() == 1 {
                    0
                } else if index == 0 {
                    1
                } else {
                    index as i32 + 1
                };
                if index > 0 {
                    built.parent_id = ids[0];
                }
                built
            })
            .collect()
    }

    /// 180 degrees around Z: exact in binary floating point, so the transform
    /// round trips compare equal.
    fn half_turn() -> [f32; 4] {
        [0.0, 0.0, 1.0, 0.0]
    }

    fn idle_motion() -> crate::KeyframeMotion {
        let frame = crate::Keyframe {
            position: None,
            rotation: None,
            start_rotation: [0.0, 0.0, 0.0, 1.0],
            time_ms: 0,
            time_total: 0,
            angular_velocity: [0.0; 3],
            start_position: [0.0; 3],
        };
        crate::KeyframeMotion {
            serialized_position: [0.0; 3],
            base_position: [0.0; 3],
            base_rotation: [0.0, 0.0, 0.0, 1.0],
            current_frame: frame,
            frames: Vec::new(),
            keyframes: None,
            mode: 0,
            data: 0,
            running: false,
            iterations: 0,
            skip_loops: 0,
        }
    }

    fn steps_of(plans: &[PartPlan], id: u32) -> &PartPlan {
        plans.iter().find(|plan| plan.local_id == id).expect("plan")
    }

    #[test]
    fn an_absorbed_root_keeps_its_world_pose_and_takes_the_parent_frame() {
        let parent = vec![part(1, owner())];
        let mut child = group(&[2, 3], owner());
        child[0].group_position = [10.0, 0.0, 0.0];
        let plan = plan_link(parent, vec![child], 0, true);
        assert_eq!(plan.refused.len(), 0);
        assert_eq!(plan.group.parts.len(), 3);
        let root = &plan.group.parts[0];
        let absorbed = &plan.group.parts[1];
        // The parent root numbers 1 once its group holds more than one part.
        assert_eq!(root.link_num, 1);
        assert_eq!(absorbed.link_num, 2);
        assert_eq!(absorbed.parent_id, 1);
        assert_eq!(absorbed.group_position, root.group_position);
        // The world pose survives the move into the parent's frame.
        assert_eq!(world_position(absorbed, root), [10.0, 0.0, 0.0]);
        // The sale reset ran on the collected root.
        assert_eq!(absorbed.sale_type, 0);
        assert_eq!(absorbed.sale_price, SALE_RESET_PRICE);
        // The finally schedules ran on both parts.
        assert!(plan.group.schedules.iter().all(|scheduled| scheduled.sent));
    }

    #[test]
    fn a_child_part_keeps_its_world_pose_under_the_new_root() {
        let parent = vec![part(1, owner())];
        let mut child = group(&[2, 3], owner());
        child[0].group_position = [10.0, 0.0, 0.0];
        child[0].rotation = half_turn();
        child[1].offset = [2.0, 0.0, 0.0];
        child[1].rotation = half_turn();
        let plan = plan_link(parent, vec![child], 0, true);
        let parts = &plan.group.parts;
        assert_eq!(parts.len(), 3);
        let root = &parts[0];
        let child_part = &parts[2];
        assert_eq!(child_part.link_num, 3);
        assert_eq!(child_part.parent_id, 1);
        // The world pose the child held before the link survives: the old root
        // turned the offset a half turn, so the part stands at [8, 0, 0] with
        // the two half turns composed.
        assert_eq!(world_position(child_part, root), [8.0, 0.0, 0.0]);
        assert_eq!(
            world_rotation(child_part, root),
            quat_mul(half_turn(), half_turn())
        );
    }

    #[test]
    fn the_absorbed_phantom_is_lost_to_a_plain_parent() {
        let parent = vec![part(1, owner())];
        let mut child = group(&[2], owner());
        child[0].flags |= PHANTOM;
        let plan = plan_link(parent, vec![child], 0, true);
        let absorbed = &plan.group.parts[1];
        // The first `UpdatePrimFlags` keeps the phantom; the second aligns the
        // part to the parent root and clears it (docs/found/Q71.md).
        assert_eq!(absorbed.flags & PHANTOM, 0);
        // One align call changed flags, and the finally's anim update ran.
        assert_eq!(steps_of(&plan.group.schedules, 2).steps, 2);
    }

    #[test]
    fn the_absorbed_phantom_survives_a_phantom_parent() {
        let mut parent = vec![part(1, owner())];
        parent[0].flags |= PHANTOM;
        let mut child = group(&[2], owner());
        child[0].flags |= PHANTOM;
        let plan = plan_link(parent, vec![child], 0, true);
        assert_ne!(plan.group.parts[1].flags & PHANTOM, 0);
        // Neither align call changed anything: only the finally's anim update
        // and the adjust's root schedule ran.
        assert_eq!(steps_of(&plan.group.schedules, 2).steps, 1);
    }

    #[test]
    fn a_deeded_parent_refuses_before_the_lock() {
        let mut parent = vec![part(1, owner())];
        parent[0].group_id = owner();
        let child = group(&[2], owner());
        let plan = plan_link(parent, vec![child], 0, true);
        // The parent survives alone — its keyframe cleared, nothing collected,
        // nothing scheduled — and the child group is not part of the plan at
        // all: it keeps its sale and its state untouched in the store.
        assert_eq!(plan.refused.len(), 0);
        assert_eq!(plan.group.parts.len(), 1);
        assert_eq!(plan.group.parts[0].local_id, 1);
        assert!(
            plan.group
                .schedules
                .iter()
                .all(|scheduled| scheduled.steps == 0 && !scheduled.sent)
        );
    }

    #[test]
    fn a_child_of_another_owner_survives_with_its_sale_cleared() {
        let parent = vec![part(1, owner())];
        let mut mine = group(&[2], owner());
        mine[0].sale_type = 3;
        let theirs = group(&[3], stranger());
        let plan = plan_link(parent, vec![mine, theirs], 0, true);
        assert_eq!(plan.group.parts.len(), 2);
        assert_eq!(plan.refused.len(), 1);
        let refused = &plan.refused[0].parts[0];
        assert_eq!(refused.local_id, 3);
        assert_eq!(refused.sale_type, 0);
        assert_eq!(refused.sale_price, SALE_RESET_PRICE);
        // The refused group took no schedules of its own.
        assert!(plan.refused[0].schedules.iter().all(|plan| plan.steps == 0));
    }

    #[test]
    fn the_capacity_bound_refuses_the_child() {
        let parent = vec![part(1, owner())];
        let child = group(&[2, 3], owner());
        // One parent plus a two-part child is three parts: over the bound of
        // two.
        let plan = plan_link(parent, vec![child], 2, true);
        assert_eq!(plan.group.parts.len(), 1);
        assert_eq!(plan.refused.len(), 1);
        assert_eq!(plan.refused[0].parts.len(), 2);
        assert_eq!(plan.refused[0].parts[0].sale_type, 0);
        assert_eq!(plan.refused[0].parts[0].sale_price, SALE_RESET_PRICE);
    }

    #[test]
    fn the_child_landing_exactly_at_the_capacity_merges() {
        let parent = vec![part(1, owner())];
        let child = group(&[2, 3], owner());
        // One parent plus a two-part child is three parts: exactly at the
        // bound of three. The refusal reads `>`, so the child merges.
        let plan = plan_link(parent, vec![child], 3, true);
        assert_eq!(plan.group.parts.len(), 3);
        assert!(plan.refused.is_empty());
    }

    #[test]
    fn a_group_listed_through_two_parts_merges_once() {
        let parent = vec![part(1, owner())];
        let child = group(&[2, 3], owner());
        // The C# collects the child group once per listed part; Ferroan dedupes
        // by root, so the second listing changes nothing.
        let plan = plan_link(parent, vec![child.clone(), child], 0, true);
        assert_eq!(plan.group.parts.len(), 3);
        assert_eq!(plan.refused.len(), 0);
        let nums: Vec<i32> = plan.group.parts.iter().map(|part| part.link_num).collect();
        assert_eq!(nums, vec![1, 2, 3]);
    }

    #[test]
    fn a_keyframe_clears_on_the_parent_before_the_deeded_refusal() {
        let mut parent = vec![part(1, owner())];
        parent[0].keyframe = Some(idle_motion());
        let child = group(&[2], owner());
        let plan = plan_link(parent, vec![child], 0, true);
        assert_eq!(plan.group.parts[0].keyframe, None);
    }

    #[test]
    fn no_clients_steps_the_crc_but_leaves_the_word_clear() {
        let parent = vec![part(1, owner())];
        let child = group(&[2], owner());
        let plan = plan_link(parent, vec![child], 0, false);
        // The part-level schedules still step; only the words wait for a
        // client.
        assert!(
            plan.group
                .schedules
                .iter()
                .any(|scheduled| scheduled.steps > 0)
        );
        assert!(
            plan.group
                .schedules
                .iter()
                .all(|scheduled| !scheduled.sent && !scheduled.anim)
        );
    }

    #[test]
    fn delink_makes_a_solo_at_the_world_pose() {
        let mut root = part(1, owner());
        root.group_position = [4.0, 0.0, 0.0];
        root.creation_date = 111;
        root.link_num = 1;
        let mut child = part(2, owner());
        child.parent_id = 1;
        child.link_num = 2;
        child.offset = [2.0, 0.0, 0.0];
        child.creation_date = 222;
        let inputs = vec![DelinkInput {
            part: child.clone(),
            group: Rc::from(vec![root, child]),
        }];
        let plans = plan_delink(&inputs, 0, true);
        // The delinked child becomes its own group.
        let solo = plans
            .iter()
            .find(|plan| plan.parts.len() == 1 && !plan.carries_meta)
            .expect("solo");
        let new_part = &solo.parts[0];
        assert_eq!(new_part.local_id, 2);
        assert_eq!(new_part.group_position, [6.0, 0.0, 0.0]);
        assert_eq!(new_part.offset, [0.0; 3]);
        assert_eq!(new_part.parent_id, 0);
        assert_eq!(new_part.link_num, 0);
        // The part keeps its own creation date; C# carries the old root's
        // `Rezzed`, which Ferroan does not model (docs/found/Q71.md).
        assert_eq!(new_part.creation_date, 222);
        // The solo takes the new-group schedule and the anim update: two steps,
        // sent, no animations bit without animations.
        let plan = &solo.schedules[0];
        assert_eq!(plan.steps, 2);
        assert!(plan.sent && !plan.anim);
        // The remainder is the original group, renumbered, with its metadata.
        let remainder = plans
            .iter()
            .find(|plan| plan.carries_meta)
            .expect("remainder");
        assert_eq!(remainder.parts.len(), 1);
        assert_eq!(remainder.parts[0].local_id, 1);
        assert_eq!(remainder.parts[0].link_num, 0);
    }

    #[test]
    fn delink_renumbering_closes_the_gap() {
        let inputs = vec![DelinkInput {
            part: part(3, owner()),
            group: Rc::from(group(&[1, 2, 3, 4], owner())),
        }];
        let plans = plan_delink(&inputs, 0, true);
        let solo = plans
            .iter()
            .find(|plan| plan.parts.len() == 1 && !plan.carries_meta)
            .expect("solo");
        assert_eq!(solo.parts[0].link_num, 0);
        let remainder = plans
            .iter()
            .find(|plan| plan.carries_meta)
            .expect("remainder");
        let nums: Vec<i32> = remainder.parts.iter().map(|part| part.link_num).collect();
        // Part 4 drops from 4 to 3; the root keeps its number.
        assert_eq!(nums, vec![1, 2, 3]);
    }

    #[test]
    fn delink_of_a_solo_does_nothing() {
        let inputs = vec![DelinkInput {
            part: part(1, owner()),
            group: Rc::from(group(&[1], owner())),
        }];
        let plans = plan_delink(&inputs, 0, true);
        assert!(plans.is_empty());
    }

    #[test]
    fn an_empty_remainder_breaks_the_root_loop() {
        // Root and both children requested: the children delink first, then the
        // root's remainder is empty and the C# `break` quirk leaves the loop.
        let shared: Rc<[ObjectPart]> = Rc::from(group(&[1, 2, 3], owner()));
        let plans = plan_delink(
            &[
                DelinkInput {
                    part: shared[1].clone(),
                    group: Rc::clone(&shared),
                },
                DelinkInput {
                    part: shared[2].clone(),
                    group: Rc::clone(&shared),
                },
                DelinkInput {
                    part: shared[0].clone(),
                    group: Rc::clone(&shared),
                },
            ],
            0,
            true,
        );
        // The two children are solos; the root stays in the affected group,
        // scheduled by the affected loop.
        assert_eq!(plans.len(), 3);
        let remainder = plans
            .iter()
            .find(|plan| plan.carries_meta)
            .expect("remainder");
        assert_eq!(remainder.parts.len(), 1);
        assert_eq!(remainder.parts[0].local_id, 1);
        assert!(remainder.schedules.iter().all(|plan| plan.steps > 0));
    }

    #[test]
    fn a_root_delink_relinks_the_remainder() {
        // A three-part group, the root requested: the two children delink into
        // solos, then re-link under the first, whose word was cleared.
        let shared = group(&[1, 2, 3], owner());
        let plans = plan_delink(
            &[DelinkInput {
                part: shared[0].clone(),
                group: Rc::from(shared),
            }],
            0,
            true,
        );
        let merged = plans
            .iter()
            .find(|plan| plan.parts.len() == 2)
            .expect("relinked");
        assert_eq!(merged.parts[0].local_id, 2);
        let nums: Vec<i32> = merged.parts.iter().map(|part| part.link_num).collect();
        assert_eq!(nums, vec![1, 2]);
        // The re-linked parts take their words from the re-link finally.
        assert!(merged.schedules.iter().all(|plan| plan.sent));
        // The root's group survives as the affected remainder, solo.
        let remainder = plans
            .iter()
            .find(|plan| plan.carries_meta)
            .expect("remainder");
        assert_eq!(remainder.parts.len(), 1);
        assert_eq!(remainder.parts[0].local_id, 1);
    }

    #[test]
    fn a_deeded_remainder_stays_delinked_as_solos() {
        // The pin's re-link calls `LinkObjects(newRoot, newSet)` (SceneGraph.cs
        // 2105), and its deeded exit — `OwnerID == GroupID`, 1951–1953 —
        // returns before the collection and the lock: the parts the delink
        // already detached stay solo, and the re-link schedules nothing (Q71).
        let deeded = owner();
        let mut shared = group(&[1, 2, 3], deeded);
        for part in &mut shared {
            part.group_id = deeded;
        }
        let plans = plan_delink(
            &[DelinkInput {
                part: shared[0].clone(),
                group: Rc::from(shared),
            }],
            0,
            true,
        );
        // No merged group survives: the new root and both remainders are solo.
        assert!(plans.iter().all(|plan| plan.parts.len() == 1));
        let mut ids: Vec<u32> = plans
            .iter()
            .flat_map(|plan| plan.parts.iter().map(|part| part.local_id))
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    #[test]
    fn a_relink_resets_the_sale_the_remainder_carried() {
        // The pin's collection resets every collected child root's sale
        // (SceneGraph.cs 1970–1976) before the merge, and the re-link's
        // children are the remainder solos: the absorbed part's sale resets
        // while the new root — the parent, never collected — keeps its own
        // (Q71).
        let mut shared = group(&[1, 2, 3], owner());
        shared[1].sale_type = 2;
        shared[1].sale_price = 300;
        shared[2].sale_type = 2;
        shared[2].sale_price = 500;
        let plans = plan_delink(
            &[DelinkInput {
                part: shared[0].clone(),
                group: Rc::from(shared),
            }],
            0,
            true,
        );
        let merged = plans
            .iter()
            .find(|plan| plan.parts.len() == 2)
            .expect("relinked");
        // The new root (part 2) is the re-link's parent: its sale stands.
        assert_eq!(merged.parts[0].local_id, 2);
        assert_eq!(
            (merged.parts[0].sale_type, merged.parts[0].sale_price),
            (2, 300)
        );
        // The absorbed child (part 3) was a collected solo root: reset.
        assert_eq!(
            (merged.parts[1].sale_type, merged.parts[1].sale_price),
            (0, SALE_RESET_PRICE)
        );
    }

    #[test]
    fn a_child_takes_the_old_roots_last_owner_and_rezzer() {
        let mut full = group(&[1, 2], owner());
        full[0].last_owner_id = stranger();
        full[0].rezzer_id = stranger();
        full[1].last_owner_id = Uuid::nil();
        full[1].rezzer_id = Uuid::nil();
        let plans = plan_delink(
            &[DelinkInput {
                part: full[1].clone(),
                group: Rc::from(full),
            }],
            0,
            true,
        );
        let solo = plans
            .iter()
            .find(|plan| plan.parts.len() == 1 && !plan.carries_meta)
            .expect("solo");
        assert_eq!(solo.parts[0].last_owner_id, stranger());
        assert_eq!(solo.parts[0].rezzer_id, stranger());
    }

    #[test]
    fn a_duplicate_takes_fresh_ids_and_keeps_the_groups_owner() {
        let mut source = group(&[5, 6], owner());
        source[0].sale_type = 3;
        source[0].sale_price = 250;
        let mut next_uuid = 1000u128;
        let mut next_id = 500u32;
        let plan = plan_duplicate(
            &source,
            [1.0, 0.0, 0.0],
            owner(),
            Uuid::nil(),
            false,
            false,
            false,
            || {
                next_uuid += 1;
                Uuid::from_u128(next_uuid)
            },
            || {
                next_id += 1;
                next_id
            },
            true,
        );
        assert_eq!(plan.parts.len(), 2);
        let root = &plan.parts[0];
        let child = &plan.parts[1];
        // Fresh ids in the C#'s order: root local id, root uuid, child local
        // id, child uuid.
        assert_eq!(root.local_id, 501);
        assert_eq!(child.local_id, 502);
        assert_ne!(root.uuid, source[0].uuid);
        assert_ne!(child.uuid, source[1].uuid);
        // The offset moved the root; the children ride along.
        assert_eq!(
            root.group_position,
            add(source[0].group_position, [1.0, 0.0, 0.0])
        );
        // The copy keeps the source's creation date; C#'s `Rezzed = UtcNow`
        // has no Ferroan counterpart, and only the root takes the duplicating
        // agent as its rezzer (docs/found/Q71.md).
        assert_eq!(root.creation_date, source[0].creation_date);
        assert_eq!(root.rezzer_id, owner());
        assert_eq!(child.rezzer_id, source[1].rezzer_id);
        // The sale copied, not reset.
        assert_eq!(root.sale_type, 3);
        assert_eq!(root.sale_price, 250);
        // The root's velocity zeroed; the child's copied.
        assert_eq!(root.velocity, [0.0; 3]);
        assert_eq!(child.velocity, source[1].velocity);
        // The child took the new root as its parent and kept its link number.
        assert_eq!(child.parent_id, root.local_id);
        assert_eq!(child.link_num, source[1].link_num);
        // The owner is the agent: no SetOwner, so both schedules are the two
        // group updates.
        assert!(
            plan.schedules
                .iter()
                .all(|plan| plan.steps == 2 && plan.sent)
        );
    }

    #[test]
    fn a_duplicate_of_another_owners_object_reparents_and_trims() {
        let mut source = group(&[5], owner());
        source[0].base_mask = ferroan_types::PERM_ALL;
        source[0].owner_mask = ferroan_types::PERM_ALL;
        source[0].next_owner_mask = ferroan_types::PERM_COPY;
        let rez_group = Uuid::from_u128(0x610);
        let plan = plan_duplicate(
            &source,
            [0.0; 3],
            stranger(),
            rez_group,
            false,
            false,
            false,
            || Uuid::from_u128(1),
            || 900,
            true,
        );
        let root = &plan.parts[0];
        // The copy belongs to the duplicating agent and the folded rez group.
        assert_eq!(root.owner_id, stranger());
        assert_eq!(root.group_id, rez_group);
        // Owner and group differ, so the last owner is the source's owner.
        assert_eq!(root.last_owner_id, owner());
        // The root's masks trimmed, then the next-owner masks applied: both the
        // base and the owner mask keep only what the next-owner mask carries.
        assert_eq!(root.base_mask, ferroan_types::PERM_COPY);
        assert_eq!(root.owner_mask, ferroan_types::PERM_COPY);
        // The root took the third schedule: SetOwner's full update.
        assert_eq!(plan.schedules[0].steps, 3);
    }

    #[test]
    fn a_duplicate_resets_item_ids_and_owners() {
        let mut source = group(&[5], owner());
        let mut item = crate::xml::blank_item(0);
        item.item_id = Uuid::from_u128(42);
        item.parent_part_id = source[0].uuid;
        item.parent_id = source[0].uuid;
        item.owner_id = owner();
        source[0].items = vec![item];
        source[0].inventory_serial = Some(4);
        let mut draws = 0u128;
        let plan = plan_duplicate(
            &source,
            [0.0; 3],
            owner(),
            Uuid::nil(),
            false,
            false,
            false,
            || {
                draws += 1;
                Uuid::from_u128(9000 + draws)
            },
            || 901,
            true,
        );
        let root = &plan.parts[0];
        // The root's uuid is the first draw; the item takes the second, with
        // the new part as its parent.
        assert_eq!(root.uuid, Uuid::from_u128(9001));
        assert_eq!(root.items.len(), 1);
        assert_eq!(root.items[0].item_id, Uuid::from_u128(9002));
        assert_eq!(root.items[0].parent_part_id, root.uuid);
        assert_eq!(root.items[0].parent_id, root.uuid);
        // A fresh inventory: the serial restarts at one.
        assert_eq!(root.inventory_serial, Some(1));
        // The item kept its owner.
        assert_eq!(root.items[0].owner_id, owner());
        // The owner is the agent: no SetOwner, two steps.
        assert_eq!(plan.schedules[0].steps, 2);
        assert_eq!(plan.schedules[0].local_id, root.local_id);
    }

    /// The serial step wraps at the type's maximum, as the pin's unchecked
    /// `uint` `++` does. The frame's callers hand these functions a copy
    /// whose serial was just reset, so the wrap is a guard for the next
    /// caller rather than a path a stored row reaches today (Q71).
    #[test]
    fn the_inventory_serial_steps_wrap_as_the_pins_unchecked_increment() {
        let mut part = group(&[5], owner()).remove(0);
        let item = crate::xml::blank_item(0);
        part.items = vec![item];

        part.inventory_serial = Some(u32::MAX);
        reset_item_ids(&mut part, &mut || Uuid::from_u128(9));
        assert_eq!(part.inventory_serial, Some(0));

        part.inventory_serial = Some(u32::MAX);
        change_inventory_owner(&mut part, stranger());
        assert_eq!(part.inventory_serial, Some(0));
    }

    /// The runtime bound reads the D42 hard cap when the setting is zero or
    /// below, and the configured value unchanged when it is positive (Q71).
    #[test]
    fn the_runtime_link_capacity_reads_the_hard_cap_when_the_setting_is_zero() {
        assert_eq!(effective_capacity(0), MAX_LINKSET_PRIMS);
        assert_eq!(effective_capacity(7), 7);
    }

    /// A configured capacity above the D42 hard cap clamps to it: the store
    /// refuses to reload and the backup refuses to write a linkset past the
    /// cap, so the runtime bound never sits above it (Q71 review FIX).
    #[test]
    fn a_configured_capacity_above_the_hard_cap_clamps_to_it() {
        assert_eq!(
            effective_capacity(MAX_LINKSET_PRIMS as u32),
            MAX_LINKSET_PRIMS
        );
        assert_eq!(
            effective_capacity(MAX_LINKSET_PRIMS as u32 + 1),
            MAX_LINKSET_PRIMS
        );
        assert_eq!(effective_capacity(20_000), MAX_LINKSET_PRIMS);
        assert_eq!(effective_capacity(u32::MAX), MAX_LINKSET_PRIMS);
        // Below the cap the configured value stands, unchanged.
        assert_eq!(
            effective_capacity(MAX_LINKSET_PRIMS as u32 - 1),
            MAX_LINKSET_PRIMS - 1
        );
    }

    /// The clamp reaches the merge: a configured capacity past the hard cap
    /// still refuses a child that would take the merged group over it, where
    /// the unclamped value merged it — the review's failure was a merged
    /// 10,001-part linkset persisted, then refused on load by the store's own
    /// bound. Exactly at the cap the child merges, so the clamp does not sit
    /// below the hard cap (Q71 review FIX).
    #[test]
    fn a_capacity_above_the_hard_cap_still_refuses_the_over_cap_merge() {
        // One parent plus a 10,000-part child is 10,001: over the capped
        // bound even though the setting reads 20,000.
        let ids: Vec<u32> = (2..=10_001).collect();
        let child = group(&ids, owner());
        let plan = plan_link(vec![part(1, owner())], vec![child], 20_000, true);
        assert_eq!(plan.group.parts.len(), 1);
        assert_eq!(plan.refused.len(), 1);
        assert_eq!(plan.refused[0].parts.len(), 10_000);
        // One parent plus a 9,999-part child is 10,000: exactly at the cap,
        // and the refusal reads `>`, so it merges.
        let ids: Vec<u32> = (2..=10_000).collect();
        let child = group(&ids, owner());
        let plan = plan_link(vec![part(1, owner())], vec![child], 20_000, true);
        assert_eq!(plan.group.parts.len(), 10_000);
        assert!(plan.refused.is_empty());
    }

    #[test]
    fn propagate_reowns_items_and_applies_next_owner_masks() {
        let mut source = group(&[5], owner());
        let mut item = crate::xml::blank_item(0);
        item.item_id = Uuid::from_u128(42);
        item.owner_id = owner();
        source[0].items = vec![item];
        source[0].inventory_serial = Some(4);
        source[0].base_mask = ferroan_types::PERM_ALL;
        source[0].next_owner_mask = ferroan_types::PERM_COPY;
        let plan = plan_duplicate(
            &source,
            [0.0; 3],
            stranger(),
            Uuid::nil(),
            false,
            true,
            false,
            || Uuid::from_u128(7),
            || 902,
            true,
        );
        let root = &plan.parts[0];
        // The item took the agent and kept the previous owner.
        assert_eq!(root.items[0].owner_id, stranger());
        assert_eq!(root.items[0].last_owner_id, owner());
        // The serial stepped once for the reset and once for the re-own.
        assert_eq!(root.inventory_serial, Some(2));
        // The next-owner masks applied twice over, idempotently: the base mask
        // keeps only the next owner's carry plus export.
        assert_eq!(
            root.base_mask,
            ferroan_types::PERM_ALL & (ferroan_types::PERM_COPY | ferroan_types::PERM_EXPORT)
        );
    }

    #[test]
    fn a_source_group_is_never_touched_by_a_duplicate() {
        let source = group(&[5, 6], owner());
        let before = source.clone();
        let _ = plan_duplicate(
            &source,
            [3.0, 0.0, 0.0],
            stranger(),
            Uuid::nil(),
            true,
            false,
            false,
            || Uuid::from_u128(3),
            || 903,
            true,
        );
        assert_eq!(source, before);
    }

    #[test]
    fn linkset_data_merges_with_the_parent_winning() {
        let entry = |key: &str, value: &str| crate::payloads::LinksetEntry {
            key: key.to_owned(),
            value: Some(value.to_owned()),
            password: None,
        };
        let mut parent = Some(crate::payloads::LinksetData {
            entries: Some(vec![entry("a", "parent")]),
            bytes_used: 10,
            bytes_free: crate::payloads::LINKSET_MAX - 10,
        });
        let mut child = Some(crate::payloads::LinksetData {
            entries: Some(vec![entry("a", "child"), entry("b", "kid")]),
            bytes_used: 20,
            bytes_free: crate::payloads::LINKSET_MAX - 20,
        });
        crate::payloads::merge_linkset_data(&mut parent, &mut child);
        let parent = parent.as_ref().expect("parent");
        let entries = parent.entries.as_ref().expect("entries");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].value.as_deref(), Some("parent"));
        assert_eq!(entries[1].key, "b");
        // The child's store cleared.
        let child = child.as_ref().expect("child store");
        assert!(child.entries.is_none());
        assert_eq!(child.bytes_used, 0);
        assert_eq!(child.bytes_free, crate::payloads::LINKSET_MAX);
    }

    #[test]
    fn an_empty_child_store_merges_nothing() {
        let mut parent: Option<crate::payloads::LinksetData> = None;
        let mut child = Some(crate::payloads::LinksetData {
            entries: Some(Vec::new()),
            bytes_used: 0,
            bytes_free: crate::payloads::LINKSET_MAX,
        });
        crate::payloads::merge_linkset_data(&mut parent, &mut child);
        assert!(parent.is_none());
        // C# only reaches the merge with at least one entry; the empty store is
        // left exactly as it was.
        assert_eq!(child.as_ref().expect("child").entries, Some(Vec::new()));
    }

    #[test]
    fn a_cloned_store_moves_to_a_parent_without_one() {
        let mut parent: Option<crate::payloads::LinksetData> = None;
        let mut child = Some(crate::payloads::LinksetData {
            entries: Some(vec![crate::payloads::LinksetEntry {
                key: "k".to_owned(),
                value: Some("v".to_owned()),
                password: None,
            }]),
            bytes_used: 8,
            bytes_free: crate::payloads::LINKSET_MAX - 8,
        });
        crate::payloads::merge_linkset_data(&mut parent, &mut child);
        let parent = parent.as_ref().expect("parent");
        assert_eq!(parent.entries.as_ref().map(Vec::len), Some(1));
        assert_eq!(parent.bytes_used, 8);
        assert!(child.as_ref().expect("child").entries.is_none());
    }

    // ── Q507's script-side link and unlink plans ───────────────────────────

    #[test]
    fn the_lsl_link_inserts_the_absorbed_group_at_link_two() {
        // `CreateLinkOrderTests.TheWikisExampleGivesA1B1B2B3A2A3`'s shape with
        // one absorbed prim: the parent's own child moves up after it.
        let parent = group(&[1, 2], owner());
        let child = group(&[3], owner());
        let plan = plan_create_link(parent, child, 0, true);
        // The absorbed part joins at the end of the parent's parts, as
        // `m_parts.Add` appends it, and takes link 2 while the parent's own
        // child moves up after it to link 3.
        let nums: Vec<i32> = plan.group.parts.iter().map(|part| part.link_num).collect();
        let ids: Vec<u32> = plan.group.parts.iter().map(|part| part.local_id).collect();
        assert_eq!(ids, vec![1, 2, 3]);
        assert_eq!(nums, vec![1, 3, 2]);
        // The merge repositions the absorbed part first — its POSITION — and
        // then the LINK event fires on the whole merged group, in storage
        // order.
        assert_eq!(
            plan.changed,
            vec![
                LslPost::position(3),
                LslPost::link(1),
                LslPost::link(2),
                LslPost::link(3),
            ]
        );
        // The absorbed part takes the parent's frame and keeps its world pose.
        let root = &plan.group.parts[0];
        let absorbed = plan
            .group
            .parts
            .iter()
            .find(|part| part.local_id == 3)
            .expect("the absorbed part");
        assert_eq!(absorbed.parent_id, 1);
        assert_eq!(absorbed.link_num, 2);
        assert_eq!(world_position(absorbed, root), [0.0; 3]);
        // The group-level full update ran on every part (clients connected).
        assert!(plan.group.schedules.iter().all(|scheduled| scheduled.sent));
    }

    #[test]
    fn the_lsl_link_inserts_a_multi_part_absorbed_group_from_link_two() {
        // `CreateLinkOrderTests.TheWikisExampleGivesA1B1B2B3A2A3` whole, at
        // Pin10 — the example the insert branch's comment cites: a
        // three-prim parent (ids 1-3, A1-A3) absorbs a three-prim group
        // (ids 4-6, B1-B3) and the pin's own assertion is the link order
        // "A1 B1 B2 B3 A2 A3". Two figures of the insert branch are
        // multi-part only and this test pins them: the parent's own children
        // shift by the absorbed group's prim count — `insert_size` is three
        // here, so A2 and A3 move to 5 and 6 — and the absorbed group's own
        // parts number up from 3 after its root takes 2. A solo absorbed
        // child exercises neither: its shift is one whatever the expression
        // reads and it has no other parts, so the solo-child tests pass
        // with both figures wrong.
        let parent = group(&[1, 2, 3], owner());
        let child = group(&[4, 5, 6], owner());
        let plan = plan_create_link(parent, child, 0, true);
        // The absorbed parts join the merged list root first and then in the
        // absorbed group's own link order, as `m_parts.Add` and
        // `LinkNonRootPart`'s sorted walk append them.
        let ids: Vec<u32> = plan.group.parts.iter().map(|part| part.local_id).collect();
        assert_eq!(ids, vec![1, 2, 3, 4, 5, 6]);
        let nums: Vec<i32> = plan.group.parts.iter().map(|part| part.link_num).collect();
        assert_eq!(nums, vec![1, 5, 6, 2, 3, 4]);
        // Read by link number the same list is the pin's own order: A1 (1),
        // B1 (2), B2 (3), B3 (4), A2 (5), A3 (6).
        let mut by_link: Vec<(i32, u32)> = plan
            .group
            .parts
            .iter()
            .map(|part| (part.link_num, part.local_id))
            .collect();
        by_link.sort();
        assert_eq!(
            by_link.iter().map(|(_, id)| *id).collect::<Vec<u32>>(),
            vec![1, 4, 5, 6, 2, 3]
        );
        // Every absorbed part re-parents under the surviving root, as
        // `LinkNonRootPart` gives it.
        for part in plan.group.parts.iter().filter(|part| part.local_id >= 4) {
            assert_eq!(part.parent_id, 1);
        }
        // The merge repositions the absorbed parts root first and then in
        // their own link order — a POSITION each — and the LINK event fires
        // on the whole merged group afterwards, in storage order.
        assert_eq!(
            plan.changed,
            vec![
                LslPost::position(4),
                LslPost::position(5),
                LslPost::position(6),
                LslPost::link(1),
                LslPost::link(2),
                LslPost::link(3),
                LslPost::link(4),
                LslPost::link(5),
                LslPost::link(6),
            ]
        );
    }

    #[test]
    fn the_lsl_link_of_a_solo_parent_numbers_the_absorbed_root_two() {
        let parent = group(&[1], owner());
        let child = group(&[2], owner());
        let plan = plan_create_link(parent, child, 0, true);
        let nums: Vec<i32> = plan.group.parts.iter().map(|part| part.link_num).collect();
        assert_eq!(nums, vec![1, 2]);
    }

    #[test]
    fn the_lsl_link_refuses_past_the_capacity_and_keeps_the_parent() {
        // `LinkPartsToGroup`'s bound: the merge does not run, and the plan
        // carries the untouched parent with the group-level full update the
        // body runs whatever the merge did.
        let parent = group(&[1, 2], owner());
        let before = parent.clone();
        let child = group(&[3], owner());
        let plan = plan_create_link(parent, child, 2, true);
        assert_eq!(plan.group.parts.len(), before.len());
        for (part, original) in plan.group.parts.iter().zip(&before) {
            assert_eq!(part.link_num, original.link_num);
            assert_eq!(part.local_id, original.local_id);
        }
        assert!(plan.group.schedules.iter().all(|scheduled| scheduled.sent));
        // The refusal is a logged debug line inside `LinkPartsToGroup`, so
        // `CreateLinkCore` still fires the event — on the untouched parent —
        // and no part repositions, so no POSITION posts.
        assert_eq!(plan.changed, vec![LslPost::link(1), LslPost::link(2)]);
    }

    #[test]
    fn the_lsl_link_runs_neither_the_sale_reset_nor_the_deeded_refusal() {
        // The viewer path's extras belong to `SceneGraph.LinkObjects`, which
        // `CreateLinkCore` bypasses: a deeded parent merges, and the absorbed
        // root keeps its sale.
        let mut parent = group(&[1], owner());
        parent[0].owner_id = owner();
        parent[0].group_id = owner();
        let mut child = group(&[2], owner());
        child[0].sale_type = 2;
        child[0].sale_price = 77;
        let plan = plan_create_link(parent, child, 0, true);
        assert_eq!(plan.group.parts.len(), 2);
        let absorbed = &plan.group.parts[1];
        assert_eq!(absorbed.sale_type, 2);
        assert_eq!(absorbed.sale_price, 77);
    }

    #[test]
    fn the_lsl_break_part_posts_the_child_then_the_remainder() {
        let shared = group(&[1, 2], owner());
        let plan = plan_lsl_break_part(shared, 2, true);
        assert_eq!(plan.changed, vec![LslPost::link(2), LslPost::link(1)]);
        assert_eq!(plan.groups.len(), 2);
        let solo = &plan.groups[0];
        assert_eq!(solo.parts.len(), 1);
        assert_eq!(solo.parts[0].local_id, 2);
        assert_eq!(solo.parts[0].link_num, 0);
        assert!(!solo.carries_meta);
        let remainder = &plan.groups[1];
        assert_eq!(remainder.parts[0].local_id, 1);
        assert_eq!(remainder.parts[0].link_num, 0);
        assert!(remainder.carries_meta);
        // The LSL path schedules no update on the remainder.
        assert!(!remainder.schedules.iter().any(|scheduled| scheduled.sent));
    }

    #[test]
    fn the_lsl_break_root_delinks_every_child_and_relinks_under_the_first() {
        // `LinksetNameNumberBreakTests.BreakingTheRootLeavesTheOtherPrimsLinked`
        // with the event order beside it: the children delink in link order,
        // the root's group fires on the root, the re-link's merge repositions
        // the absorbed child, and the re-linked group fires on all of it — the
        // first child posted twice, the absorbed child twice plus its
        // repositioning, the root once.
        let shared = group(&[1, 2, 3], owner());
        let plan = plan_lsl_break_root(shared, 0, true);
        assert_eq!(
            plan.changed,
            vec![
                LslPost::link(2),
                LslPost::link(3),
                LslPost::link(1),
                LslPost::position(3),
                LslPost::link(2),
                LslPost::link(3),
            ]
        );
        assert_eq!(plan.groups.len(), 2);
        let merged = &plan.groups[0];
        let ids: Vec<u32> = merged.parts.iter().map(|part| part.local_id).collect();
        let nums: Vec<i32> = merged.parts.iter().map(|part| part.link_num).collect();
        assert_eq!(ids, vec![2, 3]);
        assert_eq!(nums, vec![1, 2]);
        assert!(!merged.carries_meta);
        assert!(merged.schedules.iter().all(|scheduled| scheduled.sent));
        let remainder = &plan.groups[1];
        assert_eq!(remainder.parts[0].local_id, 1);
        assert_eq!(remainder.parts[0].link_num, 0);
        assert!(remainder.carries_meta);
    }

    #[test]
    fn the_lsl_break_root_of_a_two_prim_set_leaves_two_solos() {
        // `BreakingTheRootOfATwoPrimSetLeavesTwoSinglePrims`: no re-link, and
        // the root posted once, the child once — no repositioning, the re-link
        // never running.
        let shared = group(&[1, 2], owner());
        let plan = plan_lsl_break_root(shared, 0, true);
        assert_eq!(plan.changed, vec![LslPost::link(2), LslPost::link(1)]);
        assert_eq!(plan.groups.len(), 2);
        assert_eq!(plan.groups[0].parts[0].local_id, 2);
        assert_eq!(plan.groups[1].parts[0].local_id, 1);
    }

    #[test]
    fn the_lsl_break_root_of_a_solo_is_nothing() {
        let solo = group(&[1], owner());
        let plan = plan_lsl_break_root(solo, 0, true);
        assert!(plan.groups.is_empty());
        assert!(plan.changed.is_empty());
    }

    #[test]
    fn the_lsl_break_all_fires_each_round_on_the_parts_it_still_holds() {
        // `BreakAllLinksCore` runs the delink and the group event once per
        // child: the first round delinks 2 (its own event), then fires the
        // group's event on what it holds — 1 and 3; the second round delinks
        // 3, then fires on 1 alone. The root fires once per child, and the
        // late-leaving child 3 fires twice. Nothing schedules on the root.
        let shared = group(&[1, 2, 3], owner());
        let plan = plan_lsl_break_all(shared, true);
        assert_eq!(
            plan.changed,
            vec![
                LslPost::link(2),
                LslPost::link(1),
                LslPost::link(3),
                LslPost::link(3),
                LslPost::link(1),
            ]
        );
        assert_eq!(plan.groups.len(), 3);
        assert_eq!(plan.groups[0].parts[0].local_id, 2);
        assert_eq!(plan.groups[1].parts[0].local_id, 3);
        let remainder = &plan.groups[2];
        assert_eq!(remainder.parts[0].local_id, 1);
        assert_eq!(remainder.parts[0].link_num, 0);
        assert!(remainder.carries_meta);
        assert!(!remainder.schedules.iter().any(|scheduled| scheduled.sent));
    }

    #[test]
    fn the_lsl_break_all_of_a_solo_is_nothing() {
        let solo = group(&[1], owner());
        let plan = plan_lsl_break_all(solo, true);
        assert!(plan.groups.is_empty());
        assert!(plan.changed.is_empty());
    }

    #[test]
    fn the_lsl_operations_with_no_clients_leave_the_words_clear() {
        // The group-level schedules skip with no client connected; the LSL
        // paths run no part-level schedule of their own on the parts that
        // merge or remain, so nothing is sent.
        let shared = group(&[1, 2, 3], owner());
        let plan = plan_lsl_break_root(shared, 0, false);
        assert!(
            plan.groups[0]
                .schedules
                .iter()
                .all(|scheduled| !scheduled.sent)
        );
        let shared = group(&[1, 2], owner());
        let plan = plan_create_link(shared, group(&[3], owner()), 0, false);
        // A normal merge — the zero capacity is the hard cap's stand-in, and
        // three prims pass it — with no client connected: the group-level full
        // update schedules nothing to send, and the posts still carry the
        // merge's repositioning fire beside the event.
        assert_eq!(
            plan.changed,
            vec![
                LslPost::position(3),
                LslPost::link(1),
                LslPost::link(2),
                LslPost::link(3),
            ]
        );
        assert_eq!(plan.group.parts.len(), 3);
        assert!(plan.group.schedules.iter().all(|scheduled| !scheduled.sent));
    }
}

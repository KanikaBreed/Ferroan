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
//   Source/OpenSim.Region.CoreModules/Framework/InventoryAccess/InventoryAccessModule.cs
//     (CopyToInventory 442–483, CopyBundleToInventory 496–650, AddPermissions
//     665–712, CreateItemForObject 722–889)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.Inventory.cs
//     (CurrentAndFoldedNextPermissions 447–475)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//     (MaskEffectivePermissions 1785–1818)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The copy-to-inventory decision code behind `DeRezAction.Take` and
//! `DeRezAction.TakeCopy` (Q212, P2.8d1).
//!
//! The frame runs the `DeRezObjects` checks (`Scene.Inventory.cs` 2870–3033),
//! adjusts each candidate the way `AdjustChildPrimPermissions(false)` does,
//! and narrows each admitted root's next-owner mask the way
//! `CopyBundleToInventory` does (538–545) before it snapshots the group. The
//! admitted snapshots ride one [`TakeJob`] to the region task, which bundles
//! them by owner the way `CopyToInventory` does (442–483,
//! `CoalesceMultipleObjectsToInventory` true, the shipped default; the region
//! does not read that key). Each bundle becomes one [`TakeBundle`]: the item
//! permissions from `AddPermissions` (665–712), the destination folder from
//! `CreateItemForObject` (786–888), and the asset and item fields from
//! `CopyBundleToInventory` (569–615). The task serializes the snapshots,
//! stores the asset and adds the item over HTTP; the
//! `UpdateCreateInventoryItem` reply stays out until P2.8d2, as the P2.5c1
//! record says.
//!
//! The C# deleter restores each group's position and rotation after the
//! serialization and suspends keyframe motion (506–567). For a non-attachment
//! group both restores are assignments of the values already held, and a
//! Ferroan part carries no force or keyframe state to suspend, so neither runs.
//! Attachments never reach this code: `DeRezObjects` skips them (2915–2921).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ferroan_types::{
    PERM_COPY, PERM_EXPORT, PERM_FOLDED_COPY, PERM_FOLDED_EXPORT, PERM_FOLDED_MASK,
    PERM_FOLDED_TRANSFER, PERM_MODIFY, PERM_MOVE, PERM_TRANSFER, apply_no_mod_folded_permissions,
    fix_and_fold_permissions,
};
use tokio::sync::mpsc::{Receiver, error::TryRecvError};
use uuid::Uuid;

use crate::{InventoryItem, ObjectGroup, ObjectPart};

/// `InventoryItemFlags.ObjectSlamPerm` (libopenmetaverse `InventoryManager.cs`
/// 94): the item's next-owner permissions slam on the next rez.
pub const ITEM_FLAG_SLAM_PERM: u32 = 0x100;
/// `InventoryItemFlags.ObjectHasMultipleItems`: a coalesced bundle.
pub const ITEM_FLAG_HAS_MULTIPLE_ITEMS: u32 = 0x200_000;
/// `AssetType.Object` and `InventoryType.Object`.
pub const ASSET_TYPE_OBJECT: i32 = 6;
/// `FolderType.Object`.
pub const FOLDER_TYPE_OBJECT: i32 = 6;
/// `FolderType.LostAndFound`.
pub const FOLDER_TYPE_LOST_AND_FOUND: i32 = 16;
/// `InventoryType.Landmark`, skipped by the permission folds. The pin's
/// OpenMetaverse dependency (utopiaskye.openmetaverse.types 1.2.9) declares
/// it 3, beside Texture 0, Sound 1 and CallingCard 2.
const INV_TYPE_LANDMARK: i32 = 3;

/// The masks and flags `AddPermissions` (665–712) computes for one item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemPerms {
    pub base: u32,
    pub current: u32,
    pub next: u32,
    pub everyone: u32,
    pub group: u32,
    /// `Item.Flags & 0x2000ff` rides on the wire; only the two flag bits above
    /// and the fold reach an item Ferroan creates.
    pub flags: u32,
}

/// Where `CreateItemForObject` (786–888) sends the item. `Objects` and
/// `LostAndFound` are looked up by type on the inventory service; `Explicit`
/// is the viewer's destination folder, used as the C# uses it: without a
/// lookup and without a validity check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderSpec {
    Objects,
    LostAndFound,
    Explicit(Uuid),
}

impl FolderSpec {
    /// The `FolderType` the region task resolves, when a lookup is needed.
    pub fn folder_type(self) -> Option<i32> {
        match self {
            Self::Objects => Some(FOLDER_TYPE_OBJECT),
            Self::LostAndFound => Some(FOLDER_TYPE_LOST_AND_FOUND),
            Self::Explicit(_) => None,
        }
    }

    /// The folder id an explicit destination already carries.
    pub fn explicit(self) -> Option<Uuid> {
        match self {
            Self::Explicit(id) => Some(id),
            _ => None,
        }
    }
}

/// The root part fields one bundle's item and asset carry
/// (`CopyBundleToInventory` 578–615, read from `objlist[0]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeRoot {
    pub name: String,
    pub description: String,
    pub sale_type: u8,
    pub sale_price: i32,
    /// `RootPart.CreatorID`, the item's `CreatorId`: the bare uuid the part's
    /// creator identification carries.
    pub creator_id: String,
    /// `RootPart.CreatorData`. A stored part carries `None`; C# sends the
    /// empty string, so the item gets the empty string.
    pub creator_data: String,
}

/// One owner bundle of admitted groups: one asset and one inventory item.
/// More than one group is the coalesced form (`objlist.Count > 1`, 555–601).
#[derive(Clone, Debug)]
pub struct TakeBundle {
    /// The group snapshots, in admitted order, each already narrowed by
    /// [`copy_next_owner_mask`]. The task serializes one with
    /// `to_original_xml` and several with `to_coalesced_xml`.
    pub groups: Vec<ObjectGroup>,
    pub folder: FolderSpec,
    pub root: TakeRoot,
    pub perms: ItemPerms,
    /// [`bundle_flags`] for this bundle: the [`ItemPerms`] flags plus
    /// `ObjectHasMultipleItems` when the bundle coalesced.
    pub flags: u32,
    /// The bundle owner (`g.OwnerID`): the asset's creator
    /// (`CreateAsset(..., objlist[0].OwnerID.ToString())`, 605–609). The item
    /// owner is the taker, carried by the job.
    pub asset_creator: Uuid,
}

/// One `DeRezObjects` admission, already checked, adjusted and narrowed,
/// waiting for the region task to copy it to inventory the way
/// `CopyToInventory` does. The task plans each owner bundle with
/// [`TakeJob::bundles`] and deletes every group's store row once the copy ran
/// (`DeleteSceneObject`, `AsyncSceneObjectGroupDeleter.cs` 131–135) unless
/// [`TakeJob::take_copy`] left the prims in the world.
#[derive(Clone, Debug)]
pub struct TakeJob {
    /// The taker: the item owner and the HTTP principal.
    pub agent: Uuid,
    /// `DeRezAction.TakeCopy`; false is `DeRezAction.Take`.
    pub take_copy: bool,
    /// The packet's `DestinationID`. A take uses it as the item's folder when
    /// it is not zero; a take-copy always overrides it with the Objects folder.
    pub destination: Uuid,
    /// The admitted group snapshots, in admitted order. Each root already
    /// carries the next-owner mask narrowing [`copy_next_owner_mask`] wrote
    /// before the job was sent. An admitted group always has its root part.
    pub groups: Vec<ObjectGroup>,
}

impl TakeJob {
    /// [`plan_bundles`] over this job's own fields.
    pub fn bundles(self, propagate: bool) -> Vec<TakeBundle> {
        let TakeJob {
            agent,
            take_copy,
            destination,
            groups,
        } = self;
        plan_bundles(agent, take_copy, destination, groups, propagate)
    }
}

/// The take channel's receiver paired with the `region.take-jobs` slot
/// counter. The frame reserves one slot per admitted `DeRezObjects` call
/// before it copies any group; taking the job back — by the region's copy
/// worker or by a test draining the inbox — frees that slot, so the counter
/// holds the jobs accepted and not yet taken, the depth the bound reports.
pub struct TakeInbox {
    rx: Receiver<TakeJob>,
    waiting: Arc<AtomicUsize>,
}

impl TakeInbox {
    /// Pair a receiver with the counter the frame reserves against.
    pub fn new(rx: Receiver<TakeJob>, waiting: Arc<AtomicUsize>) -> Self {
        Self { rx, waiting }
    }

    /// Take the next job, freeing its slot when one arrives. `None` once the
    /// channel is closed and drained.
    pub async fn recv(&mut self) -> Option<TakeJob> {
        let job = self.rx.recv().await?;
        self.free_slot();
        Some(job)
    }

    /// The non-blocking [`Self::recv`].
    pub fn try_recv(&mut self) -> Result<TakeJob, TryRecvError> {
        match self.rx.try_recv() {
            Ok(job) => {
                self.free_slot();
                Ok(job)
            }
            Err(error) => Err(error),
        }
    }

    fn free_slot(&self) {
        self.waiting.fetch_sub(1, Ordering::AcqRel);
    }
}

/// `CopyToInventory` (442–483) over the admitted groups: one bundle per owner
/// in admission order, each planned with the folder, the item and asset fields
/// and the [`add_permissions`] masks. `propagate` is the region's
/// `PropagatePermissions()` result for this copy. A bundle whose first group
/// carries no root part is skipped; admission cannot produce one, and the task
/// logs the skip the way C# logs a null item.
pub fn plan_bundles(
    agent: Uuid,
    take_copy: bool,
    destination: Uuid,
    groups: Vec<ObjectGroup>,
    propagate: bool,
) -> Vec<TakeBundle> {
    let grouped = bundle_by_owner(groups.into_iter().map(|group| {
        let owner = group
            .parts
            .first()
            .map(|part| part.owner_id)
            .unwrap_or_default();
        (owner, group)
    }));
    let mut bundles = Vec::with_capacity(grouped.len());
    for bundle in grouped {
        let refs: Vec<&[ObjectPart]> = bundle.iter().map(|group| group.parts.as_slice()).collect();
        let Some(root_part) = refs.first().and_then(|parts| parts.first()) else {
            continue;
        };
        let Some(root) = take_root(&refs) else {
            continue;
        };
        let taker_is_owner = root_part.owner_id == agent;
        let perms = add_permissions(&refs, root_part, !taker_is_owner && propagate);
        let flags = bundle_flags(bundle.len(), &perms);
        let folder = folder_for(take_copy, destination, taker_is_owner);
        let asset_creator = root_part.owner_id;
        bundles.push(TakeBundle {
            groups: bundle,
            folder,
            perms,
            flags,
            root,
            asset_creator,
        });
    }
    bundles
}

/// `SceneObjectPartInventory.MaskEffectivePermissions` (1785–1818): the
/// normal and folded bits every task item in this part allows. Modify does
/// not propagate outwards, and a landmark item is skipped.
pub fn mask_effective_permissions(items: &[InventoryItem]) -> u32 {
    let mut mask = 0x7fff_ffffu32;
    for item in items {
        if item.inv_type == INV_TYPE_LANDMARK {
            continue;
        }
        let current = item.current_permissions;
        if current & PERM_COPY == 0 {
            mask &= !PERM_COPY;
        }
        if current & PERM_TRANSFER == 0 {
            mask &= !PERM_TRANSFER;
        }
        if current & PERM_EXPORT == 0 {
            mask &= !PERM_EXPORT;
        }
        // Next owner restricted by current, onto the folded bits.
        let next = current & item.next_permissions;
        if next & PERM_COPY == 0 {
            mask &= !PERM_FOLDED_COPY;
        }
        if next & PERM_TRANSFER == 0 {
            mask &= !PERM_FOLDED_TRANSFER;
        }
        if next & PERM_EXPORT == 0 {
            mask &= !PERM_FOLDED_EXPORT;
        }
    }
    mask
}

/// `SceneObjectGroup.CurrentAndFoldedNextPermissions`
/// (`SceneObjectGroup.Inventory.cs` 447–475). `parts[0]` is the root; every
/// part's base mask narrows the owner mask, and every part's task inventory
/// narrows the result. The owner mask then clears the bits it does not hold.
pub fn current_and_folded_next_permissions(parts: &[ObjectPart]) -> u32 {
    let Some((root, _)) = parts.split_first() else {
        return 0;
    };
    let mut perms = PERM_MODIFY | PERM_COPY | PERM_MOVE | PERM_TRANSFER | PERM_FOLDED_MASK;
    let mut owner_mask = root.owner_mask;
    for part in parts {
        owner_mask &= part.base_mask;
        perms &= mask_effective_permissions(&part.items);
    }
    if owner_mask & PERM_MODIFY == 0 {
        perms &= !PERM_MODIFY;
    }
    if owner_mask & PERM_COPY == 0 {
        perms &= !PERM_COPY;
    }
    if owner_mask & PERM_TRANSFER == 0 {
        perms &= !PERM_TRANSFER;
    }
    if owner_mask & PERM_EXPORT == 0 {
        perms &= !PERM_EXPORT;
    }
    perms
}

/// `CopyBundleToInventory` 538–545: clear every bit but Copy, Transfer,
/// Modify and Export on the next-owner mask, then set Move. The narrowing is
/// kept on the group; only the position and rotation are restored afterwards,
/// and for a non-attachment group those restores change nothing.
pub fn copy_next_owner_mask(part: &mut ObjectPart) {
    part.next_owner_mask &= PERM_COPY | PERM_TRANSFER | PERM_MODIFY | PERM_EXPORT;
    part.next_owner_mask |= PERM_MOVE;
}

/// `InventoryAccessModule.AddPermissions` (665–712). `groups` are the bundle
/// members' parts, root first; `root` is `objlist[0]`'s root part after
/// [`copy_next_owner_mask`]; `propagate` is the C# condition
/// `remoteClient.AgentId != so.RootPart.OwnerID && PropagatePermissions()`.
pub fn add_permissions(groups: &[&[ObjectPart]], root: &ObjectPart, propagate: bool) -> ItemPerms {
    let mut effective =
        PERM_COPY | PERM_TRANSFER | PERM_MODIFY | PERM_MOVE | PERM_EXPORT | PERM_FOLDED_MASK;
    for parts in groups {
        effective &= current_and_folded_next_permissions(parts);
    }
    if propagate {
        // Apply the folded bits without touching Modify, then take the next
        // owner's share and fix and fold it.
        effective = apply_no_mod_folded_permissions(effective, effective);
        let mut base = effective & root.next_owner_mask;
        base = fix_and_fold_permissions(base);
        return ItemPerms {
            base,
            current: base,
            next: base & root.next_owner_mask,
            everyone: base & root.everyone_mask,
            group: base & root.group_mask,
            flags: ITEM_FLAG_SLAM_PERM,
        };
    }
    let current = effective
        & (PERM_COPY | PERM_TRANSFER | PERM_MODIFY | PERM_MOVE | PERM_EXPORT | PERM_FOLDED_MASK);
    ItemPerms {
        base: effective,
        current,
        next: root.next_owner_mask & effective,
        everyone: root.everyone_mask & effective,
        group: root.group_mask & effective,
        flags: 0,
    }
}

/// `CreateItemForObject`'s folder decision for Take and TakeCopy (786–867),
/// with Ferroan's `FromFolderID` always zero: no region path rezzes an object
/// from an inventory item yet (P2.8e, Q73), so the "put it back where it came
/// from" branch at 839–866 cannot fire. A take-copy always overrides the
/// viewer's destination to the taker's Objects folder (837–838); a take of
/// someone else's object goes to Objects (822–828); a take of the taker's own
/// object goes to Lost and Found (829–833); an explicit destination is used
/// as it is (869–877).
pub fn folder_for(take_copy: bool, destination: Uuid, taker_is_owner: bool) -> FolderSpec {
    if take_copy {
        return FolderSpec::Objects;
    }
    if !destination.is_nil() {
        return FolderSpec::Explicit(destination);
    }
    if taker_is_owner {
        FolderSpec::LostAndFound
    } else {
        FolderSpec::Objects
    }
}

/// `CopyToInventory` (442–483): bundle the admitted groups by owner, keeping
/// the admission order. `CoalesceMultipleObjectsToInventory` is true, the
/// shipped default (`InventoryAccessModule.cs` 100). Each item pairs a group
/// owner with whatever the frame resolved for that group.
pub fn bundle_by_owner<T>(items: impl IntoIterator<Item = (Uuid, T)>) -> Vec<Vec<T>> {
    let mut order: Vec<Uuid> = Vec::new();
    let mut bundles: Vec<Vec<T>> = Vec::new();
    for (owner, item) in items {
        match order.iter().position(|listed| *listed == owner) {
            Some(index) => bundles[index].push(item),
            None => {
                order.push(owner);
                bundles.push(vec![item]);
            }
        }
    }
    bundles
}

/// `CopyBundleToInventory`'s item and asset fields for one bundle (569–615).
/// The creator zeroing for differing creators (581–596) and the sale fields
/// of a single group (597–601) are decided here; the masks come from
/// [`add_permissions`] and the folder from [`folder_for`].
pub fn take_root(bundle: &[&[ObjectPart]]) -> Option<TakeRoot> {
    let first = bundle.first()?;
    let root = first.first()?;
    // The part keeps its creator in the database spelling: the uuid with the
    // creator data combined (`ObjectPart.creator_id`, combined by
    // `xml_read.rs` 726 on a parse and `objects.rs` 928 on a store load).
    // C#'s item fields are the bare `CreatorID` uuid and the `CreatorData`
    // text (578–580), so the identification splits here.
    let (creator, _) = crate::xml::part_creator(&root.creator_id);
    let mut creator_id = creator.to_string();
    let mut creator_data = root.xml_creator_data.clone().unwrap_or_default();
    if bundle.len() > 1 {
        // Different creators in one coalesced item: name none of them.
        for parts in bundle {
            let part = parts.first()?;
            let (id, _) = crate::xml::part_creator(&part.creator_id);
            let data = part.xml_creator_data.clone().unwrap_or_default();
            if id.to_string() != creator_id || data != creator_data {
                creator_id = Uuid::nil().to_string();
                creator_data = String::new();
                break;
            }
        }
    }
    Some(TakeRoot {
        name: root.name.clone(),
        description: root.description.clone(),
        // The sale fields stay only on a single-group item (597–601); a
        // coalesced item carries none, as C#'s leaves them.
        sale_type: if bundle.len() > 1 { 0 } else { root.sale_type },
        sale_price: if bundle.len() > 1 { 0 } else { root.sale_price },
        creator_id,
        creator_data,
    })
}

/// The bundle's item flags: `ObjectHasMultipleItems` for a coalesced bundle
/// (581–583), plus whatever [`add_permissions`] set.
pub fn bundle_flags(bundle_len: usize, perms: &ItemPerms) -> u32 {
    let mut flags = perms.flags;
    if bundle_len > 1 {
        flags |= ITEM_FLAG_HAS_MULTIPLE_ITEMS;
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(owner_mask: u32, base_mask: u32) -> ObjectPart {
        let blank = crate::xml::blank_part();
        ObjectPart {
            uuid: Uuid::nil(),
            link_num: 0,
            local_id: 1,
            parent_id: 0,
            creation_date: 1_700_000_000,
            name: "box".into(),
            text: String::new(),
            color: 0,
            description: String::new(),
            sit_name: String::new(),
            touch_name: String::new(),
            flags: 0,
            creator_id: Uuid::nil().to_string(),
            xml_creator_data: None,
            owner_id: Uuid::nil(),
            group_id: Uuid::nil(),
            last_owner_id: Uuid::nil(),
            rezzer_id: Uuid::nil(),
            owner_mask,
            next_owner_mask: 0,
            group_mask: 0,
            everyone_mask: 0,
            base_mask,
            offset: [0.0; 3],
            group_position: [0.0; 3],
            velocity: [0.0; 3],
            angular_velocity: [0.0; 3],
            acceleration: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            sit_target_position: [0.0; 3],
            sit_target_rotation: [0.0, 0.0, 0.0, 1.0],
            sit_target_active: false,
            stand_offset: [0.0; 3],
            sit_active_range: 0.0,
            click_action: 0,
            pay_price: [0; 5],
            sound: Uuid::nil(),
            sound_gain: 0.0,
            sound_radius: 0.0,
            sound_flags: 0,
            texture_animation: Vec::new(),
            particles: Vec::new(),
            camera_eye: [0.0; 3],
            camera_at: [0.0; 3],
            force_mouselook: false,
            script_access_pin: 0,
            allowed_drop: true,
            die_at_edge: false,
            sale_price: 0,
            sale_type: 0,
            material: 0,
            collision_sound: Uuid::nil(),
            collision_sound_volume: 0.0,
            volume_detect: false,
            media_url: String::new(),
            attached_pos: [0.0; 3],
            physics_shape_type: 0,
            density: 0.0,
            gravity_modifier: 0.0,
            friction: 0.0,
            restitution: 0.0,
            pass_collisions: false,
            pass_touches: false,
            rotation_axis_locks: 0,
            pseudo_crc: None,
            shape: blank.shape,
            raw: blank.raw,
            dyn_attrs: None,
            keyframe: None,
            vehicle: None,
            phys_inertia: None,
            animations: None,
            linkset: None,
            items: Vec::new(),
            inventory_serial: None,
            allow_unsit: true,
            scripted_sit_only: false,
            from_user_inventory_item_id: Uuid::nil(),
        }
    }

    fn item(inv_type: i32, current: u32, next: u32) -> InventoryItem {
        InventoryItem {
            item_id: Uuid::nil(),
            parent_part_id: Uuid::nil(),
            asset_id: Uuid::nil(),
            parent_id: Uuid::nil(),
            inv_type,
            asset_type: 0,
            name: String::new(),
            description: String::new(),
            creation_date: 0,
            creator_id: String::new(),
            xml_creator_data: None,
            owner_id: Uuid::nil(),
            last_owner_id: Uuid::nil(),
            group_id: Uuid::nil(),
            next_permissions: next,
            current_permissions: current,
            base_permissions: 0,
            everyone_permissions: 0,
            group_permissions: 0,
            flags: 0,
            experience_id: Uuid::nil(),
            running: false,
        }
    }

    #[test]
    fn mask_effective_folds_and_skips_landmarks() {
        // No items: everything propagates.
        assert_eq!(mask_effective_permissions(&[]), 0x7fff_ffff);
        // A landmark never narrows.
        let landmarks = [item(INV_TYPE_LANDMARK, 0, 0)];
        assert_eq!(mask_effective_permissions(&landmarks), 0x7fff_ffff);
        // A note without copy, transfer or export clears those normal bits and
        // the folded bits its next owner cannot widen.
        let notes = [item(7, PERM_MODIFY, 0)];
        assert_eq!(
            mask_effective_permissions(&notes),
            0x7fff_ffff
                & !(PERM_COPY
                    | PERM_TRANSFER
                    | PERM_EXPORT
                    | PERM_FOLDED_COPY
                    | PERM_FOLDED_TRANSFER
                    | PERM_FOLDED_EXPORT)
        );
        // Modify does not propagate outwards: a note holding only Modify
        // still lets Modify through.
        let modify = [item(7, PERM_MODIFY, PERM_MODIFY)];
        assert_eq!(
            mask_effective_permissions(&modify) & PERM_MODIFY,
            PERM_MODIFY
        );
    }

    #[test]
    fn current_and_folded_clears_what_the_owner_mask_holds() {
        let all = PERM_MODIFY | PERM_COPY | PERM_MOVE | PERM_TRANSFER | PERM_EXPORT;
        let root = part(all, all);
        // The seed set has no Export bit, so a full owner mask yields
        // Modify|Copy|Move|Transfer plus the folded bits.
        assert_eq!(
            current_and_folded_next_permissions(&[root]),
            (PERM_MODIFY | PERM_COPY | PERM_MOVE | PERM_TRANSFER) | PERM_FOLDED_MASK
        );
        // A base mask without Copy clears Copy from the result even when the
        // owner mask holds it.
        let mut narrow = part(all, all & !PERM_COPY);
        narrow.owner_mask = all & !PERM_COPY;
        let perms = current_and_folded_next_permissions(&[narrow]);
        assert_eq!(perms & PERM_COPY, 0);
        assert_ne!(perms & PERM_TRANSFER, 0);
    }

    #[test]
    fn copy_next_owner_keeps_the_four_and_sets_move() {
        let mut root = part(0, 0);
        root.next_owner_mask = 0xffff_ffff;
        copy_next_owner_mask(&mut root);
        assert_eq!(
            root.next_owner_mask,
            PERM_COPY | PERM_TRANSFER | PERM_MODIFY | PERM_EXPORT | PERM_MOVE
        );
    }

    #[test]
    fn add_permissions_owner_branch_and_propagate_branch() {
        let all = PERM_COPY | PERM_TRANSFER | PERM_MODIFY | PERM_MOVE | PERM_EXPORT;
        let mut root = part(all, all);
        root.next_owner_mask = all;
        root.everyone_mask = all;
        root.group_mask = all;
        let group_mask = root.group_mask;
        let everyone_mask = root.everyone_mask;
        let next_owner_mask = root.next_owner_mask;
        let mut nextless = root.clone();
        nextless.next_owner_mask = PERM_MOVE;
        let groups = [[root.clone()]];
        let refs: Vec<&[ObjectPart]> = groups.iter().map(|g| g.as_slice()).collect();

        // The owner (or no propagation): the effective masks are the object's.
        // The seed of CurrentAndFoldedNextPermissions carries no Export bit,
        // so no item this path creates ever holds Export.
        let own = add_permissions(&refs, &root, false);
        let expected = (PERM_MODIFY | PERM_COPY | PERM_MOVE | PERM_TRANSFER) | PERM_FOLDED_MASK;
        assert_eq!(own.base, expected);
        assert_eq!(own.current, expected);
        assert_eq!(own.next, next_owner_mask & expected);
        assert_eq!(own.everyone, everyone_mask & expected);
        assert_eq!(own.group, group_mask & expected);
        assert_eq!(own.flags, 0);

        // Another taker with propagation: the next-owner share, fixed and
        // folded, slams on rez. A Move-only next-owner mask leaves FixAndFold
        // setting Transfer (neither Copy nor Transfer survived), keeping Move
        // and mirroring both into the folded bits: 0x82001.
        let slammed = add_permissions(&refs, &nextless, true);
        assert_eq!(slammed.flags, ITEM_FLAG_SLAM_PERM);
        assert_eq!(slammed.base, 0x8_2001);
        assert_eq!(slammed.next, PERM_MOVE);
        assert_eq!(slammed.everyone, slammed.base & nextless.everyone_mask);
        assert_eq!(slammed.group, slammed.base & nextless.group_mask);
    }

    #[test]
    fn folder_follows_the_create_item_rules() {
        let dest = Uuid::from_u128(7);
        assert_eq!(folder_for(true, Uuid::nil(), true), FolderSpec::Objects);
        // A take-copy ignores the destination.
        assert_eq!(folder_for(true, dest, false), FolderSpec::Objects);
        assert_eq!(folder_for(false, dest, true), FolderSpec::Explicit(dest));
        assert_eq!(
            folder_for(false, Uuid::nil(), true),
            FolderSpec::LostAndFound
        );
        assert_eq!(folder_for(false, Uuid::nil(), false), FolderSpec::Objects);
    }

    #[test]
    fn bundling_keeps_owner_order_and_splits_owners() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let bundles = bundle_by_owner([(a, 1u8), (b, 2), (a, 3)]);
        assert_eq!(bundles, vec![vec![1, 3], vec![2]]);
    }

    #[test]
    fn coalesced_creator_zeroes_when_creators_differ() {
        let mut first = part(0, 0);
        first.creator_id = "00000000-0000-0000-0000-000000000001".into();
        // One creator across the bundle: the item keeps it.
        let twin = first.clone();
        let same = take_root(&[&[first.clone()], &[twin]]).unwrap();
        assert_eq!(same.creator_id, first.creator_id);
        assert_eq!(same.sale_type, 0);
        // A differing creator id zeroes the item's creator (581–596).
        let mut second = first.clone();
        second.creator_id = "00000000-0000-0000-0000-000000000002".into();
        let mixed = take_root(&[&[first.clone()], &[second]]).unwrap();
        assert_eq!(mixed.creator_id, Uuid::nil().to_string());
        assert!(mixed.creator_data.is_empty());
        // A differing creator data zeroes it the same way; C#'s default is
        // the empty string (`SceneObjectPart.cs` 573), never null.
        let mut third = first.clone();
        third.xml_creator_data = Some("https://host/agent/;Name".into());
        let data = take_root(&[&[first], &[third]]).unwrap();
        assert_eq!(data.creator_id, Uuid::nil().to_string());
        assert!(data.creator_data.is_empty());
        // The database spelling combines the uuid with the creator data
        // (`objects.rs` 928, `xml_read.rs` 726); the item's creator is the
        // bare uuid and, with no CreatorData text of its own, the empty string.
        let mut combined = part(0, 0);
        combined.creator_id =
            "00000000-0000-4000-8000-000000000001;https://host/agent/;Name".into();
        let split = take_root(&[&[combined.clone()]]).unwrap();
        assert_eq!(split.creator_id, "00000000-0000-4000-8000-000000000001");
        assert!(split.creator_data.is_empty());
        // Two identifications with different uuids still zero out; the data
        // segment alone does not enter the comparison, because the item's
        // CreatorData is the CreatorData text C# compares (578–580).
        let mut twin = combined.clone();
        twin.creator_id = "00000000-0000-4000-8000-000000000002;https://host/agent/;Name".into();
        let mixed = take_root(&[&[combined], &[twin]]).unwrap();
        assert_eq!(mixed.creator_id, Uuid::nil().to_string());
    }

    // The take oracle replay: every case the pinned BasicInventoryAccessModule
    // produced for Take and TakeCopy (Q212), read back through Ferroan's own
    // XML reader, narrowed and bundled the way the frame and the region task
    // do, and compared field by field with the recording. The service-call
    // sequence belongs to the region task; tools/take-oracle/README.md records
    // it for the wire tests and for P2.8d2.

    use crate::{from_original_xml, to_coalesced_xml, to_original_xml};
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TakeFixture {
        cases: Vec<TakeCase>,
    }

    #[derive(Deserialize)]
    struct TakeCase {
        input: TakeInput,
        settings: TakeSettings,
        expected: TakeExpected,
    }

    // The input block mirrors the fixture's `input` object one key per field.
    // The replay drives from the recording, so the keys that only document how
    // the oracle built the case stay unread.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    #[allow(dead_code)]
    struct TakeInput {
        name: String,
        take: bool,
        taker_owns: bool,
        explicit_folder: bool,
        group_count: i32,
        split_owners: bool,
        creators_differ: bool,
        sale: bool,
        task_item: bool,
        add_item_fails: bool,
        everyone_mask: u32,
        next_owner_mask: u32,
    }

    // The settings keys keep the C# record's snake_case names, as the
    // permissions replay does.
    #[derive(Deserialize)]
    struct TakeSettings {
        propagate_permissions: bool,
        coalesce_multiple_objects_to_inventory: bool,
    }

    // `calls` records the service sequence the plan cannot observe; the
    // worker's own sequence is pinned over a mock service in
    // `crates/ferroan-region`'s take tests. `folderLookups` is read by
    // `the_recorded_folder_lookups_name_the_types_ferroan_resolves`.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    #[allow(dead_code)]
    struct TakeExpected {
        source_xml: Vec<String>,
        assets: Vec<TakeAsset>,
        items: Vec<TakeItem>,
        calls: Vec<String>,
        folder_lookups: Vec<i32>,
        next_owner_masks: Vec<u32>,
        from_folder_ids: Vec<String>,
        create_updates: Vec<TakeCreateUpdate>,
        copied_count: usize,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TakeAsset {
        name: String,
        description: String,
        #[serde(rename = "type")]
        asset_type: i32,
        creator_id: String,
        xml: String,
        id_random: bool,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TakeItem {
        folder: String,
        owner: String,
        inv_type: i32,
        asset_type: i32,
        name: String,
        description: String,
        base_permissions: u32,
        current_permissions: u32,
        next_permissions: u32,
        every_one_permissions: u32,
        group_permissions: u32,
        flags: u32,
        creator_id: String,
        creator_data: String,
        sale_type: u8,
        sale_price: i32,
        id_random: bool,
        asset_id_random: bool,
        creation_date_unix: bool,
        added: bool,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TakeCreateUpdate {
        folder: String,
        owner: String,
        name: String,
    }

    fn fixture_uuid(text: &str) -> Uuid {
        Uuid::parse_str(text).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn assert_same_xml(name: &str, what: &str, got: &str, want: &str) {
        if got == want {
            return;
        }
        let byte = got
            .bytes()
            .zip(want.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| got.len().min(want.len()));
        let start = byte.saturating_sub(48);
        let end = (byte + 64).min(got.len().max(want.len()));
        let got_window = got.get(start..end).unwrap_or_default();
        let want_window = want.get(start..end).unwrap_or_default();
        panic!(
            "{name}: {what} xml differs at byte {byte}\n  ferroan: {got_window:?}\n  pinned:  {want_window:?}"
        );
    }

    #[test]
    fn the_take_oracle_records_match_ferroan_s_plan_and_xml() {
        let fixture: TakeFixture =
            serde_json::from_str(include_str!("../../../fixtures/take/cases.json"))
                .expect("the take fixture parses");
        assert_eq!(fixture.cases.len(), 16);
        let taker = fixture_uuid("00000000-0000-4000-8000-000000000001");
        let objects = fixture_uuid("00000000-0000-4000-8000-000000000010");
        let lost_and_found = fixture_uuid("00000000-0000-4000-8000-000000000011");
        let explicit = fixture_uuid("00000000-0000-4000-8000-000000000030");
        for case in &fixture.cases {
            let name = case.input.name.as_str();
            // The recorded pre-copy XML reads back and writes unchanged, so
            // the comparison below is between two serializations of one prim.
            let mut groups: Vec<ObjectGroup> = Vec::new();
            for source in &case.expected.source_xml {
                let mut group = from_original_xml(source)
                    .unwrap_or_else(|| panic!("{name}: the source xml parses"));
                // The take path serializes store-loaded parts, which carry no
                // inventory serial (`objects.rs` 1024) and take the writer's
                // items-then-1 default. The reader bumps the parsed serial for
                // its own consumers; the pin's reader assigns it unchanged, and
                // the recorded source already carries the value that default
                // reproduces.
                for part in &mut group.parts {
                    part.inventory_serial = None;
                }
                assert_same_xml(name, "source", &to_original_xml(&group), source);
                groups.push(group);
            }
            assert_eq!(
                groups.len(),
                case.input.group_count as usize,
                "{name}: group count"
            );
            // The frame narrows every admitted root before the job rides.
            let mut masks = Vec::new();
            for group in &mut groups {
                let root = group
                    .parts
                    .first_mut()
                    .unwrap_or_else(|| panic!("{name}: the group has a root part"));
                copy_next_owner_mask(root);
                masks.push(root.next_owner_mask);
            }
            assert_eq!(
                masks, case.expected.next_owner_masks,
                "{name}: narrowed masks"
            );
            for from in &case.expected.from_folder_ids {
                assert_eq!(
                    fixture_uuid(from),
                    Uuid::nil(),
                    "{name}: FromFolderID stays zero"
                );
            }
            // Ferroan's FromFolderID is always zero until P2.8e, so the plan
            // sees the destination C# did.
            let destination = if case.input.explicit_folder {
                explicit
            } else {
                Uuid::nil()
            };
            let bundles = plan_bundles(
                taker,
                !case.input.take,
                destination,
                groups,
                case.settings.propagate_permissions,
            );
            if !case.settings.coalesce_multiple_objects_to_inventory {
                // C# splits one item per group when the region config refuses
                // to coalesce. Ferroan's region does not read that key and
                // always coalesces by owner, so the plan yields the single
                // coalesced bundle the recording does not have; the gap is
                // recorded in docs/found/Q212.md and pinned here.
                assert_eq!(bundles.len(), 1, "{name}: ferroan coalesces regardless");
                assert_eq!(case.expected.copied_count, 2, "{name}: the recording split");
                continue;
            }
            assert_eq!(
                bundles.len(),
                case.expected.copied_count,
                "{name}: bundle count"
            );
            assert_eq!(
                bundles.len(),
                case.expected.assets.len(),
                "{name}: asset count"
            );
            assert_eq!(
                bundles.len(),
                case.expected.items.len(),
                "{name}: item count"
            );
            // C# answers every item with UpdateCreateInventoryItem, isowner
            // holding for every take; Ferroan's reply stays out until P2.8d2.
            // What the reply would carry is compared with the plan inside the
            // loop below, where the planned folder is in hand (623–640).
            assert_eq!(
                case.expected.create_updates.len(),
                case.expected.copied_count,
                "{name}: C# updates every copied item"
            );
            for (index, bundle) in bundles.iter().enumerate() {
                let asset = &case.expected.assets[index];
                let item = &case.expected.items[index];
                let update = &case.expected.create_updates[index];
                let wanted = match bundle.folder {
                    FolderSpec::Objects => objects,
                    FolderSpec::LostAndFound => lost_and_found,
                    FolderSpec::Explicit(id) => id,
                };
                if name == "take-explicit-folder-add-fails" {
                    // The plan carries the viewer's destination, which
                    // CreateItemForObject used as it is. The recording shows
                    // the item in the Objects folder because the fake service
                    // refused the first add and Scene.AddInventoryItem fell
                    // back to the type folder (626–648); that fallback is the
                    // region task's, and its wire test pins it.
                    assert_eq!(
                        bundle.folder,
                        FolderSpec::Explicit(explicit),
                        "{name}: the plan's folder"
                    );
                    assert_eq!(
                        fixture_uuid(&item.folder),
                        objects,
                        "{name}: the fallback moved the item"
                    );
                    // The reply describes the item that was added, so it
                    // carries the folder the fallback moved it to.
                    assert_eq!(
                        fixture_uuid(&update.folder),
                        objects,
                        "{name}: update folder"
                    );
                } else {
                    assert_eq!(fixture_uuid(&item.folder), wanted, "{name}: item folder");
                    assert_eq!(
                        fixture_uuid(&update.folder),
                        wanted,
                        "{name}: update folder"
                    );
                }
                // C# answers the added item with UpdateCreateInventoryItem
                // carrying its folder, owner and name (623–640). Ferroan's
                // reply stays out until P2.8d2, so the plan is what it would
                // carry: the taker as the owner and the root's name.
                assert_eq!(update.owner, taker.to_string(), "{name}: update owner");
                assert_eq!(update.name, bundle.root.name, "{name}: update name");
                assert_eq!(fixture_uuid(&item.owner), taker, "{name}: item owner");
                assert!(item.added, "{name}: the item was added");
                assert_eq!(item.inv_type, 6, "{name}: InventoryType.Object");
                assert_eq!(
                    item.asset_type, ASSET_TYPE_OBJECT,
                    "{name}: item asset type"
                );
                assert_eq!(asset.asset_type, ASSET_TYPE_OBJECT, "{name}: asset type");
                assert_eq!(
                    fixture_uuid(&asset.creator_id),
                    bundle.asset_creator,
                    "{name}: asset creator"
                );
                assert!(
                    asset.id_random && item.id_random && item.asset_id_random,
                    "{name}: the random ids are version 4"
                );
                assert!(item.creation_date_unix, "{name}: unix creation date");
                assert_eq!(item.name, bundle.root.name, "{name}: item name");
                assert_eq!(
                    item.description, bundle.root.description,
                    "{name}: description"
                );
                assert_eq!(asset.name, bundle.root.name, "{name}: asset name");
                assert_eq!(
                    asset.description, bundle.root.description,
                    "{name}: asset description"
                );
                assert_eq!(item.sale_type, bundle.root.sale_type, "{name}: sale type");
                assert_eq!(
                    item.sale_price, bundle.root.sale_price,
                    "{name}: sale price"
                );
                assert_eq!(item.creator_id, bundle.root.creator_id, "{name}: creator");
                assert_eq!(
                    item.creator_data, bundle.root.creator_data,
                    "{name}: creator data"
                );
                assert_eq!(
                    item.base_permissions, bundle.perms.base,
                    "{name}: base perms"
                );
                assert_eq!(
                    item.current_permissions, bundle.perms.current,
                    "{name}: current perms"
                );
                assert_eq!(
                    item.next_permissions, bundle.perms.next,
                    "{name}: next perms"
                );
                assert_eq!(
                    item.every_one_permissions, bundle.perms.everyone,
                    "{name}: everyone perms"
                );
                assert_eq!(
                    item.group_permissions, bundle.perms.group,
                    "{name}: group perms"
                );
                assert_eq!(item.flags, bundle.flags, "{name}: flags");
                let xml = if bundle.groups.len() > 1 {
                    to_coalesced_xml(&bundle.groups)
                        .unwrap_or_else(|| panic!("{name}: the coalesced xml serializes"))
                } else {
                    to_original_xml(&bundle.groups[0])
                };
                // The recording carries the NUL `Utils.StringToBytes`
                // terminates the stored asset data with; the region task
                // appends that byte, so compare the text before it.
                let stored = asset
                    .xml
                    .strip_suffix('\0')
                    .unwrap_or_else(|| panic!("{name}: the asset xml is NUL-terminated"));
                assert_same_xml(name, "asset", &xml, stored);
            }
        }
    }

    /// The folder types C# asked for, read back from the recording. Every code
    /// is one Ferroan resolves, and the counts follow the paths through
    /// `CreateItemForObject` (786–877): the zero-destination block (813–834)
    /// asks Object for another's group and LostAndFound for the taker's own,
    /// the unconditional TakeCopy override (837–838) asks Object once more, an
    /// explicit folder asks nothing, and a refused add repeats the type lookup
    /// through `Scene.AddInventoryItem`'s fallback (626–648). The bundles are
    /// compared as a set, because the recording lists them in admitted order
    /// and the plan's own order is what the item comparison above pins.
    #[test]
    fn the_recorded_folder_lookups_name_the_types_ferroan_resolves() {
        let fixture: TakeFixture =
            serde_json::from_str(include_str!("../../../fixtures/take/cases.json"))
                .expect("the take fixture parses");
        let mut every = Vec::new();
        for case in &fixture.cases {
            let name = case.input.name.as_str();
            // C# copied one item per bundle, and each bundle asked for its
            // folder once.
            let bundles = case.expected.items.len();
            let zero_destination = !case.input.explicit_folder;
            // The oracle's owner rule: every group is the taker's when the case
            // says so, and `splitOwners` hands the second group to the taker.
            // Bundles form by owner, so the taker's groups share one bundle
            // while the region coalesces.
            let taker_bundles = if !zero_destination {
                0
            } else if case.input.taker_owns {
                bundles
            } else if case.input.split_owners {
                1.min(bundles)
            } else {
                0
            };
            let mut wanted = vec![FOLDER_TYPE_LOST_AND_FOUND; taker_bundles];
            wanted.resize(
                wanted.len() + (bundles - taker_bundles) * usize::from(zero_destination),
                FOLDER_TYPE_OBJECT,
            );
            if !case.input.take {
                wanted.resize(wanted.len() + bundles, FOLDER_TYPE_OBJECT);
            }
            if case.input.add_item_fails {
                // The oracle refused the first add only.
                wanted.push(FOLDER_TYPE_OBJECT);
            }
            let mut got = case.expected.folder_lookups.clone();
            got.sort_unstable();
            let mut want = wanted;
            want.sort_unstable();
            assert_eq!(got, want, "{name}: folder lookups");
            every.extend(got);
        }
        for code in &every {
            assert!(
                *code == -1 || *code == FOLDER_TYPE_OBJECT || *code == FOLDER_TYPE_LOST_AND_FOUND,
                "a folder type Ferroan does not resolve: {code}"
            );
        }
        assert!(every.contains(&FOLDER_TYPE_OBJECT));
        assert!(every.contains(&FOLDER_TYPE_LOST_AND_FOUND));
    }
}

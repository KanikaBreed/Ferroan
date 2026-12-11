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

//! The copy-to-inventory decision code behind `DeRezAction.Take`,
//! `DeRezAction.TakeCopy` (Q212, P2.8d1) and `DeRezAction.Delete` with trash
//! (Q213, P2.8d2).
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
//! `CreateItemForObject` (722–889), and the asset and item fields from
//! `CopyBundleToInventory` (569–615). The task serializes the snapshots,
//! stores the asset, adds the item over HTTP and posts the
//! `UpdateCreateInventoryItem` reply the copy ends with (623–640, Q213).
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
/// `InventoryType.Object` (libopenmetaverse `OpenMetaverse.Types/Enums.cs`,
/// at a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b): the item's `InvType`, which
/// `CreateItemForObject` 880–887 and the reply packet both carry.
pub const INV_TYPE_OBJECT: i32 = 6;
/// `FolderType.Object`.
pub const FOLDER_TYPE_OBJECT: i32 = 6;
/// `FolderType.LostAndFound`.
pub const FOLDER_TYPE_LOST_AND_FOUND: i32 = 16;
/// `FolderType.Trash` (libopenmetaverse `OpenMetaverse.Types/Enums.cs` 146,
/// at a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b): a delete of the deleter's
/// own object (`CreateItemForObject` 794–806), and the folder the 813–818
/// repeat asks for whatever the first lookup asked.
pub const FOLDER_TYPE_TRASH: i32 = 14;

/// The three `DeRezAction` values a viewer derez packet carries that Ferroan
/// handles (`Scene.Inventory.cs` 2926–2990). The wire codes live in the
/// circuit: TakeCopy 1, Take 4, Delete 6. A delete with trash joins the same
/// `takeDeleteGroups` queue an admitted Take joins (2962–2963), so all three
/// actions ride one [`TakeJob`]; a delete without trash never reaches here —
/// `DeleteSceneObject(g, false)` removes it at once (3027–3030).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DerezAction {
    /// `DeRezAction.Take`: the taker owns the copy and the prim leaves.
    Take,
    /// `DeRezAction.TakeCopy`: the taker owns the copy and the prim stays.
    TakeCopy,
    /// `DeRezAction.Delete` with trash: the item goes to its owner's Trash
    /// or Lost and Found folder and the prim leaves.
    Delete,
}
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

/// Where `CreateItemForObject` (785–877) sends the item. `Objects`,
/// `LostAndFound` and `Trash` are looked up by type on the inventory service;
/// `Explicit` is the viewer's destination folder, used as the C# uses it:
/// without a lookup and without a validity check. A delete's plan never
/// reaches `Explicit`: the branch at 794–806 picks the type before the
/// destination is read. The destination is not ignored for a delete, though.
/// 813–818 repeats the Trash lookup while it is zero, and 869–871 makes it the
/// folder when the lookup finds nothing; the region's `resolve_folder` carries
/// that tail, and the viewer's trash delete sends the Trash category id, so a
/// lookup that answers nothing still lands the copy where the viewer asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderSpec {
    Objects,
    LostAndFound,
    Trash,
    Explicit(Uuid),
}

impl FolderSpec {
    /// The `FolderType` the region task resolves, when a lookup is needed.
    pub fn folder_type(self) -> Option<i32> {
        match self {
            Self::Objects => Some(FOLDER_TYPE_OBJECT),
            Self::LostAndFound => Some(FOLDER_TYPE_LOST_AND_FOUND),
            Self::Trash => Some(FOLDER_TYPE_TRASH),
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
    /// (`CreateAsset(..., objlist[0].OwnerID.ToString())`, 605–609).
    pub asset_creator: Uuid,
    /// The item's `Owner` (`CreateItemForObject` 731–767, 884): the taker for a
    /// Take or TakeCopy; for a Delete the object owner, or the last owner
    /// when the object is group-owned (`RootPart.OwnerID.Equals(RootPart.
    /// GroupID)` sends `LastOwnerID` instead). The folder lookup and the
    /// `UpdateCreateInventoryItem` reply name this id, not the deleter's.
    pub item_owner: Uuid,
}

/// One `DeRezObjects` admission, already checked, adjusted and narrowed,
/// waiting for the region task to copy it to inventory the way
/// `CopyToInventory` does. The task plans each owner bundle with
/// [`TakeJob::bundles`] and deletes every group's store row once the copy ran
/// (`DeleteSceneObject`, `AsyncSceneObjectGroupDeleter.cs` 131–135) unless
/// [`DerezAction::TakeCopy`] left the prims in the world.
#[derive(Clone, Debug)]
pub struct TakeJob {
    /// The taker or deleter: the HTTP principal, and the `UpdateCreate-
    /// InventoryItem` reply's recipient when the item owner is this agent.
    pub agent: Uuid,
    /// Which `DeRezAction` the admission carries.
    pub action: DerezAction,
    /// The packet's `DestinationID`. A take uses it as the item's folder when
    /// it is not zero; a take-copy always overrides it with the Objects folder;
    /// a delete's first lookup ignores it (794–806 sets the folder first), but
    /// a delete still reads it: 813–818 repeats the Trash lookup only while it
    /// is zero, and 869–871 makes it the folder when the lookup finds nothing.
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
            action,
            destination,
            groups,
        } = self;
        plan_bundles(agent, action, destination, groups, propagate)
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
    action: DerezAction,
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
        // `CreateItemForObject` 731–767: a group-owned object (`RootPart.
        // OwnerID.Equals(RootPart.GroupID)`, both readings of a zero pair
        // included, as the pin reads it) sends its copy to the last owner;
        // every other action's item belongs to the taker.
        let group_owned = root_part.owner_id == root_part.group_id;
        let item_owner = match action {
            DerezAction::Delete if group_owned => root_part.last_owner_id,
            DerezAction::Delete => root_part.owner_id,
            _ => agent,
        };
        // `AddPermissions`' next-owner arm (677–694). A Take or TakeCopy
        // always passes the client, so the arm needs only a differing agent
        // and the region's propagate decision. A Delete passes the client
        // only when the deleter owns the item (626–630): the arm then needs
        // the item owner to differ from the root's owner, which for a delete
        // means a group-owned object deleted by its last owner.
        let agent_differs = root_part.owner_id != agent;
        let owns_item = item_owner == agent;
        let next_owner_arm = match action {
            DerezAction::Delete => owns_item && agent_differs && propagate,
            _ => agent_differs && propagate,
        };
        let perms = add_permissions(&refs, root_part, next_owner_arm);
        let flags = bundle_flags(bundle.len(), &perms);
        let folder = folder_for(action, destination, root_part.owner_id == agent);
        let asset_creator = root_part.owner_id;
        bundles.push(TakeBundle {
            groups: bundle,
            folder,
            perms,
            flags,
            root,
            asset_creator,
            item_owner,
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
/// `remoteClient.AgentId != so.RootPart.OwnerID && PropagatePermissions()`,
/// with the client passed only as `CopyBundleToInventory` 623–630 passes it:
/// always for a Take or TakeCopy, and for a Delete only when the deleter owns
/// the item. [`plan_bundles`] folds both into the flag it passes here.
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

/// `CreateItemForObject`'s folder decision for the three actions (785–867),
/// with Ferroan's `FromFolderID` always zero: no region path rezzes an object
/// from an inventory item yet (P2.8e, Q73), so the "put it back where it came
/// from" branch at 839–866 cannot fire. A take-copy always overrides the
/// viewer's destination to the taker's Objects folder (837–838); a take of
/// someone else's object goes to Objects (822–828); a take of the taker's own
/// object goes to Lost and Found (829–833); an explicit destination is used
/// as it is (869–877). A delete's own lookup ignores the destination
/// (794–806): the deleter's own object goes to the Trash folder, and someone
/// else's — the god delete that joins `takeDeleteGroups` — to the item owner's
/// Lost and Found. The destination is read for a delete after that lookup, and
/// the plan does not carry it: 813–818 repeats Trash while the destination is
/// zero, and 869–871 makes the destination the folder when the lookup finds
/// nothing, which is the tail the region's `resolve_folder` runs on the job's
/// `destination`. `owner_is_deleter` is `so.OwnerID.NotEqual(remoteClient.
/// AgentId)` read backwards: the root's owner against the deleter.
pub fn folder_for(action: DerezAction, destination: Uuid, owner_is_deleter: bool) -> FolderSpec {
    match action {
        DerezAction::TakeCopy => FolderSpec::Objects,
        DerezAction::Delete => {
            if owner_is_deleter {
                FolderSpec::Trash
            } else {
                FolderSpec::LostAndFound
            }
        }
        DerezAction::Take => {
            if !destination.is_nil() {
                FolderSpec::Explicit(destination)
            } else if owner_is_deleter {
                FolderSpec::LostAndFound
            } else {
                FolderSpec::Objects
            }
        }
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
        assert_eq!(
            folder_for(DerezAction::TakeCopy, Uuid::nil(), true),
            FolderSpec::Objects
        );
        // A take-copy ignores the destination.
        assert_eq!(
            folder_for(DerezAction::TakeCopy, dest, false),
            FolderSpec::Objects
        );
        assert_eq!(
            folder_for(DerezAction::Take, dest, true),
            FolderSpec::Explicit(dest)
        );
        assert_eq!(
            folder_for(DerezAction::Take, Uuid::nil(), true),
            FolderSpec::LostAndFound
        );
        assert_eq!(
            folder_for(DerezAction::Take, Uuid::nil(), false),
            FolderSpec::Objects
        );
        // A delete's own lookup ignores the destination (794–806): the
        // deleter's own object goes to Trash, someone else's to Lost and
        // Found. The destination still rides the job, for the 813–818 repeat
        // and the 869–871 fallback the region's worker resolves.
        assert_eq!(
            folder_for(DerezAction::Delete, dest, true),
            FolderSpec::Trash
        );
        assert_eq!(
            folder_for(DerezAction::Delete, Uuid::nil(), true),
            FolderSpec::Trash
        );
        assert_eq!(
            folder_for(DerezAction::Delete, dest, false),
            FolderSpec::LostAndFound
        );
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
    // produced for Take, TakeCopy and Delete-with-trash (Q212, Q213), read back
    // through Ferroan's own XML reader, narrowed and bundled the way the frame
    // and the region task do, and compared field by field with the recording —
    // the item, the asset and the `UpdateCreateInventoryItem` reply the packet
    // builder sends, down to its text conversion and CRC reading. The
    // service-call sequence belongs to the region task;
    // tools/take-oracle/README.md records it for the wire tests.

    use crate::{from_original_xml, to_coalesced_xml, to_original_xml};
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TakeFixture {
        crc: FixtureCrc,
        cases: Vec<TakeCase>,
    }

    // The CRC pins: the library's `Helpers.InventoryCRC` sum over all-zero ids
    // with the call site's constants, the same sum with each of the call's six
    // uuid arguments set to a distinct non-zero fixture uuid on its own, that
    // sum with all six at once, and every fixture uuid's `UUID.CRC()`. The
    // per-case item and asset ids are random, so a per-case CRC literal is not
    // storable; the formula is what the fixture pins. The per-argument sums
    // matter on their own: at the all-zero pin a dropped or duplicated uuid
    // term adds zero and nothing notices.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureCrc {
        zero_ids: u32,
        by_argument: Vec<FixtureArgumentCrc>,
        all_distinct: u32,
        uuids: Vec<FixtureUuidCrc>,
    }

    /// One uuid argument of the pinned sixteen-parameter `InventoryCRC`
    /// overload, recorded by the C# parameter's own name.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureArgumentCrc {
        argument: String,
        id: String,
        crc: u32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureUuidCrc {
        id: String,
        crc: u32,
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
        delete: bool,
        group_owned: bool,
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

    // The reply's wire block (`LLClientView.cs` 2879–2907) minus the two
    // random ids and the CRC, which the fixture aliases and pins the way the
    // item record and the top-level `crc` block do.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TakeCreateUpdate {
        item_id_random: bool,
        asset_id_random: bool,
        folder: String,
        callback_id: u32,
        creator_id: String,
        owner_id: String,
        group_id: String,
        group_owned: bool,
        base_mask: u32,
        owner_mask: u32,
        group_mask: u32,
        everyone_mask: u32,
        next_owner_mask: u32,
        asset_type: i8,
        inv_type: i8,
        flags: u32,
        sale_type: u8,
        sale_price: i32,
        name_wire: String,
        description_wire: String,
        creation_date_unix: bool,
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

    /// A recorded hex text field, byte for byte.
    fn hex_bytes(text: &str) -> Vec<u8> {
        assert!(
            text.len().is_multiple_of(2),
            "the recorded hex text has an odd length"
        );
        (0..text.len() / 2)
            .map(|i| {
                u8::from_str_radix(&text[2 * i..2 * i + 2], 16)
                    .unwrap_or_else(|error| panic!("{text}: {error}"))
            })
            .collect()
    }

    /// The recorded `UpdateCreateInventoryItem` reply against the packet
    /// ferroan builds for it: the worker's `copy_bundle` mirrors the added
    /// item into a [`CreateUpdateItem`] and posts it, and
    /// [`create_update_packet`] writes the wire block. Every field of
    /// `LLClientView.cs` 2879–2907 is compared — the masks, the types, the
    /// flags through the packet's `& 0x2000ff`, the sale fields, and the name
    /// and description as the hex `Util.StringToBytes256` bytes. The item and
    /// asset ids are the random version-4 ids the recording aliases, so a
    /// per-case CRC is not storable over them; the two tests below pin the
    /// formula against the recorded library sums, and the packet's own `crc`
    /// field against the recorded sum over six distinct ids.
    fn assert_reply(name: &str, reply: &TakeCreateUpdate, bundle: &TakeBundle, folder: Uuid) {
        use crate::create_update::{CreateUpdateItem, create_update_packet};
        assert!(
            reply.item_id_random && reply.asset_id_random,
            "{name}: the reply's ids are random"
        );
        assert!(reply.creation_date_unix, "{name}: reply unix creation date");
        let packet_item = CreateUpdateItem {
            // The worker stamps fresh version-4 ids; the packet's CRC rides
            // them, so the replay builds neither and compares the rest.
            item_id: Uuid::nil(),
            asset_id: Uuid::nil(),
            folder,
            // `Item.CreatorIdAsUuid` (InventoryItemBase.cs 95–106): the
            // creator text parsed as a uuid, zero when it does not parse.
            creator_id: Uuid::parse_str(&bundle.root.creator_id).unwrap_or_default(),
            owner_id: bundle.item_owner,
            // The copy path sets neither (CreateItemForObject 878–884).
            group_id: Uuid::nil(),
            group_owned: false,
            base_mask: bundle.perms.base,
            owner_mask: bundle.perms.current,
            group_mask: bundle.perms.group,
            everyone_mask: bundle.perms.everyone,
            next_owner_mask: bundle.perms.next,
            asset_type: ASSET_TYPE_OBJECT as i8,
            inv_type: INV_TYPE_OBJECT as i8,
            flags: bundle.flags,
            sale_type: bundle.root.sale_type,
            sale_price: bundle.root.sale_price,
            name: bundle.root.name.clone(),
            description: bundle.root.description.clone(),
            // The worker stamps the copy time; the recording aliases it as a
            // unix timestamp.
            creation_date: 0,
        };
        let packet = create_update_packet(Uuid::nil(), &packet_item);
        let block = &packet.inventory_data[0];
        // The packet carries the folder through untouched; the caller pins
        // the folder against the recording.
        assert_eq!(
            block.folder_id,
            fixture_uuid(&reply.folder),
            "{name}: packet folder passthrough"
        );
        assert_eq!(block.callback_id, reply.callback_id, "{name}: callback id");
        assert_eq!(
            block.creator_id,
            fixture_uuid(&reply.creator_id),
            "{name}: reply creator"
        );
        assert_eq!(
            block.owner_id,
            fixture_uuid(&reply.owner_id),
            "{name}: reply owner"
        );
        assert_eq!(
            block.group_id,
            fixture_uuid(&reply.group_id),
            "{name}: reply group"
        );
        assert_eq!(
            block.group_owned, reply.group_owned,
            "{name}: reply group owned"
        );
        assert_eq!(block.base_mask, reply.base_mask, "{name}: reply base mask");
        assert_eq!(
            block.owner_mask, reply.owner_mask,
            "{name}: reply owner mask"
        );
        assert_eq!(
            block.group_mask, reply.group_mask,
            "{name}: reply group mask"
        );
        assert_eq!(
            block.everyone_mask, reply.everyone_mask,
            "{name}: reply everyone mask"
        );
        assert_eq!(
            block.next_owner_mask, reply.next_owner_mask,
            "{name}: reply next-owner mask"
        );
        assert_eq!(block.type_, reply.asset_type, "{name}: reply asset type");
        assert_eq!(block.inv_type, reply.inv_type, "{name}: reply inv type");
        assert_eq!(block.flags, reply.flags, "{name}: reply flags");
        assert_eq!(block.sale_type, reply.sale_type, "{name}: reply sale type");
        assert_eq!(
            block.sale_price, reply.sale_price,
            "{name}: reply sale price"
        );
        assert_eq!(
            block.name,
            hex_bytes(&reply.name_wire),
            "{name}: reply name wire"
        );
        assert_eq!(
            block.description,
            hex_bytes(&reply.description_wire),
            "{name}: reply description wire"
        );
    }

    /// The fixture's `crc` block: the pinned library's own sums —
    /// `Helpers.InventoryCRC` over all-zero ids with the
    /// `SendInventoryItemCreateUpdate` call site's constants, the same sum
    /// with each of its six uuid arguments set to a distinct non-zero fixture
    /// uuid on its own and with all six at once, and every fixture uuid's
    /// `UUID.CRC()`. The per-case sums are not storable (the item and asset
    /// ids are random version-4 ids), so these are what the replay recomputes
    /// from: Ferroan's `uuid_crc` word reading and `inventory_crc`'s term set
    /// must reproduce all of them exactly, each uuid parameter carrying its
    /// own term.
    #[test]
    fn the_recorded_crc_sums_pin_the_wire_crc_reading() {
        let fixture: TakeFixture =
            serde_json::from_str(include_str!("../../../fixtures/take/cases.json"))
                .expect("the take fixture parses");
        for pinned in &fixture.crc.uuids {
            let id = fixture_uuid(&pinned.id);
            assert_eq!(
                crate::create_update::uuid_crc(id),
                pinned.crc,
                "{}: the uuid CRC",
                pinned.id
            );
        }
        let zero = Uuid::nil();
        assert_eq!(
            crate::create_update::inventory_crc(
                INV_TYPE_OBJECT as i8,
                ASSET_TYPE_OBJECT as i8,
                zero,
                zero,
                zero,
                zero,
                zero,
                zero,
                crate::create_update::FULL_MASK_PERMISSIONS
            ),
            fixture.crc.zero_ids,
            "the zero-ids CRC sum"
        );
        // One uuid argument at a time, each a distinct non-zero fixture uuid,
        // keyed by the C# parameter's own name. The all-zero sum above cannot
        // tell a term the port drops, duplicates or gives to the wrong
        // parameter: every uuid term contributes nothing to it. Naming the
        // parameter each sum varies is what pins all six.
        assert_eq!(
            fixture.crc.by_argument.len(),
            6,
            "the call's six uuid arguments"
        );
        let recorded = |argument: &str| -> Uuid {
            let pinned = fixture
                .crc
                .by_argument
                .iter()
                .find(|pinned| pinned.argument == argument)
                .unwrap_or_else(|| panic!("{argument}: the fixture records no sum for it"));
            let id = fixture_uuid(&pinned.id);
            let (asset, group, owner, creator, item, folder) = match argument {
                "assetID" => (id, zero, zero, zero, zero, zero),
                "groupID" => (zero, id, zero, zero, zero, zero),
                "ownerID" => (zero, zero, id, zero, zero, zero),
                "creatorID" => (zero, zero, zero, id, zero, zero),
                "itemID" => (zero, zero, zero, zero, id, zero),
                "folderID" => (zero, zero, zero, zero, zero, id),
                other => panic!("{other}: not one of the call's six uuid arguments"),
            };
            assert_eq!(
                crate::create_update::inventory_crc(
                    INV_TYPE_OBJECT as i8,
                    ASSET_TYPE_OBJECT as i8,
                    asset,
                    group,
                    owner,
                    creator,
                    item,
                    folder,
                    crate::create_update::FULL_MASK_PERMISSIONS,
                ),
                pinned.crc,
                "{argument}: the CRC with that one uuid argument"
            );
            id
        };
        let (asset_id, group_id, owner_id, creator_id, item_id, folder_id) = (
            recorded("assetID"),
            recorded("groupID"),
            recorded("ownerID"),
            recorded("creatorID"),
            recorded("itemID"),
            recorded("folderID"),
        );
        // All six at once. The wire CRC is a pure sum, so this also pins that
        // no term depends on another argument. The sum is symmetric in the six
        // ids, so which item field feeds which parameter cannot move it — in
        // C# either — and no recording of this field can pin that.
        assert_eq!(
            crate::create_update::inventory_crc(
                INV_TYPE_OBJECT as i8,
                ASSET_TYPE_OBJECT as i8,
                asset_id,
                group_id,
                owner_id,
                creator_id,
                item_id,
                folder_id,
                crate::create_update::FULL_MASK_PERMISSIONS,
            ),
            fixture.crc.all_distinct,
            "the CRC over six distinct uuid arguments"
        );
    }

    /// The reply packet's own `crc` field, against the recorded sum.
    ///
    /// `assert_reply` above compares every other field of the built packet with
    /// the recording and skips this one, because the worker stamps random
    /// version-4 item and asset ids and a per-case sum over them is not
    /// storable. `create_update_packet` is nevertheless the only place that
    /// turns a [`CreateUpdateItem`] into the wire block, and its wiring is
    /// pinned here rather than left to the formula test above, which calls
    /// `inventory_crc` directly and so cannot see what the packet builder hands
    /// it: which item field feeds which of the sixteen arguments, that the two
    /// type bytes ride the sum, and that the sum reaches the packet at all.
    ///
    /// The item is built from the fixture's six distinct `byArgument` ids, so
    /// the recorded `allDistinct` is exactly the sum it must carry. The sum is
    /// symmetric in the six ids, so this cannot say which field feeds which
    /// argument — no recording can, and `LLClientView.cs` 2909–2915 is
    /// symmetric the same way — but it does say that all six ride it once each,
    /// that none is doubled or replaced by zero, and that the field is written.
    #[test]
    fn the_packet_carries_the_recorded_crc_sum() {
        use crate::create_update::{CreateUpdateItem, create_update_packet};
        let fixture: TakeFixture =
            serde_json::from_str(include_str!("../../../fixtures/take/cases.json"))
                .expect("the take fixture parses");
        let recorded = |argument: &str| -> Uuid {
            let pinned = fixture
                .crc
                .by_argument
                .iter()
                .find(|pinned| pinned.argument == argument)
                .unwrap_or_else(|| panic!("{argument}: the fixture records no sum for it"));
            fixture_uuid(&pinned.id)
        };
        let item = CreateUpdateItem {
            item_id: recorded("itemID"),
            asset_id: recorded("assetID"),
            folder: recorded("folderID"),
            creator_id: recorded("creatorID"),
            owner_id: recorded("ownerID"),
            group_id: recorded("groupID"),
            // None of these enter the sum. They are set to the values a copied
            // object carries so the packet is a real one, and `assert_reply`
            // compares the wire fields they produce against the recording.
            group_owned: false,
            base_mask: 0x8e00f,
            owner_mask: 0x8e00f,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0x80000,
            asset_type: ASSET_TYPE_OBJECT as i8,
            inv_type: INV_TYPE_OBJECT as i8,
            flags: 0,
            sale_type: 0,
            sale_price: 0,
            name: "box".to_owned(),
            description: String::new(),
            creation_date: 1_700_000_000,
        };
        let packet = create_update_packet(Uuid::nil(), &item);
        assert_eq!(
            packet.inventory_data.len(),
            1,
            "C# allocates one block, and the replay reads the first"
        );
        assert_eq!(
            packet.inventory_data[0].crc, fixture.crc.all_distinct,
            "the packet's crc is the sum the pinned module recorded over these six ids"
        );
        // A control that the assertion is not satisfied by a constant: zeroing
        // one of the six moves the packet's crc, and it is not the zero-ids sum
        // either, so the field carries these ids and not a fixed value.
        let mut zeroed = item.clone();
        zeroed.group_id = Uuid::nil();
        let without = create_update_packet(Uuid::nil(), &zeroed);
        assert_ne!(
            without.inventory_data[0].crc, packet.inventory_data[0].crc,
            "dropping one of the six ids moves the packet's crc"
        );
        assert_ne!(
            without.inventory_data[0].crc, fixture.crc.zero_ids,
            "and the sum is not the zero-ids constant"
        );
    }

    #[test]
    fn the_take_oracle_records_match_ferroan_s_plan_and_xml() {
        let fixture: TakeFixture =
            serde_json::from_str(include_str!("../../../fixtures/take/cases.json"))
                .expect("the take fixture parses");
        assert_eq!(fixture.cases.len(), 20);
        let taker = fixture_uuid("00000000-0000-4000-8000-000000000001");
        let objects = fixture_uuid("00000000-0000-4000-8000-000000000010");
        let lost_and_found = fixture_uuid("00000000-0000-4000-8000-000000000011");
        let trash = fixture_uuid("00000000-0000-4000-8000-000000000013");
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
            let action = if case.input.delete {
                DerezAction::Delete
            } else if case.input.take {
                DerezAction::Take
            } else {
                DerezAction::TakeCopy
            };
            let bundles = plan_bundles(
                taker,
                action,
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
            // C# answers an added item with UpdateCreateInventoryItem when the
            // deleter owns the item (`isowner`, `CopyBundleToInventory`
            // 623–640): every take and take-copy, whose item is the taker's,
            // and a delete only when the deleter owns the copy. A delete of
            // another's object answers the item owner's presence instead, and
            // the fixture scene holds no presence for that owner — the
            // recording shows the silence.
            let replied = bundles
                .iter()
                .filter(|bundle| bundle.item_owner == taker)
                .count();
            assert_eq!(
                case.expected.create_updates.len(),
                replied,
                "{name}: C# answers the items the deleter owns"
            );
            let mut replies = case.expected.create_updates.iter();
            for (index, bundle) in bundles.iter().enumerate() {
                let asset = &case.expected.assets[index];
                let item = &case.expected.items[index];
                // This bundle's recorded reply, when the deleter owns the
                // item; the recording lists the replies in admitted order.
                let reply = if bundle.item_owner == taker {
                    Some(replies.next().unwrap_or_else(|| {
                        panic!("{name}: the recording stopped replying at bundle {index}")
                    }))
                } else {
                    None
                };
                let wanted = match bundle.folder {
                    FolderSpec::Objects => objects,
                    FolderSpec::LostAndFound => lost_and_found,
                    FolderSpec::Trash => trash,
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
                } else {
                    assert_eq!(fixture_uuid(&item.folder), wanted, "{name}: item folder");
                }
                // `CreateItemForObject`'s `Owner = userID` (731–767, 884): the
                // taker for a take, the object owner or the last owner for a
                // delete.
                assert_eq!(
                    fixture_uuid(&item.owner),
                    bundle.item_owner,
                    "{name}: item owner"
                );
                // The reply describes the item that was added, so it carries
                // the folder the fallback moved it to when one did.
                let reply_folder = if name == "take-explicit-folder-add-fails" {
                    objects
                } else {
                    wanted
                };
                if let Some(reply) = reply {
                    assert_eq!(
                        fixture_uuid(&reply.folder),
                        reply_folder,
                        "{name}: reply folder"
                    );
                    assert_reply(name, reply, bundle, reply_folder);
                }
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
    /// `CreateItemForObject` (785–877): the zero-destination block (813–834)
    /// asks Object for another's group and LostAndFound for the taker's own,
    /// the unconditional TakeCopy override (837–838) asks Object once more, an
    /// explicit folder asks nothing, a refused add repeats the type lookup
    /// through `Scene.AddInventoryItem`'s fallback (626–648), and the delete
    /// branch (794–806) asks Trash for the deleter's own object and Lost and
    /// Found for another's once per bundle. No recorded delete reaches the
    /// destination tail: the oracle's folder fake answers every lookup, so
    /// neither the 813–818 repeat nor the 869–871 fallback runs, and the
    /// counts here are the successful-lookup counts. `docs/found/Q213.md`
    /// records that gap and the three `take_drive.rs` tests that pin the tail
    /// instead. The bundles are compared as a set, because the recording lists
    /// them in admitted order and the plan's own order is what the item
    /// comparison above pins.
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
            // while the region coalesces. Two cases never count one: a
            // group-owned delete, whose root owner is the group, and a take
            // with an explicit destination, which asks no type lookup at all.
            let taker_bundles =
                if case.input.group_owned || (!case.input.delete && !zero_destination) {
                    0
                } else if case.input.taker_owns {
                    bundles
                } else if case.input.split_owners {
                    1.min(bundles)
                } else {
                    0
                };
            let mut wanted = if case.input.delete {
                // Every recorded delete's lookup answers, so the folder branch
                // (794–806) sets the folder and neither tail runs: an explicit
                // destination asks nothing — 813's `folderID.IsZero()` guard
                // would skip the repeat anyway — and the plain case asks once,
                // Trash for the deleter's own object, Lost and Found for
                // another's.
                let mut wanted = vec![FOLDER_TYPE_TRASH; taker_bundles];
                wanted.resize(
                    wanted.len() + (bundles - taker_bundles),
                    FOLDER_TYPE_LOST_AND_FOUND,
                );
                wanted
            } else {
                let mut wanted = vec![FOLDER_TYPE_LOST_AND_FOUND; taker_bundles];
                wanted.resize(
                    wanted.len() + (bundles - taker_bundles) * usize::from(zero_destination),
                    FOLDER_TYPE_OBJECT,
                );
                if !case.input.take {
                    wanted.resize(wanted.len() + bundles, FOLDER_TYPE_OBJECT);
                }
                wanted
            };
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
                *code == -1
                    || *code == FOLDER_TYPE_OBJECT
                    || *code == FOLDER_TYPE_LOST_AND_FOUND
                    || *code == FOLDER_TYPE_TRASH,
                "a folder type Ferroan does not resolve: {code}"
            );
        }
        assert!(every.contains(&FOLDER_TYPE_OBJECT));
        assert!(every.contains(&FOLDER_TYPE_LOST_AND_FOUND));
        assert!(every.contains(&FOLDER_TYPE_TRASH));
    }
}

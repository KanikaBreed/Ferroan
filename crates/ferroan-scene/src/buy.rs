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

// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/World/Objects/BuySell/BuySellModule.cs
//     (BuyObject 107–275: the copy branch's item masks 213–225,
//      the contents branch's move 245–267)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (SetOwner 3918–3944)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//     (ChangeInventoryOwner 234–261, ApplyNextOwnerPermissions 1820–1831)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (CreateAgentInventoryItemFromTask 1950–2023,
//      RemoveNonCopyTaskItemFromPrim 2028–2047)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The buy's pure plans (Q711, P5.37): what `BuySellModule.BuyObject` and
//! the scene's inventory moves compute on cloned parts, away from the live
//! store. The frame runs the gates and the alerts, resolves the root and the
//! buyer's presence, and either commits the original branch through
//! [`StoredScene::buy_original`](crate::stored_scene) or sends the copy and
//! contents jobs to the region's buy worker, which runs the copies of
//! [`copy_item_perms`] and [`agent_item_from_task`] over the job's snapshot
//! the way [`plan_bundles`](crate::take) runs over a take job's.
//!
//! The sale-type bytes are `SaleType` (libopenmetaverse `OpenMetaverse.Types/
//! Enums.cs` 258): Not 0, Original 1, Copy 2, Contents 3. The module's sale
//! checks reject every type but these before `BuyObject` runs, and
//! `BuyObject`'s `switch` answers nothing for any other byte — a part that
//! carries one and a block that names it pass the checks and buy nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ferroan_types::{
    PERM_COPY, PERM_MOVE, PERM_TRANSFER, apply_folded_permissions, apply_no_mod_folded_permissions,
    fix_and_fold_permissions,
};
use tokio::sync::mpsc::{Receiver, error::TryRecvError};
use uuid::Uuid;

use crate::objects::{InventoryItem, ObjectPart};
use crate::take::{INV_TYPE_OBJECT, current_and_folded_next_permissions};

/// `SaleType.Not`: the part is not for sale, and the module's first check
/// rejects the block.
pub const SALE_TYPE_NOT: u8 = 0;
/// `SaleType.Original`: the in-place sale — `BuyObject`'s first branch.
pub const SALE_TYPE_ORIGINAL: u8 = 1;
/// `SaleType.Copy`: the copied sale — `BuyObject`'s second branch.
pub const SALE_TYPE_COPY: u8 = 2;
/// `SaleType.Contents`: the contents sale — `BuyObject`'s third branch.
pub const SALE_TYPE_CONTENTS: u8 = 3;

/// `InventoryItemFlags.ObjectOverwriteBase` through
/// `ObjectOverwriteNextOwner` (libopenmetaverse `InventoryManager.cs`
/// 99–107): the five overwrite bits the contents fold clears beside the slam
/// bit it sets.
const ITEM_OVERWRITE_MASK: u32 =
    0x0001_0000 | 0x0002_0000 | 0x0004_0000 | 0x0008_0000 | 0x0010_0000;

/// The alert `BuyObject`'s inventory-add refusal sends when the copy's item
/// could not be added (`BuySellModule.cs` 237, through the dialog module's
/// `SendAlertToUser`).
pub const COPY_INVENTORY_UNAVAILABLE: &str = "Cannot buy now. Your inventory is unavailable";

/// The message `CreateAgentInventoryItemFromTask` answers when the task item
/// lacks the transfer permission for a buyer who does not own it
/// (`Scene.Inventory.cs` 1964–1968). The "Item not found: {id}" twin cannot
/// fire on the buy path: the move iterates the root's own item list, and
/// every id it carries resolves by construction.
pub const ITEM_NO_TRANSFER: &str = "Item doesn't have the Transfer permission.";

/// The item masks `BuyObject`'s copy branch computes (213–225):
/// `CurrentAndFoldedNextPermissions` with the no-mod folded permissions
/// applied, narrowed by the root's next-owner mask and fixed and folded —
/// base and current both that result, the other three its intersections with
/// the root's masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyPerms {
    pub base: u32,
    pub current: u32,
    pub next: u32,
    pub everyone: u32,
    pub group: u32,
}

/// [`CopyPerms`] over the job's group snapshot, root first. The sale reset
/// the branch serializes between does not touch a mask, so the snapshot
/// carries every input.
pub fn copy_item_perms(parts: &[ObjectPart]) -> CopyPerms {
    let Some((root, _)) = parts.split_first() else {
        return CopyPerms {
            base: 0,
            current: 0,
            next: 0,
            everyone: 0,
            group: 0,
        };
    };
    let mut perms = current_and_folded_next_permissions(parts);
    // `ApplyNoModFoldedPermissions(perms, ref perms)`: the folded source and
    // the target are the same value here.
    perms = apply_no_mod_folded_permissions(perms, perms);
    perms &= root.next_owner_mask;
    let perms = fix_and_fold_permissions(perms);
    CopyPerms {
        base: perms,
        current: perms,
        next: root.next_owner_mask & perms,
        everyone: root.everyone_mask & perms,
        group: root.group_mask & perms,
    }
}

/// The agent item `CreateAgentInventoryItemFromTask` (1950–2023) builds from
/// one task item: the fields the copy carries and the five masks the fold
/// branch or the direct branch computes. The item's id, folder and creation
/// date are not here — the id is random per item, the folder the new folder
/// the move creates, and the date the `InventoryItemBase` initializer stamps
/// from the wall clock when the worker adds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentTaskItem {
    pub creator_id: String,
    pub creator_data: String,
    pub owner_id: Uuid,
    pub asset_id: Uuid,
    pub description: String,
    pub name: String,
    pub asset_type: i32,
    pub inv_type: i32,
    pub flags: u32,
    pub experience_id: Uuid,
    pub base_mask: u32,
    pub current_mask: u32,
    pub next_owner_mask: u32,
    pub everyone_mask: u32,
    pub group_mask: u32,
}

/// `CreateAgentInventoryItemFromTask` (1950–2023): the transfer check for a
/// buyer who does not own the item, then the fields, then the masks. The
/// fold branch runs when the prim's owner is not the buyer and permissions
/// propagate; an object-type item folds its current permissions through the
/// target, any other item only narrows, and both branches always unlock the
/// move and slam the next rez. The direct branch copies the five masks as
/// they are and touches no flag. `part_owner` is the root's owner when the
/// move runs — a contents buy does not transfer the object, so it is the
/// seller for a stranger's buy and the buyer for their own.
pub fn agent_item_from_task(
    task: &InventoryItem,
    dest: Uuid,
    part_owner: Uuid,
    propagate: bool,
) -> Result<AgentTaskItem, &'static str> {
    if dest != task.owner_id && task.current_permissions & PERM_TRANSFER == 0 {
        return Err(ITEM_NO_TRANSFER);
    }
    let mut item = AgentTaskItem {
        // `taskItem.CreatorID.ToString()`: the bare uuid the identification
        // carries. A task item's identification parses without the endpoint
        // slash the part's gains (`TaskInventoryItem.cs` 73–101), so this is
        // [`item_creator`](crate::xml)'s split, and the data rides the
        // `CreatorData` text below, as the C# field pair does.
        creator_id: crate::xml::item_creator(&task.creator_id).0.to_string(),
        // `TaskInventoryItem.CreatorData`, which a stored row leaves unset
        // and the C# field defaults to the empty string.
        creator_data: task.xml_creator_data.clone().unwrap_or_default(),
        owner_id: dest,
        asset_id: task.asset_id,
        description: task.description.clone(),
        name: task.name.clone(),
        asset_type: task.asset_type,
        inv_type: task.inv_type,
        flags: task.flags,
        experience_id: task.experience_id,
        base_mask: 0,
        current_mask: 0,
        next_owner_mask: 0,
        everyone_mask: 0,
        group_mask: 0,
    };
    if part_owner != dest && propagate {
        let mut perms = task.base_permissions & task.next_permissions;
        if task.inv_type == INV_TYPE_OBJECT {
            perms = apply_folded_permissions(task.current_permissions, perms);
            perms = fix_and_fold_permissions(perms);
        } else {
            perms &= task.current_permissions;
        }
        // always unlock
        perms |= PERM_MOVE;
        item.base_mask = perms;
        item.current_mask = perms;
        item.next_owner_mask = perms & task.next_permissions;
        item.everyone_mask = perms & task.everyone_permissions;
        item.group_mask = perms & task.group_permissions;
        item.flags |= crate::take::ITEM_FLAG_SLAM_PERM;
        item.flags &= !ITEM_OVERWRITE_MASK;
    } else {
        item.base_mask = task.base_permissions;
        item.current_mask = task.current_permissions;
        item.next_owner_mask = task.next_permissions;
        item.everyone_mask = task.everyone_permissions;
        item.group_mask = task.group_permissions;
    }
    Ok(item)
}

/// `RemoveNonCopyTaskItemFromPrim` (2028–2047): the item leaves the prim
/// when it cannot be copied and permissions are not bypassed. The script
/// events the LSL branch removes and the active-script count it lowers have
/// no Ferroan path yet (Phase 4 scripts), so the removal itself is the whole
/// of it here.
pub fn removes_from_prim(task: &InventoryItem, bypass: bool) -> bool {
    !bypass && task.current_permissions & PERM_COPY == 0
}

/// `SceneObjectPart.CreatorID`/`CreatorData` (567–583) for the copy branch's
/// asset and item: the part's database-spelling identification splits into
/// the bare uuid text the asset's creator and the item's `CreatorId` carry
/// (`CreateAsset(..., rootpart.CreatorID)`, `item.CreatorId =
/// rootpart.CreatorID.ToString()`), and the item's `CreatorData` is the
/// part's XML creator data unchanged — the same split and the same source
/// [`take_root`](crate::take::take_root) runs for the take's item.
pub fn part_creator_fields(part: &ObjectPart) -> (String, String) {
    let (creator, _) = crate::xml::part_creator(&part.creator_id);
    (
        creator.to_string(),
        part.xml_creator_data.clone().unwrap_or_default(),
    )
}

/// `SceneObjectGroup.SetOwner` (3918–3944) over cloned parts: per part the
/// last-owner step — a part whose group is not its owner stamps its owner
/// first — and the buyer's ownership with the packet-less group id the
/// module passes (`remoteClient.ActiveGroupId`, zero by default). The
/// next-owner fold runs when the root's owner changed and permissions are
/// not bypassed; it is idempotent, and the propagate loop below runs it
/// again per part as the C# does.
pub(crate) fn apply_set_owner(parts: &mut [ObjectPart], buyer: Uuid, cgroup: Uuid, bypass: bool) {
    let Some((root, _)) = parts.split_first() else {
        return;
    };
    let old_owner = root.owner_id;
    for part in parts.iter_mut() {
        if part.group_id != part.owner_id {
            part.last_owner_id = part.owner_id;
        }
        part.owner_id = buyer;
        part.group_id = cgroup;
    }
    if old_owner != buyer && !bypass {
        crate::prim_flags::apply_next_owner(parts);
    }
}

/// The propagate loop (`BuySellModule.cs` 135–144): per part, the inventory
/// owner change and the part's own next-owner fold. `ChangeInventoryOwner`
/// (`SceneObjectPartInventory.cs` 234–261) stamps the item's last owner when
/// the buyer differs, moves the item, and steps the part's inventory serial
/// and the group's changed flag; the last-owner, serial and changed
/// bookkeeping lands on the part here, and the group's changed flag is the
/// frame's stamp the branch takes anyway. The fold runs for every part: the
/// owner change's empty-inventory return (240–244) steps nothing, but
/// `ApplyNextOwnerPermissions` beside it in the loop folds the masks even
/// then — a self-buy of an empty-prim object folds nothing else, and this
/// fold is what the recording shows.
pub(crate) fn apply_propagate_inventory(parts: &mut [ObjectPart], buyer: Uuid) {
    for part in parts {
        if !part.items.is_empty() {
            for item in &mut part.items {
                if buyer != item.owner_id {
                    item.last_owner_id = item.owner_id;
                }
                item.owner_id = buyer;
            }
            part.inventory_serial = Some(part.inventory_serial.unwrap_or(0).wrapping_add(1));
        }
        crate::prim_flags::apply_next_owner(std::slice::from_mut(part));
    }
}

/// One admitted copy or contents buy, on its way to the region's buy worker.
/// The frame resolved the buyer's presence, the part and the sale checks;
/// the sale type here is [`SALE_TYPE_COPY`] or [`SALE_TYPE_CONTENTS`], and
/// every other byte bought nothing before the job was sent.
#[derive(Clone, Debug)]
pub struct BuyJob {
    /// The buyer: the copy item's owner, the contents folder's owner, the
    /// HTTP principal of every service call, and the recipient of the
    /// create-update reply and the folder updates.
    pub buyer: Uuid,
    /// The sale type the block carried.
    pub sale_type: u8,
    /// The packet's `CategoryID` — the copy item's folder, used as it
    /// arrives with no lookup, the way `CreateItemForObject`'s explicit
    /// destination is (the contents move never reads it: its folder is the
    /// new one it creates).
    pub category: Uuid,
    /// The copy's group snapshot, root first, with the sale reset the
    /// serializer sees already applied (`BuySellModule.cs` 176–188: the
    /// reset to Not, 10 and click action 0, restored before the branch
    /// ends, so the original keeps its sale). `None` for a contents buy.
    pub group: Option<crate::ObjectGroup>,
    /// The contents buy's root: its local id — the prim removals target it
    /// — its name, which is the new folder's name, its owner, which decides
    /// the fold branch per item, and its task items in stored order, the
    /// list `GetInventoryList` answers. `None` for a copy.
    pub contents: Option<ContentsSnapshot>,
}

/// The contents buy's root snapshot: the root part's own inventory — the
/// pin's move lists `rootpart.Inventory.GetInventoryList()`
/// (`BuySellModule.cs` 243), so a child part's items are never listed and
/// never moved.
#[derive(Clone, Debug)]
pub struct ContentsSnapshot {
    /// The root's local id at plan time.
    pub root: u32,
    /// `rootpart.Name`, the new folder's name (`MoveTaskInventoryItems`
    /// 2258).
    pub name: String,
    /// The root's owner when the move runs. A contents buy does not transfer
    /// the object, so this is the seller for a stranger's buy.
    pub owner: Uuid,
    /// The task items in stored order, each with the fields
    /// [`agent_item_from_task`] reads.
    pub items: Vec<InventoryItem>,
}

/// The queue the frame's copy and contents buys travel on, mirroring
/// [`TakeInbox`](crate::take::TakeInbox): the region's buy worker takes the
/// receiver once and copies each admitted job.
pub struct BuyInbox {
    rx: Receiver<BuyJob>,
    waiting: Arc<AtomicUsize>,
}

impl BuyInbox {
    /// Pair a receiver with the counter the frame reserves against.
    pub fn new(rx: Receiver<BuyJob>, waiting: Arc<AtomicUsize>) -> Self {
        Self { rx, waiting }
    }

    /// Take the next job, freeing its slot when one arrives. `None` once the
    /// channel is closed and drained.
    pub async fn recv(&mut self) -> Option<BuyJob> {
        let job = self.rx.recv().await?;
        self.free_slot();
        Some(job)
    }

    /// The non-blocking [`Self::recv`].
    pub fn try_recv(&mut self) -> Result<BuyJob, TryRecvError> {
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

#[cfg(test)]
mod tests {
    //! The plan tests: the transforms the region's buy worker runs, each
    //! against the object-buy fixture's pin recording. The frame replay
    //! (`frame.rs`) proves the gates, the alerts and the job contents; these
    //! prove what the worker's half of each job computes — the copy item's
    //! masks, the moved items' masks and flags, the removals, and the two
    //! descendents packets the move sends.

    use super::*;
    use crate::descendents::{
        FolderRow, ItemRow, descendents_packets, folder_data_block, item_data_block,
        null_folder_block, null_item_block,
    };
    use crate::take::ITEM_FLAG_SLAM_PERM;
    use ferroan_protocol::msgs::inventory_descendents::ItemData;
    use uuid::Uuid;

    /// The pin's recordings: the world specs, the before states, the service
    /// rows the move and the copy leave behind, and the wire packets.
    const FIXTURE: &str = include_str!("../../../fixtures/object-buy/cases.json");

    fn case_named(name: &str) -> serde_json::Value {
        let cases: serde_json::Value = serde_json::from_str(FIXTURE).expect("the fixture parses");
        cases
            .as_array()
            .expect("the fixture is an array")
            .iter()
            .find(|case| case["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("the fixture has no case {name}"))
            .clone()
    }

    fn fx_uuid(value: &serde_json::Value) -> Uuid {
        Uuid::parse_str(value.as_str().expect("a uuid text"))
            .unwrap_or_else(|error| panic!("a fixture uuid: {error}"))
    }

    fn u32_of(value: &serde_json::Value, what: &str) -> u32 {
        value
            .as_u64()
            .unwrap_or_else(|| panic!("a {what}"))
            .try_into()
            .expect("a u32")
    }

    fn i32_of(value: &serde_json::Value, what: &str) -> i32 {
        value.as_i64().unwrap_or_else(|| panic!("a {what}")) as i32
    }

    /// The wire bytes of a recorded text field: `Util.StringToBytes256`'s
    /// shape — the text's bytes, one NUL terminator, and nothing at all for
    /// the empty field.
    fn wire_text(text: &str) -> Vec<u8> {
        if text.is_empty() {
            return Vec::new();
        }
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        bytes
    }

    /// One recorded task item as the prim's inventory holds it: the fields
    /// [`agent_item_from_task`] and [`removes_from_prim`] read.
    fn task_item(recorded: &serde_json::Value) -> InventoryItem {
        InventoryItem {
            item_id: fx_uuid(&recorded["item_id"]),
            parent_part_id: Uuid::nil(),
            asset_id: fx_uuid(&recorded["asset_id"]),
            parent_id: Uuid::nil(),
            inv_type: i32_of(&recorded["inv_type"], "an inv type"),
            asset_type: i32_of(&recorded["type"], "an asset type"),
            name: recorded["name"].as_str().expect("a name").to_owned(),
            description: recorded["description"]
                .as_str()
                .expect("a description")
                .to_owned(),
            creation_date: u32_of(&recorded["creation_date"], "a creation date"),
            creator_id: recorded["creator_id"]
                .as_str()
                .expect("a creator")
                .to_owned(),
            // The stored row leaves CreatorData unset; the recording's empty
            // text is the C# field default the port reproduces.
            xml_creator_data: None,
            owner_id: fx_uuid(&recorded["owner"]),
            last_owner_id: fx_uuid(&recorded["last_owner"]),
            group_id: fx_uuid(&recorded["group_id"]),
            next_permissions: u32_of(&recorded["next"], "a next mask"),
            current_permissions: u32_of(&recorded["current"], "a current mask"),
            base_permissions: u32_of(&recorded["base"], "a base mask"),
            everyone_permissions: u32_of(&recorded["everyone"], "an everyone mask"),
            group_permissions: u32_of(&recorded["group"], "a group mask"),
            flags: u32_of(&recorded["flags"], "flags"),
            experience_id: fx_uuid(&recorded["experience_id"]),
            running: true,
        }
    }

    /// The recorded root as the group snapshot carries it.
    fn root_part(recorded: &serde_json::Value) -> ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid = fx_uuid(&recorded["uuid"]);
        part.name = recorded["name"].as_str().expect("a name").to_owned();
        part.owner_id = fx_uuid(&recorded["owner"]);
        part.group_id = fx_uuid(&recorded["group_id"]);
        part.last_owner_id = fx_uuid(&recorded["last_owner"]);
        part.base_mask = u32_of(&recorded["base_mask"], "a base mask");
        part.owner_mask = u32_of(&recorded["owner_mask"], "an owner mask");
        part.next_owner_mask = u32_of(&recorded["next_owner_mask"], "a next mask");
        part.everyone_mask = u32_of(&recorded["everyone_mask"], "an everyone mask");
        part.group_mask = u32_of(&recorded["group_mask"], "a group mask");
        part.sale_type = recorded["sale_type"].as_u64().expect("a sale type") as u8;
        part.sale_price = i32_of(&recorded["sale_price"], "a sale price");
        part.click_action = recorded["click_action"].as_u64().expect("a click action") as u8;
        part.items = recorded["items"]
            .as_array()
            .expect("an item list")
            .iter()
            .map(task_item)
            .collect();
        part
    }

    fn recorded_root(case: &serde_json::Value) -> serde_json::Value {
        case["before"]["groups"][0]["members"][0].clone()
    }

    /// One recorded service item as the block row `CreateItemDataBlock`
    /// (`LLClientView.cs` 2512–2551) reads it — the worker's `item_row` over
    /// the read-back. The ids the move creates are random per run and the
    /// recording labels them, so the test picks stand-ins; the creation date
    /// is the wall clock the initializer stamps, which only the CRC reads.
    fn service_row(recorded: &serde_json::Value, folder_id: Uuid, item_id: Uuid) -> ItemRow {
        ItemRow {
            item_id,
            folder_id,
            creator_id: recorded["creator_id"]
                .as_str()
                .expect("a creator")
                .to_owned(),
            owner_id: fx_uuid(&recorded["owner"]),
            group_id: fx_uuid(&recorded["group_id"]),
            group_owned: recorded["group_owned"].as_bool().expect("group owned"),
            base_mask: u32_of(&recorded["base"], "a base mask"),
            current_mask: u32_of(&recorded["current"], "a current mask"),
            group_mask: u32_of(&recorded["group"], "a group mask"),
            everyone_mask: u32_of(&recorded["everyone"], "an everyone mask"),
            next_owner_mask: u32_of(&recorded["next"], "a next mask"),
            asset_type: i32_of(&recorded["asset_type"], "an asset type"),
            inv_type: i32_of(&recorded["inv_type"], "an inv type"),
            flags: u32_of(&recorded["flags"], "flags"),
            sale_type: recorded["sale_type"].as_u64().expect("a sale type") as u8,
            sale_price: i32_of(&recorded["sale_price"], "a sale price"),
            name: recorded["name"].as_str().expect("a name").to_owned(),
            description: recorded["description"]
                .as_str()
                .expect("a description")
                .to_owned(),
            creation_date: 1_600_000_000,
            asset_id: fx_uuid(&recorded["asset_id"]),
        }
    }

    /// The copy branch's item masks (`BuySellModule.cs` 213–225)
    /// against the recording's copy item: base and current the folded result,
    /// the other three its intersections with the root's masks, and the slam
    /// flag the worker stamps beside it.
    #[test]
    fn the_copy_case_carries_the_recorded_perms() {
        let case = case_named("copy-buy-copies");
        let root = root_part(&recorded_root(&case));
        let perms = copy_item_perms(&[root]);
        let recorded = &case["scene"]["services"]["items"][0];
        assert_eq!(perms.base, u32_of(&recorded["base"], "a base mask"));
        assert_eq!(
            perms.current,
            u32_of(&recorded["current"], "a current mask")
        );
        assert_eq!(perms.next, u32_of(&recorded["next"], "a next mask"));
        assert_eq!(
            perms.everyone,
            u32_of(&recorded["everyone"], "an everyone mask")
        );
        assert_eq!(perms.group, u32_of(&recorded["group"], "a group mask"));
        // The recorded copy item carries the slam flag, the constant the
        // contents fold stamps as well.
        assert_eq!(
            u32_of(&recorded["flags"], "flags"),
            ITEM_FLAG_SLAM_PERM,
            "the copy item's slam flag"
        );
    }

    /// The contents move's items for a stranger: the fold branch
    /// (`Scene.Inventory.cs` 1989–2011) against the recording's moved items,
    /// field for field — the object-type items fold through the target and the
    /// script narrows, both unlock the move, slam the next rez and clear the
    /// five overwrite bits, which the first item's stored flags carried.
    #[test]
    fn the_contents_moves_carry_the_recorded_items() {
        let case = case_named("contents-buy-stranger-moves");
        let root = recorded_root(&case);
        let dest = fx_uuid(&case["world"]["agents"]["stranger"]);
        let part_owner = fx_uuid(&root["owner"]);
        assert_ne!(dest, part_owner, "the stranger does not own the prim");
        let recorded_items = case["scene"]["services"]["items"]
            .as_array()
            .cloned()
            .expect("the moved items");
        let before = root["items"].as_array().cloned().expect("the task items");
        assert_eq!(before.len(), recorded_items.len());
        for task_recorded in &before {
            let task = task_item(task_recorded);
            let moved = agent_item_from_task(&task, dest, part_owner, true)
                .unwrap_or_else(|error| panic!("{}: {error}", task.name));
            let recorded = recorded_items
                .iter()
                .find(|row| row["name"].as_str() == Some(task.name.as_str()))
                .unwrap_or_else(|| panic!("the recording has no moved item {}", task.name));
            assert_eq!(moved.owner_id, dest, "{}: the owner", task.name);
            assert_eq!(
                moved.asset_id,
                fx_uuid(&recorded["asset_id"]),
                "{}: the asset",
                task.name
            );
            assert_eq!(moved.name, task.name, "{}: the name", task.name);
            assert_eq!(
                moved.description, task.description,
                "{}: the description",
                task.name
            );
            assert_eq!(
                moved.asset_type,
                i32_of(&recorded["asset_type"], "an asset type")
            );
            assert_eq!(moved.inv_type, i32_of(&recorded["inv_type"], "an inv type"));
            assert_eq!(
                moved.base_mask,
                u32_of(&recorded["base"], "a base mask"),
                "{}: base",
                task.name
            );
            assert_eq!(
                moved.current_mask,
                u32_of(&recorded["current"], "a current mask"),
                "{}: current",
                task.name
            );
            assert_eq!(
                moved.next_owner_mask,
                u32_of(&recorded["next"], "a next mask"),
                "{}: next",
                task.name
            );
            assert_eq!(
                moved.everyone_mask,
                u32_of(&recorded["everyone"], "an everyone mask"),
                "{}: everyone",
                task.name
            );
            assert_eq!(
                moved.group_mask,
                u32_of(&recorded["group"], "a group mask"),
                "{}: group",
                task.name
            );
            assert_eq!(
                moved.flags,
                u32_of(&recorded["flags"], "flags"),
                "{}: flags",
                task.name
            );
            assert_eq!(
                moved.creator_id,
                recorded["creator_id"].as_str().expect("a creator")
            );
            assert_eq!(
                moved.creator_data,
                recorded["creator_data"].as_str().expect("creator data")
            );
            assert_eq!(moved.experience_id, fx_uuid(&recorded["experience_id"]));
        }
    }

    /// The owner taking their own contents: the direct branch
    /// (`Scene.Inventory.cs` 2012–2019) — the five masks as they are and no
    /// flag touched — against the recording's moved item.
    #[test]
    fn the_owner_takes_the_direct_branch() {
        let case = case_named("contents-buy-owner-takes");
        let root = recorded_root(&case);
        let dest = fx_uuid(&case["world"]["agents"]["owner"]);
        let part_owner = fx_uuid(&root["owner"]);
        assert_eq!(dest, part_owner, "the owner owns the prim");
        let task = task_item(&root["items"][0]);
        let moved = agent_item_from_task(&task, dest, part_owner, true)
            .expect("the owner takes their own item");
        assert_eq!(moved.base_mask, task.base_permissions);
        assert_eq!(moved.current_mask, task.current_permissions);
        assert_eq!(moved.next_owner_mask, task.next_permissions);
        assert_eq!(moved.everyone_mask, task.everyone_permissions);
        assert_eq!(moved.group_mask, task.group_permissions);
        assert_eq!(moved.flags, 0, "the direct branch touches no flag");
        let recorded = &case["scene"]["services"]["items"][0];
        assert_eq!(moved.owner_id, fx_uuid(&recorded["owner"]));
        assert_eq!(moved.base_mask, u32_of(&recorded["base"], "a base mask"));
        assert_eq!(
            moved.current_mask,
            u32_of(&recorded["current"], "a current mask")
        );
        assert_eq!(
            moved.next_owner_mask,
            u32_of(&recorded["next"], "a next mask")
        );
        assert_eq!(
            moved.everyone_mask,
            u32_of(&recorded["everyone"], "an everyone mask")
        );
        assert_eq!(moved.group_mask, u32_of(&recorded["group"], "a group mask"));
        assert_eq!(moved.flags, u32_of(&recorded["flags"], "flags"));
    }

    /// The item that cannot transfer refuses the move with the pin's message
    /// (`Scene.Inventory.cs` 1964–1968), and the refusal spares the owner:
    /// the check reads `destAgent != taskItem.OwnerID`, so a locked item the
    /// buyer owns moves for them.
    #[test]
    fn the_locked_item_refuses_with_no_transfer() {
        let case = case_named("contents-buy-refused-no-transfer-item");
        let root = recorded_root(&case);
        let stranger = fx_uuid(&case["world"]["agents"]["stranger"]);
        let owner = fx_uuid(&case["world"]["agents"]["owner"]);
        let part_owner = fx_uuid(&root["owner"]);
        let items = root["items"].as_array().cloned().expect("the task items");
        let locked = items
            .iter()
            .find(|item| item["name"].as_str() == Some("locked-b"))
            .expect("the locked item");
        let task = task_item(locked);
        assert_eq!(
            task.current_permissions & PERM_TRANSFER,
            0,
            "locked-b lacks Transfer"
        );
        let error = agent_item_from_task(&task, stranger, part_owner, true)
            .expect_err("the stranger cannot take a locked item");
        // The literal from Scene.Inventory.cs 1966, so the check reads the
        // port against the reference: no fixture move reaches this message
        // (the module's gate screens Transfer first) and the constant alone
        // would pin nothing.
        assert_eq!(error, "Item doesn't have the Transfer permission.");
        // The owner's own locked item moves: the transfer check spares them.
        agent_item_from_task(&task, owner, part_owner, true)
            .expect("the owner takes their own locked item");
        // The control: card-a carries Transfer and moves.
        let card = items
            .iter()
            .find(|item| item["name"].as_str() == Some("card-a"))
            .expect("the transferable item");
        agent_item_from_task(&task_item(card), stranger, part_owner, true)
            .expect("card-a transfers");
    }

    /// The removals (`RemoveNonCopyTaskItemFromPrim`, `Scene.Inventory.cs`
    /// 2028–2047): the items the prim keeps only when they can copy, the
    /// bypass keeping every item, and the after recording's item list the
    /// split leaves.
    #[test]
    fn the_removals_are_the_non_copy_items() {
        let case = case_named("contents-buy-stranger-moves");
        let root = recorded_root(&case);
        let before = root["items"].as_array().cloned().expect("the task items");
        let named = |row: &serde_json::Value| row["name"].as_str().unwrap_or("?").to_owned();
        let removals: Vec<String> = before
            .iter()
            .map(task_item)
            .filter(|item| removes_from_prim(item, false))
            .map(|item| item.name)
            .collect();
        assert_eq!(removals, vec!["object-b".to_owned(), "script-a".to_owned()]);
        // The copyable item stays, and the bypass keeps everything.
        assert!(!removes_from_prim(&task_item(&before[0]), false));
        assert!(
            before
                .iter()
                .map(task_item)
                .all(|item| !removes_from_prim(&item, true))
        );
        // The after recording: the prim keeps the before list without the
        // removals, in the stored order.
        let after = case["scene"]["groups"][0]["members"][0]["items"]
            .as_array()
            .cloned()
            .expect("the kept items");
        let kept: Vec<String> = before
            .iter()
            .map(named)
            .filter(|name| !removals.contains(name))
            .collect();
        let seen: Vec<String> = after.iter().map(named).collect();
        assert_eq!(seen, kept);
    }

    /// The move's two wire packets (`MoveTaskInventoryItems` 2279–2283 through
    /// `SendInventoryUpdate` 2335–2402 and `SendInventoryFolderDetails`
    /// 2432–2495) against the recording's: the root folder's update carries
    /// its one child folder and the null item block, the new folder's carries
    /// the three moved items and the null folder block. The rows come from
    /// the recording's service entries — the read-back the pin's stub answers
    /// with the items it was given — and the ids the move creates are the
    /// run's random ones, which the recording labels.
    #[test]
    fn the_descendents_packets_match_the_recorded_wire() {
        let case = case_named("contents-buy-stranger-moves");
        let world = &case["world"];
        let agent = fx_uuid(&world["agents"]["stranger"]);
        let root_folder = fx_uuid(&world["root_folder_stranger"]);
        let folders = case["scene"]["services"]["folders"]
            .as_array()
            .cloned()
            .expect("the folders");
        let items = case["scene"]["services"]["items"]
            .as_array()
            .cloned()
            .expect("the items");
        let packets = case["wire"]["clients"]
            .as_array()
            .expect("the clients")
            .iter()
            .find(|client| client["who"].as_str() == Some("stranger"))
            .expect("the stranger's client")["packets"]
            .as_array()
            .cloned()
            .expect("the packets");
        assert_eq!(packets.len(), 2);

        // The stand-ins for the move's random ids: the new folder, and one
        // per moved item.
        let new_folder = Uuid::from_u128(0xF00D);
        let item_ids: Vec<Uuid> = (0..items.len())
            .map(|index| Uuid::from_u128(0x1000 + index as u128))
            .collect();

        // The root folder update: `SendInventoryUpdate(remoteClient,
        // rootFolder, true, false)` — the folders fetched, the items not. Its
        // descendant count reads the folder's content before the dedupe (the
        // pin's 2368): the one child folder and no items.
        let r0 = FolderRow {
            folder_id: new_folder,
            parent_id: root_folder,
            type_: i32_of(&folders[0]["type"], "a folder type"),
            name: folders[0]["name"].as_str().expect("a name").to_owned(),
        };
        let root_packets = descendents_packets(
            agent,
            agent,
            root_folder,
            i32_of(&packets[0]["version"], "a version"),
            i32_of(&packets[0]["descendents"], "a descendant count"),
            &[],
            &[folder_data_block(&r0)],
            true,
            false,
        );
        assert_eq!(root_packets.len(), 1);
        let first = &root_packets[0];
        assert_eq!(first.agent_data.agent_id, agent);
        assert_eq!(first.agent_data.folder_id, root_folder);
        assert_eq!(first.agent_data.owner_id, agent);
        assert_eq!(
            first.agent_data.version,
            i32_of(&packets[0]["version"], "a version")
        );
        assert_eq!(
            first.agent_data.descendents,
            i32_of(&packets[0]["descendents"], "a count")
        );
        let recorded_folder = &packets[0]["folder_data"][0];
        assert_eq!(
            first.folder_data.len(),
            packets[0]["folder_data"]
                .as_array()
                .expect("folder blocks")
                .len()
        );
        assert_eq!(
            first.folder_data[0].parent_id,
            fx_uuid(&recorded_folder["parent_id"])
        );
        assert_eq!(
            first.folder_data[0].type_,
            i32_of(&recorded_folder["type"], "a type") as i8
        );
        assert_eq!(
            first.folder_data[0].name,
            wire_text(recorded_folder["name"].as_str().expect("a name"))
        );
        // The items unfetched: the one null block, the pin's own
        // (`AddNullItemBlockToDescendentsPacket` 2567–2598), CRC and all.
        assert_eq!(
            first.item_data.len(),
            packets[0]["item_data"]
                .as_array()
                .expect("item blocks")
                .len()
        );
        assert_eq!(first.item_data, vec![null_item_block()]);

        // The new folder update: `SendInventoryUpdate(remoteClient, newFolder,
        // false, true)` — the items fetched, the folders not.
        let rows: Vec<ItemRow> = items
            .iter()
            .zip(&item_ids)
            .map(|(recorded, item_id)| service_row(recorded, new_folder, *item_id))
            .collect();
        let item_blocks: Vec<ItemData> = rows.iter().map(item_data_block).collect();
        let folder_packets = descendents_packets(
            agent,
            agent,
            new_folder,
            i32_of(&packets[1]["version"], "a version"),
            i32_of(&packets[1]["descendents"], "a descendant count"),
            &item_blocks,
            &[],
            false,
            true,
        );
        assert_eq!(folder_packets.len(), 1);
        let second = &folder_packets[0];
        assert_eq!(second.agent_data.agent_id, agent);
        assert_eq!(second.agent_data.folder_id, new_folder);
        assert_eq!(second.agent_data.owner_id, agent);
        assert_eq!(
            second.agent_data.version,
            i32_of(&packets[1]["version"], "a version")
        );
        assert_eq!(
            second.agent_data.descendents,
            i32_of(&packets[1]["descendents"], "a count")
        );
        // The folders unfetched: the one null folder block
        // (`AddNullFolderBlockToDecendentsPacket` 2553–2565).
        assert_eq!(second.folder_data, vec![null_folder_block()]);
        let recorded_blocks = packets[1]["item_data"]
            .as_array()
            .cloned()
            .expect("the item blocks");
        assert_eq!(second.item_data.len(), recorded_blocks.len());
        for (index, (block, recorded)) in second.item_data.iter().zip(&recorded_blocks).enumerate()
        {
            // Every recorded field the block carries but the run's random
            // ids. The flags ride the block's cut of the stored ones:
            // `CreateItemDataBlock` (2536) masks with `0x2000ff`, so the
            // slam bit (0x100) falls outside it and the neighbour bit
            // (0x200000) inside.
            assert_eq!(block.item_id, item_ids[index]);
            assert_eq!(block.folder_id, new_folder);
            assert_eq!(block.creator_id, fx_uuid(&recorded["creator"]));
            assert_eq!(block.owner_id, fx_uuid(&recorded["owner"]));
            assert_eq!(block.group_id, fx_uuid(&recorded["group_id"]));
            assert_eq!(
                block.base_mask,
                u32_of(&recorded["base_mask"], "a base mask")
            );
            assert_eq!(
                block.owner_mask,
                u32_of(&recorded["owner_mask"], "an owner mask")
            );
            assert_eq!(
                block.group_mask,
                u32_of(&recorded["group_mask"], "a group mask")
            );
            assert_eq!(
                block.everyone_mask,
                u32_of(&recorded["everyone_mask"], "an everyone mask")
            );
            assert_eq!(
                block.next_owner_mask,
                u32_of(&recorded["next_owner_mask"], "a next mask")
            );
            assert_eq!(
                block.group_owned,
                recorded["group_owned"].as_bool().expect("group owned")
            );
            assert_eq!(block.asset_id, fx_uuid(&recorded["asset_id"]));
            assert_eq!(block.type_, i32_of(&recorded["type"], "a type") as i8);
            assert_eq!(
                block.inv_type,
                i32_of(&recorded["inv_type"], "an inv type") as i8
            );
            assert_eq!(block.flags, u32_of(&recorded["flags"], "flags"));
            assert_eq!(
                block.sale_type,
                recorded["sale_type"].as_u64().expect("a sale type") as u8
            );
            assert_eq!(
                block.sale_price,
                i32_of(&recorded["sale_price"], "a sale price")
            );
            assert_eq!(
                block.name,
                wire_text(recorded["name"].as_str().expect("a name"))
            );
            assert_eq!(
                block.description,
                wire_text(recorded["description"].as_str().expect("a description"))
            );
        }
        // The wire flags of the moved items against their stored ones: the
        // `0x2000ff` cut of `CreateItemDataBlock` (LLClientView.cs 2536)
        // masks the slam bit (0x100) off — the two clean items' wire flags
        // read zero — while the first item's neighbour bit, inside the cut
        // and spared by the fold (Scene.Inventory.cs 2010), rides the wire
        // as 0x200000. The stored rows carry none of the five overwrite
        // bits: the fold cleared them beside the slam bit it set.
        for (row, recorded) in rows.iter().zip(&recorded_blocks) {
            assert_eq!(
                u32_of(&recorded["flags"], "flags"),
                row.flags & 0x0020_00ff,
                "{}: the wire flags",
                row.name
            );
            assert_eq!(
                row.flags & ITEM_OVERWRITE_MASK,
                0,
                "{}: the stored overwrite bits",
                row.name
            );
        }
    }

    /// The part's identification split (`SceneObjectPart.CreatorID`/
    /// `CreatorData` 567–583) for the copy branch's asset and item: the bare
    /// uuid text and the creator data unchanged.
    #[test]
    fn the_part_creator_fields_split_the_identification() {
        let mut part = crate::xml::blank_part();
        part.creator_id = "71110000-0000-4000-8000-0000000000c1".to_owned();
        part.xml_creator_data = None;
        let (creator, data) = part_creator_fields(&part);
        assert_eq!(creator, "71110000-0000-4000-8000-0000000000c1");
        assert_eq!(data, "");
        part.xml_creator_data = Some("<data/>".to_owned());
        let (creator, data) = part_creator_fields(&part);
        assert_eq!(creator, "71110000-0000-4000-8000-0000000000c1");
        assert_eq!(data, "<data/>");
    }
}

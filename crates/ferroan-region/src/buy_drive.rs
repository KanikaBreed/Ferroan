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
//     (BuyObject 107–275: the copy branch 158–240, the contents branch's
//      move 242–268)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (MoveTaskInventoryItems 2236–2286, SendInventoryUpdate 2335–2402)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's buy worker for the frame's admitted copy and contents buys
//! (Q711, P5.37). One task drains the buy channel: each copy job's group
//! snapshot is serialized, stored as an asset and added as an item over HTTP
//! (`BuySellModule.BuyObject` 158–240), and each contents job's task-item
//! snapshot moves into a new folder (`MoveTaskInventoryItems` 2236–2286),
//! with the prim-side removals the move owes the frame and the
//! `SendInventoryUpdate` packets (2335–2402) the read-back builds. A copy's
//! item reply rides the frame's create-update door, and the alerts and
//! packets a contents move owes the buyer ride the frame's buy results. C#
//! runs both branches on the caller's thread; Ferroan's HTTP service calls
//! cannot block the frame thread, so the jobs travel a bound queue and the
//! frame's snapshot freezes the state its gates read. Shutdown aborts the
//! task, as it aborts the take worker: a buy in flight is abandoned the way
//! the pin's synchronous call would die with the process.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_protocol::msgs::{
    InventoryDescendents,
    inventory_descendents::{FolderData, ItemData},
};
use ferroan_scene::{
    ASSET_TYPE_OBJECT, BuyInbox, BuyJob, COPY_INVENTORY_UNAVAILABLE, CreateUpdateItem, FolderRow,
    ItemRow, SALE_TYPE_CONTENTS, SALE_TYPE_COPY, TerrainFrame, agent_item_from_task,
    copy_item_perms, descendents_packets, folder_data_block, item_data_block, part_creator_fields,
    removes_from_prim, to_original_xml_in_region,
};
use ferroan_services::Asset;
use uuid::Uuid;

use crate::inventory::{InvFolder, InvItem, InventoryClient};
use crate::remote_asset::AssetClient;
use crate::take_drive::add_inventory_item;

/// `InventoryType.Object`, the item's `InvType` (`Enums.cs`).
const INV_TYPE_OBJECT: i32 = 6;
/// `InventoryItemFlags.ObjectSlamPerm` (`InventoryManager.cs` 94–107): the
/// copy item's slam flag (227), which the wire's `0x2000ff` mask drops.
const ITEM_FLAG_SLAM_PERM: u32 = 0x100;
/// `AssetType.Link`: the item type the folder read-back's link dedupe
/// (`Scene.Inventory.cs` 2377) looks for.
const ASSET_TYPE_LINK: i32 = 24;
/// `AssetType.LinkFolder`: the linked type the dedupe skips (2383–2384).
const ASSET_TYPE_LINK_FOLDER: i32 = 25;

/// Spawn the one buy worker. The inbox comes from `TerrainFrame::buy_inbox`
/// and carries the frame's `region.buy-jobs` slot counter: taking a job back
/// frees its slot, so the frame's reservations keep counting the jobs
/// accepted and untaken. `frame` carries each job's delivery — the
/// create-update reply, the alerts and the folder packets — to the scene
/// thread. `propagate` and `bypass` are the region's resolved
/// `PropagatePermissions()` and `BypassPermissions()` answers, which the
/// move's fold and removal gates read. `region_handle` is the region's own
/// handle: `AttachToScene` stamps every admitted part with it
/// (SceneObjectGroup.cs 2381), and the copy branch's asset serializes the
/// part's handle (SceneObjectSerializer.cs 1672).
pub fn spawn(
    inbox: BuyInbox,
    inventory: InventoryClient,
    assets: AssetClient,
    frame: Arc<TerrainFrame>,
    propagate: bool,
    bypass: bool,
    region_handle: u64,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        run(
            inbox,
            inventory,
            assets,
            frame,
            propagate,
            bypass,
            region_handle,
        )
        .await;
    })
}

async fn run(
    mut inbox: BuyInbox,
    inventory: InventoryClient,
    assets: AssetClient,
    frame: Arc<TerrainFrame>,
    propagate: bool,
    bypass: bool,
    region_handle: u64,
) {
    while let Some(job) = inbox.recv().await {
        match job.sale_type {
            SALE_TYPE_COPY => copy_job(&job, &inventory, &assets, &frame, region_handle).await,
            SALE_TYPE_CONTENTS => contents_job(&job, &inventory, &frame, propagate, bypass).await,
            // The frame sends only these two: the module's sale checks admit
            // the type the part carries, and `BuyObject`'s switch answers
            // nothing for any other byte. A job carrying one is a frame bug;
            // it buys nothing, as the pin's `default` arm does.
            _ => {}
        }
    }
}

/// `BuySellModule.BuyObject`'s copy branch (158–240) over the frame's
/// snapshot. The sale reset the serializer sees is already on the snapshot:
/// the live object keeps its sale, as C#'s restore (186–188) leaves it, and
/// nothing here writes the scene — the branch's whole effect is the asset,
/// the item and the reply.
async fn copy_job(
    job: &BuyJob,
    inventory: &InventoryClient,
    assets: &AssetClient,
    frame: &Arc<TerrainFrame>,
    region_handle: u64,
) {
    let Some(group) = job.group.as_ref() else {
        // A copy job without its group is a frame bug; the branch cannot run.
        return;
    };
    let Some(root) = group.parts.first() else {
        // `rootpart == null` (111–112): the branch answers false, silently.
        tracing::error!("ferroan-region: a copy job carried a group without a root part");
        return;
    };
    // `ToOriginalXmlFormat(group)` (184) and `Utils.StringToBytes`'s NUL
    // terminator, the shape the take worker's asset carries. The serializer
    // writes each part's `RegionHandle` — the handle `AttachToScene` stamped
    // from the scene's `RegionInfo` — so the group rides in the region's.
    let xml = to_original_xml_in_region(group, region_handle);
    let mut data = xml.as_bytes().to_vec();
    data.push(0);
    // `CreateAsset(name, desc, Object, data, rootpart.CreatorID)` (193–197)
    // and the item's creator pair (201–202): the asset's creator is the bare
    // uuid the part's identification carries.
    let (creator, creator_data) = part_creator_fields(root);
    let asset = Asset {
        id: Uuid::new_v4(),
        name: root.name.clone(),
        description: root.description.clone(),
        type_code: ASSET_TYPE_OBJECT as i8,
        local: false,
        temporary: false,
        creator_id: creator.clone(),
        flags: 0,
        data,
        upload_attempts: 0,
    };
    // `m_scene.AssetService.Store(asset)` (198): the result is ignored, as it
    // is on the take path — a refusal or a transport failure leaves the item
    // pointing at an asset the service never took.
    match assets.store(&asset).await {
        Ok(true) => {}
        Ok(false) | Err(_) => {
            tracing::error!(
                "ferroan-region: buy asset {} was not stored; the item still points at it",
                asset.id
            );
        }
    }
    // The item's masks (213–225): the group's current-and-folded-next
    // permissions through the no-mod fold, the root's next-owner mask and
    // the fix-and-fold, then the four intersections. The snapshot carries the
    // group, so the fold reads the same parts C# would.
    let perms = copy_item_perms(&group.parts);
    let mut item = InvItem {
        id: Uuid::new_v4(),
        asset_id: asset.id,
        // `item.Folder = categoryID` (211): the packet's category, used as it
        // arrives with no lookup. `AddInventoryItem`'s fallback still runs
        // when the service refuses a zero folder or the item.
        folder: job.category,
        name: root.name.clone(),
        description: root.description.clone(),
        asset_type: ASSET_TYPE_OBJECT,
        inv_type: INV_TYPE_OBJECT,
        current_permissions: perms.current,
        next_permissions: perms.next,
        everyone_permissions: perms.everyone,
        base_permissions: perms.base,
        group_permissions: perms.group,
        // `item.Flags |= ObjectSlamPerm` (227).
        flags: ITEM_FLAG_SLAM_PERM,
        // The same `rootpart.CreatorID` the asset's creator carries (193–197,
        // 201): C# reads the part's field twice; so does this.
        creator_id: creator,
        creator_data,
        owner: job.buyer,
        // The fresh `InventoryItemBase` (200–227 name no group field) leaves
        // the group pair at nil and false and the sale fields at zero, as the
        // recording's service rows carry.
        group_id: Uuid::nil(),
        group_owned: false,
        sale_price: 0,
        sale_type: 0,
        creation_date: wall_clock(),
    };
    // `AddInventoryItem(item)`'s checked result (230–239): the reply rides
    // the success, the inventory-unavailable alert the refusal.
    if add_inventory_item(inventory, &mut item).await {
        // `SendInventoryItemCreateUpdate(item, 0)` (232). The frame resolves
        // the recipient: the item's owner is the buyer, so the buyer hears it.
        let reply = CreateUpdateItem {
            item_id: item.id,
            asset_id: item.asset_id,
            folder: item.folder,
            // `Item.CreatorIdAsUuid`: the creator text parsed as a uuid, zero
            // when it does not parse — through the region's `UUID.TryParse`
            // copy, which takes the space-padded spellings the strict
            // `Uuid::parse_str` refuses.
            creator_id: crate::xmlrpc::try_parse_uuid(&item.creator_id).unwrap_or_default(),
            owner_id: item.owner,
            group_id: item.group_id,
            group_owned: item.group_owned,
            base_mask: item.base_permissions,
            owner_mask: item.current_permissions,
            group_mask: item.group_permissions,
            everyone_mask: item.everyone_permissions,
            next_owner_mask: item.next_permissions,
            asset_type: item.asset_type as i8,
            inv_type: item.inv_type as i8,
            flags: item.flags,
            sale_type: item.sale_type as u8,
            sale_price: item.sale_price,
            name: item.name.clone(),
            description: item.description.clone(),
            creation_date: item.creation_date,
        };
        if let Err(error) = frame.inventory_create_update(job.buyer, reply) {
            tracing::error!(
                "ferroan-region: the create-update reply for bought item {} was not posted: {error}",
                item.id
            );
        }
    } else if let Err(error) = frame.buy_results(
        job.buyer,
        vec![COPY_INVENTORY_UNAVAILABLE.to_owned()],
        Vec::new(),
    ) {
        tracing::error!(
            "ferroan-region: the inventory-unavailable alert for item {} was not posted: {error}",
            item.id
        );
    }
}

/// `BuySellModule.BuyObject`'s contents branch (242–268) over the frame's
/// snapshot: `MoveTaskInventoryItems` (2236–2286) on the avatar path. The
/// object keeps its sale and its owner — the branch transfers nothing — and
/// the prim-side removals ride the frame once every item was created, as the
/// pin's per-item removals do inside the loop.
async fn contents_job(
    job: &BuyJob,
    inventory: &InventoryClient,
    frame: &Arc<TerrainFrame>,
    propagate: bool,
    bypass: bool,
) {
    let Some(snapshot) = job.contents.as_ref() else {
        // A contents job without its snapshot is a frame bug; the move cannot
        // run.
        return;
    };
    // `TryGetScenePresence(destID)` (2248–2254): the frame resolved the
    // buyer's live root presence before it queued the job, and a buyer gone
    // now drops the packets with the frame's send, as `OutPacket` to a closed
    // client does. The C# re-check has no window to close: its whole branch
    // runs on the caller's thread.
    //
    // `GetRootFolder(destID)` (2256–2258): a null answer returns before any
    // folder is created, so a service that cannot name the buyer's root moves
    // nothing and sends nothing. The pin's caught exception reads the same
    // here: the move stops and the objects stay. A transport failure traces
    // its own line, so an inventory-service outage is told apart from a buyer
    // with no root folder, as the update's reads below are.
    let root_folder = match inventory.root_folder(job.buyer).await {
        Ok(Some(folder)) => folder,
        Ok(None) => {
            tracing::error!(
                "ferroan-region: the contents move for {} found no root folder; nothing was moved",
                snapshot.root
            );
            return;
        }
        Err(error) => {
            tracing::error!(
                "ferroan-region: the root folder read for {} failed; the contents move sends nothing: {error}",
                job.buyer
            );
            return;
        }
    };
    // The new folder (2260–2262): a random id, the root's name as its
    // category, the buyer as its owner, type −1, the root folder as its
    // parent, and the root folder's version. `AddFolder`'s result is
    // ignored, as the pin's call is.
    let new_folder = InvFolder {
        id: Uuid::new_v4(),
        parent_id: root_folder.id,
        name: snapshot.name.clone(),
        type_code: -1,
        version: root_folder.version,
        owner: job.buyer,
    };
    if let Err(error) = inventory.add_folder(&new_folder).await {
        tracing::error!(
            "ferroan-region: the contents folder {} was not stored; the items still point at it: {error}",
            new_folder.id
        );
    }
    // The per-item loop (2264–2277): a task item the buyer does not own and
    // that cannot transfer answers its alert and moves nothing; every other
    // item is created in the new folder — `AddInventoryItem`'s result
    // ignored, as the pin's is — and a non-copy one then leaves the prim.
    let mut alerts: Vec<String> = Vec::new();
    let mut removals: Vec<Uuid> = Vec::new();
    for task in &snapshot.items {
        match agent_item_from_task(task, job.buyer, snapshot.owner, propagate) {
            Err(message) => {
                // `SendAgentAlertMessage(message, false)` (2275): the frame
                // adds the leading slash the pin adds for a non-modal alert.
                alerts.push(message.to_owned());
            }
            Ok(built) => {
                let mut item = moved_item(&built, new_folder.id, job.buyer);
                add_inventory_item(inventory, &mut item).await;
                if removes_from_prim(task, bypass) {
                    removals.push(task.item_id);
                }
            }
        }
    }
    // The prim-side removals (2271): the frame drops them from the root and
    // offers its full update, as each `RemoveInventoryItem`'s schedule does.
    if !removals.is_empty()
        && let Err(error) = frame.buy_remove_task_items(snapshot.root, removals)
    {
        tracing::error!(
            "ferroan-region: the task removals for root {} were not posted: {error}",
            snapshot.root
        );
    }
    // `SendInventoryUpdate` twice (2279–2283): the buyer's root folder with
    // its folders and without its items, then the new folder with its items
    // and without its folders.
    let mut packets = Vec::new();
    packets.extend(send_inventory_update(inventory, job.buyer, &root_folder, true, false).await);
    packets.extend(send_inventory_update(inventory, job.buyer, &new_folder, false, true).await);
    // The delivery (2275 and 2279–2283, in the pin's order): the move's
    // per-item alerts first, then the folder packets. The frame delivers both
    // to the buyer's viewer.
    if let Err(error) = frame.buy_results(job.buyer, alerts, packets) {
        tracing::error!(
            "ferroan-region: the contents move's results for root {} were not posted: {error}",
            snapshot.root
        );
    }
}

/// `CreateAgentInventoryItemFromTask`'s built item (1970–1983) as the service
/// row: the new folder, the buyer, the fresh `InventoryItemBase`'s nil group
/// pair and zero sale fields — the C# initializer names neither — and the
/// wall-clock creation date the initializer stamps (the C# item leaves
/// `CreationDate` to its initializer).
fn moved_item(built: &ferroan_scene::AgentTaskItem, folder: Uuid, owner: Uuid) -> InvItem {
    InvItem {
        id: Uuid::new_v4(),
        asset_id: built.asset_id,
        folder,
        name: built.name.clone(),
        description: built.description.clone(),
        asset_type: built.asset_type,
        inv_type: built.inv_type,
        current_permissions: built.current_mask,
        next_permissions: built.next_owner_mask,
        everyone_permissions: built.everyone_mask,
        base_permissions: built.base_mask,
        group_permissions: built.group_mask,
        flags: built.flags,
        creator_id: built.creator_id.clone(),
        creator_data: built.creator_data.clone(),
        owner,
        group_id: Uuid::nil(),
        group_owned: false,
        sale_price: 0,
        sale_type: 0,
        creation_date: wall_clock(),
    }
}

/// `SendInventoryUpdate` (2335–2402): the folder read-back and the packets
/// it builds. The library branch (2343–2355) never runs — this region holds
/// no library service, as the pin's lazy property finds none. A folder whose
/// content or row cannot be read sends nothing, standing in for the pin's
/// null dereference at `contents.Folders.Count` (2369); the read-back is the
/// worker's, so the failure stops that folder's packets and the move's rest
/// continues, as the pin's caught connector exception lets it. A transport
/// failure traces its own line at each of the three reads, so an
/// inventory-service outage is told apart from an empty folder, as the move's
/// folder add above it is.
async fn send_inventory_update(
    inventory: &InventoryClient,
    buyer: Uuid,
    folder: &InvFolder,
    fetch_folders: bool,
    fetch_items: bool,
) -> Vec<InventoryDescendents> {
    let (folders, mut items) = match inventory.folder_content(buyer, folder.id).await {
        Ok(Some((folders, items))) => (folders, items),
        Ok(None) => return Vec::new(),
        Err(error) => {
            tracing::error!(
                "ferroan-region: the folder content read for {}'s folder {} failed; its update is not sent: {error}",
                buyer,
                folder.id
            );
            return Vec::new();
        }
    };
    // The folder itself, for its version (2361): a null answer sends nothing
    // (2368), and a transport failure traces its line as the content's does.
    let containing = match inventory.folder(buyer, folder.id).await {
        Ok(Some(containing)) => containing,
        Ok(None) => return Vec::new(),
        Err(error) => {
            tracing::error!(
                "ferroan-region: the folder read for {}'s folder {} failed; its update is not sent: {error}",
                buyer,
                folder.id
            );
            return Vec::new();
        }
    };
    // The descendant count reads the content before the dedupe reorders it
    // (2370).
    let descendents = i32::try_from(folders.len() + items.len()).unwrap_or(i32::MAX);
    // The link dedupe (2372–2392): a fetchItems read whose items hold links
    // names the linked items first, one entry per asset id.
    if fetch_items && !items.is_empty() {
        let mut seen_ids: HashSet<Uuid> = HashSet::new();
        let mut links: Vec<InvItem> = Vec::new();
        for item in &items {
            if item.asset_type != ASSET_TYPE_LINK {
                continue;
            }
            if seen_ids.contains(&item.asset_id) {
                continue;
            }
            // The pin's quirk (2382): the asset id rides the item-id
            // parameter of `GetItem`. A refusal skips the link, as the pin's
            // null does; a transport failure traces its line and skips it too.
            let linked = match inventory.get_item(item.owner, item.asset_id).await {
                Ok(linked) => linked,
                Err(error) => {
                    tracing::error!(
                        "ferroan-region: the linked item read for {}'s asset {} failed; the link is skipped: {error}",
                        item.owner,
                        item.asset_id
                    );
                    None
                }
            };
            if let Some(linked) = linked
                && linked.asset_type != ASSET_TYPE_LINK
                && linked.asset_type != ASSET_TYPE_LINK_FOLDER
            {
                let linked_id = linked.id;
                links.push(linked);
                // The guard's key and this insert's are one: the pin's
                // GetItem looks the row up by inventoryID alone
                // (XInventoryService.cs 755–764, the principal ignored), so a
                // non-null answer's id is the asset id the guard tested.
                seen_ids.insert(linked_id);
            }
        }
        if !links.is_empty() {
            // `links.AddRange(contents.Items)` (2388–2389): the links first,
            // then every item the folder holds, the link items included.
            links.extend(items.iter().cloned());
            items = links;
        }
    }
    // `SendInventoryFolderDetails` (2432–2495) through the scene's module:
    // the batching, the null blocks and the CRCs live there; the worker hands
    // it the rows the read-back answered, and the packet's owner is
    // the client's agent, as 2394–2396 pass it. Only the fetched side is
    // blockified: the pin counts `fetchItems ? items.Count : 0` and
    // `fetchFolders ? folders.Count : 0` (2442–2443) and builds each block
    // inside its send loop, so an unfetched side's rows never reach
    // `CreateItemDataBlock` or `CreateFolderDataBlock` — their text never
    // takes the `StringToBytes256` cut, and `object.descendents-text` never
    // fires for it. `descendents_packets` gates its totals on the same
    // flags, so the empty slice carries the same packets.
    let item_blocks: Vec<ItemData> = if fetch_items {
        items
            .iter()
            .map(|item| item_data_block(&item_row(item)))
            .collect()
    } else {
        Vec::new()
    };
    let folder_blocks: Vec<FolderData> = if fetch_folders {
        folders
            .iter()
            .map(|entry| folder_data_block(&folder_row(entry)))
            .collect()
    } else {
        Vec::new()
    };
    descendents_packets(
        buyer,
        buyer,
        folder.id,
        containing.version,
        descendents,
        &item_blocks,
        &folder_blocks,
        fetch_folders,
        fetch_items,
    )
}

/// One read-back item as the block row `CreateItemDataBlock` (2512–2551)
/// reads: the service row's fields under the names the block gives them.
fn item_row(item: &InvItem) -> ItemRow {
    ItemRow {
        item_id: item.id,
        folder_id: item.folder,
        creator_id: item.creator_id.clone(),
        owner_id: item.owner,
        group_id: item.group_id,
        group_owned: item.group_owned,
        base_mask: item.base_permissions,
        current_mask: item.current_permissions,
        group_mask: item.group_permissions,
        everyone_mask: item.everyone_permissions,
        next_owner_mask: item.next_permissions,
        asset_type: item.asset_type,
        inv_type: item.inv_type,
        flags: item.flags,
        sale_type: u8::try_from(item.sale_type).unwrap_or_default(),
        sale_price: item.sale_price,
        name: item.name.clone(),
        description: item.description.clone(),
        creation_date: item.creation_date,
        asset_id: item.asset_id,
    }
}

/// One read-back folder as the block row `CreateFolderDataBlock`
/// (2497–2510) reads.
fn folder_row(folder: &InvFolder) -> FolderRow {
    FolderRow {
        folder_id: folder.id,
        parent_id: folder.parent_id,
        type_: folder.type_code,
        name: folder.name.clone(),
    }
}

/// `Util.UnixTimeSinceEpoch()` (232), the copy item's creation date and the
/// moved items' initializer stamp.
fn wall_clock() -> i32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i32)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    // The worker's half of the recording: the requests over the real HTTP
    // path — the asset document and the `XInventoryServicesConnector` forms —
    // against the object-buy fixture's pin values, the same shape the take
    // worker's tests run. The frame-side effects (the alerts, the folder
    // packets, the prim removals) belong to the frame tests; what these pin
    // is the wire the worker itself writes.

    use super::*;
    use ferroan_scene::terse::ViewerFeed;
    use ferroan_scene::{
        AvatarLook, AvatarPacket, DeleteRights, ViewerLink, inventory_crc_real, null_folder_block,
        null_item_block,
    };
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    const FIXTURE: &str = include_str!("../../../fixtures/object-buy/cases.json");

    fn case_named(name: &str) -> serde_json::Value {
        serde_json::from_str::<serde_json::Value>(FIXTURE)
            .expect("the fixture parses")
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

    /// One recorded task item as the snapshot carries it — the same rows the
    /// buy tests build, from the recording's before state.
    fn task_item(recorded: &serde_json::Value) -> ferroan_scene::InventoryItem {
        ferroan_scene::InventoryItem {
            item_id: fx_uuid(&recorded["item_id"]),
            parent_part_id: Uuid::nil(),
            asset_id: fx_uuid(&recorded["asset_id"]),
            parent_id: Uuid::nil(),
            inv_type: recorded["inv_type"].as_i64().expect("an inv type") as i32,
            asset_type: recorded["type"].as_i64().expect("an asset type") as i32,
            name: recorded["name"].as_str().expect("a name").to_owned(),
            description: recorded["description"]
                .as_str()
                .expect("a description")
                .to_owned(),
            creation_date: recorded["creation_date"].as_u64().expect("a date") as u32,
            creator_id: recorded["creator_id"]
                .as_str()
                .expect("a creator")
                .to_owned(),
            xml_creator_data: None,
            owner_id: fx_uuid(&recorded["owner"]),
            last_owner_id: fx_uuid(&recorded["last_owner"]),
            group_id: fx_uuid(&recorded["group_id"]),
            next_permissions: recorded["next"].as_u64().expect("a next") as u32,
            current_permissions: recorded["current"].as_u64().expect("a current") as u32,
            base_permissions: recorded["base"].as_u64().expect("a base") as u32,
            everyone_permissions: recorded["everyone"].as_u64().expect("an everyone") as u32,
            group_permissions: recorded["group"].as_u64().expect("a group") as u32,
            flags: recorded["flags"].as_u64().expect("flags") as u32,
            experience_id: fx_uuid(&recorded["experience_id"]),
            running: true,
        }
    }

    /// One form field's value, searching every pair (the requests lead with
    /// `METHOD`, so a first-pair-only read misses the rest).
    fn form_field(body: &str, key: &str) -> String {
        body.split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value.to_owned())
            .unwrap_or_default()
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

    /// The form text of a recorded `GroupOwned`: the service's spelling.
    fn group_owned_text(recorded: &serde_json::Value) -> &'static str {
        if recorded["group_owned"].as_bool().expect("group owned") {
            "True"
        } else {
            "False"
        }
    }

    /// The dedupe's seed: a folder holding one link item and one normal item
    /// in that stored order, over the mock's `GetItem` refusal. Returns the
    /// link item's id, the normal item's id and the link's asset id.
    async fn seed_dedupe_folder(
        inventory: &InventoryClient,
        folder_id: Uuid,
        owner: Uuid,
    ) -> (Uuid, Uuid, Uuid) {
        let link_item_id = Uuid::from_u128(0x2001);
        let normal_item_id = Uuid::from_u128(0x2002);
        let link_asset = Uuid::from_u128(0xA55);
        let mut link_item = InvItem {
            id: link_item_id,
            asset_id: link_asset,
            folder: folder_id,
            name: "link-item".to_owned(),
            description: String::new(),
            asset_type: ASSET_TYPE_LINK,
            inv_type: 6,
            current_permissions: 0,
            next_permissions: 0,
            everyone_permissions: 0,
            base_permissions: 0,
            group_permissions: 0,
            flags: 0,
            creator_id: "71110000-0000-4000-8000-0000000000c1".to_owned(),
            creator_data: String::new(),
            owner,
            group_id: Uuid::nil(),
            group_owned: false,
            sale_price: 0,
            sale_type: 0,
            creation_date: 1_700_000_001,
        };
        add_inventory_item(inventory, &mut link_item).await;
        let mut normal_item = InvItem {
            id: normal_item_id,
            asset_id: Uuid::from_u128(0xA56),
            folder: folder_id,
            name: "normal-item".to_owned(),
            asset_type: ASSET_TYPE_OBJECT,
            creation_date: 1_700_000_002,
            ..link_item
        };
        add_inventory_item(inventory, &mut normal_item).await;
        (link_item_id, normal_item_id, link_asset)
    }

    /// The `GetItem` answer's row cells: the linked item the mock serves for
    /// the seed folder's link asset, of the given type.
    fn linked_cells(
        linked_item_id: Uuid,
        link_asset: Uuid,
        folder_id: Uuid,
        owner: Uuid,
        asset_type: i32,
    ) -> String {
        format!(
            "<ID>{linked_item_id}</ID><AssetID>{link_asset}</AssetID><AssetType>{asset_type}</AssetType><Owner>{owner}</Owner><Name>linked-target</Name><Description></Description><CreatorId>71110000-0000-4000-8000-0000000000c1</CreatorId><CreatorData></CreatorData><InvType>6</InvType><Folder>{folder_id}</Folder><BasePermissions>0</BasePermissions><CurrentPermissions>0</CurrentPermissions><NextPermissions>0</NextPermissions><EveryOnePermissions>0</EveryOnePermissions><GroupPermissions>0</GroupPermissions><GroupID>00000000-0000-0000-0000-000000000000</GroupID><GroupOwned>False</GroupOwned><SalePrice>0</SalePrice><SaleType>0</SaleType><Flags>0</Flags><CreationDate>1700000003</CreationDate>"
        )
    }

    /// A recorded body's fields as a map.
    fn fields_of(body: &str) -> HashMap<String, String> {
        ferroan_http::parse_query_string(body)
            .unwrap()
            .iter()
            .map(|(key, value)| {
                let text = match value {
                    ferroan_http::Field::Str(text) | ferroan_http::Field::Uuid(text) => {
                        text.clone()
                    }
                    _ => String::new(),
                };
                (key.clone(), text)
            })
            .collect()
    }

    struct MockServices {
        root: Uuid,
        version: i32,
        refuse_root: bool,
        /// The `Scene.AddInventoryItem` refusal (614–670) at its last step:
        /// every `ADDITEM` answers false and nothing is stored, so the
        /// fallback chain runs to its end and the caller reads the refusal.
        refuse_items: bool,
        /// The `GetFolderForType` answer (`Scene.AddInventoryItem` 629–635):
        /// when `Some`, the type lookup returns that folder and the item's
        /// fallback lands there; `None` answers the refusal the connector
        /// reads as no folder of the type, which is every lookup the tests
        /// before the typed-folder case made.
        typed_folder: Mutex<Option<Uuid>>,
        recorded: Mutex<Vec<String>>,
        assets: Mutex<Vec<Vec<u8>>>,
        items: Mutex<Vec<HashMap<String, String>>>,
        folders: Mutex<Vec<HashMap<String, String>>>,
        /// The dedupe's `GetItem` answers (2382): the row cells an asset id
        /// maps to, served when the method's `ID` parameter carries that id
        /// and a refusal for every other.
        linked: Mutex<HashMap<String, String>>,
    }

    impl MockServices {
        fn bodies(&self) -> Vec<String> {
            self.recorded
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone()
        }

        fn methods(&self) -> Vec<String> {
            self.bodies()
                .iter()
                .map(|body| form_field(body, "METHOD"))
                .collect()
        }

        /// One method's request bodies, in order.
        fn of_method(&self, method: &str) -> Vec<String> {
            self.bodies()
                .into_iter()
                .filter(|body| form_field(body, "METHOD") == method)
                .collect()
        }

        fn stored_asset(&self) -> Vec<u8> {
            self.assets
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .first()
                .cloned()
                .expect("a stored asset")
        }
    }

    /// The .NET serializer string document the asset service answers with.
    fn asset_reply(id: Uuid) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<string xmlns=\"http://schemas.microsoft.com/2003/10/Serialization/\">{id}</string>"
        )
    }

    fn result_reply(success: bool) -> String {
        format!(
            "<?xml version=\"1.0\"?><ServerResponse><RESULT>{}</RESULT></ServerResponse>",
            if success { "True" } else { "False" }
        )
    }

    fn folder_reply(id: Uuid, owner: Uuid, type_code: i32, version: i32) -> String {
        format!(
            r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT><folder type="List"><ParentID>00000000-0000-0000-0000-000000000000</ParentID><Type>{type_code}</Type><Version>{version}</Version><Name>fixture</Name><Owner>{owner}</Owner><ID>{id}</ID></folder></ServerResponse>"#
        )
    }

    /// The `GETFOLDERCONTENT` reply: the top-level `FOLDERS` and `ITEMS`
    /// lists the connector reads (its 219–231 takes the values, never the
    /// `folder_i`/`item_i` keys), rendered from what the adds stored under
    /// the requested folder.
    fn content_reply(
        requested: Uuid,
        folders: &[HashMap<String, String>],
        items: &[HashMap<String, String>],
    ) -> String {
        let folder_rows: Vec<String> = folders
            .iter()
            .filter(|fields| fields.get("ParentID") == Some(&requested.to_string()))
            .map(|fields| {
                let cells: Vec<String> = fields
                    .iter()
                    .map(|(key, value)| format!("<{key}>{value}</{key}>"))
                    .collect();
                format!(r#"<folder_0 type="List">{}</folder_0>"#, cells.concat())
            })
            .collect();
        let item_rows: Vec<String> = items
            .iter()
            .filter(|fields| fields.get("Folder") == Some(&requested.to_string()))
            .enumerate()
            .map(|(index, fields)| {
                let cells: Vec<String> = fields
                    .iter()
                    .map(|(key, value)| format!("<{key}>{value}</{key}>"))
                    .collect();
                format!(
                    r#"<item_{index} type="List">{}</item_{index}>"#,
                    cells.concat()
                )
            })
            .collect();
        format!(
            r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT><FOLDERS type="List">{}</FOLDERS><ITEMS type="List">{}</ITEMS></ServerResponse>"#,
            folder_rows.concat(),
            item_rows.concat()
        )
    }

    async fn mock_services(
        root: Uuid,
        version: i32,
        refuse_root: bool,
        refuse_items: bool,
    ) -> (String, Arc<MockServices>) {
        let services = Arc::new(MockServices {
            root,
            version,
            refuse_root,
            refuse_items,
            typed_folder: Mutex::new(None),
            recorded: Mutex::new(Vec::new()),
            assets: Mutex::new(Vec::new()),
            items: Mutex::new(Vec::new()),
            folders: Mutex::new(Vec::new()),
            linked: Mutex::new(HashMap::new()),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());

        let assets = {
            let services = Arc::clone(&services);
            axum::routing::post(move |request: axum::extract::Request| {
                let services = Arc::clone(&services);
                async move {
                    let bytes = axum::body::to_bytes(request.into_body(), 1024 * 1024)
                        .await
                        .unwrap();
                    let decoded = ferroan_services::decode_asset(&bytes).unwrap();
                    services
                        .assets
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .push(bytes.to_vec());
                    (axum::http::StatusCode::OK, asset_reply(decoded.asset.id))
                }
            })
        };
        let inventory = {
            let services = Arc::clone(&services);
            axum::routing::post(move |request: axum::extract::Request| {
                let services = Arc::clone(&services);
                async move {
                    let bytes = axum::body::to_bytes(request.into_body(), 1024 * 1024)
                        .await
                        .unwrap();
                    let body = String::from_utf8_lossy(&bytes).into_owned();
                    services
                        .recorded
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .push(body.clone());
                    let fields = fields_of(&body);
                    let method = fields.get("METHOD").map(String::as_str).unwrap_or_default();
                    let reply = match method {
                        "GETFOLDERFORTYPE" => {
                            let typed = services
                                .typed_folder
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .clone();
                            match typed {
                                // The folder the test seeded: the lookup
                                // answers it and the worker's fallback puts
                                // the item there.
                                Some(id) => {
                                    let principal = Uuid::parse_str(
                                        fields
                                            .get("PRINCIPAL")
                                            .map(String::as_str)
                                            .unwrap_or_default(),
                                    )
                                    .unwrap_or_default();
                                    let type_code = fields
                                        .get("TYPE")
                                        .map(String::as_str)
                                        .unwrap_or_default()
                                        .parse()
                                        .unwrap_or(0);
                                    folder_reply(id, principal, type_code, services.version)
                                }
                                // No folder of the type: the refusal the
                                // connector reads as none, which is what
                                // every lookup answered before the
                                // typed-folder case.
                                None => result_reply(false),
                            }
                        }
                        "GETROOTFOLDER" => {
                            if services.refuse_root {
                                result_reply(false)
                            } else {
                                let principal = Uuid::parse_str(
                                    fields
                                        .get("PRINCIPAL")
                                        .map(String::as_str)
                                        .unwrap_or_default(),
                                )
                                .unwrap_or_default();
                                folder_reply(services.root, principal, 0, services.version)
                            }
                        }
                        "ADDFOLDER" => {
                            services
                                .folders
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .push(fields.clone());
                            result_reply(true)
                        }
                        "ADDITEM" => {
                            if services.refuse_items {
                                result_reply(false)
                            } else {
                                services
                                    .items
                                    .lock()
                                    .unwrap_or_else(|poison| poison.into_inner())
                                    .push(fields.clone());
                                result_reply(true)
                            }
                        }
                        "GETFOLDER" => {
                            let id = Uuid::parse_str(
                                fields.get("ID").map(String::as_str).unwrap_or_default(),
                            )
                            .unwrap_or_default();
                            let principal = Uuid::parse_str(
                                fields
                                    .get("PRINCIPAL")
                                    .map(String::as_str)
                                    .unwrap_or_default(),
                            )
                            .unwrap_or_default();
                            folder_reply(id, principal, -1, services.version)
                        }
                        "GETFOLDERCONTENT" => {
                            let requested = Uuid::parse_str(
                                fields.get("FOLDER").map(String::as_str).unwrap_or_default(),
                            )
                            .unwrap_or_default();
                            let folders = services
                                .folders
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .clone();
                            let items = services
                                .items
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .clone();
                            content_reply(requested, &folders, &items)
                        }
                        "GETITEM" => {
                            // The dedupe's quirk (2382): the caller carries
                            // the link item's asset id in this method's `ID`
                            // parameter. Only the seeded row answers it.
                            let id = fields.get("ID").map(String::as_str).unwrap_or_default();
                            let linked = services
                                .linked
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .get(id)
                                .cloned();
                            match linked {
                                // The nested map rides the `type="List"`
                                // attribute the parser reads (ServerUtils'
                                // BuildXmlResponse writes it for every nested
                                // map); without it the document fails and the
                                // answer reads as a refusal.
                                Some(cells) => format!(
                                    "<?xml version=\"1.0\"?><ServerResponse><RESULT>True</RESULT><item type=\"List\">{cells}</item></ServerResponse>"
                                ),
                                None => result_reply(false),
                            }
                        }
                        _ => result_reply(false),
                    };
                    (axum::http::StatusCode::OK, reply)
                }
            })
        };
        let app = axum::Router::new()
            .route("/assets/", assets)
            .route("/xinventory", inventory);
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (base, services)
    }

    fn mock_clients(base: &str) -> (InventoryClient, AssetClient) {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        (
            InventoryClient::new(base, http.clone()).unwrap(),
            AssetClient::new(base, http).unwrap(),
        )
    }

    /// A frame the worker can post its replies to. No viewer is attached, so
    /// the frame resolves no recipient and drops each reply, as it does for a
    /// deleted-away owner — the take worker's tests run the same shape.
    fn test_frame() -> Arc<TerrainFrame> {
        Arc::new(TerrainFrame::start_without_map().unwrap())
    }

    /// Attach a viewer so the frame's delivery doors are observable: the
    /// attach registers the viewer in the scene's registry and `Scene.send`
    /// checks nothing but that registry, so an alert rides with no presence
    /// behind it. The rez worker's tests attach the same way, with a login
    /// the buy's deliveries do not need.
    async fn attach_buyer(frame: &TerrainFrame, buyer: Uuid) -> Arc<ViewerFeed> {
        let feed = frame.new_feed();
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(AtomicBool::new(false)),
            circuit_open: Arc::new(AtomicBool::new(true)),
            look: Arc::new(AvatarLook {
                first_name: "Buyer".to_owned(),
                last_name: "Resident".to_owned(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![2],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(buyer, link).unwrap().wait().await.unwrap();
        feed
    }

    /// Wait until the buyer's feed carries a drain for which `complete`
    /// answers, or the deadline passes, then hand every packet over. The
    /// frame processes the worker's posts on its own thread, so the await of
    /// the job is not the delivery, and one post can reach the feed a packet
    /// at a time — the predicate waits for the whole delivery, not its first
    /// packet.
    fn wait_until_drain(
        feed: &ViewerFeed,
        complete: impl Fn(&[AvatarPacket]) -> bool,
    ) -> Vec<AvatarPacket> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let packets = feed.take_avatar_packets(usize::MAX);
            if complete(&packets) {
                return packets;
            }
            assert!(
                Instant::now() < deadline,
                "the delivery never completed: {} packets arrived",
                packets.len()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The contents move over the recording's world: the root folder lookup,
    /// the new folder, one add per task item in stored order, and the two
    /// `SendInventoryUpdate` read-backs — every request against the
    /// connector's form and the recording's values.
    #[tokio::test]
    async fn the_contents_move_posts_the_connector_path() {
        let case = case_named("contents-buy-stranger-moves");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let root_folder_id = fx_uuid(&world["root_folder_stranger"]);
        let category = fx_uuid(&world["category_folder"]);
        let recorded_root = &case["before"]["groups"][0]["members"][0];
        let moved = case["scene"]["services"]["items"]
            .as_array()
            .cloned()
            .expect("the moved items");

        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_CONTENTS,
            category,
            group: None,
            contents: Some(ferroan_scene::ContentsSnapshot {
                root: recorded_root["local"].as_u64().expect("a local") as u32,
                name: recorded_root["name"].as_str().expect("a name").to_owned(),
                owner: fx_uuid(&recorded_root["owner"]),
                items: recorded_root["items"]
                    .as_array()
                    .expect("the task items")
                    .iter()
                    .map(task_item)
                    .collect(),
            }),
        };

        let (base, services) = mock_services(root_folder_id, 1, false, false).await;
        let (inventory, _assets) = mock_clients(&base);
        let frame = test_frame();
        contents_job(&job, &inventory, &frame, true, false).await;

        // The sequence: the root folder, the new folder, the three adds, then
        // each `SendInventoryUpdate`'s content read followed by its folder
        // read (`SendInventoryUpdate` 2361–2369).
        assert_eq!(
            services.methods(),
            vec![
                "GETROOTFOLDER",
                "ADDFOLDER",
                "ADDITEM",
                "ADDITEM",
                "ADDITEM",
                "GETFOLDERCONTENT",
                "GETFOLDER",
                "GETFOLDERCONTENT",
                "GETFOLDER",
            ],
            "the request sequence"
        );

        // The new folder (2260–2262): the root's id as its parent, type −1,
        // the root folder's version, the root's name as its name, the buyer
        // as its owner, and an id of its own.
        let folder_body = services.of_method("ADDFOLDER").remove(0);
        let folder = fields_of(&folder_body);
        assert_eq!(
            folder.get("ParentID").map(String::as_str),
            Some(root_folder_id.to_string().as_str())
        );
        assert_eq!(folder.get("Type").map(String::as_str), Some("-1"));
        assert_eq!(folder.get("Version").map(String::as_str), Some("1"));
        assert_eq!(folder.get("Name").map(String::as_str), Some("a-root"));
        assert_eq!(
            folder.get("Owner").map(String::as_str),
            Some(buyer.to_string().as_str())
        );
        let new_folder =
            Uuid::parse_str(folder.get("ID").expect("a folder id")).expect("the new folder");
        assert_ne!(new_folder, Uuid::nil());

        // The three adds, in the stored order, each carrying the moved values
        // the recording's service rows hold.
        let adds = services.of_method("ADDITEM");
        assert_eq!(adds.len(), moved.len());
        for (body, recorded) in adds.iter().zip(&moved) {
            let fields = fields_of(body);
            let name = recorded["name"].as_str().expect("a name");
            assert_eq!(
                fields.get("Folder").map(String::as_str),
                Some(new_folder.to_string().as_str()),
                "{name}: the folder"
            );
            assert_eq!(
                fields.get("Owner").map(String::as_str),
                Some(buyer.to_string().as_str()),
                "{name}: the owner"
            );
            assert_eq!(
                fields.get("AssetID").map(String::as_str),
                Some(recorded["asset_id"].as_str().expect("an asset")),
                "{name}: the asset"
            );
            assert_eq!(
                fields.get("AssetType").map(String::as_str),
                Some(
                    recorded["asset_type"]
                        .as_i64()
                        .expect("an asset type")
                        .to_string()
                        .as_str()
                ),
                "{name}: the asset type"
            );
            assert_eq!(
                fields.get("InvType").map(String::as_str),
                Some(
                    recorded["inv_type"]
                        .as_i64()
                        .expect("an inv type")
                        .to_string()
                        .as_str()
                ),
                "{name}: the inv type"
            );
            assert_eq!(
                fields.get("Name").map(String::as_str),
                Some(name),
                "{name}: the name"
            );
            assert_eq!(
                fields.get("Description").map(String::as_str),
                Some(""),
                "{name}: the description"
            );
            assert_eq!(
                fields.get("CreatorId").map(String::as_str),
                Some(recorded["creator_id"].as_str().expect("a creator")),
                "{name}: the creator"
            );
            assert_eq!(
                fields.get("CreatorData").map(String::as_str),
                Some(""),
                "{name}: the creator data"
            );
            for (field, key) in [
                ("BasePermissions", "base"),
                ("CurrentPermissions", "current"),
                ("NextPermissions", "next"),
                ("EveryOnePermissions", "everyone"),
                ("GroupPermissions", "group"),
            ] {
                assert_eq!(
                    fields.get(field).map(String::as_str),
                    Some(recorded[key].as_i64().expect("a mask").to_string().as_str()),
                    "{name}: the {field}"
                );
            }
            // The pin's `new()` initializer (1970–1983) names no group field:
            // the fresh `InventoryItemBase`'s nil and false, which the
            // recording's service rows carry.
            assert_eq!(
                fields.get("GroupID").map(String::as_str),
                Some(recorded["group_id"].as_str().expect("a group id")),
                "{name}: the group id"
            );
            assert_eq!(
                fields.get("GroupOwned").map(String::as_str),
                Some(group_owned_text(recorded)),
                "{name}: the group owned"
            );
            assert_eq!(
                fields.get("Flags").map(String::as_str),
                Some(
                    recorded["flags"]
                        .as_i64()
                        .expect("flags")
                        .to_string()
                        .as_str()
                ),
                "{name}: the flags"
            );
            assert_eq!(
                fields.get("SalePrice").map(String::as_str),
                Some("0"),
                "{name}: the sale price"
            );
            assert_eq!(
                fields.get("SaleType").map(String::as_str),
                Some("0"),
                "{name}: the sale type"
            );
            assert_ne!(
                fields.get("CreationDate").map(String::as_str),
                Some("0"),
                "{name}: the initializer's date"
            );
            assert_ne!(
                fields.get("ID").map(String::as_str),
                Some(Uuid::nil().to_string().as_str()),
                "{name}: the id"
            );
        }

        // The two updates' read-backs: the root folder's content and row, then
        // the new folder's, each for the buyer.
        let contents = services.of_method("GETFOLDERCONTENT");
        assert_eq!(contents.len(), 2);
        assert_eq!(form_field(&contents[0], "PRINCIPAL"), buyer.to_string());
        assert_eq!(
            form_field(&contents[0], "FOLDER"),
            root_folder_id.to_string()
        );
        assert_eq!(form_field(&contents[1], "PRINCIPAL"), buyer.to_string());
        assert_eq!(form_field(&contents[1], "FOLDER"), new_folder.to_string());
        let folders = services.of_method("GETFOLDER");
        assert_eq!(folders.len(), 2);
        assert_eq!(form_field(&folders[0], "ID"), root_folder_id.to_string());
        assert_eq!(form_field(&folders[1], "ID"), new_folder.to_string());
    }

    /// The root-plus-child contents recording: the snapshot carries the
    /// root's single card — the pin lists the root part's own inventory
    /// (243), so the child's locked item neither refuses the buy (the gate
    /// at 247–256 sees only the root's list) nor appears in a single
    /// request — and the connector path runs on that one card.
    #[tokio::test]
    async fn the_root_plus_child_contents_move_moves_only_the_root_card() {
        let case = case_named("contents-buy-child-items-stay");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let root_folder_id = fx_uuid(&world["root_folder_stranger"]);
        let category = fx_uuid(&world["category_folder"]);
        let recorded_root = &case["before"]["groups"][0]["members"][0];
        let moved = case["scene"]["services"]["items"]
            .as_array()
            .cloned()
            .expect("the moved items");
        assert_eq!(moved.len(), 1, "the pin moved the root's single card");

        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_CONTENTS,
            category,
            group: None,
            contents: Some(ferroan_scene::ContentsSnapshot {
                root: recorded_root["local"].as_u64().expect("a local") as u32,
                name: recorded_root["name"].as_str().expect("a name").to_owned(),
                owner: fx_uuid(&recorded_root["owner"]),
                items: recorded_root["items"]
                    .as_array()
                    .expect("the task items")
                    .iter()
                    .map(task_item)
                    .collect(),
            }),
        };

        let (base, services) = mock_services(root_folder_id, 1, false, false).await;
        let (inventory, _assets) = mock_clients(&base);
        let frame = test_frame();
        contents_job(&job, &inventory, &frame, true, false).await;

        // The sequence the one-card move rides: the root folder, the new
        // folder, the single add, then each `SendInventoryUpdate`'s content
        // read followed by its folder read (2361–2369).
        assert_eq!(
            services.methods(),
            vec![
                "GETROOTFOLDER",
                "ADDFOLDER",
                "ADDITEM",
                "GETFOLDERCONTENT",
                "GETFOLDER",
                "GETFOLDERCONTENT",
                "GETFOLDER",
            ],
            "the request sequence"
        );

        // The new folder (2260–2262): the root's id as its parent, type −1,
        // the root folder's version, the root's name as its name, the buyer
        // as its owner, and an id of its own.
        let folder_body = services.of_method("ADDFOLDER").remove(0);
        let folder = fields_of(&folder_body);
        assert_eq!(
            folder.get("ParentID").map(String::as_str),
            Some(root_folder_id.to_string().as_str())
        );
        assert_eq!(folder.get("Type").map(String::as_str), Some("-1"));
        assert_eq!(folder.get("Version").map(String::as_str), Some("1"));
        assert_eq!(folder.get("Name").map(String::as_str), Some("a-root"));
        assert_eq!(
            folder.get("Owner").map(String::as_str),
            Some(buyer.to_string().as_str())
        );
        let new_folder =
            Uuid::parse_str(folder.get("ID").expect("a folder id")).expect("the new folder");
        assert_ne!(new_folder, Uuid::nil());

        // The single add carries the recording's service row.
        let adds = services.of_method("ADDITEM");
        assert_eq!(adds.len(), moved.len());
        for (body, recorded) in adds.iter().zip(&moved) {
            let fields = fields_of(body);
            let name = recorded["name"].as_str().expect("a name");
            assert_eq!(
                fields.get("Folder").map(String::as_str),
                Some(new_folder.to_string().as_str()),
                "{name}: the folder"
            );
            assert_eq!(
                fields.get("Owner").map(String::as_str),
                Some(buyer.to_string().as_str()),
                "{name}: the owner"
            );
            assert_eq!(
                fields.get("AssetID").map(String::as_str),
                Some(recorded["asset_id"].as_str().expect("an asset")),
                "{name}: the asset"
            );
            assert_eq!(
                fields.get("AssetType").map(String::as_str),
                Some(
                    recorded["asset_type"]
                        .as_i64()
                        .expect("an asset type")
                        .to_string()
                        .as_str()
                ),
                "{name}: the asset type"
            );
            assert_eq!(
                fields.get("InvType").map(String::as_str),
                Some(
                    recorded["inv_type"]
                        .as_i64()
                        .expect("an inv type")
                        .to_string()
                        .as_str()
                ),
                "{name}: the inv type"
            );
            assert_eq!(fields.get("Name").map(String::as_str), Some(name));
            assert_eq!(
                fields.get("Description").map(String::as_str),
                Some(""),
                "{name}: the description"
            );
            assert_eq!(
                fields.get("CreatorId").map(String::as_str),
                Some(recorded["creator_id"].as_str().expect("a creator")),
                "{name}: the creator"
            );
            assert_eq!(
                fields.get("CreatorData").map(String::as_str),
                Some(""),
                "{name}: the creator data"
            );
            for (field, key) in [
                ("BasePermissions", "base"),
                ("CurrentPermissions", "current"),
                ("NextPermissions", "next"),
                ("EveryOnePermissions", "everyone"),
                ("GroupPermissions", "group"),
            ] {
                assert_eq!(
                    fields.get(field).map(String::as_str),
                    Some(recorded[key].as_i64().expect("a mask").to_string().as_str()),
                    "{name}: the {field}"
                );
            }
            assert_eq!(
                fields.get("GroupID").map(String::as_str),
                Some(recorded["group_id"].as_str().expect("a group id")),
                "{name}: the group id"
            );
            assert_eq!(
                fields.get("GroupOwned").map(String::as_str),
                Some(group_owned_text(recorded)),
                "{name}: the group owned"
            );
            assert_eq!(
                fields.get("Flags").map(String::as_str),
                Some(
                    recorded["flags"]
                        .as_i64()
                        .expect("flags")
                        .to_string()
                        .as_str()
                ),
                "{name}: the flags"
            );
            assert_eq!(
                fields.get("SalePrice").map(String::as_str),
                Some("0"),
                "{name}: the sale price"
            );
            assert_eq!(
                fields.get("SaleType").map(String::as_str),
                Some("0"),
                "{name}: the sale type"
            );
            assert_ne!(
                fields.get("CreationDate").map(String::as_str),
                Some("0"),
                "{name}: the initializer's date"
            );
            assert_ne!(
                fields.get("ID").map(String::as_str),
                Some(Uuid::nil().to_string().as_str()),
                "{name}: the id"
            );
        }

        // The two updates' read-backs: the root folder's content and row,
        // then the new folder's, each for the buyer.
        let contents = services.of_method("GETFOLDERCONTENT");
        assert_eq!(contents.len(), 2);
        assert_eq!(form_field(&contents[0], "PRINCIPAL"), buyer.to_string());
        assert_eq!(
            form_field(&contents[0], "FOLDER"),
            root_folder_id.to_string()
        );
        assert_eq!(form_field(&contents[1], "PRINCIPAL"), buyer.to_string());
        assert_eq!(form_field(&contents[1], "FOLDER"), new_folder.to_string());
        let folders = services.of_method("GETFOLDER");
        assert_eq!(folders.len(), 2);
        assert_eq!(form_field(&folders[0], "ID"), root_folder_id.to_string());
        assert_eq!(form_field(&folders[1], "ID"), new_folder.to_string());
    }

    /// A service that cannot name the buyer's root folder moves nothing: the
    /// lookup is the first request and the only one (2256–2258).
    #[tokio::test]
    async fn a_move_with_no_root_folder_stops_before_anything() {
        let case = case_named("contents-buy-stranger-moves");
        let world = &case["world"];
        let job = BuyJob {
            buyer: fx_uuid(&world["agents"]["stranger"]),
            sale_type: SALE_TYPE_CONTENTS,
            category: fx_uuid(&world["category_folder"]),
            group: None,
            contents: Some(ferroan_scene::ContentsSnapshot {
                root: 1,
                name: "a-root".to_owned(),
                owner: fx_uuid(&case["before"]["groups"][0]["members"][0]["owner"]),
                items: vec![task_item(
                    &case["before"]["groups"][0]["members"][0]["items"][0],
                )],
            }),
        };
        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, true, false).await;
        let (inventory, _assets) = mock_clients(&base);
        let frame = test_frame();
        contents_job(&job, &inventory, &frame, true, false).await;
        assert_eq!(services.methods(), vec!["GETROOTFOLDER"]);
    }

    /// The worker's read-back half against the recording:
    /// `SendInventoryUpdate` (Scene.Inventory.cs 2335–2402) fetched over
    /// HTTP and built by the worker itself — the folder content, the folder's
    /// version, the descendant count and the row-to-block conversion — with
    /// the packets it returns compared against the pin's recorded ones. The
    /// scene's plan test feeds `descendents_packets` the recorded version and
    /// count as inputs; here the worker computes them from the mock's
    /// answers, so neither can ride a value the worker did not fetch. The
    /// stored folder row carries version 5 the packet must not use: the pin
    /// reads the packet's version from `GetFolder` (2361–2363), never from
    /// the content row.
    #[tokio::test]
    async fn the_read_back_builds_the_recorded_descendents_packets() {
        let case = case_named("contents-buy-stranger-moves");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let root_folder_id = fx_uuid(&world["root_folder_stranger"]);
        let recorded_folder = &case["scene"]["services"]["folders"][0];
        let moved = case["scene"]["services"]["items"]
            .as_array()
            .cloned()
            .expect("the moved items");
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

        // The stand-ins for the move's random ids, the plan test's: the new
        // folder and one per moved item. The seeded creation dates stand in
        // for the recording's wall-clock marker, one per item so a reorder
        // cannot hide behind an equal date.
        let new_folder_id = Uuid::from_u128(0xF00D);
        let item_ids: Vec<Uuid> = (0..moved.len())
            .map(|index| Uuid::from_u128(0x1000 + index as u128))
            .collect();
        let dates: Vec<i32> = (0..moved.len())
            .map(|index| 1_700_000_000 + index as i32)
            .collect();

        let (base, services) = mock_services(root_folder_id, 1, false, false).await;
        let (inventory, _assets) = mock_clients(&base);
        // The move's own writes, as the read-back finds them: the new folder
        // under the root with a version the packet must not ride, and the
        // three items in it in the recording's order.
        let new_folder = InvFolder {
            id: new_folder_id,
            parent_id: root_folder_id,
            name: recorded_folder["name"].as_str().expect("a name").to_owned(),
            type_code: -1,
            version: 5,
            owner: buyer,
        };
        inventory
            .add_folder(&new_folder)
            .await
            .expect("the folder add");
        for (index, recorded) in moved.iter().enumerate() {
            let mut item = InvItem {
                id: item_ids[index],
                asset_id: fx_uuid(&recorded["asset_id"]),
                folder: new_folder_id,
                name: recorded["name"].as_str().expect("a name").to_owned(),
                description: recorded["description"]
                    .as_str()
                    .expect("a description")
                    .to_owned(),
                asset_type: recorded["asset_type"].as_i64().expect("an asset type") as i32,
                inv_type: recorded["inv_type"].as_i64().expect("an inv type") as i32,
                current_permissions: recorded["current"].as_u64().expect("current") as u32,
                next_permissions: recorded["next"].as_u64().expect("next") as u32,
                everyone_permissions: recorded["everyone"].as_u64().expect("everyone") as u32,
                base_permissions: recorded["base"].as_u64().expect("base") as u32,
                group_permissions: recorded["group"].as_u64().expect("group") as u32,
                flags: recorded["flags"].as_u64().expect("flags") as u32,
                creator_id: recorded["creator_id"]
                    .as_str()
                    .expect("a creator")
                    .to_owned(),
                creator_data: recorded["creator_data"]
                    .as_str()
                    .expect("creator data")
                    .to_owned(),
                owner: fx_uuid(&recorded["owner"]),
                group_id: fx_uuid(&recorded["group_id"]),
                group_owned: recorded["group_owned"].as_bool().expect("group owned"),
                sale_price: recorded["sale_price"].as_i64().expect("a price") as i32,
                sale_type: recorded["sale_type"].as_i64().expect("a type") as i32,
                creation_date: dates[index],
            };
            add_inventory_item(&inventory, &mut item).await;
        }
        let root_folder = InvFolder {
            id: root_folder_id,
            parent_id: Uuid::nil(),
            name: String::new(),
            type_code: 0,
            version: 0,
            owner: buyer,
        };

        // The two read-backs the move makes (2279–2283): the root folder with
        // its folders and without its items, then the new folder with its
        // items and without its folders.
        let root = send_inventory_update(&inventory, buyer, &root_folder, true, false).await;
        let folder = send_inventory_update(&inventory, buyer, &new_folder, false, true).await;

        // The seeds, then each read-back's content fetch and folder fetch in
        // that order (2359–2363).
        assert_eq!(
            services.methods(),
            vec![
                "ADDFOLDER",
                "ADDITEM",
                "ADDITEM",
                "ADDITEM",
                "GETFOLDERCONTENT",
                "GETFOLDER",
                "GETFOLDERCONTENT",
                "GETFOLDER",
            ]
        );

        // The root folder's update: the one child folder and no items, the
        // count over both (2370), the version the folder read answered — the
        // recorded packet's own, never the stored row's 5 — and the null item
        // block the unfetched side carries.
        assert_eq!(root.len(), 1);
        let first = &root[0];
        let recorded_root = &packets[0];
        assert_eq!(first.agent_data.agent_id, buyer);
        assert_eq!(first.agent_data.owner_id, buyer);
        assert_eq!(first.agent_data.folder_id, root_folder_id);
        assert_eq!(
            first.agent_data.version,
            recorded_root["version"].as_i64().expect("a version") as i32
        );
        assert_eq!(
            first.agent_data.descendents,
            recorded_root["descendents"].as_i64().expect("a count") as i32
        );
        assert_eq!(
            first.folder_data,
            vec![FolderData {
                folder_id: new_folder_id,
                parent_id: root_folder_id,
                type_: -1,
                name: wire_text(recorded_folder["name"].as_str().expect("a name")),
            }]
        );
        assert_eq!(first.item_data, vec![null_item_block()]);

        // The new folder's update: the three items in the stored order, the
        // count over them, and every recorded field the block carries.
        assert_eq!(folder.len(), 1);
        let second = &folder[0];
        let recorded_second = &packets[1];
        assert_eq!(second.agent_data.agent_id, buyer);
        assert_eq!(second.agent_data.owner_id, buyer);
        assert_eq!(second.agent_data.folder_id, new_folder_id);
        assert_eq!(
            second.agent_data.version,
            recorded_second["version"].as_i64().expect("a version") as i32
        );
        assert_eq!(
            second.agent_data.descendents,
            recorded_second["descendents"].as_i64().expect("a count") as i32
        );
        assert_eq!(second.folder_data, vec![null_folder_block()]);
        let recorded_blocks = recorded_second["item_data"]
            .as_array()
            .cloned()
            .expect("the item blocks");
        assert_eq!(second.item_data.len(), recorded_blocks.len());
        for (index, (block, recorded)) in second.item_data.iter().zip(&recorded_blocks).enumerate()
        {
            let name = recorded["name"].as_str().expect("a name");
            assert_eq!(block.item_id, item_ids[index], "{name}: the item id");
            assert_eq!(block.folder_id, new_folder_id, "{name}: the folder");
            assert_eq!(
                block.creator_id,
                fx_uuid(&recorded["creator"]),
                "{name}: the creator"
            );
            assert_eq!(
                block.owner_id,
                fx_uuid(&recorded["owner"]),
                "{name}: the owner"
            );
            assert_eq!(
                block.group_id,
                fx_uuid(&recorded["group_id"]),
                "{name}: the group id"
            );
            assert_eq!(
                block.group_owned,
                recorded["group_owned"].as_bool().expect("group owned"),
                "{name}: the group owned"
            );
            assert_eq!(
                block.base_mask,
                recorded["base_mask"].as_u64().expect("a base mask") as u32,
                "{name}: the base mask"
            );
            assert_eq!(
                block.owner_mask,
                recorded["owner_mask"].as_u64().expect("an owner mask") as u32,
                "{name}: the owner mask"
            );
            assert_eq!(
                block.group_mask,
                recorded["group_mask"].as_u64().expect("a group mask") as u32,
                "{name}: the group mask"
            );
            assert_eq!(
                block.everyone_mask,
                recorded["everyone_mask"]
                    .as_u64()
                    .expect("an everyone mask") as u32,
                "{name}: the everyone mask"
            );
            assert_eq!(
                block.next_owner_mask,
                recorded["next_owner_mask"].as_u64().expect("a next mask") as u32,
                "{name}: the next mask"
            );
            assert_eq!(
                block.asset_id,
                fx_uuid(&recorded["asset_id"]),
                "{name}: the asset"
            );
            assert_eq!(
                block.type_,
                recorded["type"].as_i64().expect("a type") as i8,
                "{name}: the type"
            );
            assert_eq!(
                block.inv_type,
                recorded["inv_type"].as_i64().expect("an inv type") as i8,
                "{name}: the inv type"
            );
            assert_eq!(
                block.flags,
                recorded["flags"].as_u64().expect("flags") as u32,
                "{name}: the wire flags"
            );
            assert_eq!(
                block.sale_type,
                recorded["sale_type"].as_u64().expect("a sale type") as u8,
                "{name}: the sale type"
            );
            assert_eq!(
                block.sale_price,
                recorded["sale_price"].as_i64().expect("a sale price") as i32,
                "{name}: the sale price"
            );
            assert_eq!(block.name, wire_text(name), "{name}: the name");
            assert_eq!(
                block.description,
                wire_text(recorded["description"].as_str().expect("a description")),
                "{name}: the description"
            );
            // The block carries the row's stored date, and the CRC over the
            // block's own fields: the pin's formula (the fixture's probes pin
            // it), the wire-masked flags (2536) and the stand-in ids — every
            // argument read from the recording and the seeds, not from the
            // worker's output.
            assert_eq!(block.creation_date, dates[index], "{name}: the date");
            assert_eq!(
                block.crc,
                inventory_crc_real(
                    dates[index],
                    recorded["sale_type"].as_u64().expect("a sale type") as u8,
                    recorded["inv_type"].as_i64().expect("an inv type") as i8,
                    recorded["type"].as_i64().expect("a type") as i8,
                    fx_uuid(&recorded["asset_id"]),
                    fx_uuid(&recorded["group_id"]),
                    recorded["sale_price"].as_i64().expect("a sale price") as i32,
                    fx_uuid(&recorded["owner"]),
                    fx_uuid(&recorded["creator"]),
                    item_ids[index],
                    new_folder_id,
                    recorded["everyone_mask"]
                        .as_u64()
                        .expect("an everyone mask") as u32,
                    recorded["flags"].as_u64().expect("flags") as u32 & 0x0020_00ff,
                    recorded["next_owner_mask"].as_u64().expect("a next mask") as u32,
                    recorded["group_mask"].as_u64().expect("a group mask") as u32,
                    recorded["owner_mask"].as_u64().expect("an owner mask") as u32,
                ),
                "{name}: the crc"
            );
        }
    }

    /// The link dedupe (2372–2392) over a folder whose items hold a link: the
    /// call carries the link item's asset id — the pin's
    /// `GetItem(item.Owner, item.AssetID)` quirk (2382), which the mock
    /// answers only for that id — the linked item leads and every stored item
    /// follows in its place (2388–2389), and the descendant count still reads
    /// the content before the dedupe reordered it (2370): two here, three
    /// blocks there.
    #[tokio::test]
    async fn the_dedupe_leads_with_the_linked_item() {
        let buyer = Uuid::from_u128(0xB1);
        let folder_id = Uuid::from_u128(0xF00D);
        let linked_item_id = Uuid::from_u128(0x3001);

        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
        let (inventory, _assets) = mock_clients(&base);
        let (link_item_id, normal_item_id, link_asset) =
            seed_dedupe_folder(&inventory, folder_id, buyer).await;
        services
            .linked
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(
                link_asset.to_string(),
                linked_cells(
                    linked_item_id,
                    link_asset,
                    folder_id,
                    buyer,
                    ASSET_TYPE_OBJECT,
                ),
            );
        let folder = InvFolder {
            id: folder_id,
            parent_id: Uuid::nil(),
            name: "folder".to_owned(),
            type_code: -1,
            version: 1,
            owner: buyer,
        };

        let packets = send_inventory_update(&inventory, buyer, &folder, false, true).await;
        assert_eq!(packets.len(), 1);
        let packet = &packets[0];
        assert_eq!(packet.agent_data.agent_id, buyer);
        assert_eq!(packet.agent_data.owner_id, buyer);
        assert_eq!(packet.agent_data.folder_id, folder_id);
        assert_eq!(packet.agent_data.version, 1);
        // The count over the content before the dedupe (2370): two.
        assert_eq!(packet.agent_data.descendents, 2);
        assert_eq!(packet.folder_data, vec![null_folder_block()]);
        // The linked item leads, then the stored items in their places.
        assert_eq!(
            packet
                .item_data
                .iter()
                .map(|block| block.item_id)
                .collect::<Vec<_>>(),
            vec![linked_item_id, link_item_id, normal_item_id]
        );
        assert_eq!(packet.item_data[0].name, wire_text("linked-target"));
        // The link keeps its own type in the list.
        assert_eq!(packet.item_data[1].type_, ASSET_TYPE_LINK as i8);
        // The quirk (2382): the asset id rides the `ID` parameter and the
        // link item's owner the `PRINCIPAL` — the mock answered only that id,
        // so a call carrying the link item's own id would have been refused
        // and left the stored order.
        let calls = services.of_method("GETITEM");
        assert_eq!(calls.len(), 1);
        let fields = fields_of(&calls[0]);
        assert_eq!(
            fields.get("ID").map(String::as_str),
            Some(link_asset.to_string().as_str())
        );
        assert_eq!(
            fields.get("PRINCIPAL").map(String::as_str),
            Some(buyer.to_string().as_str())
        );
    }

    /// The guard's skip (2380–2381): a folder's second link row of one asset
    /// id finds the set's entry, so the asset is fetched once and the linked
    /// item enters the list once. The mock answers the asset's own id — the
    /// answer the real service gives, `GetItem` looking the row up by
    /// `inventoryID` alone (XInventoryService.cs 755–764) — which is what
    /// makes the guard's key and the insert's one key.
    #[tokio::test]
    async fn the_dedupe_fetches_a_second_link_row_once() {
        let buyer = Uuid::from_u128(0xB1);
        let folder_id = Uuid::from_u128(0xF00D);

        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
        let (inventory, _assets) = mock_clients(&base);
        let (link_item_id, normal_item_id, link_asset) =
            seed_dedupe_folder(&inventory, folder_id, buyer).await;
        // The second link row, the first's asset id, stored after the normal
        // item.
        let second_item_id = Uuid::from_u128(0x2003);
        let mut second = InvItem {
            id: second_item_id,
            asset_id: link_asset,
            folder: folder_id,
            name: "link-item-two".to_owned(),
            description: String::new(),
            asset_type: ASSET_TYPE_LINK,
            inv_type: 6,
            current_permissions: 0,
            next_permissions: 0,
            everyone_permissions: 0,
            base_permissions: 0,
            group_permissions: 0,
            flags: 0,
            creator_id: "71110000-0000-4000-8000-0000000000c1".to_owned(),
            creator_data: String::new(),
            owner: buyer,
            group_id: Uuid::nil(),
            group_owned: false,
            sale_price: 0,
            sale_type: 0,
            creation_date: 1_700_000_003,
        };
        add_inventory_item(&inventory, &mut second).await;
        services
            .linked
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(
                link_asset.to_string(),
                linked_cells(link_asset, link_asset, folder_id, buyer, ASSET_TYPE_OBJECT),
            );
        let folder = InvFolder {
            id: folder_id,
            parent_id: Uuid::nil(),
            name: "folder".to_owned(),
            type_code: -1,
            version: 1,
            owner: buyer,
        };

        let packets = send_inventory_update(&inventory, buyer, &folder, false, true).await;
        assert_eq!(packets.len(), 1);
        let packet = &packets[0];
        // The count over the content before the dedupe (2370): three.
        assert_eq!(packet.agent_data.descendents, 3);
        // The linked item leads once, then the stored items in their places -
        // the second link row's guard skip leaves no duplicate behind.
        assert_eq!(
            packet
                .item_data
                .iter()
                .map(|block| block.item_id)
                .collect::<Vec<_>>(),
            vec![link_asset, link_item_id, normal_item_id, second_item_id]
        );
        // One fetch for the asset id: the guard skipped the second row.
        let calls = services.of_method("GETITEM");
        assert_eq!(
            calls.len(),
            1,
            "the guard skips the second row of one asset"
        );
    }

    /// The unfetched side is never blockified (2442–2443): the pin counts
    /// `fetchItems ? items.Count : 0` and builds each block inside its send
    /// loop, so an unfetched side's text never takes the `StringToBytes256`
    /// cut and `object.descendents-text` never fires for it. Each call below
    /// carries the long text only on the unfetched side — the root update's
    /// items, the new-folder update's folders — and the metric stays quiet;
    /// building both sides, as the read-back did, cuts the long names and
    /// reports the limit for text that never rides.
    #[tokio::test]
    async fn the_unfetched_side_is_never_blockified() {
        let buyer = Uuid::from_u128(0xB1);
        let root_folder = Uuid::from_u128(0xF00D);
        let new_folder = Uuid::from_u128(0xF00E);
        let long = "x".repeat(300);
        let sub_rides = Uuid::from_u128(0xF101);
        let item_rides = Uuid::from_u128(0x2010);
        let sub_quiet = Uuid::from_u128(0xF201);
        let item_quiet = Uuid::from_u128(0x2020);

        let (base, _services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
        let (inventory, _assets) = mock_clients(&base);
        // The root update's folder: the short-named subfolder rides its side,
        // the long-named item's side is not fetched.
        inventory
            .add_folder(&InvFolder {
                id: sub_rides,
                parent_id: root_folder,
                name: "short-sub".to_owned(),
                type_code: -1,
                version: 1,
                owner: buyer,
            })
            .await
            .unwrap();
        add_inventory_item(
            &inventory,
            &mut InvItem {
                id: item_rides,
                asset_id: Uuid::from_u128(0xA60),
                folder: root_folder,
                name: long.clone(),
                description: String::new(),
                asset_type: ASSET_TYPE_OBJECT,
                inv_type: 6,
                current_permissions: 0,
                next_permissions: 0,
                everyone_permissions: 0,
                base_permissions: 0,
                group_permissions: 0,
                flags: 0,
                creator_id: "71110000-0000-4000-8000-0000000000c1".to_owned(),
                creator_data: String::new(),
                owner: buyer,
                group_id: Uuid::nil(),
                group_owned: false,
                sale_price: 0,
                sale_type: 0,
                creation_date: 1_700_000_001,
            },
        )
        .await;
        // The new-folder update's folder: the short-named item rides its side,
        // the long-named subfolder's side is not fetched.
        inventory
            .add_folder(&InvFolder {
                id: sub_quiet,
                parent_id: new_folder,
                name: long.clone(),
                type_code: -1,
                version: 1,
                owner: buyer,
            })
            .await
            .unwrap();
        add_inventory_item(
            &inventory,
            &mut InvItem {
                id: item_quiet,
                asset_id: Uuid::from_u128(0xA61),
                folder: new_folder,
                name: "short-item".to_owned(),
                description: String::new(),
                asset_type: ASSET_TYPE_OBJECT,
                inv_type: 6,
                current_permissions: 0,
                next_permissions: 0,
                everyone_permissions: 0,
                base_permissions: 0,
                group_permissions: 0,
                flags: 0,
                creator_id: "71110000-0000-4000-8000-0000000000c1".to_owned(),
                creator_data: String::new(),
                owner: buyer,
                group_id: Uuid::nil(),
                group_owned: false,
                sale_price: 0,
                sale_type: 0,
                creation_date: 1_700_000_002,
            },
        )
        .await;

        // The root update's shape: the folders fetch, the items do not.
        let packets = send_inventory_update(
            &inventory,
            buyer,
            &InvFolder {
                id: root_folder,
                parent_id: Uuid::nil(),
                name: "root".to_owned(),
                type_code: -1,
                version: 1,
                owner: buyer,
            },
            true,
            false,
        )
        .await;
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].agent_data.descendents, 2, "the content's count");
        assert_eq!(
            packets[0]
                .folder_data
                .iter()
                .map(|block| block.folder_id)
                .collect::<Vec<_>>(),
            vec![sub_rides],
            "the short-named subfolder rides"
        );
        assert_eq!(packets[0].item_data.len(), 1, "the null item block");
        assert_eq!(packets[0].item_data[0].item_id, Uuid::nil());
        assert!(
            !ferroan_diag::metrics().contains(ferroan_diag::OBJECT_DESCENDENTS_TEXT),
            "the unfetched items' long names report nothing"
        );

        // The new-folder update's shape: the items fetch, the folders do not.
        let packets = send_inventory_update(
            &inventory,
            buyer,
            &InvFolder {
                id: new_folder,
                parent_id: Uuid::nil(),
                name: "new".to_owned(),
                type_code: -1,
                version: 1,
                owner: buyer,
            },
            false,
            true,
        )
        .await;
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].agent_data.descendents, 2, "the content's count");
        assert_eq!(
            packets[0]
                .item_data
                .iter()
                .map(|block| block.item_id)
                .collect::<Vec<_>>(),
            vec![item_quiet],
            "the short-named item rides"
        );
        assert_eq!(packets[0].folder_data.len(), 1, "the null folder block");
        assert_eq!(packets[0].folder_data[0].folder_id, Uuid::nil());
        assert!(
            !ferroan_diag::metrics().contains(ferroan_diag::OBJECT_DESCENDENTS_TEXT),
            "the unfetched folder's long name reports nothing"
        );
    }

    /// A linked item that answers as a link or a link folder itself stays out
    /// of the dedupe (2384–2386): the stored order stands and the count is
    /// still the content's.
    #[tokio::test]
    async fn a_linked_type_answer_does_not_reorder_the_dedupe() {
        for linked_type in [ASSET_TYPE_LINK, ASSET_TYPE_LINK_FOLDER] {
            let buyer = Uuid::from_u128(0xB1);
            let folder_id = Uuid::from_u128(0xF00D);
            let linked_item_id = Uuid::from_u128(0x3001);

            let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
            let (inventory, _assets) = mock_clients(&base);
            let (link_item_id, normal_item_id, link_asset) =
                seed_dedupe_folder(&inventory, folder_id, buyer).await;
            services
                .linked
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(
                    link_asset.to_string(),
                    linked_cells(linked_item_id, link_asset, folder_id, buyer, linked_type),
                );
            let folder = InvFolder {
                id: folder_id,
                parent_id: Uuid::nil(),
                name: "folder".to_owned(),
                type_code: -1,
                version: 1,
                owner: buyer,
            };

            let packets = send_inventory_update(&inventory, buyer, &folder, false, true).await;
            assert_eq!(packets.len(), 1);
            let packet = &packets[0];
            assert_eq!(packet.agent_data.descendents, 2);
            assert_eq!(
                packet
                    .item_data
                    .iter()
                    .map(|block| block.item_id)
                    .collect::<Vec<_>>(),
                vec![link_item_id, normal_item_id],
                "the linked type {linked_type} stays out"
            );
        }
    }

    /// The copy branch over the recording's world: the asset the group
    /// serializes to with the region's handle, terminated as
    /// `Utils.StringToBytes` terminates it, and the item add carrying the
    /// recorded copy's masks, the slam flag, the category folder as it
    /// arrives and the buyer as its owner.
    #[tokio::test]
    async fn the_copy_job_stores_the_terminated_xml_and_the_copy_item() {
        let case = case_named("copy-buy-copies");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let category = fx_uuid(&world["category_folder"]);
        let handle = world["region_handle"].as_u64().expect("a region handle");
        let recorded_root = &case["before"]["groups"][0]["members"][0];
        let recorded_item = &case["scene"]["services"]["items"][0];

        // The snapshot the serializer sees: the group with the sale reset the
        // branch writes before it serializes, the part's recorded masks and
        // its recorded task item.
        let mut part = ferroan_scene::blank_part();
        part.uuid = fx_uuid(&recorded_root["uuid"]);
        part.name = recorded_root["name"].as_str().expect("a name").to_owned();
        // The recording tracks no part description; the copy asset's own
        // description is the empty text the branch serializes.
        part.description = String::new();
        part.owner_id = fx_uuid(&recorded_root["owner"]);
        part.group_id = fx_uuid(&recorded_root["group_id"]);
        part.last_owner_id = fx_uuid(&recorded_root["last_owner"]);
        part.creator_id = world["creator"].as_str().expect("a creator").to_owned();
        part.base_mask = recorded_root["base_mask"].as_u64().expect("a base mask") as u32;
        part.owner_mask = recorded_root["owner_mask"].as_u64().expect("an owner mask") as u32;
        part.next_owner_mask = recorded_root["next_owner_mask"]
            .as_u64()
            .expect("a next mask") as u32;
        part.everyone_mask = recorded_root["everyone_mask"]
            .as_u64()
            .expect("an everyone mask") as u32;
        part.group_mask = recorded_root["group_mask"].as_u64().expect("a group mask") as u32;
        part.sale_type = 0;
        part.sale_price = 10;
        part.click_action = 0;
        part.items = recorded_root["items"]
            .as_array()
            .expect("the task items")
            .iter()
            .map(task_item)
            .collect();
        let group = ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_COPY,
            category,
            group: Some(group.clone()),
            contents: None,
        };

        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
        let (inventory, assets) = mock_clients(&base);
        let frame = test_frame();
        copy_job(&job, &inventory, &assets, &frame, handle).await;

        // The asset: the region's xml, the NUL byte and nothing else. The
        // handle the part carries is the region's — the form
        // `to_original_xml_in_region` writes and the zero form does not.
        assert_eq!(
            services.methods(),
            vec!["ADDITEM"],
            "the copy's only inventory request"
        );
        let stored = services.stored_asset();
        let decoded = ferroan_services::decode_asset(&stored).unwrap();
        let xml = to_original_xml_in_region(&group, handle);
        assert!(
            xml.contains(&handle.to_string()),
            "the xml carries the region handle"
        );
        assert_ne!(
            xml,
            ferroan_scene::to_original_xml(&group),
            "the region's handle distinguishes the form"
        );
        let mut expected = xml.as_bytes().to_vec();
        expected.push(0);
        assert_eq!(decoded.asset.data, expected, "the stored asset bytes");
        assert_eq!(decoded.asset.name, "a-root");
        assert_eq!(decoded.asset.type_code, ASSET_TYPE_OBJECT as i8);
        assert_eq!(
            decoded.asset.creator_id,
            world["creator"].as_str().expect("a creator")
        );

        // The item: the recorded copy's masks and slam flag, the category as
        // it arrives, the buyer, the fresh zero sale and the stored asset.
        let add = services.of_method("ADDITEM").remove(0);
        let fields = fields_of(&add);
        assert_eq!(
            fields.get("BasePermissions").map(String::as_str),
            Some(
                recorded_item["base"]
                    .as_i64()
                    .expect("a base")
                    .to_string()
                    .as_str()
            )
        );
        assert_eq!(
            fields.get("CurrentPermissions").map(String::as_str),
            Some(
                recorded_item["current"]
                    .as_i64()
                    .expect("a current")
                    .to_string()
                    .as_str()
            )
        );
        assert_eq!(
            fields.get("NextPermissions").map(String::as_str),
            Some(
                recorded_item["next"]
                    .as_i64()
                    .expect("a next")
                    .to_string()
                    .as_str()
            )
        );
        assert_eq!(
            fields.get("EveryOnePermissions").map(String::as_str),
            Some(
                recorded_item["everyone"]
                    .as_i64()
                    .expect("an everyone")
                    .to_string()
                    .as_str()
            )
        );
        assert_eq!(
            fields.get("GroupPermissions").map(String::as_str),
            Some(
                recorded_item["group"]
                    .as_i64()
                    .expect("a group")
                    .to_string()
                    .as_str()
            )
        );
        // The pin's fresh item (200–227 name no group field): the recording's
        // nil group and false.
        assert_eq!(
            fields.get("GroupID").map(String::as_str),
            Some(recorded_item["group_id"].as_str().expect("a group id"))
        );
        assert_eq!(
            fields.get("GroupOwned").map(String::as_str),
            Some(group_owned_text(recorded_item))
        );
        assert_eq!(
            fields.get("Flags").map(String::as_str),
            Some(
                recorded_item["flags"]
                    .as_i64()
                    .expect("flags")
                    .to_string()
                    .as_str()
            )
        );
        assert_eq!(
            fields.get("Folder").map(String::as_str),
            Some(category.to_string().as_str()),
            "the category as it arrives"
        );
        assert_eq!(
            fields.get("Owner").map(String::as_str),
            Some(buyer.to_string().as_str())
        );
        assert_eq!(
            fields.get("AssetID").map(String::as_str),
            Some(decoded.asset.id.to_string().as_str()),
            "the stored asset"
        );
        assert_eq!(fields.get("SalePrice").map(String::as_str), Some("0"));
        assert_eq!(fields.get("SaleType").map(String::as_str), Some("0"));
        assert_eq!(fields.get("Name").map(String::as_str), Some("a-root"));
        assert_eq!(fields.get("Description").map(String::as_str), Some(""));
        assert_eq!(
            fields.get("CreatorId").map(String::as_str),
            Some(world["creator"].as_str().expect("a creator"))
        );
        assert_ne!(
            fields.get("ID").map(String::as_str),
            Some(Uuid::nil().to_string().as_str())
        );
        assert_ne!(fields.get("CreationDate").map(String::as_str), Some("0"));
    }

    /// The copy branch's outbound reply (232, `SendInventoryItemCreateUpdate(item, 0)`):
    /// the recording's one stranger packet and the only pin on the packet
    /// builder's fields — the plan test reads the stored row, the add test reads
    /// the request, and the replay discards worker packets. The buyer's feed
    /// pins the recipient — the frame resolves the reply to the item's owner,
    /// the buyer for a copy — and every wire field is compared against the
    /// recorded packet: the five masks, the sale pair, the texts, and the wire
    /// flags, where the stored row's slam bit 256 (the request carries it) is
    /// masked to 0 by `& 0x2000ff` (2901), bit 8 outside the mask.
    #[tokio::test]
    async fn the_copy_reply_is_the_recorded_create_update_packet() {
        let case = case_named("copy-buy-copies");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let category = fx_uuid(&world["category_folder"]);
        let handle = world["region_handle"].as_u64().expect("a region handle");
        let recorded_root = &case["before"]["groups"][0]["members"][0];
        let stored_row = &case["scene"]["services"]["items"][0];
        // The recording's one stranger packet: the reply, with every field
        // the builder writes.
        let recorded_packets = case["wire"]["clients"]
            .as_array()
            .expect("the clients")
            .iter()
            .find(|client| client["who"].as_str() == Some("stranger"))
            .expect("the stranger's client")["packets"]
            .as_array()
            .cloned()
            .expect("the packets");
        assert_eq!(recorded_packets.len(), 1, "the stranger's one packet");
        let recorded = &recorded_packets[0];
        assert_eq!(recorded["kind"].as_str().expect("a kind"), "create_update");
        let recorded_item = &recorded["item"];

        // The world and job the add test runs: the recorded root with its
        // masks and task item, the sale reset the branch writes before it
        // serializes.
        let mut part = ferroan_scene::blank_part();
        part.uuid = fx_uuid(&recorded_root["uuid"]);
        part.name = recorded_root["name"].as_str().expect("a name").to_owned();
        part.description = String::new();
        part.owner_id = fx_uuid(&recorded_root["owner"]);
        part.group_id = fx_uuid(&recorded_root["group_id"]);
        part.last_owner_id = fx_uuid(&recorded_root["last_owner"]);
        part.creator_id = world["creator"].as_str().expect("a creator").to_owned();
        part.base_mask = recorded_root["base_mask"].as_u64().expect("a base mask") as u32;
        part.owner_mask = recorded_root["owner_mask"].as_u64().expect("an owner mask") as u32;
        part.next_owner_mask = recorded_root["next_owner_mask"]
            .as_u64()
            .expect("a next mask") as u32;
        part.everyone_mask = recorded_root["everyone_mask"]
            .as_u64()
            .expect("an everyone mask") as u32;
        part.group_mask = recorded_root["group_mask"].as_u64().expect("a group mask") as u32;
        part.sale_type = 0;
        part.sale_price = 10;
        part.click_action = 0;
        part.items = recorded_root["items"]
            .as_array()
            .expect("the task items")
            .iter()
            .map(task_item)
            .collect();
        let group = ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_COPY,
            category,
            group: Some(group),
            contents: None,
        };

        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
        let (inventory, assets) = mock_clients(&base);
        let frame = test_frame();
        let feed = attach_buyer(&frame, buyer).await;
        copy_job(&job, &inventory, &assets, &frame, handle).await;

        // The delivery: the one reply on the buyer's feed. No alert and no
        // folder packet rides a copy, as the recording's stranger wire holds
        // only this packet.
        let packets = wait_until_drain(&feed, |drained| {
            drained
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::CreateUpdate(_)))
        });
        assert!(
            !packets
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::AgentAlert(_))),
            "no alert rides the success"
        );
        assert!(
            !packets
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::Descendents(_))),
            "no folder packet rides the copy"
        );
        let updates: Vec<_> = packets
            .iter()
            .filter_map(|packet| match packet {
                AvatarPacket::CreateUpdate(update) => Some(update),
                _ => None,
            })
            .collect();
        assert_eq!(updates.len(), 1, "the copy's one reply");
        let update = updates[0];

        // The agent data (2876–2878): the recipient the frame resolved — the
        // item's owner, the buyer for a copy — sim-approved, and the call
        // site's zero transaction.
        assert_eq!(update.agent_data.agent_id, buyer, "the recipient");
        assert_eq!(
            update.agent_data.agent_id,
            fx_uuid(&recorded["agent"]),
            "the recorded agent"
        );
        assert_eq!(
            update.agent_data.sim_approved,
            recorded["sim_approved"].as_bool().expect("sim approved"),
            "sim approved"
        );
        assert_eq!(
            update.agent_data.transaction_id,
            fx_uuid(&recorded["transaction_id"]),
            "the zero transaction"
        );

        assert_eq!(update.inventory_data.len(), 1, "the one block");
        let block = &update.inventory_data[0];
        let add = fields_of(&services.of_method("ADDITEM").remove(0));

        // The ids: the add's own item and stored asset — the recording's
        // tokens resolve through this request — and the category folder the
        // branch passes as it arrives.
        assert_eq!(
            block.item_id,
            Uuid::parse_str(add.get("ID").expect("an item id")).expect("the add's item id"),
            "the reply carries the added item"
        );
        assert_ne!(block.item_id, Uuid::nil(), "a fresh item id");
        assert_eq!(
            block.asset_id,
            Uuid::parse_str(add.get("AssetID").expect("an asset id")).expect("the add's asset id"),
            "the reply carries the stored asset"
        );
        assert_eq!(block.folder_id, category, "the category as it arrives");
        assert_eq!(
            block.folder_id,
            fx_uuid(&recorded_item["folder"]),
            "the recorded folder"
        );
        assert_eq!(
            block.callback_id,
            recorded_item["callback_id"].as_u64().expect("a callback") as u32,
            "the call site's zero callback"
        );

        // The people and the group: the creator text parsed, the buyer as the
        // owner, and the pin's nil group and false (200–227 name no group
        // field).
        assert_eq!(
            block.creator_id,
            fx_uuid(&recorded_item["creator"]),
            "the creator"
        );
        assert_eq!(
            block.owner_id,
            fx_uuid(&recorded_item["owner"]),
            "the owner"
        );
        assert_eq!(block.owner_id, buyer, "the buyer owns the copy");
        assert_eq!(
            block.group_id,
            fx_uuid(&recorded_item["group_id"]),
            "the group id"
        );
        assert_eq!(
            block.group_owned,
            recorded_item["group_owned"].as_bool().expect("group owned"),
            "the group owned"
        );

        // The five masks: the fold's result the stored row carries, on the
        // wire as 2886–2900 write it.
        assert_eq!(
            block.base_mask,
            recorded_item["base_mask"].as_u64().expect("a base mask") as u32,
            "the base mask"
        );
        assert_eq!(
            block.owner_mask,
            recorded_item["owner_mask"].as_u64().expect("an owner mask") as u32,
            "the owner mask"
        );
        assert_eq!(
            block.group_mask,
            recorded_item["group_mask"].as_u64().expect("a group mask") as u32,
            "the group mask"
        );
        assert_eq!(
            block.everyone_mask,
            recorded_item["everyone_mask"]
                .as_u64()
                .expect("an everyone mask") as u32,
            "the everyone mask"
        );
        assert_eq!(
            block.next_owner_mask,
            recorded_item["next_owner_mask"]
                .as_u64()
                .expect("a next mask") as u32,
            "the next mask"
        );

        // The flags: the request carries the stored row's slam bit 256 and
        // the packet's wire flags are the recording's 0 — `& 0x2000ff` (2901)
        // cuts bit 8, so dropping or widening the mask reddens this pair.
        assert_eq!(
            add.get("Flags").map(String::as_str),
            Some(
                stored_row["flags"]
                    .as_i64()
                    .expect("flags")
                    .to_string()
                    .as_str()
            ),
            "the request carries the stored flags"
        );
        assert_eq!(
            block.flags,
            recorded_item["flags"].as_u64().expect("flags") as u32,
            "the packet's wire flags"
        );

        // The types, the sale pair, the texts and the date.
        assert_eq!(
            block.type_,
            recorded_item["type"].as_i64().expect("a type") as i8,
            "the type"
        );
        assert_eq!(
            block.inv_type,
            recorded_item["inv_type"].as_i64().expect("an inv type") as i8,
            "the inv type"
        );
        assert_eq!(
            block.sale_type,
            recorded_item["sale_type"].as_u64().expect("a sale type") as u8,
            "the sale type"
        );
        assert_eq!(
            block.sale_price,
            recorded_item["sale_price"].as_i64().expect("a sale price") as i32,
            "the sale price"
        );
        assert_eq!(
            block.name,
            wire_text(recorded_item["name"].as_str().expect("a name")),
            "the name"
        );
        assert_eq!(
            block.description,
            wire_text(
                recorded_item["description"]
                    .as_str()
                    .expect("a description")
            ),
            "the description"
        );
        assert_ne!(
            block.creation_date, 0,
            "the worker's stamp against the recording's wall-clock marker"
        );

        // The CRC: the call site's eight constants (2909–2915 — the date 1000,
        // the sale type 0, the price 100, the flags 1 and the full mask four
        // times) over the six ids and the two type bytes. The recording's own
        // CRC is the not-storable random-ids marker; the formula itself is
        // pinned by the fixture's probes and the read-back test's sums, so
        // what this pins is the constants and the argument slots.
        assert_eq!(
            block.crc,
            inventory_crc_real(
                1000,
                0,
                recorded_item["inv_type"].as_i64().expect("an inv type") as i8,
                recorded_item["type"].as_i64().expect("a type") as i8,
                block.asset_id,
                block.group_id,
                100,
                block.owner_id,
                block.creator_id,
                block.item_id,
                block.folder_id,
                0x7fff_ffff,
                1,
                0x7fff_ffff,
                0x7fff_ffff,
                0x7fff_ffff,
            ),
            "the reply's crc"
        );
    }

    /// The root-plus-child copy recording: the serializer carries both parts
    /// in the one stored asset (184) and the branch creates the one item
    /// (200–227) — the child's task item rides inside the xml and never
    /// becomes an inventory item of its own — with the fold aggregating every
    /// part (213) while the item's next, everyone and group masks read the
    /// ROOT part (217, 223–225). The child carries different masks, so the
    /// recording's next, everyone and group pin those reads, and the fold's
    /// recorded base and current pin the aggregation.
    #[tokio::test]
    async fn the_root_plus_child_copy_stores_one_item_with_the_root_masks() {
        let case = case_named("copy-buy-multi-part-single-item");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let category = fx_uuid(&world["category_folder"]);
        let handle = world["region_handle"].as_u64().expect("a region handle");
        let members = case["before"]["groups"][0]["members"]
            .as_array()
            .expect("the members");
        let recorded_items = case["scene"]["services"]["items"]
            .as_array()
            .cloned()
            .expect("the items");
        assert_eq!(
            recorded_items.len(),
            1,
            "the child's task item stays the child's"
        );
        let recorded_item = &recorded_items[0];

        // The snapshot the serializer sees: both parts with the root's sale
        // reset (0, 10, 0 — 176–188) and the child keeping its recorded sale
        // fields, each part's recorded masks and task items.
        let mut parts = Vec::new();
        for (index, member) in members.iter().enumerate() {
            let mut part = ferroan_scene::blank_part();
            part.uuid = fx_uuid(&member["uuid"]);
            part.name = member["name"].as_str().expect("a name").to_owned();
            // The recording tracks no part description; the copy asset's own
            // description is the empty text the branch serializes.
            part.description = String::new();
            part.owner_id = fx_uuid(&member["owner"]);
            part.group_id = fx_uuid(&member["group_id"]);
            part.last_owner_id = fx_uuid(&member["last_owner"]);
            part.creator_id = world["creator"].as_str().expect("a creator").to_owned();
            part.base_mask = member["base_mask"].as_u64().expect("a base mask") as u32;
            part.owner_mask = member["owner_mask"].as_u64().expect("an owner mask") as u32;
            part.next_owner_mask = member["next_owner_mask"].as_u64().expect("a next mask") as u32;
            part.everyone_mask = member["everyone_mask"].as_u64().expect("an everyone mask") as u32;
            part.group_mask = member["group_mask"].as_u64().expect("a group mask") as u32;
            if index == 0 {
                part.sale_type = 0;
                part.sale_price = 10;
                part.click_action = 0;
            } else {
                part.sale_type = member["sale_type"].as_u64().expect("a sale type") as u8;
                part.sale_price = member["sale_price"].as_i64().expect("a sale price") as i32;
                part.click_action = member["click_action"].as_u64().expect("a click action") as u8;
            }
            part.items = member["items"]
                .as_array()
                .expect("the task items")
                .iter()
                .map(task_item)
                .collect();
            parts.push(part);
        }
        let group = ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts,
        };
        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_COPY,
            category,
            group: Some(group.clone()),
            contents: None,
        };

        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
        let (inventory, assets) = mock_clients(&base);
        let frame = test_frame();
        copy_job(&job, &inventory, &assets, &frame, handle).await;

        // The one request: the copy's single add — the child's item never
        // becomes one of its own.
        assert_eq!(
            services.methods(),
            vec!["ADDITEM"],
            "the copy's only inventory request"
        );
        let stored = services.stored_asset();
        let decoded = ferroan_services::decode_asset(&stored).unwrap();
        let xml = to_original_xml_in_region(&group, handle);
        let mut expected = xml.as_bytes().to_vec();
        expected.push(0);
        assert_eq!(decoded.asset.data, expected, "the stored asset bytes");
        assert_eq!(decoded.asset.name, "a-root");
        assert_eq!(decoded.asset.type_code, ASSET_TYPE_OBJECT as i8);
        assert_eq!(
            decoded.asset.creator_id,
            world["creator"].as_str().expect("a creator")
        );

        // The serializer's shape against the recording's xml extracts: both
        // parts and both task items ride the one document.
        let extracts = &case["scene"]["services"]["assets"][0]["xml"];
        assert_eq!(
            xml.matches("<SceneObjectPart").count(),
            extracts["parts"].as_u64().expect("a part count") as usize,
            "the xml's parts"
        );
        assert_eq!(
            xml.matches("<TaskInventoryItem").count(),
            extracts["items"].as_u64().expect("an item count") as usize,
            "the xml's items"
        );

        // The item: the recorded copy's masks and slam flag, the category as
        // it arrives, the buyer, the fresh zero sale and the stored asset.
        let add = services.of_method("ADDITEM").remove(0);
        let fields = fields_of(&add);
        for (field, key) in [
            ("BasePermissions", "base"),
            ("CurrentPermissions", "current"),
            ("NextPermissions", "next"),
            ("EveryOnePermissions", "everyone"),
            ("GroupPermissions", "group"),
        ] {
            assert_eq!(
                fields.get(field).map(String::as_str),
                Some(
                    recorded_item[key]
                        .as_i64()
                        .expect("a mask")
                        .to_string()
                        .as_str()
                ),
                "the {field}"
            );
        }
        assert_eq!(
            fields.get("GroupID").map(String::as_str),
            Some(recorded_item["group_id"].as_str().expect("a group id"))
        );
        assert_eq!(
            fields.get("GroupOwned").map(String::as_str),
            Some(group_owned_text(recorded_item))
        );
        assert_eq!(
            fields.get("Flags").map(String::as_str),
            Some(
                recorded_item["flags"]
                    .as_i64()
                    .expect("flags")
                    .to_string()
                    .as_str()
            )
        );
        assert_eq!(
            fields.get("Folder").map(String::as_str),
            Some(category.to_string().as_str()),
            "the category as it arrives"
        );
        assert_eq!(
            fields.get("Owner").map(String::as_str),
            Some(buyer.to_string().as_str())
        );
        assert_eq!(
            fields.get("AssetID").map(String::as_str),
            Some(decoded.asset.id.to_string().as_str()),
            "the stored asset"
        );
        assert_eq!(fields.get("SalePrice").map(String::as_str), Some("0"));
        assert_eq!(fields.get("SaleType").map(String::as_str), Some("0"));
        assert_eq!(fields.get("Name").map(String::as_str), Some("a-root"));
        assert_eq!(fields.get("Description").map(String::as_str), Some(""));
        assert_eq!(
            fields.get("CreatorId").map(String::as_str),
            Some(world["creator"].as_str().expect("a creator"))
        );
        assert_ne!(
            fields.get("ID").map(String::as_str),
            Some(Uuid::nil().to_string().as_str())
        );
        assert_ne!(fields.get("CreationDate").map(String::as_str), Some("0"));
    }

    /// The copy branch's refusal (BuySellModule 230–239) end to end: when the
    /// service refuses the add — the category folder's, then the fallback
    /// chain's — the branch answers "Cannot buy now. Your inventory is
    /// unavailable" to the buyer and posts no create-update reply. The mock
    /// refuses every add, so `Scene.AddInventoryItem`'s chain (614–670) runs
    /// to its end: the category add, the type-folder lookup the mock answers
    /// with no folder, the root lookup and the fallback add the root folder
    /// carries.
    #[tokio::test]
    async fn a_refused_copy_answers_the_inventory_alert_and_no_reply() {
        let case = case_named("copy-buy-copies");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let category = fx_uuid(&world["category_folder"]);
        let handle = world["region_handle"].as_u64().expect("a region handle");
        let recorded_root = &case["before"]["groups"][0]["members"][0];

        let mut part = ferroan_scene::blank_part();
        part.uuid = fx_uuid(&recorded_root["uuid"]);
        part.name = recorded_root["name"].as_str().expect("a name").to_owned();
        part.description = String::new();
        part.owner_id = fx_uuid(&recorded_root["owner"]);
        part.group_id = fx_uuid(&recorded_root["group_id"]);
        part.last_owner_id = fx_uuid(&recorded_root["last_owner"]);
        part.creator_id = world["creator"].as_str().expect("a creator").to_owned();
        part.base_mask = recorded_root["base_mask"].as_u64().expect("a base mask") as u32;
        part.owner_mask = recorded_root["owner_mask"].as_u64().expect("an owner mask") as u32;
        part.next_owner_mask = recorded_root["next_owner_mask"]
            .as_u64()
            .expect("a next mask") as u32;
        part.everyone_mask = recorded_root["everyone_mask"]
            .as_u64()
            .expect("an everyone mask") as u32;
        part.group_mask = recorded_root["group_mask"].as_u64().expect("a group mask") as u32;
        part.sale_type = 0;
        part.sale_price = 10;
        part.click_action = 0;
        let group = ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_COPY,
            category,
            group: Some(group),
            contents: None,
        };

        let root_folder_id = Uuid::from_u128(0xF3);
        let (base, services) = mock_services(root_folder_id, 1, false, true).await;
        let (inventory, assets) = mock_clients(&base);
        let frame = test_frame();
        let feed = attach_buyer(&frame, buyer).await;
        copy_job(&job, &inventory, &assets, &frame, handle).await;

        // The refusal chain, and nothing stored.
        assert_eq!(
            services.methods(),
            vec!["ADDITEM", "GETFOLDERFORTYPE", "GETROOTFOLDER", "ADDITEM",],
            "the refusal chain"
        );
        let fallback = fields_of(&services.of_method("ADDITEM").remove(1));
        assert_eq!(
            fallback.get("Folder").map(String::as_str),
            Some(root_folder_id.to_string().as_str()),
            "the fallback add carries the root folder"
        );
        assert!(
            services
                .items
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .is_empty(),
            "the refusal stored nothing"
        );

        // The delivery: the alert and no reply.
        let packets = wait_until_drain(&feed, |drained| {
            drained
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::AgentAlert(_)))
        });
        let alerts: Vec<&str> = packets
            .iter()
            .filter_map(|packet| match packet {
                AvatarPacket::AgentAlert(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // The literal from BuySellModule.cs 237 anchors the constant the
        // worker sent: no fixture makes the inventory add fail, and the
        // constant alone would pin nothing.
        assert_eq!(
            alerts,
            vec!["Cannot buy now. Your inventory is unavailable"]
        );
        assert!(
            !packets
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::CreateUpdate(_))),
            "no create-update reply rode the refusal"
        );
        assert!(
            !packets
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::Descendents(_))),
            "no folder packet rode the refusal"
        );
    }

    /// The zero-category copy: the packet's category rides into the item's
    /// folder as it arrives (`BuySellModule.cs` 211) and the pin's first add
    /// needs `IsNotZero()` (`Scene.Inventory.cs` 616), so the type-folder
    /// lookup is the entry — one `GetFolderForType` (629) for the buyer's
    /// object type, the item placed in the folder that answers (635), and the
    /// single `AddItem` after the arm (652) whose `true` the branch reads
    /// (230): the create-update reply rides (232) and the inventory-unavailable
    /// alert (237) stays with the refusals. No root folder is asked — the
    /// typed folder answered, and the root lookup is the miss's fallback alone
    /// (639). The arm's accepted add returns the method's `true` without
    /// falling through to the root fallback: the one add, the typed folder as
    /// its `Folder` and the reply together pin that.
    #[tokio::test]
    async fn a_zero_category_copy_lands_in_the_type_folder_and_answers_the_reply() {
        let case = case_named("copy-buy-copies");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let handle = world["region_handle"].as_u64().expect("a region handle");
        let recorded_root = &case["before"]["groups"][0]["members"][0];

        let mut part = ferroan_scene::blank_part();
        part.uuid = fx_uuid(&recorded_root["uuid"]);
        part.name = recorded_root["name"].as_str().expect("a name").to_owned();
        part.description = String::new();
        part.owner_id = fx_uuid(&recorded_root["owner"]);
        part.group_id = fx_uuid(&recorded_root["group_id"]);
        part.last_owner_id = fx_uuid(&recorded_root["last_owner"]);
        part.creator_id = world["creator"].as_str().expect("a creator").to_owned();
        part.base_mask = recorded_root["base_mask"].as_u64().expect("a base mask") as u32;
        part.owner_mask = recorded_root["owner_mask"].as_u64().expect("an owner mask") as u32;
        part.next_owner_mask = recorded_root["next_owner_mask"]
            .as_u64()
            .expect("a next mask") as u32;
        part.everyone_mask = recorded_root["everyone_mask"]
            .as_u64()
            .expect("an everyone mask") as u32;
        part.group_mask = recorded_root["group_mask"].as_u64().expect("a group mask") as u32;
        part.sale_type = 0;
        part.sale_price = 10;
        part.click_action = 0;
        let group = ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_COPY,
            // The packet's zero category: the first add's `IsNotZero()` guard
            // (616) skips it, so the typed lookup is the entry.
            category: Uuid::nil(),
            group: Some(group),
            contents: None,
        };

        // The typed folder answers with an id of its own, distinct from the
        // root the mock serves, so the assertions tell the two apart.
        let typed_folder_id = Uuid::from_u128(0xF1);
        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false, false).await;
        *services
            .typed_folder
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(typed_folder_id);
        let (inventory, assets) = mock_clients(&base);
        let frame = test_frame();
        let feed = attach_buyer(&frame, buyer).await;
        copy_job(&job, &inventory, &assets, &frame, handle).await;

        // The service path: the lookup with the connector's parameters (the
        // buyer's principal, the item's asset type), then the one add in the
        // typed folder. No first add at the zero folder and no root-folder
        // ask — the typed folder answered.
        assert_eq!(
            services.methods(),
            vec!["GETFOLDERFORTYPE", "ADDITEM"],
            "the zero-category copy's service path"
        );
        let lookup = fields_of(&services.of_method("GETFOLDERFORTYPE").remove(0));
        assert_eq!(
            lookup.get("TYPE").map(String::as_str),
            Some(ASSET_TYPE_OBJECT.to_string().as_str()),
            "the lookup asks the item's asset type"
        );
        assert_eq!(
            lookup.get("PRINCIPAL").map(String::as_str),
            Some(buyer.to_string().as_str()),
            "the lookup asks the buyer's folder"
        );
        let add = services.of_method("ADDITEM").remove(0);
        let fields = fields_of(&add);
        assert_eq!(
            fields.get("Folder").map(String::as_str),
            Some(typed_folder_id.to_string().as_str()),
            "the typed folder as the item's folder"
        );

        // The delivery: the reply on the buyer's feed and no alert — the
        // branch reads the add's true (230–232), and the
        // inventory-unavailable alert (237) stays with the refusals. The
        // predicate waits for either packet, so a worker that answered the
        // refusal here reddens the alert assertion instead of the deadline.
        let packets = wait_until_drain(&feed, |drained| {
            drained.iter().any(|packet| {
                matches!(packet, AvatarPacket::CreateUpdate(_))
                    || matches!(packet, AvatarPacket::AgentAlert(_))
            })
        });
        let alerts: Vec<&str> = packets
            .iter()
            .filter_map(|packet| match packet {
                AvatarPacket::AgentAlert(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            alerts.is_empty(),
            "no inventory-unavailable alert rode the typed folder's add: {alerts:?}"
        );
        let updates: Vec<_> = packets
            .iter()
            .filter_map(|packet| match packet {
                AvatarPacket::CreateUpdate(update) => Some(update),
                _ => None,
            })
            .collect();
        assert_eq!(updates.len(), 1, "the copy's one reply");
        let update = &updates[0];
        assert_eq!(update.agent_data.agent_id, buyer, "the recipient");
        assert_eq!(update.inventory_data.len(), 1, "the one block");
        let block = &update.inventory_data[0];
        assert_eq!(
            block.folder_id, typed_folder_id,
            "the reply carries the folder the add left the item in"
        );
        assert_eq!(
            block.item_id,
            Uuid::parse_str(fields.get("ID").expect("an item id")).expect("the add's item id"),
            "the reply carries the added item"
        );
    }

    /// The move's per-item alert path (2273–2275) the fixture's
    /// single-threaded world cannot open: a task item the buyer does not own
    /// and that cannot transfer answers "Item doesn't have the Transfer
    /// permission." and moves nothing of its own — no add, and no block in
    /// the read-back — while the rest of the job still moves. The locked item
    /// is the recording's first with its transfer bit cleared; the second
    /// moves as recorded.
    #[tokio::test]
    async fn a_locked_task_item_answers_its_alert_and_the_rest_moves() {
        let case = case_named("contents-buy-stranger-moves");
        let world = &case["world"];
        let buyer = fx_uuid(&world["agents"]["stranger"]);
        let root_folder_id = fx_uuid(&world["root_folder_stranger"]);
        let category = fx_uuid(&world["category_folder"]);
        let recorded_root = &case["before"]["groups"][0]["members"][0];
        let recorded_items = recorded_root["items"]
            .as_array()
            .cloned()
            .expect("the task items");

        let mut locked = task_item(&recorded_items[0]);
        locked.current_permissions &= !ferroan_types::PERM_TRANSFER;
        let movable = task_item(&recorded_items[1]);
        let locked_name = recorded_items[0]["name"]
            .as_str()
            .expect("a name")
            .to_owned();
        let movable_name = recorded_items[1]["name"]
            .as_str()
            .expect("a name")
            .to_owned();

        let job = BuyJob {
            buyer,
            sale_type: SALE_TYPE_CONTENTS,
            category,
            group: None,
            contents: Some(ferroan_scene::ContentsSnapshot {
                root: recorded_root["local"].as_u64().expect("a local") as u32,
                name: recorded_root["name"].as_str().expect("a name").to_owned(),
                owner: fx_uuid(&recorded_root["owner"]),
                items: vec![locked, movable],
            }),
        };

        let (base, services) = mock_services(root_folder_id, 1, false, false).await;
        let (inventory, _assets) = mock_clients(&base);
        let frame = test_frame();
        let feed = attach_buyer(&frame, buyer).await;
        contents_job(&job, &inventory, &frame, true, false).await;

        // The delivery: the alert and the two read-backs, and no reply — the
        // move posts none (2279–2283).
        let packets = wait_until_drain(&feed, |drained| {
            drained
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::AgentAlert(_)))
                && drained
                    .iter()
                    .filter(|packet| matches!(packet, AvatarPacket::Descendents(_)))
                    .count()
                    >= 2
        });
        let alerts: Vec<&str> = packets
            .iter()
            .filter_map(|packet| match packet {
                AvatarPacket::AgentAlert(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // The literal from Scene.Inventory.cs 1966, delivered at 2275 on the
        // move's per-item path: every recording screens Transfer at the
        // module's gate first, and the constant alone would pin nothing.
        assert_eq!(alerts, vec!["Item doesn't have the Transfer permission."]);
        assert!(
            !packets
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::CreateUpdate(_))),
            "the move posts no create-update"
        );

        // The service path: the root, the folder, the one add, and the two
        // read-backs — the locked item's name in no request body.
        assert_eq!(
            services.methods(),
            vec![
                "GETROOTFOLDER",
                "ADDFOLDER",
                "ADDITEM",
                "GETFOLDERCONTENT",
                "GETFOLDER",
                "GETFOLDERCONTENT",
                "GETFOLDER",
            ],
            "the request sequence"
        );
        for body in services.bodies() {
            assert!(
                !body.contains(&locked_name),
                "the locked item's name in a request body: {body}"
            );
        }
        let stored = services
            .items
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        assert_eq!(stored.len(), 1, "the locked item stored nothing");
        assert_eq!(
            stored[0].get("Name").map(String::as_str),
            Some(movable_name.as_str())
        );
    }
}

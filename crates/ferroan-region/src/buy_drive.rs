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
        group_id: Uuid::nil(),
        group_owned: false,
        // The fresh `InventoryItemBase` leaves the sale fields at zero (200).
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
            // when it does not parse.
            creator_id: Uuid::parse_str(&item.creator_id).unwrap_or_default(),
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
    // here: the move stops and the objects stay.
    let Some(root_folder) = inventory.root_folder(job.buyer).await.ok().flatten() else {
        tracing::error!(
            "ferroan-region: the contents move for {} found no root folder; nothing was moved",
            snapshot.root
        );
        return;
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
/// row: the new folder, the buyer, the fresh `InventoryItemBase`'s zero sale
/// fields and the wall-clock creation date the initializer stamps (the C#
/// item leaves `CreationDate` to its initializer).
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
/// continues, as the pin's caught connector exception lets it.
async fn send_inventory_update(
    inventory: &InventoryClient,
    buyer: Uuid,
    folder: &InvFolder,
    fetch_folders: bool,
    fetch_items: bool,
) -> Vec<InventoryDescendents> {
    let Ok(Some((folders, mut items))) = inventory.folder_content(buyer, folder.id).await else {
        return Vec::new();
    };
    // The folder itself, for its version (2361): a null answer sends nothing
    // (2368).
    let Ok(Some(containing)) = inventory.folder(buyer, folder.id).await else {
        return Vec::new();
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
            // parameter of `GetItem`.
            let linked = inventory
                .get_item(item.owner, item.asset_id)
                .await
                .ok()
                .flatten();
            if let Some(linked) = linked
                && linked.asset_type != ASSET_TYPE_LINK
                && linked.asset_type != ASSET_TYPE_LINK_FOLDER
            {
                let linked_id = linked.id;
                links.push(linked);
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
    // it the rows the read-back answered, and the packet's owner is the
    // client's agent, as 2394–2396 pass it.
    let item_blocks: Vec<ItemData> = items
        .iter()
        .map(|item| item_data_block(&item_row(item)))
        .collect();
    let folder_blocks: Vec<FolderData> = folders
        .iter()
        .map(|entry| folder_data_block(&folder_row(entry)))
        .collect();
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
    use std::collections::HashMap;
    use std::sync::Mutex;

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
        recorded: Mutex<Vec<String>>,
        assets: Mutex<Vec<Vec<u8>>>,
        items: Mutex<Vec<HashMap<String, String>>>,
        folders: Mutex<Vec<HashMap<String, String>>>,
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
    ) -> (String, Arc<MockServices>) {
        let services = Arc::new(MockServices {
            root,
            version,
            refuse_root,
            recorded: Mutex::new(Vec::new()),
            assets: Mutex::new(Vec::new()),
            items: Mutex::new(Vec::new()),
            folders: Mutex::new(Vec::new()),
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
                            services
                                .items
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .push(fields.clone());
                            result_reply(true)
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

        let (base, services) = mock_services(root_folder_id, 1, false).await;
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
        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, true).await;
        let (inventory, _assets) = mock_clients(&base);
        let frame = test_frame();
        contents_job(&job, &inventory, &frame, true, false).await;
        assert_eq!(services.methods(), vec!["GETROOTFOLDER"]);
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

        let (base, services) = mock_services(Uuid::from_u128(0xF3), 1, false).await;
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
}

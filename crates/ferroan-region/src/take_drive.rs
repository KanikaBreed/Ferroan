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
//   Source/OpenSim.Region.Framework/Scenes/AsyncSceneObjectGroupDeleter.cs
//     (DeleteToInventory 71–106, InventoryDeQueueAndDelete 112–154)
//   Source/OpenSim.Region.CoreModules/Framework/InventoryAccess/InventoryAccessModule.cs
//     (CopyBundleToInventory 496–650, the HTTP face of CreateAsset 1411–1420)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (AddInventoryItem 614–670, ChangePlacement 672–685)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The region's copy worker for the frame's admitted Take and TakeCopy jobs
//! (Q212, P2.8d1). One task drains the take channel the way
//! `InventoryDeQueueAndDelete` drains the deleter queue: each job's owner
//! bundles are planned by [`plan_bundles`], serialized, stored as assets and
//! added as items over HTTP, and a take's store rows are queued for deletion
//! once the copy ran (`DeleteSceneObject`, `AsyncSceneObjectGroupDeleter.cs`
//! 131–135). C# ignores the asset store and item add results and swallows a
//! failed batch; this logs and keeps draining, and only a bundle whose XML
//! cannot be built stops the rest of its job, the way a serializer exception
//! does. The `UpdateCreateInventoryItem` reply stays out until P2.8d2, as the
//! P2.5c1 record says. Shutdown aborts the task, as it aborts the child drive:
//! a copy in flight is abandoned the way the pin's worker thread dies with the
//! process.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferroan_scene::{
    ASSET_TYPE_OBJECT, BackupBatch, FolderSpec, QueuedBackup, TakeBundle, TakeJob,
    to_coalesced_xml, to_original_xml,
};
use ferroan_services::Asset;
use uuid::Uuid;

use crate::inventory::{InvItem, InventoryClient};
use crate::remote_asset::AssetClient;

/// `InventoryType.Object`, the item's `InvType` (`Enums.cs`).
const INV_TYPE_OBJECT: i32 = 6;
/// A store-delete send waits this long. The HTTP clients carry the same
/// bound; a sender that never frees is a stopped backup writer.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);

/// Spawn the one copy worker. The receiver comes from `TerrainFrame::take_inbox`;
/// `backup_tx` is the frame's backup sender, `None` when the region's store is
/// not SQLite and takes no writes. `propagate` is the region's
/// `PropagatePermissions()` answer.
pub fn spawn(
    rx: tokio::sync::mpsc::Receiver<TakeJob>,
    inventory: InventoryClient,
    assets: AssetClient,
    backup_tx: Option<tokio::sync::mpsc::Sender<QueuedBackup>>,
    propagate: bool,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        run(rx, inventory, assets, backup_tx, propagate).await;
    })
}

async fn run(
    mut rx: tokio::sync::mpsc::Receiver<TakeJob>,
    inventory: InventoryClient,
    assets: AssetClient,
    backup_tx: Option<tokio::sync::mpsc::Sender<QueuedBackup>>,
    propagate: bool,
) {
    while let Some(job) = rx.recv().await {
        copy_job(job, &inventory, &assets, backup_tx.as_ref(), propagate).await;
    }
}

/// One holder: the `try` block of `InventoryDeQueueAndDelete` (123–146). The
/// store rows go once every bundle ran; a serializer refusal stops the job
/// before them, as the C# exception skips every `DeleteSceneObject` with it.
async fn copy_job(
    job: TakeJob,
    inventory: &InventoryClient,
    assets: &AssetClient,
    backup_tx: Option<&tokio::sync::mpsc::Sender<QueuedBackup>>,
    propagate: bool,
) {
    let TakeJob {
        agent,
        take_copy,
        destination,
        groups,
    } = job;
    let bundles = ferroan_scene::plan_bundles(agent, take_copy, destination, groups, propagate);
    let store_deletes = store_delete_ids(take_copy, &bundles);
    for bundle in &bundles {
        if !copy_bundle(bundle, agent, destination, inventory, assets).await {
            tracing::error!(
                "ferroan-region: a take bundle had no XML; the rest of the job and its store deletes were skipped"
            );
            return;
        }
    }
    if let Some(backup_tx) = backup_tx
        && !store_deletes.is_empty()
    {
        queue_store_deletes(backup_tx, store_deletes).await;
    }
}

/// The roots whose store rows the job deletes: every admitted group for a
/// take, none for a take-copy that leaves the prims.
fn store_delete_ids(take_copy: bool, bundles: &[TakeBundle]) -> Vec<Uuid> {
    if take_copy {
        return Vec::new();
    }
    bundles
        .iter()
        .flat_map(|bundle| bundle.groups.iter())
        .filter_map(|group| group.parts.first())
        .map(|part| part.uuid)
        .collect()
}

/// `CopyBundleToInventory` (496–650) over HTTP. The frame already narrowed
/// each root's next-owner mask (`take_copy_prepare`) and snapshotted the group,
/// so the XML carries the narrowed mask the C# worker would have serialized.
/// The position and rotation restores (547–567) change nothing for a
/// non-attachment group, and attachments never reach this code. `false` is the
/// refusal that stops the job.
async fn copy_bundle(
    bundle: &TakeBundle,
    agent: Uuid,
    destination: Uuid,
    inventory: &InventoryClient,
    assets: &AssetClient,
) -> bool {
    let xml = if bundle.groups.len() > 1 {
        match to_coalesced_xml(&bundle.groups) {
            Some(text) => text,
            None => return false,
        }
    } else {
        match bundle.groups.first() {
            Some(group) => to_original_xml(group),
            None => return false,
        }
    };
    // `CreateAsset` stores the text `Utils.StringToBytes` produced (605–609,
    // 1411–1420), and that conversion terminates the text with a NUL byte;
    // the stored asset carries it, so the comparison at the other end sees it.
    let mut data = xml.as_bytes().to_vec();
    data.push(0);
    let asset = Asset {
        id: Uuid::new_v4(),
        name: bundle.root.name.clone(),
        description: bundle.root.description.clone(),
        type_code: ASSET_TYPE_OBJECT as i8,
        local: false,
        temporary: false,
        // `CreateAsset(..., objlist[0].OwnerID.ToString())`: the asset's
        // creator is the bundle owner's id, not the taker's (1411–1420).
        creator_id: bundle.asset_creator.to_string(),
        flags: 0,
        data,
        upload_attempts: 0,
    };
    // C# ignores the store result and keeps the item (605–615): a refusal or
    // a transport failure leaves the item pointing at an asset the service
    // never took, as the pin's outage does.
    match assets.store(&asset).await {
        Ok(true) => {}
        Ok(false) | Err(_) => {
            tracing::error!(
                "ferroan-region: take asset {} was not stored; the item still points at it",
                asset.id
            );
        }
    }
    let folder = resolve_folder(bundle.folder, agent, destination, inventory).await;
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i32)
        .unwrap_or(0);
    let mut item = InvItem {
        id: Uuid::new_v4(),
        asset_id: asset.id,
        folder,
        name: bundle.root.name.clone(),
        description: bundle.root.description.clone(),
        asset_type: ASSET_TYPE_OBJECT,
        inv_type: INV_TYPE_OBJECT,
        current_permissions: bundle.perms.current,
        next_permissions: bundle.perms.next,
        everyone_permissions: bundle.perms.everyone,
        base_permissions: bundle.perms.base,
        group_permissions: bundle.perms.group,
        flags: bundle.flags,
        creator_id: bundle.root.creator_id.clone(),
        creator_data: bundle.root.creator_data.clone(),
        owner: agent,
        group_id: Uuid::nil(),
        group_owned: false,
        sale_price: bundle.root.sale_price,
        sale_type: i32::from(bundle.root.sale_type),
        creation_date: created,
    };
    add_inventory_item(inventory, &mut item).await;
    true
}

/// `CreateItemForObject`'s folder (786–888) with the null-folder tail
/// (869–877): a lookup that finds nothing, or fails, leaves the packet's
/// destination as the folder — usually zero, and `AddInventoryItem` falls back
/// below. An explicit destination is used as it is, without a lookup.
async fn resolve_folder(
    spec: FolderSpec,
    agent: Uuid,
    destination: Uuid,
    inventory: &InventoryClient,
) -> Uuid {
    match spec.explicit() {
        Some(id) => id,
        None => {
            let type_code = spec.folder_type().unwrap_or(ferroan_scene::FOLDER_TYPE_OBJECT);
            match inventory.folder_for_type(agent, type_code).await {
                Ok(Some(folder)) => folder.id,
                Ok(None) | Err(_) => destination,
            }
        }
    }
}

/// `Scene.AddInventoryItem` (614–670): the item goes to its folder when the
/// service accepts it; a zero folder or a refusal falls back to the type
/// folder (`Enum.IsDefined(typeof(FolderType), item.AssetType)` holds for the
/// object type 6 this module creates), then the root folder. C# ignores the
/// add result for the copy. The `ChangePlacement` packets (672–685) have no
/// Ferroan path yet, so an item moved off its folder is logged instead.
async fn add_inventory_item(inventory: &InventoryClient, item: &mut InvItem) {
    let original = item.folder;
    if !original.is_nil() && inventory.add_item(item).await.unwrap_or(false) {
        return;
    }
    // The type folder first (`Enum.IsDefined(typeof(FolderType), item.AssetType)`
    // holds for the object type this module creates); the root folder when the
    // service has no folder of that type.
    let typed = inventory
        .folder_for_type(item.owner, item.asset_type)
        .await
        .ok()
        .flatten();
    let folder = match typed {
        Some(folder) => folder,
        None => match inventory.root_folder(item.owner).await {
            Ok(Some(folder)) => folder,
            Ok(None) | Err(_) => {
                tracing::error!(
                    "ferroan-region: could not find a root folder for {} adding item {}",
                    item.owner,
                    item.id
                );
                return;
            }
        },
    };
    item.folder = folder.id;
    if inventory.add_item(item).await.unwrap_or(false) {
        if !original.is_nil() {
            tracing::warn!(
                "ferroan-region: item {} was placed in {} instead of {}; the placement alert is not sent yet",
                item.id,
                folder.id,
                original
            );
        }
        return;
    }
    tracing::error!(
        "ferroan-region: agent {} could not add item {} {}",
        item.owner,
        item.name,
        item.id
    );
}

/// `DeleteSceneObject`'s `RemoveObject` (131–135) through the frame's backup
/// channel: the writer is the one writer of the store, and C#'s delete is the
/// synchronous call this send waits on. A refusal or a stop is logged; the
/// row stays, as it does when the pin's delete throws into its swallow.
async fn queue_store_deletes(
    backup_tx: &tokio::sync::mpsc::Sender<QueuedBackup>,
    uuids: Vec<Uuid>,
) {
    let queued = QueuedBackup {
        batch: BackupBatch {
            save: Vec::new(),
            delete: uuids,
        },
        done: None,
        finish: false,
    };
    match tokio::time::timeout(SEND_TIMEOUT, backup_tx.send(queued)).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => {
            tracing::error!("ferroan-region: the backup queue closed; store rows were not queued");
        }
        Err(_) => {
            tracing::error!("ferroan-region: the backup queue stopped; store rows were not queued");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(groups: usize) -> TakeBundle {
        let groups = (0..groups)
            .map(|index| ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![{
                    let mut part = ferroan_scene::blank_part();
                    part.uuid = Uuid::from_u128(100 + index as u128);
                    part.owner_id = Uuid::from_u128(1);
                    part.name = "box".into();
                    part.shape.pcode = 9;
                    part
                }],
            })
            .collect();
        TakeBundle {
            groups,
            folder: FolderSpec::Objects,
            root: ferroan_scene::take::TakeRoot {
                name: "box".into(),
                description: String::new(),
                sale_type: 0,
                sale_price: 0,
                creator_id: Uuid::from_u128(1).to_string(),
                creator_data: String::new(),
            },
            perms: ferroan_scene::take::ItemPerms {
                base: 0x8e00f,
                current: 0x8e00f,
                next: 0x80000,
                everyone: 0,
                group: 0,
                flags: 0,
            },
            flags: 0,
            asset_creator: Uuid::from_u128(1),
        }
    }

    #[test]
    fn a_single_bundle_serializes_as_original_xml_and_a_pair_as_coalesced() {
        let single = bundle(1);
        let xml = to_original_xml(&single.groups[0]);
        assert!(xml.contains("<SceneObjectGroup"));
        assert!(xml.contains("box"));
        let pair = bundle(2);
        assert!(to_coalesced_xml(&pair.groups).is_some());
    }

    #[test]
    fn store_deletes_collect_every_root_and_a_take_copy_collects_none() {
        let groups: Vec<_> = (0..2u128)
            .map(|index| ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![{
                    let mut part = ferroan_scene::blank_part();
                    part.uuid = Uuid::from_u128(200 + index);
                    part.shape.pcode = 9;
                    part
                }],
            })
            .collect();
        let bundles = ferroan_scene::plan_bundles(
            Uuid::from_u128(1),
            false,
            Uuid::nil(),
            groups,
            true,
        );
        let uuids = store_delete_ids(false, &bundles);
        assert_eq!(uuids, vec![Uuid::from_u128(200), Uuid::from_u128(201)]);
        assert!(store_delete_ids(true, &bundles).is_empty());
    }
}
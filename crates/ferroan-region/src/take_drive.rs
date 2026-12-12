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
// SPDX-License-Identifier: MIT

//! The region's copy worker for the frame's admitted Take, TakeCopy and
//! Delete-with-trash jobs (Q212, P2.8d1; the delete side Q213, P2.8d2). One
//! task drains the take channel the way `InventoryDeQueueAndDelete` drains the
//! deleter queue: each job's owner bundles are planned by [`plan_bundles`],
//! serialized, stored as assets and added as items over HTTP, and a take's or
//! a trashed delete's store rows are queued for deletion once the copy ran
//! (`DeleteSceneObject`, `AsyncSceneObjectGroupDeleter.cs` 131–135). Each
//! added item ends with the `UpdateCreateInventoryItem` reply
//! (`CopyBundleToInventory` 623–640): the worker posts it to the frame, which
//! resolves the recipient — the deleter when the item owner is the deleter,
//! the item owner's presence otherwise. C# ignores the asset store and item
//! add results and swallows a failed batch; this logs and keeps draining, and
//! only a bundle whose XML cannot be built stops the rest of its job, the way
//! a serializer exception does. Shutdown aborts the task, as it aborts the
//! child drive: a copy in flight is abandoned the way the pin's worker thread
//! dies with the process.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferroan_scene::{
    ASSET_TYPE_OBJECT, BackupBatch, CreateUpdateItem, DerezAction, FolderSpec, QueuedBackup,
    TakeBundle, TakeInbox, TakeJob, TerrainFrame, to_coalesced_xml, to_original_xml,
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

/// Spawn the one copy worker. The inbox comes from `TerrainFrame::take_inbox`
/// and carries the frame's `region.take-jobs` slot counter: taking a job back
/// frees its slot, so the frame's reservations keep counting the jobs accepted
/// and untaken. `backup_tx` is the frame's backup sender, `None` when the
/// region's store is not SQLite and takes no writes. `frame` carries each
/// added item's `UpdateCreateInventoryItem` reply to the scene thread, which
/// resolves its recipient. `propagate` is the region's `PropagatePermissions()`
/// answer.
pub fn spawn(
    inbox: TakeInbox,
    inventory: InventoryClient,
    assets: AssetClient,
    backup_tx: Option<tokio::sync::mpsc::Sender<QueuedBackup>>,
    frame: Arc<TerrainFrame>,
    propagate: bool,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        run(inbox, inventory, assets, backup_tx, frame, propagate).await;
    })
}

async fn run(
    mut inbox: TakeInbox,
    inventory: InventoryClient,
    assets: AssetClient,
    backup_tx: Option<tokio::sync::mpsc::Sender<QueuedBackup>>,
    frame: Arc<TerrainFrame>,
    propagate: bool,
) {
    while let Some(job) = inbox.recv().await {
        copy_job(
            job,
            &inventory,
            &assets,
            backup_tx.as_ref(),
            &frame,
            propagate,
        )
        .await;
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
    frame: &Arc<TerrainFrame>,
    propagate: bool,
) {
    let TakeJob {
        agent,
        action,
        destination,
        groups,
    } = job;
    let bundles = ferroan_scene::plan_bundles(agent, action, destination, groups, propagate);
    let store_deletes = store_delete_ids(action, &bundles);
    for bundle in &bundles {
        if !copy_bundle(bundle, agent, action, frame, destination, inventory, assets).await {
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
/// take or a trashed delete, none for a take-copy that leaves the prims.
fn store_delete_ids(action: DerezAction, bundles: &[TakeBundle]) -> Vec<Uuid> {
    if action == DerezAction::TakeCopy {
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
    action: DerezAction,
    frame: &Arc<TerrainFrame>,
    destination: Uuid,
    inventory: &InventoryClient,
    assets: &AssetClient,
) -> bool {
    // `CreateItemForObject`'s zero-userID guard (764–767): an item whose
    // owner is zero — a group-owned delete whose last owner was never set —
    // is skipped whole: no folder lookup, no asset, no item, no reply. The
    // job's store rows still go, as the worker's `DeleteSceneObject` ignores
    // the copy result.
    if bundle.item_owner.is_nil() {
        return true;
    }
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
    // The folder lookup rides the item owner's principal (794–806): the
    // object owner's Trash or Lost and Found folder for a delete, the taker's
    // for a take — the same id the item carries as its owner.
    let folder = resolve_folder(
        bundle.folder,
        action,
        bundle.item_owner,
        destination,
        inventory,
    )
    .await;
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
        // `CreateItemForObject`'s `Owner = userID` (731–767, 879–886): the
        // taker for a take, the object owner or last owner for a delete.
        owner: bundle.item_owner,
        group_id: Uuid::nil(),
        group_owned: false,
        sale_price: bundle.root.sale_price,
        sale_type: i32::from(bundle.root.sale_type),
        creation_date: created,
    };
    add_inventory_item(inventory, &mut item).await;
    // `CopyBundleToInventory` 623–640: the reply describes the added item —
    // the folder `AddInventoryItem` left it in when a fallback moved it — and
    // the frame resolves the recipient: the deleter when the item owner is
    // the deleter, the item owner's presence otherwise. C# ignores the add
    // result, so the reply rides regardless; a frame that is gone drops it
    // with its own line, a failure mode C# does not have.
    let reply = CreateUpdateItem {
        item_id: item.id,
        asset_id: item.asset_id,
        folder: item.folder,
        // `Item.CreatorIdAsUuid` (InventoryItemBase.cs 95–106): the creator
        // text parsed as a uuid, zero when it does not parse.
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
    if let Err(error) = frame.inventory_create_update(agent, reply) {
        tracing::error!(
            "ferroan-region: the create-update reply for item {} was not posted: {error}",
            item.id
        );
    }
    true
}

/// `CreateItemForObject`'s folder (785–877) with its null-folder tail. A type
/// lookup that finds nothing, or fails, leaves the packet's destination as the
/// folder — usually zero, and [`add_inventory_item`] falls back below. A
/// non-zero destination is used as it is, without a lookup. A delete gets one
/// more chance first: 813–818 asks for the Trash folder a second time, but
/// only while the destination is zero, because the guard at 813 is
/// `folderID.IsZero() && folder is null`.
async fn resolve_folder(
    spec: FolderSpec,
    action: DerezAction,
    agent: Uuid,
    destination: Uuid,
    inventory: &InventoryClient,
) -> Uuid {
    if let Some(id) = spec.explicit() {
        return id;
    }
    let type_code = spec
        .folder_type()
        .unwrap_or(ferroan_scene::FOLDER_TYPE_OBJECT);
    match inventory.folder_for_type(agent, type_code).await {
        Ok(Some(folder)) => folder.id,
        Ok(None) | Err(_) => {
            // The retry asks Trash whatever the first lookup asked: 815 tests
            // the action, not the folder it missed, so a delete of another's
            // object that found no Lost and Found folder asks for Trash too.
            // A non-zero destination skips it and reaches 869–871 as it is.
            if action == DerezAction::Delete
                && destination.is_nil()
                && let Ok(Some(folder)) = inventory
                    .folder_for_type(agent, ferroan_scene::FOLDER_TYPE_TRASH)
                    .await
            {
                return folder.id;
            }
            destination
        }
    }
}

/// `Scene.AddInventoryItem` (614–670): the item goes to its folder when the
/// service accepts it; a zero folder or a refusal falls back to the type
/// folder (`Enum.IsDefined(typeof(FolderType), item.AssetType)` holds for the
/// object type 6 this module creates), then the root folder. The answer is
/// the method's `bool`: the take's copy ignores it, as C# does (605–615), and
/// the buy's copy branch reads it (`BuySellModule.cs` 230–239). The
/// `ChangePlacement` packets (672–685) have no Ferroan path yet, so an item
/// moved off its folder is logged instead.
pub(crate) async fn add_inventory_item(inventory: &InventoryClient, item: &mut InvItem) -> bool {
    let original = item.folder;
    if !original.is_nil() && inventory.add_item(item).await.unwrap_or(false) {
        return true;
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
                return false;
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
        return true;
    }
    tracing::error!(
        "ferroan-region: agent {} could not add item {} {}",
        item.owner,
        item.name,
        item.id
    );
    false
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
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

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
            // A take's item owner is the taker; the delete test below moves
            // it to the object owner.
            item_owner: Uuid::from_u128(1),
        }
    }

    /// A frame the worker can post its replies to. No viewer is attached, so
    /// the frame resolves no recipient and drops each reply, as it does for a
    /// deleted-away owner.
    fn test_frame() -> Arc<TerrainFrame> {
        Arc::new(TerrainFrame::start_without_map().unwrap())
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
    fn store_deletes_collect_every_root_for_a_take_and_a_delete_and_none_for_a_copy() {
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
            DerezAction::Take,
            Uuid::nil(),
            groups,
            true,
        );
        let uuids = vec![Uuid::from_u128(200), Uuid::from_u128(201)];
        assert_eq!(store_delete_ids(DerezAction::Take, &bundles), uuids);
        assert_eq!(
            store_delete_ids(DerezAction::Delete, &bundles),
            uuids,
            "a trashed delete's rows go with the copy, as the worker's DeleteSceneObject does"
        );
        assert!(store_delete_ids(DerezAction::TakeCopy, &bundles).is_empty());
    }

    // The mock services below answer the worker's real HTTP path — the asset
    // document `RemoteAssetService.Store` posts and the
    // `XInventoryServicesConnector` forms — so the wire fields are pinned, not
    // only the plan the oracle replay compares.

    #[derive(Clone, Copy, PartialEq)]
    enum MockMode {
        /// The type lookup finds a folder and every add succeeds.
        Normal,
        /// The type lookup finds nothing.
        NoFolder,
        /// The first type lookup finds nothing and every later one does. This
        /// is what makes `CreateItemForObject`'s second Trash lookup
        /// (813–818) observable: the retry succeeds where the first missed, so
        /// a worker that skips it and one that repeats it cannot both pass.
        FirstLookupFails,
        /// The first add is refused; the later ones succeed.
        AddFails,
        /// The type lookup finds nothing and the root folder does, and the
        /// first add is refused; the later ones succeed.
        RootFolder,
        /// Both folder lookups find nothing and the first add is refused.
        NoFolders,
    }

    struct MockServices {
        mode: MockMode,
        folder: Uuid,
        root: Uuid,
        adds: AtomicUsize,
        type_lookups: AtomicUsize,
        recorded: Mutex<Vec<(String, Vec<u8>)>>,
    }

    impl MockServices {
        fn record(&self, path: &str, body: Vec<u8>) {
            self.recorded
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push((path.to_owned(), body));
        }

        fn bodies(&self, method: &str) -> Vec<String> {
            self.recorded
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .iter()
                .filter(|(path, _)| path == "/xinventory")
                .map(|(_, body)| String::from_utf8_lossy(body).into_owned())
                .filter(|body| body.contains(&format!("METHOD={method}")))
                .collect()
        }

        /// The `TYPE` codes of the folder lookups, in the order the worker
        /// made them, and the principal each rode.
        fn lookup_types(&self) -> Vec<i32> {
            self.bodies("GETFOLDERFORTYPE")
                .iter()
                .map(|body| {
                    form_field(body, "TYPE")
                        .parse()
                        .unwrap_or_else(|_| panic!("the lookup body carries no TYPE: {body}"))
                })
                .collect()
        }

        fn lookup_principals(&self) -> Vec<Uuid> {
            self.bodies("GETFOLDERFORTYPE")
                .iter()
                .map(|body| principal_of(body))
                .collect()
        }

        fn paths(&self) -> Vec<String> {
            self.recorded
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .iter()
                .map(|(path, _)| path.clone())
                .collect()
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

    fn folder_reply(folder: Uuid, owner: Uuid, type_code: i32) -> String {
        format!(
            r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT><folder type="List"><ParentID>00000000-0000-0000-0000-000000000000</ParentID><Type>{type_code}</Type><Version>1</Version><Name>fixture</Name><Owner>{owner}</Owner><ID>{folder}</ID></folder></ServerResponse>"#
        )
    }

    /// One form field's value. Every pair is searched, not only the first:
    /// the requests lead with `METHOD`, so a first-pair-only read returns the
    /// empty string for `TYPE` and `PRINCIPAL`.
    fn form_field(body: &str, text: &str) -> String {
        body.split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == text)
            .map(|(_, value)| value.to_owned())
            .unwrap_or_default()
    }

    fn principal_of(body: &str) -> Uuid {
        body.split("PRINCIPAL=")
            .nth(1)
            .and_then(|rest| rest.split('&').next())
            .and_then(|text| Uuid::parse_str(text.trim()).ok())
            .unwrap_or_else(Uuid::nil)
    }

    fn item_fields(body: &str) -> HashMap<String, String> {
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

    /// A numeric field of an [`item_fields`] map, naming the field when the
    /// body lacks it or does not parse. The mock records what the worker sent,
    /// so a missing key means the request builder changed, not that the test
    /// is wrong.
    fn number_field(fields: &HashMap<String, String>, key: &str) -> i64 {
        fields
            .get(key)
            .unwrap_or_else(|| panic!("the recorded body carries no {key}"))
            .parse()
            .unwrap_or_else(|error| panic!("{key}: {error}"))
    }

    /// A uuid field of an [`item_fields`] map, the same way.
    fn uuid_field(fields: &HashMap<String, String>, key: &str) -> Uuid {
        Uuid::parse_str(
            fields
                .get(key)
                .unwrap_or_else(|| panic!("the recorded body carries no {key}")),
        )
        .unwrap_or_else(|error| panic!("{key}: {error}"))
    }

    /// A text field of an [`item_fields`] map, panicking when it is absent.
    fn text_field_of(fields: &HashMap<String, String>, key: &str) -> String {
        fields
            .get(key)
            .cloned()
            .unwrap_or_else(|| panic!("the recorded body carries no {key}"))
    }

    async fn mock_services(
        mode: MockMode,
        folder: Uuid,
        root: Uuid,
    ) -> (String, Arc<MockServices>) {
        let services = Arc::new(MockServices {
            mode,
            folder,
            root,
            adds: AtomicUsize::new(0),
            type_lookups: AtomicUsize::new(0),
            recorded: Mutex::new(Vec::new()),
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
                    services.record("/assets/", bytes.to_vec());
                    let decoded = ferroan_services::decode_asset(&bytes).unwrap();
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
                    services.record("/xinventory", bytes.to_vec());
                    let reply = if body.contains("METHOD=GETFOLDERFORTYPE") {
                        let seen = services.type_lookups.fetch_add(1, Ordering::SeqCst);
                        let misses = matches!(
                            services.mode,
                            MockMode::NoFolder | MockMode::NoFolders | MockMode::RootFolder
                        ) || (services.mode == MockMode::FirstLookupFails
                            && seen == 0);
                        if misses {
                            result_reply(false)
                        } else {
                            let type_code = form_field(&body, "TYPE").parse().unwrap_or(0);
                            folder_reply(services.folder, principal_of(&body), type_code)
                        }
                    } else if body.contains("METHOD=GETROOTFOLDER") {
                        if matches!(services.mode, MockMode::NoFolder | MockMode::NoFolders) {
                            result_reply(false)
                        } else {
                            // The root folder answers with its own id; the
                            // worker reads nothing but the id from either reply.
                            folder_reply(services.root, principal_of(&body), 0)
                        }
                    } else {
                        let seen = services.adds.fetch_add(1, Ordering::SeqCst);
                        let first_refused = matches!(
                            services.mode,
                            MockMode::AddFails | MockMode::RootFolder | MockMode::NoFolders
                        );
                        result_reply(!(first_refused && seen == 0))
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
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        (
            InventoryClient::new(base, http.clone()).unwrap(),
            AssetClient::new(base, http).unwrap(),
        )
    }

    /// The stored asset carries the XML and the NUL byte `Utils.StringToBytes`
    /// terminates it with, the bundle owner as its creator (not the part's),
    /// and the root's name, description and object type; the item add carries
    /// every field the plan computed, over the worker's real HTTP path.
    #[tokio::test]
    async fn the_worker_stores_the_terminated_xml_and_every_item_field() {
        let (base, services) = mock_services(
            MockMode::Normal,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let agent = Uuid::from_u128(1);
        let mut bundle = bundle(1);
        // The asset creator is the bundle owner, which the plan can take from
        // an object the part creator does not own.
        bundle.asset_creator = Uuid::from_u128(9);
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                agent,
                DerezAction::Take,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );

        assert_eq!(
            services.paths(),
            vec![
                "/assets/".to_owned(),
                "/xinventory".to_owned(),
                "/xinventory".to_owned(),
            ]
        );

        let stored_bytes = services
            .recorded
            .lock()
            .unwrap()
            .first()
            .map(|(_, body)| body.clone())
            .unwrap();
        let stored = ferroan_services::decode_asset(&stored_bytes).unwrap();
        assert!(!stored.data_nil);
        let mut expected = to_original_xml(&bundle.groups[0]).into_bytes();
        expected.push(0);
        assert_eq!(stored.asset.data, expected);
        assert_eq!(stored.asset.creator_id, Uuid::from_u128(9).to_string());
        assert_eq!(stored.asset.name, bundle.root.name);
        assert_eq!(stored.asset.description, bundle.root.description);
        assert_eq!(stored.asset.type_code, ASSET_TYPE_OBJECT as i8);

        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 1);
        let item = item_fields(&adds[0]);
        let want = [
            ("METHOD", "ADDITEM".to_owned()),
            ("Folder", Uuid::from_u128(0x10).to_string()),
            ("Owner", agent.to_string()),
            ("InvType", "6".to_owned()),
            ("AssetType", ASSET_TYPE_OBJECT.to_string()),
            ("Name", bundle.root.name.clone()),
            ("Description", bundle.root.description.clone()),
            ("CreatorId", bundle.root.creator_id.clone()),
            ("CreatorData", bundle.root.creator_data.clone()),
            ("CurrentPermissions", bundle.perms.current.to_string()),
            ("NextPermissions", bundle.perms.next.to_string()),
            ("BasePermissions", bundle.perms.base.to_string()),
            ("EveryOnePermissions", bundle.perms.everyone.to_string()),
            ("GroupPermissions", bundle.perms.group.to_string()),
            ("SaleType", bundle.root.sale_type.to_string()),
            ("SalePrice", bundle.root.sale_price.to_string()),
            ("Flags", bundle.flags.to_string()),
            ("GroupOwned", "False".to_owned()),
            ("GroupID", Uuid::nil().to_string()),
        ];
        for (key, value) in want {
            assert_eq!(
                item.get(key).map(String::as_str),
                Some(value.as_str()),
                "field {key}"
            );
        }
        let id = Uuid::parse_str(item.get("ID").unwrap()).unwrap();
        let asset_id = Uuid::parse_str(item.get("AssetID").unwrap()).unwrap();
        assert_ne!(id, Uuid::nil());
        assert_eq!(asset_id, stored.asset.id);
        assert!(item["CreationDate"].parse::<i64>().unwrap() > 0);
    }

    /// A folder lookup that finds nothing leaves the packet's destination as
    /// the folder, the way `CreateItemForObject`'s null-folder tail does.
    #[tokio::test]
    async fn a_folder_lookup_that_finds_nothing_leaves_the_packet_destination() {
        let (base, services) = mock_services(
            MockMode::NoFolder,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let agent = Uuid::from_u128(1);
        let bundle = bundle(1);
        let destination = Uuid::from_u128(0x30);
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                agent,
                DerezAction::Take,
                &frame,
                destination,
                &inventory,
                &assets
            )
            .await
        );

        let lookups = services.bodies("GETFOLDERFORTYPE");
        assert_eq!(lookups.len(), 1);
        assert!(lookups[0].contains("TYPE=6"));
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 1);
        assert_eq!(
            item_fields(&adds[0]).get("Folder").map(String::as_str),
            Some(destination.to_string().as_str())
        );
    }

    /// A delete whose packet carries no destination repeats the Trash lookup
    /// when the first finds nothing (`CreateItemForObject` 813–818): the guard
    /// is `folderID.IsZero() && folder is null`, so the repeat runs before the
    /// 869–871 tail and the copy takes the folder the repeat found. The mock
    /// answers every type with one folder id, so what tells the two apart is
    /// the lookup sequence: a worker that skips the repeat asks Objects (6)
    /// from `AddInventoryItem`'s fallback instead, and asks it once, not twice.
    #[tokio::test]
    async fn a_delete_with_no_destination_repeats_the_trash_lookup() {
        let (base, services) = mock_services(
            MockMode::FirstLookupFails,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let owner = Uuid::from_u128(9);
        let mut bundle = bundle(1);
        bundle.folder = FolderSpec::Trash;
        bundle.item_owner = owner;
        bundle.asset_creator = owner;
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                Uuid::from_u128(1),
                DerezAction::Delete,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );

        assert_eq!(
            services.lookup_types(),
            vec![
                ferroan_scene::FOLDER_TYPE_TRASH,
                ferroan_scene::FOLDER_TYPE_TRASH
            ],
            "the Trash lookup and its 813–818 repeat, not a second folder type"
        );
        assert_eq!(
            services.lookup_principals(),
            vec![owner, owner],
            "both lookups ride the item owner"
        );
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 1);
        assert_eq!(
            item_fields(&adds[0]).get("Folder").map(String::as_str),
            Some(Uuid::from_u128(0x10).to_string().as_str()),
            "the folder the repeat found"
        );
    }

    /// A delete whose packet carries a destination does not repeat the lookup:
    /// the guard at 813 is `folderID.IsZero() && folder is null`, so a
    /// non-zero destination skips 815–818 and 869–871 takes the destination as
    /// the folder. The viewer's trash delete sends the Trash category id here,
    /// so a lookup that finds nothing still puts the copy where the viewer
    /// asked. This is the arm Ferroan lost while the destination stayed zero
    /// on every delete.
    #[tokio::test]
    async fn a_delete_with_a_destination_does_not_repeat_the_trash_lookup() {
        let (base, services) = mock_services(
            MockMode::FirstLookupFails,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let owner = Uuid::from_u128(9);
        let destination = Uuid::from_u128(0x30);
        let mut bundle = bundle(1);
        bundle.folder = FolderSpec::Trash;
        bundle.item_owner = owner;
        bundle.asset_creator = owner;
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                Uuid::from_u128(1),
                DerezAction::Delete,
                &frame,
                destination,
                &inventory,
                &assets
            )
            .await
        );

        assert_eq!(
            services.lookup_types(),
            vec![ferroan_scene::FOLDER_TYPE_TRASH],
            "the 813 guard skips the repeat for a non-zero destination"
        );
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 1);
        assert_eq!(
            item_fields(&adds[0]).get("Folder").map(String::as_str),
            Some(destination.to_string().as_str()),
            "869–871 uses the packet's destination"
        );
    }

    /// The repeat asks Trash whatever the first lookup asked: 815 tests the
    /// action, not the folder it missed. A delete of another's object resolves
    /// Lost and Found (16) at 800, and when that finds nothing the 818 repeat
    /// asks Trash (14), not Lost and Found again.
    #[tokio::test]
    async fn a_delete_of_another_s_object_repeats_with_trash_not_lost_and_found() {
        let (base, services) = mock_services(
            MockMode::FirstLookupFails,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let owner = Uuid::from_u128(9);
        let mut bundle = bundle(1);
        bundle.folder = FolderSpec::LostAndFound;
        bundle.item_owner = owner;
        bundle.asset_creator = owner;
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                Uuid::from_u128(1),
                DerezAction::Delete,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );

        assert_eq!(
            services.lookup_types(),
            vec![
                ferroan_scene::FOLDER_TYPE_LOST_AND_FOUND,
                ferroan_scene::FOLDER_TYPE_TRASH
            ],
            "Lost and Found first, then the 818 Trash repeat"
        );
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 1);
        assert_eq!(
            item_fields(&adds[0]).get("Folder").map(String::as_str),
            Some(Uuid::from_u128(0x10).to_string().as_str()),
            "the Trash folder the repeat found"
        );
    }

    /// A refused add falls back to the type folder and adds again, the way
    /// `Scene.AddInventoryItem` does; the first add still rode the explicit
    /// folder the packet carried.
    #[tokio::test]
    async fn a_refused_add_falls_back_to_the_type_folder() {
        let (base, services) = mock_services(
            MockMode::AddFails,
            Uuid::from_u128(0x11),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let agent = Uuid::from_u128(1);
        let mut bundle = bundle(1);
        let explicit = Uuid::from_u128(0x30);
        bundle.folder = FolderSpec::Explicit(explicit);
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                agent,
                DerezAction::Take,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );

        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 2);
        assert_eq!(
            item_fields(&adds[0]).get("Folder").map(String::as_str),
            Some(explicit.to_string().as_str())
        );
        assert_eq!(
            item_fields(&adds[1]).get("Folder").map(String::as_str),
            Some(Uuid::from_u128(0x11).to_string().as_str())
        );
        assert_eq!(services.bodies("GETFOLDERFORTYPE").len(), 1);
    }

    /// A refused add whose type folder is gone lands in the principal's root
    /// folder: `Scene.AddInventoryItem`'s `GetRootFolder` step (639–643), over
    /// the worker's real HTTP path. The root folder answers with its own id,
    /// distinct from the type folder the other modes use.
    #[tokio::test]
    async fn a_refused_add_without_a_type_folder_lands_in_the_root_folder() {
        let (base, services) = mock_services(
            MockMode::RootFolder,
            Uuid::from_u128(0x11),
            Uuid::from_u128(0x21),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let agent = Uuid::from_u128(1);
        let mut bundle = bundle(1);
        let explicit = Uuid::from_u128(0x30);
        bundle.folder = FolderSpec::Explicit(explicit);
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                agent,
                DerezAction::Take,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );

        assert_eq!(services.bodies("GETFOLDERFORTYPE").len(), 1);
        let roots = services.bodies("GETROOTFOLDER");
        assert_eq!(roots.len(), 1);
        assert!(roots[0].contains(&format!("PRINCIPAL={agent}")));
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 2);
        assert_eq!(
            item_fields(&adds[0]).get("Folder").map(String::as_str),
            Some(explicit.to_string().as_str())
        );
        assert_eq!(
            item_fields(&adds[1]).get("Folder").map(String::as_str),
            Some(Uuid::from_u128(0x21).to_string().as_str()),
            "the item landed in the root folder, not the type folder"
        );
    }

    /// When both folder lookups find nothing the fallback refuses: the arm
    /// logs "could not find a root folder" and returns, as the pin's warning
    /// and `return false` do (646–648), so no second add rides and the item
    /// stays out of every folder. The copy keeps the item either way, the
    /// pin dropping `AddInventoryItem`'s result (InventoryAccessModule.cs
    /// 631) as it does the store's.
    #[tokio::test]
    async fn a_missing_root_folder_refuses_the_fallback_add() {
        let (base, services) = mock_services(
            MockMode::NoFolders,
            Uuid::from_u128(0x11),
            Uuid::from_u128(0x21),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let agent = Uuid::from_u128(1);
        let mut bundle = bundle(1);
        let explicit = Uuid::from_u128(0x30);
        bundle.folder = FolderSpec::Explicit(explicit);
        let frame = test_frame();
        assert!(
            copy_bundle(
                &bundle,
                agent,
                DerezAction::Take,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );

        assert_eq!(services.bodies("GETFOLDERFORTYPE").len(), 1);
        let roots = services.bodies("GETROOTFOLDER");
        assert_eq!(roots.len(), 1);
        assert!(roots[0].contains(&format!("PRINCIPAL={agent}")));
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 1, "the refusal arm posts no second add");
        assert_eq!(
            item_fields(&adds[0]).get("Folder").map(String::as_str),
            Some(explicit.to_string().as_str())
        );
    }

    /// One admitted group with a pinned root uuid and owner.
    fn root_group(root: u128, owner: u128) -> ferroan_scene::ObjectGroup {
        let mut part = ferroan_scene::blank_part();
        part.uuid = Uuid::from_u128(root);
        part.owner_id = Uuid::from_u128(owner);
        part.name = format!("box {root}");
        part.shape.pcode = 9;
        ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }
    }

    /// One admitted group with a pinned root uuid, local id and owner, and
    /// the masks the frame tests' admitted prims carry, so the store proof's
    /// admission reads the same as the frame's. The creator, the sale fields
    /// and the two outer masks are set to values no other field of the copy
    /// shares: the store proof compares each delivered reply block with the
    /// `ADDITEM` body the worker recorded for it, and a field whose value two
    /// other fields also carry cannot show a mirror that reads the wrong one.
    /// `base_mask` stays equal to `owner_mask` and cannot be given a different
    /// value here: `add_permissions` (`AddPermissions` 665–712) returns the
    /// same value for both in either arm — the propagate arm assigns one `base`
    /// to both fields, and the other arm's `current` is `effective` masked by a
    /// set `effective` is already a subset of — so a mirror that reads the
    /// wrong one produces the same bytes in every implementation.
    fn admitted_group(root: u128, local_id: u32, owner: Uuid) -> ferroan_scene::ObjectGroup {
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};
        let mut group = root_group(root, 0);
        // The owner and the rest move off root_group's placeholders.
        let part = &mut group.parts[0];
        part.local_id = local_id;
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.name = format!("box {root:x}");
        // A creator text that parses, so `Item.CreatorIdAsUuid`'s parse is
        // observable instead of always falling back to zero.
        part.creator_id = Uuid::from_u128(0x45).to_string();
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        part.everyone_mask = PERM_MOVE;
        part.group_mask = PERM_TRANSFER;
        part.sale_price = 250;
        part.sale_type = 1;
        group
    }

    /// The root uuids a stored snapshot holds.
    fn roots_of(stored: &[ferroan_scene::ObjectGroup]) -> Vec<Uuid> {
        stored
            .iter()
            .flat_map(|group| group.parts.iter())
            .map(|part| part.uuid)
            .collect()
    }

    /// The worker's loop and the job's ordering: every job on the channel is
    /// copied, in order, and a take queues its store rows only once the copy
    /// ran (`InventoryDeQueueAndDelete` 123–146 — `DeleteSceneObject` follows
    /// `CopyToInventory`, 131–135). A take-copy leaves the prims, so it queues
    /// nothing. Each receipt frees one `region.take-jobs` slot the frame
    /// reserved before the copy, so the counter ends where it began.
    #[tokio::test]
    async fn the_worker_copies_every_job_and_queues_the_store_rows_once() {
        let (base, services) = mock_services(
            MockMode::Normal,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let (backup_tx, mut backup_rx) = tokio::sync::mpsc::channel(4);
        // The frame reserves one slot per admitted call before it copies.
        let waiting = Arc::new(AtomicUsize::new(0));
        let inbox = TakeInbox::new(rx, Arc::clone(&waiting));
        let worker = tokio::spawn(run(
            inbox,
            inventory,
            assets,
            Some(backup_tx),
            test_frame(),
            true,
        ));
        for index in 0..2u128 {
            let root = root_group(500 + index, 1);
            waiting.fetch_add(1, Ordering::AcqRel);
            tx.send(TakeJob {
                agent: Uuid::from_u128(1),
                // The first job takes, the second copies.
                action: if index == 1 {
                    DerezAction::TakeCopy
                } else {
                    DerezAction::Take
                },
                destination: Uuid::nil(),
                groups: vec![root],
            })
            .await
            .unwrap();
        }
        // The channel closes, the worker drains it and returns.
        drop(tx);
        worker.await.unwrap();
        assert_eq!(
            waiting.load(Ordering::Acquire),
            0,
            "each receipt freed its reserved slot"
        );

        assert_eq!(services.bodies("ADDITEM").len(), 2);
        assert_eq!(
            services
                .paths()
                .iter()
                .filter(|path| *path == "/assets/")
                .count(),
            2
        );
        // Each job queues its own rows, once, after its copy ran: the take's
        // root and nothing of the take-copy's.
        let queued = backup_rx.recv().await.expect("the take queued its rows");
        assert_eq!(queued.batch.delete, vec![Uuid::from_u128(500)]);
        assert!(queued.batch.save.is_empty());
        assert!(!queued.finish);
        assert!(backup_rx.try_recv().is_err(), "the take-copy queued none");
    }

    /// A bundle with no groups has no XML, and `copy_bundle` refuses rather
    /// than store an empty asset; the job then stops before its store rows, as
    /// the C# exception skips every `DeleteSceneObject` with it. The plan never
    /// yields such a bundle — every group it bundles has its root part — so the
    /// refusal is driven here directly.
    #[tokio::test]
    async fn a_bundle_with_no_groups_refuses_rather_than_store_an_empty_asset() {
        let (base, services) = mock_services(
            MockMode::Normal,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let mut bundle = bundle(1);
        bundle.groups.clear();
        let frame = test_frame();
        assert!(
            !copy_bundle(
                &bundle,
                Uuid::from_u128(1),
                DerezAction::Take,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );
        assert!(services.paths().is_empty(), "nothing was stored or added");
    }

    /// A trashed delete's copy (Q213): the item owner is the object owner,
    /// not the deleter; the folder lookup rides that owner's principal
    /// (`CreateItemForObject` 794–806: the deleter's own object goes to
    /// Trash under the owner's id); the item carries the object owner; and
    /// the job queues the group's store rows like a take's.
    #[tokio::test]
    async fn a_trashed_delete_carries_the_object_owner_and_its_store_rows() {
        let (base, services) = mock_services(
            MockMode::Normal,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let frame = test_frame();
        let deleter = Uuid::from_u128(1);
        let object_owner = Uuid::from_u128(9);
        let mut bundle = bundle(1);
        bundle.folder = FolderSpec::Trash;
        bundle.item_owner = object_owner;
        bundle.asset_creator = object_owner;
        assert!(
            copy_bundle(
                &bundle,
                deleter,
                DerezAction::Delete,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );

        // The Trash lookup rides the object owner's principal and type 14.
        let lookups = services.bodies("GETFOLDERFORTYPE");
        assert_eq!(lookups.len(), 1);
        assert!(lookups[0].contains("TYPE=14"), "the Trash folder type");
        assert!(
            lookups[0].contains(&format!("PRINCIPAL={object_owner}")),
            "the lookup principal is the object owner, not the deleter"
        );
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 1);
        let item = item_fields(&adds[0]);
        assert_eq!(
            item.get("Owner").map(String::as_str),
            Some(object_owner.to_string().as_str()),
            "the item owner is the object owner, not the deleter"
        );
        assert_eq!(
            item.get("Folder").map(String::as_str),
            Some(Uuid::from_u128(0x10).to_string().as_str())
        );

        // The job's store rows go like a take's: the bundle's roots.
        let uuids = store_delete_ids(DerezAction::Delete, &[bundle]);
        assert_eq!(uuids, vec![Uuid::from_u128(100)]);
    }

    /// `CreateItemForObject`'s zero-userID guard (764–767): a delete whose
    /// item owner is zero — a group-owned object whose last owner was never
    /// set — copies nothing: no lookup, no asset, no item. The job's store
    /// rows still go, as the worker's `DeleteSceneObject` ignores the copy
    /// result.
    #[tokio::test]
    async fn a_zero_item_owner_skips_the_copy_whole() {
        let (base, services) = mock_services(
            MockMode::Normal,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let frame = test_frame();
        let mut bundle = bundle(1);
        bundle.folder = FolderSpec::LostAndFound;
        bundle.item_owner = Uuid::nil();
        assert!(
            copy_bundle(
                &bundle,
                Uuid::from_u128(1),
                DerezAction::Delete,
                &frame,
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );
        assert!(services.paths().is_empty(), "nothing was stored or added");
        let uuids = store_delete_ids(DerezAction::Delete, &[bundle]);
        assert_eq!(uuids, vec![Uuid::from_u128(100)], "the rows still go");
    }

    /// The SQLite delete-to-trash proof (Q213): the rows a Take, a
    /// Delete-with-trash and a Delete-without-trash leave behind go through
    /// the real path — the frame's admission, the copy worker's store-delete
    /// batch and the backup writer's SQL into a copy of the region store
    /// fixture — and the reopened store no longer holds them. The untouched
    /// group stays, and the frame's own shutdown backup (`force_backup`, what
    /// `main.rs` `finish_object_backup` sends) does not bring the deleted
    /// groups back: every group is described before the derez, so each removed
    /// group is dirty *and* hidden, and the batch the frame collects holds only
    /// the survivor. The two admitted copies answer the deleter with
    /// `UpdateCreateInventoryItem` while the plain delete, which copies
    /// nothing, answers nobody. Cross-backend reopens and the viewer-driven
    /// sequences stay in the P2.12 manifest.
    #[tokio::test]
    async fn the_store_loses_taken_and_deleted_groups_and_keeps_the_rest() {
        use ferroan_scene::{
            AvatarLook, AvatarPacket, DeleteRights, ObjectStoreKind, Presence, ViewerLink,
            open_objects,
        };
        use std::sync::atomic::AtomicBool;

        let dir = ferroan_testkit::TempDir::new("ferroan-q213-store");
        let path = dir.path().join("objects.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/regionstore/objects.db"),
            &path,
        )
        .unwrap();
        let connection = format!("Data Source={};Version=3", path.display());
        // The test's own region: the fixture's seeded rows live in another
        // one and stay out of every reading.
        let region = Uuid::parse_str("00000000-0000-4000-8000-000000000213").unwrap();
        let store = crate::config::ObjectStore {
            connection: connection.clone(),
            kind: ObjectStoreKind::Sqlite,
        };

        let owner = Uuid::from_u128(1);
        let taken = Uuid::from_u128(0x41);
        let trashed = Uuid::from_u128(0x42);
        let plain = Uuid::from_u128(0x43);
        let kept = Uuid::from_u128(0x44);
        let groups = vec![
            admitted_group(0x41, 10, owner),
            admitted_group(0x42, 11, owner),
            admitted_group(0x43, 12, owner),
            admitted_group(0x44, 13, owner),
        ];
        let frame =
            Arc::new(TerrainFrame::with_objects(None, Arc::new(groups.clone()), None).unwrap());

        // The writer over the copied fixture: its SQL is what the reopened
        // store is checked against.
        let inbox = frame
            .take_backup_inbox()
            .expect("the frame has a backup inbox");
        let _writer = crate::objects::spawn_backup_writer(
            inbox,
            store,
            region,
            ferroan_scene::DefaultParcel {
                id: Uuid::nil(),
                owner: Uuid::nil(),
                claim_date: 0,
                local_id: 1,
            },
        );
        // The region installs a backup policy at startup (`main.rs`
        // `start_object_backup`) and `Scene` defaults to `use_backup: false`,
        // so without this the forced collection below returns an empty batch
        // and every assertion after it passes on nothing. `periodic` stays
        // off: an automatic backup would commit the dirty marks before the
        // derez, which is the same vacuity by another route.
        frame
            .install_backup(ferroan_scene::BackupPolicy {
                use_backup: true,
                periodic: false,
                ..Default::default()
            })
            .expect("the frame takes the policy request")
            .wait()
            .await
            .expect("the policy installs");

        // Seed the store through the same queue the frame's backups ride.
        let (tx, ack) = tokio::sync::oneshot::channel();
        frame
            .backup_sender()
            .send(QueuedBackup {
                batch: BackupBatch {
                    save: groups.clone(),
                    delete: Vec::new(),
                },
                done: Some(tx),
                finish: false,
            })
            .await
            .unwrap();
        ack.await.unwrap().unwrap();
        let stored = open_objects(&connection, region, ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        let mut present = roots_of(&stored);
        present.sort_unstable();
        let mut wanted = vec![taken, trashed, plain, kept];
        wanted.sort_unstable();
        assert_eq!(present, wanted, "the seed batch stored every group");

        // The copy worker over the mock services, wired the way the region
        // task wires it.
        let (base, services) = mock_services(
            MockMode::Normal,
            Uuid::from_u128(0x10),
            Uuid::from_u128(0x20),
        )
        .await;
        let (inventory, assets) = mock_clients(&base);
        let _worker = spawn(
            frame.take_inbox().expect("the frame has a take inbox"),
            inventory,
            assets,
            Some(frame.backup_sender()),
            Arc::clone(&frame),
            true,
        );

        let feed = frame.new_feed();
        frame
            .attach(
                owner,
                ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(AtomicBool::new(false)),
                    circuit_open: Arc::new(AtomicBool::new(true)),
                    look: Arc::new(AvatarLook {
                        first_name: "Trash".into(),
                        last_name: "Proof".into(),
                        title: String::new(),
                        visual_params: vec![1],
                        texture: vec![2],
                        height: 1.9,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .post_login(
                owner,
                Presence {
                    position: [128.0, 128.0, 25.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0, 0.0, 0.0],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                Uuid::nil(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();

        // The take and the trashed delete ride with the setting on; the
        // flush bounds them before the setting moves. Admission reassigns
        // every part's local id from the frame's counter, so the ids come
        // back off the admitted groups the way the frame tests read them.
        let local = |uuid: Uuid| -> u32 {
            frame
                .stored_groups()
                .iter()
                .flat_map(|group| group.parts.iter())
                .find(|part| part.uuid == uuid)
                .map(|part| part.local_id)
                .unwrap_or_else(|| panic!("the frame admits {uuid}"))
        };
        // Every group is described before the derez, so all four are dirty and
        // a frame that left a removed group in a later batch would save a row
        // the store no longer holds. The description, not the name: the reply
        // names below are the admitted groups' own. Without this the collected
        // batch would be empty and its assertions would pass on nothing.
        frame
            .object_description(
                owner,
                vec![
                    (local(taken), "edited before the take".to_owned()),
                    (
                        local(trashed),
                        "edited before the trashed delete".to_owned(),
                    ),
                    (local(plain), "edited before the plain delete".to_owned()),
                    (local(kept), "edited and kept".to_owned()),
                ],
            )
            .unwrap();
        frame.frames().unwrap().wait().await.unwrap();
        frame
            .derez_take(owner, false, Uuid::nil(), vec![local(taken)])
            .unwrap();
        frame
            .derez_delete(owner, Uuid::nil(), vec![local(trashed)])
            .unwrap();
        frame.frames().unwrap().wait().await.unwrap();
        frame
            .set_use_trash_on_delete(false)
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .derez_delete(owner, Uuid::nil(), vec![local(plain)])
            .unwrap();
        frame.frames().unwrap().wait().await.unwrap();
        // The admitted copies answered, and nothing else did: the plain
        // delete queued no job, so it copied nothing and answered nobody.
        let mut replies: Vec<ferroan_protocol::msgs::UpdateCreateInventoryItem> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while replies.len() < 2 {
            for packet in feed.take_avatar_packets(64) {
                if let AvatarPacket::CreateUpdate(reply) = packet {
                    // The wire name: the text `StringToBytes256` wrote, NUL
                    // terminated.
                    names.push(
                        String::from_utf8_lossy(&reply.inventory_data[0].name)
                            .trim_end_matches('\0')
                            .to_owned(),
                    );
                    replies.push(*reply);
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the deleter held {} of the two replies: {names:?}",
                replies.len()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        names.sort_unstable();
        assert_eq!(
            names,
            vec!["box 41".to_owned(), "box 42".to_owned()],
            "the take and the trashed delete answered; the plain delete did not"
        );
        // The delivered wire block against the item the worker actually sent to
        // the inventory service. `copy_bundle` mirrors the added `InvItem` into
        // a `CreateUpdateItem` field by field, and nothing else in this item
        // observes that mirror: the frame's replays build their own item, the
        // circuit test builds its own message, and every other worker test posts
        // into a frame with no viewer, so the reply is dropped unread. A swapped
        // pair here — the next-owner mask where the current one belongs, a sale
        // field, the creator, the folder an add fallback moved it to — is
        // wire-visible and passes all of them. The two sides are different code
        // (`inventory.rs`'s request builder and this mirror), and the request
        // builder's own field names are pinned against the bundle by
        // `a_worker_stores_the_terminated_xml_and_every_item_field`, so the
        // chain runs bundle → recorded body → reply block with no Ferroan round
        // trip. Matched by name, the one field both carry in the clear.
        let adds = services.bodies("ADDITEM");
        assert_eq!(adds.len(), 2, "the plain delete queued no copy");
        for reply in &replies {
            assert_eq!(
                reply.agent_data.agent_id, owner,
                "the reply went to the deleter"
            );
            let block = &reply.inventory_data[0];
            assert_eq!(
                block.owner_id, owner,
                "the item owner is the deleter's own object"
            );
            let wire_name = String::from_utf8_lossy(&block.name)
                .trim_end_matches('\0')
                .to_owned();
            let matching: Vec<&String> = adds
                .iter()
                .filter(|body| {
                    item_fields(body).get("Name").map(String::as_str) == Some(wire_name.as_str())
                })
                .collect();
            assert_eq!(
                matching.len(),
                1,
                "exactly one recorded add is named {wire_name}"
            );
            let sent = item_fields(matching[0]);
            assert_eq!(
                block.folder_id,
                uuid_field(&sent, "Folder"),
                "the folder the add left it in"
            );
            assert_eq!(block.item_id, uuid_field(&sent, "ID"), "the item id");
            assert_eq!(block.asset_id, uuid_field(&sent, "AssetID"), "the asset id");
            assert_eq!(block.group_id, uuid_field(&sent, "GroupID"), "the group id");
            assert_eq!(
                block.creator_id,
                Uuid::parse_str(&text_field_of(&sent, "CreatorId")).unwrap_or_default(),
                "the creator, parsed the way `Item.CreatorIdAsUuid` parses it"
            );
            assert_eq!(
                block.group_owned,
                text_field_of(&sent, "GroupOwned") == "True",
                "group owned"
            );
            assert_eq!(
                block.base_mask,
                number_field(&sent, "BasePermissions") as u32,
                "the base mask"
            );
            assert_eq!(
                block.owner_mask,
                number_field(&sent, "CurrentPermissions") as u32,
                "the current permissions are the wire's owner mask"
            );
            assert_eq!(
                block.group_mask,
                number_field(&sent, "GroupPermissions") as u32,
                "the group mask"
            );
            assert_eq!(
                block.everyone_mask,
                number_field(&sent, "EveryOnePermissions") as u32,
                "the everyone mask"
            );
            assert_eq!(
                block.next_owner_mask,
                number_field(&sent, "NextPermissions") as u32,
                "the next-owner mask"
            );
            assert_eq!(
                block.type_,
                number_field(&sent, "AssetType") as i8,
                "the asset type"
            );
            assert_eq!(
                block.inv_type,
                number_field(&sent, "InvType") as i8,
                "the inv type"
            );
            // `LLClientView.cs` 2905: `Flags = Item.Flags & 0x2000ff`. The
            // recorded body carries the item's own flags, so the mask is
            // applied here rather than read off the packet builder, which is
            // what makes this a check of the mirror and not of itself.
            assert_eq!(
                block.flags,
                number_field(&sent, "Flags") as u32 & 0x0020_00ff,
                "the flags, masked as the packet masks them"
            );
            assert_eq!(
                block.sale_type,
                number_field(&sent, "SaleType") as u8,
                "the sale type"
            );
            assert_eq!(
                block.sale_price,
                number_field(&sent, "SalePrice") as i32,
                "the sale price"
            );
            assert_eq!(
                block.creation_date,
                number_field(&sent, "CreationDate") as i32,
                "the creation date the worker stamped"
            );
            assert_eq!(
                String::from_utf8_lossy(&block.name).trim_end_matches('\0'),
                text_field_of(&sent, "Name"),
                "the name on the wire"
            );
            assert_eq!(
                String::from_utf8_lossy(&block.description).trim_end_matches('\0'),
                text_field_of(&sent, "Description"),
                "the description on the wire"
            );
        }

        // The rows go through the worker's queue and the writer's SQL; the
        // reopened store is the check. A snapshot the writer holds retries
        // until the deadline.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        // Every path that reaches the deadline assert assigns `note` first.
        let mut note: String;
        loop {
            match open_objects(&connection, region, ObjectStoreKind::Sqlite).await {
                Ok(stored) => {
                    let present = roots_of(&stored);
                    if !present.contains(&taken)
                        && !present.contains(&trashed)
                        && !present.contains(&plain)
                        && present.contains(&kept)
                    {
                        assert_eq!(present, vec![kept], "only the untouched group remains");
                        break;
                    }
                    note = format!("the reopened store held {present:?}");
                }
                Err(error) => note = format!("the reopened store did not open: {error}"),
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{note} after the deletes were queued"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // The shutdown backup the region sends (`main.rs`
        // `finish_object_backup`), collected by the frame from its own dirty
        // set rather than a batch this test built. All four groups were
        // described above, so the three the derez removed are dirty and hidden
        // and stay out, and the survivor is the only save: a frame that left a
        // removed group in the batch would put its row back.
        let batch = frame
            .force_backup()
            .expect("the frame takes the backup request")
            .wait()
            .await
            .expect("the frame answers the backup");
        assert_eq!(
            batch.save.len(),
            1,
            "the edited survivor is the only dirty group the frame still holds"
        );
        assert_eq!(
            batch.save[0].parts.first().map(|part| part.uuid),
            Some(kept),
            "what the frame collected is the untouched group"
        );
        let (tx, ack) = tokio::sync::oneshot::channel();
        frame
            .backup_sender()
            .send(QueuedBackup {
                batch,
                done: Some(tx),
                finish: false,
            })
            .await
            .unwrap();
        ack.await.unwrap().unwrap();
        let stored = open_objects(&connection, region, ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        assert_eq!(
            roots_of(&stored),
            vec![kept],
            "the deleted groups do not come back"
        );
    }
}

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
    ASSET_TYPE_OBJECT, BackupBatch, FolderSpec, QueuedBackup, TakeBundle, TakeInbox, TakeJob,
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

/// Spawn the one copy worker. The inbox comes from `TerrainFrame::take_inbox`
/// and carries the frame's `region.take-jobs` slot counter: taking a job back
/// frees its slot, so the frame's reservations keep counting the jobs accepted
/// and untaken. `backup_tx` is the frame's backup sender, `None` when the
/// region's store is not SQLite and takes no writes. `propagate` is the
/// region's `PropagatePermissions()` answer.
pub fn spawn(
    inbox: TakeInbox,
    inventory: InventoryClient,
    assets: AssetClient,
    backup_tx: Option<tokio::sync::mpsc::Sender<QueuedBackup>>,
    propagate: bool,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        run(inbox, inventory, assets, backup_tx, propagate).await;
    })
}

async fn run(
    mut inbox: TakeInbox,
    inventory: InventoryClient,
    assets: AssetClient,
    backup_tx: Option<tokio::sync::mpsc::Sender<QueuedBackup>>,
    propagate: bool,
) {
    while let Some(job) = inbox.recv().await {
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
            let type_code = spec
                .folder_type()
                .unwrap_or(ferroan_scene::FOLDER_TYPE_OBJECT);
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
        let bundles =
            ferroan_scene::plan_bundles(Uuid::from_u128(1), false, Uuid::nil(), groups, true);
        let uuids = store_delete_ids(false, &bundles);
        assert_eq!(uuids, vec![Uuid::from_u128(200), Uuid::from_u128(201)]);
        assert!(store_delete_ids(true, &bundles).is_empty());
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

    fn form_field(body: &str, text: &str) -> String {
        body.split('&')
            .find_map(|pair| pair.split_once('='))
            .filter(|(key, _)| *key == text)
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
                        if matches!(
                            services.mode,
                            MockMode::NoFolder | MockMode::NoFolders | MockMode::RootFolder
                        ) {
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
        assert!(copy_bundle(&bundle, agent, Uuid::nil(), &inventory, &assets).await);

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
        assert!(copy_bundle(&bundle, agent, destination, &inventory, &assets).await);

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
        assert!(copy_bundle(&bundle, agent, Uuid::nil(), &inventory, &assets).await);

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
        assert!(copy_bundle(&bundle, agent, Uuid::nil(), &inventory, &assets).await);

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
        assert!(copy_bundle(&bundle, agent, Uuid::nil(), &inventory, &assets).await);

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
        let worker = tokio::spawn(run(inbox, inventory, assets, Some(backup_tx), true));
        for index in 0..2u128 {
            let root = root_group(500 + index, 1);
            waiting.fetch_add(1, Ordering::AcqRel);
            tx.send(TakeJob {
                agent: Uuid::from_u128(1),
                // The first job takes, the second copies.
                take_copy: index == 1,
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
        assert!(
            !copy_bundle(
                &bundle,
                Uuid::from_u128(1),
                Uuid::nil(),
                &inventory,
                &assets
            )
            .await
        );
        assert!(services.paths().is_empty(), "nothing was stored or added");
    }
}

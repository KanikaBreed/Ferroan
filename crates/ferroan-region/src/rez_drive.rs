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
//     (RezObject 902–931, 944–975, DoPostRezWhenFromItem 1319–1330)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (RezObject 3269–3286, the fromTaskID zero path)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's rez worker for the frame's admitted `RezObject` requests
//! (Q73, P2.8e): one task drains the queue the way the pin's packet handler
//! runs each rez to completion, because the frame thread must not do I/O
//! (D39). Each job reads the item from the user inventory and then the
//! library (`InventoryAccessModule.cs` 908–914), fetches its asset
//! (950–975), hands the item, the asset and the packet's ray to the frame's
//! [`TerrainFrame::rez_from_inventory`], which runs the plan the rez oracle
//! records, and deletes a consumed no-copy item
//! (`DoPostRezWhenFromItem`, 1319–1330). C# runs each rez on the packet's own
//! handler thread and unqueued; the queue is Ferroan's bound
//! (`region.inventory-rez-jobs`), and a job the queue refuses or the worker
//! drops leaves the item in the folder.
//!
//! A lookup that fails is the pin's null: the inventory connector catches its
//! own request exceptions (`XInventoryServicesConnector.cs` 536–560) and
//! `SynchronousRestObjectRequester.MakeGetRequest` collapses an outage or an
//! invalid asset document into a null answer (`WebUtil.cs` 1578–1666), so a
//! transport failure falls through to the library and to the "could not find
//! asset" alert alike. Shutdown aborts the task, as it aborts the copy
//! worker: a rez in flight is abandoned the way the pin's handler thread dies
//! with the process.

use std::sync::Arc;

use ferroan_scene::TerrainFrame;
use ferroan_scene::inventory_rez::{RezAsset, RezFromInventory, RezItem, RezObjectRequest};
use uuid::Uuid;

use crate::inventory::{InvItem, InventoryClient};
use crate::library::{Library, LibraryItem};
use crate::remote_asset::AssetClient;

/// Spawn the one rez worker. The inbox comes from
/// [`TerrainFrame::inventory_rez_inbox`]; `propagate` and `bypass` are the
/// region's `Permissions.PropagatePermissions()` and
/// `Permissions.BypassPermissions()` answers, and `region_name` the scene
/// name the per-object refusal alert quotes.
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    frame: Arc<TerrainFrame>,
    inbox: tokio::sync::mpsc::Receiver<RezObjectRequest>,
    inventory: InventoryClient,
    assets: AssetClient,
    library: Library,
    propagate: bool,
    bypass: bool,
    region_name: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        run(
            frame,
            inbox,
            inventory,
            assets,
            library,
            propagate,
            bypass,
            region_name,
        )
        .await;
    })
}

#[allow(clippy::too_many_arguments)]
async fn run(
    frame: Arc<TerrainFrame>,
    mut inbox: tokio::sync::mpsc::Receiver<RezObjectRequest>,
    inventory: InventoryClient,
    assets: AssetClient,
    library: Library,
    propagate: bool,
    bypass: bool,
    region_name: String,
) {
    while let Some(request) = inbox.recv().await {
        rez_job(
            request,
            &frame,
            &inventory,
            &assets,
            &library,
            propagate,
            bypass,
            &region_name,
        )
        .await;
    }
}

/// One admitted `RezObject`, in the pin's order.
#[allow(clippy::too_many_arguments)]
async fn rez_job(
    request: RezObjectRequest,
    frame: &TerrainFrame,
    inventory: &InventoryClient,
    assets: &AssetClient,
    library: &Library,
    propagate: bool,
    bypass: bool,
    region_name: &str,
) {
    let RezObjectRequest {
        agent,
        item_id,
        group,
        ray_start,
        ray_end,
        ray_target,
        ray_end_is_intersection,
        rez_selected,
    } = request;

    // `InventoryService.GetItem`, then `LibraryService.GetItem`
    // (908–914). Both null: the pin returns null and says nothing
    // (913–914), and the client's folder keeps the item.
    let mut item = match inventory.get_item(agent, item_id).await {
        Ok(item) => item,
        Err(error) => {
            tracing::warn!(
                "ferroan-region: the inventory service failed for item {item_id}: {error}; the pin's connector answers null and asks the library"
            );
            None
        }
    };
    if item.is_none() {
        item = library.item(item_id).map(InvItem::from_library);
    }
    let Some(item) = item else {
        tracing::debug!(
            "ferroan-region: no item {item_id} in the inventory or the library; nothing was rezzed"
        );
        return;
    };
    let Some(item) = rez_item(&item, agent) else {
        // `BuildItem` parses `SaleType` with `byte.Parse`
        // (XInventoryServicesConnector.cs 776 at Pin10): a value outside
        // the byte range empties the item, and an empty item has a zero
        // asset, so the pin rezzes nothing and says nothing.
        tracing::warn!(
            "ferroan-region: item {item_id} has a sale type outside the byte range; nothing was rezzed"
        );
        return;
    };
    // `assetID.IsZero()` (950): before the asset service is asked.
    if item.asset_id.is_nil() {
        return;
    }
    let asset = match assets.get_asset(item.asset_id).await {
        Ok(Some(data)) => RezAsset::Data(data),
        Ok(None) => RezAsset::Missing,
        Err(error) => {
            tracing::warn!(
                "ferroan-region: the asset service failed for asset {}: {error}; the pin's Get answers null and the rez says the asset is missing",
                item.asset_id
            );
            RezAsset::Missing
        }
    };
    let delete_id = item.id;
    let rez = RezFromInventory {
        item,
        asset,
        ray_start,
        ray_end,
        ray_target,
        ray_end_is_intersection,
        rez_selected,
        group,
        propagate,
        bypass,
        region_name: region_name.to_owned(),
    };
    let consumed = match frame.rez_from_inventory(agent, rez) {
        Ok(pending) => match pending.wait().await {
            Ok(consumed) => consumed,
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: the frame stopped before the rez of item {delete_id} finished: {error}"
                );
                false
            }
        },
        Err(error) => {
            tracing::warn!("ferroan-region: the rez of item {delete_id} was not queued: {error}");
            false
        }
    };
    if !consumed {
        return;
    }
    // `DoPostRezWhenFromItem` (1319–1330): the no-copy item is deleted for
    // its owner, the rezzer. The pin ignores the service's answer; a
    // refusal is logged and the item stays.
    match inventory
        .delete_items(agent, std::slice::from_ref(&delete_id))
        .await
    {
        Ok(true) => {}
        Ok(false) => tracing::warn!(
            "ferroan-region: the inventory service refused to delete the consumed item {delete_id}; it stays in the folder"
        ),
        Err(error) => tracing::warn!(
            "ferroan-region: deleting the consumed item {delete_id} failed: {error}; it stays in the folder"
        ),
    }
}

/// The item as the rez reads it, with the owner overwritten as
/// `item.Owner = remoteClient.AgentId` (924) does before anything reads it.
/// `None` is a sale type the pin's `byte.Parse` would refuse.
fn rez_item(item: &InvItem, agent: Uuid) -> Option<RezItem> {
    Some(RezItem {
        id: item.id,
        asset_id: item.asset_id,
        folder: item.folder,
        owner: agent,
        name: item.name.clone(),
        description: item.description.clone(),
        current_permissions: item.current_permissions,
        base_permissions: item.base_permissions,
        next_permissions: item.next_permissions,
        everyone_permissions: item.everyone_permissions,
        group_permissions: item.group_permissions,
        flags: item.flags,
        sale_type: u8::try_from(item.sale_type).ok()?,
        sale_price: item.sale_price,
    })
}

impl InvItem {
    /// A library item as an inventory item. `LibraryService.GetItem` reads
    /// the Nini tree, which carries no `CreatorData`; the pin's default is
    /// the empty string (`InventoryItemBase`).
    fn from_library(item: &LibraryItem) -> InvItem {
        InvItem {
            id: item.id,
            asset_id: item.asset_id,
            folder: item.folder,
            name: item.name.clone(),
            description: item.description.clone(),
            asset_type: item.asset_type,
            inv_type: item.inv_type,
            current_permissions: item.current_permissions,
            next_permissions: item.next_permissions,
            everyone_permissions: item.everyone_permissions,
            base_permissions: item.base_permissions,
            group_permissions: item.group_permissions,
            flags: item.flags,
            creator_id: item.creator_id.clone(),
            creator_data: String::new(),
            owner: item.owner,
            group_id: item.group_id,
            group_owned: item.group_owned,
            sale_price: item.sale_price,
            sale_type: item.sale_type,
            creation_date: item.creation_date,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    use ferroan_config::Config;
    use ferroan_scene::parcels::test_parcel_cover;
    use ferroan_scene::terse::{ViewerFeed, ViewerUpdate};
    use ferroan_scene::{
        ASSET_TYPE_OBJECT, AvatarLook, DeleteRights, ObjectGroup, PhysicsScaleLimits, Presence,
        ViewerLink, blank_part, to_original_xml,
    };
    use ferroan_testkit::TempDir;
    use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

    const AGENT: Uuid = Uuid::from_u128(1);
    const ITEM_ID: Uuid = Uuid::from_u128(0x51);
    const ASSET_ID: Uuid = Uuid::from_u128(0x52);
    const FOLDER_ID: Uuid = Uuid::from_u128(0x53);
    const FULL_PERMS: u32 = 0x9e000;
    /// `PermissionMask.Move | Modify | Transfer | Export`: no copy.
    const NO_COPY_PERMS: u32 = 0x96000;

    #[test]
    fn a_library_item_carries_every_field_the_rez_reads() {
        let library = LibraryItem {
            id: Uuid::from_u128(1),
            asset_id: Uuid::from_u128(2),
            folder: Uuid::from_u128(3),
            name: "box".into(),
            description: "desc".into(),
            asset_type: 8,
            inv_type: 6,
            current_permissions: 0x8e00f,
            next_permissions: 0x80000,
            everyone_permissions: 0,
            base_permissions: 0x8e00f,
            group_permissions: 0,
            flags: 0x1000,
            creator_id: "creator".into(),
            owner: Uuid::from_u128(4),
            group_id: Uuid::nil(),
            group_owned: false,
            sale_price: 75,
            sale_type: 2,
            creation_date: 1_700_000_000,
        };
        let item = InvItem::from_library(&library);
        let rez = rez_item(&item, Uuid::from_u128(9)).expect("a byte sale type");
        assert_eq!(rez.owner, Uuid::from_u128(9));
        assert_eq!(rez.sale_type, 2);
        assert_eq!(rez.sale_price, 75);
        assert_eq!(rez.flags, 0x1000);
        assert_eq!(rez.asset_id, Uuid::from_u128(2));
        // A sale type the pin's byte.Parse refuses empties the item there.
        let mut wide = item.clone();
        wide.sale_type = 256;
        assert!(rez_item(&wide, Uuid::from_u128(9)).is_none());
        wide.sale_type = -1;
        assert!(rez_item(&wide, Uuid::from_u128(9)).is_none());
    }

    /// What the mock inventory service answers a `GETITEM`.
    #[derive(Clone, Copy, PartialEq)]
    enum ItemMode {
        /// The copyable item document.
        Copyable,
        /// The same item without the copy permission.
        NoCopy,
        /// The service has no such item: an empty `ServerResponse`.
        Missing,
        /// The item's asset id is zero.
        ZeroAsset,
        /// The item's sale type is outside the byte range.
        BadSale,
        /// The service fails with a 500.
        Fails,
    }

    #[derive(Clone)]
    struct MockRez {
        mode: Arc<Mutex<ItemMode>>,
        asset_missing: Arc<Mutex<bool>>,
        /// Every request path and body, in order.
        recorded: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl MockRez {
        fn record(&self, path: &str, body: &str) {
            self.recorded
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push((path.to_owned(), body.to_owned()));
        }

        /// The recorded request bodies holding `fragment`, in order.
        fn bodies(&self, fragment: &str) -> Vec<String> {
            self.recorded
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .iter()
                .filter(|(_, body)| body.contains(fragment))
                .map(|(_, body)| body.clone())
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

    /// The stored asset's XML, terminated with the NUL `Utils.StringToBytes`
    /// adds, as a region the C# took stores it.
    fn asset_data() -> Vec<u8> {
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x61);
        part.name = "Stored Name".into();
        part.owner_id = AGENT;
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        part.shape.pcode = 9;
        part.shape.scale = [0.5; 3];
        let group = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        let mut data = to_original_xml(&group).into_bytes();
        data.push(0);
        data
    }

    /// `EncodeItem` inside `BuildXmlResponse` (`XInventoryInConnector.cs`
    /// 736–772, `ServerUtils.cs` 417–460): the `item type="List"` element
    /// with every field the connector's `BuildItem` reads.
    fn item_reply(mode: ItemMode) -> String {
        let (current, sale_type, asset) = match mode {
            ItemMode::NoCopy => (NO_COPY_PERMS, 0, ASSET_ID),
            ItemMode::ZeroAsset => (FULL_PERMS, 0, Uuid::nil()),
            ItemMode::BadSale => (FULL_PERMS, 300, ASSET_ID),
            _ => (FULL_PERMS, 0, ASSET_ID),
        };
        format!(
            r#"<?xml version="1.0"?><ServerResponse><item type="List"><AssetID>{asset}</AssetID><AssetType>8</AssetType><BasePermissions>{FULL_PERMS}</BasePermissions><CreationDate>1700000000</CreationDate><ExperienceID>00000000-0000-0000-0000-000000000000</ExperienceID><CreatorId>00000000-0000-0000-0000-000000000003</CreatorId><CreatorData></CreatorData><CurrentPermissions>{current}</CurrentPermissions><Description>inventory box</Description><EveryOnePermissions>0</EveryOnePermissions><Flags>0</Flags><Folder>{FOLDER_ID}</Folder><GroupID>00000000-0000-0000-0000-000000000000</GroupID><GroupOwned>False</GroupOwned><GroupPermissions>0</GroupPermissions><ID>{ITEM_ID}</ID><InvType>6</InvType><Name>Inv Box</Name><NextPermissions>557056</NextPermissions><Owner>{AGENT}</Owner><SalePrice>0</SalePrice><SaleType>{sale_type}</SaleType></item></ServerResponse>"#
        )
    }

    /// `BuildXmlResponse` of an empty dictionary: the handler's answer when
    /// the service has no such item.
    fn missing_reply() -> String {
        "<?xml version=\"1.0\"?><ServerResponse />".to_owned()
    }

    fn result_reply(success: bool) -> String {
        format!(
            "<?xml version=\"1.0\"?><ServerResponse><RESULT>{}</RESULT></ServerResponse>",
            if success { "True" } else { "False" }
        )
    }

    async fn mock_services(mode: ItemMode) -> (String, Arc<MockRez>) {
        let services = Arc::new(MockRez {
            mode: Arc::new(Mutex::new(mode)),
            asset_missing: Arc::new(Mutex::new(false)),
            recorded: Arc::new(Mutex::new(Vec::new())),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());

        let assets = {
            let services = Arc::clone(&services);
            axum::routing::get(
                move |axum::extract::Path(path): axum::extract::Path<String>| {
                    let services = Arc::clone(&services);
                    async move {
                        services.record(&format!("/assets/{path}"), "");
                        if *services
                            .asset_missing
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                        {
                            return (axum::http::StatusCode::NOT_FOUND, Vec::new());
                        }
                        let asset = ferroan_services::Asset {
                            id: ASSET_ID,
                            name: "box".into(),
                            description: String::new(),
                            type_code: ASSET_TYPE_OBJECT as i8,
                            local: false,
                            temporary: false,
                            creator_id: AGENT.to_string(),
                            flags: 0,
                            data: asset_data(),
                            upload_attempts: 0,
                        };
                        (
                            axum::http::StatusCode::OK,
                            ferroan_services::encode_asset(&asset),
                        )
                    }
                },
            )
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
                    let mode = *services
                        .mode
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    services.record("/xinventory", &body);
                    if body.contains("METHOD=GETITEM") {
                        match mode {
                            ItemMode::Fails => {
                                (axum::http::StatusCode::INTERNAL_SERVER_ERROR, String::new())
                            }
                            ItemMode::Missing => (axum::http::StatusCode::OK, missing_reply()),
                            _ => (axum::http::StatusCode::OK, item_reply(mode)),
                        }
                    } else {
                        (axum::http::StatusCode::OK, result_reply(true))
                    }
                }
            })
        };
        let app = axum::Router::new()
            .route("/assets/{id}", assets)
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

    /// A frame with the owner's parcel cover, so `CanRezObject` answers as
    /// it does for an owner on their own land.
    fn rez_frame(owner: Uuid) -> TerrainFrame {
        let parcels = test_parcel_cover(owner, 1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29));
        let config = Config::parse("[Startup]\nphysics = Jolt\n").unwrap();
        TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            config,
        )
        .unwrap()
    }

    async fn attach_viewer(frame: &TerrainFrame, agent: Uuid) -> Arc<ViewerFeed> {
        let feed = frame.new_feed();
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(AvatarLook {
                first_name: "Rez".into(),
                last_name: "Resident".into(),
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
        frame.attach(agent, link).unwrap().wait().await.unwrap();
        let pose = Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(agent, pose, Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        feed
    }

    /// One `RezObjectRequest` for the test item, the packet's fields as the
    /// circuit passes them.
    fn request() -> RezObjectRequest {
        RezObjectRequest {
            agent: AGENT,
            item_id: ITEM_ID,
            group: Uuid::nil(),
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
        }
    }

    /// The parts of the full updates the feed carries, by part uuid: the
    /// follow-up pass repeats a part with the same state, and the first
    /// block is the rez's own.
    fn rezzed_parts(feed: &ViewerFeed) -> Vec<(Uuid, String, [f32; 3], Uuid, Uuid, Uuid)> {
        let mut found: Vec<(Uuid, String, [f32; 3], Uuid, Uuid, Uuid)> = Vec::new();
        feed.drain_pass(
            false,
            &mut found,
            |_, _| true,
            |batch, update| {
                if let ViewerUpdate::Full { part, .. } = update {
                    let row = (
                        part.uuid,
                        part.name.clone(),
                        part.group_position,
                        part.owner_id,
                        part.group_id,
                        part.from_user_inventory_item_id,
                    );
                    if !batch.iter().any(|seen| seen.0 == row.0) {
                        batch.push(row);
                    }
                }
            },
        );
        found
    }

    /// The whole path over the worker's real HTTP: `GETITEM` answers the
    /// item, the asset service answers the XML, the frame places and adds
    /// the prim, the viewer's feed carries it, and a copyable item is not
    /// deleted while a no-copy one is, over `DELETEITEMS` with the rezzer as
    /// the principal.
    #[tokio::test]
    async fn the_worker_rezzes_the_item_and_deletes_a_consumed_no_copy_one() {
        let (base, services) = mock_services(ItemMode::Copyable).await;
        let (inventory, assets) = mock_clients(&base);
        let frame = rez_frame(AGENT);
        let feed = attach_viewer(&frame, AGENT).await;

        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &Library::root_only("OpenSim Library"),
            true,
            false,
            "Fixture",
        )
        .await;

        let gets = services.bodies("METHOD=GETITEM");
        assert_eq!(gets.len(), 1, "one item read");
        let fields = ferroan_http::parse_query_string(&gets[0]).unwrap();
        assert_eq!(
            fields.get("METHOD"),
            Some(&ferroan_http::Field::Str("GETITEM".to_owned()))
        );
        assert_eq!(
            fields.get("ID"),
            Some(&ferroan_http::Field::Str(ITEM_ID.to_string()))
        );
        assert_eq!(
            fields.get("PRINCIPAL"),
            Some(&ferroan_http::Field::Str(AGENT.to_string()))
        );
        // The raw spelling, pinned against the connector rather than
        // round-tripped through Ferroan's own parser: at Pin10
        // 7dbaf74dd6d4c520d31875b7e37a31fade29323a the connector's
        // GetItem request string is `METHOD=GETITEM&ID={itemID}&PRINCIPAL=
        // {principalID}` (XInventoryServicesConnector.cs 544). The parse
        // above would pass any encoder Ferroan's parser agreed with; these
        // substrings pin the wire form a real XInventory reads.
        assert!(
            gets[0].contains("METHOD=GETITEM"),
            "the pin's method spelling: {}",
            gets[0]
        );
        assert!(
            gets[0].contains(&format!("ID={ITEM_ID}")),
            "the pin's id key and value: {}",
            gets[0]
        );
        assert!(
            gets[0].contains(&format!("PRINCIPAL={AGENT}")),
            "the pin's principal key and value: {}",
            gets[0]
        );
        assert_eq!(
            services.paths(),
            vec!["/xinventory".to_owned(), format!("/assets/{ASSET_ID}")]
        );

        let parts = rezzed_parts(&feed);
        assert_eq!(parts.len(), 1, "the prim reaches the viewer");
        assert_eq!(parts[0].1, "Inv Box", "the item renames the root");
        assert_eq!(parts[0].2, [128.0, 128.0, 25.25], "the geometric ray");
        assert_eq!(parts[0].3, AGENT, "the rezzer owns it");
        assert!(parts[0].4.is_nil(), "a no-group packet groups nothing");
        assert_eq!(parts[0].5, ITEM_ID, "the link back to the item");
        assert!(
            services.bodies("METHOD=DELETEITEMS").is_empty(),
            "a copyable item stays"
        );

        // The no-copy item: consumed, deleted for the rezzer, and the prim
        // still lands.
        *services
            .mode
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = ItemMode::NoCopy;
        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &Library::root_only("OpenSim Library"),
            true,
            false,
            "Fixture",
        )
        .await;

        let deletes = services.bodies("METHOD=DELETEITEMS");
        assert_eq!(deletes.len(), 1, "the consumed item is deleted");
        let fields = ferroan_http::parse_query_string(&deletes[0]).unwrap();
        assert_eq!(
            fields.get("METHOD"),
            Some(&ferroan_http::Field::Str("DELETEITEMS".to_owned()))
        );
        assert_eq!(
            fields.get("PRINCIPAL"),
            Some(&ferroan_http::Field::Str(AGENT.to_string()))
        );
        assert_eq!(
            fields.get("ITEMS"),
            Some(&ferroan_http::Field::List(vec![ITEM_ID.to_string()]))
        );
        // The raw spelling, pinned against the connector rather than
        // round-tripped through Ferroan's own parser: at Pin10
        // 7dbaf74dd6d4c520d31875b7e37a31fade29323a DeleteItems
        // (XInventoryServicesConnector.cs 516-534) sends the dictionary
        // {METHOD, PRINCIPAL, ITEMS as List<string>} through MakeRequest's
        // BuildQueryString call (700), and ServerUtils.BuildQueryString
        // (ServerUtils.cs 355-376) writes each List<string> element as
        // `key[]=value` (365-375). The bracket pair is the wire form a real
        // XInventory parses; the parse above alone would pass any Ferroan
        // encoder that agreed with Ferroan's parser.
        assert!(
            deletes[0].contains("METHOD=DELETEITEMS"),
            "the pin's method spelling: {}",
            deletes[0]
        );
        assert!(
            deletes[0].contains(&format!("PRINCIPAL={AGENT}")),
            "the pin's principal key and value: {}",
            deletes[0]
        );
        assert!(
            deletes[0].contains(&format!("ITEMS[]={ITEM_ID}")),
            "the pin's bracket pair, ServerUtils.cs 365-375: {}",
            deletes[0]
        );
        // The second prim reaches the viewer as its own full block. The drain
        // is destructive, so this pass carries only what arrived since the
        // first: the new prim, and possibly the first prim's rez follow-up
        // repeating it. The new one is the row whose uuid differs.
        let rows = rezzed_parts(&feed);
        assert!(
            rows.iter().any(|row| row.0 != parts[0].0),
            "the second prim does not reach the viewer: {rows:?}"
        );
        let second = rows
            .iter()
            .find(|row| row.0 != parts[0].0)
            .expect("the new prim's row");
        assert_eq!(second.1, "Inv Box", "the second prim takes the item's name");
        assert_eq!(
            second.2,
            [128.0, 128.0, 25.25],
            "the second prim lands on the ray"
        );
        assert_eq!(second.3, AGENT, "the rezzer owns the second prim");
        assert!(second.4.is_nil(), "a no-group packet groups nothing");
        // The link back to the item is set only for a copyable single item
        // (DoPreRezWhenFromItem, 1163–1170): a no-copy item's prim carries
        // the zero id.
        assert!(second.5.is_nil(), "a no-copy item does not link back");
    }

    /// The item the user inventory lacks is the library's: `LibraryService
    /// .GetItem` (910–914) answers it and the rez proceeds over its asset.
    #[tokio::test]
    async fn a_missing_item_falls_to_the_library_which_rezzes_its_own() {
        let (base, services) = mock_services(ItemMode::Missing).await;
        let (inventory, assets) = mock_clients(&base);
        let dir = TempDir::new("ferroan-rez-library");
        std::fs::write(
            dir.path().join("Libraries.xml"),
            r#"<Nini>
  <Section Name="OpenSim Standard Library">
    <Key Name="RootVersion" Value="429"/>
  </Section>
  <Section Name="Objects Library">
    <Key Name="foldersFile" Value="folders.xml"/>
    <Key Name="itemsFile" Value="items.xml"/>
  </Section>
</Nini>"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("folders.xml"),
            r#"<Nini><Section Name="Object Library">
    <Key Name="folderID" Value="00000112-000f-0000-0000-000100bba001"/>
    <Key Name="parentFolderID" Value="00000112-000f-0000-0000-000100bba000"/>
    <Key Name="name" Value="Object Library"/>
    <Key Name="type" Value="6"/>
  </Section></Nini>"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("items.xml"),
            format!(
                r#"<Nini>
  <Section Name="libbox">
    <Key Name="inventoryID" Value="{ITEM_ID}"/>
    <Key Name="assetID" Value="{ASSET_ID}"/>
    <Key Name="folderID" Value="00000112-000f-0000-0000-000100bba001"/>
    <Key Name="name" Value="Lib Box"/>
    <Key Name="description" Value="library box"/>
    <Key Name="inventoryType" Value="6"/>
  </Section>
</Nini>"#
            ),
        )
        .unwrap();
        let library = Library::open(&dir.path().join("Libraries.xml"), "OpenSim Library").unwrap();
        let frame = rez_frame(AGENT);
        let feed = attach_viewer(&frame, AGENT).await;

        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &library,
            true,
            false,
            "Fixture",
        )
        .await;

        // The inventory read happened and answered nothing.
        assert_eq!(services.bodies("METHOD=GETITEM").len(), 1);
        assert!(services.paths().contains(&format!("/assets/{ASSET_ID}")));
        let parts = rezzed_parts(&feed);
        assert_eq!(parts.len(), 1, "the library item rezzes");
        assert_eq!(parts[0].1, "Lib Box", "the library item renames it");
        assert!(
            services.bodies("METHOD=DELETEITEMS").is_empty(),
            "the library item keeps its default copy permission"
        );
    }

    /// A zero asset id is silent and skips the fetch (950); a sale type the
    /// pin's `byte.Parse` refuses rezzes nothing (776); a service that
    /// answers nothing the library also lacks rezzes nothing (913–914); and
    /// an asset the service lacks reaches the frame as missing, which the
    /// plan turns into the agent alert and no prim.
    #[tokio::test]
    async fn the_silent_and_refused_paths_fetch_no_asset_and_rez_nothing() {
        let (base, services) = mock_services(ItemMode::ZeroAsset).await;
        let (inventory, assets) = mock_clients(&base);
        let frame = rez_frame(AGENT);
        let feed = attach_viewer(&frame, AGENT).await;
        let empty = Library::root_only("OpenSim Library");

        // A zero asset: no asset read, no prim, nothing said.
        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &empty,
            true,
            false,
            "Fixture",
        )
        .await;
        assert!(
            services
                .paths()
                .iter()
                .all(|path| !path.starts_with("/assets/")),
            "a zero asset is never fetched"
        );
        assert!(rezzed_parts(&feed).is_empty());

        // A sale type outside the byte range.
        *services
            .mode
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = ItemMode::BadSale;
        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &empty,
            true,
            false,
            "Fixture",
        )
        .await;
        assert!(
            services
                .paths()
                .iter()
                .all(|path| !path.starts_with("/assets/")),
            "a refused item is never fetched"
        );
        assert!(rezzed_parts(&feed).is_empty());

        // Neither inventory nor library has the item.
        *services
            .mode
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = ItemMode::Missing;
        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &empty,
            true,
            false,
            "Fixture",
        )
        .await;
        assert!(rezzed_parts(&feed).is_empty());
        assert!(services.bodies("METHOD=DELETEITEMS").is_empty());

        // The service fails: the connector's caught exception is a null, the
        // empty library answers null, and nothing is rezzed.
        *services
            .mode
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = ItemMode::Fails;
        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &empty,
            true,
            false,
            "Fixture",
        )
        .await;
        assert!(rezzed_parts(&feed).is_empty());
        assert!(services.bodies("METHOD=DELETEITEMS").is_empty());

        // The asset the service lacks reaches the frame as missing: the plan
        // says the agent alert, and no prim lands. The frame test pins the
        // alert's text against the pin's.
        *services
            .mode
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = ItemMode::Copyable;
        *services
            .asset_missing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = true;
        rez_job(
            request(),
            &frame,
            &inventory,
            &assets,
            &empty,
            true,
            false,
            "Fixture",
        )
        .await;
        assert!(rezzed_parts(&feed).is_empty());
        let alerts: Vec<String> = feed
            .take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                ferroan_scene::AvatarPacket::AgentAlert(text) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(
            alerts,
            [format!(
                "Unable to rez: could not find asset {ASSET_ID} for item Inv Box"
            )]
        );
    }
}

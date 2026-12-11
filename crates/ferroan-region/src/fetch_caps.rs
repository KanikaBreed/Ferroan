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
//   Source/OpenSim.Capabilities.Handlers/FetchInventory/FetchInvDescHandler.cs
//   Source/OpenSim.Capabilities.Handlers/FetchInventory/FetchLibDescHandler.cs
//   Source/OpenSim.Capabilities.Handlers/FetchInventory/FetchInventory2Handler.cs
//   Source/OpenSim.Capabilities.Handlers/FetchInventory/FetchLib2Handler.cs
//   Source/OpenSim.Capabilities.Handlers/GetAssets/GetAssetsHandler.cs
//   Source/OpenSim.Framework/InventoryItemBase.cs (ToLLSDxml)
//   Source/OpenSim.Framework/Util.cs (TryParseHttpRange)
//   Source/OpenSim.Framework/ScriptCompileTarget.cs (ForViewer)
//   Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/BunchOfCaps.cs
//   KanikaBreed/OpenSim-Tranquillity @ 40432e0f83d3802434f898a4e28687bd977d5cf5
// The FetchInventory2 and FetchLib2 method check follows
//   Source/OpenSim.Framework.Servers.HttpServer/SimpleOSDMapHandler.cs
//   Source/OpenSim.Region.ClientStack.LindenCaps/FetchInventory2Module.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// The upload cap's money path follows
//   Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/BunchOfCaps.cs
//     (`NewAgentInventoryRequest` 510–514, 543, 546–585 and 634,
//      `UploadCompleteHandler` 688–697 and 1158–1171)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (`AddUploadedInventoryItem` 588–593)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Inventory and asset capabilities. User inventory and asset bytes come from
//! Robust. The library is the in-process Nini tree. Requests past the folder,
//! item, asset and LLSD bounds are refused rather than truncated. Each offered
//! uploader path stays until that upload is posted or its 120 second timer
//! fires, including a path whose bytes are still being stored. Dropping the
//! POST clears that slot. An agent may hold more than one, up to 8, and the
//! region keeps at most 128. A mesh fee keeps its URL; the model POST stores
//! nothing. The name is shortened to 64 characters and the description to
//! 128, which is what the inventory columns keep. The stored asset's
//! description is empty. The capability body stays on the 8 MiB bound.
//!
//! An upload's price is the money module's `UploadCharge` (Q708): 0 on the
//! shipped module, and 0 with no module registered at all, the two null
//! paths the pin takes. A priced upload whose module answers not-covered is
//! refused at the offer (`BunchOfCaps.cs` 570) and again when the bytes
//! arrive (692), and the module's `ApplyUploadCharge` runs after the asset
//! stores and before the inventory item is added
//! (`Scene.Inventory.cs` 591). The mesh fee keeps its zero price: the pin
//! prices a mesh through `MeshModelCost`, which this stub does not compute.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use ferroan_client::{CapAnswer, CapExchange, CapService, UploaderRoutes};
use ferroan_diag::{
    self, INVENTORY_FETCH_FOLDERS, INVENTORY_FETCH_ITEMS, INVENTORY_FETCH_LLSD, Kind,
};
use ferroan_llsd::{Llsd, from_xml, to_xml};
use ferroan_scene::money::{MoneyModule, UploadMoney};
use ferroan_services::{Asset, content_type};
use uuid::Uuid;

use crate::config::RegionConfig;
use crate::inventory::{Collection, InvFolder, InvItem, InventoryClient};
use crate::library::{Library, LibraryItem};
use crate::remote_asset::AssetClient;

const MAX_FOLDERS: usize = 64;
const MAX_ITEM_IDS: usize = 256;
const MAX_LLSD: usize = 2 * 1024 * 1024;
const BAD_LIMIT: usize = 256;
const BAD_TTL: Duration = Duration::from_secs(30);
const UPLOAD_TTL: Duration = Duration::from_secs(120);
/// Waiting uploader paths across every agent. A further offer is refused.
const MAX_PENDING_UPLOADS: usize = 128;
/// Waiting paths one agent may hold. A mesh fee and a texture both stay, and
/// a sound, an animation and a snapshot fit as well. A new mesh fee drops
/// that agent's earlier waiting mesh-fee path. C# does not cap one agent.
/// This stays under [`MAX_PENDING_UPLOADS`].
const MAX_AGENT_UPLOADS: usize = 8;
/// Inventory name column, in UTF-16 code units. A character that would not
/// fit is left out whole.
const MAX_UPLOAD_NAME_UNITS: usize = 64;
/// Inventory description column, in UTF-16 code units.
const MAX_UPLOAD_DESCRIPTION_UNITS: usize = 128;
const LSL_ON_LUAU: u32 = 0x0100_0000;
const FLAGS_FETCH2: u32 = 0xff;
const PERM_ALL: u32 = 0x8e000;
const PERM_EXPORT: u32 = 0x10000;
const PERM_TRANSFER: u32 = 0x2000;
const LLSD_MIME: &str = "application/llsd+xml";
const TEXT: &str = "text/plain";
/// `HttpResponse.DefaultContentType`, sent when a C# handler sets no type.
const HTML_DEFAULT: &str = "text/html;charset=UTF-8";

const QUERY_TYPES: &[(&str, i8)] = &[
    ("texture_id", 0),
    ("sound_id", 1),
    ("callcard_id", 2),
    ("landmark_id", 3),
    ("script_id", 10),
    ("clothing_id", 5),
    ("object_id", 6),
    ("notecard_id", 7),
    ("lsltext_id", 10),
    ("lslbyte_id", 11),
    ("txtr_tga_id", 12),
    ("bodypart_id", 13),
    ("snd_wav_id", 17),
    ("img_tga_id", 18),
    ("jpeg_id", 19),
    ("animatn_id", 20),
    ("gesture_id", 21),
    ("mesh_id", 49),
    ("settings_id", 56),
    ("material_id", 57),
];

struct FolderRequest {
    folder_id: Uuid,
    owner_id: Uuid,
    fetch_folders: bool,
    fetch_items: bool,
}

struct PendingUpload {
    agent_id: Uuid,
    path: String,
    asset_id: Uuid,
    item_id: Uuid,
    name: String,
    description: String,
    folder: Uuid,
    asset_type: i8,
    inv_type: i32,
    next_owner: u32,
    group_mask: u32,
    everyone_mask: u32,
    expires: Instant,
    storing: bool,
    /// The fee request. The later POST answers an error and stores nothing.
    mesh: bool,
    /// The price the offer read from the money module and the POST carries:
    /// the `AssetUploader`'s `m_cost` (`BunchOfCaps.cs` 2412), which the
    /// completion's covered recheck (692) and `ApplyUploadCharge`
    /// (`Scene.Inventory.cs` 591) take. A mesh stub prices 0.
    cost: i32,
}

pub struct FetchCaps {
    inventory: Option<InventoryClient>,
    assets: Option<AssetClient>,
    library: Library,
    bad: Mutex<Vec<(Uuid, Instant)>>,
    upload: Mutex<Vec<PendingUpload>>,
    routes: std::sync::OnceLock<UploaderRoutes>,
    /// Temporary local bakes. `RegionAssetConnector.Get` reads its cache
    /// before the asset service, so a bake fetch never leaves the region.
    local: std::sync::OnceLock<Arc<crate::viewer_bakes::BakeUploads>>,
    /// The region's money module, when `[Economy]` registered one
    /// (`AddRegion`'s guard, `SampleMoneyModule.cs` 132): the upload cap's
    /// `IMoneyModule` (`BunchOfCaps.cs` 510 and 688). `None` is the pin's
    /// null module: the price stays 0 and neither covered check runs.
    money: Option<Arc<dyn UploadMoney>>,
    public_base: String,
}

impl FetchCaps {
    pub fn new(config: &RegionConfig) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build();
        let http = http.ok();
        let library = if !config.library_enabled {
            Library::absent()
        } else {
            match &config.library_file {
                Some(path) => match Library::open(path, &config.library_name) {
                    Ok(library) => library,
                    Err(error) => {
                        eprintln!("ferroan-region: {error}");
                        Library::root_only(&config.library_name)
                    }
                },
                None => Library::root_only(&config.library_name),
            }
        };
        let (inventory, assets) = match http {
            Some(http) => (
                InventoryClient::new(&config.inventory_server_uri, http.clone()),
                AssetClient::new(&config.asset_server_uri, http),
            ),
            None => (None, None),
        };
        // The module the `[Economy]` section registered (Q614): `AddRegion`'s
        // guard (`SampleMoneyModule.cs` 132) registers `IMoneyModule` only
        // when the module is enabled, and `BunchOfCaps` reads the registered
        // module or none (`BunchOfCaps.cs` 510).
        let money: Option<Arc<dyn UploadMoney>> = if config.money.enabled {
            Some(Arc::new(MoneyModule::new(config.money.clone())))
        } else {
            None
        };
        Self {
            inventory,
            assets,
            library,
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money,
            public_base: config.server_uri.trim_end_matches('/').to_owned(),
        }
    }

    /// The in-process library, for the rez worker's `LibraryService.GetItem`
    /// fallback (Q73): `InventoryAccessModule.RezObject` asks the library
    /// when the user inventory has no such item
    /// (`InventoryAccessModule.cs` 908–914 at Pin10).
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// Register uploader paths on the agent that asked for them.
    pub fn bind_uploader_routes(&self, routes: UploaderRoutes) {
        let _ = self.routes.set(routes);
    }

    /// Serve the region's temporary local bakes ahead of the asset service.
    pub fn bind_local_assets(&self, bakes: Arc<crate::viewer_bakes::BakeUploads>) {
        let _ = self.local.set(bakes);
    }

    fn routes(&self) -> UploaderRoutes {
        self.routes.get().cloned().unwrap_or_default()
    }

    pub fn service(self: &Arc<Self>) -> CapService {
        let this = Arc::clone(self);
        Arc::new(move |exchange| {
            let this = Arc::clone(&this);
            Box::pin(async move { this.handle(exchange).await })
        })
    }

    async fn handle(&self, exchange: CapExchange) -> CapAnswer {
        match exchange.name.as_str() {
            "FetchInventoryDescendents2" => self.descendents(&exchange, false).await,
            "FetchLibDescendents2" => self.descendents(&exchange, true).await,
            "FetchInventory2" => self.fetch_items(&exchange, false).await,
            "FetchLib2" => self.fetch_items(&exchange, true).await,
            "GetTexture" | "GetMesh" | "GetMesh2" | "ViewerAsset" => self.asset(&exchange).await,
            "NewFileAgentInventory" => self.upload_offer(&exchange),
            "" => self.upload_complete(&exchange).await,
            _ => CapAnswer::miss(),
        }
    }

    async fn descendents(&self, exchange: &CapExchange, library_only: bool) -> CapAnswer {
        if exchange.method != "POST" {
            return CapAnswer::miss();
        }
        let Ok(body) = from_xml(&exchange.body) else {
            ferroan_diag::log_malformed(&exchange.name, &exchange.body, "body is not llsd xml");
            return llsd_ok(empty_folders());
        };
        let folders = body.get("folders");
        if !folders.is_array() && body.get("folders").is_undef() {
            return llsd_ok(empty_folders());
        }
        if folders.as_array().len() > MAX_FOLDERS {
            let agent = exchange.agent_id.to_string();
            ferroan_diag::hit(&ferroan_diag::Hit {
                id: INVENTORY_FETCH_FOLDERS,
                kind: Kind::Hard,
                configured: MAX_FOLDERS as u64,
                observed: folders.as_array().len() as u64,
                action: ferroan_diag::Action::Refuse,
                route: &exchange.name,
                agent_id: Some(&agent),
            });
            return refused();
        }
        let mut requested = Vec::new();
        let mut bad = Vec::new();
        for folder in folders.as_array() {
            if !folder.is_map() {
                continue;
            }
            let id = folder.get("folder_id").as_uuid();
            if self.is_bad(id) {
                bad.push(id);
                continue;
            }
            requested.push(FolderRequest {
                folder_id: id,
                owner_id: folder.get("owner_id").as_uuid(),
                fetch_folders: folder.get("fetch_folders").as_bool(),
                fetch_items: folder.get("fetch_items").as_bool(),
            });
        }
        if requested.is_empty() {
            return self.finish_folders(Vec::new(), bad);
        }
        if library_only {
            return self.library_descendents(requested, bad, exchange.agent_id);
        }
        self.user_descendents(requested, bad).await
    }

    fn library_descendents(
        &self,
        requested: Vec<FolderRequest>,
        mut bad: Vec<Uuid>,
        agent_id: Uuid,
    ) -> CapAnswer {
        let mut seen = Vec::new();
        let mut collections = Vec::new();
        let mut zero = false;
        for request in requested {
            if request.folder_id.is_nil() {
                if zero {
                    continue;
                }
                zero = true;
                // FetchLibDesc encodes the logged-in agent and the request owner.
                collections.push(folder_llsd(
                    Uuid::nil(),
                    agent_id,
                    request.owner_id,
                    -1,
                    0,
                    Llsd::new_array(),
                    Llsd::new_array(),
                ));
                continue;
            }
            if request.owner_id != self.library.owner() || seen.contains(&request.folder_id) {
                continue;
            }
            seen.push(request.folder_id);
            match self.library.folder(request.folder_id) {
                Some(folder) => {
                    collections.push(library_collection(&self.library, folder, agent_id))
                }
                None => bad.push(request.folder_id),
            }
        }
        self.finish_folders(collections, bad)
    }

    async fn user_descendents(
        &self,
        requested: Vec<FolderRequest>,
        mut bad: Vec<Uuid>,
    ) -> CapAnswer {
        let mut seen_library = Vec::new();
        let mut seen_other = Vec::new();
        let mut library_requests = Vec::new();
        let mut other = Vec::new();
        let mut collections = Vec::new();
        let mut zero = false;
        for request in requested {
            if request.folder_id.is_nil() {
                if zero {
                    continue;
                }
                zero = true;
                collections.push(zero_collection(request.owner_id, 0));
                continue;
            }
            if self.library.is_loaded() && request.owner_id == self.library.owner() {
                if seen_library.contains(&request.folder_id) {
                    continue;
                }
                seen_library.push(request.folder_id);
                library_requests.push(request);
                continue;
            }
            if seen_other.contains(&request.folder_id) {
                continue;
            }
            seen_other.push(request.folder_id);
            other.push(request);
        }
        if !other.is_empty() {
            let owner = other[0].owner_id;
            let ids: Vec<_> = other.iter().map(|request| request.folder_id).collect();
            match self.inventory_folders(owner, &ids).await {
                None => return self.finish_folders(Vec::new(), bad),
                Some(fetched) if fetched.is_empty() => {
                    for request in &other {
                        bad.push(request.folder_id);
                    }
                }
                Some(fetched) => {
                    for (request, contents) in other.iter().zip(fetched) {
                        let Some(mut contents) = contents else {
                            bad.push(request.folder_id);
                            continue;
                        };
                        if contents.folder_id.is_nil() {
                            match self.inventory_folder(owner, request.folder_id).await {
                                Some(folder) => {
                                    contents.folder_id = folder.id;
                                    contents.owner_id = folder.owner;
                                    contents.version = folder.version;
                                }
                                None => {
                                    bad.push(request.folder_id);
                                    continue;
                                }
                            }
                        }
                        if !request.fetch_folders {
                            contents.folders.clear();
                        }
                        if !request.fetch_items {
                            contents.items.clear();
                        }
                        let descendents =
                            i32::try_from(contents.items.len() + contents.folders.len())
                                .unwrap_or(i32::MAX);
                        self.expand_links(owner, &mut contents).await;
                        collections.push(user_collection(contents, descendents));
                    }
                }
            }
        }
        for request in library_requests {
            if let Some(folder) = self.library.folder(request.folder_id) {
                // FetchInvDesc writes the collection owner into both agent and owner.
                collections.push(library_collection(
                    &self.library,
                    folder,
                    self.library.owner(),
                ));
            }
        }
        self.finish_folders(collections, bad)
    }

    async fn inventory_folders(
        &self,
        owner: Uuid,
        ids: &[Uuid],
    ) -> Option<Vec<Option<Collection>>> {
        let Some(client) = &self.inventory else {
            return Some(vec![None; ids.len()]);
        };
        match client.folders_content(owner, ids).await {
            Ok(Some(collections)) => Some(collections),
            Ok(None) => None,
            Err(_) => Some(vec![None; ids.len()]),
        }
    }

    async fn inventory_folder(&self, owner: Uuid, id: Uuid) -> Option<InvFolder> {
        self.inventory
            .as_ref()?
            .folder(owner, id)
            .await
            .ok()
            .flatten()
    }

    async fn expand_links(&self, owner: Uuid, contents: &mut Collection) {
        let links: Vec<Uuid> = contents
            .items
            .iter()
            .filter(|item| item.asset_type == 24)
            .map(|item| item.asset_id)
            .collect();
        if links.is_empty() {
            return;
        }
        let Some(client) = &self.inventory else {
            return;
        };
        let Ok(Some(linked)) = client.items(owner, &links).await else {
            return;
        };
        let mut prefix = Vec::new();
        for item in linked.into_iter().flatten() {
            if item.asset_type != 24 {
                prefix.push(item);
            }
        }
        if !prefix.is_empty() {
            prefix.append(&mut contents.items);
            contents.items = prefix;
        }
    }

    fn finish_folders(&self, collections: Vec<Llsd>, bad: Vec<Uuid>) -> CapAnswer {
        let mut folders = Llsd::new_array();
        for collection in collections {
            folders.push(collection);
        }
        let mut map = Llsd::new_map();
        map.insert("folders", folders);
        if !bad.is_empty() {
            let mut listed = Llsd::new_array();
            for id in bad {
                self.remember_bad(id);
                let mut one = Llsd::new_map();
                one.insert("folder_id", id);
                one.insert("error", "Unknown");
                listed.push(one);
            }
            map.insert("bad_folders", listed);
        }
        llsd_ok(map)
    }

    async fn fetch_items(&self, exchange: &CapExchange, library: bool) -> CapAnswer {
        // `SimpleOSDMapHandler.Handle` answers another method 404 itself and
        // sets no type, so `HttpResponse` sends its default.
        if exchange.method != "POST" {
            return CapAnswer {
                handled: true,
                status: StatusCode::NOT_FOUND,
                content_type: HTML_DEFAULT.to_owned(),
                body: Vec::new(),
                content_range: None,
            };
        }
        if library && (!self.library.is_loaded() || exchange.agent_id.is_nil()) {
            return plain(StatusCode::NOT_FOUND, Vec::new());
        }
        let Ok(body) = from_xml(&exchange.body) else {
            ferroan_diag::log_malformed(&exchange.name, &exchange.body, "body is not llsd xml");
            return refused();
        };
        let items = body.get("items");
        if !items.is_array() {
            return refused();
        }
        if items.as_array().len() > MAX_ITEM_IDS {
            let agent = exchange.agent_id.to_string();
            ferroan_diag::hit(&ferroan_diag::Hit {
                id: INVENTORY_FETCH_ITEMS,
                kind: Kind::Hard,
                configured: MAX_ITEM_IDS as u64,
                observed: items.as_array().len() as u64,
                action: ferroan_diag::Action::Refuse,
                route: &exchange.name,
                agent_id: Some(&agent),
            });
            return refused();
        }
        let mut ids = Vec::new();
        for item in items.as_array() {
            let id = item.get("item_id").as_uuid();
            if !self.is_bad(id) {
                ids.push(id);
            }
        }
        let mask = if library { u32::MAX } else { FLAGS_FETCH2 };
        let shown = if library {
            self.library
                .items_by_id(&ids)
                .unwrap_or_default()
                .into_iter()
                .map(library_as_item)
                .collect()
        } else {
            match self.user_items(exchange.agent_id, &ids).await {
                Some(items) => items.into_iter().flatten().collect(),
                None => Vec::new(),
            }
        };
        let mut array = Llsd::new_array();
        for item in &shown {
            array.push(item_llsd(item, mask));
        }
        let mut map = Llsd::new_map();
        map.insert("agent_id", exchange.agent_id);
        map.insert("items", array);
        llsd_ok(map)
    }

    async fn user_items(&self, agent: Uuid, ids: &[Uuid]) -> Option<Vec<Option<InvItem>>> {
        if ids.is_empty() {
            return Some(Vec::new());
        }
        let client = self.inventory.as_ref()?;
        client.items(agent, ids).await.unwrap_or(None)
    }

    async fn asset(&self, exchange: &CapExchange) -> CapAnswer {
        if !matches!(exchange.method.as_str(), "GET" | "POST") {
            return CapAnswer::miss();
        }
        if exchange.query.is_empty() {
            return plain(StatusCode::BAD_REQUEST, Vec::new());
        }
        let Ok(query) = ferroan_http::parse_query_string(&exchange.query) else {
            return plain(StatusCode::BAD_REQUEST, Vec::new());
        };
        let mut found = None;
        for (key, value) in &query {
            if let Some((_, type_code)) = QUERY_TYPES.iter().find(|(name, _)| name == key) {
                let text = match value {
                    ferroan_http::Field::Str(text) | ferroan_http::Field::Uuid(text) => {
                        text.as_str()
                    }
                    _ => "",
                };
                found = Some((*type_code, text));
                break;
            }
        }
        let Some((type_code, asset_text)) = found else {
            return plain(StatusCode::NOT_FOUND, Vec::new());
        };
        if asset_text.is_empty() {
            return plain(StatusCode::BAD_REQUEST, Vec::new());
        }
        let Ok(asset_id) = Uuid::parse_str(asset_text.trim()) else {
            return plain(StatusCode::BAD_REQUEST, Vec::new());
        };
        // `RegionAssetConnectorModule.Get` answers a cache hit before it asks
        // the asset service, so a local bake needs no remote client.
        let local = self
            .local
            .get()
            .and_then(|bakes| bakes.local_asset(asset_id));
        let (asset_type, data) = match local {
            Some(bake) => (bake.type_code, bake.data),
            None => match &self.assets {
                None => return plain(StatusCode::SERVICE_UNAVAILABLE, Vec::new()),
                Some(client) => match client.get(asset_id).await {
                    Ok(Some(asset)) => (asset.type_code, asset.data),
                    Ok(None) => return plain(StatusCode::NOT_FOUND, Vec::new()),
                    Err(_) => return plain(StatusCode::NOT_FOUND, Vec::new()),
                },
            },
        };
        if data.is_empty() || (type_code == 57 && asset_type == 0) {
            return plain(StatusCode::NOT_FOUND, Vec::new());
        }
        let (status, body, content_range) = slice_range(exchange.range.as_deref(), &data);
        CapAnswer {
            handled: true,
            status,
            content_type: content_type(asset_type).to_owned(),
            body: body.to_vec(),
            content_range,
        }
    }

    fn upload_offer(&self, exchange: &CapExchange) -> CapAnswer {
        if exchange.method != "POST" {
            return CapAnswer::miss();
        }
        let Ok(body) = from_xml(&exchange.body) else {
            return upload_error("Could not parse the upload request");
        };
        let asset_type = body.get("asset_type").as_str();
        let inventory_type = body.get("inventory_type").as_str();
        let mesh_fee = asset_type == "mesh";
        let kind = upload_kind(inventory_type, asset_type);
        let Some((asset_code, inv_code)) = kind else {
            return upload_error("this upload type is not served by this capability");
        };
        // The pin's money block (508–595) runs for these asset types only
        // (479–483); any other type leaves its `cost` at 0 (468) and never
        // consults the module. Ferroan serves no other type past the refusal
        // above, but an empty `asset_type` served through an
        // `inventory_type` is one such request.
        let priced = matches!(
            asset_type,
            "texture" | "animation" | "animatn" | "mesh" | "sound"
        );
        // 510–514: the module the scene registered and its charge; a null
        // module leaves the base cost 0. 518–544: mesh prices through
        // `MeshModelCost`, which this stub does not compute, so a mesh stub
        // prices 0; every other priced type is the base cost.
        let cost = if priced && !mesh_fee {
            match self.money.as_ref() {
                Some(mm) => mm.upload_charge(),
                None => 0,
            }
        } else {
            0
        };
        let path = format!("/{}", Uuid::new_v4());
        let asset_id = Uuid::new_v4();
        let item_id = Uuid::new_v4();
        let pending = PendingUpload {
            agent_id: exchange.agent_id,
            path: path.clone(),
            asset_id,
            item_id,
            name: truncate_utf16(body.get("name").as_str(), MAX_UPLOAD_NAME_UNITS),
            description: truncate_utf16(
                body.get("description").as_str(),
                MAX_UPLOAD_DESCRIPTION_UNITS,
            ),
            folder: body.get("folder_id").as_uuid(),
            asset_type: asset_code,
            inv_type: i32::from(inv_code),
            next_owner: body.get("next_owner_mask").as_i32() as u32,
            group_mask: body.get("group_mask").as_i32() as u32,
            everyone_mask: body.get("everyone_mask").as_i32() as u32,
            expires: Instant::now() + UPLOAD_TTL,
            storing: false,
            mesh: mesh_fee,
            cost,
        };
        let mut slots = self
            .upload
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.drop_expired(&mut slots);
        if slots
            .iter()
            .any(|slot| slot.agent_id == exchange.agent_id && slot.storing)
        {
            return upload_error("Uploader busy processing previous request");
        }
        // 546–585: a priced upload checks the module's covered answer after
        // the busy state (441–467 runs first) and before the uploader path
        // exists (605), so a refusal leaves no slot behind. The pin's
        // test-upload branches inside (550–565) read `ForceFreeTestUpload`
        // and `AllowFreeTestUpload`, both false on the shipped config, and
        // are not ported; with them off the covered check (567–584) is the
        // block's whole behaviour. 573's spelling is the pin's own, and the
        // refusal answers the pin's field set: 576–579's fresh response
        // with the class's default `upload_price` 0.
        if cost > 0
            && let Some(mm) = self.money.as_ref()
            && !mm.upload_covered(exchange.agent_id, cost)
        {
            return upload_error_funds("Insuficient funds");
        }
        if mesh_fee {
            self.drop_waiting_mesh_fees(&mut slots, exchange.agent_id);
        }
        let agent_waiting = slots
            .iter()
            .filter(|slot| slot.agent_id == exchange.agent_id)
            .count();
        if agent_waiting >= MAX_AGENT_UPLOADS {
            let agent = exchange.agent_id.to_string();
            ferroan_diag::hit(&ferroan_diag::Hit {
                id: ferroan_diag::REGION_AGENT_UPLOADS,
                kind: Kind::Hard,
                configured: MAX_AGENT_UPLOADS as u64,
                observed: agent_waiting as u64 + 1,
                action: ferroan_diag::Action::Refuse,
                route: "NewFileAgentInventory",
                agent_id: Some(&agent),
            });
            return upload_error("uploader limit reached for this agent");
        }
        if slots.len() >= MAX_PENDING_UPLOADS {
            let agent = exchange.agent_id.to_string();
            ferroan_diag::hit(&ferroan_diag::Hit {
                id: ferroan_diag::REGION_PENDING_UPLOADS,
                kind: Kind::Hard,
                configured: MAX_PENDING_UPLOADS as u64,
                observed: slots.len() as u64 + 1,
                action: ferroan_diag::Action::Refuse,
                route: "NewFileAgentInventory",
                agent_id: Some(&agent),
            });
            return upload_error("uploader limit reached");
        }
        if !self.routes().grant(exchange.agent_id, &path) {
            return upload_error("uploader path was not registered");
        }
        slots.push(pending);
        drop(slots);
        let mut map = Llsd::new_map();
        map.insert("uploader", format!("{}{path}", self.public_base));
        map.insert("state", "upload");
        // 634: `uploadResponse.upload_price = (int)cost;`
        map.insert("upload_price", cost);
        if mesh_fee {
            map.insert("data", mesh_fee_data());
        }
        llsd_ok(map)
    }

    async fn upload_complete(&self, exchange: &CapExchange) -> CapAnswer {
        if exchange.method != "POST" {
            return CapAnswer::miss();
        }
        let pending = {
            let mut slots = self
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let Some(index) = slots.iter().position(|pending| {
                pending.path == exchange.path && pending.agent_id == exchange.agent_id
            }) else {
                return CapAnswer::miss();
            };
            if slots[index].storing {
                return CapAnswer::miss();
            }
            if slots[index].expires <= Instant::now() {
                let expired = slots.remove(index);
                self.routes().revoke(expired.agent_id, &expired.path);
                return CapAnswer::miss();
            }
            slots[index].storing = true;
            slots[index].expires = Instant::now() + UPLOAD_TTL;
            let pending = clone_pending(&slots[index]);
            // The bytes are in flight. A second POST on this path misses, and a
            // new offer while it stores is busy. Another waiting path stays.
            self.routes().revoke(pending.agent_id, &pending.path);
            pending
        };
        let _storing = StoringUpload {
            caps: self,
            path: pending.path.clone(),
        };
        // 688–697: the completion rechecks the module's covered answer
        // before anything stores, and the path is already consumed, as the
        // pin's uploader removes its handler before it calls the upload
        // handler (2483–2484, then 2497). The recheck runs for every type,
        // priced or not, on the cost the offer carried; 694's spelling is
        // the pin's own, the refusal stores nothing, and it answers the
        // field set 2505–2535 serialises: the class-default ids, the raw
        // request masks and the item id as the error's identifier.
        if let Some(mm) = self.money.as_ref()
            && !mm.upload_covered(pending.agent_id, pending.cost)
        {
            return upload_failed_funds(&pending, "Insufficient funds.");
        }
        if pending.mesh {
            return upload_error("mesh upload is not stored");
        }
        if exchange.body.len() > crate::remote_asset::MAX_ASSET_BODY {
            return upload_failed(&pending, "upload is too large");
        }
        let perms = upload_permissions(
            pending.next_owner,
            pending.group_mask,
            pending.everyone_mask,
        );
        let asset = Asset {
            id: pending.asset_id,
            name: pending.name.clone(),
            description: String::new(),
            type_code: pending.asset_type,
            local: false,
            temporary: false,
            creator_id: exchange.agent_id.to_string(),
            flags: 0,
            data: exchange.body.clone(),
            upload_attempts: 0,
        };
        let stored = match &self.assets {
            Some(client) => client.store(&asset).await.unwrap_or(false),
            None => false,
        };
        if !stored {
            return upload_failed(&pending, "asset store failed");
        }
        let created = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs() as i32)
            .unwrap_or(0);
        let item = InvItem {
            id: pending.item_id,
            asset_id: pending.asset_id,
            folder: pending.folder,
            name: pending.name.clone(),
            description: pending.description.clone(),
            asset_type: i32::from(pending.asset_type),
            inv_type: pending.inv_type,
            current_permissions: perms.0,
            next_permissions: perms.3,
            everyone_permissions: perms.2,
            base_permissions: perms.0,
            group_permissions: perms.1,
            flags: 0,
            creator_id: exchange.agent_id.to_string(),
            creator_data: String::new(),
            owner: exchange.agent_id,
            group_id: Uuid::nil(),
            group_owned: false,
            sale_price: 0,
            sale_type: 0,
            creation_date: created,
        };
        // `AddUploadedInventoryItem` (Scene.Inventory.cs 588–593): the
        // charge is the call that follows the stored bytes and precedes the
        // item add — 591 then 593 — so a module that debits has charged
        // before the add can fail, as the pin's does. The shipped module's
        // `ApplyUploadCharge` (208–210) is empty and moves nothing.
        if let Some(mm) = self.money.as_ref() {
            mm.apply_upload_charge(pending.agent_id, pending.cost, "Asset upload");
        }
        let added = match &self.inventory {
            Some(client) => client.add_item(&item).await.unwrap_or(false),
            None => false,
        };
        if !added {
            return upload_failed(&pending, "inventory item was not created");
        }
        let mut map = Llsd::new_map();
        map.insert("new_asset", pending.asset_id.to_string());
        map.insert("new_inventory_item", pending.item_id);
        map.insert("state", "complete");
        map.insert("new_next_owner_mask", perms.3 as i32);
        map.insert("new_group_mask", perms.1 as i32);
        map.insert("new_everyone_mask", perms.2 as i32);
        llsd_ok(map)
    }

    fn clear_upload(&self, path: &str) {
        let mut slots = self
            .upload
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(index) = slots.iter().position(|pending| pending.path == path) {
            let pending = slots.remove(index);
            self.routes().revoke(pending.agent_id, &pending.path);
        }
    }

    /// A repeated "Calculate weights & fee" leaves one waiting mesh path.
    /// A storing mesh upload stays. A texture, sound or animation stays.
    fn drop_waiting_mesh_fees(&self, slots: &mut Vec<PendingUpload>, agent_id: Uuid) {
        let stale = slots
            .iter()
            .filter(|slot| slot.agent_id == agent_id && slot.mesh && !slot.storing)
            .map(|slot| (slot.agent_id, slot.path.clone()))
            .collect::<Vec<_>>();
        if stale.is_empty() {
            return;
        }
        slots.retain(|slot| !(slot.agent_id == agent_id && slot.mesh && !slot.storing));
        for (agent_id, path) in stale {
            self.routes().revoke(agent_id, &path);
        }
    }

    fn drop_expired(&self, slots: &mut Vec<PendingUpload>) {
        let now = Instant::now();
        let expired = slots
            .iter()
            .filter(|pending| pending.expires <= now)
            .map(|pending| (pending.agent_id, pending.path.clone()))
            .collect::<Vec<_>>();
        slots.retain(|pending| pending.expires > now);
        for (agent_id, path) in expired {
            self.routes().revoke(agent_id, &path);
        }
    }

    fn is_bad(&self, id: Uuid) -> bool {
        let mut cache = self.bad.lock().unwrap_or_else(|poison| poison.into_inner());
        let now = Instant::now();
        cache.retain(|(_, at)| now.duration_since(*at) < BAD_TTL);
        cache.iter().any(|(found, _)| *found == id)
    }

    fn remember_bad(&self, id: Uuid) {
        let mut cache = self.bad.lock().unwrap_or_else(|poison| poison.into_inner());
        let now = Instant::now();
        cache.retain(|(_, at)| now.duration_since(*at) < BAD_TTL);
        if cache.iter().any(|(found, _)| *found == id) {
            return;
        }
        if cache.len() >= BAD_LIMIT {
            cache.remove(0);
        }
        cache.push((id, now));
    }
}

fn clone_pending(pending: &PendingUpload) -> PendingUpload {
    PendingUpload {
        agent_id: pending.agent_id,
        path: pending.path.clone(),
        asset_id: pending.asset_id,
        item_id: pending.item_id,
        name: pending.name.clone(),
        description: pending.description.clone(),
        folder: pending.folder,
        asset_type: pending.asset_type,
        inv_type: pending.inv_type,
        next_owner: pending.next_owner,
        group_mask: pending.group_mask,
        everyone_mask: pending.everyone_mask,
        expires: pending.expires,
        storing: pending.storing,
        mesh: pending.mesh,
        cost: pending.cost,
    }
}

/// Clears a storing slot when the POST finishes or the future is dropped.
struct StoringUpload<'a> {
    caps: &'a FetchCaps,
    path: String,
}

impl Drop for StoringUpload<'_> {
    fn drop(&mut self) {
        self.caps.clear_upload(&self.path);
    }
}

fn upload_kind(inventory_type: &str, asset_type: &str) -> Option<(i8, i8)> {
    // A mesh fee still takes an uploader path. The model POST does not store.
    if asset_type == "mesh" || inventory_type == "mesh" {
        return Some((6, 6));
    }
    if inventory_type == "sound" || asset_type == "sound" && inventory_type.is_empty() {
        return Some((1, 1));
    }
    if inventory_type == "animation"
        || asset_type == "animatn"
        || asset_type == "animation" && inventory_type.is_empty()
    {
        return Some((20, 19));
    }
    if inventory_type == "texture"
        || asset_type == "texture"
        || inventory_type.is_empty() && asset_type.is_empty()
    {
        return Some((0, 0));
    }
    None
}

fn upload_permissions(
    next_owner: u32,
    group_mask: u32,
    everyone_mask: u32,
) -> (u32, u32, u32, u32) {
    let base = PERM_ALL | PERM_EXPORT;
    let group = base & group_mask;
    let everyone = base & everyone_mask;
    let mut next = base & next_owner;
    if next & PERM_ALL == 0 {
        next = PERM_TRANSFER;
    }
    (base, group, everyone, next)
}

fn mesh_fee_data() -> Llsd {
    let mut breakdown = Llsd::new_map();
    breakdown.insert("mesh_streaming", 0);
    breakdown.insert("mesh_physics", 0);
    breakdown.insert("mesh_instance", 0);
    breakdown.insert("texture", 0);
    breakdown.insert("model", 0);
    let mut data = Llsd::new_map();
    data.insert("resource_cost", 0.0);
    data.insert("model_streaming_cost", 0.0);
    data.insert("simulation_cost", 0.0);
    data.insert("physics_cost", 0.0);
    data.insert("upload_price_breakdown", breakdown);
    data
}

fn truncate_utf16(text: &str, units: usize) -> String {
    let mut count = 0;
    let mut end = 0;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if count + width > units {
            break;
        }
        count += width;
        end += ch.len_utf8();
    }
    text[..end].to_string()
}

fn upload_error(message: &str) -> CapAnswer {
    let mut error = Llsd::new_map();
    error.insert("message", message);
    error.insert("identifier", Uuid::nil());
    let mut map = Llsd::new_map();
    map.insert("uploader", "");
    map.insert("state", "error");
    map.insert("error", error);
    llsd_ok(map)
}

fn upload_failed(pending: &PendingUpload, message: &str) -> CapAnswer {
    let mut error = Llsd::new_map();
    error.insert("message", message);
    error.insert("identifier", pending.item_id);
    let mut map = Llsd::new_map();
    map.insert("state", "failed");
    map.insert("new_inventory_item", pending.item_id);
    map.insert("error", error);
    llsd_ok(map)
}

/// 573–579 answer the offer's funds refusal with a fresh
/// `LLSDAssetUploadResponse`: `uploader` "", `state` "error" and the error
/// map (`identifier` UUID.Zero, 574), while `upload_price` keeps the class
/// default 0 — 634 writes the price only to the passing response — and
/// `data` stays null, which `SerializeOSDType` leaves out. The
/// pre-existing `upload_error` callers keep the reduced shape until their
/// alignment row (D191).
fn upload_error_funds(message: &str) -> CapAnswer {
    let mut error = Llsd::new_map();
    error.insert("message", message);
    error.insert("identifier", Uuid::nil());
    let mut map = Llsd::new_map();
    map.insert("uploader", "");
    map.insert("state", "error");
    map.insert("upload_price", 0);
    map.insert("error", error);
    llsd_ok(map)
}

/// 692–695 set `m_error` and return before anything else runs, so
/// `uploaderCaps` serialises the refusal (2505–2535) from the
/// `LLSDAssetUploadComplete` the class defaults and the request left:
/// `new_asset` "" and `new_inventory_item` UUID.Zero — 2511–2512 write the
/// ids only on the success path — `state` "failed", the error map with the
/// message and the item id as its `identifier` (2528–2531), the three
/// request masks the constructor stored (2457–2459) and the early return
/// left unchanged (2505–2507), and `inventory_item_flags` 0. The
/// pre-existing `upload_failed` callers keep the reduced shape until their
/// alignment row (D191).
fn upload_failed_funds(pending: &PendingUpload, message: &str) -> CapAnswer {
    let mut error = Llsd::new_map();
    error.insert("message", message);
    error.insert("identifier", pending.item_id);
    let mut map = Llsd::new_map();
    map.insert("new_asset", "");
    map.insert("new_inventory_item", Uuid::nil());
    map.insert("state", "failed");
    map.insert("error", error);
    map.insert("new_next_owner_mask", pending.next_owner as i32);
    map.insert("new_group_mask", pending.group_mask as i32);
    map.insert("new_everyone_mask", pending.everyone_mask as i32);
    map.insert("inventory_item_flags", 0);
    llsd_ok(map)
}

fn zero_collection(owner: Uuid, version: i32) -> Llsd {
    folder_llsd(
        Uuid::nil(),
        owner,
        owner,
        version,
        0,
        Llsd::new_array(),
        Llsd::new_array(),
    )
}

fn library_collection(
    library: &Library,
    folder: &crate::library::LibraryFolder,
    agent_id: Uuid,
) -> Llsd {
    let categories = library
        .child_folders(folder.id)
        .into_iter()
        .map(|child| {
            category_llsd(
                child.id,
                child.parent_id,
                &child.name,
                child.type_code,
                child.version,
            )
        })
        .collect::<Vec<_>>();
    let items = library
        .child_items(folder.id)
        .into_iter()
        .map(|item| item_llsd(&library_as_item(item), u32::MAX))
        .collect::<Vec<_>>();
    let descendents = i32::try_from(categories.len() + items.len()).unwrap_or(i32::MAX);
    folder_llsd(
        folder.id,
        agent_id,
        library.owner(),
        folder.version,
        descendents,
        array(categories),
        array(items),
    )
}

fn user_collection(contents: Collection, descendents: i32) -> Llsd {
    let categories = contents
        .folders
        .iter()
        .map(|folder| {
            category_llsd(
                folder.id,
                folder.parent_id,
                &folder.name,
                folder.type_code,
                folder.version,
            )
        })
        .collect::<Vec<_>>();
    let items = contents
        .items
        .iter()
        .map(|item| item_llsd(item, u32::MAX))
        .collect::<Vec<_>>();
    folder_llsd(
        contents.folder_id,
        contents.owner_id,
        contents.owner_id,
        contents.version,
        descendents,
        array(categories),
        array(items),
    )
}

fn library_as_item(item: &LibraryItem) -> InvItem {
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

fn folder_llsd(
    folder_id: Uuid,
    agent_id: Uuid,
    owner_id: Uuid,
    version: i32,
    descendents: i32,
    categories: Llsd,
    items: Llsd,
) -> Llsd {
    let mut map = Llsd::new_map();
    map.insert("folder_id", folder_id);
    map.insert("agent_id", agent_id);
    map.insert("owner_id", owner_id);
    map.insert("descendents", descendents);
    map.insert("version", version);
    map.insert("categories", categories);
    map.insert("items", items);
    map
}

fn category_llsd(id: Uuid, parent: Uuid, name: &str, type_code: i32, version: i32) -> Llsd {
    let mut map = Llsd::new_map();
    map.insert("category_id", id);
    map.insert("parent_id", parent);
    map.insert("name", name);
    map.insert("type_default", type_code);
    map.insert("version", version);
    map
}

fn item_llsd(item: &InvItem, flags_mask: u32) -> Llsd {
    let mut permissions = Llsd::new_map();
    permissions.insert("creator_id", creator_uuid(&item.creator_id));
    permissions.insert("owner_id", item.owner);
    permissions.insert("group_id", item.group_id);
    permissions.insert("base_mask", item.current_permissions as i32);
    permissions.insert("owner_mask", item.current_permissions as i32);
    permissions.insert("group_mask", item.group_permissions as i32);
    permissions.insert("everyone_mask", item.everyone_permissions as i32);
    permissions.insert("next_owner_mask", item.next_permissions as i32);
    permissions.insert("is_owner_group", item.group_owned);
    let mut sale = Llsd::new_map();
    sale.insert("sale_price", item.sale_price);
    sale.insert("sale_type", item.sale_type);
    let mut map = Llsd::new_map();
    map.insert("parent_id", item.folder);
    map.insert("asset_id", item.asset_id);
    map.insert("item_id", item.id);
    map.insert("permissions", permissions);
    map.insert("type", item.asset_type);
    map.insert("inv_type", item.inv_type);
    map.insert("flags", viewer_flags(item.flags, flags_mask));
    map.insert("sale_info", sale);
    map.insert("name", item.name.as_str());
    map.insert("desc", item.description.as_str());
    map.insert("created_at", item.creation_date);
    map
}

fn creator_uuid(text: &str) -> Uuid {
    Uuid::parse_str(text.trim()).unwrap_or(Uuid::nil())
}

fn viewer_flags(flags: u32, mask: u32) -> i32 {
    (flags & mask & !LSL_ON_LUAU) as i32
}

fn array(values: Vec<Llsd>) -> Llsd {
    let mut array = Llsd::new_array();
    for value in values {
        array.push(value);
    }
    array
}

fn empty_folders() -> Llsd {
    let mut map = Llsd::new_map();
    map.insert("folders", Llsd::new_array());
    map
}

fn llsd_ok(body: Llsd) -> CapAnswer {
    let bytes = to_xml(&body);
    if bytes.len() > MAX_LLSD {
        ferroan_diag::refuse(
            INVENTORY_FETCH_LLSD,
            Kind::Hard,
            MAX_LLSD as u64,
            bytes.len() as u64,
            "inventory",
        );
        return refused();
    }
    CapAnswer {
        handled: true,
        status: StatusCode::OK,
        content_type: LLSD_MIME.to_owned(),
        body: bytes,
        content_range: None,
    }
}

fn refused() -> CapAnswer {
    plain(StatusCode::BAD_REQUEST, Vec::new())
}

fn plain(status: StatusCode, body: Vec<u8>) -> CapAnswer {
    CapAnswer {
        handled: true,
        status,
        content_type: TEXT.to_owned(),
        body,
        content_range: None,
    }
}

/// `TryParseHttpRange`, then the full-body and 206 rules in `GetAssetsHandler`.
pub(crate) fn slice_range<'a>(
    header: Option<&str>,
    data: &'a [u8],
) -> (StatusCode, &'a [u8], Option<String>) {
    let Some((mut start, mut end)) = parse_range(header) else {
        return (StatusCode::OK, data, None);
    };
    let len = data.len();
    let Ok(start_at) = usize::try_from(start) else {
        return (StatusCode::OK, data, None);
    };
    if start_at >= len {
        return (StatusCode::OK, data, None);
    }
    if end == -1 {
        end = len.saturating_sub(1) as i32;
    } else {
        end = end.clamp(0, len.saturating_sub(1) as i32);
    }
    start = start.clamp(0, end);
    let from = start as usize;
    let to = end as usize;
    (
        StatusCode::PARTIAL_CONTENT,
        &data[from..=to],
        Some(format!("bytes {from}-{to}/{len}")),
    )
}

fn parse_range(header: Option<&str>) -> Option<(i32, i32)> {
    let header = header?;
    if header.trim().is_empty() {
        return None;
    }
    let header = header.trim();
    let rest = header.strip_prefix("bytes=")?;
    let (raw_start, raw_end) = rest.split_once('-')?;
    if rest.split('-').nth(2).is_some() {
        return None;
    }
    let start = if raw_start.trim().is_empty() {
        0
    } else {
        raw_start.trim().parse::<i32>().ok()?
    };
    if start < 0 {
        return None;
    }
    let raw_end = raw_end.trim();
    if raw_end.is_empty() {
        return Some((start, -1));
    }
    let end = raw_end.parse::<i32>().ok()?;
    if end > 0 { Some((start, end)) } else { None }
}

/// Serialises the two tests that share the process-global
/// `region.agent-uploads` counter: `tests::one_agent_cannot_fill_every_upload_path`
/// asserts its own refusal is that counter's exact delta, while `caps_fuzz`'s
/// corpus offers, fresh offers and refused pairs raise the same counter by
/// design (a full agent is covered refusal coverage). Cargo runs one binary's
/// tests on parallel threads, and a process-global counter is only sound for
/// a delta assertion while no concurrent test raises the same id — without
/// this lock a fuzz refusal landing in the delta window fails the assertion
/// (seen once in this branch's `cargo xtask check`: left 6, right 5).
#[cfg(test)]
static AGENT_UPLOAD_PROOF: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    /// `RegionAssetConnector.Get` reads the region cache first, so a bake
    /// `BakedTextureUploader.process` cached is served without the asset
    /// service. An id the cache lacks still goes to the service.
    #[tokio::test]
    async fn a_local_bake_is_served_ahead_of_the_asset_service() {
        let caps = FetchCaps {
            inventory: None,
            assets: AssetClient::new("http://127.0.0.1:9", reqwest::Client::new()),
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: "http://127.0.0.1:9".into(),
        };
        let bakes = Arc::new(crate::viewer_bakes::BakeUploads::new());
        let id = Uuid::from_u128(0xba4e);
        bakes.remember(crate::viewer_bakes::LocalAsset {
            id,
            name: "Baked Texture".to_owned(),
            type_code: 0,
            creator: Uuid::from_u128(1).to_string(),
            temporary: true,
            local: true,
            flags: 0,
            data: b"bake-body".to_vec(),
        });
        caps.bind_local_assets(bakes);
        let ask = |query: String, range: Option<&str>| CapExchange {
            name: "GetTexture".to_owned(),
            path: "/texture".to_owned(),
            method: "GET".to_owned(),
            query,
            range: range.map(str::to_owned),
            body: Vec::new(),
            agent_id: Uuid::from_u128(1),
            peer: None,
        };
        let whole = caps.asset(&ask(format!("texture_id={id}"), None)).await;
        assert_eq!(whole.status, StatusCode::OK);
        assert_eq!(whole.body, b"bake-body");
        assert_eq!(whole.content_type, "image/x-j2c");
        let part = caps
            .asset(&ask(format!("texture_id={id}"), Some("bytes=0-3")))
            .await;
        assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.body, b"bake");
        let material = caps.asset(&ask(format!("material_id={id}"), None)).await;
        assert_eq!(material.status, StatusCode::NOT_FOUND);
        let other = caps
            .asset(&ask(format!("texture_id={}", Uuid::from_u128(7)), None))
            .await;
        assert_eq!(other.status, StatusCode::NOT_FOUND);
    }

    /// With no remote asset URI the local bakes still answer. Only a miss
    /// needs the asset service, and with none it is 503.
    #[tokio::test]
    async fn a_local_bake_needs_no_asset_service() {
        let caps = FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: "http://127.0.0.1:9".into(),
        };
        let bakes = Arc::new(crate::viewer_bakes::BakeUploads::new());
        let id = Uuid::from_u128(0xba4e);
        bakes.remember(crate::viewer_bakes::LocalAsset {
            id,
            name: "Baked Texture".to_owned(),
            type_code: 0,
            creator: Uuid::from_u128(1).to_string(),
            temporary: true,
            local: true,
            flags: 0,
            data: b"bake-body".to_vec(),
        });
        caps.bind_local_assets(bakes);
        let ask = |query: String| CapExchange {
            name: "GetTexture".to_owned(),
            path: "/texture".to_owned(),
            method: "GET".to_owned(),
            query,
            range: None,
            body: Vec::new(),
            agent_id: Uuid::from_u128(1),
            peer: None,
        };
        let hit = caps.asset(&ask(format!("texture_id={id}"))).await;
        assert_eq!(hit.status, StatusCode::OK);
        assert_eq!(hit.body, b"bake-body");
        assert_eq!(hit.content_type, "image/x-j2c");
        let miss = caps
            .asset(&ask(format!("texture_id={}", Uuid::from_u128(7))))
            .await;
        assert_eq!(miss.status, StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn ranges_follow_the_asset_handler() {
        let data = b"abcdefghijklmnopqrstuvwxyz";
        assert_eq!(slice_range(None, data).0, StatusCode::OK);
        assert_eq!(slice_range(Some("bytes=0-0"), data).0, StatusCode::OK);
        assert_eq!(slice_range(Some("bytes=0-0"), data).1.len(), data.len());
        let (status, body, range) = slice_range(Some("bytes=1-3"), data);
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(body, b"bcd");
        assert_eq!(range.as_deref(), Some("bytes 1-3/26"));
        let (status, body, range) = slice_range(Some("bytes=24-"), data);
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(body, b"yz");
        assert_eq!(range.as_deref(), Some("bytes 24-25/26"));
        let (status, body, range) = slice_range(Some("bytes=40-50"), data);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.len(), data.len());
        assert!(range.is_none());
    }

    #[test]
    fn texture_upload_permissions_keep_the_viewers_next_owner_mask() {
        let (base, group, everyone, next) = upload_permissions(0x0008_e000, 0, 0);
        assert_eq!(base, 0x9e000);
        assert_eq!(group, 0);
        assert_eq!(everyone, 0);
        assert_eq!(next, 0x8e000);
    }

    #[tokio::test]
    async fn a_library_folder_fetch_uses_the_root_version_and_owner() {
        let dir = ferroan_testkit::TempDir::new("ferroan-fetch");
        std::fs::write(
            dir.path().join("Libraries.xml"),
            r#"<Nini>
              <Section Name="root"><Key Name="RootVersion" Value="429"/></Section>
              <Section Name="textures">
                <Key Name="foldersFile" Value="folders.xml"/>
                <Key Name="itemsFile" Value="items.xml"/>
              </Section>
            </Nini>"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("folders.xml"),
            r#"<Nini><Section Name="Texture Library">
              <Key Name="folderID" Value="00000112-000f-0000-0000-000100bba001"/>
              <Key Name="parentFolderID" Value="00000112-000f-0000-0000-000100bba000"/>
              <Key Name="name" Value="Texture Library"/>
              <Key Name="type" Value="0"/>
            </Section></Nini>"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("items.xml"),
            r#"<Nini><Section Name="item">
              <Key Name="inventoryID" Value="00000000-0000-2222-4444-100000001000"/>
              <Key Name="assetID" Value="00000000-0000-2222-3333-100000001000"/>
              <Key Name="folderID" Value="00000112-000f-0000-0000-000100bba001"/>
              <Key Name="name" Value="4-tile2"/>
              <Key Name="description" Value="4-tile2 texture"/>
              <Key Name="assetType" Value="0"/>
              <Key Name="inventoryType" Value="0"/>
            </Section></Nini>"#,
        )
        .unwrap();
        let library = Library::open(&dir.path().join("Libraries.xml"), "OpenSim Library").unwrap();
        let caps = FetchCaps {
            inventory: None,
            assets: None,
            library,
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: "http://127.0.0.1:9".into(),
        };
        let root = Uuid::parse_str("00000112-000f-0000-0000-000100bba000").unwrap();
        let owner = Uuid::parse_str("11111111-1111-0000-0000-000100bba000").unwrap();
        let agent = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
        let mut one = Llsd::new_map();
        one.insert("folder_id", root);
        one.insert("owner_id", owner);
        one.insert("fetch_folders", true);
        one.insert("fetch_items", true);
        let mut folders = Llsd::new_array();
        folders.push(one);
        let mut request = Llsd::new_map();
        request.insert("folders", folders);
        let answer = caps
            .descendents(
                &CapExchange {
                    name: "FetchLibDescendents2".into(),
                    path: "/x".into(),
                    method: "POST".into(),
                    query: String::new(),
                    range: None,
                    body: to_xml(&request),
                    agent_id: agent,
                    peer: None,
                },
                true,
            )
            .await;
        let parsed = from_xml(&answer.body).unwrap();
        let folder = parsed.get("folders").at(0);
        assert_eq!(folder.get("version").as_i32(), 429);
        assert_eq!(folder.get("agent_id").as_uuid(), agent);
        assert_eq!(folder.get("owner_id").as_uuid(), owner);
        assert_eq!(folder.get("categories").as_array().len(), 1);
        assert_eq!(
            folder.get("categories").at(0).get("name").as_str(),
            "Texture Library"
        );
    }

    fn agent_upload_refuses() -> u64 {
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| {
                let rest = line.strip_prefix(
                    "ferroan_limit_hits_total{limit=\"region.agent-uploads\",action=\"refuse\"} ",
                )?;
                rest.trim().parse().ok()
            })
            .unwrap_or(0)
    }

    fn offer_body(name: &str) -> Vec<u8> {
        offer_fields(name, "synthetic")
    }

    fn offer_fields(name: &str, description: &str) -> Vec<u8> {
        let mut map = Llsd::new_map();
        map.insert("asset_type", "texture");
        map.insert("inventory_type", "texture");
        map.insert("name", name);
        map.insert("description", description);
        map.insert("folder_id", Uuid::nil());
        map.insert("next_owner_mask", 0);
        map.insert("group_mask", 0);
        map.insert("everyone_mask", 0);
        to_xml(&map)
    }

    /// `offer_fields` with explicit request masks: the completion's funds
    /// refusal echoes the request's raw masks (`BunchOfCaps.cs` 2457–2459,
    /// 2505–2507), and zero masks cannot tell that echo from the class
    /// defaults or from the processed permissions the success path answers.
    fn offer_body_with_masks(name: &str, next_owner: i32, group: i32, everyone: i32) -> Vec<u8> {
        let mut map = Llsd::new_map();
        map.insert("asset_type", "texture");
        map.insert("inventory_type", "texture");
        map.insert("name", name);
        map.insert("description", "synthetic");
        map.insert("folder_id", Uuid::nil());
        map.insert("next_owner_mask", next_owner);
        map.insert("group_mask", group);
        map.insert("everyone_mask", everyone);
        to_xml(&map)
    }

    /// The completion's funds refusal: the eight fields
    /// `LLSDAssetUploadComplete` declares, every one of them — `SerializeOSDType`
    /// writes every non-null public field. The ids are the class defaults
    /// (2511–2512 write them only on the success path), the error carries
    /// the message and the item id as its identifier (2528–2531), the three
    /// masks are the raw request values, and `inventory_item_flags` is 0.
    fn assert_funds_failed(map: &Llsd, item_id: Uuid, next_owner: i32, group: i32, everyone: i32) {
        for key in [
            "new_asset",
            "new_inventory_item",
            "state",
            "error",
            "new_next_owner_mask",
            "new_group_mask",
            "new_everyone_mask",
            "inventory_item_flags",
        ] {
            assert!(map.has(key), "the refusal is missing {key}");
        }
        assert_eq!(map.len(), 8);
        assert_eq!(map.get("new_asset").as_str(), "");
        assert_eq!(map.get("new_inventory_item").as_uuid(), Uuid::nil());
        assert_eq!(map.get("state").as_str(), "failed");
        assert_eq!(
            map.get("error").get("message").as_str(),
            "Insufficient funds."
        );
        assert_eq!(map.get("error").get("identifier").as_uuid(), item_id);
        assert_eq!(map.get("error").len(), 2);
        assert_eq!(map.get("new_next_owner_mask").as_i32(), next_owner);
        assert_eq!(map.get("new_group_mask").as_i32(), group);
        assert_eq!(map.get("new_everyone_mask").as_i32(), everyone);
        assert_eq!(map.get("inventory_item_flags").as_i32(), 0);
    }

    fn offer_harness(agent: Uuid, seed: &str) -> Arc<FetchCaps> {
        offer_harness_with(agent, seed, None)
    }

    /// `offer_harness` over a money module: `None` is the pin's null module
    /// (no module registered), `Some` the registered one (Q708).
    fn offer_harness_with(
        agent: Uuid,
        seed: &str,
        money: Option<Arc<dyn UploadMoney>>,
    ) -> Arc<FetchCaps> {
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money,
            public_base: "http://127.0.0.1:9".into(),
        });
        let registry = ferroan_client::CapsRegistry::new("http://127.0.0.1:9/").unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        registry.register_agent(seed, agent).unwrap();
        caps
    }

    /// A money module the test drives: the charge and the covered answer it
    /// gives, and every call the upload cap makes through it, recorded with
    /// its arguments (Q708) — `price` for the charge read, `covered <agent>
    /// <amount>` for each covered check and `charge <agent> <amount> <text>`
    /// for the applied charge.
    struct UploadDouble {
        charge: i32,
        covered: Arc<std::sync::atomic::AtomicBool>,
        calls: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl UploadMoney for UploadDouble {
        fn upload_charge(&self) -> i32 {
            self.calls.lock().unwrap().push("price".to_owned());
            self.charge
        }

        fn upload_covered(&self, agent: Uuid, amount: i32) -> bool {
            self.calls
                .lock()
                .unwrap()
                .push(format!("covered {agent} {amount}"));
            self.covered.load(std::sync::atomic::Ordering::Relaxed)
        }

        fn apply_upload_charge(&self, agent: Uuid, amount: i32, text: &str) {
            self.calls
                .lock()
                .unwrap()
                .push(format!("charge {agent} {amount} {text}"));
        }
    }

    /// `FetchInventory2` is a `SimpleOSDMapHandler("POST")` that stays
    /// registered, so another method is its own 404, whatever the type. `/`
    /// is dispatched before any handler and answers an empty body 404. A
    /// used uploader has no handler left: octet-stream is 200 there.
    #[tokio::test]
    async fn a_registered_cap_and_the_root_keep_their_404_on_the_listener() {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: base.clone(),
        });
        let mut grants = ferroan_client::CapGrantSet::default();
        grants.grant("FetchInventory2", ferroan_client::CapTarget::Local);
        let registry = ferroan_client::CapsRegistry::with_grants(
            &format!("{base}/"),
            grants,
            Some(caps.service()),
        )
        .unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let seed = "/CAPS/000000000000000000000000000000410000/";
        registry
            .register_agent(seed, Uuid::from_u128(0x41))
            .unwrap();
        let app = registry.router();
        let serving = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::new();
        let (status, bytes) = post_bytes_type(
            &http,
            &format!("{base}{seed}"),
            "application/llsd+xml",
            &to_xml(&{
                let mut names = Llsd::new_array();
                names.push("FetchInventory2");
                names
            }),
        )
        .await;
        assert_eq!(status, 200);
        let fetch = from_xml(&bytes)
            .unwrap()
            .get("FetchInventory2")
            .as_str()
            .to_owned();
        assert!(fetch.starts_with(&base), "{fetch}");
        for content_type in [
            "application/octet-stream",
            "text/xml",
            "application/llsd+xml",
        ] {
            let response = http
                .get(&fetch)
                .header("content-type", content_type)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), 404, "{content_type}");
            assert_eq!(
                response.headers().get("content-type").unwrap(),
                HTML_DEFAULT,
                "{content_type}"
            );
            assert!(response.bytes().await.unwrap().is_empty(), "{content_type}");
        }
        for content_type in [
            "application/octet-stream",
            "text/xml",
            "application/llsd+xml",
        ] {
            assert_eq!(
                post_bytes_type(&http, &format!("{base}/"), content_type, b"").await,
                (404, Vec::new()),
                "{content_type}"
            );
        }
        let used = format!("{base}/{}", Uuid::new_v4());
        assert_eq!(post_bytes(&http, &used, b"").await, (200, Vec::new()));
        serving.abort();
    }

    fn mesh_fee_body(name: &str) -> Vec<u8> {
        let mut map = Llsd::new_map();
        map.insert("asset_type", "mesh");
        map.insert("inventory_type", "object");
        map.insert("name", name);
        map.insert("description", "synthetic model");
        map.insert("folder_id", Uuid::nil());
        map.insert("next_owner_mask", 0);
        map.insert("group_mask", 0);
        map.insert("everyone_mask", 0);
        to_xml(&map)
    }

    /// A worn-mesh fee carries `asset_resources`. The stand-in is long enough
    /// that the XML is past 64 KiB, which is what the fee request looks like.
    fn mesh_fee_over_64_kib() -> Vec<u8> {
        let mut resources = Llsd::new_map();
        resources.insert("mesh_list", "m".repeat(70 * 1024));
        let mut map = Llsd::new_map();
        map.insert("asset_type", "mesh");
        map.insert("inventory_type", "object");
        map.insert("name", "worn");
        map.insert("description", "synthetic model");
        map.insert("folder_id", Uuid::nil());
        map.insert("next_owner_mask", 0);
        map.insert("group_mask", 0);
        map.insert("everyone_mask", 0);
        map.insert("asset_resources", resources);
        let body = to_xml(&map);
        assert!(body.len() > 64 * 1024, "mesh fee is {} bytes", body.len());
        body
    }

    fn exchange(agent: Uuid, name: &str, path: &str, body: Vec<u8>) -> CapExchange {
        CapExchange {
            name: name.to_owned(),
            path: path.to_owned(),
            method: "POST".to_owned(),
            query: String::new(),
            range: None,
            body,
            agent_id: agent,
            peer: None,
        }
    }

    /// The offer prices the upload from the module's `UploadCharge`
    /// (`BunchOfCaps.cs` 510–514, 543, 634), and only for the asset types
    /// the pin's money block runs over (479–483): a mesh keeps the stub's
    /// zero price, and an unpriced type never consults the module. The null
    /// module and the shipped module both price 0.
    #[test]
    fn an_offer_prices_the_upload_from_the_money_module() {
        let agent = Uuid::from_u128(0x708);
        let calls = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let covered = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let money: Arc<dyn UploadMoney> = Arc::new(UploadDouble {
            charge: 7,
            covered: Arc::clone(&covered),
            calls: Arc::clone(&calls),
        });
        let caps = offer_harness_with(agent, "/CAPS/00000007080000/", Some(money));
        let priced = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("priced"),
        ));
        let map = from_xml(&priced.body).unwrap();
        assert_eq!(map.get("state").as_str(), "upload");
        assert_eq!(map.get("upload_price").as_i32(), 7);

        // 479–483: the money block runs for these asset types only. An
        // empty `asset_type` served through an `inventory_type` leaves the
        // pin's cost at 0.
        let mut unpriced_request = Llsd::new_map();
        unpriced_request.insert("asset_type", "");
        unpriced_request.insert("inventory_type", "texture");
        unpriced_request.insert("name", "unpriced");
        let unpriced = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            to_xml(&unpriced_request),
        ));
        assert_eq!(
            from_xml(&unpriced.body)
                .unwrap()
                .get("upload_price")
                .as_i32(),
            0
        );

        // The mesh keeps the stub's zero price and zero breakdown: the pin
        // prices a mesh through `MeshModelCost` (519–541), which this stub
        // does not compute.
        let mesh = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            mesh_fee_body("model"),
        ));
        let mesh_map = from_xml(&mesh.body).unwrap();
        assert_eq!(mesh_map.get("upload_price").as_i32(), 0);
        assert!(mesh_map.get("data").as_map().is_some());

        // The null module prices 0: `baseCost` stays 0 with no module
        // (512–514), as the shipped module's `UploadCharge` does.
        let none = offer_harness_with(agent, "/CAPS/00000070800000/", None);
        let null_module = none.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("null-module"),
        ));
        assert_eq!(
            from_xml(&null_module.body)
                .unwrap()
                .get("upload_price")
                .as_i32(),
            0
        );
        let shipped = offer_harness_with(
            agent,
            "/CAPS/00000708000000/",
            Some(Arc::new(MoneyModule::default())),
        );
        let shipped_offer = shipped.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("shipped"),
        ));
        assert_eq!(
            from_xml(&shipped_offer.body)
                .unwrap()
                .get("upload_price")
                .as_i32(),
            0
        );
        // Only the priced offer touches the module at all, and the covered
        // check carries the requesting agent with the priced cost (570
        // `client.AgentId`, `(int)cost`); the unpriced, mesh and null-module
        // offers add no entry, and no charge is applied.
        assert_eq!(
            *calls.lock().unwrap(),
            vec!["price".to_owned(), format!("covered {agent} 7"),],
            "the offer records the charge read and the covered check, and no charge call"
        );
    }

    /// 546–585: a priced upload the module does not cover is refused at the
    /// offer in the pin's own spelling (573), and the refusal leaves no slot
    /// behind — the slot list is empty right after it, asserted directly;
    /// the same offer passes once the module covers it. An unpriced upload
    /// and a zero-charge upload never reach the check.
    #[test]
    fn an_uncovered_upload_is_refused_at_the_offer() {
        let agent = Uuid::from_u128(0x709);
        let calls = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let covered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let double = Arc::new(UploadDouble {
            charge: 7,
            covered: Arc::clone(&covered),
            calls: Arc::clone(&calls),
        });
        let caps = offer_harness_with(agent, "/CAPS/00000007090000/", Some(double));
        let refused = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("poor"),
        ));
        let map = from_xml(&refused.body).unwrap();
        // 573–579 answer the refusal with a fresh `LLSDAssetUploadResponse`:
        // `uploader` "", `state` "error" and the error map with the spelling
        // and UUID.Zero — and `upload_price` keeps the class default 0, 634
        // having written the price only to the passing response. `data` stays
        // null, which `SerializeOSDType` leaves out, so the refusal carries
        // exactly these four fields.
        assert_eq!(map.get("state").as_str(), "error");
        assert_eq!(map.get("uploader").as_str(), "");
        assert_eq!(map.get("upload_price").as_i32(), 0);
        assert_eq!(
            map.get("error").get("message").as_str(),
            "Insuficient funds"
        );
        assert_eq!(map.get("error").get("identifier").as_uuid(), Uuid::nil());
        for key in ["uploader", "state", "upload_price", "error"] {
            assert!(map.has(key), "the refusal is missing {key}");
        }
        assert!(!map.has("data"));
        assert_eq!(map.len(), 4);
        assert_eq!(map.get("error").len(), 2);

        // The refusal leaves no slot behind, asserted directly: the pin's
        // covered check runs before the uploader path exists (605) and the
        // refusal returns before the slot push the same way. The offers
        // below cannot carry the claim — the busy gate tolerates existing
        // non-storing slots and the agent limit is 8 — so the list is
        // checked here, the way the completion test checks the passed
        // offer's single slot.
        {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            assert!(slots.is_empty(), "the refused offer left a slot behind");
        }
        // The same offer passes once the module covers it.
        covered.store(true, std::sync::atomic::Ordering::Relaxed);
        let passed = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("poor-again"),
        ));
        assert_eq!(
            from_xml(&passed.body).unwrap().get("state").as_str(),
            "upload"
        );

        // An unpriced upload never reaches the check: covered false, the
        // empty `asset_type` still offers.
        covered.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut unpriced_request = Llsd::new_map();
        unpriced_request.insert("asset_type", "");
        unpriced_request.insert("inventory_type", "texture");
        unpriced_request.insert("name", "unpriced");
        let unpriced = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            to_xml(&unpriced_request),
        ));
        assert_eq!(
            from_xml(&unpriced.body).unwrap().get("state").as_str(),
            "upload"
        );

        // Each priced offer — refused or passed — read the charge and ran
        // the covered check with the requesting agent and the priced cost
        // (570 `client.AgentId`, `(int)cost`); the unpriced offer added
        // nothing.
        assert_eq!(
            *calls.lock().unwrap(),
            vec![
                "price".to_owned(),
                format!("covered {agent} 7"),
                "price".to_owned(),
                format!("covered {agent} 7"),
            ],
            "the refused and passed offers both check the agent against the priced cost"
        );

        // A zero charge never reaches the check either: 546 gates on
        // `cost > 0`. Its own recording proves the price was read and the
        // covered check never ran.
        let free_agent = Uuid::from_u128(0x710);
        let free_calls = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let free = UploadDouble {
            charge: 0,
            covered: Arc::clone(&covered),
            calls: Arc::clone(&free_calls),
        };
        let free_caps =
            offer_harness_with(free_agent, "/CAPS/00000007100000/", Some(Arc::new(free)));
        let offered = free_caps.upload_offer(&exchange(
            free_agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("free"),
        ));
        let map = from_xml(&offered.body).unwrap();
        assert_eq!(map.get("state").as_str(), "upload");
        assert_eq!(map.get("upload_price").as_i32(), 0);
        assert_eq!(
            *free_calls.lock().unwrap(),
            vec!["price".to_owned()],
            "the zero-charge offer reads the price but never reaches the covered check"
        );
    }

    /// 688–697: the completion rechecks the module's covered answer on the
    /// cost the offer carried, before anything stores, in the pin's own
    /// spelling (694) and field set (2505–2535). The recheck runs for every
    /// type: a mesh POST whose module does not cover is a funds refusal, not
    /// the stub's refusal.
    #[tokio::test]
    async fn the_completion_rechecks_covered_before_storing() {
        let agent = Uuid::from_u128(0x70b);
        let calls = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let covered = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let double = Arc::new(UploadDouble {
            charge: 7,
            covered: Arc::clone(&covered),
            calls: Arc::clone(&calls),
        });
        // No asset or inventory client: a refusal before the store answers
        // with the funds message, and a store attempt would answer with
        // "asset store failed" instead.
        let caps = offer_harness_with(agent, "/CAPS/000000070b0000/", Some(double));
        // The request masks are values outside the permission bits: the
        // refusal must echo the raw request masks (2457–2459, 2505–2507),
        // which tells it apart from the class defaults 0 and from the
        // processed permissions the success path answers.
        let offer = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body_with_masks("priced", 0x0101, 0x0202, 0x0404),
        ));
        assert_eq!(
            from_xml(&offer.body).unwrap().get("upload_price").as_i32(),
            7
        );
        let (path, item_id) = {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            assert_eq!(slots.len(), 1);
            (slots[0].path.clone(), slots[0].item_id)
        };
        covered.store(false, std::sync::atomic::Ordering::Relaxed);
        let refused = caps
            .upload_complete(&exchange(agent, "", &path, b"priced".to_vec()))
            .await;
        let map = from_xml(&refused.body).unwrap();
        assert_funds_failed(&map, item_id, 0x0101, 0x0202, 0x0404);
        // The offer recorded the exchange agent with the priced cost (570
        // `client.AgentId`, `(int)cost`), and the completion the pending
        // agent with the same carried cost (692 `m_HostCapsObj.AgentID`,
        // `(int)cost`); the refusal charged nothing — no applied-charge
        // entry.
        assert_eq!(
            *calls.lock().unwrap(),
            vec![
                "price".to_owned(),
                format!("covered {agent} 7"),
                format!("covered {agent} 7"),
            ],
            "nothing charged"
        );

        // The refusal consumed the path: the pin's uploader removed its
        // handler before calling the upload handler (2483–2484), and the
        // slot is gone.
        let missed = caps
            .upload_complete(&exchange(agent, "", &path, b"again".to_vec()))
            .await;
        assert!(!missed.handled);

        // A mesh POST rechecks too, before the stub's refusal. The mesh
        // offer still succeeds while uncovered: the stub's mesh cost is 0,
        // and the offer's check runs only for `cost > 0` (546).
        let mesh_offer = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            mesh_fee_body("model"),
        ));
        let map = from_xml(&mesh_offer.body).unwrap();
        assert_eq!(map.get("state").as_str(), "upload");
        let (mesh_path, mesh_item_id) = {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            slots
                .iter()
                .find(|slot| slot.mesh)
                .map(|slot| (slot.path.clone(), slot.item_id))
                .expect("the mesh slot")
        };
        let mesh_refused = caps
            .upload_complete(&exchange(agent, "", &mesh_path, b"model".to_vec()))
            .await;
        let map = from_xml(&mesh_refused.body).unwrap();
        // The same eight-field refusal rides the carried-cost path. The
        // mesh request's masks are 0, so its echo is the indistinguishable
        // one — the texture refusal above is what proves the raw echo.
        assert_funds_failed(&map, mesh_item_id, 0, 0, 0);

        // The mesh recheck carried the pending upload's own cost — the
        // stub's 0, not the module's 7 — with the pending agent (692
        // `m_HostCapsObj.AgentID`, `(int)cost`): the completion rechecks
        // every type on the carried cost.
        let recorded = calls.lock().unwrap();
        assert_eq!(
            recorded.last().map(String::as_str),
            Some(format!("covered {agent} 0").as_str()),
            "the mesh completion rechecks the carried cost, not the module's charge"
        );
    }

    /// The whole path over the wire: the offer carries the module's price,
    /// the bytes store, and the charge is the call that follows the stored
    /// bytes and precedes the item add (`Scene.Inventory.cs` 591, then
    /// 593) — the order the pin's `AddUploadedInventoryItem` runs.
    #[tokio::test]
    async fn the_charge_is_the_call_that_follows_the_stored_bytes() {
        let log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log_assets = Arc::clone(&log);
        let log_item = Arc::clone(&log);
        let assets = axum::Router::new()
            .route(
                "/assets/",
                axum::routing::post(move |body: axum::body::Bytes| {
                    let log_assets = Arc::clone(&log_assets);
                    async move {
                        let text = String::from_utf8_lossy(&body);
                        let id = text
                            .split("<ID>")
                            .nth(1)
                            .and_then(|rest| rest.split("</ID>").next())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        log_assets.lock().unwrap().push("asset".to_owned());
                        (
                            StatusCode::OK,
                            format!(
                                "<?xml version=\"1.0\" encoding=\"utf-8\"?><string xmlns=\"http://schemas.microsoft.com/2003/10/Serialization/\">{id}</string>"
                            ),
                        )
                    }
                }),
            )
            .route("/xinventory", axum::routing::post(move || {
                let log_item = Arc::clone(&log_item);
                async move {
                    log_item.lock().unwrap().push("item".to_owned());
                    r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT></ServerResponse>"#
                }
            }));
        let asset_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let asset_base = format!("http://{}", asset_listener.local_addr().unwrap());
        let assets_task = tokio::spawn(async move {
            axum::serve(asset_listener, assets).await.unwrap();
        });
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let agent = Uuid::from_u128(0x70c);
        // The double records its calls into the same log the two
        // service endpoints write, so the assertion reads one order.
        let double = Arc::new(UploadDouble {
            charge: 7,
            covered: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            calls: Arc::clone(&log),
        });
        let caps = Arc::new(FetchCaps {
            inventory: crate::inventory::InventoryClient::new(&asset_base, http.clone()),
            assets: crate::remote_asset::AssetClient::new(&asset_base, http.clone()),
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: Some(Arc::clone(&double) as Arc<dyn UploadMoney>),
            public_base: caps_base.clone(),
        });
        let mut grants = ferroan_client::CapGrantSet::default();
        grants.grant("NewFileAgentInventory", ferroan_client::CapTarget::Local);
        let registry = ferroan_client::CapsRegistry::with_grants(
            &format!("{caps_base}/"),
            grants,
            Some(caps.service()),
        )
        .unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let seed = "/CAPS/000000070c0000/";
        registry.register_agent(seed, agent).unwrap();
        let app = registry.router();
        let caps_task = tokio::spawn(async move { axum::serve(caps_listener, app).await.unwrap() });

        let cap = seed_cap(&http, &caps_base, seed).await;
        let offer = post_llsd(&http, &cap, &offer_body("priced")).await;
        assert_eq!(offer.get("state").as_str(), "upload");
        assert_eq!(offer.get("upload_price").as_i32(), 7);
        let uploader = offer.get("uploader").as_str().to_owned();
        let (status, bytes) = post_bytes(&http, &uploader, b"priced-bytes").await;
        assert_eq!(status, 200);
        let complete = from_xml(&bytes).unwrap();
        assert_eq!(complete.get("state").as_str(), "complete");
        // The offer checked the exchange agent with the priced cost (570
        // `client.AgentId`, `(int)cost`), the completion the pending agent
        // with the same carried cost (692 `m_HostCapsObj.AgentID`), and the
        // charge follows the stored bytes and precedes the item add
        // (`Scene.Inventory.cs` 591, then 593).
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "price".to_owned(),
                format!("covered {agent} 7"),
                format!("covered {agent} 7"),
                "asset".to_owned(),
                format!("charge {agent} 7 Asset upload"),
                "item".to_owned(),
            ],
            "the offer and the completion each check the agent and the cost, and the charge follows the stored bytes and precedes the item add"
        );
        caps_task.abort();
        assets_task.abort();
    }

    /// `FetchCaps::new` holds the module `[Economy]` registered and none
    /// when the section names another module: `AddRegion`'s guard
    /// (`SampleMoneyModule.cs` 132), which `BunchOfCaps` reads per request
    /// (510, 688).
    #[test]
    fn the_caps_hold_the_registered_module_and_none_when_disabled() {
        let server = |economy: &str| {
            ferroan_config::Config::parse(&format!(
                "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n[GridService]\nGridServerURI=http://127.0.0.1:8003\n[PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n[GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n[Map]\nGenerateMaptiles=false\n{economy}"
            ))
            .unwrap()
        };
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\nLocation=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\nExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server(""), &regions).unwrap();
        assert!(config.money.enabled);
        assert!(FetchCaps::new(&config).money.is_some());
        let disabled =
            RegionConfig::from_configs(&server("[Economy]\nEconomyModule = None\n"), &regions)
                .unwrap();
        assert!(!disabled.money.enabled);
        assert!(FetchCaps::new(&disabled).money.is_none());
    }

    #[tokio::test]
    async fn two_agents_keep_their_own_uploads() {
        let stored = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let recorded = Arc::clone(&stored);
        let assets = axum::Router::new()
            .route(
                "/assets/",
                axum::routing::post(move |body: axum::body::Bytes| {
                    let recorded = Arc::clone(&recorded);
                    async move {
                        let text = String::from_utf8_lossy(&body);
                        let id = text
                            .split("<ID>")
                            .nth(1)
                            .and_then(|rest| rest.split("</ID>").next())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        let creator = text
                            .split("<CreatorID>")
                            .nth(1)
                            .and_then(|rest| rest.split("</CreatorID>").next())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        recorded.lock().unwrap().push(format!("{creator} {id}"));
                        (
                            StatusCode::OK,
                            format!(
                                "<?xml version=\"1.0\" encoding=\"utf-8\"?><string xmlns=\"http://schemas.microsoft.com/2003/10/Serialization/\">{id}</string>"
                            ),
                        )
                    }
                }),
            )
            .route(
                "/xinventory",
                axum::routing::post(|| async {
                    r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT></ServerResponse>"#
                }),
            );
        let asset_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let asset_base = format!("http://{}", asset_listener.local_addr().unwrap());
        let assets_task = tokio::spawn(async move {
            axum::serve(asset_listener, assets).await.unwrap();
        });
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let caps = Arc::new(FetchCaps {
            inventory: crate::inventory::InventoryClient::new(&asset_base, http.clone()),
            assets: crate::remote_asset::AssetClient::new(&asset_base, http.clone()),
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let mut grants = ferroan_client::CapGrantSet::default();
        grants.grant("NewFileAgentInventory", ferroan_client::CapTarget::Local);
        let registry = ferroan_client::CapsRegistry::with_grants(
            &format!("{caps_base}/"),
            grants,
            Some(caps.service()),
        )
        .unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        let first_seed = "/CAPS/0000000000000000000000000000000a0000/";
        let second_seed = "/CAPS/0000000000000000000000000000000b0000/";
        registry.register_agent(first_seed, first).unwrap();
        registry.register_agent(second_seed, second).unwrap();
        let app = registry.router();
        let caps_task = tokio::spawn(async move { axum::serve(caps_listener, app).await.unwrap() });

        let first_cap = seed_cap(&http, &caps_base, first_seed).await;
        let second_cap = seed_cap(&http, &caps_base, second_seed).await;
        let first_offer = post_llsd(&http, &first_cap, &offer_body("left")).await;
        let second_offer = post_llsd(&http, &second_cap, &offer_body("right")).await;
        assert_eq!(first_offer.get("state").as_str(), "upload");
        assert_eq!(second_offer.get("state").as_str(), "upload");
        let first_uploader = first_offer.get("uploader").as_str().to_owned();
        let second_uploader = second_offer.get("uploader").as_str().to_owned();
        assert_ne!(first_uploader, second_uploader);
        let stranger = format!("{caps_base}/{}", Uuid::new_v4());
        // No handler owns the path: `BaseHttpServer` answers an
        // `application/octet-stream` body 200 with no body.
        assert_eq!(post_bytes(&http, &stranger, b"no").await, (200, Vec::new()));

        let (left, right) = tokio::join!(
            post_bytes(&http, &first_uploader, b"left-bytes"),
            post_bytes(&http, &second_uploader, b"right-bytes"),
        );
        let left_body = from_xml(&left.1).unwrap();
        let right_body = from_xml(&right.1).unwrap();
        assert_eq!(left.0, 200);
        assert_eq!(right.0, 200);
        assert_eq!(left_body.get("state").as_str(), "complete");
        assert_eq!(right_body.get("state").as_str(), "complete");
        assert_ne!(
            left_body.get("new_asset").as_str(),
            right_body.get("new_asset").as_str()
        );
        assert_ne!(
            left_body.get("new_inventory_item").as_uuid(),
            right_body.get("new_inventory_item").as_uuid()
        );
        assert_eq!(
            post_bytes(&http, &first_uploader, b"again").await,
            (200, Vec::new())
        );
        assert_eq!(
            post_bytes(&http, &second_uploader, b"again").await,
            (200, Vec::new())
        );

        let replaced = post_llsd(&http, &first_cap, &offer_body("left-again")).await;
        assert_eq!(replaced.get("state").as_str(), "upload");
        let replaced_uploader = replaced.get("uploader").as_str().to_owned();
        assert_ne!(replaced_uploader, first_uploader);
        assert_eq!(
            post_bytes(&http, &first_uploader, b"stale").await,
            (200, Vec::new())
        );
        let again = post_bytes(&http, &replaced_uploader, b"fresh").await;
        assert_eq!(
            from_xml(&again.1).unwrap().get("state").as_str(),
            "complete"
        );
        let right_again = post_llsd(&http, &second_cap, &offer_body("right-again")).await;
        assert_eq!(right_again.get("state").as_str(), "upload");

        let seen = stored.lock().unwrap().clone();
        assert!(seen.iter().any(|line| line.starts_with(&first.to_string())));
        assert!(
            seen.iter()
                .any(|line| line.starts_with(&second.to_string()))
        );
        caps_task.abort();
        assets_task.abort();
    }

    #[tokio::test]
    async fn a_storing_agent_does_not_block_the_other_agents_offer() {
        let started = Arc::new(tokio::sync::Notify::new());
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let release_rx = Arc::new(tokio::sync::Mutex::new(Some(release_rx)));
        let started_gate = Arc::clone(&started);
        let assets = axum::Router::new()
            .route(
                "/assets/",
                axum::routing::post(move |body: axum::body::Bytes| {
                    let started_gate = Arc::clone(&started_gate);
                    let release_rx = Arc::clone(&release_rx);
                    async move {
                        let text = String::from_utf8_lossy(&body);
                        let id = text
                            .split("<ID>")
                            .nth(1)
                            .and_then(|rest| rest.split("</ID>").next())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        let gate = release_rx.lock().await.take();
                        started_gate.notify_one();
                        if let Some(gate) = gate {
                            let _ = gate.await;
                        }
                        (
                            StatusCode::OK,
                            format!(
                                "<?xml version=\"1.0\" encoding=\"utf-8\"?><string xmlns=\"http://schemas.microsoft.com/2003/10/Serialization/\">{id}</string>"
                            ),
                        )
                    }
                }),
            )
            .route(
                "/xinventory",
                axum::routing::post(|| async {
                    r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT></ServerResponse>"#
                }),
            );
        let asset_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let asset_base = format!("http://{}", asset_listener.local_addr().unwrap());
        let assets_task = tokio::spawn(async move {
            axum::serve(asset_listener, assets).await.unwrap();
        });
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let caps = Arc::new(FetchCaps {
            inventory: crate::inventory::InventoryClient::new(&asset_base, http.clone()),
            assets: crate::remote_asset::AssetClient::new(&asset_base, http.clone()),
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let mut grants = ferroan_client::CapGrantSet::default();
        grants.grant("NewFileAgentInventory", ferroan_client::CapTarget::Local);
        let registry = ferroan_client::CapsRegistry::with_grants(
            &format!("{caps_base}/"),
            grants,
            Some(caps.service()),
        )
        .unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let first = Uuid::from_u128(3);
        let second = Uuid::from_u128(4);
        let first_seed = "/CAPS/0000000000000000000000000000000c0000/";
        let second_seed = "/CAPS/0000000000000000000000000000000d0000/";
        registry.register_agent(first_seed, first).unwrap();
        registry.register_agent(second_seed, second).unwrap();
        let app = registry.router();
        let caps_task = tokio::spawn(async move { axum::serve(caps_listener, app).await.unwrap() });
        let first_cap = seed_cap(&http, &caps_base, first_seed).await;
        let second_cap = seed_cap(&http, &caps_base, second_seed).await;
        let first_offer = post_llsd(&http, &first_cap, &offer_body("busy")).await;
        let uploader = first_offer.get("uploader").as_str().to_owned();
        let http_complete = http.clone();
        let completing =
            tokio::spawn(async move { post_bytes(&http_complete, &uploader, b"blocked").await });
        tokio::time::timeout(Duration::from_secs(5), started.notified())
            .await
            .unwrap();
        let busy = post_llsd(&http, &first_cap, &offer_body("busy-again")).await;
        assert_eq!(
            busy.get("error").get("message").as_str(),
            "Uploader busy processing previous request"
        );
        let other = post_llsd(&http, &second_cap, &offer_body("other")).await;
        assert_eq!(other.get("state").as_str(), "upload");
        release_tx.send(()).unwrap();
        let finished = tokio::time::timeout(Duration::from_secs(5), completing)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            from_xml(&finished.1).unwrap().get("state").as_str(),
            "complete"
        );
        let other_done = post_bytes(&http, other.get("uploader").as_str(), b"other-bytes").await;
        assert_eq!(
            from_xml(&other_done.1).unwrap().get("state").as_str(),
            "complete"
        );
        caps_task.abort();
        assets_task.abort();
    }

    #[tokio::test]
    async fn a_new_agent_past_the_upload_bound_is_refused() {
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let registry = ferroan_client::CapsRegistry::new(&format!("{caps_base}/")).unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        for n in 1..=MAX_PENDING_UPLOADS {
            let agent = Uuid::from_u128(n as u128);
            registry
                .register_agent(&format!("/CAPS/{n:08x}0000/"), agent)
                .unwrap();
            let answer = caps.upload_offer(&exchange(
                agent,
                "NewFileAgentInventory",
                "/seed",
                offer_body("n"),
            ));
            assert_eq!(
                from_xml(&answer.body).unwrap().get("state").as_str(),
                "upload"
            );
        }
        let extra = Uuid::from_u128(10_000);
        registry
            .register_agent("/CAPS/000027100000/", extra)
            .unwrap();
        let refused = caps.upload_offer(&exchange(
            extra,
            "NewFileAgentInventory",
            "/seed",
            offer_body("over"),
        ));
        let body = from_xml(&refused.body).unwrap();
        assert_eq!(body.get("state").as_str(), "error");
        assert_eq!(
            body.get("error").get("message").as_str(),
            "uploader limit reached"
        );
        assert!(ferroan_diag::metrics().contains("region.pending-uploads"));
        let again = caps.upload_offer(&exchange(
            Uuid::from_u128(1),
            "NewFileAgentInventory",
            "/seed",
            offer_body("second"),
        ));
        let again_body = from_xml(&again.body).unwrap();
        assert_eq!(again_body.get("state").as_str(), "error");
        assert_eq!(
            again_body.get("error").get("message").as_str(),
            "uploader limit reached"
        );
        let slots = caps
            .upload
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        assert_eq!(slots.len(), MAX_PENDING_UPLOADS);
        assert!(slots.iter().any(|slot| slot.agent_id == Uuid::from_u128(1)));
        drop(slots);
        drop(caps_listener);
    }

    #[tokio::test]
    async fn an_expired_waiting_upload_is_dropped_when_the_next_offer_arrives() {
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let registry = ferroan_client::CapsRegistry::new(&format!("{caps_base}/")).unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let agent = Uuid::from_u128(7);
        registry
            .register_agent("/CAPS/000000070000/", agent)
            .unwrap();
        let first = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("waiting"),
        ));
        let first_body = from_xml(&first.body).unwrap();
        assert_eq!(first_body.get("state").as_str(), "upload");
        let first_path = {
            let mut slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            assert_eq!(slots.len(), 1);
            slots[0].expires = Instant::now();
            slots[0].path.clone()
        };
        let second = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("after"),
        ));
        let second_body = from_xml(&second.body).unwrap();
        assert_eq!(second_body.get("state").as_str(), "upload");
        assert_ne!(
            second_body.get("uploader").as_str(),
            first_body.get("uploader").as_str()
        );
        {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            assert_eq!(slots.len(), 1);
            assert_ne!(slots[0].path, first_path);
        }
        let missed = caps
            .upload_complete(&exchange(agent, "", &first_path, b"late".to_vec()))
            .await;
        assert!(!missed.handled);
        drop(caps_listener);
    }

    #[tokio::test]
    async fn a_storing_slot_past_its_timer_is_dropped() {
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let registry = ferroan_client::CapsRegistry::new(&format!("{caps_base}/")).unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let agent = Uuid::from_u128(11);
        registry
            .register_agent("/CAPS/0000000b0000/", agent)
            .unwrap();
        let first = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("stuck"),
        ));
        assert_eq!(
            from_xml(&first.body).unwrap().get("state").as_str(),
            "upload"
        );
        let stuck = {
            let mut slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            slots[0].storing = true;
            slots[0].expires = Instant::now();
            slots[0].path.clone()
        };
        let next = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("again"),
        ));
        let body = from_xml(&next.body).unwrap();
        assert_eq!(body.get("state").as_str(), "upload");
        let slots = caps
            .upload
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        assert_eq!(slots.len(), 1);
        assert_ne!(slots[0].path, stuck);
        assert!(!slots[0].storing);
        drop(slots);
        drop(caps_listener);
    }

    #[tokio::test]
    async fn a_dropped_upload_clears_the_storing_slot() {
        let started = Arc::new(tokio::sync::Notify::new());
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let release_rx = Arc::new(tokio::sync::Mutex::new(Some(release_rx)));
        let started_gate = Arc::clone(&started);
        let assets = axum::Router::new().route(
            "/assets/",
            axum::routing::post(move |body: axum::body::Bytes| {
                let started_gate = Arc::clone(&started_gate);
                let release_rx = Arc::clone(&release_rx);
                async move {
                    let text = String::from_utf8_lossy(&body);
                    let id = text
                        .split("<ID>")
                        .nth(1)
                        .and_then(|rest| rest.split("</ID>").next())
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let gate = release_rx.lock().await.take();
                    started_gate.notify_one();
                    if let Some(gate) = gate {
                        let _ = gate.await;
                    }
                    (
                        StatusCode::OK,
                        format!(
                            "<?xml version=\"1.0\" encoding=\"utf-8\"?><string xmlns=\"http://schemas.microsoft.com/2003/10/Serialization/\">{id}</string>"
                        ),
                    )
                }
            }),
        );
        let asset_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let asset_base = format!("http://{}", asset_listener.local_addr().unwrap());
        let assets_task = tokio::spawn(async move {
            axum::serve(asset_listener, assets).await.unwrap();
        });
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let caps = Arc::new(FetchCaps {
            inventory: crate::inventory::InventoryClient::new(&asset_base, http.clone()),
            assets: crate::remote_asset::AssetClient::new(&asset_base, http),
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let registry = ferroan_client::CapsRegistry::new(&format!("{caps_base}/")).unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let agent = Uuid::from_u128(12);
        registry
            .register_agent("/CAPS/0000000c0000/", agent)
            .unwrap();
        let first = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("drop"),
        ));
        assert_eq!(
            from_xml(&first.body).unwrap().get("state").as_str(),
            "upload"
        );
        let path = {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            slots[0].path.clone()
        };
        let caps_for_post = Arc::clone(&caps);
        let posted = tokio::spawn(async move {
            caps_for_post
                .upload_complete(&exchange(agent, "", &path, b"dropped".to_vec()))
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), started.notified())
            .await
            .unwrap();
        posted.abort();
        let _ = posted.await;
        {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            assert!(slots.is_empty(), "a dropped POST left the storing slot");
        }
        let again = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("after-drop"),
        ));
        assert_eq!(
            from_xml(&again.body).unwrap().get("state").as_str(),
            "upload"
        );
        drop(release_tx);
        assets_task.abort();
        drop(caps_listener);
    }

    #[tokio::test]
    async fn one_agent_cannot_fill_every_upload_path() {
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        // The exact-delta assertion below is sound only while no concurrent
        // test raises `region.agent-uploads`; caps_fuzz holds this lock for
        // its whole run (see the lock's comment). The lock is taken after
        // the test's only await point, so the guard is never held across
        // one; everything from here to the end of the test is synchronous.
        let _proof = super::AGENT_UPLOAD_PROOF
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let registry = ferroan_client::CapsRegistry::new(&format!("{caps_base}/")).unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let agent = Uuid::from_u128(13);
        let other = Uuid::from_u128(14);
        registry
            .register_agent("/CAPS/0000000d0000/", agent)
            .unwrap();
        registry
            .register_agent("/CAPS/0000000e0000/", other)
            .unwrap();
        for _ in 0..MAX_AGENT_UPLOADS {
            let answer = caps.upload_offer(&exchange(
                agent,
                "NewFileAgentInventory",
                "/seed",
                offer_body("held"),
            ));
            assert_eq!(
                from_xml(&answer.body).unwrap().get("state").as_str(),
                "upload"
            );
        }
        let before = agent_upload_refuses();
        let refused = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("ninth"),
        ));
        let body = from_xml(&refused.body).unwrap();
        assert_eq!(body.get("state").as_str(), "error");
        assert_eq!(
            body.get("error").get("message").as_str(),
            "uploader limit reached for this agent"
        );
        assert_eq!(agent_upload_refuses(), before + 1);
        let allowed = caps.upload_offer(&exchange(
            other,
            "NewFileAgentInventory",
            "/seed",
            offer_body("other"),
        ));
        assert_eq!(
            from_xml(&allowed.body).unwrap().get("state").as_str(),
            "upload"
        );
        let slots = caps
            .upload
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        assert_eq!(slots.len(), MAX_AGENT_UPLOADS + 1);
        assert!(slots.len() < MAX_PENDING_UPLOADS);
        drop(slots);
        drop(caps_listener);
    }

    #[tokio::test]
    async fn a_new_mesh_fee_drops_the_earlier_waiting_fee() {
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let registry = ferroan_client::CapsRegistry::new(&format!("{caps_base}/")).unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let agent = Uuid::from_u128(15);
        registry
            .register_agent("/CAPS/0000000f0000/", agent)
            .unwrap();
        let first = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            mesh_fee_body("first"),
        ));
        assert_eq!(
            from_xml(&first.body).unwrap().get("state").as_str(),
            "upload"
        );
        let first_path = {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            slots[0].path.clone()
        };
        let texture = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_body("cloth"),
        ));
        assert_eq!(
            from_xml(&texture.body).unwrap().get("state").as_str(),
            "upload"
        );
        let second = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            mesh_fee_body("second"),
        ));
        assert_eq!(
            from_xml(&second.body).unwrap().get("state").as_str(),
            "upload"
        );
        {
            let slots = caps
                .upload
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            assert_eq!(slots.len(), 2);
            assert!(slots.iter().all(|slot| slot.path != first_path));
            assert_eq!(slots.iter().filter(|slot| slot.mesh).count(), 1);
            assert!(slots.iter().any(|slot| !slot.mesh && slot.name == "cloth"));
        }
        let again = caps
            .upload_complete(&exchange(agent, "", &first_path, b"old-fee".to_vec()))
            .await;
        assert!(
            !again.handled,
            "the replaced mesh fee URL still accepted a POST"
        );
        drop(caps_listener);
    }

    #[tokio::test]
    async fn mesh_fee_then_texture_then_the_first_uploader_completes() {
        let stored = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let recorded = Arc::clone(&stored);
        let inventory_posts = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let recorded_items = Arc::clone(&inventory_posts);
        let assets = axum::Router::new()
            .route(
                "/assets/",
                axum::routing::post(move |body: axum::body::Bytes| {
                    let recorded = Arc::clone(&recorded);
                    async move {
                        let text = String::from_utf8_lossy(&body);
                        let name = text
                            .split("<Name>")
                            .nth(1)
                            .and_then(|rest| rest.split("</Name>").next())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        let kind = text
                            .split("<Type>")
                            .nth(1)
                            .and_then(|rest| rest.split("</Type>").next())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        let id = text
                            .split("<ID>")
                            .nth(1)
                            .and_then(|rest| rest.split("</ID>").next())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        let description = if text.contains("<Description />") {
                            String::new()
                        } else {
                            text.split("<Description>")
                                .nth(1)
                                .and_then(|rest| rest.split("</Description>").next())
                                .unwrap_or("missing")
                                .trim()
                                .to_owned()
                        };
                        recorded
                            .lock()
                            .unwrap()
                            .push(format!("{name} {kind} {id} desc={description}"));
                        (
                            StatusCode::OK,
                            format!(
                                "<?xml version=\"1.0\" encoding=\"utf-8\"?><string xmlns=\"http://schemas.microsoft.com/2003/10/Serialization/\">{id}</string>"
                            ),
                        )
                    }
                }),
            )
            .route(
                "/xinventory",
                axum::routing::post(move |body: axum::body::Bytes| {
                    let recorded_items = Arc::clone(&recorded_items);
                    async move {
                        recorded_items
                            .lock()
                            .unwrap()
                            .push(String::from_utf8_lossy(&body).into_owned());
                        r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT></ServerResponse>"#
                    }
                }),
            );
        let asset_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let asset_base = format!("http://{}", asset_listener.local_addr().unwrap());
        let assets_task = tokio::spawn(async move {
            axum::serve(asset_listener, assets).await.unwrap();
        });
        let caps_listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let caps_base = format!("http://{}", caps_listener.local_addr().unwrap());
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let caps = Arc::new(FetchCaps {
            inventory: crate::inventory::InventoryClient::new(&asset_base, http.clone()),
            assets: crate::remote_asset::AssetClient::new(&asset_base, http.clone()),
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: caps_base.clone(),
        });
        let mut grants = ferroan_client::CapGrantSet::default();
        grants.grant("NewFileAgentInventory", ferroan_client::CapTarget::Local);
        let registry = ferroan_client::CapsRegistry::with_grants(
            &format!("{caps_base}/"),
            grants,
            Some(caps.service()),
        )
        .unwrap();
        caps.bind_uploader_routes(registry.uploader_routes());
        let agent = Uuid::from_u128(9);
        let seed = "/CAPS/000000000000000000000000000000090000/";
        registry.register_agent(seed, agent).unwrap();
        let app = registry.router();
        let caps_task = tokio::spawn(async move { axum::serve(caps_listener, app).await.unwrap() });

        let cap = seed_cap(&http, &caps_base, seed).await;
        let fee = post_llsd(&http, &cap, &mesh_fee_body("model")).await;
        assert_eq!(fee.get("state").as_str(), "upload");
        assert_eq!(fee.get("upload_price").as_i32(), 0);
        assert_eq!(fee.get("data").get("resource_cost").as_f64(), 0.0);
        assert_eq!(
            fee.get("data")
                .get("upload_price_breakdown")
                .get("model")
                .as_i32(),
            0
        );
        let mesh_uploader = fee.get("uploader").as_str().to_owned();
        let texture = post_llsd(&http, &cap, &offer_body("cloth")).await;
        assert_eq!(texture.get("state").as_str(), "upload");
        let texture_uploader = texture.get("uploader").as_str().to_owned();
        assert_ne!(texture_uploader, mesh_uploader);
        let texture_done = post_bytes(&http, &texture_uploader, b"texture-bytes").await;
        assert_eq!(texture_done.0, 200);
        assert_eq!(
            from_xml(&texture_done.1).unwrap().get("state").as_str(),
            "complete"
        );
        let mesh_done = post_bytes(&http, &mesh_uploader, b"mesh-bytes").await;
        assert_eq!(mesh_done.0, 200);
        let mesh_body = from_xml(&mesh_done.1).unwrap();
        assert_eq!(mesh_body.get("state").as_str(), "error");
        assert_eq!(
            mesh_body.get("error").get("message").as_str(),
            "mesh upload is not stored"
        );
        assert_eq!(
            post_bytes(&http, &mesh_uploader, b"again").await,
            (200, Vec::new())
        );
        let seen = stored.lock().unwrap().clone();
        assert!(
            seen.iter()
                .any(|line| line.starts_with("cloth 0 ") && line.ends_with(" desc=")),
            "asset description should be empty, saw {seen:?}"
        );
        assert!(
            seen.iter().all(|line| !line.starts_with("model ")),
            "mesh POST stored {seen:?}"
        );
        let items = inventory_posts.lock().unwrap().clone();
        assert!(
            items.iter().any(|body| {
                body.contains("Name=cloth") && body.contains("Description=synthetic")
            }),
            "inventory item should keep the offer description, saw {items:?}"
        );
        caps_task.abort();
        assets_task.abort();
    }

    async fn seed_cap(http: &reqwest::Client, base: &str, seed: &str) -> String {
        let (status, bytes) = post_bytes_type(
            http,
            &format!("{base}{seed}"),
            "application/llsd+xml",
            &to_xml(&{
                let mut names = Llsd::new_array();
                names.push("NewFileAgentInventory");
                names
            }),
        )
        .await;
        assert_eq!(status, 200);
        from_xml(&bytes)
            .unwrap()
            .get("NewFileAgentInventory")
            .as_str()
            .to_owned()
    }

    async fn post_llsd(http: &reqwest::Client, url: &str, body: &[u8]) -> Llsd {
        let (status, bytes) = post_bytes_type(http, url, "application/llsd+xml", body).await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&bytes));
        from_xml(&bytes).unwrap()
    }

    async fn post_bytes(http: &reqwest::Client, url: &str, body: &[u8]) -> (u16, Vec<u8>) {
        post_bytes_type(http, url, "application/octet-stream", body).await
    }

    async fn post_bytes_type(
        http: &reqwest::Client,
        url: &str,
        content_type: &str,
        body: &[u8],
    ) -> (u16, Vec<u8>) {
        let response = http
            .post(url)
            .header("content-type", content_type)
            .body(body.to_vec())
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = response.bytes().await.unwrap().to_vec();
        (status, bytes)
    }

    #[tokio::test]
    async fn an_offer_shortens_the_name_and_the_description() {
        let agent = Uuid::from_u128(0x31);
        let caps = offer_harness(agent, "/CAPS/000000310000/");
        let emoji_name = format!("{}{}", "a".repeat(63), "😀");
        let emoji_desc = format!("{}{}", "b".repeat(127), "😀");
        let answer = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_fields(&emoji_name, &emoji_desc),
        ));
        assert_eq!(
            from_xml(&answer.body).unwrap().get("state").as_str(),
            "upload"
        );
        let kept = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_fields(&"n".repeat(64), &"d".repeat(128)),
        ));
        assert_eq!(
            from_xml(&kept.body).unwrap().get("state").as_str(),
            "upload"
        );
        let cut = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            offer_fields(&"n".repeat(80), &"d".repeat(200)),
        ));
        assert_eq!(from_xml(&cut.body).unwrap().get("state").as_str(), "upload");
        let slots = caps
            .upload
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        assert_eq!(slots[0].name, "a".repeat(63));
        assert_eq!(slots[0].description, "b".repeat(127));
        assert_eq!(slots[1].name, "n".repeat(64));
        assert_eq!(slots[1].description, "d".repeat(128));
        assert_eq!(slots[2].name, "n".repeat(64));
        assert_eq!(slots[2].description, "d".repeat(128));
        assert!(slots[0].name.is_char_boundary(slots[0].name.len()));
        assert!(
            slots[0]
                .description
                .is_char_boundary(slots[0].description.len())
        );
    }

    #[tokio::test]
    async fn a_mesh_fee_past_64_kib_still_offers_an_upload() {
        let agent = Uuid::from_u128(0x33);
        let caps = offer_harness(agent, "/CAPS/000000330000/");
        let answer = caps.upload_offer(&exchange(
            agent,
            "NewFileAgentInventory",
            "/seed",
            mesh_fee_over_64_kib(),
        ));
        let parsed = from_xml(&answer.body).unwrap();
        assert_eq!(parsed.get("state").as_str(), "upload");
        assert_eq!(parsed.get("data").get("resource_cost").as_f64(), 0.0);
        let slots = caps
            .upload
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        assert_eq!(slots.len(), 1);
        assert!(slots[0].mesh);
        assert_eq!(slots[0].description, "synthetic model");
    }
}

/// Deterministic, bounded fuzz of the CAPS request-body handlers (Q584).
///
/// The handlers in this file are what the region runs on a viewer's CAPS
/// POST: the LLSD body is decoded with `from_xml` and the fields read with
/// the `Llsd` accessors, the asset query and range come from the request
/// line. The contract is the one AGENTS.md section 6 sets for anything from
/// outside: every input, valid or not, gets a structured answer, and nothing
/// panics, hangs, loops without end or grows past the bounds this file and
/// `docs/LIMITS.md` already carry (`region.cap-body-bytes` bounds the body
/// at the listener, `inventory.fetch-folders`, `inventory.fetch-items` and
/// the upload caps bound what a body can build here).
///
/// The inputs are the oracle LLSD XML captures under
/// `fixtures/oracle/llsd`, realistic viewer bodies for each capability, and
/// fuzzed query and range strings, mutated with a fixed-seed PRNG: byte
/// flips, inserts, deletes, truncations, span duplications and splices. The
/// seed, the corpus and the iteration count are fixed, so the run replays
/// identically. A failure prints the input as hex for replay. A local bake
/// stands in for the asset service on the fixture UUID the query corpus
/// addresses, so the asset exchanges reach the range slicer through the
/// region cache, and the run asserts a 206 answer to prove the slicer ran.
/// No network: the inventory and asset clients are absent, the asset
/// service is never reached, and the uploader registry is local.
#[cfg(test)]
mod caps_fuzz {
    use super::*;

    /// Fixed seed: the same inputs on every run and every machine.
    const FUZZ_SEED: u64 = 0x5184_0584_0000_0002;
    /// Handler invocations, each through one capability name.
    const FUZZ_ITERS: usize = 2_000;
    /// One handler call past this is a hang and fails the test.
    const FUZZ_PER_CALL: Duration = Duration::from_secs(10);
    /// Bodies and strings past this are cut: the listener's own cap is far
    /// larger, and a smaller bound keeps the run fast without losing the
    /// edge cases the corpus carries.
    const FUZZ_MAX_BYTES: usize = 64 * 1024;

    /// Bytes that mean something to LLSD XML or to the query and range
    /// syntax, plus the encodings and control bytes the readers
    /// special-case.
    const FUZZ_ALPHABET: &[u8] = &[
        0x00, 0x09, 0x0a, 0x0d, 0x20, 0x21, 0x22, 0x23, 0x25, 0x26, 0x27, 0x2b, 0x2d, 0x2e, 0x2f,
        0x30, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f, 0x5b, 0x5d, 0x61, 0x62, 0x64, 0x69, 0x6b, 0x6c,
        0x72, 0x73, 0x74, 0x75, 0x7b, 0x7d, 0x80, 0xc3, 0xa9, 0xef, 0xbb, 0xbf, 0xff, 0xfe,
    ];

    /// SplitMix64: deterministic, dependency free.
    struct FuzzRng(u64);

    impl FuzzRng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next_u64() % n as u64) as usize
            }
        }

        fn byte(&mut self) -> u8 {
            (self.next_u64() >> 32) as u8
        }
    }

    fn hex_of(bytes: &[u8]) -> String {
        const HEAD: usize = 512;
        let head = &bytes[..bytes.len().min(HEAD)];
        let head: String = head.iter().map(|byte| format!("{byte:02x}")).collect();
        if bytes.len() > HEAD {
            format!("{head}… ({} bytes)", bytes.len())
        } else {
            head
        }
    }

    /// One mutation of `base`, the same operation set the LLSD fuzz uses.
    fn mutate(rng: &mut FuzzRng, base: &[u8], all: &[Vec<u8>]) -> Vec<u8> {
        let mut out = base.to_vec();
        if out.is_empty() {
            let n = 1 + rng.below(8);
            for _ in 0..n {
                out.push(FUZZ_ALPHABET[rng.below(FUZZ_ALPHABET.len())]);
            }
            return out;
        }
        let ops = 1 + rng.below(4);
        for _ in 0..ops {
            match rng.below(11) {
                0 => {
                    let i = rng.below(out.len());
                    out[i] = FUZZ_ALPHABET[rng.below(FUZZ_ALPHABET.len())];
                }
                1 => {
                    let i = rng.below(out.len() + 1);
                    out.insert(i, FUZZ_ALPHABET[rng.below(FUZZ_ALPHABET.len())]);
                }
                2 => {
                    let i = rng.below(out.len());
                    out.remove(i);
                }
                3 => {
                    let n = rng.below(out.len() + 1);
                    out.truncate(n);
                }
                4 => {
                    let a = rng.below(out.len());
                    let b = a + 1 + rng.below(out.len() - a);
                    let span = out[a..b].to_vec();
                    let at = rng.below(out.len() + 1);
                    out.splice(at..at, span);
                }
                5 => {
                    let n = rng.below(17);
                    for _ in 0..n {
                        out.push(rng.byte());
                    }
                }
                6 => {
                    let i = rng.below(out.len());
                    out[i] = out[i].wrapping_add(if rng.next_u64() & 1 == 0 { 1 } else { 0xff });
                }
                7 => {
                    let a = rng.below(out.len());
                    let b = a + 1 + rng.below(out.len() - a);
                    for slot in &mut out[a..b] {
                        *slot = 0;
                    }
                }
                8 => {
                    let a = rng.below(out.len());
                    let b = rng.below(out.len());
                    out.swap(a, b);
                }
                9 => {
                    let src = &all[rng.below(all.len())];
                    if src.is_empty() {
                        continue;
                    }
                    let a = rng.below(out.len() + 1);
                    let take = rng.below(src.len() + 1);
                    let span = src[..take].to_vec();
                    out.splice(a..a, span);
                }
                _ => {
                    let src = &all[rng.below(all.len())];
                    if src.is_empty() {
                        continue;
                    }
                    let cut = rng.below(src.len() + 1);
                    out = src[..cut].to_vec();
                }
            }
            if out.len() > FUZZ_MAX_BYTES {
                out.truncate(FUZZ_MAX_BYTES);
            }
            if out.is_empty() {
                out.push(FUZZ_ALPHABET[rng.below(FUZZ_ALPHABET.len())]);
            }
        }
        out
    }

    /// A folder request body of the shape `FetchInventoryDescendents2`
    /// takes from a viewer.
    fn folders_body(count: usize, folder: u128) -> Vec<u8> {
        let mut folders = Llsd::new_array();
        for i in 0..count {
            let mut one = Llsd::new_map();
            one.insert("folder_id", Uuid::from_u128(folder.wrapping_add(i as u128)));
            one.insert("owner_id", Uuid::from_u128(7));
            one.insert("fetch_folders", i % 2 == 0);
            one.insert("fetch_items", i % 3 == 0);
            folders.push(one);
        }
        let mut map = Llsd::new_map();
        map.insert("folders", folders);
        to_xml(&map)
    }

    /// An item request body of the shape `FetchInventory2` takes.
    fn items_body(count: usize) -> Vec<u8> {
        let mut items = Llsd::new_array();
        for i in 0..count {
            let mut one = Llsd::new_map();
            one.insert("item_id", Uuid::from_u128(0x1000 + i as u128));
            items.push(one);
        }
        let mut map = Llsd::new_map();
        map.insert("items", items);
        to_xml(&map)
    }

    /// An upload offer body of the shape `NewFileAgentInventory` takes.
    fn offer_body(asset_type: &str, name_len: usize) -> Vec<u8> {
        let mut map = Llsd::new_map();
        map.insert("asset_type", asset_type);
        map.insert("inventory_type", "");
        map.insert("name", "n".repeat(name_len));
        map.insert("description", "d".repeat(name_len));
        map.insert("folder_id", Uuid::from_u128(9));
        map.insert("next_owner_mask", 0x0008_e000u32 as i32);
        map.insert("group_mask", 0);
        map.insert("everyone_mask", 0);
        to_xml(&map)
    }

    /// The corpus: oracle XML captures, the realistic bodies above, and the
    /// upload-complete body of an accepted offer.
    fn corpus() -> Vec<Vec<u8>> {
        let mut seeds: Vec<Vec<u8>> = Vec::new();
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/oracle/llsd/xml");
        let mut paths: Vec<std::path::PathBuf> = Vec::new();
        fn walk(dir: &std::path::PathBuf, paths: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, paths);
                } else {
                    paths.push(path);
                }
            }
        }
        walk(&dir, &mut paths);
        paths.sort();
        let mut oracle_read = 0usize;
        for path in paths {
            if let Ok(bytes) = std::fs::read(&path)
                && bytes.len() <= FUZZ_MAX_BYTES
            {
                seeds.push(bytes);
                oracle_read += 1;
            }
        }
        // The module doc and docs/found/Q584.md say the run drives the
        // handlers with the oracle XML captures. `walk` returns silently
        // when the directory is missing and unreadable files are skipped,
        // and the synthetic bodies below are pushed unconditionally, so
        // without this count a missing fixture tree would shrink the corpus
        // to the synthetic bodies and the run would report a pass over less
        // coverage than it claims.
        assert!(
            oracle_read > 0,
            "no oracle LLSD XML captures could be read from {}; the run must \
             not silently continue with only the synthetic bodies",
            dir.display()
        );
        seeds.push(folders_body(1, 0x21));
        seeds.push(folders_body(70, 0x21));
        seeds.push(folders_body(1, u128::MAX));
        seeds.push(items_body(1));
        seeds.push(items_body(300));
        seeds.push(offer_body("texture", 4));
        seeds.push(offer_body("mesh", 4));
        seeds.push(offer_body("sound", 200));
        seeds.push(offer_body("", 0));
        seeds.push(b"<llsd><map><key>folders</key></map></llsd>".to_vec());
        seeds.push(b"<llsd><map><key>items</key><integer>1</integer></map></llsd>".to_vec());
        seeds.push(b"<llsd><array><map><key>item_id</key><uuid>97f4aeca-88a1-42a1-b385-b97b18abb255</uuid></map></array></llsd>".to_vec());
        seeds
    }

    /// Query and range strings the asset handler reads, valid and broken.
    fn query_corpus() -> Vec<String> {
        let id = Uuid::from_u128(0xba4e).to_string();
        [
            format!("texture_id={id}"),
            format!("mesh_id={id}&x=1"),
            "texture_id=".to_owned(),
            "texture_id=%00".to_owned(),
            "texture_id[]=1&texture_id[]=2".to_owned(),
            "unknown_id=1".to_owned(),
            "texture_id=not-a-uuid".to_owned(),
            format!("texture_id={}&", "a".repeat(5_000)),
            "a=1&a=2&a=3".to_owned(),
            "%".to_owned(),
            "texture_id=97f4aeca-88a1-42a1-b385-b97b18abb255%00".to_owned(),
            String::new(),
        ]
        .into_iter()
        .collect()
    }

    fn range_corpus() -> Vec<String> {
        [
            "bytes=0-0".to_owned(),
            "bytes=1-3".to_owned(),
            "bytes=24-".to_owned(),
            "bytes=40-50".to_owned(),
            "bytes=-5".to_owned(),
            "bytes=5-".to_owned(),
            "bytes=a-b".to_owned(),
            "bytes=99999999999999999999-".to_owned(),
            "bytes=0-0,2-2".to_owned(),
            "items=0-1".to_owned(),
            "bytes=0-0 bytes=1-1".to_owned(),
            String::new(),
        ]
        .into_iter()
        .collect()
    }

    /// The capability names the region serves from this file.
    const NAMES: &[&str] = &[
        "FetchInventoryDescendents2",
        "FetchLibDescendents2",
        "FetchInventory2",
        "FetchLib2",
        "GetTexture",
        "GetMesh",
        "GetMesh2",
        "ViewerAsset",
        "NewFileAgentInventory",
        "",
    ];

    /// The harness's one worker thread for guarded calls, addressed by the
    /// sender the calling thread holds. The worker exits when the sender
    /// goes away at thread end.
    struct GuardWorker {
        sender: std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>,
    }

    thread_local! {
        static GUARD_WORKER: std::cell::RefCell<Option<GuardWorker>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Run one job on the worker thread, starting the worker when this is
    /// the harness's first call.
    fn send_guard_job(job: Box<dyn FnOnce() + Send>) {
        GUARD_WORKER.with(|worker| {
            let mut worker = worker.borrow_mut();
            if worker.is_none() {
                let (send, receive) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
                std::thread::spawn(move || {
                    while let Ok(job) = receive.recv() {
                        job();
                    }
                });
                *worker = Some(GuardWorker { sender: send });
            }
            // The send fails only when the worker is gone, which cannot
            // happen while this thread holds the sender; the receive in
            // `guarded_call` reports that shape as the hang it would be.
            let _ = worker
                .as_ref()
                .expect("the worker was set above")
                .sender
                .send(job);
        });
    }

    /// One handler call under the wall-clock guard, with the input named on
    /// a panic so the finding replays.
    ///
    /// The call runs on the harness's single reusable worker thread:
    /// `catch_unwind` and an after-the-fact `elapsed` only measure a call
    /// that returns, so a handler that never returns would hang the suite
    /// instead of failing it. The worker reports its outcome and its
    /// measured time; when the wait times out at `FUZZ_PER_CALL` the test
    /// prints the input for replay and aborts the process, because the
    /// worker cannot be cancelled and would otherwise keep running —
    /// holding the runtime handle alive through the remaining tests —
    /// after the failure. The worker is one thread for the whole run, not
    /// one per call: a burst of microsecond calls that spawned and dropped
    /// a thread each accumulates exiting threads — the reply is sent
    /// before the child's OS teardown ends — against a host with a thread
    /// limit. It is test-only and dies with the calling thread: the sender
    /// it holds goes away at thread end and the worker exits.
    fn guarded_call(
        label: &str,
        name: &str,
        body: &[u8],
        call: impl FnOnce() -> CapAnswer + Send + 'static,
    ) -> CapAnswer {
        let (tx, rx) = std::sync::mpsc::channel();
        send_guard_job(Box::new(move || {
            let started = Instant::now();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(call));
            let _ = tx.send((outcome, started.elapsed()));
        }));
        let (outcome, elapsed) = match rx.recv_timeout(FUZZ_PER_CALL) {
            Ok(pair) => pair,
            Err(error) => {
                // The worker cannot be cancelled: it is inside the loop
                // that failed to end. Print the replay input, then abort so
                // a stuck worker cannot outlive the failure — left running
                // it would burn a core through the rest of the lib test
                // binary and hold the runtime handle alive past the failed
                // test's unwind.
                eprintln!(
                    "{label} {name}: one call did not finish within {FUZZ_PER_CALL:?} ({error}); \
                     an unbounded loop or allocation. Body: {} bytes, {}",
                    body.len(),
                    hex_of(body)
                );
                std::process::abort()
            }
        };
        assert!(
            elapsed < FUZZ_PER_CALL,
            "{label} {name}: one call took {elapsed:?}, past the {:?} limit. Body: {} bytes, {}",
            FUZZ_PER_CALL,
            body.len(),
            hex_of(body)
        );
        match outcome {
            Ok(answer) => answer,
            Err(payload) => panic!(
                "{label} {name} panicked on {} bytes: {}\npayload: {payload:?}",
                body.len(),
                hex_of(body)
            ),
        }
    }

    /// The worker's call for one handler: the runtime handle and the
    /// handler instance, both cheap to clone, with the exchange moved in.
    fn worker_call(
        handle: tokio::runtime::Handle,
        caps: &Arc<FetchCaps>,
        exchange: CapExchange,
    ) -> impl FnOnce() -> CapAnswer + Send + 'static {
        let caps = Arc::clone(caps);
        move || handle.block_on(caps.handle(exchange))
    }

    /// Extract the uploader path the offer answer carries, so a later
    /// iteration can drive `upload_complete` against a real pending slot.
    /// The path comes from this handler's own answer; the test only uses it
    /// as a request address, never as an expected value.
    fn offered_path(answer: &CapAnswer) -> Option<String> {
        if !answer.status.is_success() {
            return None;
        }
        let text = String::from_utf8_lossy(&answer.body);
        let start = text.find("http://127.0.0.1:9")? + "http://127.0.0.1:9".len();
        let rest = text.get(start..)?.split('<').next()?.trim_end_matches('/');
        if rest.is_empty() {
            None
        } else {
            Some(rest.to_owned())
        }
    }

    #[test]
    fn the_caps_body_handlers_survive_seeded_fuzzing() {
        // Hold the agent-upload proof lock for the whole run: the corpus
        // offers, the fresh offers and the refused pairs raise the
        // process-global `region.agent-uploads` counter by design, and
        // `tests::one_agent_cannot_fill_every_upload_path` asserts its own
        // refusal is that counter's exact delta.
        let _proof = super::AGENT_UPLOAD_PROOF
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a current-thread runtime for the fuzz run");
        // The handle is what the fuzz worker thread carries; it is cheap to
        // clone and outlives every call made through it.
        let handle = runtime.handle();
        // Four agents: the per-agent caps (64 grants, 8 waiting uploads)
        // are bounds the handlers must keep, so one agent alone would stop
        // offering after the first batches. Rotating keeps the offer and
        // completion paths live for the whole run, and the refusals a full
        // agent draws are themselves covered.
        let agents: Vec<Uuid> = (1..=4u128)
            .map(|i| Uuid::from_u128(0x584_0000 + i))
            .collect();
        // A local bake for the fixture UUID the query corpus addresses. The
        // asset handler answers a region-cache hit before it asks the asset
        // service (`RegionAssetConnectorModule.Get`), so the corpus's valid
        // `texture_id` and `mesh_id` queries reach `slice_range` through
        // the cache instead of stopping at the 503 a missing asset service
        // returns, and the run stays network-free. The bytes are fuzz
        // input, not a decoded expectation; only the range slicer's own
        // structure is asserted below.
        let bakes = Arc::new(crate::viewer_bakes::BakeUploads::new());
        bakes.remember(crate::viewer_bakes::LocalAsset {
            id: Uuid::from_u128(0xba4e),
            name: "Baked Texture".to_owned(),
            type_code: 0,
            creator: Uuid::from_u128(1).to_string(),
            temporary: true,
            local: true,
            flags: 0,
            data: b"bake-body-0123456789-abcdef".to_vec(),
        });
        let caps = Arc::new(FetchCaps {
            inventory: None,
            assets: None,
            library: Library::absent(),
            bad: Mutex::new(Vec::new()),
            upload: Mutex::new(Vec::new()),
            routes: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            money: None,
            public_base: "http://127.0.0.1:9".into(),
        });
        let registry =
            ferroan_client::CapsRegistry::new("http://127.0.0.1:9/").expect("a local registry");
        caps.bind_uploader_routes(registry.uploader_routes());
        caps.bind_local_assets(Arc::clone(&bakes));
        for agent in &agents {
            registry
                .register_agent(&format!("/CAPS/{}/0000/", agent.simple()), *agent)
                .expect("each fuzz agent registers");
        }

        // corpus() fails the test itself when the oracle XML fixture tree
        // is missing or empty, so a pass always includes the oracle
        // captures alongside the synthetic bodies.
        let seeds = corpus();
        let queries = query_corpus();
        let ranges = range_corpus();
        // Answers that came back 206 Partial Content: the proof that
        // `slice_range` ran, asserted at the end of the test.
        let mut partial = 0usize;

        let ask = |agent: Uuid,
                   name: &'static str,
                   method: &'static str,
                   query: String,
                   range: Option<String>,
                   path: String,
                   body: Vec<u8>| CapExchange {
            name: name.to_owned(),
            path,
            method: method.to_owned(),
            query,
            range,
            body,
            agent_id: agent,
            peer: None,
        };
        // An unmutated offer for `agent`; the path it carries, when the
        // handler accepts it.
        let fresh_offer = |agent: Uuid| -> Option<String> {
            let offer = ask(
                agent,
                "NewFileAgentInventory",
                "POST",
                String::new(),
                None,
                "/seed".into(),
                offer_body("texture", 4),
            );
            let body_for_label = offer.body.clone();
            let answer = guarded_call(
                "offer",
                "NewFileAgentInventory",
                &body_for_label,
                worker_call(handle.clone(), &caps, offer),
            );
            offered_path(&answer)
        };

        // Every corpus document through every name, as it is, on its own
        // handler instance so the mutation loop starts with empty slots and
        // an empty grant list.
        {
            let corpus_caps = Arc::new(FetchCaps {
                inventory: None,
                assets: None,
                library: Library::absent(),
                bad: Mutex::new(Vec::new()),
                upload: Mutex::new(Vec::new()),
                routes: std::sync::OnceLock::new(),
                local: std::sync::OnceLock::new(),
                money: None,
                public_base: "http://127.0.0.1:9".into(),
            });
            let corpus_registry =
                ferroan_client::CapsRegistry::new("http://127.0.0.1:9/").expect("a registry");
            corpus_caps.bind_uploader_routes(corpus_registry.uploader_routes());
            corpus_caps.bind_local_assets(Arc::clone(&bakes));
            let agent = agents[0];
            corpus_registry
                .register_agent(&format!("/CAPS/{}/0000/", agent.simple()), agent)
                .expect("the corpus agent registers");
            for doc in &seeds {
                for name in NAMES {
                    let exchange = ask(
                        agent,
                        name,
                        "POST",
                        String::new(),
                        None,
                        "/seed".into(),
                        doc.clone(),
                    );
                    let answer = guarded_call(
                        "corpus",
                        name,
                        doc,
                        worker_call(handle.clone(), &corpus_caps, exchange),
                    );
                    let _ = answer;
                }
            }
            // The asset handler also reads the query and the range: every
            // query against the three selected ranges, once each. These
            // exchanges carry an empty body and read no corpus document,
            // so nesting them inside the document loop only repeated the
            // same calls once per document.
            for query in &queries {
                for range in [&ranges[0], &ranges[4], &ranges[7]] {
                    let exchange = ask(
                        agent,
                        "GetTexture",
                        "GET",
                        query.clone(),
                        (!range.is_empty()).then_some(range.clone()),
                        "/texture".into(),
                        Vec::new(),
                    );
                    let answer = guarded_call(
                        "corpus-query",
                        "GetTexture",
                        query.as_bytes(),
                        worker_call(handle.clone(), &corpus_caps, exchange),
                    );
                    if answer.status == StatusCode::PARTIAL_CONTENT {
                        partial += 1;
                    }
                    // The fixture query with a parseable range must reach
                    // `slice_range`: the local bake answers it, so the
                    // status is 206 and not the 503 a missing asset service
                    // would return before the slicer. Of the three selected
                    // ranges only `bytes=-5` parses into one here: the end
                    // of 0 in `bytes=0-0` is the full-body rule
                    // `ranges_follow_the_asset_handler` pins, and the huge
                    // start in `bytes=99999999999999999999-` does not fit
                    // an i32.
                    if query == &queries[0] && *range == ranges[4] {
                        assert_eq!(
                            answer.status,
                            StatusCode::PARTIAL_CONTENT,
                            "texture_id for the fixture bake with bytes=-5 \
                             must be served as partial content, not refused \
                             before the range slicer"
                        );
                    }
                }
            }
        }

        // Seeded mutations through one name each. Every fourth iteration is
        // an offer-and-completion pair on one rotating agent: the mutated
        // body posts to the path the unmutated offer of the same iteration
        // carries, so `upload_complete` runs against a live slot every time
        // the handler accepts the pair, and the completion revokes both the
        // slot and the grant, keeping the bounds clear for the next pair.
        // A refused pair (a full agent) is a covered refusal, not a skip.
        let mut rng = FuzzRng(FUZZ_SEED);
        let mut pending: Vec<(Uuid, String)> = Vec::new();
        // The query and range strings the asset branch mutates, collected
        // once before the loop: collecting them consumes no rng, so the
        // seeded stream is unchanged by the hoist.
        let query_seeds: Vec<Vec<u8>> = queries.iter().map(|q| q.as_bytes().to_vec()).collect();
        let range_seeds: Vec<Vec<u8>> = ranges.iter().map(|r| r.as_bytes().to_vec()).collect();
        for index in 0..FUZZ_ITERS {
            let base = &seeds[rng.below(seeds.len())];
            let body = mutate(&mut rng, base, &seeds);
            let pair = index % 4 == 3;
            let agent = agents[index / 4 % agents.len()];
            let exchange = if pair {
                let path = match pending.pop() {
                    Some((owner, path)) if owner == agent => Some(path),
                    _ => fresh_offer(agent),
                };
                match path {
                    Some(path) => {
                        // The upload completion of an earlier offer.
                        ask(agent, "", "POST", String::new(), None, path, body)
                    }
                    None => {
                        // The agent is full; the refusal is the coverage.
                        ask(agent, "", "POST", String::new(), None, "/seed".into(), body)
                    }
                }
            } else if rng.below(4) == 0 {
                // An asset fetch with a mutated query and range.
                let pick = rng.below(query_seeds.len());
                let query = mutate(&mut rng, &query_seeds[pick], &query_seeds);
                let pick = rng.below(range_seeds.len());
                let range = mutate(&mut rng, &range_seeds[pick], &range_seeds);
                let method = if rng.next_u64() & 1 == 0 {
                    "GET"
                } else {
                    "POST"
                };
                let name = NAMES[rng.below(NAMES.len())];
                ask(
                    agent,
                    name,
                    method,
                    String::from_utf8_lossy(&query).into_owned(),
                    Some(String::from_utf8_lossy(&range).into_owned()),
                    "/texture".into(),
                    body,
                )
            } else {
                let name = NAMES[rng.below(NAMES.len())];
                ask(
                    agent,
                    name,
                    "POST",
                    String::new(),
                    None,
                    "/seed".into(),
                    body,
                )
            };
            let label = format!("mutation #{index}");
            let body_for_label = exchange.body.clone();
            let offered_name = exchange.name.clone();
            let offer_agent = exchange.agent_id;
            let answer = guarded_call(
                &label,
                &offered_name,
                &body_for_label,
                worker_call(handle.clone(), &caps, exchange),
            );
            if answer.status == StatusCode::PARTIAL_CONTENT {
                partial += 1;
            }
            if offered_name == "NewFileAgentInventory"
                && let Some(path) = offered_path(&answer)
            {
                pending.push((offer_agent, path));
                // The handler bounds this list far lower; the harness
                // keeps at most one per agent so a pair always finds one.
                if pending.len() > agents.len() {
                    pending.remove(0);
                }
            }
        }
        // The run must actually reach the range slicer: at least one 206
        // Partial Content across the corpus and the mutations. Before the
        // fixture bake and the predicate fix this count was zero — every
        // valid query stopped at the 503 a missing asset service returns.
        assert!(
            partial > 0,
            "no asset fetch reached slice_range: zero 206 Partial Content \
             answers in the whole run"
        );
    }
}

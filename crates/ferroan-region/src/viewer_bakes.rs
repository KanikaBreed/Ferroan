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
//   Source/OpenSim.Region.ClientStack.LindenCaps/UploadBakedTextureModule.cs
//   Source/OpenSim.Capabilities/LLSDAssetUploadResponse.cs
//   Source/OpenSim.Capabilities/LLSDAssetUploadComplete.cs
//   Source/OpenSim.Capabilities/LLSDHelpers.cs
//   Source/OpenSim.Framework/AssetBase.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Two-stage `UploadBakedTexture` on the region seed.
//!
//! A POST returns an uploader URL. The second POST stores the body as a
//! temporary local asset. That id stays in this cache.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use ferroan_client::{CapAnswer, CapExchange, CapService, UploaderRoutes};
use ferroan_diag::{BAKES_LOCAL_ASSETS, BAKES_UPLOAD_BYTES, Kind};
use tokio::time::Instant;
use uuid::Uuid;

/// `OSHttpResponse`'s content type. Neither `UploadBakedTexture` nor
/// `BakedTextureUploader.process` sets one, so every answer carries it.
const DEFAULT_MIME: &str = "text/html;charset=UTF-8";
/// `BakedTextureUploader` timer interval.
const UPLOAD_LIFETIME: Duration = Duration::from_secs(30);
/// `SimpleBinaryHandler.MaxDataSize` on the baked uploader.
pub const MAX_UPLOAD_BYTES: usize = 6_000_000;
/// Temporary local bakes kept on this region. The oldest is dropped past this.
pub const MAX_LOCAL_ASSETS: usize = 64;
const NIL_INVENTORY: &str = "00000000-0000-0000-0000-000000000000";

/// One bake stored by the second POST. `Flags` stays 0. `AvatarBake` is unset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAsset {
    pub id: Uuid,
    pub name: String,
    pub type_code: i8,
    pub creator: String,
    pub temporary: bool,
    pub local: bool,
    pub flags: i32,
    pub data: Vec<u8>,
}

#[derive(Clone)]
struct Pending {
    agent: Uuid,
    peer: Option<IpAddr>,
    deadline: Instant,
}

/// Local bake uploads for one region. The asset service is not a field.
pub struct BakeUploads {
    routes: Mutex<Option<UploaderRoutes>>,
    pending: Mutex<HashMap<String, Pending>>,
    cache: Mutex<VecDeque<LocalAsset>>,
}

impl BakeUploads {
    pub fn new() -> Self {
        Self {
            routes: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            cache: Mutex::new(VecDeque::new()),
        }
    }

    pub fn bind_routes(&self, routes: UploaderRoutes) {
        *self
            .routes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(routes);
    }

    pub fn service(self: &Arc<Self>) -> CapService {
        let this = Arc::clone(self);
        Arc::new(move |exchange| {
            let this = Arc::clone(&this);
            Box::pin(async move { this.handle(exchange) })
        })
    }

    pub fn local_assets(&self) -> Vec<LocalAsset> {
        self.cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    /// The cached bake with this id, as `IAssetCache.Get` returns it.
    pub fn local_asset(&self, id: Uuid) -> Option<LocalAsset> {
        self.cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .find(|kept| kept.id == id)
            .cloned()
    }

    fn handle(&self, exchange: CapExchange) -> CapAnswer {
        let now = Instant::now();
        self.sweep(now);
        match exchange.name.as_str() {
            "UploadBakedTexture" => self.offer(&exchange, now, Uuid::new_v4()),
            "UploadBakedTextureBody" => self.finish_upload(&exchange, Uuid::new_v4()),
            _ => CapAnswer::miss(),
        }
    }

    fn offer(&self, exchange: &CapExchange, now: Instant, id: Uuid) -> CapAnswer {
        // `UploadBakedTexture` answers any other method 404 from its own handler.
        if exchange.method != "POST" {
            return status(StatusCode::NOT_FOUND, Vec::new());
        }
        let Some(routes) = self.routes() else {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        };
        let path = format!("/{id}-BK");
        if !routes.grant_baked(exchange.agent_id, &path) {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        }
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(
                path.clone(),
                Pending {
                    agent: exchange.agent_id,
                    peer: exchange.peer,
                    deadline: now + UPLOAD_LIFETIME,
                },
            );
        let uploader = format!("{}{path}", routes.base_url());
        status(StatusCode::OK, offer_xml(&uploader))
    }

    fn finish_upload(&self, exchange: &CapExchange, id: Uuid) -> CapAnswer {
        let routes = self.routes();
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(slot) = pending.get(&exchange.path).cloned() else {
            return CapAnswer::miss();
        };
        // `SimpleBinaryHandler.Handle` answers another method 404 and keeps
        // the uploader.
        if exchange.method != "POST" {
            return status(StatusCode::NOT_FOUND, Vec::new());
        }
        // `SimpleBinaryHandler.Handle` answers 400 for an empty body before
        // `process`, and the uploader stays registered.
        if exchange.body.is_empty() {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        }
        if exchange.body.len() > MAX_UPLOAD_BYTES {
            ferroan_diag::refuse(
                BAKES_UPLOAD_BYTES,
                Kind::Hard,
                MAX_UPLOAD_BYTES as u64,
                exchange.body.len() as u64,
                "bakes",
            );
            return status(StatusCode::PAYLOAD_TOO_LARGE, Vec::new());
        }
        pending.remove(&exchange.path);
        drop(pending);
        if let Some(routes) = &routes {
            routes.revoke_baked(slot.agent, &exchange.path);
        }
        let allowed = match (slot.peer, exchange.peer) {
            (Some(stored), Some(request)) => same_uploader_address(stored, request),
            _ => false,
        };
        if !allowed {
            return status(StatusCode::UNAUTHORIZED, Vec::new());
        }
        let asset = LocalAsset {
            id,
            name: "Baked Texture".to_owned(),
            type_code: 0,
            creator: exchange.agent_id.to_string(),
            temporary: true,
            local: true,
            flags: 0,
            data: exchange.body.clone(),
        };
        let id_text = asset.id.to_string();
        self.remember(asset);
        status(StatusCode::OK, complete_xml(&id_text))
    }

    pub(crate) fn remember(&self, asset: LocalAsset) {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if cache.iter().any(|kept| kept.id == asset.id) {
            return;
        }
        if cache.len() >= MAX_LOCAL_ASSETS {
            cache.pop_front();
            ferroan_diag::drop_bound(
                BAKES_LOCAL_ASSETS,
                Kind::Hard,
                MAX_LOCAL_ASSETS as u64,
                (MAX_LOCAL_ASSETS as u64).saturating_add(1),
                "bakes",
            );
        }
        cache.push_back(asset);
    }

    fn sweep(&self, now: Instant) {
        let routes = self.routes();
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let expired: Vec<(String, Uuid)> = pending
            .iter()
            .filter(|(_, slot)| now >= slot.deadline)
            .map(|(path, slot)| (path.clone(), slot.agent))
            .collect();
        for (path, agent) in expired {
            pending.remove(&path);
            if let Some(routes) = &routes {
                routes.revoke_baked(agent, &path);
            }
        }
    }

    fn routes(&self) -> Option<UploaderRoutes> {
        self.routes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

impl Default for BakeUploads {
    fn default() -> Self {
        Self::new()
    }
}

/// `IPAddress.Equals` for the address stored at the offer and the address on the upload.
/// This pin's `IPAddress` does not treat an IPv4 address as its IPv4-mapped IPv6 form.
pub fn same_uploader_address(stored: IpAddr, request: IpAddr) -> bool {
    stored == request
}

/// Try the bake handler, then the inventory and asset handler.
pub fn compose(primary: CapService, fallback: CapService) -> CapService {
    Arc::new(move |exchange| {
        let primary = Arc::clone(&primary);
        let fallback = Arc::clone(&fallback);
        Box::pin(async move {
            let first = primary(exchange.clone()).await;
            if first.handled {
                first
            } else {
                fallback(exchange).await
            }
        })
    })
}

/// `LLSDHelpers.SerialiseLLSDReply` of `LLSDAssetUploadResponse`.
pub fn offer_xml(uploader: &str) -> Vec<u8> {
    format!(
        "<llsd><map><key>uploader</key><string>{}</string><key>state</key><string>upload</string><key>upload_price</key><integer>0</integer></map></llsd>",
        xml_text(uploader)
    )
    .into_bytes()
}

/// `LLSDHelpers.SerialiseLLSDReply` of `LLSDAssetUploadComplete`.
pub fn complete_xml(asset_id: &str) -> Vec<u8> {
    format!(
        "<llsd><map><key>new_asset</key><string>{}</string><key>new_inventory_item</key><uuid>{NIL_INVENTORY}</uuid><key>state</key><string>complete</string><key>new_next_owner_mask</key><integer>0</integer><key>new_group_mask</key><integer>0</integer><key>new_everyone_mask</key><integer>0</integer><key>inventory_item_flags</key><integer>0</integer></map></llsd>",
        xml_text(asset_id)
    )
    .into_bytes()
}

fn xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn status(status: StatusCode, body: Vec<u8>) -> CapAnswer {
    CapAnswer {
        handled: true,
        status,
        content_type: DEFAULT_MIME.to_owned(),
        body,
        content_range: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_client::{CapGrantSet, CapTarget, CapsRegistry};
    use std::net::SocketAddr;

    fn fixture() -> serde_json::Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/viewer-bakes/cases.json"
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn agent() -> Uuid {
        Uuid::from_u128(1)
    }

    fn bound() -> (Arc<BakeUploads>, CapsRegistry) {
        let registry =
            CapsRegistry::with_grants("http://127.0.0.1:9000", CapGrantSet::default(), None)
                .unwrap();
        registry
            .register_agent("/CAPS/viewer-bakes0000/", agent())
            .unwrap();
        let uploads = Arc::new(BakeUploads::new());
        uploads.bind_routes(registry.uploader_routes());
        (uploads, registry)
    }

    fn exchange(
        name: &str,
        path: &str,
        method: &str,
        peer: Option<IpAddr>,
        body: Vec<u8>,
    ) -> CapExchange {
        CapExchange {
            name: name.to_owned(),
            path: path.to_owned(),
            method: method.to_owned(),
            query: String::new(),
            range: None,
            body,
            agent_id: agent(),
            peer,
        }
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn hits(id: &str, action: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    /// Each case is `UploadBakedTextureModule.RegisterCaps`, the cap's handler
    /// and the `SimpleBinaryHandler` that calls `BakedTextureUploader.process`,
    /// run in process at the pin. The same two requests go through
    /// [`BakeUploads`] here.
    #[tokio::test]
    async fn every_pinned_upload_case_replays_through_the_handlers() {
        use sha2::{Digest, Sha256};
        let document = fixture();
        let upload = &document["upload"];
        assert_eq!(
            upload["max_bytes"].as_u64().unwrap(),
            MAX_UPLOAD_BYTES as u64
        );
        let cases = upload["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 8);
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let (uploads, _registry) = bound();
            let path_id = Uuid::from_u128(0x11);
            let offer = uploads.offer(
                &exchange(
                    "UploadBakedTexture",
                    "/seed",
                    case["offer_method"].as_str().unwrap(),
                    Some(ip(case["offer_from"].as_str().unwrap())),
                    Vec::new(),
                ),
                Instant::now(),
                path_id,
            );
            assert_eq!(
                offer.status.as_u16() as u64,
                case["offer_status"].as_u64().unwrap(),
                "{name}"
            );
            let added = uploads.pending.lock().unwrap().len() as u64;
            assert_eq!(added, case["uploaders_added"].as_u64().unwrap(), "{name}");
            let Some(offer_body) = case["offer_body"].as_str() else {
                assert!(offer.body.is_empty(), "{name}");
                continue;
            };
            let uploader = format!("http://127.0.0.1:9000/{path_id}-BK");
            assert_eq!(
                String::from_utf8(offer.body)
                    .unwrap()
                    .replace(&uploader, "http://127.0.0.1:9000/UPLOADER-BK"),
                offer_body,
                "{name}"
            );
            assert_eq!(
                case["max_data_size"].as_u64().unwrap(),
                MAX_UPLOAD_BYTES as u64,
                "{name}"
            );
            let length = case["body_len"].as_u64().unwrap() as usize;
            let body = if length == 9 {
                b"bake-body".to_vec()
            } else {
                vec![0; length]
            };
            let digest: String = Sha256::digest(&body)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            assert_eq!(digest, case["body_sha256"].as_str().unwrap(), "{name}");
            let path = format!("/{path_id}-BK");
            let new_id = Uuid::from_u128(0x22);
            let done = uploads.finish_upload(
                &exchange(
                    "UploadBakedTextureBody",
                    &path,
                    case["upload_method"].as_str().unwrap(),
                    Some(ip(case["upload_from"].as_str().unwrap())),
                    body.clone(),
                ),
                new_id,
            );
            assert!(done.handled, "{name}");
            assert_eq!(
                done.status.as_u16() as u64,
                case["upload_status"].as_u64().unwrap(),
                "{name}"
            );
            let kept = uploads.pending.lock().unwrap().contains_key(&path);
            assert_eq!(kept, case["uploader_kept"].as_bool().unwrap(), "{name}");
            match case["upload_body"].as_str() {
                Some(expected) => assert_eq!(
                    String::from_utf8(done.body)
                        .unwrap()
                        .replace(&new_id.to_string(), "00000000-0000-0000-0000-00000000ba4e"),
                    expected,
                    "{name}"
                ),
                None => assert!(done.body.is_empty(), "{name}"),
            }
            let stored = uploads.local_assets();
            assert_eq!(
                stored.len() as u64,
                case["cached"].as_u64().unwrap(),
                "{name}"
            );
            if let Some(asset) = case.get("asset") {
                let kept = &stored[0];
                assert_eq!(kept.id, new_id, "{name}");
                assert_eq!(kept.name, asset["name"].as_str().unwrap(), "{name}");
                assert_eq!(asset["description"].as_str().unwrap(), "", "{name}");
                assert_eq!(kept.type_code as i64, asset["type"].as_i64().unwrap());
                assert_eq!(kept.temporary, asset["temporary"].as_bool().unwrap());
                assert_eq!(kept.local, asset["local"].as_bool().unwrap());
                assert_eq!(kept.flags as i64, asset["flags"].as_i64().unwrap());
                assert_eq!(kept.creator, asset["creator"].as_str().unwrap());
                assert_eq!(kept.creator, agent().to_string());
                assert_eq!(kept.data, body, "{name}");
                assert!(!asset["replace"].as_bool().unwrap());
                assert_eq!(uploads.local_asset(new_id).as_ref(), Some(kept));
            }
        }
        for row in upload["addresses"].as_array().unwrap() {
            let stored = ip(row["stored"].as_str().unwrap());
            let request = ip(row["request"].as_str().unwrap());
            assert_eq!(
                same_uploader_address(stored, request),
                row["equal"].as_bool().unwrap(),
                "{} vs {}",
                row["stored"],
                row["request"]
            );
        }
    }

    #[tokio::test]
    async fn a_same_address_upload_is_a_temporary_local_asset() {
        let (uploads, _registry) = bound();
        let id = Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap();
        let path_id = Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap();
        let peer = Some(ip("127.0.0.1"));
        let offer = uploads.offer(
            &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
            Instant::now(),
            path_id,
        );
        assert_eq!(offer.status, StatusCode::OK);
        assert_eq!(
            offer.body,
            offer_xml("http://127.0.0.1:9000/11111111-1111-4111-8111-111111111111-BK")
        );
        let path = "/11111111-1111-4111-8111-111111111111-BK";
        let body = b"bake-body".to_vec();
        let done = uploads.finish_upload(
            &exchange("UploadBakedTextureBody", path, "POST", peer, body.clone()),
            id,
        );
        assert_eq!(done.status, StatusCode::OK);
        assert_eq!(done.body, complete_xml(&id.to_string()));
        let stored = uploads.local_assets();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, id);
        assert_eq!(stored[0].data, body);
        assert_eq!(stored[0].name, "Baked Texture");
        assert!(stored[0].temporary && stored[0].local);
        assert_eq!(stored[0].flags, 0);
        assert_eq!(stored[0].type_code, 0);
        assert_eq!(stored[0].creator, agent().to_string());
        let again = uploads.finish_upload(
            &exchange("UploadBakedTextureBody", path, "POST", peer, body),
            id,
        );
        assert!(!again.handled);
    }

    #[tokio::test]
    async fn a_different_address_stores_nothing_and_consumes_the_path() {
        let (uploads, _registry) = bound();
        let path_id = Uuid::from_u128(9);
        uploads.offer(
            &exchange(
                "UploadBakedTexture",
                "/seed",
                "POST",
                Some(ip("127.0.0.1")),
                Vec::new(),
            ),
            Instant::now(),
            path_id,
        );
        let path = format!("/{path_id}-BK");
        let denied = uploads.finish_upload(
            &exchange(
                "UploadBakedTextureBody",
                &path,
                "POST",
                Some(ip("127.0.0.2")),
                b"bake-body".to_vec(),
            ),
            Uuid::from_u128(10),
        );
        assert_eq!(denied.status, StatusCode::UNAUTHORIZED);
        assert!(uploads.local_assets().is_empty());
        let gone = uploads.finish_upload(
            &exchange(
                "UploadBakedTextureBody",
                &path,
                "POST",
                Some(ip("127.0.0.1")),
                b"bake-body".to_vec(),
            ),
            Uuid::from_u128(11),
        );
        assert!(!gone.handled);
    }

    #[tokio::test]
    async fn a_missing_peer_is_refused() {
        let (uploads, _registry) = bound();
        let path_id = Uuid::from_u128(12);
        uploads.offer(
            &exchange("UploadBakedTexture", "/seed", "POST", None, Vec::new()),
            Instant::now(),
            path_id,
        );
        let path = format!("/{path_id}-BK");
        let denied = uploads.finish_upload(
            &exchange(
                "UploadBakedTextureBody",
                &path,
                "POST",
                Some(ip("127.0.0.1")),
                b"x".to_vec(),
            ),
            Uuid::from_u128(13),
        );
        assert_eq!(denied.status, StatusCode::UNAUTHORIZED);
        assert!(uploads.local_assets().is_empty());
    }

    #[tokio::test]
    async fn an_oversized_body_leaves_the_uploader_in_place() {
        let (uploads, _registry) = bound();
        let path_id = Uuid::from_u128(14);
        let peer = Some(ip("10.0.0.1"));
        uploads.offer(
            &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
            Instant::now(),
            path_id,
        );
        let path = format!("/{path_id}-BK");
        let before = hits(BAKES_UPLOAD_BYTES, "refuse");
        let too_big = uploads.finish_upload(
            &exchange(
                "UploadBakedTextureBody",
                &path,
                "POST",
                peer,
                vec![1; MAX_UPLOAD_BYTES + 1],
            ),
            Uuid::from_u128(15),
        );
        assert_eq!(too_big.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert!(hits(BAKES_UPLOAD_BYTES, "refuse") > before);
        assert!(uploads.local_assets().is_empty());
        let done = uploads.finish_upload(
            &exchange(
                "UploadBakedTextureBody",
                &path,
                "POST",
                peer,
                b"ok".to_vec(),
            ),
            Uuid::from_u128(16),
        );
        assert_eq!(done.status, StatusCode::OK);
        assert_eq!(uploads.local_assets()[0].data, b"ok");
    }

    #[tokio::test]
    async fn an_empty_body_is_refused_and_the_uploader_stays() {
        let (uploads, _registry) = bound();
        let path_id = Uuid::from_u128(18);
        let peer = Some(ip("10.0.0.8"));
        uploads.offer(
            &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
            Instant::now(),
            path_id,
        );
        let path = format!("/{path_id}-BK");
        let empty = uploads.finish_upload(
            &exchange("UploadBakedTextureBody", &path, "POST", peer, Vec::new()),
            Uuid::from_u128(19),
        );
        assert_eq!(empty.status, StatusCode::BAD_REQUEST);
        assert!(uploads.local_assets().is_empty());
        let done = uploads.finish_upload(
            &exchange(
                "UploadBakedTextureBody",
                &path,
                "POST",
                peer,
                b"ok".to_vec(),
            ),
            Uuid::from_u128(20),
        );
        assert_eq!(done.status, StatusCode::OK);
        assert_eq!(uploads.local_assets()[0].data, b"ok");
    }

    #[tokio::test(start_paused = true)]
    async fn the_uploader_expires_after_thirty_seconds() {
        let (uploads, _registry) = bound();
        let path_id = Uuid::from_u128(17);
        let peer = Some(ip("127.0.0.1"));
        uploads.offer(
            &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
            Instant::now(),
            path_id,
        );
        tokio::time::advance(UPLOAD_LIFETIME).await;
        let path = format!("/{path_id}-BK");
        let expired = uploads.handle(exchange(
            "UploadBakedTextureBody",
            &path,
            "POST",
            peer,
            b"late".to_vec(),
        ));
        assert!(!expired.handled);
        assert!(uploads.local_assets().is_empty());
    }

    #[tokio::test]
    async fn a_get_does_not_open_or_consume_an_uploader() {
        let (uploads, _registry) = bound();
        let opened = uploads.offer(
            &exchange(
                "UploadBakedTexture",
                "/seed",
                "GET",
                Some(ip("127.0.0.1")),
                Vec::new(),
            ),
            Instant::now(),
            Uuid::from_u128(18),
        );
        assert!(opened.handled);
        assert_eq!(opened.status, StatusCode::NOT_FOUND);
        assert_eq!(opened.content_type, DEFAULT_MIME);
        assert!(uploads.pending.lock().unwrap().is_empty());
        let path_id = Uuid::from_u128(19);
        let peer = Some(ip("127.0.0.1"));
        uploads.offer(
            &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
            Instant::now(),
            path_id,
        );
        let path = format!("/{path_id}-BK");
        let skipped = uploads.finish_upload(
            &exchange("UploadBakedTextureBody", &path, "GET", peer, Vec::new()),
            Uuid::from_u128(20),
        );
        assert!(skipped.handled);
        assert_eq!(skipped.status, StatusCode::NOT_FOUND);
        let done = uploads.finish_upload(
            &exchange(
                "UploadBakedTextureBody",
                &path,
                "POST",
                peer,
                b"kept".to_vec(),
            ),
            Uuid::from_u128(21),
        );
        assert_eq!(done.status, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_grant_failure_answers_400_and_leaves_no_uploader() {
        let uploads = BakeUploads::new();
        let denied = uploads.offer(
            &exchange(
                "UploadBakedTexture",
                "/seed",
                "POST",
                Some(ip("127.0.0.1")),
                Vec::new(),
            ),
            Instant::now(),
            Uuid::from_u128(22),
        );
        assert_eq!(denied.status, StatusCode::BAD_REQUEST);
        let (uploads, _registry) = bound();
        let id = Uuid::from_u128(23);
        let peer = Some(ip("127.0.0.1"));
        assert_eq!(
            uploads
                .offer(
                    &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
                    Instant::now(),
                    id,
                )
                .status,
            StatusCode::OK
        );
        let collided = uploads.offer(
            &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
            Instant::now(),
            id,
        );
        assert_eq!(collided.status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_repeated_id_keeps_the_first_bytes() {
        let (uploads, _registry) = bound();
        let peer = Some(ip("127.0.0.1"));
        let asset = Uuid::from_u128(24);
        for (path_id, body) in [(25u128, &b"one"[..]), (26, &b"two"[..])] {
            let path_id = Uuid::from_u128(path_id);
            uploads.offer(
                &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
                Instant::now(),
                path_id,
            );
            let done = uploads.finish_upload(
                &exchange(
                    "UploadBakedTextureBody",
                    &format!("/{path_id}-BK"),
                    "POST",
                    peer,
                    body.to_vec(),
                ),
                asset,
            );
            assert_eq!(done.status, StatusCode::OK);
        }
        let stored = uploads.local_assets();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].data, b"one");
    }

    #[tokio::test]
    async fn the_local_cache_drops_the_oldest_bake_past_sixty_four() {
        let (uploads, _registry) = bound();
        let peer = Some(ip("127.0.0.1"));
        let before = hits(BAKES_LOCAL_ASSETS, "drop");
        let mut first = Uuid::nil();
        for index in 0..MAX_LOCAL_ASSETS + 1 {
            let path_id = Uuid::from_u128(1000 + index as u128);
            let asset = Uuid::from_u128(2000 + index as u128);
            if index == 0 {
                first = asset;
            }
            uploads.offer(
                &exchange("UploadBakedTexture", "/seed", "POST", peer, Vec::new()),
                Instant::now(),
                path_id,
            );
            let done = uploads.finish_upload(
                &exchange(
                    "UploadBakedTextureBody",
                    &format!("/{path_id}-BK"),
                    "POST",
                    peer,
                    vec![index as u8],
                ),
                asset,
            );
            assert_eq!(done.status, StatusCode::OK);
        }
        let stored = uploads.local_assets();
        assert_eq!(stored.len(), MAX_LOCAL_ASSETS);
        assert!(stored.iter().all(|asset| asset.id != first));
        assert_eq!(stored.last().unwrap().data, vec![MAX_LOCAL_ASSETS as u8]);
        assert!(hits(BAKES_LOCAL_ASSETS, "drop") > before);
    }

    #[tokio::test]
    async fn the_seed_upload_from_one_address_stores_the_body() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let base = format!("http://{address}");
        let mut grants = CapGrantSet::default();
        grants.grant("UploadBakedTexture", CapTarget::Local);
        let uploads = Arc::new(BakeUploads::new());
        let registry = CapsRegistry::with_grants(&base, grants, Some(uploads.service())).unwrap();
        let viewer = agent();
        registry
            .register_agent(&format!("/CAPS/{viewer}0000/"), viewer)
            .unwrap();
        uploads.bind_routes(registry.uploader_routes());
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                registry
                    .router()
                    .into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        let client = reqwest::Client::new();
        let seed = format!("{base}/CAPS/{viewer}0000/");
        let mut names = ferroan_llsd::Llsd::new_array();
        names.push(ferroan_llsd::Llsd::String("UploadBakedTexture".to_owned()));
        let posted = client
            .post(&seed)
            .header("content-type", "application/llsd+xml")
            .body(ferroan_llsd::to_xml(&names))
            .send()
            .await
            .unwrap();
        assert_eq!(posted.status(), reqwest::StatusCode::OK);
        let seed_body = posted.bytes().await.unwrap();
        let map = ferroan_llsd::from_xml(&seed_body).unwrap();
        let cap = map.get("UploadBakedTexture").as_str().to_owned();
        assert!(cap.starts_with(&base));
        let offered = client.post(&cap).body(Vec::new()).send().await.unwrap();
        assert_eq!(offered.status(), reqwest::StatusCode::OK);
        let offer = offered.text().await.unwrap();
        assert!(offer.contains("upload"));
        let uploader = offer
            .split("<string>")
            .nth(1)
            .unwrap()
            .split("</string>")
            .next()
            .unwrap();
        assert!(uploader.ends_with("-BK"));
        let stored = client
            .post(uploader)
            .body(b"bake-body".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(stored.status(), reqwest::StatusCode::OK);
        let complete = stored.text().await.unwrap();
        assert!(complete.contains("complete"));
        assert!(complete.contains(NIL_INVENTORY));
        let assets = uploads.local_assets();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].data, b"bake-body");
        assert!(complete.contains(&assets[0].id.to_string()));
        let again = client
            .post(uploader)
            .body(b"nope".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(again.status(), reqwest::StatusCode::NOT_FOUND);
        // The viewer's second stage is `application/octet-stream`. With no
        // handler left, `BaseHttpServer` answers it 200 with no body.
        let binary = client
            .post(uploader)
            .header("content-type", "application/octet-stream")
            .body(b"nope".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(binary.status(), reqwest::StatusCode::OK);
        assert_eq!(
            binary
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some(DEFAULT_MIME)
        );
        assert!(binary.bytes().await.unwrap().is_empty());
        assert_eq!(uploads.local_assets().len(), 1);
    }
}

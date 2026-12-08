// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs 1–29. The full
// Halcyon terms are also in licenses/Halcyon.txt.
//
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Cite OpenMetaverse.Types/Enums.cs (InventoryType.LSL). The full terms are
// also in licenses/OpenMetaverse-BSD-3-Clause.txt.
//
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
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//   Source/OpenSim.Framework/TaskInventoryItem.cs
//   Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse.Types/Enums.cs (InventoryType.LSL)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// The walk follows the scene inventory files, the running-flag gate and the
// missing-asset skip the scene's `CreateScriptInstance` and the scheduler
// name. The C# sources are not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The fresh region start: every loaded prim's LSL item.
//!
//! `Scene.CreateScriptInstances` at the pin walks every stored group's
//! parts and offers each `InventoryType.LSL` item to the engine with
//! `StateSource.RegionStart` and no `PostOnRez`. This module is the walk
//! and the fetch: an item whose `ScriptRunning` flag is on is fetched from
//! the asset service and handed to the frame, which compiles and starts it.
//! A stopped item is not fetched and not started. A fetch failure skips the
//! item, as the pin's `CreateScriptInstance` does: `StoreScriptError`
//! "asset ID {0} could not be found", and the item does not start.
//!
//! Until Phase 5 supplies parcel script rules, the parcel answer is that
//! the parcel allows the script. The frame's own `parcel_allows` argument
//! is where a test supplies another answer.
//!
//! The walk is sequential and bounded by the stored groups the region
//! admitted at startup. Each asset body is capped at 16 MiB by
//! [`AssetClient`], and the frame refuses an oversize source before it is
//! copied. No thread is spawned per item.

use ferroan_scene::{INV_TYPE_LSL, RegionScriptItem, RegionScriptOutcome, TerrainFrame};
use uuid::Uuid;

use crate::remote_asset::AssetClient;

/// One item's record at the fresh region start, in walk order.
#[derive(Debug)]
pub struct RegionStartRecord {
    /// The part `uuid` that stores the item.
    pub part_id: Uuid,
    /// `TaskInventoryItem.ItemID`.
    pub item_id: Uuid,
    /// `TaskInventoryItem.AssetID`, the script asset.
    pub asset_id: Uuid,
    /// What the frame answered.
    pub outcome: RegionScriptOutcome,
}

/// Walk the stored groups and start every loaded prim's LSL item.
///
/// An item whose `ScriptRunning` flag is off is recorded
/// [`RegionScriptOutcome::Stopped`] without a fetch: the flag gates the
/// fetch as well as the start, a recorded deviation from the pin, where
/// the engine fetches and compiles before the flag check. The flag is
/// never stored, so a loaded item is always running.
///
/// A fetch failure, an empty asset, or no asset service at all is recorded
/// [`RegionScriptOutcome::MissingAsset`]. Each fetched source goes to
/// [`TerrainFrame::start_region_script`] with the parcel's answer: the
/// parcel allows the script until Phase 5 supplies parcel script rules.
pub async fn start_loaded_scripts(
    frame: &TerrainFrame,
    assets: Option<&AssetClient>,
) -> Vec<RegionStartRecord> {
    let mut records = Vec::new();
    for group in frame.stored_groups().iter() {
        for part in &group.parts {
            for item in &part.items {
                if item.inv_type != INV_TYPE_LSL {
                    continue;
                }
                let offer = RegionScriptItem {
                    item_id: item.item_id,
                    part_id: part.uuid,
                    asset_id: item.asset_id,
                };
                if !item.running {
                    records.push(RegionStartRecord {
                        part_id: part.uuid,
                        item_id: item.item_id,
                        asset_id: item.asset_id,
                        outcome: RegionScriptOutcome::Stopped,
                    });
                    continue;
                }
                let source = match assets {
                    Some(client) => client.get(item.asset_id).await.ok().flatten(),
                    None => None,
                };
                let outcome = match source {
                    Some(asset) if !asset.data.is_empty() => {
                        match frame.start_region_script(offer, &asset.data, true) {
                            Ok(pending) => pending.wait().await.unwrap_or_else(|error| {
                                RegionScriptOutcome::Refused(error.to_string())
                            }),
                            Err(error) => RegionScriptOutcome::Refused(error.to_string()),
                        }
                    }
                    _ => RegionScriptOutcome::MissingAsset,
                };
                records.push(RegionStartRecord {
                    part_id: part.uuid,
                    item_id: item.item_id,
                    asset_id: item.asset_id,
                    outcome,
                });
            }
        }
    }
    records
}

/// The region-start log: one line per outcome, then the total. A missing
/// asset carries the pin's `StoreScriptError` text.
pub fn log_summary(records: &[RegionStartRecord]) {
    let mut started = 0usize;
    let mut paused = 0usize;
    let mut stopped = 0usize;
    let mut missing = 0usize;
    let mut refused = 0usize;
    for record in records {
        match &record.outcome {
            RegionScriptOutcome::Started {
                ran_state_entry,
                ran_changed,
                says,
                says_truncated,
            } => {
                started += 1;
                tracing::debug!(
                    "ferroan-region: region start: item {} state_entry={ran_state_entry} changed={ran_changed} says={}{}",
                    record.item_id,
                    says.len(),
                    if *says_truncated { " (truncated)" } else { "" },
                );
            }
            RegionScriptOutcome::Paused {
                queued_state_entry,
                queued_changed,
            } => {
                paused += 1;
                tracing::info!(
                    "ferroan-region: region start: item {} paused by the parcel, events queued (state_entry={queued_state_entry} changed={queued_changed})",
                    record.item_id,
                );
            }
            RegionScriptOutcome::Stopped => {
                stopped += 1;
            }
            RegionScriptOutcome::MissingAsset => {
                missing += 1;
                tracing::warn!(
                    "ferroan-region: region start: asset ID {} could not be found for item {}",
                    record.asset_id,
                    record.item_id,
                );
            }
            RegionScriptOutcome::Refused(reason) => {
                refused += 1;
                tracing::warn!(
                    "ferroan-region: region start: item {} refused: {reason}",
                    record.item_id,
                );
            }
        }
    }
    if !records.is_empty() {
        tracing::info!(
            "ferroan-region: region start: {} started, {} paused, {} stopped, {} missing assets, {} refused",
            started,
            paused,
            stopped,
            missing,
            refused,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Path;
    use axum::http::{StatusCode, header};
    use axum::response::IntoResponse;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// The mock asset service: each id's body is its asset document, the
    /// same encoding the region's own store writes. The counter records
    /// every fetch, so a test can see which items were fetched at all.
    async fn mock_assets(
        bodies: HashMap<Uuid, Vec<u8>>,
    ) -> (String, Arc<Mutex<Vec<Uuid>>>, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fetched: Arc<Mutex<Vec<Uuid>>> = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&fetched);
        let app = axum::Router::new().route(
            "/assets/{id}",
            axum::routing::get(move |Path(id): Path<String>| {
                let bodies = bodies.clone();
                let seen = Arc::clone(&seen);
                async move {
                    let Ok(asset_id) = Uuid::parse_str(&id) else {
                        return StatusCode::NOT_FOUND.into_response();
                    };
                    seen.lock().unwrap().push(asset_id);
                    match bodies.get(&asset_id) {
                        Some(body) => (
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "text/xml")],
                            body.clone(),
                        )
                            .into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                }
            }),
        );
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (base, fetched, task)
    }

    fn asset_body(id: Uuid, data: &[u8]) -> Vec<u8> {
        ferroan_services::encode_asset(&ferroan_services::Asset {
            id,
            name: "script".to_owned(),
            description: String::new(),
            type_code: 10,
            local: false,
            temporary: false,
            creator_id: Uuid::nil().to_string(),
            flags: 0,
            data: data.to_vec(),
            upload_attempts: 0,
        })
    }

    fn lsl_item(item_id: Uuid, asset_id: Uuid, running: bool) -> ferroan_scene::InventoryItem {
        ferroan_scene::InventoryItem {
            item_id,
            parent_part_id: Uuid::nil(),
            asset_id,
            parent_id: Uuid::nil(),
            inv_type: INV_TYPE_LSL,
            asset_type: 7,
            name: "script".to_owned(),
            description: String::new(),
            creation_date: 0,
            creator_id: Uuid::nil().to_string(),
            xml_creator_data: None,
            owner_id: Uuid::nil(),
            last_owner_id: Uuid::nil(),
            group_id: Uuid::nil(),
            next_permissions: 0,
            current_permissions: 0,
            base_permissions: 0,
            everyone_permissions: 0,
            group_permissions: 0,
            flags: 0,
            experience_id: Uuid::nil(),
            running,
        }
    }

    /// A fresh region start fetches each running item's asset and starts
    /// it, skips a stopped item without fetching it, and records a missing
    /// asset as the pin's `StoreScriptError` skips it.
    #[tokio::test]
    async fn a_fresh_region_start_fetches_and_starts_each_running_item() {
        let source = b"default { state_entry() { llSay(0, \"entered\"); } changed(integer change) { llSay(1, (string)change); } }";
        let running_asset = Uuid::from_u128(51);
        let missing_asset = Uuid::from_u128(52);
        let stopped_asset = Uuid::from_u128(53);
        let mut bodies = HashMap::new();
        bodies.insert(running_asset, asset_body(running_asset, source));
        let (base, fetched, server) = mock_assets(bodies).await;

        let part_id = Uuid::from_u128(61);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_id;
        part.owner_id = Uuid::from_u128(62);
        part.items
            .push(lsl_item(Uuid::from_u128(71), running_asset, true));
        part.items
            .push(lsl_item(Uuid::from_u128(72), stopped_asset, false));
        part.items
            .push(lsl_item(Uuid::from_u128(73), missing_asset, true));
        let frame = TerrainFrame::with_objects(
            None,
            Arc::new(vec![ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
        )
        .unwrap();

        let http = reqwest::Client::new();
        let assets = AssetClient::new(&base, http).unwrap();
        let records = start_loaded_scripts(&frame, Some(&assets)).await;
        server.abort();

        assert_eq!(records.len(), 3);
        assert_eq!(records[0].item_id, Uuid::from_u128(71));
        match &records[0].outcome {
            RegionScriptOutcome::Started {
                ran_state_entry,
                ran_changed,
                says,
                says_truncated,
            } => {
                assert!(ran_state_entry);
                assert!(ran_changed);
                assert!(!says_truncated);
                assert_eq!(says.len(), 2);
                assert_eq!(says[0].channel, 0);
                assert_eq!(says[0].message, b"entered");
                assert_eq!(says[1].channel, 1);
                assert_eq!(says[1].message, b"1024");
            }
            other => panic!("the running item did not start: {other:?}"),
        }
        assert_eq!(records[1].outcome, RegionScriptOutcome::Stopped);
        assert_eq!(records[2].outcome, RegionScriptOutcome::MissingAsset);
        // The stopped item was never fetched; the running and missing items
        // were, in walk order.
        assert_eq!(*fetched.lock().unwrap(), vec![running_asset, missing_asset]);
    }
}

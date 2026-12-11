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
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//   Source/OpenSim.Region.CoreModules/Avatar/Chat/ChatModule.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse.Types/Enums.cs (InventoryType.LSL)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// The walk follows the scene inventory files, the running-flag gate, the
// stored `DisableScripts` gate and the missing-asset skip the scene's
// `CreateScriptInstance` and the scheduler name, the `llSay`-to-scene-chat
// path the engine's `LSLSystemAPI` names, and `ChatModule`'s check of each
// present avatar when a say is made. The C# sources are not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The fresh region start: every loaded prim's LSL item.
//!
//! `Scene.CreateScriptInstances` at the pin walks every stored group's
//! parts and offers each `InventoryType.LSL` item to the engine with
//! `StateSource.RegionStart` and no `PostOnRez`. This module is the walk
//! and the fetch: an item whose `ScriptRunning` flag is on is fetched from
//! the asset service and handed to the frame, which compiles and starts it.
//! A stopped item is not fetched and not started. A fetch failure skips the
//! item, as the pin's `CreateScriptInstance` does: `StoreScriptError`
//! "asset ID {0} could not be found", and the item does not start. The
//! service failing (transport, size, malformed reply) is kept apart from
//! the service answering that the asset is absent, so the operator can
//! tell why the scripts did not start.
//!
//! A region whose stored settings carry `DisableScripts` starts nothing:
//! the pin's `CreateScriptInstance` returns before starting the item
//! (`SceneObjectPartInventory.cs:494`), with no fetch, no start and no
//! error text. The caller applies the stored setting before the walk.
//!
//! Every say a started item makes is routed through the object-say path
//! carrying the source prim, as the pin's `llSay` sends the message to
//! scene chat (`LSLSystemAPI.cs:1542`): the start's own says and those of
//! the drives the script thread's scheduler loop runs later (a sleep's
//! resume, the rest of a long start). Each item's sink runs on the script
//! thread and only queues the note on [`START_CHAT_QUEUE`]; one delivery
//! thread takes the notes in order and builds each channel-0 say's packet
//! once, so the script thread never waits on the frame. Each delivery reads
//! the audience when it delivers: the circuits seated for chat at that
//! moment ([`StartChat::set_audience`]) and their scene poses from the
//! frame, as the pin's `ChatModule` checks every present avatar's position
//! when the say is made (`ChatModule.cs` 451-456). A viewer who arrived
//! while a script slept hears what the script says after it wakes. At the
//! fresh start itself no viewer circuit exists yet, so the start's own says
//! reach nobody.
//!
//! Until Phase 5 supplies parcel script rules, the parcel answer is that
//! the parcel allows the script. The frame's own `parcel_allows` argument
//! is where a test supplies another answer.
//!
//! The walk is sequential and bounded by the stored groups the region
//! admitted at startup. Each asset body is capped at 16 MiB by
//! [`AssetClient`], and the frame refuses an oversize source before it is
//! copied. No thread is spawned per item.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;

use ferroan_client::{AudienceSource, ChatAudience, deliver_script_say};
use ferroan_diag::{Kind, SCRIPT_START_CHAT_QUEUE, drop_bound};
use ferroan_scene::{
    EngineLayout, HostSay, INV_TYPE_LSL, RegionNote, RegionScriptItem, RegionScriptOutcome,
    RegionSink, TerrainFrame,
};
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

/// Notes the started items' sinks may queue for the delivery thread before
/// it takes them. The pin delivers each `llSay` inside the script's own
/// call and has no queue; the script thread here only queues, so the
/// queue is bounded and a note that does not fit is dropped with the
/// `script.start-chat-queue` readout.
pub const START_CHAT_QUEUE: usize = 64;

/// One note a started item's sink queued: the item, the part that stores
/// it (the say's source prim) and what the drive handed over.
struct ChatNote {
    part_id: Uuid,
    item_id: Uuid,
    note: RegionNote,
}

/// What the delivery thread takes off the queue: a note, or the wake
/// [`StartChat::close`] sends so a thread waiting on an empty queue sees
/// the stop.
enum ChatMsg {
    Note(ChatNote),
    Stop,
}

/// The open route: the queue's sending end, the stop flag and the delivery
/// thread's handle.
struct Route {
    tx: SyncSender<ChatMsg>,
    stop: Arc<AtomicBool>,
    worker: JoinHandle<()>,
}

/// Where the delivery thread reads the audience. Empty until the region has
/// its circuit listener; the walk runs before the listener is bound.
type SharedAudience = Arc<Mutex<Option<AudienceSource>>>;

/// The started items' chat route: the bounded queue their sinks feed, the
/// audience it delivers to, and the count of channel-0 packets the delivery
/// thread built from it.
///
/// The route is region-scoped: the region opens it before the walk, keeps
/// it while the region runs (a held session's later drives still say
/// through it) and closes it on shutdown. Its one delivery thread is only
/// spawned when the walk hands the first item to the frame, so a region
/// with scripts disabled, no LSL item or only stopped items starts none.
pub struct StartChat {
    frame: Weak<TerrainFrame>,
    audience: SharedAudience,
    built: Arc<AtomicUsize>,
    route: Option<Route>,
    /// The route was opened once. It is never opened again: after a
    /// failed spawn or a close the sinks drop their notes.
    tried: bool,
}

impl StartChat {
    /// A closed route for the region's frame. Nothing is spawned yet. The
    /// route holds the frame weakly, so it never keeps the region alive.
    pub fn new(frame: &Arc<TerrainFrame>) -> Self {
        StartChat {
            frame: Arc::downgrade(frame),
            audience: Arc::new(Mutex::new(None)),
            built: Arc::new(AtomicUsize::new(0)),
            route: None,
            tried: false,
        }
    }

    /// Spawn the delivery thread on first use. A thread that cannot start
    /// leaves the route closed with one error line; the sinks then drop
    /// their notes.
    fn open(&mut self) -> Option<&Route> {
        if !self.tried {
            self.tried = true;
            let (tx, rx) = sync_channel::<ChatMsg>(START_CHAT_QUEUE);
            let stop = Arc::new(AtomicBool::new(false));
            let weak = self.frame.clone();
            let audience = Arc::clone(&self.audience);
            let counter = Arc::clone(&self.built);
            let seen = Arc::clone(&stop);
            let spawned = std::thread::Builder::new()
                .name("ferroan-start-chat".to_owned())
                .spawn(move || deliver_notes(&rx, &weak, &audience, &counter, &seen));
            match spawned {
                Ok(worker) => self.route = Some(Route { tx, stop, worker }),
                Err(error) => tracing::error!(
                    "ferroan-region: region start: chat delivery thread did not start: {error}"
                ),
            }
        }
        self.route.as_ref()
    }

    /// Deliver to `source`'s audience from now on. Each delivery calls it
    /// for the seats live at that moment, so a viewer seated after the
    /// region start hears the later says of a script resumed after a sleep.
    /// Before this is called the audience is empty.
    pub fn set_audience(&self, source: AudienceSource) {
        *self
            .audience
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(source);
    }

    /// The delivery thread is running.
    pub fn is_open(&self) -> bool {
        self.route.is_some()
    }

    /// Close the route and join its thread. Notes still queued are not
    /// delivered, and a sink that queues afterwards finds the route
    /// disconnected and drops its note. Closing twice does nothing.
    pub fn close(&mut self) {
        self.tried = true;
        let Some(Route { tx, stop, worker }) = self.route.take() else {
            return;
        };
        stop.store(true, Ordering::Release);
        // A full queue means the thread is busy and sees the flag after
        // its current note; an empty one needs the wake.
        let _ = tx.try_send(ChatMsg::Stop);
        drop(tx);
        if worker.join().is_err() {
            tracing::error!("ferroan-region: region start: chat delivery thread panicked");
        }
    }

    /// The sink one started item hands its notes to. It queues and returns:
    /// it runs on the script thread, which the frame may be waiting for.
    fn sink(&mut self, part_id: Uuid, item_id: Uuid) -> RegionSink {
        let tx = self.open().map(|route| route.tx.clone());
        Box::new(move |note| {
            let Some(tx) = tx.as_ref() else {
                return;
            };
            // The ran-event trace is the verification harness's (P4.6):
            // the region's chat delivery carries the says and the faults,
            // and a trace note would crowd them out of the bounded queue.
            if matches!(note, RegionNote::Ran(_)) {
                return;
            }
            match tx.try_send(ChatMsg::Note(ChatNote {
                part_id,
                item_id,
                note,
            })) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                Err(TrySendError::Full(_)) => drop_bound(
                    SCRIPT_START_CHAT_QUEUE,
                    Kind::Hard,
                    u64::try_from(START_CHAT_QUEUE).unwrap_or(u64::MAX),
                    u64::try_from(START_CHAT_QUEUE)
                        .unwrap_or(u64::MAX)
                        .saturating_add(1),
                    "script start chat",
                ),
            }
        })
    }

    /// The channel-0 packets the delivery thread has built so far.
    pub fn built(&self) -> usize {
        self.built.load(Ordering::Acquire)
    }
}

impl Drop for StartChat {
    fn drop(&mut self) {
        self.close();
    }
}

/// The delivery thread: every queued note in order, each say once, until
/// the route closes. A fault a later drive met is logged; the session
/// closed with it.
fn deliver_notes(
    rx: &Receiver<ChatMsg>,
    frame: &Weak<TerrainFrame>,
    audience: &Mutex<Option<AudienceSource>>,
    built: &AtomicUsize,
    stop: &AtomicBool,
) {
    while let Ok(msg) = rx.recv() {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let ChatMsg::Note(ChatNote {
            part_id,
            item_id,
            note,
        }) = msg
        else {
            return;
        };
        match note {
            RegionNote::Says(says) => {
                let Some(frame) = frame.upgrade() else {
                    continue;
                };
                let source = audience
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .clone();
                let count = deliver_start_says(&frame, source.as_ref(), part_id, &says);
                built.fetch_add(count, Ordering::AcqRel);
            }
            RegionNote::Fault(reason) => {
                tracing::warn!(
                    "ferroan-region: region start: item {item_id} faulted and stopped: {reason}"
                );
            }
            RegionNote::Killed { message } => {
                // The pin's TerminateWithError logs the termination and
                // takes the item's Running flag off (the scene wiring that
                // follows is a later row); the shout itself arrived as the
                // Says note above (Q336).
                tracing::warn!(
                    "ferroan-region: region start: item {item_id} was killed and stopped: {message}"
                );
            }
            RegionNote::Ran(_) => {
                // The event trace (P4.6): the sink filters these before
                // they queue; a verification harness collects them. The
                // arm keeps the match total if one ever arrives.
            }
        }
    }
}

/// Walk the stored groups and start every loaded prim's LSL item.
///
/// `scripts_disabled` is the stored region setting `DisableScripts`: when
/// it is on, the pin's `CreateScriptInstance` returns before starting the
/// item (`SceneObjectPartInventory.cs:494`), so nothing is fetched,
/// nothing is started, and the walk records one info line for the items
/// it passed over. The setting is region-wide and constant across the
/// walk, so the gate is applied once.
///
/// An item whose `ScriptRunning` flag is off is recorded
/// [`RegionScriptOutcome::Stopped`] without a fetch: the flag gates the
/// fetch as well as the start, a recorded deviation from the pin, where
/// the engine fetches and compiles before the flag check. The flag is
/// never stored, so a loaded item is always running.
///
/// A fetch failure is recorded [`RegionScriptOutcome::FetchFailed`], and
/// an empty asset, an absent asset or no asset service at all is recorded
/// [`RegionScriptOutcome::MissingAsset`]; the item does not start either
/// way. Each fetched source goes to [`TerrainFrame::start_region_script`]
/// with the parcel's answer: the parcel allows the script until Phase 5
/// supplies parcel script rules. Every say a started item makes, now or on
/// a later drive, is routed through the object-say path by `chat`'s one
/// delivery thread, which the first started item opens. The caller keeps
/// `chat` for the region's life and closes it on shutdown.
///
/// `engines` is the region's engine layout ([`crate::config::RegionConfig::script_engines`]).
/// Each item is routed with it, its stored flags and its source, as the
/// pin's `CreateScriptInstance` resolves the engine for every item it starts
/// (`SceneObjectPartInventory.cs` 551-553). An item the region routes to
/// YEngine whose compile `slua` refuses is recorded
/// [`RegionScriptOutcome::YEngineOnly`]: it is not started, and the script
/// thread reported the part, the item and the reason once under
/// `script.yengine-only` (D125, P4.29).
pub async fn start_loaded_scripts(
    frame: &TerrainFrame,
    assets: Option<&AssetClient>,
    scripts_disabled: bool,
    engines: &EngineLayout,
    chat: &mut StartChat,
) -> Vec<RegionStartRecord> {
    let mut records = Vec::new();
    if scripts_disabled {
        let count = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .flat_map(|part| part.items.iter())
            .filter(|item| item.inv_type == INV_TYPE_LSL)
            .count();
        if count > 0 {
            tracing::info!(
                "ferroan-region: region start: scripts disabled by region settings; {count} LSL items not started"
            );
        }
        return records;
    }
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
                let fetched = match assets {
                    Some(client) => client.get(item.asset_id).await,
                    None => Ok(None),
                };
                let outcome = match fetched {
                    // The service failed: a transport failure, an
                    // oversized reply or a malformed document. Kept
                    // apart from the absent asset so the operator can
                    // tell why the scripts did not start
                    // (`remote_asset.rs` distinguishes the two).
                    Err(_) => RegionScriptOutcome::FetchFailed,
                    // The service answered that the asset is absent,
                    // empty or nil: the pin's `StoreScriptError` skip.
                    Ok(None) => RegionScriptOutcome::MissingAsset,
                    Ok(Some(asset)) => match frame.start_region_script(
                        offer,
                        &asset.data,
                        true,
                        chat.sink(part.uuid, item.item_id),
                        engines.clone(),
                    ) {
                        Ok(pending) => pending.wait().await.unwrap_or_else(|error| {
                            RegionScriptOutcome::Refused(error.to_string())
                        }),
                        Err(error) => RegionScriptOutcome::Refused(error.to_string()),
                    },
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

/// Route one drive's says through the object-say path, carrying the source
/// prim. Channel 0 only: `object_say` answers another channel `Ok(None)`
/// and queues nothing, as the pin's chat does. The audience is read now:
/// the seats `source` reports at this moment and their poses from the
/// frame, so the say-range check uses where each viewer is when the say is
/// delivered (`ChatModule.cs` 451-456). No source, or no seat, is nobody.
/// This runs on the delivery thread, a plain thread, so it may block on the
/// frame; the script thread never waits on it. Returns the number of
/// channel-0 says that built a packet.
fn deliver_start_says(
    frame: &TerrainFrame,
    source: Option<&AudienceSource>,
    part_id: Uuid,
    says: &[HostSay],
) -> usize {
    let audience = source.map_or_else(ChatAudience::empty, |source| source());
    let seated = audience.seated_ids();
    let places = if seated.is_empty() {
        HashMap::new()
    } else {
        match frame
            .chat_positions(&seated)
            .and_then(ferroan_scene::Pending::blocking_wait)
        {
            Ok(places) => places,
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: region start: chat positions for part {part_id} failed: {error}"
                );
                HashMap::new()
            }
        }
    };
    let mut built = 0;
    for say in says {
        // The outbox carries strict UTF-8: the shim's start say record runs
        // the same conversion the single-say and print records do, so a
        // lone surrogate arrives as the one U+FFFD the pin's encoder
        // writes, not the three-byte form the lossy read would expand
        // into three. The lossy read only bounds a say the engine never
        // produced.
        let message = String::from_utf8_lossy(&say.message);
        match deliver_script_say(frame, &audience, &places, part_id, say.channel, &message) {
            Ok(Some(_)) => built += 1,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: region start: chat delivery for part {part_id} failed: {error}"
                );
            }
        }
    }
    built
}

/// The region-start log: one line per outcome, then the total. A missing
/// asset carries the pin's `StoreScriptError` text; a fetch failure says
/// the service failed instead, so the two never read alike.
pub fn log_summary(records: &[RegionStartRecord]) {
    let mut started = 0usize;
    let mut paused = 0usize;
    let mut stopped = 0usize;
    let mut missing = 0usize;
    let mut failed = 0usize;
    let mut refused = 0usize;
    let mut yengine_only = 0usize;
    for record in records {
        match &record.outcome {
            RegionScriptOutcome::Started {
                ran_state_entry,
                ran_changed,
                says,
                says_truncated,
                sleep,
                finished,
            } => {
                started += 1;
                tracing::debug!(
                    "ferroan-region: region start: item {} state_entry={ran_state_entry} changed={ran_changed} says={}{}{}",
                    record.item_id,
                    says.len(),
                    if *says_truncated { " (truncated)" } else { "" },
                    if *finished {
                        String::new()
                    } else {
                        format!(" (parked; engine holds {sleep}s)")
                    },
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
            RegionScriptOutcome::FetchFailed => {
                failed += 1;
                tracing::warn!(
                    "ferroan-region: region start: asset service failed for asset ID {} item {}",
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
            // The script thread already reported it once under
            // `script.yengine-only`; the summary only counts it.
            RegionScriptOutcome::YEngineOnly(_) => {
                yengine_only += 1;
            }
        }
    }
    if !records.is_empty() {
        tracing::info!(
            "ferroan-region: region start: {} started, {} paused, {} stopped, {} missing assets, {} fetch failures, {} refused, {} only YEngine can compile",
            started,
            paused,
            stopped,
            missing,
            failed,
            refused,
            yengine_only,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Path;
    use axum::http::{StatusCode, header};
    use axum::response::IntoResponse;
    use ferroan_client::ChatListener;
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

    /// The engine layout the region reads from the shipped ini
    /// (`RegionServerDefaults.ini` at the pin): Phlox the default, both
    /// engines enabled.
    fn shipped_engines() -> EngineLayout {
        let server = ferroan_config::Config::parse(
            "[Startup]\nDefaultScriptEngine = \"InWorldz.Phlox\"\n[YEngine]\nEnabled = true\n[InWorldz.Phlox]\nEnabled = true\n",
        )
        .unwrap();
        let layout = crate::config::script_engines(&server).unwrap();
        // The quoted ini value reads as the engine name, as Nini reads it.
        assert_eq!(layout.default_engine, "InWorldz.Phlox");
        layout
    }

    /// The region's production start refuses a loaded item only YEngine can
    /// compile (D125, P4.29). Through `start_loaded_scripts`, with the
    /// shipped ini's layout: an item whose source names `//YEngine:` and an
    /// item whose flags save the YEngine choice are both routed to YEngine,
    /// their compile is refused, and each is recorded
    /// [`RegionScriptOutcome::YEngineOnly`] naming the part, the item and the
    /// reason, not started. The same yoption source with no header and no
    /// saved choice reaches the Phlox default, and its compile failure stays
    /// an ordinary refusal. A good item beside them starts.
    #[tokio::test]
    async fn a_loaded_item_only_yengine_can_compile_is_refused_at_the_region_start() {
        let headed = b"//YEngine:\nyoption arrays\ninteger x = 1;\ndefault { state_entry() { } }\n";
        let plain = b"yoption arrays\ninteger x = 1;\ndefault { state_entry() { } }\n";
        let good = b"default { state_entry() { llSay(0, \"ok\"); } }";
        let headed_asset = Uuid::from_u128(151);
        let plain_asset = Uuid::from_u128(152);
        let good_asset = Uuid::from_u128(153);
        let mut bodies = HashMap::new();
        bodies.insert(headed_asset, asset_body(headed_asset, headed));
        bodies.insert(plain_asset, asset_body(plain_asset, plain));
        bodies.insert(good_asset, asset_body(good_asset, good));
        let (base, _fetched, server) = mock_assets(bodies).await;

        let part_id = Uuid::from_u128(161);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_id;
        part.items
            .push(lsl_item(Uuid::from_u128(171), headed_asset, true));
        // `ScriptEngineChoices` code 1, YEngine, saved in bits 25 to 27.
        let mut chosen = lsl_item(Uuid::from_u128(172), plain_asset, true);
        chosen.flags = 1 << 25;
        part.items.push(chosen);
        part.items
            .push(lsl_item(Uuid::from_u128(173), plain_asset, true));
        part.items
            .push(lsl_item(Uuid::from_u128(174), good_asset, true));
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        let assets = AssetClient::new(&base, reqwest::Client::new()).unwrap();
        let mut chat = StartChat::new(&frame);
        let records =
            start_loaded_scripts(&frame, Some(&assets), false, &shipped_engines(), &mut chat).await;
        server.abort();

        assert_eq!(records.len(), 4);
        for (record, id) in records[..2].iter().zip([171u128, 172]) {
            let item = Uuid::from_u128(id);
            assert_eq!(record.item_id, item);
            match &record.outcome {
                RegionScriptOutcome::YEngineOnly(refusal) => {
                    assert_eq!(refusal.route, "script.yengine-only");
                    assert!(refusal.message.contains(&format!("object={part_id}")));
                    assert!(refusal.message.contains(&format!("item={item}")));
                    assert!(refusal.message.contains("reason="));
                    assert!(!refusal.message.chars().any(char::is_control));
                }
                other => panic!("item {id} was not the YEngine-only refusal: {other:?}"),
            }
        }
        assert!(
            matches!(records[2].outcome, RegionScriptOutcome::Refused(_)),
            "{:?}",
            records[2].outcome
        );
        assert!(
            matches!(records[3].outcome, RegionScriptOutcome::Started { .. }),
            "{:?}",
            records[3].outcome
        );
        // The refused items are not held: a later start of the same item is
        // answered as a fresh start, not as one already held.
        let again = frame
            .start_region_script(
                RegionScriptItem {
                    item_id: Uuid::from_u128(171),
                    part_id,
                    asset_id: headed_asset,
                },
                good,
                true,
                Box::new(|_| {}),
                shipped_engines(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert!(
            matches!(again, RegionScriptOutcome::Started { .. }),
            "{again:?}"
        );
        log_summary(&records);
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
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        let http = reqwest::Client::new();
        let assets = AssetClient::new(&base, http).unwrap();
        let mut chat = StartChat::new(&frame);
        let records =
            start_loaded_scripts(&frame, Some(&assets), false, &shipped_engines(), &mut chat).await;
        server.abort();

        assert_eq!(records.len(), 3);
        assert_eq!(records[0].item_id, Uuid::from_u128(71));
        match &records[0].outcome {
            RegionScriptOutcome::Started {
                ran_state_entry,
                ran_changed,
                says,
                says_truncated,
                sleep,
                finished,
            } => {
                assert!(ran_state_entry);
                assert!(ran_changed);
                assert!(!says_truncated);
                assert_eq!(says.len(), 2);
                assert_eq!(says[0].channel, 0);
                assert_eq!(says[0].message, b"entered");
                assert_eq!(says[1].channel, 1);
                assert_eq!(says[1].message, b"1024");
                assert!(finished);
                assert_eq!(*sleep, 0.0);
                // The says route through the object-say path once: the
                // channel-0 say builds the prim's packet, and the
                // channel-1 say is not a viewer packet.
                wait_built(&chat, 1).await;
            }
            other => panic!("the running item did not start: {other:?}"),
        }
        assert_eq!(records[1].outcome, RegionScriptOutcome::Stopped);
        assert_eq!(records[2].outcome, RegionScriptOutcome::MissingAsset);
        // The stopped item was never fetched; the running and missing items
        // were, in walk order.
        assert_eq!(*fetched.lock().unwrap(), vec![running_asset, missing_asset]);
    }

    /// Wait until the delivery thread has built `count` packets, then a
    /// short window that must add none: each say is delivered once.
    async fn wait_built(chat: &StartChat, count: usize) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while chat.built() < count {
            assert!(
                std::time::Instant::now() < until,
                "only {} packets were built",
                chat.built()
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(chat.built(), count, "a say was delivered twice");
    }

    /// A started item that sleeps is resumed by the script thread after the
    /// walk returned, and the resumed drive's say reaches the object-say
    /// path through the same route as the start's own: two packets, each
    /// once.
    #[tokio::test]
    async fn a_resumed_start_delivers_its_later_says_once() {
        let source =
            b"default { state_entry() { llSay(0, \"a\"); llSleep(0.02); llSay(0, \"b\"); } }";
        let asset = Uuid::from_u128(101);
        let mut bodies = HashMap::new();
        bodies.insert(asset, asset_body(asset, source));
        let (base, _fetched, server) = mock_assets(bodies).await;

        let mut part = ferroan_scene::blank_part();
        part.uuid = Uuid::from_u128(102);
        part.owner_id = Uuid::from_u128(103);
        part.items.push(lsl_item(Uuid::from_u128(104), asset, true));
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        let http = reqwest::Client::new();
        let assets = AssetClient::new(&base, http).unwrap();
        let mut chat = StartChat::new(&frame);
        let records =
            start_loaded_scripts(&frame, Some(&assets), false, &shipped_engines(), &mut chat).await;
        server.abort();

        assert!(matches!(
            records[0].outcome,
            RegionScriptOutcome::Started {
                finished: false,
                ..
            }
        ));
        wait_built(&chat, 2).await;
    }

    /// A viewer seated while a started item sleeps hears what the item says
    /// after it wakes: the delivery reads the seats and their scene poses
    /// when it delivers, as the pin's `ChatModule` checks each present
    /// avatar when the say is made (`ChatModule.cs` 451-456). The say made
    /// before the sleep, while nobody was seated, reached nobody, and the
    /// viewer receives the later say once, as the prim's packet.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_viewer_who_arrives_during_a_sleep_hears_the_resumed_say() {
        let source = b"default { state_entry() { llSay(0, \"before\"); llSleep(1.0); llSay(0, \"after\"); } }";
        let asset = Uuid::from_u128(121);
        let mut bodies = HashMap::new();
        bodies.insert(asset, asset_body(asset, source));
        let (base, _fetched, server) = mock_assets(bodies).await;

        let part_id = Uuid::from_u128(122);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_id;
        part.owner_id = Uuid::from_u128(123);
        part.group_position = [128.0, 128.0, 25.0];
        part.items.push(lsl_item(Uuid::from_u128(124), asset, true));
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        // The region's seats: nobody until the viewer arrives.
        let seats: Arc<Mutex<Option<ChatListener>>> = Arc::new(Mutex::new(None));
        let mut chat = StartChat::new(&frame);
        {
            let seats = Arc::clone(&seats);
            chat.set_audience(Arc::new(move || {
                seats
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map_or_else(ChatAudience::empty, ChatListener::audience)
            }));
        }
        let http = reqwest::Client::new();
        let assets = AssetClient::new(&base, http).unwrap();
        let records =
            start_loaded_scripts(&frame, Some(&assets), false, &shipped_engines(), &mut chat).await;
        server.abort();
        assert!(matches!(
            records[0].outcome,
            RegionScriptOutcome::Started {
                finished: false,
                ..
            }
        ));
        // "before" is built while nobody is seated.
        wait_built(&chat, 1).await;

        // The viewer arrives during the sleep, 5 m from the prim.
        let viewer = Uuid::from_u128(125);
        *seats.lock().unwrap() = Some(ChatListener::seat(viewer, "Viewer"));
        frame
            .post_login(
                viewer,
                ferroan_scene::Presence {
                    position: [133.0, 128.0, 25.0],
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
        assert!(
            chat.built() == 1,
            "the sleep ended before the viewer was seated"
        );

        wait_built(&chat, 2).await;
        let heard = seats.lock().unwrap().as_mut().unwrap().take();
        assert_eq!(heard.len(), 1, "the viewer heard {heard:?}");
        let packet = &heard[0];
        assert_eq!(
            ferroan_protocol::field_str(&packet.chat_data.message),
            "after"
        );
        assert_eq!(packet.chat_data.source_id, part_id);
        assert_eq!(packet.chat_data.source_type, 2);
        chat.close();
    }

    /// Closing the route joins its delivery thread. A held session that
    /// says after the close finds the route disconnected: the say is
    /// dropped, nothing panics, and no packet is built.
    #[tokio::test]
    async fn closing_the_route_ends_its_thread() {
        let source =
            b"default { state_entry() { llSay(0, \"a\"); llSleep(0.5); llSay(0, \"b\"); } }";
        let asset = Uuid::from_u128(111);
        let mut bodies = HashMap::new();
        bodies.insert(asset, asset_body(asset, source));
        let (base, _fetched, server) = mock_assets(bodies).await;

        let mut part = ferroan_scene::blank_part();
        part.uuid = Uuid::from_u128(112);
        part.owner_id = Uuid::from_u128(113);
        part.items.push(lsl_item(Uuid::from_u128(114), asset, true));
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        let http = reqwest::Client::new();
        let assets = AssetClient::new(&base, http).unwrap();
        let mut chat = StartChat::new(&frame);
        assert!(!chat.is_open(), "nothing is spawned before the walk");
        let records =
            start_loaded_scripts(&frame, Some(&assets), false, &shipped_engines(), &mut chat).await;
        server.abort();
        assert!(matches!(
            records[0].outcome,
            RegionScriptOutcome::Started {
                finished: false,
                ..
            }
        ));
        assert!(chat.is_open(), "the started item opened the route");
        wait_built(&chat, 1).await;
        chat.close();
        assert!(!chat.is_open());
        // The sleep ends and "b" is said into the closed route.
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        assert_eq!(chat.built(), 1, "a say after the close was delivered");
        chat.close();
    }

    /// A drive's event trace consumes no slot of the bounded queue
    /// (`script.start-chat-queue`, [`START_CHAT_QUEUE`] notes): the sink
    /// filters [`RegionNote::Ran`] before it queues, so a busy script's
    /// trace cannot crowd its own says out (P4.6, the reason the filter
    /// and its comment give).
    ///
    /// The route's queue is held by this test instead of being drained by
    /// the delivery thread, so its occupancy is readable; the worker ends
    /// when [`StartChat::close`] sets the stop flag, so `Drop` still
    /// joins it. The notes are the ones a real region start hands its
    /// sink, recorded on the way through, so what the assertion is about
    /// is a note Ferroan really produces — `hand_ran` hands a non-empty
    /// trace whenever a drive completed an event — and not a stand-in.
    #[tokio::test]
    async fn a_trace_note_consumes_no_slot_of_the_bounded_queue() {
        let part_id = Uuid::from_u128(901);
        let item_id = Uuid::from_u128(902);
        let asset_id = Uuid::from_u128(903);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_id;
        part.owner_id = Uuid::from_u128(904);
        part.items.push(lsl_item(item_id, asset_id, true));
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        let (tx, rx) = sync_channel::<ChatMsg>(START_CHAT_QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&stop);
        let worker = std::thread::Builder::new()
            .name("test-start-chat-queue".to_owned())
            .spawn(move || {
                while !seen.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            })
            .unwrap();
        let mut chat = StartChat::new(&frame);
        chat.tried = true;
        chat.route = Some(Route { tx, stop, worker });

        // Every note the start hands, recorded and then forwarded to the
        // route's own sink, so the filter under test is the production one.
        let (rec_tx, rec_rx) = std::sync::mpsc::channel::<RegionNote>();
        let mut inner = chat.sink(part_id, item_id);
        let sink: RegionSink = Box::new(move |note| {
            let _ = rec_tx.send(note.clone());
            inner(note)
        });

        let source = b"default { state_entry() { llSay(0, \"a\"); } }";
        let pending = frame
            .start_region_script(
                RegionScriptItem {
                    item_id,
                    part_id,
                    asset_id,
                },
                source,
                true,
                sink,
                shipped_engines(),
            )
            .unwrap();
        let outcome = pending.wait().await.unwrap();
        assert!(
            matches!(outcome, RegionScriptOutcome::Started { .. }),
            "the item did not start: {outcome:?}"
        );

        // The start really did hand over a trace and says, so the queue
        // assertion below is about notes that exist. Drained with
        // `try_recv` and not `iter()`: the sending end rides the sink, and
        // the sink outlives this test on the script thread, so an iterator
        // waits for a disconnect that never comes.
        let mut notes: Vec<RegionNote> = Vec::new();
        while let Ok(note) = rec_rx.try_recv() {
            notes.push(note);
        }
        assert!(
            notes
                .iter()
                .any(|note| matches!(note, RegionNote::Ran(events) if !events.is_empty())),
            "the start handed no event trace: {notes:?}"
        );
        assert!(
            notes.iter().any(|note| matches!(note, RegionNote::Says(_))),
            "the start handed no says: {notes:?}"
        );

        // The queue holds the says and no trace: a trace note that got
        // through would have taken one of the 64 slots a say needs.
        let mut queued: Vec<RegionNote> = Vec::new();
        while let Ok(ChatMsg::Note(ChatNote { note, .. })) = rx.try_recv() {
            queued.push(note);
        }
        assert!(
            queued
                .iter()
                .any(|note| matches!(note, RegionNote::Says(_))),
            "the start's says never reached the queue: {queued:?}"
        );
        assert!(
            !queued.iter().any(|note| matches!(note, RegionNote::Ran(_))),
            "a trace note consumed a slot of the bounded queue: {queued:?}"
        );
        chat.close();
    }

    /// A region whose stored settings carry `DisableScripts` starts
    /// nothing: the pin's `CreateScriptInstance` returns before starting
    /// the item (`SceneObjectPartInventory.cs:494`). No asset is fetched
    /// and no item is offered to the frame.
    #[tokio::test]
    async fn a_disabled_region_start_fetches_and_starts_nothing() {
        let source = b"default { state_entry() { llSay(0, \"entered\"); } }";
        let asset = Uuid::from_u128(81);
        let mut bodies = HashMap::new();
        bodies.insert(asset, asset_body(asset, source));
        let (base, fetched, server) = mock_assets(bodies).await;

        let part_id = Uuid::from_u128(82);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_id;
        part.owner_id = Uuid::from_u128(83);
        part.items.push(lsl_item(Uuid::from_u128(84), asset, true));
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        let http = reqwest::Client::new();
        let assets = AssetClient::new(&base, http).unwrap();
        let mut chat = StartChat::new(&frame);
        let records =
            start_loaded_scripts(&frame, Some(&assets), true, &shipped_engines(), &mut chat).await;
        server.abort();

        assert!(records.is_empty(), "nothing is offered or started");
        assert!(
            !chat.is_open(),
            "no chat thread is spawned for a disabled region"
        );
        assert!(
            fetched.lock().unwrap().is_empty(),
            "no asset is fetched while scripts are disabled"
        );
    }

    /// A fetch failure is kept apart from an absent asset: a malformed
    /// reply is [`RegionScriptOutcome::FetchFailed`], and the service
    /// answering 404 is [`RegionScriptOutcome::MissingAsset`]. Neither
    /// starts the item.
    #[tokio::test]
    async fn a_fetch_failure_is_kept_apart_from_a_missing_asset() {
        let bad_asset = Uuid::from_u128(91);
        let missing_asset = Uuid::from_u128(92);
        let mut bodies = HashMap::new();
        // A 200 reply that is not an asset document: the decode fails.
        bodies.insert(bad_asset, b"not an asset document".to_vec());
        let (base, fetched, server) = mock_assets(bodies).await;

        let part_id = Uuid::from_u128(93);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_id;
        part.owner_id = Uuid::from_u128(94);
        part.items
            .push(lsl_item(Uuid::from_u128(95), bad_asset, true));
        part.items
            .push(lsl_item(Uuid::from_u128(96), missing_asset, true));
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );

        let http = reqwest::Client::new();
        let assets = AssetClient::new(&base, http).unwrap();
        let mut chat = StartChat::new(&frame);
        let records =
            start_loaded_scripts(&frame, Some(&assets), false, &shipped_engines(), &mut chat).await;
        server.abort();

        assert!(
            !chat.is_open(),
            "no chat thread is spawned when no item reached the frame"
        );
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].outcome, RegionScriptOutcome::FetchFailed);
        assert_eq!(records[1].outcome, RegionScriptOutcome::MissingAsset);
        // Both were fetched; neither started.
        assert_eq!(*fetched.lock().unwrap(), vec![bad_asset, missing_asset]);
    }
}

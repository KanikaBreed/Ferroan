/*
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the OpenSimulator Project nor the
 *       names of its contributors may be used to endorse or promote products
 *       derived from this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
 * EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
 * WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
 * DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
 * DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
 * (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
 * LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
 * ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
 * (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
 * SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
 */

/*
 * Copyright (c) 2006-2016, openmetaverse.co
 * All rights reserved.
 *
 * - Redistribution and use in source and binary forms, with or without
 *   modification, are permitted provided that the following conditions are met:
 *
 * - Redistributions of source code must retain the above copyright notice, this
 *   list of conditions and the following disclaimer.
 * - Neither the name of the openmetaverse.co nor the names
 *   of its contributors may be used to endorse or promote products derived from
 *   this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE
 * GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
 * HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
 * LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT
 * OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
 */

// Ported from
//   Source/OpenSim.Framework.Servers.HttpServer/SimpleOSDMapHandler.cs
//     (Handle 88-133)
//   Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/BunchOfCaps.cs
//     (the DispatchRegionInfo registration 231-232)
//   Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/DispatchRegionInfo.cs
//     (DispatchRegionInfo 13-43)
//   Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs
//     (EstateSetRegionInfoHandler 540-568, SetRegionInfobyCap 571-631)
//   at OpenSim-NGC/OpenSim-Tranquillity
//    7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse.StructuredData/StructuredData.cs (the AsBoolean 95-129,
//     AsInteger 132-186 and AsReal 406-429 coercion tables, and the
//     OSDBoolean, OSDInteger, OSDLong, OSDReal, OSDString, OSDUUID, OSDDate,
//     OSDBinary and OSDArray overrides)
//   at OpenSim-NGC/libopenmetaverse
//    a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// The coercion behavior itself is measured, not read: the pin links the
// NuGet UtopiaSkye.OpenMetaverse.StructuredData 1.2.9 (its
// Directory.Build.props), and that assembly's OSDString overrides differ
// from the source copy above. fixtures/region-write/cases.txt records
// every row the coercions answer, generated from the pin's own assemblies.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The `DispatchRegionInfo` cap and the region's region-info write worker.
//!
//! `BunchOfCaps.EventManagerOnRegisterCaps` registers the cap as a POST
//! `SimpleOSDMapHandler` with `addToListener: true` and no authenticator
//! (`BunchOfCaps.cs` 231-232), so every accepted agent's seed carries its URL
//! and any method other than POST is the handler's 404. The handler
//! ([`SimpleOSDMapHandler.Handle` 88-133]) deserializes the body per the
//! pin's 15-byte header sniff, answers 400 to a body that does not parse or
//! is not a map, and runs [`DispatchRegionInfo.DispatchRegionInfo`
//! 13-43]: fewer than three keys is 400, an agent who is not present in the
//! scene or may not issue estate commands is 401, a region with no estate
//! module is 501, and the write itself is
//! [`EstateManagementModule.SetRegionInfobyCap` 571-631] — 200 when it
//! returns true, 501 when it does not. A coercion that throws escapes to the
//! handler's catch and answers 500 (122-130).
//!
//! [`SetRegionInfobyCap`] assigns one optional key per field of
//! `Scene.RegionInfo.RegionSettings`, in the source's order, with the
//! `agent_limit` clamp (598-601) and the `sim_access` bucket (610-617)
//! applied, then `Save()`, `TriggerRegionInfoChange()` and
//! `SendRegionInfoPacketToAll()` (628-631). The frame's
//! [`RegionInfoWrite`] is that assignment; [`crate::region_info_write::spawn_write_worker`]
//! runs the three tail steps in the pin's order on one worker task, and the
//! (260) `setregioninfo` write — [`EstateSetRegionInfoHandler` 540-568],
//! converted in `ferroan-client` — queues onto the same worker through
//! [`write_from_message`]. A write whose coercion threw moves the model and
//! stops: the pin's exception escapes before `Save()`, so the keys assigned
//! before it stay in memory, nothing is stored and nothing is sent
//! ([`WriteStage::ModelOnly`]).
//!
//! # Divergences
//!
//! [docs/found/Q616.md](../../../docs/found/Q616.md) records every departure
//! this module makes from the pin, with the reasoning: the JSON body the
//! pin's parser falls back to answers 400 here; the frame's absence answers
//! 501 before the presence check because there is no scene to look a
//! presence up in; an unbound gate fails closed to 501; the bounded write
//! queue (a Ferroan bound — the pin's cap path writes synchronously on the
//! HTTP thread) reports `region.info-writes` and answers 500; a store with
//! no row to modify skips the save; and the `Date` coercion models
//! `(int)(uint)TotalSeconds` through the measured .NET saturations.

use std::sync::{Arc, OnceLock};

use axum::http::StatusCode;
use ferroan_client::{CapAnswer, CapExchange, CapService, SetRegionInfoMessage};
use ferroan_diag::{Kind, REGION_INFO_WRITES, refuse};
use ferroan_llsd::{Llsd, Map, from_binary, from_notation, from_xml};
use ferroan_scene::{
    RegionInfoWrite, SettingsSource, TerrainFrame, open_region_settings, store_region_settings_on,
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::config::ObjectStore;
use crate::staff::StaffGate;

/// The cap name `BunchOfCaps.cs` 231 registers.
const CAP_NAME: &str = "DispatchRegionInfo";
/// `HttpResponse.DefaultContentType` (`OSHttpServer/HttpResponse.cs` 10).
/// `DispatchRegionInfo` sets no content type, so every answer carries it.
const DEFAULT_MIME: &str = "text/html;charset=UTF-8";
/// Writes one region may hold in the queue before a write is refused, with
/// the `region.info-writes` readout (`docs/LIMITS.md`). The pin has no bound
/// here — its cap path writes synchronously on the HTTP thread and its (260)
/// path runs on the client's 5000-job packet queue (`LLClientView.cs` 555,
/// 8641; `JobEngine.cs` 182-216) — so this is Ferroan's own: one worker owns
/// the frame, the store and the fan-out, and a region that queues past this
/// is refusing writes rather than letting the frame answer drift.
pub const WRITE_QUEUE: usize = 16;

/// One queued write.
pub struct RegionInfoWriteJob {
    /// The fields to move, already clamped and bucketed.
    pub write: RegionInfoWrite,
    /// What runs after the frame's model move.
    pub stage: WriteStage,
    /// The cap's answer channel. `None` for the (260) path, which has no
    /// HTTP answer and no retry: the pin's packet queue drops a failed job
    /// with a log line (`JobEngine.cs` 246-250) and the connection lives.
    pub reply: Option<oneshot::Sender<Result<(), String>>>,
}

/// What a job runs after the model move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStage {
    /// The pin's full tail: `Save()`, the trigger and the fan-out
    /// (`EstateManagementModule.cs` 628-631).
    Full,
    /// The throw path: the exception escaped `SetRegionInfobyCap` before
    /// `Save()` (597, 609), so the model keeps the keys assigned before it
    /// and nothing else runs.
    ModelOnly,
}

/// Start the region's write worker. One task owns the queue: it moves the
/// model on the frame thread, stores the row and fans the packet out to
/// every client, in the pin's order. The handle ends when the queue closes,
/// which is shutdown: jobs left in it never run and their callers see the
/// dropped answer.
pub fn spawn_write_worker(
    frame: Arc<TerrainFrame>,
    mut inbox: mpsc::Receiver<RegionInfoWriteJob>,
    store: Option<ObjectStore>,
    region: Uuid,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(job) = inbox.recv().await {
            run_job(&frame, job, store.as_ref(), region).await;
        }
    })
}

/// One job end to end, with the outcome logged once here so both callers —
/// the cap's reply and the (260) path's silence — see the same line.
async fn run_job(
    frame: &TerrainFrame,
    job: RegionInfoWriteJob,
    store: Option<&ObjectStore>,
    region: Uuid,
) {
    let RegionInfoWriteJob {
        write,
        stage,
        reply,
    } = job;
    let outcome = write_job(frame, &write, stage, store, region).await;
    if let Err(error) = &outcome {
        tracing::warn!("ferroan-region: the region info write failed: {error}");
    }
    if let Some(reply) = reply {
        let _ = reply.send(outcome);
    }
}

/// The pin's three tail steps, in the pin's order.
async fn write_job(
    frame: &TerrainFrame,
    write: &RegionInfoWrite,
    stage: WriteStage,
    store: Option<&ObjectStore>,
    region: Uuid,
) -> Result<(), String> {
    // The in-place mutation of `Scene.RegionInfo.RegionSettings` (543-563,
    // 580-627): the frame thread applies the write to the installed model and
    // answers with the post-write model, which the save below persists.
    let settings = frame
        .write_region_info(write.clone())
        .map_err(|error| error.to_string())?
        .wait()
        .await
        .map_err(|error| error.to_string())?;
    if stage == WriteStage::ModelOnly {
        // The throw path stopped before `Save()` (597, 609): no store, no
        // trigger, no fan-out. The model keeps the keys assigned before the
        // throw, and the next full write's save carries them (docs/found/
        // Q616.md's half-write entry).
        return Ok(());
    }
    // `RegionSettings.Save()` (565, 628). The pin persists the whole
    // in-memory object, so the row takes the model's ten fields — not the
    // job's own: a throwing write left its prefix in the model, and this
    // save is where the pin would store it. A region with no store configured
    // is the pin's `OnSave?.Invoke` with no subscriber: nothing persists and
    // the write still answers. A store with no row for this region has
    // nothing to modify — the read returned `None`, and a row cannot be
    // invented here — so the save is skipped and logged rather than answered
    // as a failure the model did not earn, and the write falls through to the
    // fan-out below: the pin's settings object is never missing (a lazy
    // getter over fresh C# initialisers) and its fan-out at 631 runs
    // unconditionally, so the packet reaches every client here too
    // (docs/found/Q616.md).
    if let Some(store) = store {
        let row = match open_region_settings(&store.connection, region, store.kind).await {
            Ok(SettingsSource::Row(Some(row))) => Some(*row),
            Ok(SettingsSource::Row(None)) => {
                tracing::warn!(
                    "ferroan-region: the region info write skipped its save, the store has no row for {region}"
                );
                None
            }
            Err(error) => {
                return Err(format!("the settings store read failed: {error}"));
            }
        };
        if let Some(mut row) = row {
            settings.apply_row(&mut row);
            store_region_settings_on(&store.connection, store.kind, &row)
                .await
                .map_err(|error| format!("the settings store write failed: {error}"))?;
        }
    }
    // `SendRegionInfoPacketToAll()` (568, 631): every client gets the new
    // `RegionInfo` packet. The count is the frame's own answer and nothing
    // reads it here; a region with no clients fans out to nobody.
    frame
        .send_region_info_to_all()
        .map_err(|error| error.to_string())?
        .wait()
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Answers the `DispatchRegionInfo` cap for one region.
pub struct RegionInfoWriteCaps {
    /// The region frame, for the presence lookup and the write queue's frame
    /// side. `None` before the frame is up: the handler answers 501, the
    /// pin's no-estate-module answer (`DispatchRegionInfo.cs` 36-40), because
    /// there is no scene to look a presence up in or write to.
    frame: Option<Arc<TerrainFrame>>,
    /// `Scene.RegionInfo.AgentCapacity`, the clamp's upper bound (598-601).
    agent_capacity: i32,
    /// The write queue. Both write paths share one worker.
    jobs: mpsc::Sender<RegionInfoWriteJob>,
    /// The estate gate, bound after the estate store loads. Unbound, the
    /// handler fails closed to 501: the pin's gate always exists beside the
    /// module, and a region that serves caps before binding it has a wiring
    /// bug rather than a rule to answer from.
    gate: Arc<OnceLock<StaffGate>>,
}

impl RegionInfoWriteCaps {
    pub fn new(
        frame: Option<Arc<TerrainFrame>>,
        agent_capacity: i32,
        jobs: mpsc::Sender<RegionInfoWriteJob>,
        gate: Arc<OnceLock<StaffGate>>,
    ) -> Self {
        Self {
            frame,
            agent_capacity,
            jobs,
            gate,
        }
    }

    pub fn service(self: &Arc<Self>) -> CapService {
        let this = Arc::clone(self);
        Arc::new(move |exchange| {
            let this = Arc::clone(&this);
            Box::pin(async move { this.handle(exchange).await })
        })
    }

    /// The handler, in the pin's order.
    async fn handle(&self, exchange: CapExchange) -> CapAnswer {
        if exchange.name != CAP_NAME {
            return CapAnswer::miss();
        }
        // SimpleOSDMapHandler.Handle 91-95, and DispatchRegionInfo 17 again:
        // a method other than POST is 404.
        if exchange.method != "POST" {
            return status(StatusCode::NOT_FOUND, Vec::new());
        }
        // The body deserializes per the pin's 15-byte header sniff
        // (OSDParser.Deserialize); a parse failure is the handler's 400
        // (99-105), a body that is not a map the 400 at 106, and a map with
        // fewer than three keys DispatchRegionInfo's 400 (24).
        let Some(parsed) = parse_body(&exchange.body) else {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        };
        let Llsd::Map(map) = &parsed else {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        };
        if map.len() < 3 {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        }
        let Some(frame) = &self.frame else {
            // DispatchRegionInfo 36-40: no estate module is 501. Moved ahead
            // of the presence check because the lookup needs the scene
            // (docs/found/Q616.md).
            return status(StatusCode::NOT_IMPLEMENTED, Vec::new());
        };
        // DispatchRegionInfo 30, first half: `TryGetScenePresence`. The
        // pin's lookup is a plain dictionary read that cannot fail
        // (`SceneGraph.cs` 1066-1080); the frame's can, when it has stopped,
        // and that is a server fault rather than an absent agent, so it is
        // the 500 the handler's catch would give.
        let present = match frame.presence(exchange.agent_id) {
            Ok(pending) => match pending.wait().await {
                Ok(present) => present,
                Err(error) => {
                    tracing::warn!(
                        "ferroan-region: the DispatchRegionInfo presence read failed: {error}"
                    );
                    return status(StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
                }
            },
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: the DispatchRegionInfo presence read failed: {error}"
                );
                return status(StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
            }
        };
        if present.is_none() {
            return status(StatusCode::UNAUTHORIZED, Vec::new());
        }
        // DispatchRegionInfo 30, second half: `CanIssueEstateCommand`, and
        // 36-40's module gate for the unbound case above.
        let Some(gate) = self.gate.get() else {
            return status(StatusCode::NOT_IMPLEMENTED, Vec::new());
        };
        if !gate.can_issue_estate_command(exchange.agent_id) {
            return status(StatusCode::UNAUTHORIZED, Vec::new());
        }
        // SetRegionInfobyCap (571-631), with the exception its coercions can
        // throw modelled: the keys before the throw stay assigned, the keys
        // after it are never reached, and the job moves the model only.
        let outcome = set_region_info_by_cap(map, self.agent_capacity);
        let (reply, answer) = oneshot::channel();
        let job = RegionInfoWriteJob {
            write: outcome.write,
            stage: if outcome.threw {
                WriteStage::ModelOnly
            } else {
                WriteStage::Full
            },
            reply: Some(reply),
        };
        // The pin writes synchronously here; Ferroan queues, and a queue
        // past its bound is refused with the readout. The (260) path drops
        // the same way (main.rs), as the pin's packet queue drops a job.
        match self.jobs.try_send(job) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                refuse(
                    REGION_INFO_WRITES,
                    Kind::Hard,
                    WRITE_QUEUE as u64,
                    WRITE_QUEUE as u64 + 1,
                    "region-info",
                );
                return status(StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                tracing::warn!(
                    "ferroan-region: the region info write worker is gone; the DispatchRegionInfo write was dropped"
                );
                return status(StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
            }
        }
        // The worker answers when the write has run. The pin's answer comes
        // after its synchronous write; waiting keeps the HTTP response on
        // the far side of the model move, the store and the fan-out.
        match answer.await {
            Ok(Ok(())) if outcome.threw => {
                // The throw path: the model holds the keys assigned before
                // the exception and the answer is the 500 the handler's
                // catch gives (SimpleOSDMapHandler.cs 122-130), which the
                // pin logs nowhere.
                status(StatusCode::INTERNAL_SERVER_ERROR, Vec::new())
            }
            Ok(Ok(())) => status(StatusCode::OK, Vec::new()),
            // The worker logged the failure where it happened.
            Ok(Err(_)) => status(StatusCode::INTERNAL_SERVER_ERROR, Vec::new()),
            Err(_) => {
                tracing::warn!(
                    "ferroan-region: the region info write worker dropped a DispatchRegionInfo job before answering"
                );
                status(StatusCode::INTERNAL_SERVER_ERROR, Vec::new())
            }
        }
    }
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

/// The pin's body sniff: the first 15 bytes, compared ordinally
/// (case-sensitively), pick the parser — `OSDParser.Deserialize`'s header
/// constants and branches. Anything else is the JSON fallback, which the
/// pin parses with LitJson and Ferroan does not: those bodies answer 400
/// here (docs/found/Q616.md). A body shorter than the header fails every
/// test and lands in the same 400, as the pin's does.
fn parse_body(body: &[u8]) -> Option<Llsd> {
    if body.starts_with(b"<llsd>") || body.starts_with(b"<?xml") || body.starts_with(b"<? llsd/xml")
    {
        from_xml(body).ok()
    } else if body.starts_with(b"<? llsd/notatio") {
        from_notation(body).ok()
    } else if body.starts_with(b"<? llsd/binary") {
        from_binary(body).map(|(value, _)| value).ok()
    } else {
        None
    }
}

/// The one exception the pin's coercions throw. `OSDBinary.AsInteger`
/// (StructuredData.cs 1727-1730) reads `value[3]` with no length guard —
/// the base's `< 4` guard at 168-171 is dead code behind the override — so
/// a binary shorter than four bytes throws `IndexOutOfRangeException` out
/// of `SetRegionInfobyCap` and the handler's catch answers 500.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoercionThrow {
    IndexOutOfRange,
}

/// `OSD.AsBoolean` (StructuredData.cs 95-129) with the overrides the
/// variants carry. Every row is measured in fixtures/region-write/cases.txt
/// (`coerce bool` lines), taken from the assemblies the pin links. The
/// pin's `OSDUTF8` variant has no ferroan form and coerces identically to
/// `String` here (the two cases differ only in casing comparison, and both
/// reject the empty string, `"0"` and `"false"`).
fn osd_bool(value: &Llsd) -> bool {
    match value {
        Llsd::Boolean(flag) => *flag,
        Llsd::Integer(number) => *number != 0,
        // `!Double.IsNaN(d) && d != 0` (102-104): NaN is false, and so is
        // negative zero, which `!= 0` alone would pass.
        Llsd::Real(number) => !number.is_nan() && *number != 0.0,
        // OSDString's override (1470-1479): the empty string, `"0"` and
        // `"false"` under invariant ignore-case culture are false, and
        // everything else — `"yes"`, `"False "`, `"true"` — is true.
        Llsd::String(text) => {
            !(text.is_empty() || text == "0" || text.eq_ignore_ascii_case("false"))
        }
        Llsd::Uuid(agent) => !agent.is_nil(),
        Llsd::Map(map) => !map.is_empty(),
        Llsd::Array(items) => !items.is_empty(),
        // Date, Binary, Uri and Undef fall to the default (126-127).
        _ => false,
    }
}

/// `OSD.AsInteger` (StructuredData.cs 132-186) with the overrides. Every
/// row is measured in fixtures/region-write/cases.txt (`coerce int`
/// lines). The pin's `OSDLong` has no ferroan form — `Llsd::Integer` is
/// 32-bit — so its unchecked `(int)value` wrap (1224; fixture rows
/// `Long:max` and `Long:min`) is unreachable here; a body carrying a
/// 64-bit integer is a divergence of the parsers, recorded in
/// docs/found/Q616.md.
fn osd_i32(value: &Llsd) -> Result<i32, CoercionThrow> {
    match value {
        Llsd::Boolean(flag) => Ok(i32::from(*flag)),
        Llsd::Integer(number) => Ok(*number),
        // OSDReal's override (1258-1267): NaN is 0, the bounds clamp, and
        // the rest is `Math.Round` — ties to even, which the fixture
        // confirms (2.5 → 2, 3.5 → 4, -2.5 → -2, -3.5 → -4).
        Llsd::Real(number) => {
            if number.is_nan() {
                Ok(0)
            } else if *number >= i32::MAX as f64 {
                Ok(i32::MAX)
            } else if *number <= i32::MIN as f64 {
                Ok(i32::MIN)
            } else {
                Ok(number.round_ties_even() as i32)
            }
        }
        // OSDString's override (1481-1487): `Double.TryParse` under the
        // current culture with `Float | AllowThousands`, then
        // `(int)Math.Floor` — floor, not the Real path's rounding — and the
        // .NET 10 saturating cast. The source copy at a3596616 shows the
        // two-argument default form here, which the fixture refutes:
        // `1,000` parses under these styles and the `Infinity` words answer
        // 0. A failed parse is 0, and a parsed NaN floors to NaN, which
        // casts to 0. The symbol retry feeds this too: U+221E parses to
        // +infinity, floors to +infinity and saturates the cast to
        // `i32::MAX`, `-U+221E` to `i32::MIN` (the fixture's
        // `coerce int String:<infty>` rows), and a padded NaN floors to 0
        // like every NaN.
        Llsd::String(text) => {
            Ok(parse_double_en_us(text).map_or(0, |parsed| parsed.floor() as i32))
        }
        // OSDBinary's override (1727-1730): the big-endian first four
        // bytes, and the throw below four.
        Llsd::Binary(bytes) => {
            if bytes.len() < 4 {
                return Err(CoercionThrow::IndexOutOfRange);
            }
            let mut head = [0_u8; 4];
            head.copy_from_slice(&bytes[..4]);
            Ok(i32::from_be_bytes(head))
        }
        // OSDArray's override (2189-2197): fewer than four elements is 0;
        // otherwise the first four coerce recursively, wrap to bytes, and
        // combine big-endian. The recursion carries the binary throw.
        Llsd::Array(items) => {
            if items.len() < 4 {
                return Ok(0);
            }
            let mut head = [0_u8; 4];
            for (slot, element) in head.iter_mut().zip(&items[..4]) {
                *slot = osd_i32(element)? as u8;
            }
            Ok(i32::from_be_bytes(head))
        }
        // OSDDate's override (1601-1604) through
        // `Utils.DateTimeToUnixTime`: `(int)(uint)(time - epoch).TotalSeconds`.
        // The fixture's Date rows show .NET 10 clamps a negative double to
        // 0 and saturates past `uint::MAX` to it, and the `(int)` of that
        // wraps — exactly Rust's saturating `as u32` followed by a wrapping
        // `as i32`. Ferroan holds the tick count, so the seconds are the
        // ticks over ten million.
        Llsd::Date(ticks) => Ok((*ticks as f64 / 1e7) as u32 as i32),
        // UUID, Map, Uri and Undef fall to the default (183-184).
        _ => Ok(0),
    }
}

/// `OSD.AsReal` (StructuredData.cs 406-429) with the overrides. Every row
/// is measured in fixtures/region-write/cases.txt (`coerce real` lines).
/// No clamping and no NaN handling: the Real variant passes through, the
/// String variant parses or answers 0, and Date, Binary, Map, UUID, Uri
/// and Undef fall to the default.
fn osd_f64(value: &Llsd) -> f64 {
    match value {
        Llsd::Boolean(flag) => {
            if *flag {
                1.0
            } else {
                0.0
            }
        }
        Llsd::Integer(number) => *number as f64,
        Llsd::Real(number) => *number,
        Llsd::String(text) => parse_double_en_us(text).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// The white characters .NET's number parsers skip: U+0009 through U+000D
/// and U+0020, and nothing else. The fixture's `unicode` and `coerce` rows
/// measure `Double.TryParse` under the coercion's styles refusing a leading
/// or trailing U+0085, U+00A0, U+2003 or U+3000 that `str::trim` would
/// take — a cap body's `agent_limit` `"\u{A0}5"` therefore answers 0 and the
/// clamp takes the capacity itself (docs/found/Q616.md) — while U+000B,
/// U+000C and U+000D parse. The set is ASCII, so no UTF-8 continuation
/// byte can match it. `ferroan-client`'s (260) conversion carries the same
/// helper for the same measurement.
fn is_dotnet_white(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ')
}

/// `String.Trim` under the .NET number parser's white set, where
/// [`str::trim`] takes every Unicode `White_Space` character. The number
/// grammar trims with this; the symbol words [`parse_symbol_word`] retry on
/// `value.Trim()`, which is [`str::trim`]'s own set.
fn dotnet_trim(text: &str) -> &str {
    text.trim_matches(is_dotnet_white)
}

/// The symbol words .NET's `Double.TryParse` retries when the number
/// grammar fails, measured under en-US (the review's .NET 10 probe and the
/// fixture's `coerce real String:<nbsp>NaN` / `<infty>` rows): the text
/// `string.Trim()` — every `char.IsWhiteSpace` character, the set
/// [`str::trim`] takes — minus one optional leading sign, matched against
/// the culture's symbols. en-US `NaNSymbol` is `NaN` in any case and the
/// sign does not change NaN; `PositiveInfinitySymbol` is U+221E, so the
/// symbol alone answers +infinity and a leading sign flips it, and
/// `NegativeInfinitySymbol` `-U+221E` is the signed match. The words
/// `Infinity` and `inf` are not the en-US symbols and match nothing (the
/// fixture answers 0 for them), the case fold is ASCII so the fullwidth
/// `nan` matches nothing, the sign must sit beside the symbol (a U+00A0
/// before the sign leaves `-nan` to parse, a U+00A0 between the sign and
/// the symbol does not: interior white is not trimmed twice), and neither
/// symbol concatenates.
fn parse_symbol_word(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let (negative, rest) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    if rest.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    if rest == "\u{221E}" {
        return Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    None
}

/// `Double.TryParse` with `NumberStyles.Float | NumberStyles.AllowThousands`
/// under the en-US culture, as the pin's String coercions measure: the
/// `coerce int String` and `coerce real String` rows of
/// fixtures/region-write/cases.txt, generated from the assemblies the pin
/// links. The pin's coercion runs under the *current* culture; Ferroan
/// parses en-US always and records the difference in docs/found/Q616.md.
///
/// .NET runs this in two stages, and the fixture measures both. The number
/// grammar takes the text with the parser's own white set (below); when the
/// grammar fails, the culture's symbol words are retried on `value.Trim()`,
/// which trims every Unicode `White_Space` character ([`parse_symbol_word`]),
/// with one optional leading sign. The two stages are disjoint (the symbols
/// carry no digits), so their order is unobservable; the fixture's
/// `coerce real String:<nbsp>NaN` and `<infty>` rows pin the retry, and
/// `<nbsp>5` pins that the grammar keeps the narrower white set.
///
/// The grammar the measurement pins: surrounding whitespace trims — the
/// .NET parser's set above, and no trailing sign, `NumberStyles.Float`
/// carrying `AllowLeadingSign` but not `AllowTrailingSign` (the fixture's
/// `coerce int String:5-` and `convert260` rows pin the refusal); one
/// leading sign; the `nan` word and the infinity symbol are not part of this
/// grammar ([`parse_symbol_word`] matches them on the Unicode trim, the
/// retry the two-stage measurement shows); the `infinity` words and `inf` do
/// **not** parse under these styles — the fixture answers 0 for every
/// one of them, although .NET's default styles take the words; one
/// `e`/`E` exponent whose tail is an optional sign and digits to the end, an
/// overflowing mantissa like `1e400` parsing to infinity; a mantissa of
/// ASCII digits with at most one dot; and group commas skipped only in the
/// integer part and only after a digit, so
/// `1,00` is 100 and `,100`, `1.000,5` and `1,000.5,` do not parse. At
/// least one digit is required.
fn parse_double_en_us(text: &str) -> Option<f64> {
    // The symbol retry runs first: the two stages are disjoint, so the
    // order is unobservable, and the fixture pins both sides of it.
    if let Some(symbol) = parse_symbol_word(text) {
        return Some(symbol);
    }
    let text = dotnet_trim(text);
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (mantissa, exponent) = match rest.find(['e', 'E']) {
        Some(index) => {
            let (mantissa, tail) = rest.split_at(index);
            let mut exponent = String::new();
            let mut digits = &tail[1..];
            if let Some(stripped) = digits.strip_prefix('-') {
                exponent.push('-');
                digits = stripped;
            } else if let Some(stripped) = digits.strip_prefix('+') {
                digits = stripped;
            }
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            exponent.push_str(digits);
            (mantissa, Some(exponent))
        }
        None => (rest, None),
    };
    let mut digits = String::with_capacity(mantissa.len());
    let mut saw_dot = false;
    let mut integer_digits = 0_usize;
    for character in mantissa.chars() {
        if character.is_ascii_digit() {
            digits.push(character);
            if !saw_dot {
                integer_digits += 1;
            }
        } else if character == '.' {
            if saw_dot {
                return None;
            }
            saw_dot = true;
            digits.push('.');
        } else if character == ',' {
            // The lenient group separator: allowed in the integer part,
            // only after a digit, and skipped rather than counted.
            if saw_dot || integer_digits == 0 {
                return None;
            }
        } else {
            return None;
        }
    }
    if !digits.chars().any(|character| character.is_ascii_digit()) {
        return None;
    }
    let mut cleaned =
        String::with_capacity(digits.len() + exponent.as_deref().map_or(0, |ex| ex.len() + 1) + 1);
    if negative {
        cleaned.push('-');
    }
    cleaned.push_str(&digits);
    if let Some(exponent) = exponent {
        cleaned.push('e');
        cleaned.push_str(&exponent);
    }
    cleaned.parse::<f64>().ok()
}

/// `Maturity` from the level (558-563 and 610-617): 13 and below is 0, 21
/// and below is 1, above that 2. The fixture measures both walks: the
/// `cap bucket-sim_access-*` and `handler mature_*` lines.
fn bucket_maturity(level: i32) -> i32 {
    if level <= 13 {
        0
    } else if level <= 21 {
        1
    } else {
        2
    }
}

/// What [`set_region_info_by_cap`] made of a body: the write, and whether a
/// coercion threw and stopped the key walk.
struct CapOutcome {
    write: RegionInfoWrite,
    threw: bool,
}

/// `EstateManagementModule.SetRegionInfobyCap` (571-631): one optional key
/// per field, in the source's order, with the `agent_limit` clamp (598-601)
/// and the `sim_access` bucket (610-617) applied before the value lands.
/// The pin's `tmp is not null` test never fires on a parsed body — the
/// parsers produce undefined, not null — so a missing key is the only skip,
/// and `TryGetValue` is the map lookup below.
///
/// A coercion that throws stops the walk: the keys already assigned stay
/// assigned (the pin mutates the settings object key by key), the keys after
/// the throw are never reached, and `threw` tells the caller the job moves
/// the model only — the pin's exception escapes before `Save()`.
fn set_region_info_by_cap(map: &Map, capacity: i32) -> CapOutcome {
    let mut write = RegionInfoWrite::default();
    let mut threw = false;
    if let Some(value) = map.get("block_terraform") {
        write.block_terraform = Some(osd_bool(value));
    }
    if let Some(value) = map.get("block_fly") {
        write.block_fly = Some(osd_bool(value));
    }
    if let Some(value) = map.get("allow_damage") {
        write.allow_damage = Some(osd_bool(value));
    }
    if let Some(value) = map.get("allow_land_resell") {
        write.allow_land_resell = Some(osd_bool(value));
    }
    if let Some(value) = map.get("agent_limit") {
        match osd_i32(value) {
            Ok(max_agents) => {
                // 598-601: kept only above 1 and at most the capacity, and
                // the capacity itself otherwise.
                write.agent_limit = Some(if max_agents > 1 && max_agents <= capacity {
                    max_agents
                } else {
                    capacity
                });
            }
            Err(_) => threw = true,
        }
    }
    if !threw && let Some(value) = map.get("prim_bonus") {
        write.object_bonus = Some(osd_f64(value));
    }
    if !threw && let Some(value) = map.get("sim_access") {
        match osd_i32(value) {
            Ok(level) => write.maturity = Some(bucket_maturity(level)),
            Err(_) => threw = true,
        }
    }
    if !threw {
        if let Some(value) = map.get("restrict_pushobject") {
            write.restrict_pushing = Some(osd_bool(value));
        }
        if let Some(value) = map.get("allow_parcel_changes") {
            write.allow_land_join_divide = Some(osd_bool(value));
        }
        if let Some(value) = map.get("block_parcel_search") {
            write.block_show_in_search = Some(osd_bool(value));
        }
    }
    CapOutcome { write, threw }
}

/// The (260) `setregioninfo` write: `EstateSetRegionInfoHandler` (540-568)
/// on the nine converted parameters. Every field the handler assigns is
/// `Some` — the handler takes its arguments by value and has no "leave
/// alone" — and `block_show_in_search` has no parameter, so it stays `None`
/// (the handler never assigns it; 540-568 has no `BlockShowInSearch` line).
///
/// The double negation of `blockLandResell` (`LLClientView.cs` 11034 passes
/// `!convertParamStringToBool(param[3])`, and 546 stores `!blockLandResell`)
/// cancels to the parameter's own conversion, which is what
/// [`SetRegionInfoMessage::block_land_resell`] already inverts once.
pub fn write_from_message(message: &SetRegionInfoMessage, capacity: i32) -> RegionInfoWrite {
    let max_agents = i32::from(message.max_agents);
    RegionInfoWrite {
        block_terraform: Some(message.block_terraform),
        block_fly: Some(message.no_fly),
        allow_damage: Some(message.allow_damage),
        allow_land_resell: Some(!message.block_land_resell),
        restrict_pushing: Some(message.restrict_push_object),
        allow_land_join_divide: Some(message.allow_parcel_changes),
        block_show_in_search: None,
        agent_limit: Some(if max_agents > 1 && max_agents <= capacity {
            max_agents
        } else {
            capacity
        }),
        // 556: the handler's `float` parameter widens to the `double`
        // `ObjectBonus` holds. The narrowing to float already happened at
        // `LLClientView.cs` 11036, before the message was converted.
        object_bonus: Some(f64::from(message.object_bonus_factor)),
        maturity: Some(bucket_maturity(i32::from(message.mature_level))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_client::{CapGrantSet, CapTarget, CapsRegistry};
    use ferroan_llsd::{Map, to_binary, to_notation, to_xml};
    use ferroan_scene::{
        AvatarLook, AvatarPacket, DeleteRights, ObjectStoreKind, Presence, ViewerLink,
    };

    /// The capacity the clamp tables measure against (the fixture's world
    /// sets `AgentCapacity` to 100, and every `cap clamp-*` row clamps to
    /// it).
    const CAPACITY: i32 = 100;
    /// The test agent: present, and the estate owner of the test region.
    const AGENT: u128 = 9;
    /// The row `fixtures/db/sqlite/RegionStore.db` carries (the settings
    /// writer's own test region).
    fn stored_region() -> Uuid {
        Uuid::parse_str("11111111-1111-1111-1111-111111111111").unwrap()
    }

    fn map_of(pairs: &[(&str, Llsd)]) -> Map {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert((*key).to_owned(), value.clone());
        }
        map
    }

    fn body(pairs: &[(&str, Llsd)]) -> Vec<u8> {
        to_xml(&Llsd::Map(map_of(pairs)))
    }

    fn exchange(method: &str, body: Vec<u8>) -> CapExchange {
        exchange_for(Uuid::from_u128(AGENT), method, body)
    }

    fn exchange_for(agent: Uuid, method: &str, body: Vec<u8>) -> CapExchange {
        CapExchange {
            name: CAP_NAME.to_owned(),
            path: "/CAPS/x0000/".to_owned(),
            method: method.to_owned(),
            query: String::new(),
            range: None,
            body,
            agent_id: agent,
            peer: None,
        }
    }

    fn test_config(owner: Uuid) -> crate::config::RegionConfig {
        let base = "http://127.0.0.1:9000";
        let server = ferroan_config::Config::parse(&format!(
            "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n[GridService]\nGridServerURI={base}\n[PresenceService]\nPresenceServerURI={base}\n[GridUserService]\nGridUserServerURI={base}\n[Map]\nGenerateMaptiles=false\n[Estates]\nDefaultEstateOwnerUUID={owner}\n"
        ))
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Fixture Region]\nRegionUUID=00000000-0000-0000-0000-000000000007\nLocation=1000,1000\nInternalAddress=127.0.0.1\nInternalPort=9000\nExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        crate::config::RegionConfig::from_configs(&server, &regions).unwrap()
    }

    fn gate_for(owner: Uuid) -> Arc<OnceLock<StaffGate>> {
        let gate = Arc::new(OnceLock::new());
        // `OnceLock::set` answers `Err(StaffGate)`, which carries no `Debug`,
        // so the assertion is on the result rather than an unwrap.
        assert!(
            gate.set(StaffGate::from_config(&test_config(owner)))
                .is_ok()
        );
        gate
    }

    fn presence() -> Presence {
        Presence {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            control_flags: 0,
            draw_distance: 16.0,
        }
    }

    async fn present_frame(agent: Uuid) -> Arc<TerrainFrame> {
        let frame = Arc::new(
            TerrainFrame::start_without_map()
                .expect("a region with no heightmap still starts a frame"),
        );
        frame
            .post_login(agent, presence(), agent)
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
    }

    fn scratch_store(name: &str) -> (ferroan_testkit::TempDir, String) {
        let dir = ferroan_testkit::TempDir::new(&format!("ferroan-region-info-write-{name}"));
        let path = dir.path().join("RegionStore.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/db/sqlite/RegionStore.db"),
            &path,
        )
        .unwrap();
        (
            dir,
            format!("URI=file:{};UseUTF16Encoding=True", path.display()),
        )
    }

    /// A frame, a present agent, a gate whose owner is that agent, an idle
    /// worker and the cap in front of them: the arrangement the 200 and 500
    /// paths need, with the store left to each test.
    /// Three keys, the handler's minimum (`DispatchRegionInfo.cs` 24).
    fn three_keys() -> Vec<(&'static str, Llsd)> {
        vec![
            ("block_terraform", Llsd::Boolean(true)),
            ("block_fly", Llsd::Boolean(false)),
            ("allow_damage", Llsd::Boolean(false)),
        ]
    }

    /// A frame with the agent present, a gate whose owner is that agent, an
    /// idle worker on the queue and the cap in front of them: the arrangement
    /// the 200 and 400 paths need. The worker outlives the call — dropping
    /// the handle detaches the task — and the store is left to the caller.
    struct Rig {
        caps: Arc<RegionInfoWriteCaps>,
        frame: Arc<TerrainFrame>,
    }

    async fn rig(store: Option<ObjectStore>) -> Rig {
        let agent = Uuid::from_u128(AGENT);
        let frame = present_frame(agent).await;
        let (jobs, inbox) = mpsc::channel(WRITE_QUEUE);
        let _worker = spawn_write_worker(Arc::clone(&frame), inbox, store, stored_region());
        let caps = Arc::new(RegionInfoWriteCaps::new(
            Some(Arc::clone(&frame)),
            CAPACITY,
            jobs,
            gate_for(agent),
        ));
        Rig { caps, frame }
    }

    /// `OSD.AsBoolean` (StructuredData.cs 95-129) with the overrides, row
    /// by row against the `coerce bool` lines of
    /// fixtures/region-write/cases.txt, measured from the
    /// OpenMetaverse.StructuredData 1.2.9 the pin links. Every row here is
    /// one fixture line.
    #[test]
    fn the_bool_table_matches_the_pin() {
        let mut one_entry = Map::new();
        one_entry.insert("k".to_owned(), Llsd::Integer(1));
        let cases: Vec<(&str, Llsd, bool)> = vec![
            ("Boolean:1", Llsd::Boolean(true), true),
            ("Boolean:0", Llsd::Boolean(false), false),
            ("Integer:0", Llsd::Integer(0), false),
            ("Integer:1", Llsd::Integer(1), true),
            ("Integer:-3", Llsd::Integer(-3), true),
            ("Real:0", Llsd::Real(0.0), false),
            ("Real:2.5", Llsd::Real(2.5), true),
            // `!Double.IsNaN(d) && d != 0` (102-104): NaN is false although
            // `NaN != 0` alone would pass it.
            ("Real:NaN", Llsd::Real(f64::NAN), false),
            // Negative zero equals zero, so `d != 0` rejects it.
            ("Real:-0", Llsd::Real(-0.0), false),
            ("String:", Llsd::String(String::new()), false),
            ("String:0", Llsd::String("0".to_owned()), false),
            ("String:false", Llsd::String("false".to_owned()), false),
            ("String:FALSE", Llsd::String("FALSE".to_owned()), false),
            ("String:yes", Llsd::String("yes".to_owned()), true),
            ("String:true", Llsd::String("true".to_owned()), true),
            // The trailing space makes it a different string, and anything
            // outside the three rejects is true (OSDString 1470-1479).
            ("String:False ", Llsd::String("False ".to_owned()), true),
            (
                "UUID:non-nil",
                Llsd::Uuid(Uuid::parse_str("a3794f65-d89a-493e-935f-a84d4cb62320").unwrap()),
                true,
            ),
            ("UUID:nil", Llsd::Uuid(Uuid::nil()), false),
            ("Date", Llsd::Date(41_740_000_000_000_000), false),
            ("Map empty", Llsd::Map(Map::new()), false),
            ("Map", Llsd::Map(one_entry), true),
            ("Array empty", Llsd::Array(Vec::new()), false),
            ("Array", Llsd::Array(vec![Llsd::Integer(1)]), true),
            ("Binary", Llsd::Binary(vec![1]), false),
            ("Binary empty", Llsd::Binary(Vec::new()), false),
            ("URI", Llsd::Uri("http://x/".to_owned()), false),
            ("Undef", Llsd::Undef, false),
        ];
        for (label, value, expected) in cases {
            assert_eq!(osd_bool(&value), expected, "{label}");
        }
    }

    /// `OSD.AsInteger` (StructuredData.cs 132-186) with the overrides, row
    /// by row against the `coerce int` lines of
    /// fixtures/region-write/cases.txt. The pin's `OSDLong` rows (the
    /// unchecked `(int)value` wrap at 1224) have no ferroan form and are
    /// unreachable; `Llsd::Integer` is 32-bit.
    #[test]
    fn the_integer_table_matches_the_pin() {
        let cases: Vec<(&str, Llsd, Result<i32, CoercionThrow>)> = vec![
            ("Boolean:1", Llsd::Boolean(true), Ok(1)),
            ("Boolean:0", Llsd::Boolean(false), Ok(0)),
            ("Integer:42", Llsd::Integer(42), Ok(42)),
            ("Integer:-7", Llsd::Integer(-7), Ok(-7)),
            // The Real path rounds, ties to even (OSDReal 1258-1267), with
            // NaN at 0 and the bounds clamped before the rounding.
            ("Real:2.5", Llsd::Real(2.5), Ok(2)),
            ("Real:-2.5", Llsd::Real(-2.5), Ok(-2)),
            ("Real:2.4", Llsd::Real(2.4), Ok(2)),
            ("Real:3.5", Llsd::Real(3.5), Ok(4)),
            ("Real:-3.5", Llsd::Real(-3.5), Ok(-4)),
            ("Real:NaN", Llsd::Real(f64::NAN), Ok(0)),
            ("Real:1e300", Llsd::Real(1e300), Ok(i32::MAX)),
            ("Real:-1e300", Llsd::Real(-1e300), Ok(i32::MIN)),
            // The String path floors instead of rounding (OSDString
            // 1481-1487): 3.5 floors to 3 where the Real path rounds to 4.
            ("String:3.5", Llsd::String("3.5".to_owned()), Ok(3)),
            ("String:-3.2", Llsd::String("-3.2".to_owned()), Ok(-4)),
            // The binary form: the big-endian first four bytes (OSDBinary
            // 1727-1730), and the throw below four — the override dropped
            // the base's length guard (168-171).
            (
                "Binary:AAEAAA==",
                Llsd::Binary(vec![0x00, 0x01, 0x00, 0x00]),
                Ok(65536),
            ),
            (
                "Binary:AQI=",
                Llsd::Binary(vec![1, 2]),
                Err(CoercionThrow::IndexOutOfRange),
            ),
            (
                "Binary empty",
                Llsd::Binary(Vec::new()),
                Err(CoercionThrow::IndexOutOfRange),
            ),
            // The Date form (OSDDate 1601-1604 through DateTimeToUnixTime);
            // the tick count is 86400 seconds over ten million.
            ("Date:1970-01-02", Llsd::Date(864_000_000_000), Ok(86400)),
            // The array form (OSDArray 2189-2197): fewer than four elements
            // is 0 with the elements uncoerced, and otherwise the first four
            // wrap to bytes and combine big-endian.
            (
                "array3",
                Llsd::Array(vec![Llsd::Integer(7), Llsd::Integer(8), Llsd::Integer(9)]),
                Ok(0),
            ),
            // The count check precedes the coercion, so a short array whose
            // first element would throw answers 0 without throwing.
            (
                "array3 with a throwing first",
                Llsd::Array(vec![
                    Llsd::Binary(vec![1]),
                    Llsd::Integer(0),
                    Llsd::Integer(0),
                ]),
                Ok(0),
            ),
            (
                "array4 big-endian",
                Llsd::Array(vec![
                    Llsd::Integer(0),
                    Llsd::Integer(1),
                    Llsd::Integer(0),
                    Llsd::Integer(16),
                ]),
                Ok(65552),
            ),
            (
                "array4 wrapping to a byte",
                Llsd::Array(vec![
                    Llsd::Integer(300),
                    Llsd::Integer(0),
                    Llsd::Integer(0),
                    Llsd::Integer(0),
                ]),
                Ok(44 << 24),
            ),
            (
                "array4 negative to a byte",
                Llsd::Array(vec![
                    Llsd::Integer(-1),
                    Llsd::Integer(0),
                    Llsd::Integer(0),
                    Llsd::Integer(0),
                ]),
                Ok(255 << 24),
            ),
            // The recursion into the elements carries the binary throw.
            (
                "array4 with a throwing element",
                Llsd::Array(vec![
                    Llsd::Integer(0),
                    Llsd::Binary(vec![1]),
                    Llsd::Integer(0),
                    Llsd::Integer(0),
                ]),
                Err(CoercionThrow::IndexOutOfRange),
            ),
            // UUID, Map, Uri and Undef fall to the default (183-184).
            ("UUID", Llsd::Uuid(Uuid::from_u128(5)), Ok(0)),
            ("Map", Llsd::Map(Map::new()), Ok(0)),
            ("URI", Llsd::Uri("http://x/".to_owned()), Ok(0)),
            ("Undef", Llsd::Undef, Ok(0)),
        ];
        for case in cases {
            let (label, value, expected) = case;
            assert_eq!(osd_i32(&value), expected, "{label}");
        }
    }

    /// The String rows of the integer table, against the `coerce int
    /// String:*` rows of fixtures/region-write/cases.txt: `Double.TryParse`
    /// then `(int)Math.Floor`, the .NET 10 saturating cast, and a failed
    /// parse at 0. The floor is not the Real path's rounding: 3.5 floors to
    /// 3 and 2.5 to 2. Rows beyond the fixture's set (`5.`, `.5`, `+5`,
    /// `1e300`, `1e-2`, …) follow the same rules.
    #[test]
    fn the_string_integer_table_matches_the_pin() {
        let cases: Vec<(&str, i32)> = vec![
            ("5", 5),
            ("5.9", 5),
            ("-3.2", -4),
            ("abc", 0),
            ("", 0),
            ("1e2", 100),
            (" 5 ", 5),
            ("1,000", 1000),
            ("1,00", 100),
            ("1,000,", 1000),
            ("1,,00", 100),
            // The words: `nan` parses — and floors to 0 like every NaN —
            // while the `infinity` words and `inf` do not parse under these
            // styles and answer 0. The fixture refutes the default-style
            // reading, under which the infinity words would saturate.
            ("NaN", 0),
            ("-NaN", 0),
            ("+NaN", 0),
            ("nAn", 0),
            ("Infinity", 0),
            ("-Infinity", 0),
            ("infinity", 0),
            ("Infinity ", 0),
            ("inf", 0),
            ("5.", 5),
            (".5", 0),
            ("+5", 5),
            // The saturating cast: 2147483648 floors to itself and then
            // saturates, exactly as `(int)Math.Floor` does in .NET 10.
            ("2147483648", i32::MAX),
            ("-2147483649", i32::MIN),
            ("1e300", i32::MAX),
            ("-1e300", i32::MIN),
            ("2.5", 2),
            ("3.5", 3),
            ("-0", 0),
            ("1e-2", 0),
            ("  +1,234.50  ", 1234),
            ("12345678901234567890", i32::MAX),
            ("9223372036854775808", i32::MAX),
            ("1e400", i32::MAX),
            // The white inside and outside the parser's set and the trailing
            // sign: U+000B and U+000C parse and floor like any digit run,
            // the other four and the sign fail it and answer 0, so the cap's
            // `agent_limit` "\u{A0}5" clamps to the capacity itself (the
            // fixture's `coerce int String` rows for all nine).
            ("\u{A0}5", 0),
            ("5\u{A0}", 0),
            ("\u{3000}5", 0),
            ("\u{85}5", 0),
            ("\u{2003}5", 0),
            ("\u{b}5", 5),
            ("\u{c}5", 5),
            ("5-", 0),
            ("1.5-", 0),
            // The symbol retry's infinity symbol: U+221E parses to +infinity,
            // floors to +infinity and the saturating cast takes `i32::MAX`;
            // `-U+221E` to `i32::MIN` (the fixture's `coerce int String:<infty>`
            // rows). The padded NaN floors to 0 like every NaN, which a failed
            // parse answers too, so only the symbol rows tell the retry apart
            // on this path.
            ("\u{A0}NaN", 0),
            ("\u{221E}", i32::MAX),
            ("-\u{221E}", i32::MIN),
        ];
        for (text, expected) in cases {
            assert_eq!(
                osd_i32(&Llsd::String(text.to_owned())),
                Ok(expected),
                "String:{text:?}"
            );
        }
    }

    /// `OSD.AsReal` (StructuredData.cs 406-429) with the overrides, row by
    /// row against the `coerce real` lines of
    /// fixtures/region-write/cases.txt. No clamping and no NaN handling:
    /// the Real variant passes through and the default is 0.
    #[test]
    fn the_real_table_matches_the_pin() {
        let cases: Vec<(&str, Llsd, f64)> = vec![
            ("Boolean:1", Llsd::Boolean(true), 1.0),
            ("Boolean:0", Llsd::Boolean(false), 0.0),
            ("Integer:3", Llsd::Integer(3), 3.0),
            ("Integer:-2", Llsd::Integer(-2), -2.0),
            ("Real:1.5", Llsd::Real(1.5), 1.5),
            ("Real:0", Llsd::Real(0.0), 0.0),
            ("String:1.5", Llsd::String("1.5".to_owned()), 1.5),
            ("String:2", Llsd::String("2".to_owned()), 2.0),
            ("String:abc", Llsd::String("abc".to_owned()), 0.0),
            ("String:", Llsd::String(String::new()), 0.0),
            ("String:1e3", Llsd::String("1e3".to_owned()), 1000.0),
            // The fixture's word and overflow rows: the `nan` words parse
            // to NaN, the `infinity` words and `inf` do not parse and
            // answer 0, an overflowing mantissa parses to infinity, and
            // the group comma parses under these styles.
            ("String:NaN", Llsd::String("NaN".to_owned()), f64::NAN),
            ("String:-NaN", Llsd::String("-NaN".to_owned()), f64::NAN),
            ("String:nan", Llsd::String("nan".to_owned()), f64::NAN),
            ("String:Infinity", Llsd::String("Infinity".to_owned()), 0.0),
            (
                "String:-Infinity",
                Llsd::String("-Infinity".to_owned()),
                0.0,
            ),
            ("String:inf", Llsd::String("inf".to_owned()), 0.0),
            (
                "String:1e400",
                Llsd::String("1e400".to_owned()),
                f64::INFINITY,
            ),
            ("String:1,000", Llsd::String("1,000".to_owned()), 1000.0),
            (
                "String: +1,234.50 ",
                Llsd::String(" +1,234.50 ".to_owned()),
                1234.5,
            ),
            // The white inside and outside the parser's set and the trailing
            // sign: U+000B and U+000C parse to 5.0, the other four and the
            // sign fail and answer 0 (the fixture's `coerce real String`
            // rows for all nine).
            ("String:<nbsp>5", Llsd::String("\u{A0}5".to_owned()), 0.0),
            ("String:<ideo>5", Llsd::String("\u{3000}5".to_owned()), 0.0),
            ("String:<nel>5", Llsd::String("\u{85}5".to_owned()), 0.0),
            ("String:<emsp>5", Llsd::String("\u{2003}5".to_owned()), 0.0),
            ("String:<vtab>5", Llsd::String("\u{b}5".to_owned()), 5.0),
            ("String:<ff>5", Llsd::String("\u{c}5".to_owned()), 5.0),
            ("String:5-", Llsd::String("5-".to_owned()), 0.0),
            ("String:1.5-", Llsd::String("1.5-".to_owned()), 0.0),
            // The symbol retry (the review's FIX): a U+00A0- or U+3000-padded
            // NaN parses where the grammar's white set refuses the same
            // padding on a number, the sign must sit beside the symbol (the
            // `String:-<nbsp>nan` row fails), and the en-US infinity symbol
            // U+221E parses signed while the words `Infinity` and `inf` above
            // answer 0 (the fixture's `coerce real String` rows for all
            // nine).
            (
                "String:<nbsp>NaN",
                Llsd::String("\u{A0}NaN".to_owned()),
                f64::NAN,
            ),
            (
                "String:NaN<ideo>",
                Llsd::String("NaN\u{3000}".to_owned()),
                f64::NAN,
            ),
            (
                "String:<nbsp>-nan",
                Llsd::String("\u{A0}-nan".to_owned()),
                f64::NAN,
            ),
            (
                "String:-<nbsp>nan",
                Llsd::String("-\u{A0}nan".to_owned()),
                0.0,
            ),
            (
                "String:<infty>",
                Llsd::String("\u{221E}".to_owned()),
                f64::INFINITY,
            ),
            (
                "String:-<infty>",
                Llsd::String("-\u{221E}".to_owned()),
                f64::NEG_INFINITY,
            ),
            (
                "String:+<infty>",
                Llsd::String("+\u{221E}".to_owned()),
                f64::INFINITY,
            ),
            (
                "String:<nbsp><infty>",
                Llsd::String("\u{A0}\u{221E}".to_owned()),
                f64::INFINITY,
            ),
            (
                "String:<infty><infty>",
                Llsd::String("\u{221E}\u{221E}".to_owned()),
                0.0,
            ),
            ("Real:NaN", Llsd::Real(f64::NAN), f64::NAN),
            ("Real:Infinity", Llsd::Real(f64::INFINITY), f64::INFINITY),
            // The default family (425-427): Date, Binary, Map, UUID, Uri and
            // Undef all answer 0 (fixture rows).
            ("Date", Llsd::Date(864_000_000_000), 0.0),
            ("Binary", Llsd::Binary(vec![1, 2, 3, 4]), 0.0),
            ("Map", Llsd::Map(Map::new()), 0.0),
            ("UUID", Llsd::Uuid(Uuid::from_u128(5)), 0.0),
            ("URI", Llsd::Uri("http://x/".to_owned()), 0.0),
            ("Undef", Llsd::Undef, 0.0),
        ];
        for (label, value, expected) in cases {
            let actual = osd_f64(&value);
            if expected.is_nan() {
                assert!(actual.is_nan(), "{label}");
            } else {
                assert_eq!(actual, expected, "{label}");
            }
        }
    }

    /// The grammar behind [`parse_double_en_us`]: the fixture's
    /// `coerce int/real String:*` parses first, then the words the fixture
    /// measures, then the rejects — including the two non-ASCII digit
    /// families and the words `inf` and the `infinity` forms, which do not
    /// parse under the override's styles. The rejects and some parses
    /// extend the same grammar past the fixture's set (a grammar probe
    /// measured under the same styles; not committed).
    #[test]
    fn the_string_parse_table_matches_try_parse() {
        let parses: Vec<(&str, f64)> = vec![
            ("5.9", 5.9),
            ("-3.2", -3.2),
            ("1e2", 100.0),
            (" 5 ", 5.0),
            ("1,000", 1000.0),
            ("1,00", 100.0),
            ("1,000,", 1000.0),
            ("1,,00", 100.0),
            ("5.", 5.0),
            (".5", 0.5),
            ("+5", 5.0),
            ("1E2", 100.0),
            ("1,000.5", 1000.5),
            ("1,000,000.25", 1000000.25),
            ("1e-2", 0.01),
            ("  +1,234.50  ", 1234.5),
            ("0.0", 0.0),
            ("2.5", 2.5),
            ("3.5", 3.5),
            // The trim is the .NET parser's white set, U+0009 through U+000D
            // and U+0020: a tab, a newline, a vertical tab and a form feed
            // all go (the fixture's `coerce * String:<vtab>5` and `<ff>5`
            // rows measure the coercion path's view of the two the table
            // above does not carry).
            ("\t7", 7.0),
            ("7\n", 7.0),
            ("\u{b}7", 7.0),
            ("\u{c}7", 7.0),
        ];
        for (text, expected) in parses {
            assert_eq!(parse_double_en_us(text), Some(expected), "{text:?}");
        }
        // The `nan` word, any case and sign, parses to NaN; the `infinity`
        // words do not parse under these styles, where .NET's default
        // styles would take them (the fixture answers 0 for every form). The
        // symbol retry measures on the Unicode trim: the padded words parse,
        // the sign must sit beside the symbol, the en-US infinity symbol
        // U+221E parses signed, and neither symbol concatenates (the
        // fixture's `coerce real String` rows for all of them).
        assert!(parse_double_en_us("NaN").is_some_and(|value| value.is_nan()));
        assert!(parse_double_en_us("-NaN").is_some_and(|value| value.is_nan()));
        assert!(parse_double_en_us("nan").is_some_and(|value| value.is_nan()));
        assert_eq!(parse_double_en_us("Infinity"), None);
        assert_eq!(parse_double_en_us("infinity"), None);
        assert_eq!(parse_double_en_us("iNfInItY"), None);
        assert_eq!(parse_double_en_us("-Infinity"), None);
        assert_eq!(parse_double_en_us("1e400"), Some(f64::INFINITY));
        assert_eq!(parse_double_en_us("-0"), Some(-0.0));
        assert!(parse_double_en_us("\u{A0}NaN").is_some_and(|value| value.is_nan()));
        assert!(parse_double_en_us("NaN\u{3000}").is_some_and(|value| value.is_nan()));
        assert!(parse_double_en_us("\u{A0}-nan").is_some_and(|value| value.is_nan()));
        assert_eq!(parse_double_en_us("-\u{A0}nan"), None);
        assert_eq!(parse_double_en_us("NaN-"), None);
        assert_eq!(parse_double_en_us("\u{221E}"), Some(f64::INFINITY));
        assert_eq!(parse_double_en_us("-\u{221E}"), Some(f64::NEG_INFINITY));
        assert_eq!(parse_double_en_us("+\u{221E}"), Some(f64::INFINITY));
        assert_eq!(parse_double_en_us("\u{A0}\u{221E}"), Some(f64::INFINITY));
        assert_eq!(parse_double_en_us("\u{221E}\u{221E}"), None);
        // The fullwidth `nan` matches nothing: the case fold is ASCII.
        assert_eq!(parse_double_en_us("\u{FF4E}\u{FF41}\u{FF4E}"), None);
        let rejects = [
            "abc",
            "",
            ",100",
            "0x10",
            "0x1p3",
            "1e",
            "1e+",
            ".",
            "1_000",
            "TRUE",
            "5 5",
            "d5",
            "5d",
            "  ",
            "1.000,5",
            "1,000.5,",
            ".,",
            // "inf" is not a word .NET's TryParse accepts, in any case or
            // sign, although Rust's own parser would.
            "inf",
            "INF",
            "+inf",
            "-inf",
            "e5",
            "5e",
            "--5",
            "++5",
            "1.2e3.4",
            // The two non-ASCII digit families: ASCII digits only. The
            // fixture's `unicode` rows record the pin answering 0 (the
            // failed parse) for `١٢٣` and the (260) conversions throwing
            // `EX:FormatException` for `１２`.
            "\u{661}\u{662}\u{663}",
            "\u{FF11}\u{FF12}",
            // The white outside the parser's set: a leading or trailing
            // U+0085, U+00A0, U+2003 or U+3000 fails every one of the three
            // parsers — the fixture's `coerce int/real String:<nel>5`,
            // `<emsp>5`, `<nbsp>5`, `5<nbsp>` and `<ideo>5` rows answer 0,
            // so the cap's `agent_limit` "\u{A0}5" clamps to the capacity.
            // `str::trim` would have taken all four. The symbol retry does
            // not change these: a digit run is not a symbol word, so the
            // Unicode trim finds nothing to match.
            "\u{85}5",
            "\u{A0}5",
            "5\u{A0}",
            "\u{2003}5",
            "\u{3000}5",
            // The trailing sign: `NumberStyles.Float` carries no
            // `AllowTrailingSign`, so the cap's coercion refuses what the
            // decimal parse takes (the fixture's `coerce * String:5-`).
            "5-",
            "1.5-",
            " 5- ",
        ];
        for text in rejects {
            assert_eq!(parse_double_en_us(text), None, "{text:?}");
        }
    }

    /// The Date form through `(int)(uint)TotalSeconds`, against the
    /// fixture's `coerce int Date:*` rows: .NET 10 clamps a negative double
    /// to 0, saturates past `uint::MAX` to it, and the `(int)` of that
    /// wraps — which is Rust's saturating `as u32` followed by a wrapping
    /// `as i32`, value for value. The rows beyond the fixture's set follow
    /// the same saturations.
    #[test]
    fn the_date_integer_follows_the_fixture() {
        let cases: Vec<(&str, i64, i32)> = vec![
            // The fixture's anchor: 1970-01-02 is 86400 seconds.
            ("1970-01-02", 864_000_000_000, 86400),
            ("epoch", 0, 0),
            ("half a second truncates", 5_000_000, 0),
            // Pre-epoch clamps to 0 rather than wrapping negative.
            ("pre-epoch", -864_000_000_000, 0),
            ("far pre-epoch", -1_000_000_000_000_000_000, 0),
            // 2^31-1 seconds still fits the signed int after the wrap. The
            // tick count is the seconds over ten million.
            ("2^31-1 seconds", 21_474_836_470_000_000, i32::MAX),
            // 2^31 seconds wraps to the negative bound through the (int).
            ("2^31 seconds", 21_474_836_480_000_000, i32::MIN),
            // Past uint::MAX the (uint) saturates to it, and the (int) wraps
            // it to -1.
            ("uint::MAX seconds", 42_949_672_950_000_000, -1),
            ("one past", 42_949_672_960_000_000, -1),
            ("a huge date", 9_000_000_000_000_000_000, -1),
        ];
        for (label, ticks, expected) in cases {
            assert_eq!(osd_i32(&Llsd::Date(ticks)), Ok(expected), "{label}");
        }
    }

    /// The pin's 15-byte header sniff (OSDParser.Deserialize), including the
    /// two forms that fall to the JSON branch Ferroan does not parse.
    #[test]
    fn the_sniff_picks_the_parser_like_the_pin() {
        let mut map = Map::new();
        map.insert("a".to_owned(), Llsd::Integer(1));
        map.insert("b".to_owned(), Llsd::Integer(2));
        map.insert("c".to_owned(), Llsd::Integer(3));
        let value = Llsd::Map(map);

        // "<llsd>" and the XML declaration are the XML forms.
        assert!(matches!(parse_body(&to_xml(&value)), Some(Llsd::Map(_))));
        let mut declared = b"<?xml version=\"1.0\"?>\n".to_vec();
        declared.extend_from_slice(&to_xml(&value));
        assert!(
            matches!(parse_body(&declared), Some(Llsd::Map(_))),
            "the XML declaration routes to the XML parser"
        );

        // The notation and binary headers, spaced exactly as the pin's sniff
        // compares them ordinally. The notation framing without the newline
        // is the pin's own serializer's (fixtures/region-write's
        // "sniff-header notation-framed" line: `<? llsd/notation ?>{'a':`),
        // and both forms parse as the pin's sniff parses them.
        let mut notation = b"<? llsd/notation ?>\n".to_vec();
        notation.extend_from_slice(to_notation(&value).as_bytes());
        assert!(matches!(parse_body(&notation), Some(Llsd::Map(_))));
        let notation = to_notation(&value);
        let mut pinned = b"<? llsd/notation ?>".to_vec();
        pinned.extend_from_slice(notation.as_bytes());
        assert!(
            matches!(parse_body(&pinned), Some(Llsd::Map(_))),
            "the pin's own notation framing parses"
        );
        let mut binary = b"<? llsd/binary ?>\n".to_vec();
        binary.extend_from_slice(&to_binary(&value));
        assert!(matches!(parse_body(&binary), Some(Llsd::Map(_))));

        // The spaced llsd/xml prologue: the pin's XML reader refuses the
        // malformed processing instruction, its catch-all answers
        // `new OSD()` (Unknown, fixtures/region-write's
        // "sniff llsd-xml-prolog" line), and the handler's cast to OSDMap
        // answers 400. A body behind that prologue is never parsed by the
        // pin, so ferroan answers the same 400.
        let mut prolog = b"<? llsd/xml?>\n".to_vec();
        prolog.extend_from_slice(&to_xml(&value));
        assert_eq!(
            parse_body(&prolog),
            None,
            "the pin's xml prologue answers Unknown, which the cast refuses"
        );

        // The unspaced binary header does not match the pin's own spaced
        // sniff and falls to the JSON branch: 400 here, as the pin's LitJson
        // exception answers 400. (ferroan_llsd accepts both header forms;
        // only the spaced one reaches it, which is the pin's behavior.)
        let mut unspaced = b"<?llsd/binary?>\n".to_vec();
        unspaced.extend_from_slice(&to_binary(&value));
        assert_eq!(parse_body(&unspaced), None);

        // JSON, garbage, a short body, the wrong case and empty are all the
        // 400: the ordinal comparison is case-sensitive, and a body shorter
        // than the header fails every test.
        assert_eq!(parse_body(b"{\"a\": 1}"), None);
        assert_eq!(parse_body(b"not llsd at all"), None);
        assert_eq!(parse_body(b"<lls"), None);
        assert_eq!(parse_body(b"<LLSD><map></map></LLSD>"), None);
        assert_eq!(parse_body(b""), None);
    }

    /// `SetRegionInfobyCap` (571-631) on a full map: every key lands, in the
    /// source's order, with the clamp and the bucket applied. The fixture's
    /// `cap full` row records the same walk.
    #[test]
    fn the_cap_write_keeps_the_pins_key_order() {
        let map = map_of(&[
            ("block_terraform", Llsd::Boolean(true)),
            ("block_fly", Llsd::Boolean(true)),
            ("allow_damage", Llsd::Boolean(true)),
            ("allow_land_resell", Llsd::Boolean(false)),
            ("agent_limit", Llsd::Integer(40)),
            ("prim_bonus", Llsd::Real(1.5)),
            ("sim_access", Llsd::Integer(20)),
            ("restrict_pushobject", Llsd::Boolean(true)),
            ("allow_parcel_changes", Llsd::Boolean(true)),
            ("block_parcel_search", Llsd::Boolean(true)),
        ]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(!outcome.threw);
        assert_eq!(
            outcome.write,
            RegionInfoWrite {
                block_terraform: Some(true),
                block_fly: Some(true),
                allow_damage: Some(true),
                // The cap key stores directly (592-593); the negation
                // belongs to the (260) path alone.
                allow_land_resell: Some(false),
                restrict_pushing: Some(true),
                allow_land_join_divide: Some(true),
                block_show_in_search: Some(true),
                // 40 is above 1 and at most the capacity: kept (598-601).
                agent_limit: Some(40),
                object_bonus: Some(1.5),
                // 20 is at most 21: bucket 1 (610-617).
                maturity: Some(1),
            }
        );
        // An empty map assigns nothing. The handler's Count < 3 refuses the
        // body before this runs; the walk itself is key-driven.
        let outcome = set_region_info_by_cap(&Map::new(), CAPACITY);
        assert_eq!(outcome.write, RegionInfoWrite::default());
        assert!(!outcome.threw);
    }

    /// The clamp and bucket tables against the fixture's `cap
    /// clamp-agent_limit-*` and `cap bucket-sim_access-*` rows (the world's
    /// capacity is 100), plus the capacity's own effect: the clamp ranks
    /// against `RegionInfo.AgentCapacity`, not the settings' current limit.
    #[test]
    fn the_clamp_and_bucket_tables_match_the_fixture() {
        let limits: Vec<(i32, i32)> = vec![
            (i32::MIN, CAPACITY),
            (-5, CAPACITY),
            (0, CAPACITY),
            (1, CAPACITY),
            (2, 2),
            (40, 40),
            (CAPACITY, CAPACITY),
            (CAPACITY + 1, CAPACITY),
            (i32::MAX, CAPACITY),
        ];
        for (sent, expected) in limits {
            let map = map_of(&[("agent_limit", Llsd::Integer(sent))]);
            assert_eq!(
                set_region_info_by_cap(&map, CAPACITY).write.agent_limit,
                Some(expected),
                "agent_limit {sent}"
            );
        }
        let levels: Vec<(i32, i32)> = vec![
            (i32::MIN, 0),
            (-1, 0),
            (0, 0),
            (13, 0),
            (14, 1),
            (21, 1),
            (22, 2),
            (100, 2),
            (i32::MAX, 2),
        ];
        for (sent, expected) in levels {
            let map = map_of(&[("sim_access", Llsd::Integer(sent))]);
            assert_eq!(
                set_region_info_by_cap(&map, CAPACITY).write.maturity,
                Some(expected),
                "sim_access {sent}"
            );
        }
        let map = map_of(&[("agent_limit", Llsd::Integer(50))]);
        assert_eq!(
            set_region_info_by_cap(&map, 250).write.agent_limit,
            Some(50)
        );
        let map = map_of(&[("agent_limit", Llsd::Integer(251))]);
        assert_eq!(
            set_region_info_by_cap(&map, 250).write.agent_limit,
            Some(250)
        );
    }

    /// The symbol words through the real cap walk, against the fixture's
    /// `cap walk-prim_bonus-string-nbsp-NaN`,
    /// `cap walk-sim_access-string-infinity` and
    /// `cap walk-prim_bonus-string-infinity` rows: the review's failing
    /// case (a U+00A0-padded NaN bonus the pin stores as NaN, where a
    /// grammar-only parse stored 0) and the follow-up's infinity symbol
    /// (the saturating level buckets to maturity 2, the bonus stores
    /// Infinity).
    #[test]
    fn the_symbol_words_land_through_the_walk() {
        let map = map_of(&[("prim_bonus", Llsd::String("\u{A0}NaN".to_owned()))]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(!outcome.threw);
        assert!(
            outcome
                .write
                .object_bonus
                .is_some_and(|value| value.is_nan()),
            "the padded NaN stores as the pin's NaN bonus"
        );

        let map = map_of(&[("sim_access", Llsd::String("\u{221E}".to_owned()))]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(!outcome.threw);
        assert_eq!(
            outcome.write.maturity,
            Some(2),
            "the saturating level buckets past 21"
        );

        let map = map_of(&[("prim_bonus", Llsd::String("\u{221E}".to_owned()))]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(!outcome.threw);
        assert_eq!(
            outcome.write.object_bonus,
            Some(f64::INFINITY),
            "the infinity symbol stores as the pin's Infinity bonus"
        );
    }

    /// A coercion that throws stops the key walk where the pin's exception
    /// escapes: the keys before the throw stay assigned, the keys after are
    /// never reached, and the job moves the model only (597, 609). The
    /// fixture's `cap partial-throw`, `cap throw-*` and
    /// `cap order-prim_bonus-before-sim_access-throw` rows record the same
    /// stops and the walk's order between the two throwing keys, snapshot
    /// by snapshot.
    #[test]
    fn a_throwing_binary_stops_the_later_keys() {
        let map = map_of(&[
            ("block_terraform", Llsd::Boolean(true)),
            ("agent_limit", Llsd::Binary(vec![1, 2])),
            ("prim_bonus", Llsd::Real(2.0)),
            ("sim_access", Llsd::Integer(20)),
            ("restrict_pushobject", Llsd::Boolean(true)),
        ]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(outcome.threw);
        assert_eq!(
            outcome.write.block_terraform,
            Some(true),
            "the key before the throw stays assigned"
        );
        assert_eq!(
            outcome.write.agent_limit, None,
            "the throwing key assigns nothing"
        );
        assert_eq!(
            outcome.write.object_bonus, None,
            "the keys after the throw are never reached"
        );
        assert_eq!(outcome.write.maturity, None);
        assert_eq!(outcome.write.restrict_pushing, None);

        // The same throw from the second coercing key stops only what
        // follows it.
        let map = map_of(&[
            ("agent_limit", Llsd::Integer(40)),
            ("sim_access", Llsd::Binary(vec![1, 2, 3])),
            ("restrict_pushobject", Llsd::Boolean(true)),
        ]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(outcome.threw);
        assert_eq!(outcome.write.agent_limit, Some(40));
        assert_eq!(outcome.write.maturity, None);
        assert_eq!(outcome.write.restrict_pushing, None);

        // The fixture's order row
        // (`cap order-prim_bonus-before-sim_access-throw`): prim_bonus is
        // the 6th key and is assigned before sim_access, the 7th, throws;
        // restrict_pushobject, the 8th, is never reached. A walk that
        // ordered the two throwing keys the other way would leave the
        // bonus at its fresh value, which the pin's row rules out
        // (`object_bonus=2` beside the fresh `maturity=0`).
        let map = map_of(&[
            ("prim_bonus", Llsd::Real(2.0)),
            ("sim_access", Llsd::Binary(vec![1, 2, 3])),
            ("restrict_pushobject", Llsd::Boolean(true)),
        ]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(outcome.threw);
        assert_eq!(
            outcome.write.object_bonus,
            Some(2.0),
            "the key before the throw stays assigned"
        );
        assert_eq!(outcome.write.maturity, None);
        assert_eq!(outcome.write.restrict_pushing, None);

        // Four bytes do not throw: the big-endian word lands, and the clamp
        // takes it past the capacity (598-601).
        let map = map_of(&[("agent_limit", Llsd::Binary(vec![0, 1, 0, 0]))]);
        let outcome = set_region_info_by_cap(&map, CAPACITY);
        assert!(!outcome.threw);
        assert_eq!(outcome.write.agent_limit, Some(CAPACITY));
    }

    /// `EstateSetRegionInfoHandler` (540-568) on the nine converted
    /// parameters: every assigned field is `Some`, the double negation of
    /// `blockLandResell` cancels, the clamp and the bucket apply, and
    /// `block_show_in_search` — which the handler never assigns — stays
    /// `None`. The fixture's `handler *` rows record the same assignments,
    /// including the float widening at `object_bonus_0.1`.
    #[test]
    fn write_from_message_maps_the_nine() {
        let message = SetRegionInfoMessage {
            block_terraform: true,
            no_fly: false,
            allow_damage: true,
            // 11034's `!` applied; the handler negates it again at 546.
            block_land_resell: false,
            max_agents: 100,
            object_bonus_factor: 1.5,
            mature_level: 20,
            restrict_push_object: true,
            allow_parcel_changes: false,
        };
        assert_eq!(
            write_from_message(&message, CAPACITY),
            RegionInfoWrite {
                block_terraform: Some(true),
                block_fly: Some(false),
                allow_damage: Some(true),
                // The two negations cancel: the stored value is the
                // parameter's own conversion inverted once (546, 11034).
                allow_land_resell: Some(true),
                restrict_pushing: Some(true),
                allow_land_join_divide: Some(false),
                block_show_in_search: None,
                // 100 is above 1 and at most the capacity: kept (551-554).
                agent_limit: Some(100),
                // The handler's float widens to the double (556); the
                // narrowing happened at LLClientView.cs 11036.
                object_bonus: Some(1.5),
                // 20 is at most 21: bucket 1 (558-563).
                maturity: Some(1),
            }
        );
        // The clamp's edges: 1 is not above 1, and 101 is past the capacity,
        // so both take the capacity.
        let over = SetRegionInfoMessage {
            max_agents: 101,
            ..message.clone()
        };
        assert_eq!(
            write_from_message(&over, CAPACITY).agent_limit,
            Some(CAPACITY)
        );
        let under = SetRegionInfoMessage {
            max_agents: 1,
            ..message.clone()
        };
        assert_eq!(
            write_from_message(&under, CAPACITY).agent_limit,
            Some(CAPACITY)
        );
        // The bucket's edges.
        let bucketed = [
            (13_i16, 0),
            (14, 1),
            (21, 1),
            (22, 2),
            (i16::MIN, 0),
            (i16::MAX, 2),
        ];
        for (level, expected) in bucketed {
            let message = SetRegionInfoMessage {
                mature_level: level,
                ..message.clone()
            };
            assert_eq!(
                write_from_message(&message, CAPACITY).maturity,
                Some(expected)
            );
        }
    }

    /// The handler's status table on a frameless region: the 404, the three
    /// 400s, the miss, and the 501 the pin's no-estate-module answer maps to
    /// (36-40) — which comes after the 400s and stands in for the presence
    /// check, because a frameless region has no scene to look one up in.
    #[tokio::test]
    async fn the_handler_answers_the_status_table() {
        let (jobs, _inbox) = mpsc::channel(1);
        let caps = RegionInfoWriteCaps::new(None, CAPACITY, jobs, gate_for(Uuid::nil()));

        // A method other than POST is the handler's 404 (91-95).
        let answer = caps.handle(exchange("GET", body(&three_keys()))).await;
        assert!(answer.handled);
        assert_eq!(answer.status, StatusCode::NOT_FOUND);
        assert!(answer.body.is_empty(), "the pin's answers carry no body");

        // A body that does not parse is the 400 (99-105).
        let answer = caps
            .handle(exchange("POST", b"not llsd at all".to_vec()))
            .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);

        // A body that is not a map is the 400 (106).
        let answer = caps
            .handle(exchange(
                "POST",
                to_xml(&Llsd::Array(vec![Llsd::Integer(1)])),
            ))
            .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);

        // Fewer than three keys is the 400 (24).
        let answer = caps
            .handle(exchange(
                "POST",
                body(&[("a", Llsd::Integer(1)), ("b", Llsd::Integer(2))]),
            ))
            .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);

        // Three keys and no frame is the 501 (36-40).
        let answer = caps.handle(exchange("POST", body(&three_keys()))).await;
        assert_eq!(answer.status, StatusCode::NOT_IMPLEMENTED);

        // Another cap's name is a miss, left to the next service in the
        // composition chain.
        let mut other = exchange("POST", body(&three_keys()));
        other.name = "FetchInventory2".to_owned();
        assert!(!caps.handle(other).await.handled);
    }

    /// The present estate owner writes and gets the 200; an agent who is not
    /// in the scene, and one who is but may not issue estate commands, are
    /// both the 401 of DispatchRegionInfo 30.
    #[tokio::test]
    async fn the_present_owner_writes_and_the_rest_is_unauthorized() {
        let rig = rig(None).await;

        let answer = rig.caps.handle(exchange("POST", body(&three_keys()))).await;
        assert!(answer.handled);
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.content_type, DEFAULT_MIME);
        assert!(answer.body.is_empty());

        // An agent who is not in the scene: the presence half of 30.
        let ghost = Uuid::from_u128(78);
        let answer = rig
            .caps
            .handle(exchange_for(ghost, "POST", body(&three_keys())))
            .await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);

        // An agent who is present but neither the estate owner nor a
        // manager: the CanIssueEstateCommand half of 30.
        let stranger = Uuid::from_u128(77);
        rig.frame
            .post_login(stranger, presence(), stranger)
            .unwrap()
            .wait()
            .await
            .unwrap();
        let answer = rig
            .caps
            .handle(exchange_for(stranger, "POST", body(&three_keys())))
            .await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
        // And the owner's own write still goes through after both refusals.
        let answer = rig.caps.handle(exchange("POST", body(&three_keys()))).await;
        assert_eq!(answer.status, StatusCode::OK);
    }

    /// The gate unbound fails closed to the 501. main.rs binds it after the
    /// estate store loads and before the listener serves; a region that
    /// reached a cap request before that has a wiring bug, and the pin's
    /// handler always exists beside the module (docs/found/Q616.md).
    #[tokio::test]
    async fn the_unbound_gate_is_not_implemented() {
        let agent = Uuid::from_u128(AGENT);
        let frame = present_frame(agent).await;
        let (jobs, _inbox) = mpsc::channel(1);
        let caps = RegionInfoWriteCaps::new(
            Some(Arc::clone(&frame)),
            CAPACITY,
            jobs,
            Arc::new(OnceLock::new()),
        );
        let answer = caps.handle(exchange("POST", body(&three_keys()))).await;
        assert_eq!(answer.status, StatusCode::NOT_IMPLEMENTED);
    }

    /// The write lands the stored row, the pin's `Save()` (628): the cap's
    /// 200 comes after the worker has stored, so the readback below sees the
    /// write. The map carries all ten keys of the walk, in the source's
    /// order, and every value is the opposite of the store's materialised
    /// default — so each of the model's ten fields the save carries onto the
    /// row (`RegionInfoSettings::apply_row`, region_info.rs) is
    /// load-bearing here, and the fixture's `cap full` and `handler` rows
    /// carry the walk's side of each key. The fixture store carries the
    /// settings writer's own region.
    #[tokio::test]
    async fn the_write_lands_the_row() {
        let (dir, connection) = scratch_store("cap-row");
        let rig = rig(Some(ObjectStore {
            connection: connection.clone(),
            kind: ObjectStoreKind::Sqlite,
        }))
        .await;
        let map = map_of(&[
            ("block_terraform", Llsd::Boolean(true)),
            ("block_fly", Llsd::Boolean(true)),
            ("allow_damage", Llsd::Boolean(true)),
            ("allow_land_resell", Llsd::Boolean(false)),
            ("agent_limit", Llsd::Integer(77)),
            ("prim_bonus", Llsd::Real(2.5)),
            ("sim_access", Llsd::Integer(20)),
            ("restrict_pushobject", Llsd::Boolean(true)),
            ("allow_parcel_changes", Llsd::Boolean(false)),
            ("block_parcel_search", Llsd::Boolean(true)),
        ]);
        let answer = rig
            .caps
            .handle(exchange("POST", to_xml(&Llsd::Map(map))))
            .await;
        assert_eq!(answer.status, StatusCode::OK);
        let source = open_region_settings(&connection, stored_region(), ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        let SettingsSource::Row(Some(row)) = source else {
            panic!("the store has a row");
        };
        assert!(row.block_terraform);
        assert!(row.block_fly);
        assert!(row.allow_damage);
        assert!(!row.allow_land_resell);
        assert_eq!(row.agent_limit, 77);
        assert_eq!(row.object_bonus, 2.5);
        assert_eq!(row.maturity, 1);
        assert!(row.restrict_pushing);
        assert!(!row.allow_land_join_divide);
        assert!(row.block_show_in_search);
        drop(dir);
    }

    /// A store whose SQLite file was never created: the read answers
    /// `Row(None)`, the save is skipped — a row cannot be invented, and the
    /// pin's materialise-fresh-and-upsert stays a recorded alternative
    /// (docs/found/Q616.md) — and the write still answers and still fans
    /// out: the open viewer's queue holds the `RegionInfo` packet carrying
    /// the write's own value, which is the half the first port dropped when
    /// it returned before the fan-out.
    #[tokio::test]
    async fn the_write_answers_when_the_store_has_no_row() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-info-write-no-row");
        let path = dir.path().join("RegionStore.db");
        let connection = format!("URI=file:{};UseUTF16Encoding=True", path.display());
        let rig = rig(Some(ObjectStore {
            connection: connection.clone(),
            kind: ObjectStoreKind::Sqlite,
        }))
        .await;
        // An open viewer to read the fan-out through: the pin's fan-out at
        // 631 runs unconditionally, and so does this one.
        let viewer = Uuid::from_u128(81);
        let feed = rig.frame.new_feed();
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(AvatarLook {
                first_name: "Row".to_owned(),
                last_name: "Less".to_owned(),
                title: String::new(),
                visual_params: vec![1, 2, 3],
                texture: vec![4, 5],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: DeleteRights::default(),
            viewer_god: false,
        };
        rig.frame
            .attach(viewer, link)
            .unwrap()
            .wait()
            .await
            .unwrap();
        let map = map_of(&[
            ("block_terraform", Llsd::Boolean(true)),
            ("agent_limit", Llsd::Integer(77)),
            ("sim_access", Llsd::Integer(20)),
        ]);
        let answer = rig
            .caps
            .handle(exchange("POST", to_xml(&Llsd::Map(map))))
            .await;
        assert_eq!(answer.status, StatusCode::OK);
        let source = open_region_settings(&connection, stored_region(), ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        assert!(
            matches!(source, SettingsSource::Row(None)),
            "the skipped save invented no row"
        );
        assert!(!path.exists(), "and the store file was not created");
        // The answer resolves after the fan-out, so the packet is already
        // queued: one `RegionInfo` for the open viewer, carrying the write.
        let queued: Vec<ferroan_protocol::msgs::RegionInfo> = feed
            .take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                AvatarPacket::RegionInfo(info) => Some(*info),
                _ => None,
            })
            .collect();
        assert_eq!(queued.len(), 1, "the row-less write still fanned out");
        assert_eq!(
            queued[0].agent_data.agent_id, viewer,
            "the open viewer's own id"
        );
        assert_eq!(
            queued[0].region_info.max_agents, 77,
            "the write's own value, applied to the model"
        );
        drop(dir);
    }

    /// The pin's `Save()` (565, 628) persists the whole in-memory
    /// `RegionSettings`, so a throwing write's prefix — the keys the model
    /// holds and the store never saw — is stored by the next successful
    /// write, and the row a restart reloads agrees with the `RegionInfo`
    /// packet the throw's write never sent. The sequence is the failing
    /// case: a cap body whose two-byte binary `agent_limit` throws after
    /// `block_terraform` (the 500, the model keeps the key, nothing stores),
    /// then a body that succeeds and names other keys. On the row-per-job
    /// save the prefix never lands: the row keeps `block_terraform` false
    /// while the packet the second write fans out says true.
    #[tokio::test]
    async fn a_throwing_write_s_prefix_lands_on_the_next_save() {
        let (dir, connection) = scratch_store("cap-prefix");
        let store = ObjectStore {
            connection: connection.clone(),
            kind: ObjectStoreKind::Sqlite,
        };
        let rig = rig(Some(store)).await;
        // The first body is the fixture's `cap partial-throw` map, and the
        // walk's own order decides which keys it can put behind the throw:
        // `block_terraform` (746) assigns, the binary `agent_limit` (758)
        // throws (`OSDBinary.AsInteger`'s `value[3]` read, StructuredData.cs
        // 1727-1730) and `prim_bonus`, `sim_access` and `restrict_pushobject`
        // — the three the walk reaches after it — are never reached, which
        // `a_throwing_binary_stops_the_later_keys` asserts on this same map.
        // `allow_damage` is walked at 752, before the throw, so it is not a
        // key this body can leave behind one; the second body names it.
        let first = map_of(&[
            ("block_terraform", Llsd::Boolean(true)),
            ("agent_limit", Llsd::Binary(vec![1, 2])),
            ("prim_bonus", Llsd::Real(2.0)),
            ("sim_access", Llsd::Integer(20)),
            ("restrict_pushobject", Llsd::Boolean(true)),
        ]);
        let answer = rig
            .caps
            .handle(exchange("POST", to_xml(&Llsd::Map(first))))
            .await;
        assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR);
        let source = open_region_settings(&connection, stored_region(), ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        let SettingsSource::Row(Some(row)) = source else {
            panic!("the store has a row");
        };
        assert!(
            !row.block_terraform,
            "the throw path stored nothing — the model's prefix is still in memory"
        );
        // The second body: the full tail. `block_fly` assigns, `sim_access`
        // 13 is the bucket 0 (610-617, the fixture's
        // `cap bucket-sim_access-13` row), and `block_terraform` — which the
        // model holds from the first write — is not named.
        let second = map_of(&[
            ("block_fly", Llsd::Boolean(true)),
            ("allow_damage", Llsd::Boolean(false)),
            ("sim_access", Llsd::Integer(13)),
        ]);
        let answer = rig
            .caps
            .handle(exchange("POST", to_xml(&Llsd::Map(second))))
            .await;
        assert_eq!(answer.status, StatusCode::OK);
        let source = open_region_settings(&connection, stored_region(), ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        let SettingsSource::Row(Some(row)) = source else {
            panic!("the store has a row");
        };
        assert!(
            row.block_terraform,
            "the whole-object save carries the throwing write's prefix"
        );
        assert!(row.block_fly, "the second write's own key");
        assert_eq!(row.maturity, 0, "sim_access 13 is the bucket 0");
        assert!(!row.allow_damage, "the second write's own key");
        drop(dir);
    }

    /// A queue past its bound is refused with the `region.info-writes`
    /// readout and the 500. The pin writes synchronously on the HTTP thread
    /// and has no such bound; this is Ferroan's (docs/LIMITS.md).
    #[tokio::test]
    async fn a_full_queue_is_refused_with_the_readout() {
        let agent = Uuid::from_u128(AGENT);
        let frame = present_frame(agent).await;
        let (jobs, inbox) = mpsc::channel(WRITE_QUEUE);
        let caps = RegionInfoWriteCaps::new(
            Some(Arc::clone(&frame)),
            CAPACITY,
            jobs.clone(),
            gate_for(agent),
        );
        // Fill the queue with jobs no worker will take.
        for _ in 0..WRITE_QUEUE {
            jobs.try_send(RegionInfoWriteJob {
                write: RegionInfoWrite::default(),
                stage: WriteStage::Full,
                reply: None,
            })
            .unwrap();
        }
        // The cap's own write is past the bound: refused.
        let answer = caps.handle(exchange("POST", body(&three_keys()))).await;
        assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR);
        drop(inbox);
    }

    /// A gone worker is the closed queue: refused with the 500 and the log
    /// line, never a hang.
    #[tokio::test]
    async fn a_gone_worker_is_refused() {
        let agent = Uuid::from_u128(AGENT);
        let frame = present_frame(agent).await;
        let (jobs, inbox) = mpsc::channel(1);
        drop(inbox);
        let caps =
            RegionInfoWriteCaps::new(Some(Arc::clone(&frame)), CAPACITY, jobs, gate_for(agent));
        let answer = caps.handle(exchange("POST", body(&three_keys()))).await;
        assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// The cap through the real HTTP path: the seed answers the cap's URL
    /// and a POST to that URL is the write, the way `ParcelIdCaps`'
    /// end-to-end test does for `RemoteParcelRequest`. The estate owner is
    /// present and gets the 200; an agent the scene has never seen gets the
    /// 401; a GET is the 404.
    #[tokio::test]
    async fn the_cap_answers_over_http() {
        use std::net::SocketAddr;
        let agent = Uuid::from_u128(AGENT);
        let frame = present_frame(agent).await;
        let (jobs, inbox) = mpsc::channel(WRITE_QUEUE);
        let _worker = spawn_write_worker(Arc::clone(&frame), inbox, None, stored_region());
        let caps = Arc::new(RegionInfoWriteCaps::new(
            Some(Arc::clone(&frame)),
            CAPACITY,
            jobs,
            gate_for(agent),
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let base = format!("http://{address}");
        let mut grants = CapGrantSet::default();
        grants.grant(CAP_NAME, CapTarget::Local);
        let registry = CapsRegistry::with_grants(&base, grants, Some(caps.service())).unwrap();
        registry
            .register_agent(&format!("/CAPS/{agent}0000/"), agent)
            .unwrap();
        let stranger = Uuid::from_u128(77);
        registry
            .register_agent(&format!("/CAPS/{stranger}0000/"), stranger)
            .unwrap();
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
        let mut names = Llsd::new_array();
        names.push(Llsd::String(CAP_NAME.to_owned()));
        let seeded = client
            .post(format!("{base}/CAPS/{agent}0000/"))
            .header("content-type", "application/llsd+xml")
            .body(to_xml(&names))
            .send()
            .await
            .unwrap();
        assert_eq!(seeded.status(), reqwest::StatusCode::OK);
        let seed_map = ferroan_llsd::from_xml(&seeded.bytes().await.unwrap()).unwrap();
        let url = seed_map.get(CAP_NAME).as_str().to_owned();
        assert!(url.starts_with(&base), "{url}");

        // The owner's POST is the write.
        let posted = client
            .post(&url)
            .body(body(&three_keys()))
            .send()
            .await
            .unwrap();
        assert_eq!(posted.status(), reqwest::StatusCode::OK);

        // The agent the scene has never seen is the 401.
        let mut stranger_names = Llsd::new_array();
        stranger_names.push(Llsd::String(CAP_NAME.to_owned()));
        let stranger_seeded = client
            .post(format!("{base}/CAPS/{stranger}0000/"))
            .header("content-type", "application/llsd+xml")
            .body(to_xml(&stranger_names))
            .send()
            .await
            .unwrap();
        assert_eq!(stranger_seeded.status(), reqwest::StatusCode::OK);
        let stranger_map = ferroan_llsd::from_xml(&stranger_seeded.bytes().await.unwrap()).unwrap();
        let stranger_url = stranger_map.get(CAP_NAME).as_str().to_owned();
        let refused = client
            .post(&stranger_url)
            .body(body(&three_keys()))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), reqwest::StatusCode::UNAUTHORIZED);

        // Another method is the 404.
        let method = client.get(&url).send().await.unwrap();
        assert_eq!(method.status(), reqwest::StatusCode::NOT_FOUND);
    }
}

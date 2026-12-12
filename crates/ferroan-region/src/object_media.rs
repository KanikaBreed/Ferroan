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
//   Source/OpenSim.Region.CoreModules/World/Media/Moap/MoapModule.cs
//   (m_isEnabled 55, Initialise 62-70, OnRegisterCaps 101-118,
//   OnSceneObjectPartCopy 120-138, HandleObjectMediaMessage 233-273,
//   HandleObjectMediaRequest 280-340, HandleObjectMediaUpdate 347-448,
//   HandleObjectMediaNavigateMessage 460-541)
//   Source/OpenSim.Server.RegionServer/AppData/RegionServerDefaults.ini (2824-2826)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `ObjectMedia` capability and the `[MediaOnAPrim]` section that decides
//! whether the region registers it.
//!
//! A get answers the stored media faces of one part and that part's version:
//! the empty-URL constant when `MediaUrl` is empty, and the stored value
//! otherwise (`MoapModule.cs` 326–339). The face list is the stored media list
//! with every face below the part's side count that carries no `MediaFlags`
//! nulled (295–324). The part is read on the frame thread, so a runtime prim
//! and every applied edit are visible (D6).
//!
//! An update (Q609) writes the request's face list — checking
//! `CanControlPrimMedia` per stored face and the whitelist-free
//! `UpdateMediaUrl` version last — and answers the pin's 200 with no body;
//! a navigate writes one face's `CurrentURL` behind
//! `CanInteractWithPrimMedia` and the whitelist, and answers 200 with the
//! spaced `<undef />` the pin's `SerializeLLSDXmlString(new OSD())` writes.
//! The write itself, its partial states and the version counter live in
//! [`ferroan_scene::media_write`]; the bounds the request's own text carries
//! are charged here, before any of it is copied.
//! [docs/found/Q608.md](../../../docs/found/Q608.md) records the one stored
//! shape where the pin's own clearing of the media list (315–319) is not
//! reproduced, and [docs/found/Q609.md](../../../docs/found/Q609.md) the
//! writes' divergences.

use std::sync::{Arc, OnceLock};

use axum::http::StatusCode;
use ferroan_client::{CapAnswer, CapExchange, CapGrantSet, CapService, CapTarget};
use ferroan_config::Config;
use ferroan_diag::{
    self, Kind, OBJECT_MEDIA_LLSD, OBJECT_MEDIA_UPDATE_BYTES, OBJECT_MEDIA_UPDATE_FACES,
    OBJECT_MEDIA_URL_BYTES, OBJECT_MEDIA_WHITELIST_BYTES, OBJECT_MEDIA_WHITELIST_ENTRIES,
};
use ferroan_llsd::{Llsd, Map, from_xml, to_xml_spaced};
use ferroan_scene::{MediaFacts, MediaWrite, TerrainFrame, media_face_osd, media_face_wire};

use crate::config::RegionConfigError;

/// `[MediaOnAPrim]`, the section `MoapModule.Initialise` reads (64).
const SECTION: &str = "MediaOnAPrim";
/// The key `Initialise` reads inside that section (66).
const ENABLED_KEY: &str = "Enabled";
/// The capability names `OnRegisterCaps` registers (107, 113).
pub const MEDIA_CAP: &str = "ObjectMedia";
pub const NAVIGATE_CAP: &str = "ObjectMediaNavigate";
/// The version a get answers when the part stores no `MediaUrl` (330–333).
const EMPTY_VERSION: &str = "x-mv:0000000000/00000000-0000-0000-0000-000000000000";
/// One `ObjectMedia` reply. The face list grows with the stored media list,
/// which the object reader keeps without a count of its own, so the body the
/// get writes is bounded here and refused past it, as the inventory fetch
/// bounds its own LLSD.
const MAX_LLSD: usize = 2 * 1024 * 1024;
/// The serialised size of the cheapest leaf the reply's face list can hold: a
/// nulled face, written in the spaced form the pin uses (335).
const UNDEF_FACE_BYTES: usize = b"<undef />".len();
/// The serialised size of the cheapest face map `media_face_osd` writes, its
/// fifteen keys at their shortest values. `the_recorded_face_maps_measure_the_bound`
/// measures it against the `default-entry` reply, whose face list is exactly
/// one map, so a change to those keys moves this constant rather than quietly
/// loosening the bound.
const MIN_FACE_BYTES: usize = 642;
/// The content type the pin's response carries on every path, the get's 200
/// and the bad request alike. `MoapModule` sets none: `HandleObjectMediaMessage`
/// (233–273) touches only `RawBuffer` and `StatusCode`, so the pin's HTTP layer
/// writes its own default — `OSHttpServer/HttpResponse.cs` 10 with the header
/// written at 261–262, `DefaultContentType`. The caps capture in
/// `fixtures/caps/manifest.json` records that same value for every caps answer,
/// and `tools/object-media-oracle` reads the default from the pinned assembly
/// and records it per row, which `every_recorded_get_answers_the_pinned_bytes`
/// asserts here, so a divergence from what the pin sends is red.
const CONTENT_TYPE: &str = "text/html;charset=UTF-8";
/// One UPDATE's face text: every URL and whitelist string the request
/// carries, charged before any of it is copied into a `MediaFace`. The
/// request itself is already inside `region.cap-body-bytes`, and this is
/// the text within it. The charge is the request's own text, not the reply
/// the stored list would answer: the reply's per-face serialization
/// overhead, its whitelist entry markup and text a stored list already
/// carries are not charged, so a write just under this cap can leave a
/// part whose get the reply bound refuses, where the pin — which caps
/// nothing — answers that get (docs/found/Q609.md).
const MAX_UPDATE_BYTES: usize = 2 * 1024 * 1024;
/// One face's whitelist, total. A real whitelist is a handful of domains;
/// the bound stops a stored list from growing one huge array per update,
/// and every later get's floor counts the same text.
const MAX_WHITELIST_BYTES: usize = 64 * 1024;
/// One URL string: the navigate's `current_url` and an update face's
/// `current_url` and `home_url`. A real URL runs to a couple of
/// kilobytes; the bound stops one field of one face from spending the
/// whole update cap on its own.
const MAX_URL_BYTES: usize = 16 * 1024;
/// One UPDATE's face count. The pin refuses a request whose face list is
/// longer than the part's side count, and the side count never passes nine
/// — `the_side_count_is_bounded` in `crates/ferroan-scene/src/prim_appearance.rs`
/// enumerates every equivalence class of the arithmetic's inputs and reaches
/// both ends, −4 and 9 — so a longer list is always the pin's bad request,
/// whatever the part holds. The charge skips a cleared entry's text
/// and the parse budget can hold a million of them inside `region.cap-body-bytes`,
/// so the handler refuses the count before the copy spends a per-entry
/// vector the refusal discards.
const MAX_UPDATE_FACES: usize = 9;
/// One face's whitelist entry count. The text charge above sees nothing in
/// an empty entry — `to_osd_string` of an empty string is empty — so a list
/// of some hundred thousand `<string></string>` entries, inside
/// `region.cap-body-bytes`, charges zero bytes against both the whitelist's
/// and the update's bound while the copy into a `MediaFace` spends a vector
/// the text never bounded, the navigate's whitelist walk then runs over
/// every stored entry, and the stored list is re-read by every later get.
/// The count is the other half of the text bound: a real whitelist is a
/// handful of domains, and a thousand entries per face is far past any
/// viewer's list, so the bound bites only on entries too small to carry
/// text — the shape the charge cannot see.
const MAX_WHITELIST_ENTRIES: usize = 1024;

/// `MoapModule.Initialise` (55–67). The field starts true, so an absent
/// section leaves the module on. A section that exists reads `Enabled` through
/// Nini's `GetBoolean(key, false)`, so a section without the key turns the
/// module off and `AddRegion` and `RegionLoaded` register nothing.
///
/// Nini answers only the case-insensitive words `true` and `false` and throws
/// `ArgumentException` on anything else — `yes`, `on`, `1`, the empty value
/// alike — and nothing catches that throw on the way out:
/// `RegionModulesControllerPlugin.cs` 401 calls `Initialise` with no `try`,
/// `OpenSimBase.cs` 457 calls `AddRegionToModules` with none, and
/// `LoadRegionsPlugin.cs` 131 calls `CreateRegion` with none. So at the pin
/// `Enabled = 1` ends that region's startup rather than starting it with media
/// off, and Ferroan refuses the same start with a structured config error
/// (`RegionConfig::from_configs` through `RunError::Config`, `main.rs` 128)
/// instead of reading the value as false. `tools/object-media-oracle` records
/// the throw from the pinned assembly, and the fixture's `enabled-yes` row is
/// what this refusal is compared against.
pub fn enabled(config: &Config) -> Result<bool, RegionConfigError> {
    if !config.section_names().any(|name| name == SECTION) {
        return Ok(true);
    }
    // The reader `[YEngine] Enabled` and `[InWorldz.Phlox] Enabled` already use
    // (`config.rs` `boolean_or`): Nini trims a value's whitespace edges at load
    // and the config parser trims them at parse, so only the two words read,
    // in any case, and anything else is the throw.
    crate::config::boolean_or(config, SECTION, ENABLED_KEY, false)
}

/// Grant the two names `OnRegisterCaps` registers when the module is on. Each
/// becomes a random path per agent, as `"/" + UUID.Random()` does (108, 114).
/// An `Err` is the Nini throw `enabled` reports: the region does not start, so
/// there is no seed to grant into.
pub fn grant(grants: &mut CapGrantSet, config: &Config) -> Result<(), RegionConfigError> {
    if !enabled(config)? {
        return Ok(());
    }
    grants.grant(MEDIA_CAP, CapTarget::Local);
    grants.grant(NAVIGATE_CAP, CapTarget::Local);
    Ok(())
}

/// The media capability for one region. The scene is bound once the region has
/// a frame, as the uploader routes and the local bakes are.
#[derive(Default)]
pub struct ObjectMedia {
    scene: OnceLock<Arc<TerrainFrame>>,
}

impl ObjectMedia {
    /// A media capability with no scene yet. `bind_scene` supplies it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Serve this region's parts. A region without a frame keeps none.
    pub fn bind_scene(&self, frame: Arc<TerrainFrame>) {
        let _ = self.scene.set(frame);
    }

    /// The capability handler for the region's caps chain.
    pub fn service(self: &Arc<Self>) -> CapService {
        let this = Arc::clone(self);
        Arc::new(move |exchange| {
            let this = Arc::clone(&this);
            Box::pin(async move { this.handle(exchange).await })
        })
    }

    async fn handle(&self, exchange: CapExchange) -> CapAnswer {
        if exchange.name != MEDIA_CAP && exchange.name != NAVIGATE_CAP {
            return CapAnswer::miss();
        }
        // The pin's module holds its scene. Without one every request lands in
        // its `catch` and answers the bad request, which is also what a missing
        // part answers (286–292).
        let Some(frame) = self.scene.get() else {
            return bad_request();
        };
        if exchange.name == NAVIGATE_CAP {
            // `HandleObjectMediaNavigateMessage` (460–541): the navigate
            // capability reads its message keys directly, at any verb.
            return self.handle_navigate(&exchange, frame).await;
        }
        let Ok(value) = from_xml(&exchange.body) else {
            ferroan_diag::log_malformed(&exchange.name, &exchange.body, "body is not llsd xml");
            return bad_request();
        };
        if !value.is_map() {
            return bad_request();
        }
        // `ObjectMediaMessage.Deserialize` dispatches on `verb` and leaves
        // `Request` null for anything else, which the caller's `GetType()` then
        // throws on and the `catch` turns into the bad request. A body that
        // carries `object_media_version` instead deserialises to the response
        // block, which the caller logs as unrecognized and answers the same
        // way (4926–4946).
        match value.get("verb").to_osd_string().as_str() {
            "GET" => self.handle_get(frame, &value).await,
            "UPDATE" => self.handle_update(&exchange, frame, &value).await,
            _ => bad_request(),
        }
    }

    /// `HandleObjectMediaRequest` (280–340), the get.
    async fn handle_get(&self, frame: &Arc<TerrainFrame>, value: &Llsd) -> CapAnswer {
        let prim = value.get("object_id").as_uuid();
        let made = frame.object_media(prim);
        let facts = match made {
            Ok(pending) => match pending.wait().await {
                Ok(facts) => facts,
                Err(error) => {
                    tracing::debug!("scene media read was not applied: {error}");
                    return bad_request();
                }
            },
            Err(error) => {
                tracing::debug!("scene media read was not sent: {error}");
                return bad_request();
            }
        };
        let Some(facts) = facts else {
            return bad_request();
        };
        // The cap is on the reply and the reply is built before it is measured,
        // so the floor goes first: a stored list too long to fit is refused here
        // rather than after one `Llsd` per entry has been copied into a map and
        // the whole document serialised. The check after `to_xml_spaced` stays
        // as the backstop, and both report the same limit.
        let refuse = |observed: u64| {
            ferroan_diag::refuse(
                OBJECT_MEDIA_LLSD,
                Kind::Hard,
                MAX_LLSD as u64,
                observed,
                MEDIA_CAP,
            );
            bad_request()
        };
        let floor = face_list_floor(&facts);
        if floor > MAX_LLSD {
            return refuse(floor as u64);
        }
        let body = response(prim, &facts);
        // `OSDParser.SerializeLLSDXmlString` (335), not `SerializeLLSDXmlToBytes`:
        // the two write a null face `<undef />` and `<undef/>` respectively, and
        // the recording holds the first.
        let bytes = to_xml_spaced(&body);
        if bytes.len() > MAX_LLSD {
            return refuse(bytes.len() as u64);
        }
        CapAnswer {
            handled: true,
            status: StatusCode::OK,
            content_type: CONTENT_TYPE.to_owned(),
            body: bytes,
            content_range: None,
        }
    }

    /// 253–259 and 347–448: the UPDATE verb. The face list is the request's
    /// `object_media_data` array — a map item a face, anything else, the
    /// `<undef />` a viewer writes for a cleared face included, a null
    /// entry (`ObjectMediaUpdate.Deserialize`, LindenMessages.cs
    /// 4888–4901) — and a missing, empty or non-array list is the pin's null
    /// `FaceMedia`, whose `.Length` at 369 throws and the `catch` answers
    /// with the bad request.
    ///
    /// The bounds charge the request's own text before any of it is copied:
    /// the update body total, one face's whitelist and one URL string each
    /// report their own id (docs/LIMITS.md), because what the request stores
    /// outlives the request — the list it writes is the list every later
    /// get answers, and the get's floor counts the same text back.
    async fn handle_update(
        &self,
        exchange: &CapExchange,
        frame: &Arc<TerrainFrame>,
        value: &Llsd,
    ) -> CapAnswer {
        let Llsd::Array(items) = value.get("object_media_data") else {
            // The wire's null `FaceMedia`: missing, empty or not an array.
            return bad_request();
        };
        if items.is_empty() {
            // `Count > 0` (4891): an empty array leaves `FaceMedia` null too.
            return bad_request();
        }
        let mut total = 0usize;
        for item in items {
            let Llsd::Map(_) = item else {
                // A non-map item is the wire's null entry and carries no
                // text to charge.
                continue;
            };
            for key in ["current_url", "home_url"] {
                let text = item.get(key).to_osd_string();
                if text.len() > MAX_URL_BYTES {
                    return refuse_bound(
                        OBJECT_MEDIA_URL_BYTES,
                        MAX_URL_BYTES,
                        text.len(),
                        &exchange.name,
                    );
                }
                total += text.len();
            }
            if let Llsd::Array(list) = item.get("whitelist") {
                // The coerced length is what `FromOSD`'s `AsString` stores,
                // and the tree already holds these strings — the charge is
                // what the copy into a `MediaFace` would spend.
                let list_total: usize = list.iter().map(|entry| entry.to_osd_string().len()).sum();
                if list_total > MAX_WHITELIST_BYTES {
                    return refuse_bound(
                        OBJECT_MEDIA_WHITELIST_BYTES,
                        MAX_WHITELIST_BYTES,
                        list_total,
                        &exchange.name,
                    );
                }
                if list.len() > MAX_WHITELIST_ENTRIES {
                    // The text charge sees nothing in an empty entry, so the
                    // count is all that bounds the vector the copy spends —
                    // the last gate before it, as the face count's is for the
                    // cleared entries, and the navigate's walk over the stored
                    // list is bounded by the same number.
                    return refuse_bound(
                        OBJECT_MEDIA_WHITELIST_ENTRIES,
                        MAX_WHITELIST_ENTRIES,
                        list.len(),
                        &exchange.name,
                    );
                }
                total += list_total;
            }
        }
        if total > MAX_UPDATE_BYTES {
            return refuse_bound(
                OBJECT_MEDIA_UPDATE_BYTES,
                MAX_UPDATE_BYTES,
                total,
                &exchange.name,
            );
        }
        if items.len() > MAX_UPDATE_FACES {
            // The pin's own gate at 370–376 answers every list longer than
            // the side count, and nine is the side count's bound, so this
            // refusal is the pin's bad request — the last gate before the
            // copy, because a cleared entry carries no text for the charge
            // above and the count is all that bounds the vector's length.
            return refuse_bound(
                OBJECT_MEDIA_UPDATE_FACES,
                MAX_UPDATE_FACES,
                items.len(),
                &exchange.name,
            );
        }
        let faces: Vec<Option<ferroan_scene::MediaFace>> =
            items.iter().map(media_face_wire).collect();
        let prim = value.get("object_id").as_uuid();
        self.post_write(
            frame.object_media_write(
                exchange.agent_id,
                prim,
                MediaWrite::Update { faces: Some(faces) },
            ),
            // 258–261: the update's 200 carries no body — the pin touches
            // only `StatusCode` on this path.
            Vec::new(),
        )
        .await
    }

    /// 460–541: the `ObjectMediaNavigate` capability. The body is the
    /// navigate message itself — no verb dispatch — and its keys coerce as
    /// `ObjectMediaNavigateMessage.Deserialize` (LindenMessages.cs
    /// 4694–4698) reads them: a missing `current_url` the empty string, a
    /// missing `object_id` `UUID.Zero`, a missing `texture_index` 0. The
    /// face and list checks, the permission and the whitelist all run on
    /// the frame thread; this side bounds the URL and maps the outcome.
    async fn handle_navigate(
        &self,
        exchange: &CapExchange,
        frame: &Arc<TerrainFrame>,
    ) -> CapAnswer {
        let Ok(value) = from_xml(&exchange.body) else {
            ferroan_diag::log_malformed(&exchange.name, &exchange.body, "body is not llsd xml");
            return bad_request();
        };
        if !value.is_map() {
            return bad_request();
        }
        let url = value.get("current_url").to_osd_string();
        if url.len() > MAX_URL_BYTES {
            return refuse_bound(
                OBJECT_MEDIA_URL_BYTES,
                MAX_URL_BYTES,
                url.len(),
                &exchange.name,
            );
        }
        let prim = value.get("object_id").as_uuid();
        let face = value.get("texture_index").as_i32();
        self.post_write(
            frame.object_media_write(exchange.agent_id, prim, MediaWrite::Navigate { face, url }),
            // 538: `SerializeLLSDXmlString(new OSD())` — the spaced null,
            // the same form the get's reply writes its null faces in.
            to_xml_spaced(&Llsd::Undef),
        )
        .await
    }

    /// The write's answer through the pin's two outcomes: `true` (447) or a
    /// completed navigate is the 200 with the body the door writes, and the
    /// `false` return or caught exception — every `Err` of the frame's
    /// outcome — is the bad request. A closed channel keeps the request
    /// unapplied, which answers the same bad request.
    async fn post_write(
        &self,
        made: Result<
            ferroan_scene::Pending<Result<(), ferroan_scene::MediaError>>,
            ferroan_scene::TerrainError,
        >,
        ok_body: Vec<u8>,
    ) -> CapAnswer {
        let outcome = match made {
            Ok(pending) => match pending.wait().await {
                Ok(outcome) => outcome,
                Err(error) => {
                    tracing::debug!("scene media write was not applied: {error}");
                    return bad_request();
                }
            },
            Err(error) => {
                tracing::debug!("scene media write was not sent: {error}");
                return bad_request();
            }
        };
        match outcome {
            Ok(()) => CapAnswer {
                handled: true,
                status: StatusCode::OK,
                content_type: CONTENT_TYPE.to_owned(),
                body: ok_body,
                content_range: None,
            },
            Err(_) => bad_request(),
        }
    }
}

/// A request bound hit: the refusal reports its id, limit and observed
/// count under the door's own route, and the request answers the pin's bad
/// request.
fn refuse_bound(id: &'static str, limit: usize, observed: usize, route: &str) -> CapAnswer {
    ferroan_diag::refuse(id, Kind::Hard, limit as u64, observed as u64, route);
    bad_request()
}

/// 301–314: a face below the side count whose texture carries no `MediaFlags`
/// reads as null. A face at or above the bound keeps its entry whatever its
/// flags say, because the pin's nulling loop stops at `nentries` but its array
/// does not.
///
/// The reply and the floor below classify through this one predicate, so the two
/// cannot drift. A floor that counted a face the reply nulls as a map would
/// overstate the body and refuse a reply the cap would have accepted, which is
/// the failure `the_floor_never_exceeds_a_recorded_reply` is there to catch.
fn face_is_nulled(face: usize, limit: usize, flags: &[bool]) -> bool {
    face < limit && !flags.get(face).copied().unwrap_or(false)
}

/// The reply writes `<undef />` for a face when the stored entry is null — 299
/// keeps the array's own nulls and `ObjectMediaResponse.Serialize` writes them
/// as `new OSD()` — or when `face_is_nulled` calls the face null (307–314).
/// The reply and the floor below classify through this one predicate, so the
/// two cannot drift.
fn face_writes_undef(
    face: usize,
    entry: Option<&ferroan_scene::MediaFace>,
    limit: usize,
    flags: &[bool],
) -> bool {
    entry.is_none() || face_is_nulled(face, limit, flags)
}

/// A lower bound on the serialised face list, so a stored list too long to fit
/// is refused before any of it is copied into LLSD and serialised. The bound
/// counts the leaves the filter will produce — a face `face_is_nulled` calls
/// null becomes `<undef />`, the rest a map — and the text those maps carry,
/// which the reply writes out and XML escaping only lengthens.
///
/// It never exceeds the body, so it refuses nothing the cap would have accepted:
/// `the_floor_never_exceeds_a_recorded_reply` measures it against every recorded
/// 200 and `the_recorded_face_maps_measure_the_bound` against the two shapes the
/// recording holds. The check after `to_xml_spaced` stays as the backstop, and
/// both report the same limit.
fn face_list_floor(facts: &MediaFacts) -> usize {
    let limit = facts.sides.max(0) as usize;
    // The version is the third field `response` writes and the only other one
    // whose length comes from stored data: an empty `MediaUrl` answers
    // `EMPTY_VERSION` and a stored one is written out as itself (330–333). The
    // reply escapes it and escaping only lengthens, so the raw length is a lower
    // bound on what the body carries. Charging it keeps the floor one while
    // covering the column the face list is not: `part.media_url` arrives from a
    // stored row or an archive under `llsd.parsed-bytes` alone, so without this
    // term a get on a part whose version alone runs past the cap would spend the
    // clone and the whole `to_xml_spaced` before the backstop refused it.
    let version = if facts.media_url.is_empty() {
        EMPTY_VERSION.len()
    } else {
        facts.media_url.len()
    };
    let Some(entries) = facts.entries.as_ref() else {
        // 321–324: a part with no media list answers one null per side.
        return limit
            .saturating_mul(UNDEF_FACE_BYTES)
            .saturating_add(version);
    };
    let mut nulls = 0usize;
    let mut text = 0usize;
    for (face, entry) in entries.iter().enumerate() {
        if face_writes_undef(face, entry.as_ref(), limit, &facts.flags) {
            nulls += 1;
            continue;
        }
        // `face_writes_undef` only answers false for a stored entry. Skipping
        // instead of panicking keeps the floor a lower bound even if that ever
        // stopped holding: the serialised backstop still refuses.
        let Some(entry) = entry else {
            continue;
        };
        text += entry.current_url.as_ref().map_or(0, String::len);
        text += entry.home_url.as_ref().map_or(0, String::len);
        if let Some(list) = entry.whitelist.as_ref() {
            text += list.iter().map(String::len).sum::<usize>();
        }
    }
    nulls.saturating_mul(UNDEF_FACE_BYTES)
        + (entries.len() - nulls).saturating_mul(MIN_FACE_BYTES)
        + text
        + version
}

/// `ObjectMediaResponse.Serialize` (326–335): the prim, the face list and the
/// version, in the order the pinned serializer writes them.
fn response(prim: uuid::Uuid, facts: &MediaFacts) -> Llsd {
    let limit = facts.sides.max(0) as usize;
    let faces: Vec<Llsd> = match &facts.entries {
        Some(entries) => entries
            .iter()
            .enumerate()
            .map(|(face, entry)| {
                // 299 and 307–314: a stored null or an unflagged face is
                // `<undef />` and a flagged entry is its map — the same
                // classification `face_writes_undef` gives and the floor
                // counts with, written as a match so no face unwraps.
                match entry {
                    None => Llsd::Undef,
                    Some(entry) if face_is_nulled(face, limit, &facts.flags) => Llsd::Undef,
                    Some(entry) => Llsd::Map(media_face_osd(entry)),
                }
            })
            .collect(),
        // 321–324: a part with no media list answers one null per side.
        None => (0..limit).map(|_| Llsd::Undef).collect(),
    };
    let mut map = Map::new();
    map.insert("object_id".to_owned(), Llsd::Uuid(prim));
    map.insert("object_media_data".to_owned(), Llsd::Array(faces));
    map.insert(
        "object_media_version".to_owned(),
        Llsd::String(if facts.media_url.is_empty() {
            EMPTY_VERSION.to_owned()
        } else {
            facts.media_url.clone()
        }),
    );
    Llsd::Map(map)
}

/// `httpResponse.StatusCode = BadRequest` with no body (271–272). The module
/// sets no content type here either, so the pin's layer writes its default
/// (`CONTENT_TYPE`), as it does on the 200.
fn bad_request() -> CapAnswer {
    CapAnswer {
        handled: true,
        status: StatusCode::BAD_REQUEST,
        content_type: CONTENT_TYPE.to_owned(),
        body: Vec::new(),
        content_range: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_scene::{MediaFace, ObjectGroup, TerrainFrame, blank_part};
    use ferroan_types::{TextureEntry, TextureFaceSet};
    use serde_json::Value;
    use uuid::Uuid;

    fn parsed(text: &str) -> Config {
        Config::parse(text).unwrap()
    }

    /// The smallest server config `RegionConfig::from_configs` accepts: the
    /// five sections the seed reads, plus the caller's `[MediaOnAPrim]` value.
    /// Both arms of
    /// `the_region_config_refuses_a_non_boolean_enabled_value` build theirs
    /// from here, so the only difference between the refusal and its control
    /// is the value and not the fixture around it.
    fn server_config(enabled: &str) -> Config {
        parsed(&format!(
            "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n\
             [GridService]\nGridServerURI=http://127.0.0.1:9000\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:9000\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:9000\n\
             [Map]\nGenerateMaptiles=false\n[MediaOnAPrim]\nEnabled = {enabled}\n"
        ))
    }

    fn cases() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/object-media/cases.json"
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn an_absent_section_leaves_the_module_on() {
        assert!(enabled(&parsed("[Startup]\n")).unwrap());
    }

    #[test]
    fn a_section_without_the_key_turns_the_module_off() {
        assert!(!enabled(&parsed("[MediaOnAPrim]\n")).unwrap());
    }

    #[test]
    fn a_true_value_turns_the_module_on_and_a_false_value_off() {
        assert!(enabled(&parsed("[MediaOnAPrim]\nEnabled = true\n")).unwrap());
        assert!(!enabled(&parsed("[MediaOnAPrim]\nEnabled = false\n")).unwrap());
    }

    /// Nini answers the two words case-insensitively, so `TRUE`, `True` and
    /// `tRuE` all read as true. A reader that compared the word exactly, or
    /// folded case with a culture rather than ASCII, is red here.
    #[test]
    fn the_two_words_read_in_any_case() {
        for text in ["true", "TRUE", "True", "tRuE"] {
            assert!(
                enabled(&parsed(&format!("[MediaOnAPrim]\nEnabled = {text}\n"))).unwrap(),
                "{text} reads as true at the pin"
            );
        }
        for text in ["false", "FALSE", "False", "fAlSe"] {
            assert!(
                !enabled(&parsed(&format!("[MediaOnAPrim]\nEnabled = {text}\n"))).unwrap(),
                "{text} reads as false at the pin"
            );
        }
    }

    /// A value that is neither word is Nini's throw, and at the pin the throw
    /// ends that region's startup: nothing catches it between
    /// `MoapModule.Initialise` (66) and `LoadRegionsPlugin` (131). Ferroan
    /// refuses the same start with a structured config error naming the
    /// section, the key and the reason.
    ///
    /// Reading the value as false — what this module did before — starts a
    /// region the pin never builds, with the media capability silently absent;
    /// reading `1` as true or an empty value as an absent key is the same
    /// mistake in the other direction. Every value here is one the review
    /// names, and `yes`, `1` and the empty value are the three shapes
    /// `fixtures/object-media/cases.json` records the pinned assembly throwing
    /// on, so the refusal is compared with the pin and not only with itself.
    #[test]
    fn a_non_boolean_enabled_value_refuses_the_region_start() {
        for text in ["yes", "no", "on", "off", "1", "0", ""] {
            let config = parsed(&format!("[MediaOnAPrim]\nEnabled = {text}\n"));
            match enabled(&config) {
                Err(RegionConfigError::Value {
                    section,
                    key,
                    reason,
                }) => {
                    assert_eq!(section, SECTION, "{text:?}");
                    assert_eq!(key, ENABLED_KEY, "{text:?}");
                    assert_eq!(reason, "expected true or false", "{text:?}");
                }
                other => panic!("{text:?} answered {other:?}, not the config refusal"),
            }
            let mut grants = CapGrantSet::default();
            assert!(
                grant(&mut grants, &config).is_err(),
                "{text:?} granted a seed for a region the pin never builds"
            );
            assert!(!grants.contains(MEDIA_CAP), "{text:?} granted {MEDIA_CAP}");
            assert!(
                !grants.contains(NAVIGATE_CAP),
                "{text:?} granted {NAVIGATE_CAP}"
            );
        }
    }

    /// The refusal is the region's start and not only the module's gate:
    /// `RegionConfig::from_configs` builds the seed through
    /// `caps_policy::cap_grants`, and an `Err` there ends startup through
    /// `RunError::Config` (`main.rs` 87 and 128) before the listener binds.
    /// The same config with a boolean value builds, so the assertion is about
    /// the value and not about the fixture.
    #[test]
    fn the_region_config_refuses_a_non_boolean_enabled_value() {
        let regions = "[Fixture Region]\nRegionUUID=00000000-0000-0000-0000-000000000001\n\
                       Location=1000,1000\nInternalAddress=127.0.0.1\nInternalPort=9000\n\
                       ExternalHostName=127.0.0.1\n";
        for text in ["yes", "1", ""] {
            let server = server_config(text);
            match crate::config::RegionConfig::from_configs(&server, &parsed(regions)) {
                Err(RegionConfigError::Value { section, key, .. }) => {
                    assert_eq!(section, SECTION, "{text:?}");
                    assert_eq!(key, ENABLED_KEY, "{text:?}");
                }
                Err(other) => panic!("{text:?} refused as {other:?}"),
                Ok(_) => panic!("{text:?} built a region the pin never starts"),
            }
        }
        let server = server_config("true");
        let config = crate::config::RegionConfig::from_configs(&server, &parsed(regions))
            .expect("a boolean value builds the region");
        assert!(config.cap_grants.contains(MEDIA_CAP));
        assert!(config.cap_grants.contains(NAVIGATE_CAP));
    }

    /// The shipped `RegionServerDefaults.ini` sets `Enabled = true`
    /// (2824–2826 at Pin10), which the config oracle resolved into this row.
    #[test]
    fn the_shipped_config_enables_the_module() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/config/region-shipped/resolved.txt"
        );
        let text = std::fs::read_to_string(path).unwrap();
        let row = text
            .lines()
            .find(|line| line.starts_with("MediaOnAPrim\tEnabled\t"))
            .unwrap_or_else(|| panic!("the shipped fixture has no MediaOnAPrim row"));
        let mut fields = row.split('\t');
        assert_eq!(fields.next(), Some("MediaOnAPrim"));
        assert_eq!(fields.next(), Some("Enabled"));
        let value = fields.next().unwrap();
        match enabled(&parsed(&format!("[MediaOnAPrim]\nEnabled = {value}\n"))) {
            Ok(true) => {}
            Ok(false) => panic!("the shipped value is {value:?} and reads as false"),
            Err(error) => panic!("the shipped value {value:?} refused: {error}"),
        }
    }

    /// The config text each recorded registration row stands for. The row's
    /// `config` field is the oracle's own description of the shape and not ini
    /// text, so the tests that need the text share this mapping. The shipped
    /// file has no text here: the pin reads the whole of it, and
    /// `the_shipped_config_enables_the_module` reads the same section out of
    /// the config oracle's resolution instead.
    fn registration_config(label: &str) -> Option<&'static str> {
        match label {
            "absent-section" => Some("[Startup]\n"),
            "enabled-true" => Some("[MediaOnAPrim]\nEnabled = true\n"),
            "enabled-false" => Some("[MediaOnAPrim]\nEnabled = false\n"),
            "section-without-key" => Some("[MediaOnAPrim]\n"),
            "enabled-yes" => Some("[MediaOnAPrim]\nEnabled = yes\n"),
            "enabled-1" => Some("[MediaOnAPrim]\nEnabled = 1\n"),
            "enabled-empty" => Some("[MediaOnAPrim]\nEnabled = \n"),
            "shipped-ini" => None,
            other => panic!("no config text for {other}"),
        }
    }

    /// Whether the pinned `Initialise` threw on this row, in which case the
    /// region's startup ended there and the row carries no module state.
    fn initialise_threw(row: &Value) -> bool {
        row["initialise_threw"].as_bool().unwrap()
    }

    /// `Initialise`, `AddRegion`, `RegionLoaded` and `OnRegisterCaps` at the
    /// pin, recorded by `cargo xtask object-media generate`.
    #[test]
    fn the_registration_matches_the_pinned_module() {
        for row in cases()["registration"].as_array().unwrap() {
            let label = row["label"].as_str().unwrap();
            let Some(text) = registration_config(label) else {
                continue;
            };
            let config = parsed(text);
            if initialise_threw(row) {
                // The pinned `Initialise` threw on this value, so the region's
                // startup ended at `MoapModule.cs` 66 and no module state was
                // reached: the row records the throw and no `m_isEnabled`, no
                // attached scene and no caps. What Ferroan owes for this row is
                // the same refusal, and the two tests that assert it are
                // `a_non_boolean_enabled_value_refuses_the_region_start` and
                // `the_region_config_refuses_a_non_boolean_enabled_value`; this
                // is the one that ties that refusal to the recorded throw
                // rather than to itself.
                assert_eq!(
                    row["exception"].as_str().unwrap(),
                    "System.ArgumentException",
                    "{label}: the pinned getter threw something else"
                );
                assert!(row["module_enabled"].is_null(), "{label}");
                match enabled(&config) {
                    Err(RegionConfigError::Value {
                        section,
                        key,
                        reason,
                    }) => {
                        assert_eq!(section, SECTION, "{label}");
                        assert_eq!(key, ENABLED_KEY, "{label}");
                        assert_eq!(reason, "expected true or false", "{label}");
                    }
                    Ok(value) => panic!("{label} read the value as {value}"),
                    Err(other) => panic!("{label} refused as {other:?}"),
                }
                continue;
            }
            assert_eq!(
                enabled(&config).unwrap(),
                row["module_enabled"].as_bool().unwrap(),
                "{label}"
            );
            let mut grants = CapGrantSet::default();
            grant(&mut grants, &config).unwrap();
            let names: Vec<&str> = grants.iter().map(|(name, _)| name).collect();
            let pinned: Vec<&str> = row["caps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|cap| cap["name"].as_str().unwrap())
                .collect();
            assert_eq!(names, pinned, "{label}");
            for cap in row["caps"].as_array().unwrap() {
                assert!(
                    cap["path_is_uuid"].as_bool().unwrap(),
                    "{label}: {} is not on a uuid path",
                    cap["name"]
                );
                assert!(cap["listener_has_path"].as_bool().unwrap(), "{label}");
            }
            if pinned.len() == 2 {
                assert!(row["paths_distinct"].as_bool().unwrap(), "{label}");
            } else {
                // A disabled module registers nothing, so there is no second
                // path to be distinct from.
                assert!(row["caps"].as_array().unwrap().is_empty(), "{label}");
            }
        }
    }

    /// The bound this row adds, driven past it. C# caps nothing here, so the
    /// refusal is Ferroan's and so is its report: a stored list whose reply
    /// cannot fit `region.object-media-llsd` answers the pin's bad request and
    /// raises the limit, and a bound that stopped being checked, or a refusal
    /// that stopped being counted, is red. The reply is the only thing the
    /// read carries that this test does not compare — `response` is built and
    /// serialised in full, and the length that crosses the cap is the one
    /// recorded in the diagnostics.
    #[tokio::test]
    async fn a_stored_list_past_the_bound_is_refused_and_reported() {
        // 4000 default entries cannot answer inside 2 MiB: the six faces below
        // the side count are `<undef />` at nine bytes each and the rest are
        // maps of the fifteen keys `media_face_osd` writes, 642 bytes at the
        // smallest, which is what the recording's `default-entry` reply holds.
        let mut part = blank_part();
        let uuid = part.uuid;
        part.media_url = "https://stored.example/v".to_owned();
        part.shape.media_entries = Some(vec![Some(face_from(&serde_json::json!({}))); 4000]);
        let frame = Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        );
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let request = format!(
            "<llsd><map><key>verb</key><string>GET</string><key>object_id</key>\
             <uuid>{uuid}</uuid></map></llsd>"
        );
        let before = ferroan_diag::metrics();
        let answer = media
            .handle(CapExchange {
                name: MEDIA_CAP.to_owned(),
                path: "/object-media".to_owned(),
                method: "POST".to_owned(),
                query: String::new(),
                range: None,
                body: request.as_bytes().to_vec(),
                agent_id: Uuid::nil(),
                peer: None,
            })
            .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.body.is_empty());
        let after = ferroan_diag::metrics();
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_LLSD),
            refuse_count(&before, OBJECT_MEDIA_LLSD) + 1,
            "the refusal crossed the bound and was not reported"
        );

        // This measures the input and not the branch. The floor is a lower
        // bound on the body, so facts that measure past the cap measure past it
        // once serialised too, and both checks report this one id with a count
        // of one. `ferroan-diag` exports counters and keeps the observed value
        // in a ring that no crate outside it can read, so no test can say which
        // arm refused, and deleting the floor's `if` leaves every test in this
        // change green. What the measurement catches is the floor ceasing to
        // measure past the cap, or this part ceasing to carry enough entries;
        // either turns the test red for the reason it is here.
        // [docs/found/Q608.md](../../../docs/found/Q608.md) records that.
        let facts = frame
            .object_media(uuid)
            .unwrap()
            .wait()
            .await
            .unwrap()
            .expect("the frame holds the part");
        assert!(
            face_list_floor(&facts) > MAX_LLSD,
            "the stored list does not measure past the cap, so this request proves nothing about the bound"
        );
    }

    /// The floor never exceeds a reply the cap accepts, which is what makes it
    /// safe to refuse on it: every recorded 200 answers, and the bound on its
    /// face list is at or below the bytes the pin's own serializer wrote.
    #[test]
    fn the_floor_never_exceeds_a_recorded_reply() {
        let mut measured = 0;
        for row in cases()["gets"].as_array().unwrap() {
            let label = row["label"].as_str().unwrap();
            let Some(body) = row["body"].as_str() else {
                // The four 400 rows carry no reply.
                continue;
            };
            let floor = face_list_floor(&facts_from(row));
            assert!(
                floor <= body.len(),
                "{label}: floor {floor} over a recorded body of {} bytes",
                body.len()
            );
            measured += 1;
        }
        assert_eq!(measured, 8, "the recording has eight replies");
    }

    /// The two constants the floor is made of, measured from the recording rather
    /// than from Ferroan's own encoder: the `default-entry` reply's face list is
    /// one map and nothing else, and `no-face-flagged` answers two nulled faces
    /// in the spaced form. A change to the keys `media_face_osd` writes, or to
    /// the form the reply is written in, moves these numbers and with them the
    /// bound, rather than quietly loosening it.
    #[test]
    fn the_recorded_face_maps_measure_the_bound() {
        let recorded = |label: &str| {
            cases()["gets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["label"].as_str().unwrap() == label)
                .unwrap_or_else(|| panic!("the recording has no {label}"))
                .clone()
        };
        let list = |row: &Value| {
            row["body"]
                .as_str()
                .unwrap()
                // The face list ends where the version key begins: splitting on
                // `</array>` alone would stop at the whitelist's own empty array
                // inside the first map.
                .split("<key>object_media_data</key><array>")
                .nth(1)
                .and_then(|rest| rest.split("</array><key>object_media_version</key>").next())
                .expect("the reply has a face list")
                .to_owned()
        };
        assert_eq!(
            list(&recorded("default-entry")).len(),
            MIN_FACE_BYTES,
            "the smallest face map"
        );
        let nulled = list(&recorded("no-face-flagged"));
        assert!(
            nulled.contains("<undef />"),
            "the reply is in the spaced form"
        );
        assert!(!nulled.contains("<undef/>"), "the space is the difference");
        assert_eq!(
            nulled.matches("<undef />").count() * UNDEF_FACE_BYTES,
            nulled.len(),
            "two nulled faces and nothing else"
        );
    }

    /// Why `MIN_FACE_BYTES` is a lower bound on every face map the reply writes
    /// and not only on the one it is measured from.
    ///
    /// The recorded `default-entry` face carries no text: its two strings and its
    /// one array are each at the shortest form the encoder writes, and the row's
    /// own input had all three absent. An absent URL becomes `unwrap_or_default()`
    /// — an empty string, never an undef — and a null whitelist becomes an empty
    /// array, so no face can take a shorter form, and a face holding values is
    /// longer than this one by exactly the text `face_list_floor` adds on top of
    /// the constant. Were the encoder to write a shorter form for an absent
    /// field, the floor would exceed the body and refuse a reply the cap would
    /// have accepted, so these counts are what stand between the constant and
    /// that. The encoded face at the end is Ferroan's own bytes for the same
    /// entry, so the minimum is not only what the pin recorded.
    #[test]
    fn the_measured_face_map_is_the_smallest_one_written() {
        let row = cases()["gets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["label"].as_str().unwrap() == "default-entry")
            .expect("the recording has a default-entry row")
            .clone();
        let body = row["body"].as_str().expect("the row answers 200");
        let list = body
            .split("<key>object_media_data</key><array>")
            .nth(1)
            .and_then(|rest| rest.split("</array><key>object_media_version</key>").next())
            .expect("the reply has a face list");
        // One map and nothing else, so the recorded length is the map's.
        assert!(
            list.starts_with("<map>") && list.ends_with("</map>"),
            "{list}"
        );
        assert_eq!(list.matches("<map>").count(), 1, "one face map");
        // Fifteen keys, every one at its shortest: seven booleans and five
        // integers at zero, two empty strings and one empty array.
        assert_eq!(
            list.matches("<string>").count(),
            2,
            "current_url and home_url are the only strings"
        );
        assert_eq!(
            list.matches("<string></string>").count(),
            2,
            "and both are empty"
        );
        assert_eq!(list.matches("<array>").count(), 1, "the whitelist");
        assert_eq!(
            list.matches("<array></array>").count(),
            1,
            "and it is empty"
        );
        assert_eq!(list.matches("<boolean>0</boolean>").count(), 7);
        assert_eq!(list.matches("<integer>0</integer>").count(), 5);
        // The input the pin held had all three absent, so the minimum is attested
        // by a real entry and not by a face built to be small.
        let entry = &row["input_entries"]
            .as_array()
            .expect("the row carries one entry")[0];
        for key in ["current_url", "home_url", "whitelist"] {
            assert!(entry[key].is_null(), "{key} is {entry}");
        }
        // Ferroan's encoder writes those same bytes for that same entry.
        let facts = facts_from(&row);
        let face = facts
            .entries
            .as_ref()
            .and_then(|entries| entries.first())
            .and_then(|entry| entry.as_ref())
            .expect("the row carries one face");
        let encoded = to_xml_spaced(&Llsd::Map(media_face_osd(face)));
        let encoded = std::str::from_utf8(&encoded).expect("the encoder writes UTF-8");
        assert!(
            encoded.contains(list),
            "Ferroan wrote {encoded:?} where the pin wrote {list}"
        );
    }

    /// The version is stored data too, and the floor is the check that runs
    /// before the document exists, so a part whose `MediaUrl` alone runs past
    /// the cap is refused on the floor's total and never spends the clone and
    /// the whole `to_xml_spaced` on it.
    ///
    /// Both arms report the one limit id and `ObjectMedia::handle` cannot tell
    /// them apart — the diagnostics export counters and keep the observed value
    /// in a ring no crate outside reads — so this is the assertion that says the
    /// floor took it. The byte under the cap is the other half: the term is the
    /// version's own length and not a constant that refuses every part.
    #[test]
    fn the_floor_charges_the_version_string_too() {
        let facts = |media_url: &str, entries: Option<Vec<Option<MediaFace>>>| MediaFacts {
            sides: 0,
            entries,
            flags: vec![],
            media_url: media_url.to_owned(),
        };
        // No face list and no sides, so the floor is the version term and
        // nothing else.
        assert_eq!(
            face_list_floor(&facts(&"x".repeat(MAX_LLSD + 1), None)),
            MAX_LLSD + 1,
            "one byte past the cap crosses it"
        );
        assert_eq!(
            face_list_floor(&facts(&"x".repeat(MAX_LLSD), None)),
            MAX_LLSD,
            "one byte under it stays inside, and the refusal is `>` the cap"
        );
        // The empty `MediaUrl` answers the constant, and the floor charges the
        // constant rather than zero.
        assert_eq!(
            face_list_floor(&facts("", None)),
            EMPTY_VERSION.len(),
            "an empty MediaUrl answers the version constant"
        );
        // The same term is added on the branch a stored list takes, so a part
        // with faces and a version past the cap is refused on the total of both.
        // The face is the recording's own default entry, which carries no text,
        // so what the floor adds over the version is exactly two face maps.
        let face = face_from(&Value::Null);
        assert_eq!(
            face_list_floor(&facts(
                &"x".repeat(MAX_LLSD),
                Some(vec![Some(face.clone()), Some(face)])
            )),
            MAX_LLSD + 2 * MIN_FACE_BYTES,
            "two whole faces and the version"
        );
    }

    /// The read-side pre-filter and this module's reply cap are one bound held
    /// in two crates: `StoredScene::media_facts` refuses a stored list whose
    /// count cannot fit the reply before it copies the part, charging each
    /// entry at the smallest face, while the floor and the backstop here
    /// refuse the serialised reply. The scene keeps its own copy of the two
    /// numbers because the read cannot reach this crate, and this test is what
    /// keeps them from drifting: a reply cap that moved alone would make the
    /// pre-filter refuse a list this cap would still answer.
    #[test]
    fn the_read_pre_filter_matches_the_reply_cap() {
        assert_eq!(ferroan_scene::MEDIA_REPLY_CAP, MAX_LLSD);
        assert_eq!(ferroan_scene::MEDIA_MIN_FACE_BYTES, UNDEF_FACE_BYTES);
    }

    /// The wiring: the region's seed is built by `caps_policy::cap_grants`,
    /// which calls `grant` before its `[ClientStack.LindenCaps]` section check
    /// returns, as `MoapModule.RegionLoaded` wires the two names on the
    /// region's own event (88) and `OnRegisterCaps` registers them (101–118).
    ///
    /// Every other test in this module calls `grant` directly and builds
    /// `ObjectMedia` by hand, so this is the only one that goes red if the call
    /// site is dropped, or moved below the section check: with no
    /// `[ClientStack.LindenCaps]` in the config the check returns early and the
    /// two names never reach the seed. The upload cap is in every row's grant
    /// set whatever this module does, so it is asserted beside them.
    #[test]
    fn the_seed_grants_both_names_through_the_caps_policy() {
        for row in cases()["registration"].as_array().unwrap() {
            let label = row["label"].as_str().unwrap();
            let Some(text) = registration_config(label) else {
                continue;
            };
            if initialise_threw(row) {
                // The pin granted nothing because it never reached
                // `OnRegisterCaps`; Ferroan refuses the start instead, which
                // `the_region_config_refuses_a_non_boolean_enabled_value`
                // asserts. There is no grant set to compare here.
                continue;
            }
            let grants = crate::caps_policy::cap_grants(&parsed(text)).unwrap();
            let names: Vec<&str> = grants.iter().map(|(name, _)| name).collect();
            assert!(
                names.contains(&"NewFileAgentInventory"),
                "{label}: the seed lost the upload cap"
            );
            let pinned: Vec<&str> = row["caps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|cap| cap["name"].as_str().unwrap())
                .collect();
            for name in &pinned {
                assert!(names.contains(name), "{label}: the seed lacks {name}");
            }
            let registered = names
                .iter()
                .filter(|name| **name == MEDIA_CAP || **name == NAVIGATE_CAP)
                .count();
            assert_eq!(registered, pinned.len(), "{label}");
        }
    }

    /// A disabled module registers nothing, so the seed carries neither name.
    #[test]
    fn a_disabled_module_registers_nothing() {
        let mut grants = CapGrantSet::default();
        grant(&mut grants, &parsed("[MediaOnAPrim]\nEnabled = false\n")).unwrap();
        assert!(!grants.contains(MEDIA_CAP));
        assert!(!grants.contains(NAVIGATE_CAP));
    }

    /// Every recorded get, replayed through the real capability path: a frame
    /// holding the part the pin held, the pin's own request bytes, and the
    /// answer compared status and body with the recording.
    #[tokio::test]
    async fn every_recorded_get_answers_the_pinned_bytes() {
        for row in cases()["gets"].as_array().unwrap() {
            let label = row["label"].as_str().unwrap();
            let frame = Arc::new(
                TerrainFrame::with_objects(
                    None,
                    Arc::new(vec![ObjectGroup {
                        from_item_id: Uuid::nil(),
                        rez_parameter: None,
                        parts: vec![part_from(row)],
                    }]),
                    None,
                )
                .unwrap(),
            );
            let media = Arc::new(ObjectMedia::new());
            media.bind_scene(Arc::clone(&frame));
            let answer = media
                .handle(CapExchange {
                    name: MEDIA_CAP.to_owned(),
                    path: "/object-media".to_owned(),
                    method: "POST".to_owned(),
                    query: String::new(),
                    range: None,
                    body: row["request"].as_str().unwrap().as_bytes().to_vec(),
                    agent_id: Uuid::nil(),
                    peer: None,
                })
                .await;
            assert_eq!(
                answer.status.as_u16(),
                row["status"].as_u64().unwrap() as u16,
                "{label}"
            );
            // The content type the pin's response carries: the module sets none
            // on any path, so the recording holds the pin's HTTP layer default,
            // read from the pinned assembly. A Ferroan reply that named a
            // different type — the `application/llsd+xml` this row first claimed
            // — is red here.
            assert_eq!(
                answer.content_type,
                row["content_type"].as_str().unwrap(),
                "{label}"
            );
            match row["body"].as_str() {
                None => assert!(
                    answer.body.is_empty(),
                    "{label}: {} bytes",
                    answer.body.len()
                ),
                Some(text) => {
                    assert_eq!(std::str::from_utf8(&answer.body).unwrap(), text, "{label}")
                }
            }
        }
    }

    /// Every recorded UPDATE replays through the cap (Q609): the part is
    /// built from the row's input state — list, flags, version, owner and
    /// masks — and the request bytes go through the handler exactly as
    /// recorded. The answer and everything read back after it — the status,
    /// the content type, the body, the stored list, the texture flags and
    /// the version — match the pin's row, so a partial write is compared as
    /// the pin leaves it in memory.
    #[tokio::test]
    async fn every_recorded_update_answers_the_pin() {
        for row in cases()["updates"].as_array().unwrap() {
            let label = row["label"].as_str().unwrap();
            let frame = write_frame(row_part(row));
            let media = Arc::new(ObjectMedia::new());
            media.bind_scene(Arc::clone(&frame));
            let answer = media
                .handle(cap_call(
                    MEDIA_CAP,
                    row_uuid(row, "caller"),
                    row["request"].as_str().unwrap(),
                ))
                .await;
            assert_recorded_answer(row, label, &answer);
            let facts = frame
                .object_media(row_uuid(row, "part"))
                .unwrap()
                .wait()
                .await
                .unwrap()
                .expect("the frame holds the part");
            assert_recorded_state(row, label, &facts);
        }
    }

    /// Every recorded navigate replays the same way, through the navigate
    /// cap and its own request bytes.
    #[tokio::test]
    async fn every_recorded_navigate_answers_the_pin() {
        for row in cases()["navigates"].as_array().unwrap() {
            let label = row["label"].as_str().unwrap();
            let frame = write_frame(row_part(row));
            let media = Arc::new(ObjectMedia::new());
            media.bind_scene(Arc::clone(&frame));
            let answer = media
                .handle(cap_call(
                    NAVIGATE_CAP,
                    row_uuid(row, "caller"),
                    row["request"].as_str().unwrap(),
                ))
                .await;
            assert_recorded_answer(row, label, &answer);
            let facts = frame
                .object_media(row_uuid(row, "part"))
                .unwrap()
                .wait()
                .await
                .unwrap()
                .expect("the frame holds the part");
            assert_recorded_state(row, label, &facts);
        }
    }

    /// The answer the recording holds: the status, the content type and the
    /// body — a null body the empty one.
    fn assert_recorded_answer(row: &Value, label: &str, answer: &CapAnswer) {
        assert_eq!(
            answer.status.as_u16(),
            row["status"].as_u64().unwrap() as u16,
            "{label}"
        );
        assert_eq!(
            answer.content_type,
            row["content_type"].as_str().unwrap(),
            "{label}"
        );
        match row["body"].as_str() {
            None => assert!(
                answer.body.is_empty(),
                "{label}: {} bytes",
                answer.body.len()
            ),
            Some(text) => assert_eq!(std::str::from_utf8(&answer.body).unwrap(), text, "{label}"),
        }
    }

    /// The state the recording holds after the call: the version, the
    /// texture flags and the stored list, face by face — a null entry and a
    /// null list both recording as JSON null.
    fn assert_recorded_state(row: &Value, label: &str, facts: &MediaFacts) {
        assert_eq!(
            facts.media_url,
            row["url_after"].as_str().unwrap(),
            "{label}: version"
        );
        assert_eq!(
            facts.flags,
            row["media_flags_read_back"]
                .as_array()
                .unwrap()
                .iter()
                .map(|face| face.as_bool().unwrap())
                .collect::<Vec<bool>>(),
            "{label}: flags"
        );
        match row["stored_media_after"].as_array() {
            None => assert!(
                facts.entries.is_none(),
                "{label}: the recording holds no list"
            ),
            Some(entries) => {
                let stored = facts
                    .entries
                    .as_ref()
                    .unwrap_or_else(|| panic!("{label}: the frame holds no list"));
                assert_eq!(stored.len(), entries.len(), "{label}: list length");
                for (index, (got, want)) in stored.iter().zip(entries).enumerate() {
                    match (got, want.is_null()) {
                        (None, true) => {}
                        (Some(face), false) => {
                            assert_eq!(face_to_json(face), *want, "{label}: face {index}")
                        }
                        (Some(_), true) => {
                            panic!("{label}: face {index} holds an entry the recording nulled")
                        }
                        (None, false) => {
                            panic!("{label}: face {index} is null, the recording holds an entry")
                        }
                    }
                }
            }
        }
    }

    /// The part a recorded write row starts from: the input list, the input
    /// flags, the stored version, the recorded owner and the recorded masks.
    fn row_part(row: &Value) -> ferroan_scene::ObjectPart {
        let mut part = blank_part();
        part.uuid = row_uuid(row, "part");
        part.owner_id = row_uuid(row, "owner");
        part.owner_mask = row["owner_mask"].as_u64().unwrap() as u32;
        part.base_mask = row["base_mask"].as_u64().unwrap() as u32;
        part.media_url = row["url"].as_str().unwrap().to_owned();
        part.shape.media_entries = row["input_entries"].as_array().map(|items| {
            items
                .iter()
                .map(|item| {
                    if item.is_null() {
                        None
                    } else {
                        Some(face_from(item))
                    }
                })
                .collect()
        });
        let mut textures = TextureEntry::new(Uuid::nil());
        for (face, flagged) in row["input_flags"].as_array().unwrap().iter().enumerate() {
            if flagged.as_bool().unwrap() {
                textures
                    .apply_face(
                        face,
                        &TextureFaceSet {
                            media_flags: Some(true),
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
        }
        part.shape.texture = textures.to_bytes();
        part
    }

    fn row_uuid(row: &Value, key: &str) -> Uuid {
        row[key]
            .as_str()
            .unwrap_or_else(|| panic!("the row holds no {key}"))
            .parse()
            .expect("the row's {key} is a UUID")
    }

    /// One stored face as the JSON the pin's `Describe` writes, so the
    /// replay compares the recorded list field for field. The keys and the
    /// null-vs-empty shapes are the recording's, not this projection's: a
    /// field the port reads differently shows up as a mismatch here.
    fn face_to_json(face: &MediaFace) -> Value {
        serde_json::json!({
            "alt_image_enable": face.alt_image_enable,
            "auto_loop": face.auto_loop,
            "auto_play": face.auto_play,
            "auto_scale": face.auto_scale,
            "auto_zoom": face.auto_zoom,
            "controls": face.controls,
            "current_url": face.current_url,
            "first_click_interact": face.first_click_interact,
            "height_pixels": face.height_pixels,
            "home_url": face.home_url,
            "perms_control": face.perms_control,
            "perms_interact": face.perms_interact,
            "whitelist": face.whitelist,
            "whitelist_enable": face.whitelist_enable,
            "width_pixels": face.width_pixels,
        })
    }

    /// A part the region does not hold answers the pin's bad request on
    /// every door: the get (286–292), the update and the navigate all
    /// resolve the part first — `GetSceneObjectPart` (351, 471) — so a miss
    /// is the bad request before any gate, list or version is read.
    #[tokio::test]
    async fn an_absent_part_answers_the_bad_request_on_every_door() {
        let frame = Arc::new(TerrainFrame::with_objects(None, Arc::new(vec![]), None).unwrap());
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let get = format!(
            "<llsd><map><key>verb</key><string>GET</string>\
             <key>object_id</key><uuid>{}</uuid></map></llsd>",
            Uuid::from_u128(4242)
        );
        let update = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{}</uuid>\
             <key>object_media_data</key><array><undef /></array></map></llsd>",
            Uuid::from_u128(4242)
        );
        let navigate = format!(
            "<llsd><map><key>object_id</key><uuid>{}</uuid></map></llsd>",
            Uuid::from_u128(4242)
        );
        for (name, body) in [
            (MEDIA_CAP, &get),
            (MEDIA_CAP, &update),
            (NAVIGATE_CAP, &navigate),
        ] {
            let answer = media.handle(cap_call(name, Uuid::nil(), body)).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{name}");
            assert!(answer.handled, "{name}");
            assert!(answer.body.is_empty(), "{name}");
        }
        // A name this module does not serve is left to the next handler.
        let answer = media
            .handle(CapExchange {
                name: "GetTexture".to_owned(),
                path: "/object-media".to_owned(),
                method: "POST".to_owned(),
                query: String::new(),
                range: None,
                body: Vec::new(),
                agent_id: Uuid::nil(),
                peer: None,
            })
            .await;
        assert!(!answer.handled);
    }

    /// A body that is not LLSD XML, a document that is not one map, a verb
    /// neither `GET` nor `UPDATE` — the pin's null `Request` the caller's
    /// `GetType()` throws on — and an `UPDATE` whose `object_media_data` is
    /// not an array — the pin's null `FaceMedia` throwing on `.Length` (369)
    /// — all take the pin's `catch` and answer the bad request. The fixture's
    /// three bad-request rows carry the pin's own bytes; these are the shapes
    /// a viewer could send that the twelve do not reach.
    #[tokio::test]
    async fn a_malformed_body_and_another_verb_answer_the_bad_request() {
        let frame = Arc::new(TerrainFrame::with_objects(None, Arc::new(vec![]), None).unwrap());
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        for body in [
            b"not xml at all".to_vec(),
            b"<llsd><array/><string>x</string></llsd>".to_vec(),
            b"<llsd><map><key>verb</key><string>FETCH</string></map></llsd>".to_vec(),
            b"<llsd><map><key>verb</key><string>UPDATE</string>\
              <key>object_id</key><uuid>00000000-0000-0000-0000-000000000000</uuid>\
              <key>object_media_data</key><string>x</string></map></llsd>"
                .to_vec(),
        ] {
            let answer = media
                .handle(CapExchange {
                    name: MEDIA_CAP.to_owned(),
                    path: "/object-media".to_owned(),
                    method: "POST".to_owned(),
                    query: String::new(),
                    range: None,
                    body,
                    agent_id: Uuid::nil(),
                    peer: None,
                })
                .await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST);
            assert!(answer.handled);
        }
    }

    /// A region with no frame has no scene to read, which is the pin's null
    /// `m_scene`: every request lands in its `catch`.
    #[tokio::test]
    async fn a_region_without_a_frame_answers_the_bad_request() {
        let media = Arc::new(ObjectMedia::new());
        let answer = media
            .handle(CapExchange {
                name: MEDIA_CAP.to_owned(),
                path: "/object-media".to_owned(),
                method: "POST".to_owned(),
                query: String::new(),
                range: None,
                body: Vec::new(),
                agent_id: Uuid::nil(),
                peer: None,
            })
            .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    }

    /// The part a write test drives: a six-face box the agent's, the masks
    /// `link_part` gives in the scene tests so the owner holds Modify, and a
    /// texture whose `MediaFlags` read back the listed faces, so a get's
    /// reply writes the stored entries for them.
    fn write_part(
        agent: Uuid,
        uuid: Uuid,
        entries: Option<Vec<Option<MediaFace>>>,
        url: &str,
        flagged: &[usize],
    ) -> ferroan_scene::ObjectPart {
        let mut part = blank_part();
        part.uuid = uuid;
        part.owner_id = agent;
        part.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.next_owner_mask = ferroan_types::PERM_MOVE | ferroan_types::PERM_TRANSFER;
        part.media_url = url.to_owned();
        part.shape.media_entries = entries;
        let mut textures = TextureEntry::new(Uuid::nil());
        for face in flagged {
            textures
                .apply_face(
                    *face,
                    &TextureFaceSet {
                        media_flags: Some(true),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        part.shape.texture = textures.to_bytes();
        part
    }

    fn write_frame(part: ferroan_scene::ObjectPart) -> Arc<TerrainFrame> {
        Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        )
    }

    fn cap_call(name: &str, agent: Uuid, body: &str) -> CapExchange {
        CapExchange {
            name: name.to_owned(),
            path: "/object-media".to_owned(),
            method: "POST".to_owned(),
            query: String::new(),
            range: None,
            body: body.as_bytes().to_vec(),
            agent_id: agent,
            peer: None,
        }
    }

    /// The state a write left, read back through the get cap itself: the
    /// version string and, per face, the `current_url` the reply's map
    /// carries — `None` for a face the reply writes `<undef />` for.
    async fn read_back(media: &ObjectMedia, uuid: Uuid) -> (String, Vec<Option<String>>) {
        let request = format!(
            "<llsd><map><key>verb</key><string>GET</string><key>object_id</key>\
             <uuid>{uuid}</uuid></map></llsd>"
        );
        let answer = media
            .handle(cap_call(MEDIA_CAP, Uuid::nil(), &request))
            .await;
        assert_eq!(answer.status, StatusCode::OK, "the readback get");
        let value = from_xml(&answer.body).expect("the reply is LLSD XML");
        let version = value.get("object_media_version").to_osd_string();
        let Llsd::Array(faces) = value.get("object_media_data") else {
            panic!("the reply's face list is not an array");
        };
        let urls = faces
            .iter()
            .map(|face| match face {
                Llsd::Undef => None,
                Llsd::Map(_) => Some(face.get("current_url").to_osd_string()),
                other => panic!("the reply's face is neither undef nor a map: {other:?}"),
            })
            .collect();
        (version, urls)
    }

    /// 253–261 and 347–448 end to end: an UPDATE from the part's owner
    /// answers the pin's 200 with no body, and the stored list and version
    /// read back through the get cap exactly as the write made them — the two
    /// faces the request carried, the four entries it left `<undef />`, and
    /// the version incremented over the stored one under the calling agent's
    /// id.
    #[tokio::test]
    async fn an_update_cap_writes_the_faces_and_answers_the_empty_two_hundred() {
        let agent = Uuid::from_u128(301);
        let uuid = Uuid::from_u128(302);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![None, None, None, None, None, None]),
            "x-mv:0000000004/old",
            &[0, 2],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let body = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><array>\
             <map><key>current_url</key><string>https://update.example/0</string></map>\
             <undef />\
             <map><key>current_url</key><string>https://update.example/2</string></map>\
             <undef /><undef /><undef /></array></map></llsd>"
        );
        let answer = media.handle(cap_call(MEDIA_CAP, agent, &body)).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.content_type, CONTENT_TYPE);
        assert!(answer.body.is_empty(), "the update's 200 carries no body");
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, format!("x-mv:0000000005/{agent}"));
        assert_eq!(
            urls,
            vec![
                Some("https://update.example/0".to_owned()),
                None,
                Some("https://update.example/2".to_owned()),
                None,
                None,
                None,
            ]
        );
    }

    /// The pin's stranger path (405–412) at the cap: an UPDATE from an agent
    /// the part's masks give no Modify skips the face that already holds an
    /// entry — `CanControlPrimMedia` asks for Modify only where one exists —
    /// while a face without one is "controllable (in this context, created)"
    /// (2583–2585), so the stranger creates it. The answer is the same 200
    /// with no body and the version still bumps, under the stranger's id.
    ///
    /// The created entry is read back through the frame's media read, not the
    /// get's reply: the completed walk's put-back (434, TB324) erased the
    /// flag the write ran, so face 1 holds an entry the reply renders
    /// `<undef />` for — the same classification a face the flags never
    /// marked takes (307–314). Face 0 keeps its entry and its input flag.
    #[tokio::test]
    async fn a_strangers_update_skips_the_stored_face_and_creates_the_null_one() {
        let owner = Uuid::from_u128(303);
        let stranger = Uuid::from_u128(304);
        let uuid = Uuid::from_u128(305);
        let frame = write_frame(write_part(
            owner,
            uuid,
            Some(vec![
                Some(face_from(&serde_json::json!({
                    "current_url": "https://stored.example/0"
                }))),
                None,
            ]),
            "x-mv:0000000006/old",
            &[0],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let body = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><array>\
             <map><key>current_url</key><string>https://stranger.example/0</string></map>\
             <map><key>current_url</key><string>https://stranger.example/1</string></map>\
             </array></map></llsd>"
        );
        let answer = media.handle(cap_call(MEDIA_CAP, stranger, &body)).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(answer.body.is_empty());
        let facts = frame
            .object_media(uuid)
            .unwrap()
            .wait()
            .await
            .unwrap()
            .expect("the frame holds the part");
        assert_eq!(facts.media_url, format!("x-mv:0000000007/{stranger}"));
        let entries = facts.entries.as_ref().expect("the stored list");
        assert_eq!(
            entries[0]
                .as_ref()
                .and_then(|face| face.current_url.as_deref()),
            Some("https://stored.example/0"),
            "the stored face holds"
        );
        assert_eq!(
            entries[1]
                .as_ref()
                .and_then(|face| face.current_url.as_deref()),
            Some("https://stranger.example/1"),
            "the null face was created"
        );
        // The input flag stands on face 0, and face 1's written flag was
        // erased by the put-back.
        assert_eq!(
            facts.flags,
            vec![true, false, false, false, false, false],
            "the walk's flag write did not survive"
        );
        // The get's reply classifies face 1 as a null face and renders it
        // `<undef />` whatever the stored entry holds.
        let (_, urls) = read_back(&media, uuid).await;
        assert_eq!(
            urls.len(),
            2,
            "the stored list's own length bounds the reply"
        );
        assert_eq!(urls[0].as_deref(), Some("https://stored.example/0"));
        assert_eq!(urls[1], None, "an unflagged face renders undef");
    }

    /// 460–541 end to end: a navigate from an agent the entry's
    /// `MediaPermission` answers for everyone answers the pin's 200 with the
    /// spaced `<undef />` its `SerializeLLSDXmlString(new OSD())` writes, and
    /// the face's URL and the version read back through the get cap.
    #[tokio::test]
    async fn a_navigate_cap_writes_the_url_and_answers_the_spaced_undef() {
        let agent = Uuid::from_u128(306);
        let uuid = Uuid::from_u128(307);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![
                Some(face_from(&serde_json::json!({
                    "current_url": "https://stored.example/a",
                    "perms_interact": 4
                }))),
                None,
                None,
                None,
                None,
                None,
            ]),
            "x-mv:0000000002/old",
            &[0],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let body = format!(
            "<llsd><map><key>current_url</key><string>https://nav.example/1</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>texture_index</key><integer>0</integer></map></llsd>"
        );
        let answer = media.handle(cap_call(NAVIGATE_CAP, agent, &body)).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.content_type, CONTENT_TYPE);
        assert_eq!(answer.body, to_xml_spaced(&Llsd::Undef));
        assert_eq!(
            std::str::from_utf8(&answer.body).unwrap(),
            "<llsd><undef /></llsd>",
            "the spaced null the pin's serializer writes"
        );
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, format!("x-mv:0000000003/{agent}"));
        assert_eq!(urls[0].as_deref(), Some("https://nav.example/1"));
        assert!(urls[1..].iter().all(Option::is_none));
    }

    /// The navigate's gate (2602–2625) at the cap: an entry whose
    /// `MediaPermission` carries no bit answering the agent — the agent is
    /// its owner, but no bit is set — takes the pin's `false` return, the bad
    /// request, and the stored URL and version stay.
    #[tokio::test]
    async fn a_navigate_the_entry_refuses_answers_the_bad_request_and_changes_nothing() {
        let agent = Uuid::from_u128(308);
        let uuid = Uuid::from_u128(309);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![
                Some(face_from(&serde_json::json!({
                    "current_url": "https://stored.example/a"
                }))),
                None,
                None,
                None,
                None,
                None,
            ]),
            "x-mv:0000000001/old",
            &[0],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let body = format!(
            "<llsd><map><key>current_url</key><string>https://nav.example/denied</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>texture_index</key><integer>0</integer></map></llsd>"
        );
        let answer = media.handle(cap_call(NAVIGATE_CAP, agent, &body)).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.handled);
        assert!(answer.body.is_empty());
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000001/old");
        assert_eq!(urls[0].as_deref(), Some("https://stored.example/a"));
    }

    /// The pin's null `FaceMedia` (369): a missing, an empty or a non-array
    /// `object_media_data` throws on `.Length` and its `catch` answers the
    /// bad request, the stored list and version untouched.
    #[tokio::test]
    async fn an_update_without_a_face_list_answers_the_bad_request() {
        let agent = Uuid::from_u128(310);
        let uuid = Uuid::from_u128(311);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![None, None, None, None, None, None]),
            "x-mv:0000000009/old",
            &[],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let missing = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid></map></llsd>"
        );
        let empty = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><array/></map></llsd>"
        );
        let not_an_array = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><string>x</string></map></llsd>"
        );
        for body in [&missing, &empty, &not_an_array] {
            let answer = media.handle(cap_call(MEDIA_CAP, agent, body)).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST);
            assert!(answer.handled);
            assert!(answer.body.is_empty());
        }
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000009/old");
        assert!(urls.iter().all(Option::is_none));
    }

    /// One URL string past `MAX_URL_BYTES` is refused before any of it is
    /// copied — the navigate's own `current_url` here, an update face's
    /// through the same charge — and the refusal reports its id under the
    /// capability's route, the stored state untouched.
    #[tokio::test]
    async fn a_navigate_url_past_the_bound_is_refused_and_reported() {
        let agent = Uuid::from_u128(312);
        let uuid = Uuid::from_u128(313);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![
                Some(face_from(&serde_json::json!({
                    "current_url": "https://stored.example/a",
                    "perms_interact": 4
                }))),
                None,
                None,
                None,
                None,
                None,
            ]),
            "x-mv:0000000001/old",
            &[0],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let long = "x".repeat(MAX_URL_BYTES + 1);
        let body = format!(
            "<llsd><map><key>current_url</key><string>{long}</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>texture_index</key><integer>0</integer></map></llsd>"
        );
        let before = ferroan_diag::metrics();
        let answer = media.handle(cap_call(NAVIGATE_CAP, agent, &body)).await;
        let after = ferroan_diag::metrics();
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.handled);
        assert!(answer.body.is_empty());
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_URL_BYTES),
            refuse_count(&before, OBJECT_MEDIA_URL_BYTES) + 1,
            "the refusal crossed the URL bound and was not reported"
        );
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000001/old");
        assert_eq!(urls[0].as_deref(), Some("https://stored.example/a"));
    }

    /// One face's whitelist past `MAX_WHITELIST_BYTES` is refused on its own
    /// id — the charge is the array's strings' total, the text the copy into
    /// a `MediaFace` would spend — and the stored list and version stay.
    #[tokio::test]
    async fn an_update_whitelist_past_the_bound_is_refused_and_reported() {
        let agent = Uuid::from_u128(314);
        let uuid = Uuid::from_u128(315);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![None, None, None, None, None, None]),
            "x-mv:0000000001/old",
            &[],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        // Seventy strings of 1 KiB: 71 680 bytes past the 65 536 bound, while
        // the face's own URL stays under its bound and the total stays under
        // the update's, so only the whitelist id can fire.
        let entry = "w".repeat(1024);
        let list: String = (0..70)
            .map(|_| format!("<string>{entry}</string>"))
            .collect();
        let body = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><array>\
             <map><key>current_url</key><string>https://update.example/0</string>\
             <key>whitelist</key><array>{list}</array></map>\
             </array></map></llsd>"
        );
        let before = ferroan_diag::metrics();
        let answer = media.handle(cap_call(MEDIA_CAP, agent, &body)).await;
        let after = ferroan_diag::metrics();
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.handled);
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_WHITELIST_BYTES),
            refuse_count(&before, OBJECT_MEDIA_WHITELIST_BYTES) + 1,
            "the refusal crossed the whitelist bound and was not reported"
        );
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000001/old");
        assert!(urls.iter().all(Option::is_none));
    }

    /// One face's whitelist entry count: an empty entry's string is empty,
    /// so the text charge sees nothing in it, and the count is all that
    /// bounds the vector the copy into a `MediaFace` spends — the same gap
    /// `region.object-media-update-faces` closes for the cleared faces.
    /// 1025 empty strings charge zero bytes against the whitelist's and the
    /// update's bounds alike, inside the cap layer's 8 MiB, and only this id
    /// can fire; the refusal leaves the stored list and version untouched.
    /// The six-face list matches the stored one's length, so the only reason
    /// for the bad request is the bound and not the write's own gate.
    #[tokio::test]
    async fn an_update_whitelist_past_the_entry_count_is_refused_and_reported() {
        let agent = Uuid::from_u128(320);
        let uuid = Uuid::from_u128(321);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![None, None, None, None, None, None]),
            "x-mv:0000000001/old",
            &[],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        // 1025 empty strings: 19 475 bytes of body and zero charged bytes —
        // the face's own URL stays under its bound and the total under the
        // update's, so only the entry count can fire.
        let list = "<string></string>".repeat(1025);
        let body = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><array>\
             <map><key>current_url</key><string>https://update.example/0</string>\
             <key>whitelist</key><array>{list}</array></map>\
             <undef /><undef /><undef /><undef /><undef /></array></map></llsd>"
        );
        let before = ferroan_diag::metrics();
        let answer = media.handle(cap_call(MEDIA_CAP, agent, &body)).await;
        let after = ferroan_diag::metrics();
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.handled);
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_WHITELIST_ENTRIES),
            refuse_count(&before, OBJECT_MEDIA_WHITELIST_ENTRIES) + 1,
            "the refusal crossed the entry-count bound and was not reported"
        );
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000001/old");
        assert!(urls.iter().all(Option::is_none));
    }

    /// The boundary the count sets from the other side: 1024 empty entries
    /// pass it — the write applies, stores the list and reads every entry
    /// back through the frame's own media read — and no id fires. A thousand
    /// entries per face is far past the handful of domains a real whitelist
    /// carries; the bound's job is the copy's vector and the navigate's
    /// walk, not the whitelist's usefulness.
    #[tokio::test]
    async fn an_update_whitelist_at_the_entry_count_is_stored_and_read_back() {
        let agent = Uuid::from_u128(322);
        let uuid = Uuid::from_u128(323);
        // Face 0 carries the texture's MediaFlags from the start, the way
        // the write test's part does: the completed walk's put-back restores
        // the pre-loop texture, so a face the seed never flagged would read
        // null in the get and the compare would test the nulling, not the
        // stored list.
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![None, None, None, None, None, None]),
            "x-mv:0000000001/old",
            &[0],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let list = "<string></string>".repeat(1024);
        let body = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><array>\
             <map><key>current_url</key><string>https://update.example/0</string>\
             <key>whitelist</key><array>{list}</array></map>\
             <undef /><undef /><undef /><undef /><undef /></array></map></llsd>"
        );
        let answer = media.handle(cap_call(MEDIA_CAP, agent, &body)).await;
        // The status alone is the boundary's proof: a bound one entry lower,
        // or a `>=` where the bound is `>`, answers the bad request instead,
        // and the refusal id's readout is the refusal test's — the two tests
        // share the id, so a counter delta between them would race under
        // the suite's parallel threads.
        assert_eq!(answer.status, StatusCode::OK);
        assert!(answer.handled);
        // The write applied: the version bumped with the agent's id and the
        // face's URL stands — the get answers the stored list.
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, format!("x-mv:0000000002/{agent}"));
        assert_eq!(urls[0].as_deref(), Some("https://update.example/0"));
        // And every entry came back through the frame's own media read: the
        // stored list carries the whole count, not a truncated copy.
        let facts = frame
            .object_media(uuid)
            .unwrap()
            .wait()
            .await
            .unwrap()
            .expect("the frame holds the part");
        let entries = facts.entries.expect("the stored list");
        assert_eq!(
            entries
                .first()
                .and_then(|entry| entry.as_ref())
                .and_then(|face| face.whitelist.as_ref())
                .map(Vec::len),
            Some(1024),
            "the stored whitelist did not carry every entry back"
        );
    }

    /// The update's face count: a list of cleared entries carries no text
    /// for the charge above, so its length is all that bounds the vector the
    /// copy would spend. Ten `<undef />` entries are the pin's own
    /// too-many-faces refusal — the side count never passes nine — and they
    /// report the count id; nine entries against the six-sided part stay
    /// under the bound and answer the pin's bad request from the write
    /// itself, with no id, because the bound is the side count's ceiling and
    /// not the part's.
    #[tokio::test]
    async fn an_update_past_the_face_count_is_refused_and_reported() {
        let agent = Uuid::from_u128(326);
        let uuid = Uuid::from_u128(327);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![None, None, None, None, None, None]),
            "x-mv:0000000001/old",
            &[],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let body = |faces: usize| {
            let entries = vec!["<undef />"; faces].concat();
            format!(
                "<llsd><map><key>verb</key><string>UPDATE</string>\
                 <key>object_id</key><uuid>{uuid}</uuid>\
                 <key>object_media_data</key><array>{entries}</array></map></llsd>"
            )
        };
        let before = ferroan_diag::metrics();
        let answer = media.handle(cap_call(MEDIA_CAP, agent, &body(10))).await;
        let after = ferroan_diag::metrics();
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.handled);
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_UPDATE_FACES),
            refuse_count(&before, OBJECT_MEDIA_UPDATE_FACES) + 1,
            "the refusal crossed the count bound and was not reported"
        );
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000001/old");
        assert!(urls.iter().all(Option::is_none));

        let before = ferroan_diag::metrics();
        let answer = media.handle(cap_call(MEDIA_CAP, agent, &body(9))).await;
        let after = ferroan_diag::metrics();
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.handled);
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_UPDATE_FACES),
            refuse_count(&before, OBJECT_MEDIA_UPDATE_FACES),
            "nine faces are under the count bound; the write's own gate answers them"
        );
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000001/old");
        assert!(urls.iter().all(Option::is_none));
    }

    /// The update's total text charge: a face list whose URLs each fit the
    /// URL bound but together pass `MAX_UPDATE_BYTES` — 150 faces at just
    /// under 15 KiB each — is refused on its own id, and the stored list and
    /// version stay. The body stays inside the cap layer's 8 MiB `region.cap-body-bytes`.
    #[tokio::test]
    async fn an_update_past_the_total_bound_is_refused_and_reported() {
        let agent = Uuid::from_u128(316);
        let uuid = Uuid::from_u128(317);
        let frame = write_frame(write_part(
            agent,
            uuid,
            Some(vec![None, None, None, None, None, None]),
            "x-mv:0000000001/old",
            &[],
        ));
        let media = Arc::new(ObjectMedia::new());
        media.bind_scene(Arc::clone(&frame));
        let url = "u".repeat(MAX_URL_BYTES - 1024);
        let faces: Vec<String> = (0..150)
            .map(|_| format!("<map><key>current_url</key><string>{url}</string></map>"))
            .collect();
        let body = format!(
            "<llsd><map><key>verb</key><string>UPDATE</string>\
             <key>object_id</key><uuid>{uuid}</uuid>\
             <key>object_media_data</key><array>{}</array></map></llsd>",
            faces.concat()
        );
        assert!(
            body.len() < 8 * 1024 * 1024,
            "the body must stay inside the cap layer's own bound"
        );
        let before = ferroan_diag::metrics();
        let answer = media.handle(cap_call(MEDIA_CAP, agent, &body)).await;
        let after = ferroan_diag::metrics();
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.handled);
        assert_eq!(
            refuse_count(&after, OBJECT_MEDIA_UPDATE_BYTES),
            refuse_count(&before, OBJECT_MEDIA_UPDATE_BYTES) + 1,
            "the refusal crossed the total bound and was not reported"
        );
        let (version, urls) = read_back(&media, uuid).await;
        assert_eq!(version, "x-mv:0000000001/old");
        assert!(urls.iter().all(Option::is_none));
    }

    /// The stored list a part copy carries, read from the recording's `copy`
    /// row. `SceneObjectPart.Copy` shares the source's list, which is why the
    /// pin rewrites every entry through OSD in `OnSceneObjectPartCopy`
    /// (120–138): the copy holds the same entries as distinct objects, a null
    /// entry stays null, and editing the copy leaves the source's first URL
    /// where the recording left it. The first half of this test reads those
    /// four claims out of the recording, so a change in what the pin does is
    /// red here rather than in a Rust type.
    ///
    /// The second half is the invariant the porting note rests on, not a test
    /// of Ferroan's duplicate path, and it does not claim to be one.
    /// `link.rs`'s `copy_part` is private, its first statement is
    /// `let mut dupe = part.clone();` (919) and it never touches `shape`;
    /// `MediaFace` owns its strings, so a memberwise clone is deep and the
    /// assertion fails if the type ever gains a shared field. What it cannot
    /// show is that the frame's duplicate path reaches `copy_part`, because
    /// `TerrainFrame`'s public surface from another crate cannot read the
    /// runtime layer back. That path is driven in `ferroan-scene`, whose own
    /// test module can see it:
    /// `a_duplicate_answers_the_media_get_through_the_runtime_layer`.
    #[test]
    fn a_part_copy_carries_its_own_media_entries() {
        let row = &cases()["copy"];
        assert_eq!(row["label"].as_str().unwrap(), "part-copy");
        assert!(!row["copy_media_null"].as_bool().unwrap());
        assert!(row["entries_distinct_objects"].as_bool().unwrap());
        let recorded = |key: &str| -> Vec<Option<MediaFace>> {
            row[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    // The pin's null entry, read as the null it is: the
                    // reader never stores one, a media write does.
                    if item.is_null() {
                        None
                    } else {
                        Some(face_from(item))
                    }
                })
                .collect()
        };
        // The pin keeps a null entry null through the copy, and both recorded
        // lists carry it as JSON null.
        assert!(row["source_faces"].as_array().unwrap()[1].is_null());
        assert!(row["copy_faces"].as_array().unwrap()[1].is_null());
        let source = recorded("source_faces");
        assert_eq!(source.len(), 3);
        assert_eq!(source, recorded("copy_faces"));

        let mut part = blank_part();
        part.shape.media_entries = Some(source.clone());
        let mut dupe = part.clone();
        assert_eq!(dupe.shape.media_entries.as_ref().unwrap(), &source);
        dupe.shape.media_entries.as_mut().unwrap()[0]
            .as_mut()
            .unwrap()
            .current_url = Some("https://edited.example/".to_owned());
        assert_eq!(
            part.shape.media_entries.as_ref().unwrap()[0]
                .as_ref()
                .unwrap()
                .current_url
                .as_deref(),
            Some(row["source_url_after_copy_edit"].as_str().unwrap())
        );
    }

    fn part_from(row: &Value) -> ferroan_scene::ObjectPart {
        let mut part = blank_part();
        // The UUID the scene holds the part under, not the UUID the recorded
        // request names: in the absent case the two differ, and the frame must
        // hold the part the pin held while the request asks for one it did not.
        part.uuid = row["part"].as_str().unwrap().parse().unwrap();
        part.media_url = row["url"].as_str().unwrap().to_owned();
        part.shape.media_entries = row["input_entries"].as_array().map(|items| {
            items
                .iter()
                .map(|item| {
                    if item.is_null() {
                        None
                    } else {
                        Some(face_from(item))
                    }
                })
                .collect()
        });
        let mut textures = TextureEntry::new(Uuid::nil());
        for (face, flagged) in row["media_flags_read_back"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            if flagged.as_bool().unwrap() {
                textures
                    .apply_face(
                        face,
                        &TextureFaceSet {
                            media_flags: Some(true),
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
        }
        part.shape.texture = textures.to_bytes();
        part
    }

    /// What `StoredScene::media_facts` returns for a recorded row, built from
    /// the same fields the replay builds its part from.
    fn facts_from(row: &Value) -> MediaFacts {
        MediaFacts {
            sides: row["sides"].as_i64().unwrap() as i32,
            entries: row["input_entries"].as_array().map(|items| {
                items
                    .iter()
                    .map(|item| {
                        if item.is_null() {
                            None
                        } else {
                            Some(face_from(item))
                        }
                    })
                    .collect()
            }),
            flags: row["media_flags_read_back"]
                .as_array()
                .unwrap()
                .iter()
                .map(|face| face.as_bool().unwrap())
                .collect(),
            media_url: row["url"].as_str().unwrap().to_owned(),
        }
    }

    fn face_from(value: &Value) -> MediaFace {
        MediaFace {
            alt_image_enable: flag(value, "alt_image_enable"),
            auto_loop: flag(value, "auto_loop"),
            auto_play: flag(value, "auto_play"),
            auto_scale: flag(value, "auto_scale"),
            auto_zoom: flag(value, "auto_zoom"),
            controls: number(value, "controls"),
            current_url: text(value, "current_url"),
            first_click_interact: flag(value, "first_click_interact"),
            height_pixels: number(value, "height_pixels"),
            home_url: text(value, "home_url"),
            perms_control: number(value, "perms_control"),
            perms_interact: number(value, "perms_interact"),
            whitelist: value
                .get("whitelist")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|item| item.as_str().unwrap().to_owned())
                        .collect()
                }),
            whitelist_enable: flag(value, "whitelist_enable"),
            width_pixels: number(value, "width_pixels"),
        }
    }

    // `get`, not `index`: a recorded field can be JSON null — the pin's
    // `Describe` writes a null `CurrentURL` or `HomeURL` as null — and every
    // one of them reads as the default. A null *entry* never reaches these:
    // `facts_from` and `part_from` read it as the pin's null it is.
    fn flag(value: &Value, key: &str) -> bool {
        value.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    fn number(value: &Value, key: &str) -> i32 {
        match value.get(key).and_then(Value::as_i64) {
            Some(number) => i32::try_from(number).unwrap_or(i32::MAX),
            None => 0,
        }
    }

    fn text(value: &Value, key: &str) -> Option<String> {
        value.get(key).and_then(Value::as_str).map(str::to_owned)
    }

    /// The `refuse` counter `ferroan_diag` keeps for one limit id, read from
    /// the same metrics text the region's status serves. The id is this
    /// module's alone, so a delta over it is sound while the crate's other
    /// tests raise ids of their own.
    fn refuse_count(snapshot: &str, limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
        snapshot
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }
}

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
// Source/OpenSim.Region.ClientStack.LindenCaps/ExperienceModule.cs at
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a has no licence header.
// LICENSE.txt at that revision says OpenSimulator-originated code is BSD
// (Copyright (c) Contributors, http://opensimulator.org/, the notice above)
// and new Tranquillity files are MPL-2.0:
//
// Copyright (c) 2025 Utopia Skye LLC
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// The file's history in Tranquillity starts in 2023, so which of the two
// applies is not certain. This port keeps both. Both allow the port to
// form part of Ferroan's MIT-licensed work.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.ClientStack.LindenCaps/ExperienceModule.cs
//     (`Initialise` 45–64, the `[Experience] Enabled` gate at 47–61,
//      `AddRegion`/`RemoveRegion`/`RegionLoaded` 68–111, `OnNewClient`
//      113–116, `RegisterCaps` 131–165, `HandleExperiencePreferences`
//      169–188 and `HandleGetExperiencePreferences` 213–238 for Q644,
//      `GetExperiencePermission` 355–365 and `SetExperiencePermissions`
//      367–387 for Q644, `GetAllowedExperiences` 406–421,
//      `GetBlockedExperiences` 423–438, `GetAgentExperiences` 440–443,
//      `GetExperienceInfo` 445–459, `FindExperiencesByName` 504–507,
//      `GetGroupExperiences` 509–512, `GetAdminExperiences` 524–550,
//      `GetConributorExperiences` 552–578, `IsExperienceAdmin` 580–604,
//      `IsExperienceContributor` 606–630, the three `GetEstate*Experiences`
//      632–645, `FindExperienceByNameGetHandler` 771–861,
//      `ExperienceQueryGetHandler` 871–907, `GroupExperiencesGetHandler`
//      909–948, `IsExperienceContributorGetHandler` 1135–1171,
//      `IsExperienceAdminGetHandler` 1173–1207,
//      `RegionExperiencesGetHandler` 1209–1284,
//      `GetExperienceInfoGetHandler` 1286–1349,
//      `GetCreatorExperiencesGetHandler` 1351–1396,
//      `GetAdminExperiencesGetHandler` 1398–1443 and
//      `GetExperiencesGetHandler` 1448–1510)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The write half of `RegisterCaps` is not this file: `AgentExperiences` POST,
// `UpdateExperience`, `GetMetadata` and `ExperiencePreferences` PUT/DELETE
// are P5.51c (Q669). `ExperiencePreferences` GET with the permission cache is
// P5.52 (Q644), which this file carries: the cache itself rides
// [`ExperienceClient`](crate::experience::ExperienceClient), whose
// `fill_permissions`, `permission`, `allowed_experiences`,
// `blocked_experiences` and `set_permissions` port `OnNewClient` 113–116,
// `GetExperiencePermission` 355–365, the two list reads 406–438 and
// `SetExperiencePermissions`' service-and-cache half 367–387 — the `!allow`
// script branch at 377–384 is P5.52a (Q721). The key-value calls are
// P5.53 (Q642). The estate lists `RegionExperiences` reads are stored by
// P5.16d (Q720) and read back by P5.54 (Q722); until then this answers the
// empty estate.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The experience read capabilities: the ten GET handlers
//! `ExperienceModule.RegisterCaps` 131–165 registers when the module is on,
//! each answered from the region's experience connector
//! ([`ExperienceClient`](crate::experience::ExperienceClient), Q641) and the
//! groups client, shaped to the LLSD the pinned handlers write — and, since
//! Q644, the `ExperiencePreferences` cap's GET
//! (`HandleGetExperiencePreferences` 213–238), answered from the connect-time
//! permission cache the module methods read.
//!
//! The gate is `ExperienceModule.Initialise` 47–61: the `[Experience]`
//! section must exist and its `Enabled` key read as the string `true`
//! (`GetString("Enabled", "false") == "true"`, 51 — a case-sensitive compare,
//! so `True` and `1` leave the module off, as
//! [the plan](../../../docs/plans/PHASE5-REGION-FEATURES.md) section 2 records).
//! With it off no cap is granted; with it on the ten read names are
//! [`grant`](self::grant)ed and answered here.
//!
//! The pin registers these caps from `RegionLoaded` 93–111, which returns
//! before subscribing `OnRegisterCaps` when no `IExperienceService` is
//! registered, so at the pin a region with `[Experience] Enabled = true` but
//! no connector registers nothing. Ferroan grants on `Enabled` alone — the
//! row's gate — and a handler whose connector is off answers
//! [`CapAnswer::miss`], the 404 a request to an unregistered cap path takes;
//! [docs/found/Q643.md](../../../docs/found/Q643.md) records the seed's extra
//! names in that misconfiguration.
//!
//! The agent's permission cache is this module's (P5.52, Q644): the pin fills
//! it at connect (`OnNewClient` 113–116) and reads it from `GetExperiences`
//! and `ExperiencePreferences` GET. Ferroan carries it on
//! [`ExperienceClient`](crate::experience::ExperienceClient) — the handle the
//! caps chain and the login path share — filled by the region's login path
//! where the pin's `TriggerOnNewClient` runs, and read here through
//! [`ExperienceCaps::allowed_experiences`] and
//! [`ExperienceCaps::blocked_experiences`]; Q643's staleness difference
//! (deviation 2 in [docs/found/Q643.md](../../../docs/found/Q643.md)) is
//! closed. The estate's experience lists are not available to this crate yet
//! (`RegionInfo.EstateSettings`; P5.16d, Q720, stores them and P5.54, Q722,
//! reads them, so `RegionExperiences` answers the empty estate). The group
//! powers `GetAdminExperiences`, `GetCreatorExperiences` and the two
//! `IsExperience*` reads take from `presence.ControllingClient`
//! come from [`GroupsClient::memberships`], the same groups-service rows the
//! pin's module caches at connect.
//!
//! Every reply is the pinned handler's bytes, built by the same `string.Format`
//! pieces the pin's handler uses, and the byte-exact comparison is
//! [tools/experience-caps-oracle](../../../tools/experience-caps-oracle/README.md):
//! `cargo xtask experience caps-generate` writes
//! [`fixtures/experience/caps.json`](../../../fixtures/experience/README.md) —
//! 9 gate rows and 55 handler rows, and both halves of each the pin's own — and
//! `cargo xtask experience caps-verify` requires the same document, so a pin
//! move moves the fixture instead of passing quietly.
//! `every_recorded_cap_answers_the_pinned_bytes`, at the foot of this file,
//! replays all 55 handler rows through the real path and compares the status,
//! the content type, the whole body and its digest with the forms the client
//! posted. Four rows sit on that test's `NOT_REPRODUCED` table and each names
//! the deviation it stands for in `docs/found/Q643.md` — the fifth, `permissions
//! agent never seen`, came off the table with Q644's cache, which answers it the
//! pin's own bytes; the deterministic core — the gate, the grant, the query
//! parsing, the union, the escaping, the map's format and the bounds — has its
//! own tests beside it. A rule the pin's own
//! runtime carries is not transcribed here where the repository already has one:
//! `FindExperienceByName`'s `int.TryParse` is `ferroan_services::parse_i32`'s
//! strip — U+0009–U+000D and U+0020, and a trailing NUL — and not `str::trim()`,
//! which takes the whole Unicode whitespace set and refuses that NUL.
//!
//! Q644's capture is the second document of the same oracle:
//! `cargo xtask experience preferences-generate|preferences-verify` writes and
//! requires [`fixtures/experience/preferences.json`](../../../fixtures/experience/README.md)
//! — the permission cache's fill, the three answers `GetExperiencePermission`
//! gives, `SetExperiencePermissions`' writes and the `ExperiencePreferences`
//! GET's bytes, both halves the pin's — replayed by
//! `every_recorded_preference_step_answers_the_pinned_values`.

use std::sync::Arc;

use axum::http::StatusCode;
use ferroan_client::{CapAnswer, CapExchange, CapGrantSet, CapService, CapTarget};
use ferroan_config::Config;
use ferroan_diag::{self, EXPERIENCE_LLSD, HTTP_FIELDS, HTTP_QUERY_BYTES, Kind};
use ferroan_services::experience::{ExperienceInfo, ExperiencePermission};
use ferroan_services::parse_i32;
use uuid::Uuid;

use crate::experience::{ExperienceClient, ExperienceClientError, omv_parse_id, omv_try_parse_id};
use crate::groups::GroupsClient;
use crate::lsl_http::html_encode;

/// `[Experience]`, the section `ExperienceModule.Initialise` reads (47).
const SECTION: &str = "Experience";
/// The key `Initialise` reads inside it (51).
const ENABLED_KEY: &str = "Enabled";

/// The ten read capability names `RegisterCaps` 131–165 registers, in the
/// order it registers them. The write names — `AgentExperiences` (GET and POST
/// on one URL, 141–145), `UpdateExperience` (150), `GetMetadata` (151) and
/// `ExperiencePreferences` (161–165) — belong to Q669 and Q644.
pub const GET_EXPERIENCES: &str = "GetExperiences";
pub const GET_ADMIN_EXPERIENCES: &str = "GetAdminExperiences";
pub const GET_CREATOR_EXPERIENCES: &str = "GetCreatorExperiences";
pub const GET_EXPERIENCE_INFO: &str = "GetExperienceInfo";
pub const IS_EXPERIENCE_ADMIN: &str = "IsExperienceAdmin";
pub const IS_EXPERIENCE_CONTRIBUTOR: &str = "IsExperienceContributor";
pub const REGION_EXPERIENCES: &str = "RegionExperiences";
pub const GROUP_EXPERIENCES: &str = "GroupExperiences";
pub const FIND_EXPERIENCE_BY_NAME: &str = "FindExperienceByName";
pub const EXPERIENCE_QUERY: &str = "ExperienceQuery";
/// `ExperiencePreferences`, registered last by `RegisterCaps` 161–165 through
/// `RegisterSimpleHandler`: one URL for GET, PUT and DELETE, dispatched inside
/// the handler (169–188). Q644 ports the GET and the permission cache behind
/// it; the PUT and DELETE — storing allow and forgetting — are P5.51c (Q669)
/// and answer the miss until that row lands.
pub const EXPERIENCE_PREFERENCES: &str = "ExperiencePreferences";

/// The read names, in registration order.
const READ_CAPS: &[&str] = &[
    GET_EXPERIENCES,
    GET_ADMIN_EXPERIENCES,
    GET_CREATOR_EXPERIENCES,
    GET_EXPERIENCE_INFO,
    IS_EXPERIENCE_ADMIN,
    IS_EXPERIENCE_CONTRIBUTOR,
    REGION_EXPERIENCES,
    GROUP_EXPERIENCES,
    FIND_EXPERIENCE_BY_NAME,
    EXPERIENCE_QUERY,
];

/// `OpenMetaverse.GroupPowers.ExperienceAdmin`, bit 49: the power a group must
/// carry for its experiences to join `GetAdminExperiences` and for
/// `IsExperienceAdmin` to answer true. Measured out of the pin's
/// `UtopiaSkye.OpenMetaverse` 1.2.9 assembly (`.scratch/enumprobe`, the same
/// dump [docs/found/Q33d.md](../../../docs/found/Q33d.md) records): 52 names,
/// `None` at 0 and 51 powers of two running 1 through 51, this one at
/// 562949953421312.
const EXPERIENCE_ADMIN: u64 = 1 << 49;
/// `OpenMetaverse.GroupPowers.ExperienceCreator`, bit 50 (1125899906842624),
/// the same dump's name for `GetCreatorExperiences` and
/// `IsExperienceContributor`.
const EXPERIENCE_CREATOR: u64 = 1 << 50;

/// One reply. The pin's handlers cap nothing they write — `FindExperienceByName`
/// pages over every match the service returns and `GetExperienceInfo` writes one
/// map per requested id — so the body is bounded here as the inventory fetch
/// (`inventory.fetch-llsd`) and the media get (`region.object-media-llsd`) bound
/// theirs, and refused past it under this id. The service reply the body is
/// built from is already inside the connector's 1 MiB
/// (`http.response-bytes`); the markup each experience adds is what this covers.
/// The three loops whose body grows with what a request or the service names
/// charge this bound as the body grows ([`charge_body`]), so none builds a body
/// past it before [`llsd_reply`] looks at its length; the final check stays as
/// the backstop for everything the loops do not grow.
const MAX_LLSD: usize = 2 * 1024 * 1024;
/// The raw query string, as `ferroan_http` bounds a service query. The pin's
/// `HttpUtility.ParseQueryString` caps nothing, so a longer query is refused
/// here and reported under `http.query-bytes`.
const MAX_QUERY_BYTES: usize = 1024 * 1024;
/// The query terms, as `ferroan_http` caps a service form's fields.
const MAX_QUERY_FIELDS: usize = 4096;
/// The content type the pin's HTTP layer writes when a handler sets none. The
/// read handlers return their bytes from `ProcessRequest` and touch neither
/// `StatusCode` nor `ContentType`, so the reply carries the layer's default —
/// `OSHttpServer/HttpResponse.cs` `DefaultContentType`, the value
/// `crates/ferroan-region/src/object_media.rs` reads from the same assembly.
const CONTENT_TYPE: &str = "text/html;charset=UTF-8";

/// `ExperienceModule.Initialise` 47–61: on when the `[Experience]` section
/// exists and its `Enabled` key is the string `true`. Nini strips a value's
/// surrounding quotes, so `"true"` reads on, but the compare is exact: a value
/// carrying whitespace inside its quotes, and `True`, `TRUE` and `1`, all read
/// off, as `config.GetString("Enabled", "false") == "true"` answers them off at
/// the pin. A section without the key, and no section at all, read off.
pub fn enabled(config: &Config) -> bool {
    config.get(SECTION, ENABLED_KEY) == Some("true")
}

/// Grant the ten read names `RegisterCaps` 131–165 registers when the module is
/// on, and — since Q644 — `ExperiencePreferences`, which `RegisterCaps`
/// 161–165 registers last through `RegisterSimpleHandler`. Each becomes a
/// random path per agent, as `RegisterHandler` builds
/// `"/caps/{UUID.Random()}"` does. `Initialise` reads `Enabled` with
/// `GetString` and a string compare, which throws nothing, so this returns no
/// error the way the media grant's Nini `GetBoolean` throw does.
pub fn grant(grants: &mut CapGrantSet, config: &Config) {
    if !enabled(config) {
        return;
    }
    for name in READ_CAPS {
        grants.grant(*name, CapTarget::Local);
    }
    grants.grant(EXPERIENCE_PREFERENCES, CapTarget::Local);
}

/// The read capabilities for one region. The connector and the groups client
/// are the two sources the handlers read; both are the config's, cloned in.
#[derive(Clone)]
pub struct ExperienceCaps {
    experience: ExperienceClient,
    groups: GroupsClient,
}

impl ExperienceCaps {
    pub fn new(experience: ExperienceClient, groups: GroupsClient) -> Self {
        Self { experience, groups }
    }

    /// The capability handler for the region's caps chain.
    pub fn service(self: &Arc<Self>) -> CapService {
        let this = Arc::clone(self);
        Arc::new(move |exchange| {
            let this = Arc::clone(&this);
            Box::pin(async move { this.handle(exchange).await })
        })
    }

    /// One read cap's answer. The ten names are GET handlers at the pin
    /// (`base("GET", path)`), so another method reaches no handler and takes
    /// the 404; an unknown name is not granted and misses the same way.
    /// `ExperiencePreferences` is the one name that is not: `RegisterCaps`
    /// 161–165 registers it through `RegisterSimpleHandler`, whose dispatch
    /// (169–188) reads the method itself, so it is dispatched before the
    /// GET-only rule below.
    async fn handle(&self, exchange: CapExchange) -> CapAnswer {
        if exchange.name == EXPERIENCE_PREFERENCES {
            return self.experience_preferences(&exchange);
        }
        if exchange.method != "GET" {
            return CapAnswer::miss();
        }
        match exchange.name.as_str() {
            GET_EXPERIENCES => self.get_experiences(&exchange),
            GET_ADMIN_EXPERIENCES => self.admin_experiences(&exchange).await,
            GET_CREATOR_EXPERIENCES => self.creator_experiences(&exchange).await,
            GET_EXPERIENCE_INFO => self.experience_info(&exchange).await,
            IS_EXPERIENCE_ADMIN => self.is_experience_admin(&exchange).await,
            IS_EXPERIENCE_CONTRIBUTOR => self.is_experience_contributor(&exchange).await,
            REGION_EXPERIENCES => self.region_experiences(),
            GROUP_EXPERIENCES => self.group_experiences(&exchange).await,
            FIND_EXPERIENCE_BY_NAME => self.find_by_name(&exchange).await,
            EXPERIENCE_QUERY => self.experience_query(&exchange),
            _ => CapAnswer::miss(),
        }
    }

    /// `GetExperiencesGetHandler` 1467–1509 over `GetAllowedExperiences`
    /// 406–421 and `GetBlockedExperiences` 423–438: the agent's blocked and
    /// allowed experiences, read from the connect-time permission cache
    /// (Q644) — the `true` rows in entry order under `experiences`, the
    /// `false` rows in entry order under `blocked`, each an array or
    /// `<undef />`. An agent the cache never saw answers the two empty lists
    /// the pin answers for one (420, 437), whatever the service holds; a
    /// connector the region never opened answers the miss a request to an
    /// unregistered cap path takes, as deviation 1 in
    /// [docs/found/Q643.md](../../../docs/found/Q643.md) records.
    fn get_experiences(&self, exchange: &CapExchange) -> CapAnswer {
        if !self.experience.enabled() {
            return CapAnswer::miss();
        }
        let allowed = self.allowed_experiences(exchange.agent_id);
        let blocked = self.blocked_experiences(exchange.agent_id);
        let mut body = String::from("<llsd><map><key>blocked</key>");
        body.push_str(&uuid_array_or_undef(&blocked));
        body.push_str("<key>experiences</key>");
        body.push_str(&uuid_array_or_undef(&allowed));
        body.push_str("</map></llsd>");
        llsd_reply(GET_EXPERIENCES, body)
    }

    /// `GetExperiencePermission` 355–365: `Allowed` or `Blocked` for the
    /// experience the agent's cache entry holds, `None` for an experience the
    /// entry does not hold and for an agent the cache never saw. The compiled
    /// call side (P4.S5) and the `ExperiencePreferences` GET read this same
    /// answer, which is what the row's "the same agent and experience" asks
    /// for.
    pub fn get_experience_permission(&self, agent: Uuid, experience: Uuid) -> ExperiencePermission {
        self.experience.permission(agent, experience)
    }

    /// `SetExperiencePermissions` 367–387, the service-and-cache half: the
    /// write goes to the service first and the cache takes the new value only
    /// when the service answered `updated`, creating the agent's entry when it
    /// has none. The `!allow` script branch at 377–384 is P5.52a (Q721). The
    /// cap that calls this is the `ExperiencePreferences` PUT, Q669's.
    pub async fn set_experience_permissions(
        &self,
        agent: Uuid,
        experience: Uuid,
        allow: bool,
    ) -> Result<bool, ExperienceClientError> {
        self.experience
            .set_permissions(agent, experience, allow)
            .await
    }

    /// `GetAllowedExperiences` 406–421: the `true` rows of the agent's cache
    /// entry, in entry order; the empty list for an agent the cache never saw.
    pub fn allowed_experiences(&self, agent: Uuid) -> Vec<Uuid> {
        self.experience.allowed_experiences(agent)
    }

    /// `GetBlockedExperiences` 423–438: the `false` rows, in entry order; the
    /// empty list for an agent the cache never saw.
    pub fn blocked_experiences(&self, agent: Uuid) -> Vec<Uuid> {
        self.experience.blocked_experiences(agent)
    }

    /// `HandleExperiencePreferences` 169–188: the method dispatch the
    /// `RegisterSimpleHandler` delegate runs. GET answers the agent's
    /// permission for the experience the query names; the PUT and DELETE —
    /// Q669's, storing allow and forgetting — answer the miss a request to an
    /// unregistered cap path takes until that row lands; every other method
    /// takes the 405 the dispatch default sets (182–186), with no body.
    fn experience_preferences(&self, exchange: &CapExchange) -> CapAnswer {
        match exchange.method.as_str() {
            "GET" => self.get_experience_preferences(exchange),
            "PUT" | "DELETE" => CapAnswer::miss(),
            _ => method_not_allowed(),
        }
    }

    /// `HandleGetExperiencePreferences` 213–238. The handler reads the
    /// experience id out of the URL itself: it splits `request.Url.ToString()`
    /// on `request.UriPath` and takes what follows as the id text (217–223),
    /// so the id is the whole raw query string, not a `key=value` term. The
    /// split answers two parts exactly when the path occurs once in the URL;
    /// a query that carries the path again makes it three and the handler
    /// writes nothing, answering the empty 200 at 234–237. The id then goes
    /// through the static `UUID.Parse` (223) — the looser rule
    /// [`omv_parse_id`] carries — which throws on a malformed value, and
    /// `SimpleStreamHandler.Handle`'s own catch turns the throw into the 500
    /// with no body the wire carries. The answer is the cache's
    /// ([`get_experience_permission`](Self::get_experience_permission)): an
    /// `<array>` holding the parsed id's `<uuid>` under `blocked` or
    /// `experiences` for `Blocked` or `Allowed`, and `<undef />` inside the
    /// array for `None` (227–231). The id written is the parsed one, so a
    /// compact spelling comes back dashed.
    ///
    /// A connector the region never opened answers the miss the pin's
    /// unregistered path takes, as [`get_experiences`] does (deviation 1);
    /// the cache behind this handler is only ever filled through one.
    fn get_experience_preferences(&self, exchange: &CapExchange) -> CapAnswer {
        if !self.experience.enabled() {
            return CapAnswer::miss();
        }
        if exchange.query.contains(&exchange.path) {
            // The pin's `Split` answers three parts, the `if` at 219 is
            // false and the handler writes nothing: the empty 200.
            return llsd_reply(EXPERIENCE_PREFERENCES, String::new());
        }
        let Some(experience_id) = omv_parse_id(&exchange.query) else {
            // `UUID.Parse` throws on the text; the registered handler's
            // catch answers the 500 with no body.
            return server_error();
        };
        let permission = self.get_experience_permission(exchange.agent_id, experience_id);
        let blocked = if permission == ExperiencePermission::Blocked {
            format!("<uuid>{experience_id}</uuid>")
        } else {
            "<undef />".to_owned()
        };
        let allowed = if permission == ExperiencePermission::Allowed {
            format!("<uuid>{experience_id}</uuid>")
        } else {
            "<undef />".to_owned()
        };
        let body = format!(
            "<llsd><map><key>blocked</key><array>{blocked}</array>\
             <key>experiences</key><array>{allowed}</array></map></llsd>"
        );
        llsd_reply(EXPERIENCE_PREFERENCES, body)
    }

    /// `GetAdminExperiencesGetHandler` 1417–1442 over
    /// `GetAdminExperiences` 524–550: the experiences the agent owns, joined
    /// with those of every group whose powers carry `ExperienceAdmin`.
    async fn admin_experiences(&self, exchange: &CapExchange) -> CapAnswer {
        match self
            .owned_plus_group_powers(exchange.agent_id, EXPERIENCE_ADMIN)
            .await
        {
            Ok(ids) => {
                let mut body = String::from("<llsd><map><key>experience_ids</key>");
                body.push_str(&uuid_array_or_undef(&ids));
                body.push_str("</map></llsd>");
                llsd_reply(GET_ADMIN_EXPERIENCES, body)
            }
            Err(error) => service_error(&error),
        }
    }

    /// `GetCreatorExperiencesGetHandler` 1370–1395 over
    /// `GetConributorExperiences` 552–578: the same join on
    /// `ExperienceCreator`.
    async fn creator_experiences(&self, exchange: &CapExchange) -> CapAnswer {
        match self
            .owned_plus_group_powers(exchange.agent_id, EXPERIENCE_CREATOR)
            .await
        {
            Ok(ids) => {
                let mut body = String::from("<llsd><map><key>experience_ids</key>");
                body.push_str(&uuid_array_or_undef(&ids));
                body.push_str("</map></llsd>");
                llsd_reply(GET_CREATOR_EXPERIENCES, body)
            }
            Err(error) => service_error(&error),
        }
    }

    /// `GetAgentExperiences` (440–443) joined with `GetExperiencesForGroups`
    /// (288–315) over the groups whose powers carry `bit`, as
    /// `GetAdminExperiences` 524–550 and `GetConributorExperiences` 552–578 do.
    /// The pin gates the group read on a scene presence; a caps requester is a
    /// seated agent, so the gate is always open here and the powers come from
    /// the groups service the pin's `m_groupPowers` is filled from. The union
    /// is `List.Union`'s: distinct, the owned ids in their order first, then
    /// each group experience not already present in the groups' order.
    async fn owned_plus_group_powers(
        &self,
        agent: Uuid,
        bit: u64,
    ) -> Result<Vec<Uuid>, ExperienceClientError> {
        let owned = self.experience.get_agent_experiences(agent).await?;
        // As in `is_experience_of`: the pin reads `presence.ControllingClient`'s
        // connect-time power cache (535 for the admin join, 563 for the
        // creator), which cannot fail, and a groups-service failure here
        // degrades to the empty group list the pin answers for an agent it
        // holds no powers for. Deviation 8 in `docs/found/Q643.md` records the
        // difference, and the log records which of the two this was: a failure
        // says so rather than passing for an agent that really holds no groups.
        let powers = self
            .groups
            .memberships(agent)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(
                    "ferroan-region: the groups read for {agent} failed and this cap \
                 answered as if the agent held no groups: {error}"
                );
                std::collections::BTreeMap::new()
            });
        let groups: Vec<Uuid> = powers
            .iter()
            .filter(|(_, value)| *value & bit != 0)
            .map(|(group, _)| *group)
            .collect();
        if groups.is_empty() {
            return Ok(owned);
        }
        let fetched = self.experience.get_experiences_for_groups(&groups).await?;
        Ok(union(&owned, &fetched))
    }

    /// `GetExperienceInfoGetHandler` 1304–1348: one map per requested
    /// `public_id`, in the request's order, a missing id contributing nothing.
    /// Each id goes through the static `UUID.Parse` (1316), which throws on a
    /// malformed value — the pin answers the throw and writes nothing, so one
    /// bad id refuses the whole reply here. The pin resolves each id through
    /// `GetExperienceInfo(id, fetch: false)` 445–459, one service read apiece
    /// behind a 60 second cache; Ferroan has no cache and reads every requested
    /// id in one `GetExperienceInfos`, which answers the same infos for the
    /// same service data.
    async fn experience_info(&self, exchange: &CapExchange) -> CapAnswer {
        let query = match parse_query(&exchange.query) {
            Ok(query) => query,
            Err(answer) => return answer,
        };
        let raw_ids: Vec<&str> = query.get_values("public_id");
        let mut ids = Vec::with_capacity(raw_ids.len());
        for raw in &raw_ids {
            // `UUID.Parse` throws where `omv_parse_id` answers `None`.
            match omv_parse_id(raw) {
                Some(id) => ids.push(id),
                None => return server_error(),
            }
        }
        let infos = match self.experience.get_experience_infos(&ids).await {
            Ok(infos) => infos,
            Err(error) => return service_error(&error),
        };
        // `GetExperienceInfo(id, false)` answers the one info the service
        // returns for that id, or null; a map is written per non-null. The
        // charge runs per map: `parse_query` keeps every repeated key, so
        // 4096 terms naming one resolved id write the same map 4096 times and
        // the body must not be allowed to grow past the bound before it is
        // read ([`charge_body`]).
        let mut body =
            String::from("<?xml version=\"1.0\" ?><llsd><map><key>experience_keys</key><array>");
        for id in &ids {
            if let Some(info) = infos.iter().find(|info| &info.public_id == id) {
                body.push_str(&experience_map(info));
                if let Some(answer) = charge_body(&body, GET_EXPERIENCE_INFO) {
                    return answer;
                }
            }
        }
        body.push_str("</array></map></llsd>");
        llsd_reply(GET_EXPERIENCE_INFO, body)
    }

    /// `IsExperienceAdminGetHandler` 1190–1206 over `IsExperienceAdmin`
    /// 580–604: true for the owner, or for an agent holding
    /// `ExperienceAdmin` on the experience's group; false for an unresolved
    /// experience, the zero agent, or neither.
    async fn is_experience_admin(&self, exchange: &CapExchange) -> CapAnswer {
        match self.is_experience_of(exchange, EXPERIENCE_ADMIN).await {
            Ok(status) => status_answer(IS_EXPERIENCE_ADMIN, status),
            Err(error) => error,
        }
    }

    /// `IsExperienceContributorGetHandler` 1154–1170 over
    /// `IsExperienceContributor` 606–630: the same on `ExperienceCreator`.
    async fn is_experience_contributor(&self, exchange: &CapExchange) -> CapAnswer {
        match self.is_experience_of(exchange, EXPERIENCE_CREATOR).await {
            Ok(status) => status_answer(IS_EXPERIENCE_CONTRIBUTOR, status),
            Err(error) => error,
        }
    }

    /// `IsExperienceAdmin` 580–604 and `IsExperienceContributor` 606–630, which
    /// differ only in the power bit. The handler reads `experience_id` through
    /// `UUID.TryParse` (1161, 1197) and answers false when the key is absent or
    /// the value does not parse; the module then resolves the experience with
    /// `GetExperienceInfo(id, fetch: true)` (582, 608), an unresolved experience
    /// or the zero agent answering false, the owner answering true, and a
    /// non-zero group answering true only when the agent holds `bit` on it.
    ///
    /// Neither the handler (1190–1204, 1154–1170) nor the module method
    /// catches, so a service throw reaches the pin's HTTP layer and answers its
    /// 500. A read failure here answers the same through [`service_error`], and
    /// a disabled connector the 404 a request to an unregistered cap path
    /// takes — the pin registers nothing at all without one
    /// ([`enabled`](crate::experience_caps::enabled) and deviation 1 in
    /// `docs/found/Q643.md`). Answering `false` instead would have turned a
    /// service failure into a 200 that says the agent is not an admin.
    async fn is_experience_of(&self, exchange: &CapExchange, bit: u64) -> Result<bool, CapAnswer> {
        let agent = exchange.agent_id;
        let query = parse_query(&exchange.query)?;
        let Some(raw) = query.get("experience_id") else {
            return Ok(false);
        };
        let Some(experience_id) = omv_try_parse_id(&raw) else {
            return Ok(false);
        };
        let infos = match self.experience.get_experience_infos(&[experience_id]).await {
            Ok(infos) => infos,
            Err(error) => return Err(service_error(&error)),
        };
        // `GetExperienceInfo(id, true)` answers the one info or null (452–458).
        let Some(info) = (infos.len() == 1).then(|| infos[0].clone()) else {
            return Ok(false);
        };
        if agent == Uuid::nil() {
            return Ok(false);
        }
        if info.owner_id == agent {
            return Ok(true);
        }
        if info.group_id == Uuid::nil() {
            return Ok(false);
        }
        // The pin reads `presence.ControllingClient.GetGroupPowers(group_id)`
        // (595, and 621 for the contributor), a connect-time client cache that
        // cannot fail, and answers false for an agent its cache holds no
        // powers for. Ferroan holds no such cache and reads the groups service,
        // so a failure here degrades to the false the pin answers for an agent
        // with no groups; the deviation is deviation 8 in
        // `docs/found/Q643.md`, and the log records which of the two this was
        // rather than the false passing for an agent that really holds no
        // groups.
        let powers = self
            .groups
            .memberships(agent)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(
                    "ferroan-region: the groups read for {agent} failed and this cap \
                 answered as if the agent held no powers: {error}"
                );
                std::collections::BTreeMap::new()
            });
        Ok(powers
            .get(&info.group_id)
            .is_some_and(|value| value & bit != 0))
    }

    /// `RegionExperiencesGetHandler` 1228–1283: the estate's allowed, blocked
    /// and key lists, the empty default uuid, and `disabled` as `<undef />`.
    /// The three lists come from `RegionInfo.EstateSettings`
    /// (`GetEstateAllowedExperiences` 632–635, `GetEstateKeyExperiences`
    /// 637–640, `GetEstateBlockedExperiences` 642–645); P5.16d (Q720) stores
    /// them and P5.54 (Q722) reads them into the cap, so until then the estate
    /// is empty and every list is `<undef />`, the shape the pin writes for an
    /// estate that stores none.
    fn region_experiences(&self) -> CapAnswer {
        let mut body = String::from("<llsd><map><key>allowed</key>");
        body.push_str(&uuid_array_or_undef(&[]));
        body.push_str("<key>blocked</key>");
        body.push_str(&uuid_array_or_undef(&[]));
        body.push_str("<key>default</key><uuid /><key>disabled</key><undef /><key>trusted</key>");
        body.push_str(&uuid_array_or_undef(&[]));
        body.push_str("</map></llsd>");
        llsd_reply(REGION_EXPERIENCES, body)
    }

    /// `GroupExperiencesGetHandler` 928–947: the experiences a group holds.
    /// The handler reads the group id from `httpRequest.Query[""]` (932–934),
    /// and `OSHttpRequest.BuildQueryHashtable` puts every empty or null key in
    /// `QueryFlags`, never in `Query` — so `Query.ContainsKey("")` is false for
    /// every query string `HttpUtility.ParseQueryString` can produce
    /// (`?=guid` and `?guid` both land in `QueryFlags`), and the pin answers the
    /// empty array for any request. Ferroan reproduces that: the array is
    /// always empty and `GetGroupExperiences` is never reached.
    /// [docs/found/Q643.md](../../../docs/found/Q643.md) records the reading and
    /// [TB392](../../../docs/tranquillity-bugs/tb392-the-cap-answers-the-empty-array.md)
    /// the defect.
    async fn group_experiences(&self, _exchange: &CapExchange) -> CapAnswer {
        let body = String::from("<llsd><map><key>experience_ids</key><array></array></map></llsd>");
        llsd_reply(GROUP_EXPERIENCES, body)
    }

    /// `FindExperienceByNameGetHandler` 790–854: the experiences whose name
    /// matches, paged. `page` is 1-based and clamped to 1, `page_size` defaults
    /// to 30 and is 30 when it does not parse or is not positive, and the data
    /// layer returns every match (no SQL `LIMIT`), so the handler pages over the
    /// full set. `next_page_url` and `previous_page_url` are emitted on the
    /// presence of the key alone and carry real re-query URLs.
    async fn find_by_name(&self, exchange: &CapExchange) -> CapAnswer {
        let query = match parse_query(&exchange.query) {
            Ok(query) => query,
            Err(answer) => return answer,
        };
        let search = query.get("query").unwrap_or_default();
        // `int.TryParse` 802–803: a value that does not parse leaves the out
        // parameter at 0, and `page_size` falls back to 30 when it does not
        // parse or is not positive. The parse is the repository's pin-exact
        // `ferroan_services::parse_i32`, not `str::trim()` and a digit scan:
        // .NET's integer parsers strip U+0009–U+000D and U+0020 and nothing
        // else, and accept trailing NULs, so a value padded with U+0085 or
        // another character of the Unicode whitespace set fails to parse at the
        // pin and parses here, and `"2\0"` is page 2 at the pin and a failed
        // parse here. The capture's three padded rows record both directions.
        // The arithmetic below is the pin's unchecked `int` arithmetic; a
        // crafted page or page_size wraps it, so the wraps are explicit and the
        // loop is clamped to the result range rather than indexing where the
        // pin would throw.
        let page = query
            .get("page")
            .and_then(|text| parse_i32(&text))
            .unwrap_or(0);
        let page = if page < 1 { 1 } else { page };
        let parsed_size = query.get("page_size").and_then(|text| parse_i32(&text));
        let page_size = match parsed_size {
            Some(size) if size > 0 => size,
            _ => 30,
        };
        let results = match self.experience.find_experiences_by_name(&search).await {
            Ok(results) => results,
            Err(error) => return service_error(&error),
        };
        let total = results.len() as i64;
        let page_i = page as i64;
        let size_i = page_size as i64;
        // The pin's `int` arithmetic is unchecked, so a crafted `page` or
        // `page_size` wraps `start`/`end` and its `results[i]` then indexes
        // out of range and throws. These are i64, so the product cannot wrap;
        // the window is clamped into the result instead of panicking, which is
        // the recorded divergence for that input.
        let start = (page_i - 1).saturating_mul(size_i);
        let end = start.saturating_add(size_i).min(total);
        let has_next = total > page_i.saturating_mul(size_i);
        let from = start.clamp(0, total);
        let to = end.clamp(from, total);
        let mut body =
            String::from("<?xml version=\"1.0\" ?><llsd><map><key>experience_keys</key><array>");
        // The window is the service's rows clamped into the result, and a
        // crafted `page_size` widens it to every match, so the loop writes one
        // map per row with the body's growth charged per map
        // ([`charge_body`]); the two page urls below are bounded by the query
        // bound and the final check reads them with the rest.
        for info in &results[from as usize..to as usize] {
            body.push_str(&experience_map(info));
            if let Some(answer) = charge_body(&body, FIND_EXPERIENCE_BY_NAME) {
                return answer;
            }
        }
        body.push_str("</array>");
        if has_next {
            body.push_str(&page_url_key(
                &exchange.path,
                &search,
                "next_page_url",
                page_i + 1,
                size_i,
            ));
        }
        if page_i > 1 {
            body.push_str(&page_url_key(
                &exchange.path,
                &search,
                "previous_page_url",
                page_i - 1,
                size_i,
            ));
        }
        body.push_str("</map></llsd>");
        llsd_reply(FIND_EXPERIENCE_BY_NAME, body)
    }

    /// `ExperienceQueryGetHandler` 888–906: the documented no-op. SL calls this
    /// to learn which queried experiences may still inject a per-agent
    /// ENVIRONMENT on the agent's parcel; Tranquillity's per-agent EEP is
    /// stubbed, so no injection exists to police and every queried experience
    /// is answered `true`, so the viewer clears nothing. Each `experiences`
    /// value is split on `,`, trimmed with `String.Trim`, and read with
    /// `UUID.TryParse` (899); a value that does not parse contributes no key.
    fn experience_query(&self, exchange: &CapExchange) -> CapAnswer {
        let query = match parse_query(&exchange.query) {
            Ok(query) => query,
            Err(answer) => return answer,
        };
        let mut body =
            String::from("<?xml version=\"1.0\" ?><llsd><map><key>experiences</key><map>");
        if let Some(csv) = query.get("experiences") {
            for part in csv.split(',') {
                // `part.Trim()` then `UUID.TryParse`, which trims U+0020 only.
                if let Some(id) = omv_try_parse_id(part.trim()) {
                    body.push_str("<key>");
                    body.push_str(&id.to_string());
                    body.push_str("</key><boolean>true</boolean>");
                    // The CSV is bounded only by the query bound, so a long one
                    // writes one key per parsed id and the body is charged as it
                    // grows, as the two row loops are ([`charge_body`]).
                    if let Some(answer) = charge_body(&body, EXPERIENCE_QUERY) {
                        return answer;
                    }
                }
            }
        }
        body.push_str("</map></map></llsd>");
        llsd_reply(EXPERIENCE_QUERY, body)
    }
}

/// `List.Union`: distinct elements, the first sequence's order, then each
/// element of the second not already present in the second's order. The pin's
/// `experiences.Union(fetched_groups)` (549, 577) over a `List<UUID>` and a
/// `UUID[]`; a duplicate inside the owned list keeps its first place and drops
/// later copies, as the probe of `Enumerable.Union` records.
fn union(first: &[Uuid], second: &[Uuid]) -> Vec<Uuid> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(first.len() + second.len());
    for id in first.iter().chain(second.iter()) {
        if seen.insert(*id) {
            out.push(*id);
        }
    }
    out
}

/// `<array>` of one `<uuid>` per id, or `<undef />` when empty — the shape
/// `GetExperiencesGetHandler` 1476–1504, `GetAdminExperiencesGetHandler`
/// 1425–1437, `GetCreatorExperiencesGetHandler` 1378–1390 and
/// `RegionExperiencesGetHandler` 1237–1278 write for a list.
fn uuid_array_or_undef(ids: &[Uuid]) -> String {
    if ids.is_empty() {
        return "<undef />".to_owned();
    }
    let mut out = String::from("<array>");
    for id in ids {
        out.push_str("<uuid>");
        out.push_str(&id.to_string());
        out.push_str("</uuid>");
    }
    out.push_str("</array>");
    out
}

/// One experience's map, the piece `GetExperienceInfoGetHandler` 1329–1341 and
/// `FindExperienceByNameGetHandler` 823–835 format identically: `quota` is the
/// hardcoded 128 and `expiration` the hardcoded 600, `description`, `name` and
/// `slurl` go in raw (the pin escapes none of them, so a `<` in a name breaks
/// the document exactly as it does at the pin), and `extended_metadata` is the
/// logo-and-marketplace document `HttpUtility.HtmlEncode` wraps. An empty
/// marketplace writes `<string />` (1327).
fn experience_map(info: &ExperienceInfo) -> String {
    let marketplace = if info.marketplace.is_empty() {
        "<string />".to_owned()
    } else {
        format!("<string>{}</string>", info.marketplace)
    };
    let extended_meta = format!(
        "<llsd><map><key>logo</key><uuid>{logo}</uuid><key>marketplace</key>{marketplace}</map></llsd>",
        logo = info.logo,
    );
    format!(
        "<map><key>public_id</key><uuid>{public_id}</uuid>\
         <key>description</key><string>{description}</string>\
         <key>name</key><string>{name}</string>\
         <key>quota</key><integer>128</integer>\
         <key>slurl</key><string>{slurl}</string>\
         <key>maturity</key><integer>{maturity}</integer>\
         <key>expiration</key><integer>600</integer>\
         <key>extended_metadata</key><string>{extended}</string>\
         <key>group_id</key><uuid>{group_id}</uuid>\
         <key>properties</key><integer>{properties}</integer>\
         <key>agent_id</key><uuid>{owner_id}</uuid></map>",
        public_id = info.public_id,
        description = info.description,
        name = info.name,
        slurl = info.slurl,
        maturity = info.maturity,
        extended = html_encode(&extended_meta),
        group_id = info.group_id,
        properties = info.properties,
        owner_id = info.owner_id,
    )
}

/// `PageUrl` 856–860 and the `HtmlEncode` that wraps it (846, 849): the
/// re-query URL the page buttons carry, on the presence of the key alone. The
/// caller names the key (`next_page_url` for `page + 1`, `previous_page_url`
/// for `page - 1`) and the page the URL carries.
fn page_url_key(path: &str, search: &str, key: &str, page: i64, page_size: i64) -> String {
    let url = format!(
        "{path}?page={page}&page_size={page_size}&query={}",
        escape_data_string(search),
    );
    format!("<key>{key}</key><string>{}</string>", html_encode(&url))
}

/// `Uri.EscapeDataString`: the unreserved set `A-Z a-z 0-9 - _ . ~` passes
/// through and every other UTF-8 byte becomes `%XX` in uppercase hex. The same
/// rule `crates/ferroan-scripting`'s `llEscapeURL` ports; it is not reachable
/// from this crate (the `functions` module is private), so the cap carries its
/// own copy.
fn escape_data_string(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for &byte in text.as_bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// `<?xml version="1.0" ?><llsd><map><key>status</key><boolean>…</boolean></map></llsd>`,
/// the two `IsExperience*` handlers' whole answer (1167, 1203).
fn status_answer(name: &str, status: bool) -> CapAnswer {
    let body = format!(
        "<?xml version=\"1.0\" ?><llsd><map><key>status</key><boolean>{}</boolean></map></llsd>",
        if status { "true" } else { "false" }
    );
    llsd_reply(name, body)
}

/// The refusal the reply bound answers: this limit reported and the bad request
/// with an empty body. Both the charge inside a growing loop ([`charge_body`])
/// and the final check in [`llsd_reply`] answer it, so the two report the same
/// id with the same count and the same status.
fn reply_bound_refusal(name: &str, observed: usize) -> CapAnswer {
    ferroan_diag::refuse(
        EXPERIENCE_LLSD,
        Kind::Hard,
        MAX_LLSD as u64,
        observed as u64,
        name,
    );
    bad_request()
}

/// Charges the reply bound as a growing body crosses it, and answers the
/// refusal when it has. The three loops whose body grows with what a request or
/// the service names call this per piece they write. `GetExperienceInfo` writes
/// one map per requested `public_id` and repeats are kept, so a query at
/// [`MAX_QUERY_FIELDS`] terms naming one resolved id multiplied the service's
/// row — already inside the connector's 1 MiB — by up to 4096 before
/// [`llsd_reply`] ever looked at the body's length; `FindExperienceByName`
/// pages over every match in the window a crafted `page_size` widens; and
/// `ExperienceQuery` writes one key per id that parses out of an `experiences`
/// value bounded only by the query bound. A body inside the bound is built
/// exactly as before and the refusal a body past it gets is exactly the one the
/// final check answers; only the point at which the bound is read moves,
/// earlier. [`String::len`] is O(1), so the charge costs nothing per piece.
fn charge_body(body: &str, name: &str) -> Option<CapAnswer> {
    if body.len() > MAX_LLSD {
        Some(reply_bound_refusal(name, body.len()))
    } else {
        None
    }
}

/// The answer one read cap gives: the body under the reply bound, else the
/// refusal. The bound is checked on the serialised reply, as the media get's
/// backstop is; the three growing loops charge it as they build
/// ([`charge_body`]) and this stays as the backstop for every other body.
fn llsd_reply(name: &str, body: String) -> CapAnswer {
    let bytes = body.into_bytes();
    if bytes.len() > MAX_LLSD {
        return reply_bound_refusal(name, bytes.len());
    }
    CapAnswer {
        handled: true,
        status: StatusCode::OK,
        content_type: CONTENT_TYPE.to_owned(),
        body: bytes,
        content_range: None,
    }
}

/// A connector the region never opened. The pin registers no cap without an
/// `IExperienceService` (`RegionLoaded` 98–103 returns), so a request to one of
/// these names reaches no handler and answers the 404; Ferroan granted the name
/// on `Enabled` alone, so the handler answers that same 404.
fn service_error(error: &ExperienceClientError) -> CapAnswer {
    match error {
        ExperienceClientError::Disabled => CapAnswer::miss(),
        _ => server_error(),
    }
}

/// A read the pin's service threw on, reaching the handler uncaught. The pin's
/// HTTP layer answers a handler throw with its 500; Ferroan answers the same and
/// writes no body, as the pin's error page is not a caps reply.
fn server_error() -> CapAnswer {
    CapAnswer {
        handled: true,
        status: StatusCode::INTERNAL_SERVER_ERROR,
        content_type: CONTENT_TYPE.to_owned(),
        body: Vec::new(),
        content_range: None,
    }
}

/// The 405 `HandleExperiencePreferences`' dispatch default sets (182–186):
/// the status and nothing else, so the body is empty and the wire carries the
/// layer's default content type, as every other answer here does.
fn method_not_allowed() -> CapAnswer {
    CapAnswer {
        handled: true,
        status: StatusCode::METHOD_NOT_ALLOWED,
        content_type: CONTENT_TYPE.to_owned(),
        body: Vec::new(),
        content_range: None,
    }
}

/// A request the reply bound or the query bound refuses. The pin caps neither,
/// so this is Ferroan's refusal; the body is empty and the status 400, as the
/// media and inventory bounds answer their own refusals.
fn bad_request() -> CapAnswer {
    CapAnswer {
        handled: true,
        status: StatusCode::BAD_REQUEST,
        content_type: CONTENT_TYPE.to_owned(),
        body: Vec::new(),
        content_range: None,
    }
}

/// `HttpUtility.ParseQueryString` over one cap's query, as
/// `OSHttpServer/HttpRequest.cs` 158 parses `m_uri.Query` and
/// `OSHttpRequest.BuildQueryHashtable` 278–293 turns it into `Query`. Terms
/// split on `&`; each splits on its first `=`, a term with none becoming a null
/// key (recorded here as the empty key) carrying the whole term as its value;
/// both halves are `HttpUtility.UrlDecode`d, `+` a space and `%HH` a UTF-8 byte.
/// Repeated keys keep every value in order, `get` answering the comma-joined
/// values as `NameValueCollection.Get` does and `get_values` the array
/// `GetValues` does. The empty key is kept for the parser's own completeness;
/// the hashtable reads below never see it, as `BuildQueryHashtable` sends every
/// empty or null key to `QueryFlags`.
struct Query(Vec<(String, String)>);

impl Query {
    /// `NameValueCollection.Get(name)`: the values for `name` joined by `,`,
    /// or `None` when the key is absent.
    fn get(&self, name: &str) -> Option<String> {
        let mut values = self.0.iter().filter(|(key, _)| key == name);
        let first = values.next()?;
        let mut joined = first.1.clone();
        for (_, value) in values {
            joined.push(',');
            joined.push_str(value);
        }
        Some(joined)
    }

    /// `NameValueCollection.GetValues(name)`: every value for `name`, in order.
    fn get_values(&self, name: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }
}

/// Parse one cap's query string, bounded as `ferroan_http` bounds a service
/// query. An `Err` is the refusal the bound answers.
fn parse_query(query: &str) -> Result<Query, CapAnswer> {
    if query.len() > MAX_QUERY_BYTES {
        ferroan_diag::refuse(
            HTTP_QUERY_BYTES,
            Kind::Hard,
            MAX_QUERY_BYTES as u64,
            query.len() as u64,
            "experience caps query",
        );
        return Err(bad_request());
    }
    let mut pairs = Vec::new();
    if !query.is_empty() {
        for term in query.split('&') {
            if term.is_empty() {
                continue;
            }
            if pairs.len() >= MAX_QUERY_FIELDS {
                ferroan_diag::refuse(
                    HTTP_FIELDS,
                    Kind::Hard,
                    MAX_QUERY_FIELDS as u64,
                    (pairs.len() + 1) as u64,
                    "experience caps query",
                );
                return Err(bad_request());
            }
            let (raw_key, raw_value) = match term.split_once('=') {
                Some((key, value)) => (key, value),
                // A term with no `=` is a null key carrying the term; the empty
                // key stands in for it, and `BuildQueryHashtable` sends it to
                // `QueryFlags` either way.
                None => ("", term),
            };
            pairs.push((
                ferroan_http::url_decode(raw_key),
                ferroan_http::url_decode(raw_value),
            ));
        }
    }
    Ok(Query(pairs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ExperienceInfo {
        ExperienceInfo {
            public_id: Uuid::from_u128(0x1000),
            owner_id: Uuid::from_u128(0x2000),
            group_id: Uuid::from_u128(0x3000),
            name: "Test".into(),
            description: "desc".into(),
            logo: Uuid::from_u128(0x4000),
            marketplace: String::new(),
            slurl: "slurl".into(),
            properties: 7,
            maturity: 2,
        }
    }

    /// `Initialise` 47–61: the `[Experience]` section's `Enabled` read with
    /// `GetString` and compared to the string `true`. Nini strips a value's
    /// surrounding quotes but keeps the whitespace inside them, so a padded
    /// `" true "` reads off; the compare is case-sensitive, so `True`, `TRUE`,
    /// `1` and an absent key all read off.
    #[test]
    fn the_gate_is_the_string_compare_initialise_reads() {
        for (text, want) in [
            ("[Experience]\nEnabled = true\n", true),
            ("[Experience]\nEnabled = \"true\"\n", true),
            ("[Experience]\nEnabled = \" true \"\n", false),
            ("[Experience]\nEnabled = True\n", false),
            ("[Experience]\nEnabled = TRUE\n", false),
            ("[Experience]\nEnabled = 1\n", false),
            ("[Experience]\nEnabled = false\n", false),
            ("[Experience]\n", false),
            ("[Startup]\n", false),
        ] {
            assert_eq!(enabled(&Config::parse(text).unwrap()), want, "{text:?}");
        }
    }

    /// `RegisterCaps` 131–165: the ten read names and — since Q644, which
    /// ports the cap's GET — `ExperiencePreferences` (161–165), and only
    /// those, when the module is on. The three remaining write names are
    /// Q669's.
    #[test]
    fn the_grant_registers_the_ten_read_names_and_the_preferences_name() {
        let mut off = CapGrantSet::default();
        grant(&mut off, &Config::parse("[Startup]\n").unwrap());
        assert!(
            off.iter().next().is_none(),
            "off granted {:?}",
            off.iter().map(|(name, _)| name).collect::<Vec<_>>()
        );

        let mut on = CapGrantSet::default();
        grant(
            &mut on,
            &Config::parse("[Experience]\nEnabled = true\n").unwrap(),
        );
        for name in READ_CAPS {
            assert!(on.contains(name), "on did not grant {name}");
        }
        assert!(
            on.contains(EXPERIENCE_PREFERENCES),
            "on did not grant {EXPERIENCE_PREFERENCES}"
        );
        // `RegisterCaps` registers the preferences name last (161–165), and
        // the grant keeps that order.
        let granted: Vec<&str> = on.iter().map(|(name, _)| name).collect();
        assert_eq!(
            granted.len(),
            READ_CAPS.len() + 1,
            "the grant is not the ten read names and the preferences name"
        );
        assert_eq!(
            granted.last().copied(),
            Some(EXPERIENCE_PREFERENCES),
            "the preferences name is not granted last"
        );
        for name in ["AgentExperiences", "UpdateExperience", "GetMetadata"] {
            assert!(!on.contains(name), "granted the write cap {name}");
        }
    }

    /// The nine gate rows of the capture, replayed through this module's own
    /// gate and grant. Each row's config is rebuilt from what the oracle wrote
    /// into Nini — the section's presence, and the `Enabled` value quoted so a
    /// padded ` true ` reaches the parser padded and not trimmed — and the
    /// verdict is compared with the row's `module_enabled`.
    ///
    /// The two grants are then set beside each other. The pin registers the
    /// fourteen names only where the scene also holds an `IExperienceService`,
    /// because `RegionLoaded` 98–105 returns before it subscribes
    /// `OnRegisterCaps` without one, and this side grants the ten read names
    /// and `ExperiencePreferences` (Q644) on `Enabled` alone. So the two part
    /// on exactly the rows the gate turned on — the pin's count being fourteen
    /// with a service and none without, which is deviation 1 in
    /// `docs/found/Q643.md` — and on no row the gate left off. The three
    /// remaining write names are Q669's and are not this file's.
    #[test]
    fn the_capture_gate_rows_agree_with_the_grant_except_where_deviation_one_says() {
        let fixture = caps_fixture();
        let gate = fixture["gate"].as_array().expect("the gate rows");
        assert!(!gate.is_empty(), "the capture recorded no gate row");
        let mut measured = 0;
        for row in gate {
            let label = row["label"]
                .as_str()
                .unwrap_or_else(|| panic!("a gate row without a label"));
            let mut text = String::from("[Startup]\n");
            if row["section"].as_bool().expect("a section flag") {
                text.push_str(&format!("[{SECTION}]\n"));
                if let Some(value) = row["enabled"].as_str() {
                    text.push_str(&format!("{ENABLED_KEY} = \"{value}\"\n"));
                }
            }
            let config = Config::parse(&text).unwrap();
            let on = enabled(&config);
            assert_eq!(
                on,
                row["module_enabled"].as_bool().expect("a module_enabled"),
                "{label}: the gate answered differently from the pin's"
            );

            let mut granted = CapGrantSet::default();
            grant(&mut granted, &config);
            let names: Vec<&str> = granted.iter().map(|(name, _)| name).collect();
            if on {
                let mut want: Vec<&str> = READ_CAPS.to_vec();
                want.push(EXPERIENCE_PREFERENCES);
                assert_eq!(
                    names, want,
                    "{label}: the grant is not the ten read names and the preferences name"
                );
            } else {
                assert!(
                    names.is_empty(),
                    "{label}: the gate left the module off and {names:?} was granted"
                );
            }

            let caps = row["caps"].as_array().expect("the caps");
            assert_eq!(
                caps.len(),
                14,
                "{label}: the capture recorded {} names",
                caps.len()
            );
            let pin: Vec<&str> = caps
                .iter()
                .filter(|cap| cap["granted"].as_bool().unwrap_or(false))
                .map(|cap| cap["name"].as_str().expect("a cap name"))
                .collect();
            let service = row["service"].as_bool().expect("a service flag");
            if on {
                assert_eq!(
                    pin.len(),
                    if service { 14 } else { 0 },
                    "{label}: the pin registered {} of the fourteen",
                    pin.len()
                );
                if service {
                    for name in READ_CAPS.iter().copied().chain([EXPERIENCE_PREFERENCES]) {
                        assert!(
                            pin.contains(&name),
                            "{label}: the pin did not register {name}"
                        );
                    }
                } else {
                    // Deviation 1's row: the pin registered nothing because the
                    // scene holds no service, and this side grants the eleven.
                    measured += 1;
                }
            } else {
                assert!(
                    pin.is_empty(),
                    "{label}: the pin registered {pin:?} with the module off"
                );
            }
        }
        assert_eq!(
            measured, 1,
            "deviation 1 is measured by the one no-service row and not by {measured}"
        );
    }

    /// One `ExperienceInfo` the capture records as the stub service's data for
    /// a row. Read field by field rather than through a decoder: the capture is
    /// the pin's own service data and not a document this crate wrote, so there
    /// is no decoder of this crate's to hand it to.
    fn recorded_info(row: &Value) -> ExperienceInfo {
        let data = &row["service_data"]["infos"][0];
        let text = |name: &str| {
            data[name]
                .as_str()
                .unwrap_or_else(|| panic!("the capture's info carries no {name}"))
                .to_owned()
        };
        let uuid = |name: &str| {
            Uuid::parse_str(&text(name))
                .unwrap_or_else(|error| panic!("the capture's {name} is not a uuid: {error}"))
        };
        let number = |name: &str| {
            data[name]
                .as_i64()
                .unwrap_or_else(|| panic!("the capture's info carries no {name}"))
                as i32
        };
        ExperienceInfo {
            public_id: uuid("public_id"),
            owner_id: uuid("owner_id"),
            group_id: uuid("group_id"),
            name: text("name"),
            description: text("description"),
            logo: uuid("logo"),
            marketplace: text("marketplace"),
            slurl: text("slurl"),
            properties: number("properties"),
            maturity: number("maturity"),
        }
    }

    /// The map `GetExperienceInfoGetHandler` 1329–1341 and
    /// `FindExperienceByNameGetHandler` 823–835 format identically: the fixed
    /// quota 128 and expiration 600, the keys in the pin's order, and
    /// `extended_metadata` the `HtmlEncode` of the logo-and-marketplace
    /// document (1327), an empty marketplace writing `<string />`.
    ///
    /// Neither half of this comparison is the module's. The info is the
    /// capture's own `service_data.infos` entry for `info present`, and the
    /// expectation is the `<map>` the pin's handler wrote into that row's
    /// recorded body, read between the `<array>` it opens and closes. An
    /// expected text written out of `experience_map`'s own `format!` would only
    /// ever fail when production changed and would never say whether the
    /// transcription matches the pin; this narrows the replay test's whole-body
    /// comparison down to the one map and still reads the pin.
    #[test]
    fn the_experience_map_is_the_pinned_format() {
        let fixture = caps_fixture();
        let cases = fixture["cases"]
            .as_array()
            .expect("the capture holds no row array");
        let row = cases
            .iter()
            .find(|case| case["label"].as_str() == Some("info present"))
            .expect("the capture holds no `info present` row");
        let body = recorded_body(cases, "info present");
        let written = body
            .split("<key>experience_keys</key><array>")
            .nth(1)
            .and_then(|rest| rest.split("</array>").next())
            .expect("the row's body does not open the array the map sits in");
        assert_eq!(experience_map(&recorded_info(row)), written);
    }

    /// The pin formats `description`, `name` and `slurl` with `string.Format`
    /// and escapes none of them (835, 1341), so a `<` lands raw and breaks the
    /// document exactly as it does at the pin. A non-empty marketplace is
    /// wrapped in `<string>…</string>` before the whole document is encoded.
    #[test]
    fn description_name_and_slurl_go_in_raw_and_a_marketplace_is_wrapped() {
        let mut info = sample();
        info.description = "a<b & c".into();
        info.marketplace = "m<s>".into();
        let map = experience_map(&info);
        assert!(
            map.contains("<key>description</key><string>a<b & c</string>"),
            "{map}"
        );
        // The marketplace sits inside extended_meta, which is HtmlEncode'd, so
        // its `<` and `>` become `&lt;` and `&gt;` within the encoded string.
        assert!(
            map.contains("&lt;string&gt;m&lt;s&gt;&lt;/string&gt;"),
            "{map}"
        );
    }

    /// `HttpUtility.ParseQueryString` semantics the handlers rely on: a
    /// repeated key comma-joins under `Get`/`this[name]` (which is what
    /// `BuildQueryHashtable` stores) and stays an array under `GetValues`; a
    /// term with no `=` is a null key `BuildQueryHashtable` routes to
    /// `QueryFlags`, so no named read sees it.
    #[test]
    fn the_query_parser_joins_repeated_keys_and_reads_values() {
        let query = parse_query("public_id=aaa&public_id=bbb&single=x&empty=&flag")
            .ok()
            .expect("the query parses");
        assert_eq!(query.get("public_id").as_deref(), Some("aaa,bbb"));
        assert_eq!(query.get_values("public_id"), vec!["aaa", "bbb"]);
        assert_eq!(query.get("single").as_deref(), Some("x"));
        assert_eq!(query.get("empty").as_deref(), Some(""));
        assert_eq!(query.get("missing"), None);
        assert_eq!(query.get_values("missing"), Vec::<&str>::new());
        // `flag` carries no `=`, so its key is the empty one, not `flag`.
        assert_eq!(query.get("flag"), None);
    }

    #[test]
    fn the_query_parser_url_decodes_both_halves() {
        let query = parse_query("q=a%20b+c&n=%3Cx")
            .ok()
            .expect("the query parses");
        assert_eq!(query.get("q").as_deref(), Some("a b c"));
        assert_eq!(query.get("n").as_deref(), Some("<x"));
    }

    /// `List.Union`: distinct, the first sequence's order, then each element of
    /// the second not already present in the second's order. A duplicate inside
    /// the owned list keeps its first place and drops later copies.
    #[test]
    fn union_is_distinct_first_order_then_the_rest() {
        let id = Uuid::from_u128;
        assert_eq!(
            union(&[id(1), id(1), id(2)], &[id(2), id(3), id(1)]),
            vec![id(1), id(2), id(3)]
        );
        assert_eq!(union(&[], &[id(1)]), vec![id(1)]);
        assert_eq!(union(&[id(1)], &[]), vec![id(1)]);
    }

    /// `Uri.EscapeDataString`: the unreserved set passes through and every other
    /// UTF-8 byte becomes `%XX` in uppercase hex.
    #[test]
    fn escape_data_string_passes_the_unreserved_set_and_encodes_the_rest() {
        assert_eq!(escape_data_string("aZ09-_.~"), "aZ09-_.~");
        assert_eq!(escape_data_string(" "), "%20");
        assert_eq!(escape_data_string("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(escape_data_string("<"), "%3C");
        assert_eq!(escape_data_string("é"), "%C3%A9");
    }

    /// The two directions a query value's padding turns on (802–803), against
    /// the parse this row now uses rather than a local one: .NET's integer
    /// parsers strip U+0009–U+000D and U+0020 and accept trailing NULs, while
    /// `str::trim()` takes the whole Unicode whitespace set and refuses a NUL.
    /// The capture's three padded `FindExperienceByName` rows are the handler's
    /// half of the same rule; this is the half that says which parse the row
    /// rests on, so a swap back to `trim()` reddens here as well.
    #[test]
    fn the_page_parse_strips_what_net_strips_and_nothing_else() {
        assert_eq!(parse_i32("3"), Some(3));
        assert_eq!(parse_i32(" 3 "), Some(3));
        assert_eq!(parse_i32("\t3\r\n"), Some(3));
        assert_eq!(parse_i32("+3"), Some(3));
        assert_eq!(parse_i32("-3"), Some(-3));
        assert_eq!(parse_i32("2147483647"), Some(i32::MAX));
        assert_eq!(parse_i32("-2147483648"), Some(i32::MIN));
        // The trailing NUL .NET takes, and the order it takes it in: a NUL
        // that is not last refuses, and so does a NUL in front of the digits.
        assert_eq!(parse_i32("3\0"), Some(3));
        assert_eq!(parse_i32("3 \0"), Some(3));
        assert_eq!(parse_i32("3\0 "), None);
        assert_eq!(parse_i32("\u{0}3"), None);
        // Whitespace outside the six, which `str::trim()` would strip.
        assert_eq!(parse_i32("3\u{0085}"), None);
        assert_eq!(parse_i32("\u{00a0}3"), None);
        assert_eq!(parse_i32("3.0"), None);
        assert_eq!(parse_i32("2abc"), None);
        assert_eq!(parse_i32(""), None);
        assert_eq!(parse_i32("2147483648"), None);
    }

    #[test]
    fn an_empty_list_is_undef_and_a_full_list_is_an_array() {
        assert_eq!(uuid_array_or_undef(&[]), "<undef />");
        let one = Uuid::from_u128(1);
        assert_eq!(
            uuid_array_or_undef(&[one]),
            format!("<array><uuid>{one}</uuid></array>")
        );
    }

    /// The two `IsExperience*` handlers' whole answer (1167, 1203).
    #[test]
    fn status_answer_is_the_pinned_boolean_document() {
        assert_eq!(
            status_answer(IS_EXPERIENCE_ADMIN, true).body,
            b"<?xml version=\"1.0\" ?><llsd><map><key>status</key><boolean>true</boolean></map></llsd>"
                .to_vec()
        );
        assert_eq!(
            status_answer(IS_EXPERIENCE_CONTRIBUTOR, false).body,
            b"<?xml version=\"1.0\" ?><llsd><map><key>status</key><boolean>false</boolean></map></llsd>"
                .to_vec()
        );
    }

    /// `PageUrl` 856–860 builds the raw re-query URL and `HtmlEncode` wraps it
    /// (846, 849), so the `&` separators come out `&amp;` while the already
    /// percent-encoded query is left alone.
    #[test]
    fn the_page_url_carries_the_escaped_query_html_encoded() {
        let url = page_url_key("/caps/x", "a b", "next_page_url", 2, 30);
        assert!(url.starts_with("<key>next_page_url</key><string>"), "{url}");
        assert!(
            url.contains("page=2&amp;page_size=30&amp;query=a%20b"),
            "{url}"
        );
        assert!(url.ends_with("</string>"), "{url}");
    }

    /// The query bounds. The pin's `ParseQueryString` caps nothing, so a longer
    /// query or a longer term list is refused here under the http ids.
    #[test]
    fn a_query_past_the_byte_or_field_bound_is_refused() {
        let at_bytes = "q=".len() + (MAX_QUERY_BYTES - 2);
        assert_eq!(at_bytes, MAX_QUERY_BYTES);
        assert!(parse_query(&"q".repeat(MAX_QUERY_BYTES + 1)).is_err());
        assert!(parse_query(&format!("q={}", "x".repeat(MAX_QUERY_BYTES - 2))).is_ok());
        let many = vec!["a=1"; MAX_QUERY_FIELDS + 1].join("&");
        assert!(parse_query(&many).is_err());
        let few = vec!["a=1"; MAX_QUERY_FIELDS].join("&");
        assert!(parse_query(&few).is_ok());
    }

    /// The reply bound. A body past the cap is refused with the pin's bad
    /// request and an empty body; one at the cap is answered as built.
    #[test]
    fn a_reply_past_the_cap_is_refused_with_a_bad_request() {
        let over = llsd_reply(GET_EXPERIENCES, "x".repeat(MAX_LLSD + 1));
        assert!(over.handled);
        assert_eq!(over.status, StatusCode::BAD_REQUEST);
        assert!(over.body.is_empty());
        let at = llsd_reply(GET_EXPERIENCES, "x".repeat(MAX_LLSD));
        assert_eq!(at.status, StatusCode::OK);
        assert_eq!(at.body.len(), MAX_LLSD);
    }

    /// The charge the growing loops make, at its boundary: a body at the bound
    /// keeps going and one byte past it answers the refusal the final check
    /// answers — the same bad request, the same empty body, and the same id
    /// reported (`reply_bound_refusal` is the one path both take, so a
    /// comparison moved in either moves this test and the two refusals cannot
    /// drift apart).
    #[test]
    fn the_charge_refuses_one_byte_past_the_bound_and_no_earlier() {
        assert!(
            charge_body(&"x".repeat(MAX_LLSD), GET_EXPERIENCE_INFO).is_none(),
            "a body at the bound is the body the final check answers as built"
        );
        let answer = charge_body(&"x".repeat(MAX_LLSD + 1), GET_EXPERIENCE_INFO)
            .expect("a body one byte past the bound refuses");
        assert!(answer.handled);
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert!(answer.body.is_empty());
    }

    /// The real path, end to end: `ExperienceCaps::new` over the off connector
    /// and the shipped default groups client, driven through `service` with a
    /// `CapExchange` — the same closure `main.rs::serve` puts in the region's
    /// caps chain, so these tests cross the dispatch, the method rule and the
    /// name table and not only the body builders.
    ///
    /// The expectations are the pin's own literals, transcribed from the
    /// handler lines each doc comment cites. They are transcriptions and not
    /// captures: the byte comparison against a recording of the pinned
    /// handlers is outstanding, and nothing here stands in for it.
    fn off_caps() -> Arc<ExperienceCaps> {
        Arc::new(ExperienceCaps::new(
            ExperienceClient::off(),
            GroupsClient::default(),
        ))
    }

    fn exchange(name: &str, method: &str, query: &str) -> CapExchange {
        CapExchange {
            name: name.to_owned(),
            path: format!("/caps/{name}"),
            method: method.to_owned(),
            query: query.to_owned(),
            range: None,
            body: Vec::new(),
            agent_id: Uuid::nil(),
            peer: None,
        }
    }

    async fn ask(caps: &Arc<ExperienceCaps>, name: &str, method: &str, query: &str) -> CapAnswer {
        (caps.service())(exchange(name, method, query)).await
    }

    fn body_of(answer: &CapAnswer) -> String {
        String::from_utf8(answer.body.clone()).expect("a reply a cap wrote is UTF-8")
    }

    /// `RegionExperiencesGetHandler` 1228–1283 and `GroupExperiencesGetHandler`
    /// 928–947: the two caps that read no service and no estate store answer
    /// their whole body with the connector off — every estate list `<undef />`
    /// and `default` the empty uuid, which is what the pin writes for an estate
    /// that stores none, and the group cap the always-empty array whatever the
    /// query carries, because the group id is read from a `Query` key
    /// `BuildQueryHashtable` never populates (TB392).
    #[tokio::test]
    async fn the_two_caps_that_read_no_service_answer_their_whole_body() {
        let caps = off_caps();

        let region = ask(&caps, REGION_EXPERIENCES, "GET", "").await;
        assert!(region.handled);
        assert_eq!(region.status, StatusCode::OK);
        assert_eq!(
            body_of(&region),
            concat!(
                "<llsd><map><key>allowed</key><undef />",
                "<key>blocked</key><undef />",
                "<key>default</key><uuid /><key>disabled</key><undef />",
                "<key>trusted</key><undef />",
                "</map></llsd>",
            )
        );

        for query in [
            "",
            "group_id=00000000-0000-0000-0000-0000000000b1",
            "00000000-0000-0000-0000-0000000000b1",
            "=00000000-0000-0000-0000-0000000000b1",
        ] {
            let group = ask(&caps, GROUP_EXPERIENCES, "GET", query).await;
            assert!(group.handled, "{query:?}");
            assert_eq!(group.status, StatusCode::OK, "{query:?}");
            assert_eq!(
                body_of(&group),
                "<llsd><map><key>experience_ids</key><array></array></map></llsd>",
                "{query:?}"
            );
        }
    }

    /// `ExperienceQueryGetHandler` 890–906, the behaviour the row names: every
    /// id that parses answers `true` and nothing else does, so the viewer
    /// clears nothing. The csv is split on `,`, each part trimmed with
    /// `String.Trim`, and read with `UUID.TryParse`; a part that does not parse
    /// contributes no key and the rest still do. An absent or empty `experiences`
    /// writes the empty inner map, which is the same document the pin writes.
    #[tokio::test]
    async fn experience_query_answers_true_for_every_id_that_parses() {
        let caps = off_caps();
        let one = Uuid::from_u128(0x1000);
        let two = Uuid::from_u128(0x2000);
        let head = "<?xml version=\"1.0\" ?><llsd><map><key>experiences</key><map>";
        let tail = "</map></map></llsd>";
        let entry = |id: Uuid| format!("<key>{id}</key><boolean>true</boolean>");

        let cases = [
            ("", format!("{head}{tail}")),
            ("experiences=", format!("{head}{tail}")),
            ("experiences=not-a-uuid", format!("{head}{tail}")),
            (
                &format!("experiences={one}"),
                format!("{head}{}{tail}", entry(one)),
            ),
            (
                &format!("experiences={one},{two}"),
                format!("{head}{}{}{tail}", entry(one), entry(two)),
            ),
            // The pin trims with `String.Trim`, so the spaces around the second
            // id do not stop it parsing.
            (
                &format!("experiences={one},%20{two}"),
                format!("{head}{}{}{tail}", entry(one), entry(two)),
            ),
            // A malformed part contributes no key; the parts either side do.
            (
                &format!("experiences={one},not-a-uuid,{two}"),
                format!("{head}{}{}{tail}", entry(one), entry(two)),
            ),
        ];
        for (query, expected) in cases {
            let answer = ask(&caps, EXPERIENCE_QUERY, "GET", query).await;
            assert!(answer.handled, "{query:?}");
            assert_eq!(answer.status, StatusCode::OK, "{query:?}");
            assert_eq!(body_of(&answer), expected, "{query:?}");
        }
    }

    /// The seven caps that read the connector answer the 404 a request to an
    /// unregistered cap path takes when the connector is off: `service_error`
    /// maps `ExperienceClientError::Disabled` to `CapAnswer::miss`, with no
    /// body and the listener's own content type. At the pin the module
    /// registers nothing at all without a connector (`RegionLoaded` 98–103
    /// returns), so the viewer's request to the path finds no handler and the
    /// listener answers 404 there too; the two agree. The three caps that do
    /// not agree are the two above and `ExperienceQuery`, and deviation 1 in
    /// `docs/found/Q643.md` records the difference.
    #[tokio::test]
    async fn the_seven_caps_that_read_the_connector_answer_404_when_it_is_off() {
        let caps = off_caps();
        let id = "00000000-0000-0000-0000-000000001000";
        let cases = [
            (GET_EXPERIENCES, ""),
            (GET_ADMIN_EXPERIENCES, ""),
            (GET_CREATOR_EXPERIENCES, ""),
            (GET_EXPERIENCE_INFO, &format!("public_id={id}")),
            (IS_EXPERIENCE_ADMIN, &format!("experience_id={id}")),
            (IS_EXPERIENCE_CONTRIBUTOR, &format!("experience_id={id}")),
            (FIND_EXPERIENCE_BY_NAME, "query=alpha"),
        ];
        for (name, query) in cases {
            let answer = ask(&caps, name, "GET", query).await;
            assert!(!answer.handled, "{name} {query:?}");
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{name} {query:?}");
            assert!(answer.body.is_empty(), "{name} {query:?}");
        }
    }

    /// The pin registers all ten for GET only: each read handler's second
    /// constructor passes `"GET"` to `BaseStreamHandler` — the ten
    /// `base("GET", path, null, null)` lines at 784, 882, 922, 1148, 1184,
    /// 1222, 1298, 1364, 1411 and 1461, against the two write handlers'
    /// `base("POST", path)` at 965 and 1035 — so a request of any other method
    /// finds no handler on the path. Ferroan answers the same miss before it
    /// dispatches on the name, and a name it does not know takes the same
    /// branch: the four write caps are P5.51c and P5.52, and this row grants
    /// none of them.
    #[tokio::test]
    async fn a_method_that_is_not_get_and_an_unknown_name_miss() {
        let caps = off_caps();
        let names = READ_CAPS.iter().copied().chain([
            "AgentExperiences",
            "UpdateExperience",
            "GetMetadata",
            "NotACap",
        ]);
        for name in names {
            for method in ["POST", "PUT", "DELETE", "HEAD", "PATCH", ""] {
                let answer = ask(&caps, name, method, "experiences=").await;
                assert!(!answer.handled, "{name} {method}");
                assert_eq!(answer.status, StatusCode::NOT_FOUND, "{name} {method}");
                assert!(answer.body.is_empty(), "{name} {method}");
            }
        }
    }

    // ---- the capture ----

    use serde_json::Value;
    use sha2::Digest as _;
    use std::collections::HashMap;

    /// `fixtures/experience/caps.json`: the ten read handlers' recorded bytes
    /// and the service replies they were answered from, written by
    /// `cargo xtask experience caps-generate` from
    /// `tools/experience-caps-oracle`. Both halves come out of the pin. The
    /// bytes are what the pin's own handler classes returned running the pin's
    /// own module over a stub service holding the row's data; the replies are
    /// the bytes the pin's own served post handler answered the form the pin's
    /// own connector posted for the same data. Nothing here is re-encoded by
    /// this crate.
    fn caps_fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/experience/caps.json"
        );
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        assert_eq!(fixture["backend"], serde_json::json!("in-process"));
        fixture
    }

    /// The two power bits and the content type the capture read out of the
    /// pin's assemblies, against the three this module carries: a pin that
    /// moved a bit or the layer's default content type moves the capture, and
    /// this is the test that says the module moved with it.
    #[test]
    fn the_capture_reads_the_bits_and_the_content_type_the_module_carries() {
        let powers = &caps_fixture()["powers"];
        assert_eq!(powers["experience_admin"].as_u64(), Some(EXPERIENCE_ADMIN));
        assert_eq!(
            powers["experience_creator"].as_u64(),
            Some(EXPERIENCE_CREATOR)
        );
        assert_eq!(powers["default_content_type"].as_str(), Some(CONTENT_TYPE));
    }

    fn hex(text: &str) -> Vec<u8> {
        let text = text.as_bytes();
        assert_eq!(text.len() % 2, 0, "an odd hex length");
        (0..text.len() / 2)
            .map(|i| {
                let digit = |byte: u8| match byte {
                    b'0'..=b'9' => byte - b'0',
                    b'a'..=b'f' => byte - b'a' + 10,
                    b'A'..=b'F' => byte - b'A' + 10,
                    other => panic!("not a hex digit: {}", other as char),
                };
                (digit(text[2 * i]) << 4) | digit(text[2 * i + 1])
            })
            .collect()
    }

    /// The groups body one case is answered with: the membership rows the
    /// capture's `group_powers` names, in the shape Q33d recorded from the pin
    /// at `fixtures/group-memberships/member.xml`. The powers themselves are
    /// this row's case data; the body's shape is that recording's, and
    /// [`GroupsClient::memberships`] reading it back is asserted per case.
    fn groups_document(powers: &serde_json::Map<String, Value>) -> Vec<u8> {
        let mut rows = String::new();
        for (index, (group, value)) in powers.iter().enumerate() {
            rows.push_str(&format!(
                "<m-{index} type=\"List\"><GroupID>{group}</GroupID>\
                 <GroupPowers>{}</GroupPowers></m-{index}>",
                value.as_u64().expect("a power mask")
            ));
        }
        format!(
            "<?xml version=\"1.0\"?><ServerResponse><RESULT type=\"List\">{rows}</RESULT></ServerResponse>"
        )
        .into_bytes()
    }

    /// What a row on [`NOT_REPRODUCED`] answers and posts instead of its own
    /// recorded bytes and forms.
    enum StandsIn {
        /// The bytes the capture records for another row, with the forms the
        /// capture recorded for this one: the deviation is in the answer and
        /// not in the calls, so what is compared is still the pin's own output.
        Captured(&'static str),
        /// What this module answers and posts, written out because the capture
        /// records the pin's answer for these rows and not this one's: the row
        /// measures a piece of the pin this crate does not carry, and the
        /// literals are what make the difference fail rather than pass silently
        /// if this module's own behaviour moves under it. They are regression
        /// guards on this module and not conformance proofs — no captured row
        /// states what this module owes until the row that owns the missing
        /// piece lands, and deriving them from a captured row that happens to
        /// carry the same bytes would claim an equivalence the fixture does not
        /// establish. Two of the three do coincide that way:
        /// `admin powers without presence` with `admin owned only`, and
        /// `is-admin powers without presence` with `is-admin power holder`.
        Written {
            body: &'static str,
            forms: &'static [&'static str],
        },
    }

    /// The recorded rows this module does not answer with the pin's own bytes,
    /// each with the deviation that says why and what it answers instead. None
    /// is dropped. The first is a defect in the pin, and [AGENTS.md]
    /// (../../../AGENTS.md) §1 keeps a bug's observable behaviour only where
    /// something depends on it. The other three are deviations 3 and 8 in
    /// `docs/found/Q643.md`: pieces of the pin — the estate lists, the
    /// presence the group powers belong to — that this crate does not carry
    /// yet, each naming the item that will. Deviation 2's row, `permissions
    /// agent never seen`, came off this table with Q644: the connect-time
    /// permission cache the pin answers it from is this module's now, and the
    /// replay fills it the way the login does, so the row is answered with the
    /// pin's own bytes.
    const NOT_REPRODUCED: &[(&str, &str, StandsIn)] = &[
        (
            "info no key",
            "deviation 9 in docs/found/Q643.md and TB393: `GetValues` answers null \
             for an absent key and the handler's `foreach` throws, so the pin \
             answers its layer's 500 where this answers the empty array an id it \
             cannot resolve gives",
            StandsIn::Captured("info missing id"),
        ),
        (
            "region estate set",
            "deviation 3 in docs/found/Q643.md: the three lists come from \
             `RegionInfo.EstateSettings`, which P5.16d (Q720) stores and P5.54 \
             (Q722) reads into the cap; until then this answers the empty estate, \
             the shape the pin writes for an estate that stores none",
            StandsIn::Captured("region estate empty"),
        ),
        (
            "admin powers without presence",
            "deviation 8 in docs/found/Q643.md: the pin gates the group read on a \
             scene presence (532–541) and answers the owned ids alone when the \
             agent has none; this holds no such cache and reads the groups \
             service, so the gate is always open and the group read is made",
            StandsIn::Written {
                body: "<llsd><map><key>experience_ids</key><array>\
                       <uuid>66666666-6666-4666-8666-666666666666</uuid>\
                       <uuid>77777777-7777-4777-8777-777777777777</uuid>\
                       </array></map></llsd>",
                forms: &[
                    "METHOD=getagentexperiences&AGENT=11111111-1111-4111-8111-111111111111",
                    "METHOD=getexperiencesforgroups&id_0=33333333-3333-4333-8333-333333333333",
                ],
            },
        ),
        (
            "is-admin powers without presence",
            "deviation 8 in docs/found/Q643.md, as above at 592–597: the pin \
             answers false for an agent it holds no presence for, and this reads \
             the groups service and answers the bit the agent's groups carry",
            StandsIn::Written {
                body: "<?xml version=\"1.0\" ?><llsd><map><key>status</key>\
                       <boolean>true</boolean></map></llsd>",
                forms: &["METHOD=getexperienceinfos&id_0=66666666-6666-4666-8666-666666666666"],
            },
        ),
    ];

    /// The body the capture records for one row, read by label.
    fn recorded_body<'a>(cases: &'a [Value], label: &str) -> &'a str {
        cases
            .iter()
            .find(|row| row["label"].as_str() == Some(label))
            .and_then(|row| row["body"].as_str())
            .unwrap_or_else(|| panic!("the capture holds no row {label} to read a body from"))
    }

    /// The two loopback services one case is answered by. `/experience` answers
    /// the recorded document for the exact form posted and keeps every form it
    /// received, so a case whose client posted a different form fails on the
    /// bytes of the form and not only on the reply; `/groups` answers the case's
    /// powers. A form nothing recorded answers 500 and is kept, so an unrecorded
    /// call is visible rather than silently served.
    struct CapsStub {
        replies: std::sync::Mutex<HashMap<String, Vec<u8>>>,
        forms: std::sync::Mutex<Vec<String>>,
        groups: std::sync::Mutex<Vec<u8>>,
        group_forms: std::sync::Mutex<Vec<String>>,
    }

    impl CapsStub {
        async fn spawn(
            replies: HashMap<String, Vec<u8>>,
            groups: Vec<u8>,
        ) -> (Arc<CapsStub>, u16, tokio::task::JoinHandle<()>) {
            let stub = Arc::new(CapsStub {
                replies: std::sync::Mutex::new(replies),
                forms: std::sync::Mutex::new(Vec::new()),
                groups: std::sync::Mutex::new(groups),
                group_forms: std::sync::Mutex::new(Vec::new()),
            });
            let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = socket.local_addr().unwrap().port();
            let experience = Arc::clone(&stub);
            let served = Arc::clone(&stub);
            let app = axum::Router::new()
                .route(
                    "/experience",
                    axum::routing::post(move |body: String| {
                        let state = Arc::clone(&experience);
                        async move {
                            state.forms.lock().unwrap().push(body.clone());
                            match state.replies.lock().unwrap().get(&body).cloned() {
                                Some(reply) => (
                                    axum::http::StatusCode::OK,
                                    [(axum::http::header::CONTENT_TYPE, "application/xml")],
                                    reply,
                                ),
                                None => (
                                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                    [(axum::http::header::CONTENT_TYPE, "application/xml")],
                                    Vec::new(),
                                ),
                            }
                        }
                    }),
                )
                .route(
                    "/groups",
                    axum::routing::post(move |body: String| {
                        let state = Arc::clone(&served);
                        async move {
                            state.group_forms.lock().unwrap().push(body);
                            let reply = state.groups.lock().unwrap().clone();
                            (
                                axum::http::StatusCode::OK,
                                [(axum::http::header::CONTENT_TYPE, "application/xml")],
                                reply,
                            )
                        }
                    }),
                );
            let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
            (stub, port, task)
        }

        fn take_forms(&self) -> Vec<String> {
            std::mem::take(&mut *self.forms.lock().unwrap())
        }
    }

    /// Every recorded row, replayed through the real path: `ExperienceCaps`
    /// over a client pointed at the recorded service and a groups client
    /// pointed at the recorded powers, driven through `service` with the
    /// recorded name, path, method, query and agent. The status, the content
    /// type, the whole body and its digest are compared with the pin's, and the
    /// forms the client posted are compared with the forms the pin's own
    /// connector posted for the same data — the pin's per-id reads, or the one
    /// coalesced read where deviation 4 says this side makes one.
    #[tokio::test]
    async fn every_recorded_cap_answers_the_pinned_bytes() {
        let fixture = caps_fixture();
        let cases = fixture["cases"].as_array().expect("the cases");
        assert!(!cases.is_empty(), "the capture recorded no case");
        let mut replayed = 0;
        for case in cases {
            let label = case["label"]
                .as_str()
                .unwrap_or_else(|| panic!("a recorded row without a label"));
            let wire = case["wire"].as_array().expect("the wire rows");
            let mut replies = HashMap::new();
            // The shapes a row's reads come in. Every one is served from the
            // reply map; each is selected only where the row says so. `pin` is a
            // read the pin's own module makes. `coalesced` is the single read
            // this side makes where the pin makes one per id (deviation 4), so a
            // row that recorded one is expected to post that and nothing else:
            // a client posting the pin's per-id forms instead would be served
            // all the same and would fail on the forms it posted. `gated` is a
            // read the pin's scene presence gate closes and this side's does not
            // (deviation 8); its forms are named by the row's own entry in
            // `NOT_REPRODUCED`, so a gated read never enters the selection here.
            // A call that threw on the pin's side records no form at all, and
            // none of them does.
            let mut pin_forms = Vec::new();
            let mut coalesced_forms = Vec::new();
            let mut gated_forms = Vec::new();
            for row in wire {
                assert!(
                    !row["threw"].as_bool().unwrap_or(false),
                    "{label}: the capture's own service call threw {}",
                    row["threw_type"].as_str().unwrap_or("?")
                );
                let form = row["form"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{label}: a recorded service call with no form"));
                let reply = row["reply"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{label}: a recorded call with no reply"));
                replies.insert(form.to_owned(), hex(reply));
                match row["shape"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{label}: a recorded call with no shape"))
                {
                    "pin" => pin_forms.push(form.to_owned()),
                    "coalesced" => coalesced_forms.push(form.to_owned()),
                    "gated" => gated_forms.push(form.to_owned()),
                    other => panic!("{label}: an unknown wire shape {other}"),
                }
            }
            let powers = case["group_powers"]
                .as_object()
                .unwrap_or_else(|| panic!("{label}: no group powers object"))
                .clone();
            let (stub, port, task) = CapsStub::spawn(replies, groups_document(&powers)).await;
            let config = Config::parse(&format!(
                "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n\
                 [ExperienceService]\nExperienceServerURI = http://127.0.0.1:{port}\n\
                 [Groups]\nEnabled = true\nModule = Groups Module V2\n\
                 ServicesConnectorModule = Groups Remote Service Connector\n\
                 GroupsServerURI = http://127.0.0.1:{port}\n"
            ))
            .unwrap();
            let client = ExperienceClient::open(&config).await.unwrap();
            assert!(client.enabled(), "{label}: the connector did not open");
            let groups = GroupsClient::from_config(&config).unwrap();
            // The powers the capture recorded are the powers the groups reader
            // answers for the body this test serves, so the case data and the
            // wire agree before a byte is compared.
            let mut want = std::collections::BTreeMap::new();
            for (group, value) in &powers {
                want.insert(
                    Uuid::parse_str(group).unwrap_or_else(|_| panic!("{label}: a group id")),
                    value.as_u64().expect("a power mask"),
                );
            }
            assert_eq!(
                &groups.memberships(client_agent(case)).await.unwrap(),
                &want,
                "{label}: the groups reader did not answer the recorded powers"
            );
            // Q644: the `GetExperiences` rows are answered from the
            // connect-time permission cache, so where the pin's `OnNewClient`
            // filled it (`cache_seen`), the fill the login runs happens here
            // before the request, and the row's own recorded wire — the pin's
            // connector's form and the pin's served handler's reply — serves
            // it. The rows whose cap reads no permission need no fill: the pin
            // filled their caches too, but nothing in their answers reads one,
            // and the wire records no fill form for them to serve.
            let fill_client = client.clone();
            let caps = Arc::new(ExperienceCaps::new(client, groups));
            if case["cap"].as_str() == Some("GetExperiences")
                && case["cache_seen"].as_bool().unwrap_or(false)
            {
                fill_client.fill_permissions(client_agent(case)).await;
            }
            let answer = (caps.service())(CapExchange {
                name: case["cap"].as_str().expect("a cap").to_owned(),
                path: case["path"].as_str().expect("a path").to_owned(),
                method: case["method"].as_str().expect("a method").to_owned(),
                query: case["query"].as_str().expect("a query").to_owned(),
                range: None,
                body: Vec::new(),
                agent_id: client_agent(case),
                peer: None,
            })
            .await;
            // What this row is expected to answer and to post, and the note
            // that goes on every failure. A row on `NOT_REPRODUCED` answers and
            // posts what that table says; a row whose handler threw answers the
            // 500 the pin's layer answers that throw produces and writes no
            // body; every other row answers its own recorded bytes with the
            // forms the capture recorded for it.
            let found = NOT_REPRODUCED.iter().find(|(row, _, _)| *row == label);
            assert!(
                gated_forms.is_empty() || found.is_some(),
                "{label}: the capture recorded a presence-gated read on a row \
                 that is not on NOT_REPRODUCED"
            );
            let thrown = case["threw"].as_bool().unwrap_or(false);
            let note = match found {
                Some((_, why, _)) => format!(" — {why}"),
                None if thrown => format!(
                    " — the pin's handler threw {} and its layer answered the 500",
                    case["threw_type"].as_str().unwrap_or("?")
                ),
                None => String::new(),
            };
            let recorded_forms = if coalesced_forms.is_empty() {
                pin_forms
            } else {
                coalesced_forms
            };
            // The two rows whose pinned handler threw record status 200 and no
            // body, because the oracle runs the handler in-process and Robust's
            // HTTP layer is not in the loop: the response keeps its default
            // status and the handler returns no bytes. The 500 asserted below is
            // therefore read off the pin's layer and not taken from the capture,
            // and deviation 9 in docs/found/Q643.md says so. `BaseHttpServer.cs`
            // at Pin10: `OnRequest` 559 hands every request to `HandleRequest`
            // 591, whose stream-handler dispatch at 724 has no `catch` of its
            // own before 852, so a handler's throw reaches the
            // `catch (Exception e)` at 870, which sets
            // `StatusCode = (int)HttpStatusCode.InternalServerError` at 875,
            // takes `responseData` from `response.RawBuffer` at 876 and sends at
            // 877. The body is empty because
            // `GetExperienceInfoGetHandler.ProcessRequest` 1304–1348 builds its
            // string in a local and returns the bytes only at 1347, so both
            // throws — the `foreach` over a null `GetValues` at 1314 and
            // `UUID.Parse` at 1316 — precede any write to the response.
            let want_status = if thrown && found.is_none() {
                500u16
            } else {
                case["status"].as_u64().expect("a status") as u16
            };
            let want_body = match found.map(|(_, _, stands_in)| stands_in) {
                Some(StandsIn::Captured(other)) => recorded_body(cases, other).to_owned(),
                Some(StandsIn::Written { body, .. }) => (*body).to_owned(),
                None if thrown => String::new(),
                None => case["body"].as_str().expect("a body").to_owned(),
            };
            let want_forms = match found.map(|(_, _, stands_in)| stands_in) {
                Some(StandsIn::Written { forms, .. }) => {
                    forms.iter().map(|form| (*form).to_owned()).collect()
                }
                // `permissions agent never seen` (Q644): the pin's module
                // posts nothing on this row — its handler reads the cache
                // `OnNewClient` never filled (`cache_call` is null) — and
                // neither does this side now. The wire records the form
                // because Q643's per-request read posted it; the row answers
                // the pin's own bytes with no form posted.
                _ if case["cap"].as_str() == Some("GetExperiences")
                    && !case["cache_seen"].as_bool().unwrap_or(false) =>
                {
                    Vec::new()
                }
                _ => recorded_forms,
            };

            let posted = stub.take_forms();
            assert_eq!(posted, want_forms, "{label}: the forms posted differ{note}");
            assert!(answer.handled, "{label}: the cap was not handled{note}");
            assert_eq!(
                answer.status.as_u16(),
                want_status,
                "{label}: the status differs{note}"
            );
            assert_eq!(
                answer.content_type,
                case["content_type"].as_str().expect("a content type"),
                "{label}: the content type differs{note}"
            );
            let text = String::from_utf8(answer.body.clone()).expect("a UTF-8 body");
            assert_eq!(text, want_body, "{label}: the body differs{note}");
            // The length and the digest are the row's own only where the row is
            // the row: a substituted body has no recorded length or digest.
            if found.is_none() && !thrown {
                assert_eq!(
                    text.len(),
                    case["body_length"].as_u64().expect("a length") as usize,
                    "{label}: the body length differs{note}"
                );
                let sha: String = sha2::Sha256::digest(&answer.body)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                assert_eq!(
                    sha,
                    case["body_sha256"].as_str().expect("a digest"),
                    "{label}: the digest differs{note}"
                );
            }
            task.abort();
            replayed += 1;
        }
        assert_eq!(replayed, cases.len(), "not every recorded row ran");
    }

    fn client_agent(case: &Value) -> Uuid {
        Uuid::parse_str(case["agent"].as_str().expect("an agent"))
            .unwrap_or_else(|_| panic!("a recorded agent that is not a uuid"))
    }

    // ---- ExperiencePreferences (Q644) ----

    const PREFS_AGENT: &str = "11111111-1111-4111-8111-111111111111";
    const PREFS_PATH: &str = "/caps/00000000-0000-4000-8000-000000000643";
    const PREFS_ALLOWED: &str = "66666666-6666-4666-8666-666666666666";
    const PREFS_BLOCKED: &str = "77777777-7777-4777-8777-777777777777";

    /// The config the replay rows run over, as a helper: the connector open
    /// over a stub, the groups section the caps constructor reads.
    fn prefs_config(port: u16) -> Config {
        Config::parse(&format!(
            "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n\
             [ExperienceService]\nExperienceServerURI = http://127.0.0.1:{port}\n\
             [Groups]\nEnabled = true\nModule = Groups Module V2\n\
             ServicesConnectorModule = Groups Remote Service Connector\n\
             GroupsServerURI = http://127.0.0.1:{port}\n"
        ))
        .unwrap()
    }

    async fn prefs_caps(
        replies: HashMap<String, Vec<u8>>,
    ) -> (
        Arc<ExperienceCaps>,
        ExperienceClient,
        tokio::task::JoinHandle<()>,
    ) {
        let (_stub, port, task) =
            CapsStub::spawn(replies, groups_document(&serde_json::Map::new())).await;
        let config = prefs_config(port);
        let client = ExperienceClient::open(&config).await.unwrap();
        assert!(client.enabled(), "the connector did not open");
        let groups = GroupsClient::from_config(&config).unwrap();
        (
            Arc::new(ExperienceCaps::new(client.clone(), groups)),
            client,
            task,
        )
    }

    fn prefs_exchange(method: &str, query: &str, agent: &str) -> CapExchange {
        CapExchange {
            name: EXPERIENCE_PREFERENCES.to_owned(),
            path: PREFS_PATH.to_owned(),
            method: method.to_owned(),
            query: query.to_owned(),
            range: None,
            body: Vec::new(),
            agent_id: Uuid::parse_str(agent).unwrap(),
            peer: None,
        }
    }

    /// 169-188's dispatch: GET is the cache's read, PUT and DELETE are Q669's
    /// and answer the miss until that row lands, and every other method takes
    /// the default branch's 405 with no body. A dispatch that read the cache
    /// on PUT, or let POST fall through to the miss, goes red here.
    #[tokio::test]
    async fn the_preferences_cap_dispatches_the_methods_the_pin_dispatches() {
        let (caps, _client, task) = prefs_caps(HashMap::new()).await;
        for method in ["PUT", "DELETE"] {
            let answer = (caps.service())(prefs_exchange(method, PREFS_ALLOWED, PREFS_AGENT)).await;
            assert!(
                !answer.handled,
                "{method}: Q669's row has not landed, so the miss answers unhandled"
            );
            assert_eq!(
                answer.status.as_u16(),
                404,
                "{method}: the miss answers 404"
            );
        }
        for method in ["POST", "HEAD", "PATCH", "OPTIONS"] {
            let answer = (caps.service())(prefs_exchange(method, PREFS_ALLOWED, PREFS_AGENT)).await;
            assert!(answer.handled, "{method}: the default branch answers");
            assert_eq!(
                answer.status.as_u16(),
                405,
                "{method}: the default branch sets 405"
            );
            assert!(answer.body.is_empty(), "{method}: the 405 carries no body");
            assert_eq!(answer.content_type, CONTENT_TYPE);
        }
        task.abort();
    }

    /// Deviation 1's gate on the name: a region that never opened the
    /// connector registered no path, and the name misses like any other
    /// unregistered one — before the dispatch reads a method.
    #[tokio::test]
    async fn the_preferences_cap_misses_when_the_connector_is_off() {
        let config = Config::parse("[Modules]\n").unwrap();
        let client = ExperienceClient::open(&config).await.unwrap();
        assert!(!client.enabled());
        let groups = GroupsClient::from_config(&config).unwrap();
        let caps = Arc::new(ExperienceCaps::new(client, groups));
        let answer = (caps.service())(prefs_exchange("GET", PREFS_ALLOWED, PREFS_AGENT)).await;
        assert!(!answer.handled, "the unregistered name misses");
        assert_eq!(answer.status.as_u16(), 404);
    }

    /// 213-238's GET over a filled cache. The id is the whole query and goes
    /// through the loose static `UUID.Parse`, so the compact spelling and the
    /// one carrying a tail both answer the parsed dashed id; a malformed value
    /// and the empty query take the registered handler's own catch's 500 with
    /// no body; a query that carries the path makes the pin's `Split` answer
    /// three parts and the handler writes nothing, the empty 200; and an
    /// experience the entry does not hold answers `<undef />` in both arrays
    /// with the 200. A handler that read a `key=value` term, trimmed the tail,
    /// or answered the miss for `None` goes red on one of these.
    #[tokio::test]
    async fn the_preferences_get_answers_the_cache_for_the_id_the_query_names() {
        let form = format!("METHOD=getpermissions&agent_id={PREFS_AGENT}");
        let mut replies = HashMap::new();
        replies.insert(
            form,
            b"<?xml version=\"1.0\"?>\n<ServerResponse>\n\
              <uuid_0>66666666-6666-4666-8666-666666666666</uuid_0>\n\
              <perm_0>True</perm_0>\n\
              <uuid_1>77777777-7777-4777-8777-777777777777</uuid_1>\n\
              <perm_1>False</perm_1>\n\
              </ServerResponse>"
                .to_vec(),
        );
        let (caps, client, task) = prefs_caps(replies).await;
        // The login's fill has run, so the cache holds the agent's entry.
        client
            .fill_permissions(Uuid::parse_str(PREFS_AGENT).unwrap())
            .await;

        let allowed_body = format!(
            "<llsd><map><key>blocked</key><array><undef /></array>\
             <key>experiences</key><array><uuid>{PREFS_ALLOWED}</uuid></array></map></llsd>"
        );
        let blocked_body = format!(
            "<llsd><map><key>blocked</key><array><uuid>{PREFS_BLOCKED}</uuid></array>\
             <key>experiences</key><array><undef /></array></map></llsd>"
        );
        let none_body = "<llsd><map><key>blocked</key><array><undef /></array>\
             <key>experiences</key><array><undef /></array></map></llsd>"
            .to_owned();

        // The allowed experience: the id under `experiences`, undef under
        // `blocked`, the 200 and the layer's content type.
        let answer = (caps.service())(prefs_exchange("GET", PREFS_ALLOWED, PREFS_AGENT)).await;
        assert!(answer.handled);
        assert_eq!(answer.status.as_u16(), 200);
        assert_eq!(answer.content_type, CONTENT_TYPE);
        assert_eq!(
            String::from_utf8_lossy(&answer.body),
            allowed_body,
            "the allowed answer differs"
        );
        // The blocked experience: the other way round.
        let answer = (caps.service())(prefs_exchange("GET", PREFS_BLOCKED, PREFS_AGENT)).await;
        assert_eq!(answer.status.as_u16(), 200);
        assert_eq!(
            String::from_utf8_lossy(&answer.body),
            blocked_body,
            "the blocked answer differs"
        );
        // The compact spelling: the answer carries the parsed dashed id, the
        // id the pin's `UUID.Parse` wrote.
        let answer = (caps.service())(prefs_exchange(
            "GET",
            &PREFS_ALLOWED.replace('-', ""),
            PREFS_AGENT,
        ))
        .await;
        assert_eq!(
            String::from_utf8_lossy(&answer.body),
            allowed_body,
            "the compact spelling did not answer the parsed dashed id"
        );
        // The spelling carrying a tail: the parse ignores the tail.
        let answer = (caps.service())(prefs_exchange(
            "GET",
            &format!("{PREFS_ALLOWED}tail"),
            PREFS_AGENT,
        ))
        .await;
        assert_eq!(
            String::from_utf8_lossy(&answer.body),
            allowed_body,
            "the tail was not ignored"
        );
        // An experience the entry does not hold: both arrays undef, the 200.
        let answer = (caps.service())(prefs_exchange(
            "GET",
            "99999999-9999-4999-8999-999999999999",
            PREFS_AGENT,
        ))
        .await;
        assert_eq!(answer.status.as_u16(), 200);
        assert_eq!(
            String::from_utf8_lossy(&answer.body),
            none_body,
            "the not-held answer differs"
        );
        // The malformed value and the empty query: `UUID.Parse` throws and
        // the registered handler's catch answers the 500 with no body.
        for query in ["not-a-uuid", ""] {
            let answer = (caps.service())(prefs_exchange("GET", query, PREFS_AGENT)).await;
            assert!(answer.handled, "the throw is the handler's own answer");
            assert_eq!(
                answer.status.as_u16(),
                500,
                "the malformed query {query:?} did not answer the 500"
            );
            assert!(answer.body.is_empty(), "the 500 carries no body");
        }
        // The query carrying the path: the pin's `Split` answers three parts
        // and the handler writes nothing — the empty 200.
        let answer = (caps.service())(prefs_exchange(
            "GET",
            &format!("{PREFS_PATH}?{PREFS_ALLOWED}"),
            PREFS_AGENT,
        ))
        .await;
        assert!(answer.handled);
        assert_eq!(answer.status.as_u16(), 200);
        assert!(
            answer.body.is_empty(),
            "the three-part split wrote nothing, got {}",
            String::from_utf8_lossy(&answer.body)
        );
        task.abort();
    }

    // ---- the preferences replay (Q644) ----

    /// `fixtures/experience/preferences.json` with its pin: the permission
    /// cache's rows and the `ExperiencePreferences` handler over it, recorded
    /// by `cargo xtask experience preferences-generate` from the pinned
    /// module's own cache, its own registered `SimpleStreamHandler` and its
    /// own connector over its own served post handler.
    fn preferences_fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/experience/preferences.json"
        );
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        assert_eq!(fixture["backend"], serde_json::json!("in-process"));
        fixture
    }

    /// The served-post stub the preference replay runs over: a queue of the
    /// row's own recorded (form, reply) pairs, answered in the order the steps
    /// post them, so a refill's two fills are served the two replies each. A
    /// pair whose reply the capture records as null is the failed post — the
    /// service threw behind it — and the stub answers the 500 the layer's
    /// catch produced, which is the failure the Rust fill folds. A post whose
    /// form is not in the queue answers the same 500 and lands in the posted
    /// log, so a port that read the service where the pin reads its cache
    /// goes red on the log rather than being served a reply it should not get.
    struct PrefStub {
        queue: std::sync::Mutex<Vec<(String, Option<Vec<u8>>)>>,
        posted: std::sync::Mutex<Vec<String>>,
    }

    impl PrefStub {
        async fn spawn(
            queue: Vec<(String, Option<Vec<u8>>)>,
        ) -> (Arc<PrefStub>, u16, tokio::task::JoinHandle<()>) {
            let stub = Arc::new(PrefStub {
                queue: std::sync::Mutex::new(queue),
                posted: std::sync::Mutex::new(Vec::new()),
            });
            let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = socket.local_addr().unwrap().port();
            let state = Arc::clone(&stub);
            let app = axum::Router::new().route(
                "/experience",
                axum::routing::post(move |body: String| {
                    let state = Arc::clone(&state);
                    async move {
                        state.posted.lock().unwrap().push(body.clone());
                        let mut queue = state.queue.lock().unwrap();
                        let Some(index) = queue.iter().position(|(form, _)| *form == body) else {
                            return (
                                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                [(axum::http::header::CONTENT_TYPE, "application/xml")],
                                Vec::new(),
                            );
                        };
                        match queue.remove(index).1 {
                            Some(reply) => (
                                axum::http::StatusCode::OK,
                                [(axum::http::header::CONTENT_TYPE, "application/xml")],
                                reply,
                            ),
                            None => (
                                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                [(axum::http::header::CONTENT_TYPE, "application/xml")],
                                Vec::new(),
                            ),
                        }
                    }
                }),
            );
            let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
            (stub, port, task)
        }

        fn take_posted(&self) -> Vec<String> {
            std::mem::take(&mut *self.posted.lock().unwrap())
        }
    }

    /// The path the replay's exchanges carry. The capture's registered path
    /// is `UUID.Random()` per run, so the one row whose query carries the path
    /// records it as the `{registered_path}` token and the replay substitutes
    /// this; the handler's split counts on the token's occurrences exactly as
    /// the pin's does on its own.
    const PREF_REPLAY_PATH: &str = "/caps/00000000-0000-4000-8000-000000000643";

    fn pref_uuid(text: &Value, field: &str, label: &str) -> Uuid {
        Uuid::parse_str(
            text[field]
                .as_str()
                .unwrap_or_else(|| panic!("{label}: a {field}")),
        )
        .unwrap_or_else(|_| panic!("{label}: a {field} that is not a uuid"))
    }

    /// The recorded lists against the cache's own reads, in order: the cap's
    /// `foreach` enumerates the pin's insertion order, and a port that
    /// reordered, merged or dropped a row answers a different array.
    fn check_preference_lists(caps: &ExperienceCaps, agent: Uuid, step: &Value, label: &str) {
        let want_allowed: Vec<Uuid> = step["allowed"]
            .as_array()
            .unwrap_or_else(|| panic!("{label}: no allowed list"))
            .iter()
            .enumerate()
            .map(|(index, id)| {
                Uuid::parse_str(
                    id.as_str()
                        .unwrap_or_else(|| panic!("{label}: an allowed id")),
                )
                .unwrap_or_else(|_| panic!("{label}: allowed id {index} is not a uuid"))
            })
            .collect();
        let want_blocked: Vec<Uuid> = step["blocked"]
            .as_array()
            .unwrap_or_else(|| panic!("{label}: no blocked list"))
            .iter()
            .enumerate()
            .map(|(index, id)| {
                Uuid::parse_str(
                    id.as_str()
                        .unwrap_or_else(|| panic!("{label}: a blocked id")),
                )
                .unwrap_or_else(|_| panic!("{label}: blocked id {index} is not a uuid"))
            })
            .collect();
        assert_eq!(
            caps.allowed_experiences(agent),
            want_allowed,
            "{label}: the allowed list differs"
        );
        assert_eq!(
            caps.blocked_experiences(agent),
            want_blocked,
            "{label}: the blocked list differs"
        );
    }

    /// Every recorded preference row, replayed through the real path: one
    /// module's story per row, walked step by step over `ExperienceCaps` and
    /// the client behind it, served the pin's own wire. The fill posts the
    /// pin's form and leaves the pin's lists; the set returns the pin's bool,
    /// posts the pin's form and leaves the pin's lists; the GET and the
    /// dispatch answer the registered handler's own status, content type, body
    /// and digest with nothing posted; the permission and list steps read the
    /// cache's own answers. A port that filled lazily, merged a refill, wrote
    /// on a refused update, reordered an entry or answered the miss for `None`
    /// goes red on the row it diverges from.
    #[tokio::test]
    async fn every_recorded_preference_step_answers_the_pinned_values() {
        let fixture = preferences_fixture();
        let cases = fixture["cases"].as_array().expect("the cases");
        assert_eq!(cases.len(), 20, "the recorded row count");
        let mut replayed = 0;
        for case in cases {
            let label = case["label"]
                .as_str()
                .unwrap_or_else(|| panic!("a recorded row without a label"));
            assert!(
                !case["presence"].as_bool().expect("a presence flag"),
                "{label}: the script branch is Q721's; a recorded row with a \
                 presence answers a script call this row does not record"
            );
            assert!(
                case["path_is_caps_uuid"].as_bool().expect("a path shape"),
                "{label}: the registered path is not the pin's `/caps/` over \
                 `UUID.Random()` shape"
            );
            // The queue: the row's own recorded wire, in the order its steps
            // post it. A null reply is the failed post, served the 500. A
            // null form is the transport failure — the connector's own throw
            // against a dead endpoint — which queues nothing: the stub's miss
            // answers the error the failed fill folds, and the form it posted
            // is compared with the row's successful fill at the step.
            let mut queue = Vec::new();
            for step in case["steps"].as_array().expect("the steps") {
                let kind = step["kind"].as_str().expect("a kind");
                if let Some(wire) = step.get("wire") {
                    let Some(form) = wire["form"].as_str() else {
                        assert!(
                            wire["threw"].as_bool().expect("a threw flag"),
                            "{label}: the {kind} step recorded no form and no throw"
                        );
                        continue;
                    };
                    assert_eq!(
                        wire["posts"].as_u64().expect("a post count"),
                        1,
                        "{label}: the {kind} step's wire recorded {} posts",
                        wire["posts"].as_u64().expect("a post count")
                    );
                    match wire["reply"].as_str() {
                        Some(reply) => queue.push((form.to_owned(), Some(hex(reply)))),
                        None => {
                            assert!(
                                wire["threw"].as_bool().expect("a threw flag"),
                                "{label}: the {kind} step recorded no reply and no throw"
                            );
                            queue.push((form.to_owned(), None));
                        }
                    }
                }
            }
            let (stub, port, task) = PrefStub::spawn(queue).await;
            let config = Config::parse(&format!(
                "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n\
                 [ExperienceService]\nExperienceServerURI = http://127.0.0.1:{port}\n"
            ))
            .unwrap();
            let client = ExperienceClient::open(&config).await.unwrap();
            assert!(client.enabled(), "{label}: the connector did not open");
            let groups = GroupsClient::from_config(&config).unwrap();
            let caps = Arc::new(ExperienceCaps::new(client.clone(), groups));
            let agent = pref_uuid(case, "agent", label);
            // The form the row's first successful fill recorded, which the
            // connector builds the same way for every fill of the agent — the
            // form a failed fill posts, against the dead endpoint's stand-in.
            let mut row_fill_form: Option<String> = None;

            for step in case["steps"].as_array().expect("the steps") {
                let kind = step["kind"].as_str().expect("a kind");
                let step_label = format!("{label} ({kind})");
                match kind {
                    "fill" => {
                        client.fill_permissions(agent).await;
                        let posted = stub.take_posted();
                        assert_eq!(
                            posted.len(),
                            1,
                            "{step_label}: the fill posted {} forms",
                            posted.len()
                        );
                        match step["wire"]["form"].as_str() {
                            None => assert_eq!(
                                posted[0],
                                row_fill_form.as_deref().unwrap_or_else(|| panic!(
                                    "{label}: a failed fill in a row that recorded no \
                                     successful fill form"
                                )),
                                "{step_label}: the failed fill posted a different form \
                                 than the row's successful fill"
                            ),
                            Some(form) => {
                                assert_eq!(
                                    posted[0], form,
                                    "{step_label}: the fill posted a different form"
                                );
                                row_fill_form.get_or_insert_with(|| form.to_owned());
                            }
                        }
                        check_preference_lists(&caps, agent, step, &step_label);
                    }
                    "set" => {
                        let experience = pref_uuid(step, "experience", &step_label);
                        let allow = step["allow"].as_bool().expect("an allow flag");
                        let returned = caps
                            .set_experience_permissions(agent, experience, allow)
                            .await
                            .unwrap_or_else(|error| {
                                panic!("{step_label}: the set failed: {error}")
                            });
                        assert_eq!(
                            returned,
                            step["returned"].as_bool().expect("a recorded return"),
                            "{step_label}: the set returned differently"
                        );
                        assert_eq!(
                            stub.take_posted(),
                            vec![
                                step["wire"]["form"]
                                    .as_str()
                                    .expect("a set form")
                                    .to_owned()
                            ],
                            "{step_label}: the set posted a different form"
                        );
                        check_preference_lists(&caps, agent, step, &step_label);
                    }
                    "get" | "dispatch" => {
                        let query = step["query"]
                            .as_str()
                            .expect("a query")
                            .replace("{registered_path}", PREF_REPLAY_PATH);
                        let answer = (caps.service())(CapExchange {
                            name: EXPERIENCE_PREFERENCES.to_owned(),
                            path: PREF_REPLAY_PATH.to_owned(),
                            method: step["method"].as_str().expect("a method").to_owned(),
                            query,
                            range: None,
                            body: Vec::new(),
                            agent_id: agent,
                            peer: None,
                        })
                        .await;
                        assert!(answer.handled, "{step_label}: the handler did not answer");
                        assert_eq!(
                            answer.status.as_u16(),
                            step["status"].as_u64().expect("a status") as u16,
                            "{step_label}: the status differs"
                        );
                        assert_eq!(
                            answer.content_type,
                            step["content_type"].as_str().expect("a content type"),
                            "{step_label}: the content type differs"
                        );
                        let want = step["body"].as_str().unwrap_or("").to_owned();
                        let text = String::from_utf8(answer.body.clone()).expect("a UTF-8 body");
                        assert_eq!(text, want, "{step_label}: the body differs");
                        assert_eq!(
                            text.len(),
                            step["body_length"].as_u64().expect("a length") as usize,
                            "{step_label}: the body length differs"
                        );
                        match step["body_sha256"].as_str() {
                            Some(sha) => {
                                let digest: String = sha2::Sha256::digest(&answer.body)
                                    .iter()
                                    .map(|byte| format!("{byte:02x}"))
                                    .collect();
                                assert_eq!(digest, sha, "{step_label}: the digest differs");
                            }
                            None => assert!(
                                answer.body.is_empty(),
                                "{step_label}: the unwritten body answered bytes"
                            ),
                        }
                        assert!(
                            stub.take_posted().is_empty(),
                            "{step_label}: a cache read posted a service call"
                        );
                    }
                    "permission" => {
                        let experience = pref_uuid(step, "experience", &step_label);
                        let got = match caps.get_experience_permission(agent, experience) {
                            ExperiencePermission::Allowed => "Allowed",
                            ExperiencePermission::Blocked => "Blocked",
                            ExperiencePermission::None => "None",
                        };
                        assert_eq!(
                            got,
                            step["answer"].as_str().expect("an answer"),
                            "{step_label}: the permission differs"
                        );
                        assert!(
                            stub.take_posted().is_empty(),
                            "{step_label}: a permission read posted a service call"
                        );
                    }
                    "lists" => {
                        check_preference_lists(&caps, agent, step, &step_label);
                        assert!(
                            stub.take_posted().is_empty(),
                            "{step_label}: a list read posted a service call"
                        );
                    }
                    "get_experiences" => {
                        let answer = (caps.service())(CapExchange {
                            name: GET_EXPERIENCES.to_owned(),
                            path: PREF_REPLAY_PATH.to_owned(),
                            method: "GET".to_owned(),
                            query: String::new(),
                            range: None,
                            body: Vec::new(),
                            agent_id: agent,
                            peer: None,
                        })
                        .await;
                        assert!(answer.handled, "{step_label}: the cap did not answer");
                        assert_eq!(
                            answer.status.as_u16(),
                            step["status"].as_u64().expect("a status") as u16,
                            "{step_label}: the status differs"
                        );
                        let text = String::from_utf8(answer.body.clone()).expect("a UTF-8 body");
                        assert_eq!(
                            text,
                            step["body"].as_str().expect("a body"),
                            "{step_label}: the body differs"
                        );
                        let digest: String = sha2::Sha256::digest(&answer.body)
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect();
                        assert_eq!(
                            digest,
                            step["body_sha256"].as_str().expect("a digest"),
                            "{step_label}: the digest differs"
                        );
                        assert!(
                            stub.take_posted().is_empty(),
                            "{step_label}: the cap posted a service call"
                        );
                    }
                    other => panic!("{label}: an unknown step kind {other}"),
                }
            }
            task.abort();
            replayed += 1;
        }
        assert_eq!(replayed, cases.len(), "not every recorded row ran");
    }
}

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
//   Source/OpenSim.Services.Connectors/Experience/ExperienceServicesConnector.cs (55–315 for Q641, 317–519 for Q642)
//   Source/OpenSim.Region.ClientStack.LindenCaps/ExperienceModule.cs (113–116 and 353–438 for Q644's permission cache: `OnNewClient`, `GetExperiencePermission`, `SetExperiencePermissions`' service-and-cache half and `GetAllowedExperiences`/`GetBlockedExperiences`)
//   Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/Experience/RemoteExperienceServiceConnector.cs (37–40)
//   Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/Experience/LocalExperienceServiceConnector.cs (38–54)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The form builder, the reply reader and the request deadline are the pins'
// `ServerUtils` and `SynchronousRestFormsRequester` as `ferroan-http` already
// ports them; the URI is checked without DNS, as the region's other service
// URIs are. The seven key-value calls at 317–519 are P5.53 (Q642); the
// served handler they call, and the 128 MiB quota it reports, are
// `crates/ferroan-services`'s and were not changed here. The permission cache
// at 25, 113–116 and 353–438 is P5.52 (Q644): the pin's module owns it, and
// Ferroan carries it on the connector handle because that is the one object
// the caps chain and the login path already share — `docs/found/Q644.md`
// records the difference.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's experience connector: the remote HTTP connector a grid
//! region loads, or the local connector's in-process service a standalone
//! region loads, as the shipped includes select them (`Grid.ini` 29 and
//! `GridHypergrid.ini` 35 set `[Modules] ExperienceServices =
//! RemoteExperienceServicesConnector`; `Standalone.ini` 26 sets
//! `[Modules] ExperienceService = LocalExperienceServicesConnector`, and 134–135
//! point `LocalServiceModule` at the in-process `ExperienceService`).
//!
//! The remote connector posts to `[ExperienceService] ExperienceServerURI`,
//! with `/experience` appended — without the trailing-slash trim the string
//! constructor does, because the region loads through `Initialise` (49). The
//! local connector hosts the in-process service of `ferroan-services`, whose
//! Experience store is MySQL only: the pin has no SQLite or PostgreSQL
//! Experience store, so a standalone process still needs MySQL for it. A
//! local load that fails logs and leaves the connector off, as C#'s
//! `Initialise` returns without enabling; the region starts.
//!
//! The methods are the connector's 55–315: the six reads the row names
//! (`getpermissions` through `getexperiencesforgroups`) and the two writes
//! inside the range (`updatepermission`, `updateexperienceinfo`). Every read
//! answer is pinned against `fixtures/experience/connector.json`, recorded by
//! running the pinned `ExperienceServicesConnector` through a recording
//! handler in front of the pinned experience service over MySQL
//! (`cargo xtask experience connector-generate|connector-verify`,
//! `tools/estate-experience-oracle`).
//!
//! The client also carries the permission cache Q644 ports:
//! `m_ExperiencePermissions` (25) as [`PermissionCache`], filled at connect by
//! [`fill_permissions`] (`OnNewClient` 113–116), read by [`permission`]
//! (355–365) and the two list reads (406–438), and written by
//! [`set_permissions`] (367–387, the service-and-cache half). The pin's module
//! owns the dictionary; the handle carries it because the caps chain and the
//! login path share it — [docs/found/Q644.md](../../../docs/found/Q644.md)
//! records the difference and the two bounds the cache carries
//! ([`region.experience-permission-cache`](../../../docs/limits/region.experience-permission-cache.md),
//! [`region.experience-permission-rows`](../../../docs/limits/region.experience-permission-rows.md)).
//! The capture is `fixtures/experience/preferences.json`
//! (`cargo xtask experience preferences-generate|preferences-verify`).
//!
//! The seven key-value calls are the connector's 317–519 (P5.53, Q642), all
//! one `METHOD=accesskvdatabase` post whose `ACTION` names the operation.
//! They answer the service's own result text — `success`, `exists`,
//! `missing`, `mismatch`, `full`, `error`, `failed`, and `Failure` when the
//! service's store failed and its handler caught it — rather than a Rust
//! enum, because that text is what the pinned connector returns and what a
//! script's return code is built from. Their capture is
//! `fixtures/experience/connector-kv.json` from the same pinned connector and
//! service (`cargo xtask experience connector-kv-generate|connector-kv-verify`),
//! and the parse rules the service cannot produce — `int.Parse` on the count
//! it answers, the ordinal `== "success"` compare, and `GetKeys` taking every
//! value of the reply rather than only the `key_i` ones — are pinned against
//! `fixtures/experience/replies-kv.json`
//! (`cargo xtask experience reply-kv-generate|reply-kv-verify`). The row
//! calls that service; it does not implement the served handler, and the
//! length checks a script applies before the call stay on P4.S5.
//!
//! The service writes bare ids and `True` and `False`, so the three parse
//! rules it exercises are pinned a second way: `fixtures/experience/replies.json`
//! answers the same connector with hand-made documents whose ids are padded,
//! carry a tail or are spelled compact, and whose permissions are padded or
//! wrong, and records what the pinned connector answers
//! (`cargo xtask experience reply-generate|reply-verify`). The permission
//! scan takes `UUID.TryParse`'s strict rule (81) and `bool.Parse`'s trimmed
//! one (83); the three id reads take the static `UUID.Parse`'s looser rule
//! (203, 281, 310), which reads a leading id out of a longer text.
//!
//! No authentication header is sent: the pin's `BaseServiceConnector` adds
//! one only for `BasicHttpAuthentication`, which this build does not model
//! (the served service refuses it the same way), and neither shipped include
//! sets an `AuthType`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use ferroan_config::Config;
use ferroan_http::{Field, FieldMap, FormOptions, HttpError, post_form_with};
use ferroan_services::experience::{
    ExperienceInfo, ExperiencePermission, ExperienceService, StoreError, open_local_service,
};
// The acceptance .NET's `int.Parse` shares, already reused by this crate's
// save path (`appearance_save.rs`); the key-value count reads go through it
// rather than through a second transcription of the same rule.
use ferroan_services::parse_i32;
use uuid::Uuid;

use crate::config::{RegionConfigError, check_uri, value};

/// One reply's bytes. The region's other service replies share the 1 MiB
/// caller limit (`http.response-bytes` in docs/LIMITS.md); the pin's reader
/// caps the document at `http.xml-chars` on top of whatever a caller passes.
const MAX_EXPERIENCE_REPLY: usize = 1024 * 1024;

/// `SynchronousRestFormsRequester.MakeRequest`'s body read carries a 30 s
/// token (WebUtil.cs 1282), and the region's other service calls take the
/// same deadline.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The agent entries [`PermissionCache`] keeps. The pin's
/// `m_ExperiencePermissions` (25) caps nothing and never removes an agent
/// entry; this is the bound [`region.experience-permission-cache`](../../../docs/limits/region.experience-permission-cache.md)
/// records, at the count `presence.cache-entries` and `griduser.cache-entries`
/// keep, reported on the route of the write that admitted the fresh agent.
const MAX_CACHED_AGENTS: usize = 4096;

/// The rows one agent entry keeps. The pin's per-agent dictionary caps
/// nothing: an `OnNewClient` fill (113-116) stores every pair the service
/// reply carries and `SetExperiencePermissions` (367-387) adds one row per
/// successful service write. The reply itself is inside the connector's
/// 1 MiB (`http.response-bytes`), and `experience.list-rows` bounds the
/// in-process service's store reads — neither covers the shipped remote
/// connector — so this is the bound
/// [`region.experience-permission-rows`](../../../docs/limits/region.experience-permission-rows.md)
/// records, at the count `experience.list-rows` keeps.
const MAX_CACHED_ROWS_PER_AGENT: usize = 4096;

/// The routes the cache's limit reports carry: the connect-time fill
/// (`OnNewClient` 113-116) and the service write
/// (`SetExperiencePermissions` 367-387). Every bound the cache reports —
/// the agent entries and the rows of one entry — reports on the route of
/// the write that hit it, so the readout names the caller a drop came
/// from.
const ROUTE_FILL: &str = "on-new-client";
const ROUTE_WRITE: &str = "set-experience-permissions";

/// What a call answers when the pinned connector's call would throw, when
/// the local service's store fails, or when no connector is registered.
#[derive(Debug, thiserror::Error)]
pub enum ExperienceClientError {
    /// The call failed: a transport failure, a final non-2xx status, or a
    /// body past the reply bound. The pin's `MakeRequest` throws on all
    /// three (`EnsureSuccessStatusCode` before the body is read); a bound
    /// hit reports itself through ferroan-diag under `http.response-bytes`
    /// inside the HTTP client before it reaches here.
    #[error(transparent)]
    Http(#[from] HttpError),
    /// The in-process service's store failed. C# lets the throw reach the
    /// caller; the served service answers `Failure` over HTTP and the remote
    /// connector reads that as an empty answer, so the two connectors differ
    /// here as they do at the pin.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A reply the pinned connector's parse throws on: `UUID.Parse`,
    /// `bool.Parse`, the `ExperienceInfo` constructor's parse, or a repeated
    /// permission id (`Dictionary.Add`). The text names the arm that threw.
    #[error("experience reply: {0}")]
    Reply(String),
    /// No connector is registered: the `[Modules]` keys name none, or the
    /// local connector's service failed to load.
    #[error("no experience connector is registered")]
    Disabled,
}

/// The region's experience connector, as the shipped includes select it.
/// `Off` answers every read with [`ExperienceClientError::Disabled`]; the
/// first consumer decides what that means for the region, as C#'s module
/// system leaves the interface unregistered.
///
/// The client also carries the permission cache Q644 ports
/// ([`PermissionCache`], the pin's `m_ExperiencePermissions` 25). The pin's
/// module owns that dictionary; Ferroan carries it here because the connector
/// handle is the one object the caps chain and the login path already share —
/// `main.rs` clones `config.experience` into [`ExperienceCaps`] and
/// `SimulationState` clones the same field — so a clone of this client is a
/// view of the same cache, and `docs/found/Q644.md` records the difference.
#[derive(Clone)]
pub struct ExperienceClient {
    source: Option<Source>,
    cache: Arc<PermissionCache>,
}

#[derive(Clone)]
enum Source {
    Remote(Remote),
    Local(Local),
}

/// The remote connector: `ExperienceServicesConnector` over HTTP, the class
/// the row cites. Its `m_Auth` stays null — no shipped include sets an
/// `AuthType`, and `BasicHttpAuthentication` is not modelled here.
#[derive(Clone)]
pub(crate) struct Remote {
    endpoint: String,
}

/// The local connector: the in-process service, loaded once as C#'s
/// `LocalExperienceServicesConnector.Initialise` loads the plugin, and
/// forwarded every call.
#[derive(Clone)]
struct Local {
    service: Arc<ExperienceService>,
}

/// What the `[Modules]` keys and `[ExperienceService]` select, before the
/// local connector's service opens.
pub(crate) enum Selection {
    /// No connector named, or the local connector's own gates failed: C#
    /// logs and stays disabled, and so does this.
    Off,
    /// `[Modules] ExperienceServices = RemoteExperienceServicesConnector`.
    Remote(Remote),
    /// `[Modules] ExperienceService = LocalExperienceServicesConnector`,
    /// with the section and `LocalServiceModule` the connector's gates read.
    /// [`ExperienceClient::open`] loads the in-process service.
    Local,
}

impl ExperienceClient {
    /// The connector before [`open`]: no source is registered, so every read
    /// answers [`ExperienceClientError::Disabled`], as the pin answers while
    /// its module system has registered no `IExperienceService`. The region's
    /// config starts here; `RegionConfig::resolve_experience` replaces it
    /// with the opened client during startup.
    pub fn off() -> Self {
        Self {
            source: None,
            cache: Arc::new(PermissionCache::default()),
        }
    }

    /// Region setup: [`select`](Self::select), then the local connector's
    /// in-process service load — `LocalExperienceServicesConnector
    /// .Initialise`'s `LoadPlugin`, which answers a failure by logging and
    /// staying off, leaving the region to start without the connector. The
    /// region's startup path calls this through
    /// `RegionConfig::resolve_experience` before the terrain loads, and the
    /// opened client is held on the config the agent dispatch carries, for
    /// the caps module Q643 ports: a selected remote connector that cannot
    /// name its service stops startup there, the pin's module loader calling
    /// `Initialise` outside its catch (RegionModulesControllerPlugin.cs
    /// 173–184 wraps only the instance creation), and a standalone region
    /// whose MySQL store cannot load starts with the connector off, as the
    /// pin's `Initialise` returns.
    pub async fn open(config: &Config) -> Result<Self, RegionConfigError> {
        let source = match Self::select(config)? {
            Selection::Off => None,
            Selection::Remote(remote) => Some(Source::Remote(remote)),
            Selection::Local => match open_local_service(config).await {
                Ok(service) => Some(Source::Local(Local {
                    service: Arc::new(service),
                })),
                Err(error) => {
                    tracing::warn!(
                        "ferroan-region: [EXPERIENCE LOCALCONNECTOR]: Failed to load experience \
                         service: {error}"
                    );
                    None
                }
            },
        };
        Ok(Self {
            source,
            cache: Arc::new(PermissionCache::default()),
        })
    }

    /// The gating of the two connectors, synchronous, as C#'s module
    /// `Initialise` reads it before the local connector loads its service.
    /// The remote key is plural (`ExperienceServices`, as `Grid.ini` 29 and
    /// `GridHypergrid.ini` 35 set it); the local key is singular
    /// (`ExperienceService`, as `Standalone.ini` 26 sets it). A
    /// configuration naming both is malformed; the remote key wins, and the
    /// two keys are never read together.
    ///
    /// A selected remote connector whose section or `ExperienceServerURI` is
    /// missing or unusable is an error, as `ExperienceServicesConnector
    /// .Initialise` 32–51 throws; the local connector's own gates answer by
    /// logging and staying off, and so does this, with the warning.
    pub(crate) fn select(config: &Config) -> Result<Selection, RegionConfigError> {
        if config.get("Modules", "ExperienceServices") == Some("RemoteExperienceServicesConnector")
        {
            return Ok(Selection::Remote(Remote::from_config(config)?));
        }
        if config.get("Modules", "ExperienceService") == Some("LocalExperienceServicesConnector") {
            return Ok(if local_gates(config) {
                Selection::Local
            } else {
                Selection::Off
            });
        }
        Ok(Selection::Off)
    }

    /// Whether a connector answered every gate. C#'s modules register the
    /// interface only on this.
    pub fn enabled(&self) -> bool {
        self.source.is_some()
    }

    /// `FetchExperiencePermissions` (55–97): the agent's permission map, in
    /// reply order. No connector is [`ExperienceClientError::Disabled`]; the
    /// remote read's parse quirks are the method's own doc.
    pub async fn fetch_experience_permissions(
        &self,
        agent: Uuid,
    ) -> Result<Vec<(Uuid, bool)>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.fetch_permissions(agent).await,
            Some(Source::Local(local)) => Ok(local.service.permissions(agent).await?),
        }
    }

    // ---- the permission cache (Q644) ----
    //
    // `OnNewClient` 113-116 and the module methods over `m_ExperiencePermissions`
    // (25) that read and write it. The pin's module owns the dictionary; these
    // ride the connector handle because that is the object the caps chain and
    // the login path share (the struct's doc). `GetExperiencePermission` is
    // 355-365, `SetExperiencePermissions`' service-and-cache half 367-387 (its
    // `!allow` script branch, 377-384, is P5.52a, Q721), and the two list reads
    // are `GetAllowedExperiences` 406-421 and `GetBlockedExperiences` 423-438.

    /// `OnNewClient` 113-116: fill the agent's cache entry from the service.
    /// The login path calls this once an agent is accepted, as the pin's
    /// `TriggerOnNewClient` runs inside `CreateAgent`'s own handling
    /// (LocalSimulationConnector.cs 195 → Scene.cs 3466) and before its answer.
    /// A failed fill logs and leaves the cache as it was: the pin's
    /// `EventManager.TriggerOnNewClient` catches the delegate's throw and
    /// continues (EventManager.cs 1322-1331), so the assignment at 115 never
    /// ran — an agent filled before keeps its old entry and one never filled
    /// stays unseen, answering the empty lists and `None` below.
    pub async fn fill_permissions(&self, agent: Uuid) {
        match self.fetch_experience_permissions(agent).await {
            Ok(rows) => self.cache.set_agent(agent, rows),
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: [EXPERIENCE]: the permission fill for {agent} failed and \
                     the cache keeps what it held: {error}"
                );
            }
        }
    }

    /// `GetExperiencePermission` 355-365: `Allowed` or `Blocked` for the
    /// experience the agent's entry holds, and `None` for an experience the
    /// entry does not hold and for an agent the cache never saw.
    pub fn permission(&self, agent: Uuid, experience: Uuid) -> ExperiencePermission {
        self.cache.permission(agent, experience)
    }

    /// `GetAllowedExperiences` 406-421: the `true` rows of the agent's entry,
    /// in entry order; the empty list for an agent the cache never saw.
    pub fn allowed_experiences(&self, agent: Uuid) -> Vec<Uuid> {
        self.cache.allowed(agent)
    }

    /// `GetBlockedExperiences` 423-438: the `false` rows, in entry order; the
    /// empty list for an agent the cache never saw.
    pub fn blocked_experiences(&self, agent: Uuid) -> Vec<Uuid> {
        self.cache.blocked(agent)
    }

    /// `SetExperiencePermissions` 367-387, the service-and-cache half: the
    /// write goes to the service first, and the cache takes the new value only
    /// when the service answered `updated` (370), creating the agent's entry
    /// when it has none (372-373). The remote connector folds every call and
    /// parse failure into `false` (as [`update_experience_permissions`] does),
    /// and a local store failure reaches the caller as the error C# lets
    /// through. The `!allow` branch at 377-384 — the scene-presence lookup and
    /// `UpdateScriptExperiencePerms`, which clears `PermsGranter` and
    /// `PermsMask` and posts `experience_permissions_denied` — is P5.52a
    /// (Q721) and is not this row's.
    pub async fn set_permissions(
        &self,
        agent: Uuid,
        experience: Uuid,
        allow: bool,
    ) -> Result<bool, ExperienceClientError> {
        let permission = if allow {
            ExperiencePermission::Allowed
        } else {
            ExperiencePermission::Blocked
        };
        let updated = self
            .update_experience_permissions(agent, experience, permission)
            .await?;
        if updated {
            self.cache.set(agent, experience, allow);
        }
        Ok(updated)
    }

    /// `UpdateExperiencePermissions` (99–110): the write's answer. The
    /// remote read folds every call and parse failure into `false`, as
    /// `doSimplePost` catches; the local read lets the store's failure
    /// through, as C#'s local connector does.
    pub async fn update_experience_permissions(
        &self,
        agent: Uuid,
        experience: Uuid,
        permission: ExperiencePermission,
    ) -> Result<bool, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => {
                remote
                    .update_permission(agent, experience, permission)
                    .await
            }
            Some(Source::Local(local)) => Ok(local
                .service
                .update_permission(agent, experience, permission)
                .await?),
        }
    }

    /// `GetExperienceInfos` (112–148): the infos for the ids, in reply
    /// order.
    pub async fn get_experience_infos(
        &self,
        experiences: &[Uuid],
    ) -> Result<Vec<ExperienceInfo>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.infos(experiences).await,
            Some(Source::Local(local)) => Ok(local.service.infos(experiences).await?),
        }
    }

    /// `GetAgentExperiences` (182–208): the experiences the agent owns, in
    /// reply order.
    pub async fn get_agent_experiences(
        &self,
        agent: Uuid,
    ) -> Result<Vec<Uuid>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.agent_experiences(agent).await,
            Some(Source::Local(local)) => Ok(local.service.agent_experiences(agent).await?),
        }
    }

    /// `UpdateExperienceInfo` (210–231): the written info read back, or the
    /// null an empty reply gives. A failed call throws in C# and is
    /// [`ExperienceClientError::Http`] here; a failed write answers the
    /// service's `failed` document, which the connector's constructor reads
    /// as a default info, not the null.
    pub async fn update_experience_info(
        &self,
        info: &ExperienceInfo,
    ) -> Result<Option<ExperienceInfo>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.update_info(info).await,
            Some(Source::Local(local)) => Ok(local.service.update_info(info).await?),
        }
    }

    /// `FindExperiencesByName` (233–261): the infos whose name matches, in
    /// reply order.
    pub async fn find_experiences_by_name(
        &self,
        search: &str,
    ) -> Result<Vec<ExperienceInfo>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.find(search).await,
            Some(Source::Local(local)) => Ok(local.service.find(search).await?),
        }
    }

    /// `GetGroupExperiences` (263–286): the experiences the group holds, in
    /// reply order.
    pub async fn get_group_experiences(
        &self,
        group: Uuid,
    ) -> Result<Vec<Uuid>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.group_experiences(group).await,
            Some(Source::Local(local)) => Ok(local.service.group_experiences(group).await?),
        }
    }

    /// `GetExperiencesForGroups` (288–315): the experiences any of the
    /// groups holds, in reply order.
    pub async fn get_experiences_for_groups(
        &self,
        groups: &[Uuid],
    ) -> Result<Vec<Uuid>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.groups(groups).await,
            Some(Source::Local(local)) => Ok(local.service.experiences_for_groups(groups).await?),
        }
    }

    /// `GetKeyValue` (317–347): the value under `key`, or the null the pin
    /// answers for a key the experience does not hold, for a reply whose
    /// `result` is not the ordinal `success`, and for a `success` that
    /// carries no `value`.
    pub async fn get_key_value(
        &self,
        experience: Uuid,
        key: &str,
    ) -> Result<Option<String>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.get_key_value(experience, key).await,
            Some(Source::Local(local)) => Ok(local.service.value(experience, key).await?),
        }
    }

    /// `CreateKeyValue` (349–374): the service's own result text — `success`,
    /// `exists`, `full`, `error`, or `Failure` when the served handler caught
    /// a store error and answered its failure document. The local arm lets
    /// the store's failure through, as C#'s local connector does; the remote
    /// arm reads the document the served handler answers instead.
    pub async fn create_key_value(
        &self,
        experience: Uuid,
        key: &str,
        value: &str,
    ) -> Result<String, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.create_key_value(experience, key, value).await,
            Some(Source::Local(local)) => Ok(local
                .service
                .create_value(experience, key, value)
                .await?
                .to_owned()),
        }
    }

    /// `UpdateKeyValue` (376–403): the service's result text — `success`,
    /// `mismatch`, `missing`, `full`, `error`, or `Failure`. `check` posts
    /// `CHECK=TRUE` or `FALSE` and `ORIGINAL` only carries `original` when
    /// it is true; the pin still writes the `ORIGINAL` key either way, and an
    /// empty value goes out as the bare key with no `=`, as
    /// `BuildQueryString` (ServerUtils.cs 398–410) writes every empty value.
    pub async fn update_key_value(
        &self,
        experience: Uuid,
        key: &str,
        value: &str,
        check: bool,
        original: &str,
    ) -> Result<String, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => {
                remote
                    .update_key_value(experience, key, value, check, original)
                    .await
            }
            Some(Source::Local(local)) => Ok(local
                .service
                .update_value(experience, key, value, check, original)
                .await?
                .to_owned()),
        }
    }

    /// `DeleteKey` (405–429): `success`, `missing`, `failed`, or `Failure`.
    pub async fn delete_key(
        &self,
        experience: Uuid,
        key: &str,
    ) -> Result<String, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.delete_key(experience, key).await,
            Some(Source::Local(local)) => {
                Ok(local.service.delete_key(experience, key).await?.to_owned())
            }
        }
    }

    /// `GetKeyCount` (431–460): the number of keys, and 0 for any reply that
    /// is not the ordinal `success` or carries no `count`. A `count` that is
    /// not an integer is the throw `int.Parse` makes, which reaches the
    /// caller as [`ExperienceClientError::Reply`].
    pub async fn get_key_count(&self, experience: Uuid) -> Result<i32, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.get_key_count(experience).await,
            Some(Source::Local(local)) => Ok(local.service.key_count(experience).await?),
        }
    }

    /// `GetKeys` (462–487): every value of the reply, in reply order, which
    /// for the served handler is the `key_i` fields and for a failure
    /// document is the single text `Failure` — the pin filters on no key
    /// name (480–482). An empty reply is the empty array.
    pub async fn get_keys(
        &self,
        experience: Uuid,
        start: i32,
        count: i32,
    ) -> Result<Vec<String>, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.get_keys(experience, start, count).await,
            Some(Source::Local(local)) => Ok(local.service.keys(experience, start, count).await?),
        }
    }

    /// `GetSize` (489–518): the store's byte size for the experience, and 0
    /// for any reply that is not the ordinal `success` or carries no `count`.
    /// The quota the service compares that size with is its own 128 MiB
    /// constant (`ExperienceService.cs` 21), which this row does not
    /// restate: the call reports what the service answers.
    pub async fn get_size(&self, experience: Uuid) -> Result<i32, ExperienceClientError> {
        match &self.source {
            None => Err(ExperienceClientError::Disabled),
            Some(Source::Remote(remote)) => remote.get_size(experience).await,
            Some(Source::Local(local)) => Ok(local.service.size(experience).await?),
        }
    }
}

/// `m_ExperiencePermissions` (25): one entry per agent that connected, each a
/// map of experience id to allow. The pin's value is a
/// `Dictionary<UUID, bool>`, whose enumeration is insertion order while no
/// entry is removed — and nothing on the read path removes one — so each
/// agent's rows are kept here as a `Vec` in insertion order, and
/// `GetAllowedExperiences` and `GetBlockedExperiences` enumerate it in that
/// order, as the cap's `foreach` does (406-438, 1476-1504). A replace keeps
/// the row's place (the pin's indexer set at 375 does) and an append goes
/// last.
///
/// Both dimensions are bounded where the pin's are not: the agent entries by
/// [`MAX_CACHED_AGENTS`] and the rows of one entry by
/// [`MAX_CACHED_ROWS_PER_AGENT`], each reporting through its own limit id on
/// the route of the write that hit it.
/// `docs/limits/region.experience-permission-cache.md` and
/// `docs/limits/region.experience-permission-rows.md` record both.
#[derive(Default)]
struct PermissionCache {
    inner: std::sync::Mutex<CacheInner>,
}

#[derive(Default)]
struct CacheInner {
    /// Agent id to its rows, in insertion order.
    agents: HashMap<Uuid, Vec<(Uuid, bool)>>,
    /// The agent ids in the order they were first filled, for the eviction.
    /// Held in step with `agents`: every insert pushes one id and every
    /// eviction pops one, so the two lengths are equal and the front is the
    /// soonest-connected agent still held.
    order: std::collections::VecDeque<Uuid>,
}

impl PermissionCache {
    /// `OnNewClient` 113-116's assignment: the agent's entry is replaced
    /// wholesale, in the place the agent first took (a re-fill of an agent
    /// already held does not move it to the back, as the pin's indexer set on
    /// an existing key does not). A fill past [`MAX_CACHED_ROWS_PER_AGENT`]
    /// keeps the reply's first rows — the reply's scan order is the
    /// insertion order the lists enumerate — and reports the bound with the
    /// count the fill carried; the pin's dictionary keeps every row the reply
    /// has, and the truncation is the deviation
    /// `region.experience-permission-rows` records.
    fn set_agent(&self, agent: Uuid, mut rows: Vec<(Uuid, bool)>) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.admit(&mut inner, agent, ROUTE_FILL);
        if rows.len() > MAX_CACHED_ROWS_PER_AGENT {
            let observed = rows.len() as u64;
            rows.truncate(MAX_CACHED_ROWS_PER_AGENT);
            ferroan_diag::drop_bound(
                ferroan_diag::EXPERIENCE_PERMISSION_ROWS,
                ferroan_diag::Kind::Hard,
                MAX_CACHED_ROWS_PER_AGENT as u64,
                observed,
                ROUTE_FILL,
            );
        }
        inner.agents.insert(agent, rows);
    }

    /// The 372-373 "make sure the agent has an entry" step, with the cap: a
    /// fresh agent past [`MAX_CACHED_AGENTS`] evicts the soonest-connected
    /// entry first, and the eviction reports the limit on the write's route.
    /// The evicted agent's next read answers as an agent the cache never saw —
    /// the empty lists and `None` the pin answers for one (406-438, 355-365).
    /// The write half grows an entry one row per successful service write and
    /// the pin's indexer caps nothing, so a write that would add a fresh
    /// distinct row past [`MAX_CACHED_ROWS_PER_AGENT`] is not stored — the
    /// service write's answer untouched — and reports the bound.
    fn set(&self, agent: Uuid, experience: Uuid, allow: bool) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.admit(&mut inner, agent, ROUTE_WRITE);
        let rows = inner.agents.entry(agent).or_default();
        match rows.iter().position(|(id, _)| *id == experience) {
            Some(index) => rows[index].1 = allow,
            None if rows.len() >= MAX_CACHED_ROWS_PER_AGENT => {
                let observed = (rows.len() + 1) as u64;
                ferroan_diag::drop_bound(
                    ferroan_diag::EXPERIENCE_PERMISSION_ROWS,
                    ferroan_diag::Kind::Hard,
                    MAX_CACHED_ROWS_PER_AGENT as u64,
                    observed,
                    ROUTE_WRITE,
                );
            }
            None => rows.push((experience, allow)),
        }
    }

    /// Evict until a fresh `agent` fits, then queue it at the back. An agent
    /// already held keeps its place and its order entry. The eviction is the
    /// bound being hit, so it reports the limit with the count this admission
    /// would have made, on the route of the write that admitted the agent —
    /// the fill and the write share this step, and the readout has to say
    /// which caller a drop came from.
    fn admit(&self, inner: &mut CacheInner, agent: Uuid, route: &str) {
        if inner.agents.contains_key(&agent) {
            return;
        }
        if inner.agents.len() >= MAX_CACHED_AGENTS {
            let observed = (inner.agents.len() + 1) as u64;
            while inner.agents.len() >= MAX_CACHED_AGENTS {
                // `order` and `agents` are kept in step, so the front is
                // always a held agent and the loop ends with room.
                let Some(victim) = inner.order.pop_front() else {
                    break;
                };
                inner.agents.remove(&victim);
            }
            ferroan_diag::drop_bound(
                ferroan_diag::EXPERIENCE_PERMISSION_CACHE,
                ferroan_diag::Kind::Hard,
                MAX_CACHED_AGENTS as u64,
                observed,
                route,
            );
        }
        inner.order.push_back(agent);
    }

    /// `GetExperiencePermission` 355-365.
    fn permission(&self, agent: Uuid, experience: Uuid) -> ExperiencePermission {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        match inner
            .agents
            .get(&agent)
            .and_then(|rows| rows.iter().find(|(id, _)| *id == experience))
        {
            Some((_, true)) => ExperiencePermission::Allowed,
            Some((_, false)) => ExperiencePermission::Blocked,
            _ => ExperiencePermission::None,
        }
    }

    /// `GetAllowedExperiences` 406-421: the `true` rows in entry order, or the
    /// empty list for an agent the cache never saw (420).
    fn allowed(&self, agent: Uuid) -> Vec<Uuid> {
        self.list(agent, true)
    }

    /// `GetBlockedExperiences` 423-438: the `false` rows in entry order, or the
    /// empty list for an agent the cache never saw (437).
    fn blocked(&self, agent: Uuid) -> Vec<Uuid> {
        self.list(agent, false)
    }

    fn list(&self, agent: Uuid, want: bool) -> Vec<Uuid> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner
            .agents
            .get(&agent)
            .into_iter()
            .flatten()
            .filter(|(_, allow)| *allow == want)
            .map(|(id, _)| *id)
            .collect()
    }
}

/// `LocalExperienceServicesConnector.Initialise` 47–61's own gates: the
/// section and a non-empty `LocalServiceModule`. A failure logs and leaves
/// the connector off; whether the named service loads is
/// [`open_local_service`]'s answer.
fn local_gates(config: &Config) -> bool {
    if !config
        .section_names()
        .any(|name| name == "ExperienceService")
    {
        tracing::warn!(
            "ferroan-region: [EXPERIENCE LOCALCONNECTOR]: ExperienceService missing from \
             configuration"
        );
        return false;
    }
    let module = config
        .get("ExperienceService", "LocalServiceModule")
        .unwrap_or("")
        .trim();
    if module.is_empty() {
        tracing::warn!(
            "ferroan-region: [EXPERIENCE LOCALCONNECTOR]: No ExperienceModule named in section \
             ExperienceService"
        );
        return false;
    }
    true
}

impl Remote {
    /// `ExperienceServicesConnector.Initialise` 32–51: the section and its
    /// `ExperienceServerURI`. A missing section or an empty URI throws there,
    /// and the region does not start with a selected remote connector that
    /// cannot name its service. The empty-URI log at 46 names
    /// `GridUserService`, a section this connector never reads: the identical
    /// line sits in `MuteListServicesConnector.cs` 73, which reads
    /// `[MuteListService]` (TB330). Ferroan's startup error names the section
    /// it reads. The `check_uri` below goes further than the pin's
    /// `Initialise`, which carries a malformed URI through and throws on each
    /// call instead; that divergence is recorded under D215.
    fn from_config(config: &Config) -> Result<Self, RegionConfigError> {
        if !config
            .section_names()
            .any(|name| name == "ExperienceService")
        {
            return Err(value(
                "ExperienceService",
                "ExperienceServerURI",
                "the section is missing from the configuration",
            ));
        }
        let uri = config
            .get("ExperienceService", "ExperienceServerURI")
            .unwrap_or("")
            .trim();
        if uri.is_empty() {
            return Err(value(
                "ExperienceService",
                "ExperienceServerURI",
                "no Server URI named in section ExperienceService",
            ));
        }
        check_uri(uri).map_err(|why| value("ExperienceService", "ExperienceServerURI", why))?;
        // 49 appends without the `TrimEnd('/')` the string constructor 24
        // does, and the region loads through `Initialise`.
        Ok(Self {
            endpoint: format!("{uri}/experience"),
        })
    }

    /// `MakeRequest`'s call (67 and the reads' own calls): a transport
    /// failure or a final non-2xx status is the error C# throws, and the
    /// body is read under the reply bound. The reply document parses to a
    /// map; an empty or unreadable body answers the empty map
    /// `ParseXmlResponse` gives, which every read below reads as empty.
    async fn post(&self, fields: FieldMap) -> Result<FieldMap, ExperienceClientError> {
        let reply = post_form_with(
            &self.endpoint,
            &fields,
            FormOptions::checked(REQUEST_TIMEOUT, MAX_EXPERIENCE_REPLY),
        )
        .await?;
        Ok(reply)
    }

    /// 55–97: the `getpermissions` form, then the reply scan.
    async fn fetch_permissions(
        &self,
        agent: Uuid,
    ) -> Result<Vec<(Uuid, bool)>, ExperienceClientError> {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".into(), Field::Str("getpermissions".into()));
        fields.insert("agent_id".into(), Field::Str(agent.to_string()));
        let reply = self.post(fields).await?;
        scan_permissions(&reply)
    }

    /// 99–110 and `doSimplePost` 152–180: the enum's own spelling, and
    /// every failure of the call and the parse folded into `false`. A bound
    /// hit reports through ferroan-diag inside the HTTP client and joins
    /// the same `false`; the pin's `catch` answers it the same way.
    async fn update_permission(
        &self,
        agent: Uuid,
        experience: Uuid,
        permission: ExperiencePermission,
    ) -> Result<bool, ExperienceClientError> {
        let text = match permission {
            ExperiencePermission::None => "forget",
            ExperiencePermission::Allowed => "allow",
            ExperiencePermission::Blocked => "block",
        };
        let mut fields = FieldMap::new();
        fields.insert("METHOD".into(), Field::Str("updatepermission".into()));
        fields.insert("agent_id".into(), Field::Str(agent.to_string()));
        fields.insert("experience".into(), Field::Str(experience.to_string()));
        fields.insert("permission".into(), Field::Str(text.into()));
        match self.post(fields).await {
            Ok(reply) => Ok(match reply.get("result") {
                Some(result) => reply_text(result).eq_ignore_ascii_case("success"),
                None => false,
            }),
            Err(error) => {
                tracing::debug!(
                    "ferroan-region: [EXPERIENCE CONNECTOR]: updatepermission call failed: {error}"
                );
                Ok(false)
            }
        }
    }

    /// 112–148: the `id_i` fields in array order, then the reply scan.
    async fn infos(
        &self,
        experiences: &[Uuid],
    ) -> Result<Vec<ExperienceInfo>, ExperienceClientError> {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".into(), Field::Str("getexperienceinfos".into()));
        for (index, id) in experiences.iter().enumerate() {
            fields.insert(format!("id_{index}"), Field::Str(id.to_string()));
        }
        let reply = self.post(fields).await?;
        dict_infos(&reply)
    }

    /// 182–208: the `AGENT` form, then the reply scan.
    async fn agent_experiences(&self, agent: Uuid) -> Result<Vec<Uuid>, ExperienceClientError> {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".into(), Field::Str("getagentexperiences".into()));
        fields.insert("AGENT".into(), Field::Str(agent.to_string()));
        let reply = self.post(fields).await?;
        id_list(&reply)
    }

    /// 210–231: the info's own dictionary with `METHOD` last, and no catch —
    /// a failed call throws as the pin's does, and an empty reply is the
    /// null. A body that parses to nothing answers the same null: the HTTP
    /// client hands back the parsed map, not the raw bytes, so a body that
    /// is empty and one that parses to empty collapse together. The pinned
    /// service sends neither for this method. The pin tests the raw string
    /// at 222 (`reply != string.Empty`) and not the parsed map, so a
    /// non-empty body that parses to nothing reaches `new ExperienceInfo(replyData)`
    /// at 226 and its `ContainsKey`-guarded constructor
    /// (`IExperienceService.cs` 68–90) answers a default info rather than a
    /// throw; that departure is [D212](../../../docs/DECISIONS.md). The
    /// served handler cannot send such a body: 277–290 fill `result` with
    /// the info's ten keys or with a `failed` result, and 292 builds the
    /// reply from it.
    async fn update_info(
        &self,
        info: &ExperienceInfo,
    ) -> Result<Option<ExperienceInfo>, ExperienceClientError> {
        let mut fields = info.to_map();
        fields.insert("METHOD".into(), Field::Str("updateexperienceinfo".into()));
        let reply = self.post(fields).await?;
        if reply.is_empty() {
            return Ok(None);
        }
        Ok(Some(info_of(&reply)?))
    }

    /// 233–261: the `SEARCH` field — an empty search posts the bare key, as
    /// `BuildQueryString` writes no `=` for an empty value — then the reply
    /// scan.
    async fn find(&self, search: &str) -> Result<Vec<ExperienceInfo>, ExperienceClientError> {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".into(), Field::Str("findexperiences".into()));
        fields.insert("SEARCH".into(), Field::Str(search.to_owned()));
        let reply = self.post(fields).await?;
        dict_infos(&reply)
    }

    /// 263–286: the `GROUP` form, then the reply scan.
    async fn group_experiences(&self, group: Uuid) -> Result<Vec<Uuid>, ExperienceClientError> {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".into(), Field::Str("getgroupexperiences".into()));
        fields.insert("GROUP".into(), Field::Str(group.to_string()));
        let reply = self.post(fields).await?;
        id_list(&reply)
    }

    /// 288–315: the `id_i` fields in array order, then the reply scan.
    async fn groups(&self, groups: &[Uuid]) -> Result<Vec<Uuid>, ExperienceClientError> {
        let mut fields = FieldMap::new();
        fields.insert(
            "METHOD".into(),
            Field::Str("getexperiencesforgroups".into()),
        );
        for (index, id) in groups.iter().enumerate() {
            fields.insert(format!("id_{index}"), Field::Str(id.to_string()));
        }
        let reply = self.post(fields).await?;
        id_list(&reply)
    }

    /// 317–519: the seven key-value calls, one `POST /experience` each. None
    /// of them catches: a failed call throws in C# and is
    /// [`ExperienceClientError::Http`] here, as Q641's reads are, and only
    /// `update_permission`'s `doSimplePost` fold (152–180) belongs to a
    /// method outside this range.
    ///
    /// 320, 352, 379, 408, 434, 465 and 492 all post the same three fields
    /// first, in that order, and then the call's own.
    fn kv_fields(action: &str, experience: Uuid) -> FieldMap {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".into(), Field::Str("accesskvdatabase".into()));
        fields.insert("ACTION".into(), Field::Str(action.to_owned()));
        fields.insert("EXPERIENCE".into(), Field::Str(experience.to_string()));
        fields
    }

    /// 333, 366, 395, 421, 446, 504: `replyData["result"].ToString()`, which
    /// every one of the seven reads through a `ContainsKey` guard first.
    fn kv_result(reply: &FieldMap) -> Option<String> {
        reply.get("result").map(reply_text)
    }

    /// 446–455 and 504–513, the two calls that answer a number: the `count`
    /// under the ordinal `success`, through `int.Parse`, and 0 for any other
    /// reply, for a `success` with no `count`, and for an empty one. The
    /// parse is `ferroan_services::parse_i32`, the acceptance .NET's integer
    /// parsers share and the one `crates/ferroan-region`'s save path already
    /// reuses; a text it refuses is the `FormatException` or
    /// `OverflowException` the pin lets reach the caller.
    fn kv_count(reply: &FieldMap) -> Result<i32, ExperienceClientError> {
        match Self::kv_result(reply) {
            Some(result) if result == "success" => match reply.get("count") {
                Some(count) => parse_i32(&reply_text(count)).ok_or_else(|| {
                    ExperienceClientError::Reply("a count is not an integer".into())
                }),
                None => Ok(0),
            },
            _ => Ok(0),
        }
    }

    /// 317–347: the `GET` form, then the value under the ordinal `success`.
    async fn get_key_value(
        &self,
        experience: Uuid,
        key: &str,
    ) -> Result<Option<String>, ExperienceClientError> {
        let mut fields = Self::kv_fields("GET", experience);
        fields.insert("KEY".into(), Field::Str(key.to_owned()));
        let reply = self.post(fields).await?;
        // 335 compares the raw text, so a `Success` is not this arm, and 337
        // reads `value` only inside it: a `success` with no `value` key falls
        // through to the null at 346 like every other reply.
        Ok(match Self::kv_result(&reply) {
            Some(result) if result == "success" => reply.get("value").map(reply_text),
            _ => None,
        })
    }

    /// 349–374: the `CREATE` form and the service's own result text, or the
    /// `error` at 373 for a reply with no `result` key.
    async fn create_key_value(
        &self,
        experience: Uuid,
        key: &str,
        value: &str,
    ) -> Result<String, ExperienceClientError> {
        let mut fields = Self::kv_fields("CREATE", experience);
        fields.insert("KEY".into(), Field::Str(key.to_owned()));
        fields.insert("VALUE".into(), Field::Str(value.to_owned()));
        let reply = self.post(fields).await?;
        Ok(Self::kv_result(&reply).unwrap_or_else(|| "error".to_owned()))
    }

    /// 376–403: the `UPDATE` form. `CHECK` is the pin's own `TRUE` or `FALSE`
    /// (384) and `ORIGINAL` is written either way, empty when the check is
    /// off (385), which `BuildQueryString` posts as the bare key.
    async fn update_key_value(
        &self,
        experience: Uuid,
        key: &str,
        value: &str,
        check: bool,
        original: &str,
    ) -> Result<String, ExperienceClientError> {
        let mut fields = Self::kv_fields("UPDATE", experience);
        fields.insert("KEY".into(), Field::Str(key.to_owned()));
        fields.insert("VALUE".into(), Field::Str(value.to_owned()));
        fields.insert(
            "CHECK".into(),
            Field::Str(if check { "TRUE" } else { "FALSE" }.to_owned()),
        );
        // 385 writes the key either way and the empty value goes out as the
        // bare key with no `=`, as `BuildQueryString` (ServerUtils.cs
        // 398-410) writes every empty value.
        let posted = if check { original } else { "" };
        fields.insert("ORIGINAL".into(), Field::Str(posted.to_owned()));
        let reply = self.post(fields).await?;
        Ok(Self::kv_result(&reply).unwrap_or_else(|| "error".to_owned()))
    }

    /// 405–429: the `DELETE` form and the service's result text, or the
    /// `error` at 428.
    async fn delete_key(
        &self,
        experience: Uuid,
        key: &str,
    ) -> Result<String, ExperienceClientError> {
        let mut fields = Self::kv_fields("DELETE", experience);
        fields.insert("KEY".into(), Field::Str(key.to_owned()));
        let reply = self.post(fields).await?;
        Ok(Self::kv_result(&reply).unwrap_or_else(|| "error".to_owned()))
    }

    /// 431–460: the `COUNT` form and [`kv_count`].
    async fn get_key_count(&self, experience: Uuid) -> Result<i32, ExperienceClientError> {
        let fields = Self::kv_fields("COUNT", experience);
        let reply = self.post(fields).await?;
        Self::kv_count(&reply)
    }

    /// 462–487: the `GETKEYS` form, then **every** value of the reply in
    /// order. 480–482 filters on no key name and tests no `result`, so the
    /// served handler's failure document answers the one-element list holding
    /// its `Failure` text, and a reply carrying both a `result` and keys
    /// answers the result text among them.
    async fn get_keys(
        &self,
        experience: Uuid,
        start: i32,
        count: i32,
    ) -> Result<Vec<String>, ExperienceClientError> {
        let mut fields = Self::kv_fields("GETKEYS", experience);
        fields.insert("START".into(), Field::Str(start.to_string()));
        fields.insert("COUNT".into(), Field::Str(count.to_string()));
        let reply = self.post(fields).await?;
        Ok(reply.values().map(reply_text).collect())
    }

    /// 489–518: the `SIZE` form and [`kv_count`].
    async fn get_size(&self, experience: Uuid) -> Result<i32, ExperienceClientError> {
        let fields = Self::kv_fields("SIZE", experience);
        let reply = self.post(fields).await?;
        Self::kv_count(&reply)
    }
}

/// 73–93: the `uuid_i`/`perm_i` scan. The loop ends at the first index
/// missing either key; an id that does not parse skips its pair and the
/// scan continues; a `perm_i` that is not a boolean, or an id an earlier
/// pair already took, is the throw C# lets reach the caller. The id is
/// 81's `UUID.TryParse`, the strict rule of [`omv_try_parse_id`], and the
/// permission is 83's `bool.Parse` of [`dotnet_bool`]; the three id reads
/// take the looser [`omv_parse_id`] instead.
fn scan_permissions(reply: &FieldMap) -> Result<Vec<(Uuid, bool)>, ExperienceClientError> {
    let mut out: Vec<(Uuid, bool)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut index = 0usize;
    loop {
        let key = format!("uuid_{index}");
        let perm = format!("perm_{index}");
        let (Some(id), Some(allow)) = (reply.get(&key), reply.get(&perm)) else {
            break;
        };
        if let Some(id) = omv_try_parse_id(&reply_text(id)) {
            let allow = dotnet_bool(&reply_text(allow))
                .ok_or_else(|| ExperienceClientError::Reply("a perm_i is not a boolean".into()))?;
            if !seen.insert(id) {
                return Err(ExperienceClientError::Reply("a uuid_i repeats".into()));
            }
            out.push((id, allow));
        }
        index += 1;
    }
    Ok(out)
}

/// 137–144 and 250–257: the reply's values that are dictionaries, in reply
/// order — the service's `result` strings, `null` among them, are not — each
/// `new ExperienceInfo(dict)`, whose parse throws reach the caller.
fn dict_infos(reply: &FieldMap) -> Result<Vec<ExperienceInfo>, ExperienceClientError> {
    let mut out = Vec::new();
    for value in reply.values() {
        if let Field::Map(map) = value {
            out.push(info_of(map)?);
        }
    }
    Ok(out)
}

/// 226: `new ExperienceInfo(replyData)` — the whole reply map, whose
/// `result`-only documents read as a default info, not the null.
fn info_of(map: &FieldMap) -> Result<ExperienceInfo, ExperienceClientError> {
    ExperienceInfo::from_form(map)
        .map_err(|error| ExperienceClientError::Reply(format!("an info field: {}", error.0)))
}

/// 203, 281 and 310: `experienceList.Select(x => UUID.Parse(x.ToString()))`
/// — every value of the reply, in order, each an id or the throw. The
/// service's `Failure` document among them is the throw, so an empty list
/// answers here and a failure does not. The acceptance is [`omv_parse_id`]'s,
/// not [`omv_try_parse_id`]'s: these three reads call the static `UUID.Parse`,
/// which reads a leading id out of a longer text and ignores the rest.
fn id_list(reply: &FieldMap) -> Result<Vec<Uuid>, ExperienceClientError> {
    reply
        .values()
        .map(|value| {
            omv_parse_id(&reply_text(value))
                .ok_or_else(|| ExperienceClientError::Reply("a reply value is not a uuid".into()))
        })
        .collect()
}

/// OpenMetaverse `UUID.TryParse`'s acceptance, as an option: **U+0020 only**
/// trimmed at both ends, 32 or 36 characters, the hex body parsing. This is
/// not `String.Trim()` and not `char::is_whitespace`: the pin refuses a tab,
/// a newline, a CR, a VT, a FF, a no-break space and every other whitespace
/// character, so trimming the Unicode set here would accept ids the pin
/// refuses. Probed on the pin's `UtopiaSkye.OpenMetaverse.Types` 1.2.9
/// (`lib/net10.0`) under .NET 10 over thirty-four padding characters, and
/// recorded through the pinned connector in
/// `fixtures/experience/replies.json`'s `permissions tab id`,
/// `permissions newline id` and `permissions nbsp id`, which each answer no
/// permission. `ferroan_scene::omv_uuid` answers nil for a failure, and nil
/// is a reply value here, so the connector needs the difference (the same
/// choice `ferroan_services`'s `groups/model.rs` makes for its strict parse).
///
/// `pub(crate)` because the caps module Q643 ports reads ids through the same
/// rule: `ExperienceQueryGetHandler` 899 and the two `IsExperience*` handlers
/// 1161 and 1197 call `UUID.TryParse` on a query value.
pub(crate) fn omv_try_parse_id(text: &str) -> Option<Uuid> {
    let trimmed = text.trim_matches(' ');
    if matches!(trimmed.len(), 32 | 36) {
        Uuid::parse_str(trimmed).ok()
    } else {
        None
    }
}

/// OpenMetaverse's `UUID.Parse`, the acceptance the three id reads get
/// (203, 281 and 310): skip any number of leading U+0020, then read the first
/// 36 characters as a dashed id or the first 32 as compact hex and **ignore
/// whatever follows**. A leading tab, newline or any other whitespace throws,
/// and so does a text too short to start one of the two. This is the same
/// rule as `ferroan_services`'s `omv_uuid_ctor`, which the groups connector
/// probes apart from its `TryParse` twin over seventy-eight spellings; the
/// rule is written here as well because that crate does not export it, and
/// the two must not drift.
///
/// U+0020 is skipped at the left and nowhere else. A probe over
/// twenty-four spellings of `UUID.Parse`, `UUID.TryParse` and the
/// `UUID(string)` constructor throws on every interior space — at a dash
/// slot, inside a group, standing in for a hex digit, and as a tab — while
/// `UUID.TryParse` refuses all of them too, so a rule that collected the
/// first 36 non-space characters wherever they sat would read through ids the
/// pin refuses.
///
/// `fixtures/experience/replies.json` records the difference through the
/// pinned connector: `agent tail` carries a Hypergrid UUI tail and answers
/// the id, `agent tail x` carries an `x` and a newline and answers both ids,
/// `agent leading space` skips two spaces and a padded compact spelling,
/// `agent tail space hex` puts a space and four hex digits after a full
/// compact body and still answers the id, and `agent interior space`,
/// `agent interior space compact`, `agent interior tab`, `agent space for a
/// digit` and `group interior space` each throw.
///
/// `pub(crate)` because the caps module Q643 ports reads ids through the same
/// rule: `GetExperienceInfoGetHandler` 1316 calls the static `UUID.Parse` on
/// each `public_id` query value, and `None` here is the throw.
pub(crate) fn omv_parse_id(text: &str) -> Option<Uuid> {
    // Only U+0020 is skipped: a leading tab, newline or any other space
    // throws in the pin, so this is not `trim_start` and not
    // `char::is_whitespace`.
    let text = text.trim_start_matches(' ');
    let bytes = text.as_bytes();
    if dashed_prefix(bytes) {
        // `dashed_prefix` proved bytes 0..36 are ASCII, so the slice is one.
        let head = std::str::from_utf8(&bytes[..36]).ok()?;
        return Uuid::parse_str(head).ok();
    }
    if bytes.len() >= 32 && bytes[..32].iter().all(u8::is_ascii_hexdigit) {
        let head = std::str::from_utf8(&bytes[..32]).ok()?;
        return Uuid::parse_str(head).ok();
    }
    None
}

/// Whether the first 36 bytes are the dashed spelling: a dash at 8, 13, 18
/// and 23 and a hex digit everywhere else among them. A dash anywhere else,
/// or a non-hex digit anywhere among the 36, fails, which makes the dashed
/// branch and the compact branch disjoint: the dashed id has dashes in its
/// first 32 bytes, so no text takes both.
fn dashed_prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 36
        && bytes
            .iter()
            .take(36)
            .enumerate()
            .all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => *byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            })
}

/// `bool.Parse`: trims every whitespace character at both ends, then the two
/// spellings in either case, and nothing else. The digits are not accepted —
/// `bool.Parse("1")` throws, which the scan turns into its error — and the
/// case fold is ordinal, so a fullwidth `Ｔｒｕｅ` does not parse. The
/// trimming is the pin's, not an addition: `fixtures/experience/replies.json`
/// records `permissions padded bool`, `permissions tab bool` and
/// `permissions nbsp bool` answering a permission, and `permissions digit
/// bool` throwing. Rust's `trim` is the Unicode `White_Space` set, and that
/// equality is a committed record rather than a transcription of a probe:
/// `fixtures/experience/whitespace.json`, written by `cargo xtask experience
/// reply-generate` from the runtime the pinned connector runs on and checked by
/// `reply-verify`, holds the runtime's `char.IsWhiteSpace` enumeration over
/// every code point U+0000..U+FFFF (the surrogates skipped, since a `char` is
/// one UTF-16 code unit and neither surrogate trims), its supplementary
/// `SpaceSeparator` count, and `bool.Parse`'s answer for every character of the
/// set and for seven outsiders. At Pin10 on .NET 10.0.15 the set is
/// twenty-five characters — `0009 000a 000b 000c 000d 0020 0085 00a0 1680
/// 2000-200a 2028 2029 202f 205f 3000` — the supplementary count is zero, and
/// `bool.Parse` throws `FormatException` on every code point outside the set.
/// `dotnet_bool_trims_exactly_the_set_the_probe_measured` enumerates Rust's own
/// set over both planes, asserts it equals the record, and then pins the trim
/// in both directions.
///
/// U+0000 is the one character the two disagree on, and it cannot reach this
/// function: .NET's `bool.Parse` ignores a leading or trailing NUL and answers
/// `true` for a NUL-padded `True`, while `char.IsWhiteSpace` calls NUL False
/// and `Trim` keeps it, so Rust's `trim` leaves it and this answers `None`.
/// The pin's own reader refuses the character — as it refuses U+000B, U+000C
/// and U+001C–U+001F, which XML 1.0 2.2's `Char` production forbids — so
/// `ParseXmlResponse`'s catch (ServerUtils.cs 520–523) answers `[]` at 525 and
/// 83 never sees one; `parse_xml_response` refuses the same characters through
/// `is_xml_char` and answers the same empty map. `replies.json`'s
/// `permissions control bool` case records the pin's answer for a U+001C-padded
/// permission: no permission and no throw.
/// `dotnet_bool_does_not_trim_a_nul_the_pin_ignores` records the divergence and
/// the refusal that makes it unreachable, reading both from the same fixture.
///
/// The service writes `True` and `False`.
fn dotnet_bool(text: &str) -> Option<bool> {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("true") {
        return Some(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return Some(false);
    }
    None
}

/// `object.ToString()` on a parsed reply value, as the connector's parses
/// read it. The documents the pinned service writes carry text nodes; the
/// other arms are what the pin's dictionary renders for them.
fn reply_text(value: &Field) -> String {
    match value {
        Field::Str(text) | Field::Uuid(text) => text.clone(),
        Field::Bool(true) => "True".to_string(),
        Field::Bool(false) => "False".to_string(),
        Field::Int(number) => number.to_string(),
        Field::List(_) => "System.Collections.Generic.List`1[System.String]".to_string(),
        Field::Map(_) => {
            "System.Collections.Generic.Dictionary`2[System.String,System.Object]".to_string()
        }
        Field::Null => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RegionConfig;
    // Only the refusing-store test names the store type; it is imported here
    // rather than at the top of the file so a non-test build, which compiles
    // this module out, does not see an unused import.
    use ferroan_services::experience::ExperienceStore;

    fn remote_config(uri: &str) -> Config {
        Config::parse(&format!(
            "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n[ExperienceService]\nExperienceServerURI = {uri}\n"
        ))
        .unwrap()
    }

    fn parse(document: &str) -> FieldMap {
        ferroan_http::parse_xml_response(document).unwrap()
    }

    // ---- the capture ----

    use serde_json::{Value, json};

    /// `fixtures/experience/connector.json` with its pin: the forms, the
    /// service's reply bytes and the connector's own answers, recorded by
    /// `cargo xtask experience connector-generate` from the pinned
    /// `ExperienceServicesConnector` over the pinned service on MySQL.
    fn connector_fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/experience/connector.json"
        );
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        assert_eq!(fixture["backend"], json!("mysql"));
        fixture
    }

    /// `fixtures/experience/replies.json` with its pin: the forms, the
    /// hand-made reply bytes and the connector's own answers, recorded by
    /// `cargo xtask experience reply-generate` from the pinned
    /// `ExperienceServicesConnector` answering a loopback server. No store
    /// runs: the documents are hand-made, which is the only way a padded id,
    /// a padded permission or an id that carries a tail reaches the pin's
    /// parses at all.
    fn replies_fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/experience/replies.json"
        );
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        assert_eq!(fixture["backend"], json!("loopback"));
        fixture
    }

    /// `fixtures/experience/connector-kv.json` with its pin (Q642): the seven
    /// key-value calls' forms, the service's reply bytes and the connector's
    /// own answers, recorded by `cargo xtask experience
    /// connector-kv-generate`. A second capture and not more cases in
    /// [`connector_fixture`], because that file's case count and byte size are
    /// quoted in five documents and regenerating them would make those quotes
    /// stale.
    fn connector_kv_fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/experience/connector-kv.json"
        );
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        assert_eq!(fixture["backend"], json!("mysql"));
        fixture
    }

    /// `fixtures/experience/replies-kv.json` with its pin (Q642): the same
    /// seven calls answering hand-made documents, recorded by `cargo xtask
    /// experience reply-kv-generate`. No store runs, so this is where the
    /// ordinal `success` compare, the `int.Parse` of the count and `GetKeys`'
    /// "every value" rule are told apart from the readings a capture of the
    /// real service cannot reach.
    fn replies_kv_fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/experience/replies-kv.json"
        );
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        assert_eq!(fixture["backend"], json!("loopback"));
        fixture
    }

    /// A loopback service on `/experience`: keeps every form it receives and
    /// answers every call with the prepared reply bytes and status.
    struct Stub {
        reply: std::sync::Mutex<Vec<u8>>,
        status: std::sync::Mutex<u16>,
        bodies: std::sync::Mutex<Vec<String>>,
    }

    impl Stub {
        async fn spawn() -> (Arc<Stub>, u16, tokio::task::JoinHandle<()>) {
            let stub = Arc::new(Stub {
                reply: std::sync::Mutex::new(Vec::new()),
                status: std::sync::Mutex::new(200),
                bodies: std::sync::Mutex::new(Vec::new()),
            });
            let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = socket.local_addr().unwrap().port();
            let state = stub.clone();
            let app = axum::Router::new().route(
                "/experience",
                axum::routing::post(move |body: String| {
                    let state = state.clone();
                    async move {
                        state.bodies.lock().unwrap().push(body);
                        let reply = state.reply.lock().unwrap().clone();
                        let status = state.status.lock().unwrap();
                        (
                            axum::http::StatusCode::from_u16(*status)
                                .unwrap_or(axum::http::StatusCode::OK),
                            [(axum::http::header::CONTENT_TYPE, "application/xml")],
                            reply,
                        )
                    }
                }),
            );
            let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
            (stub, port, task)
        }

        fn set_reply(&self, reply: &[u8]) {
            *self.reply.lock().unwrap() = reply.to_vec();
        }

        fn set_status(&self, status: u16) {
            *self.status.lock().unwrap() = status;
        }

        fn take_bodies(&self) -> Vec<String> {
            std::mem::take(&mut *self.bodies.lock().unwrap())
        }
    }

    /// Every recorded case: the client posts the pinned connector's form to
    /// the stub, which answers the pinned service's reply bytes, and both the
    /// form and the parsed answer equal the capture's. The case the pinned
    /// connector threw on answers the error.
    #[tokio::test]
    async fn the_capture_pins_every_form_and_answer_the_row_names() {
        let fixture = connector_fixture();
        let cases = fixture["cases"].as_array().expect("the cases");
        assert_eq!(cases.len(), 32, "the recorded case count");
        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        assert!(client.enabled());
        for case in cases {
            let label = case["label"].as_str().expect("a label");
            stub.set_reply(&hex_decode(case["reply"].as_str().expect("a reply")));
            let outcome = call(&client, case, label).await;
            let bodies = stub.take_bodies();
            assert_eq!(
                bodies.len(),
                1,
                "{label}: the client posted {} forms",
                bodies.len()
            );
            assert_eq!(
                bodies[0],
                case["form"].as_str().expect("a form"),
                "{label}: the form differs from the pinned connector's"
            );
            if case["threw"].as_bool().expect("a threw flag") {
                // The recorder's own guard throws `InvalidOperationException`
                // (ConnectorCases.cs's `Serialize` catch-all), and such a
                // guard throw stood in for the connector's in an earlier
                // recording; the recorded type must be one the pin's parse
                // arms throw — `FormatException` from `UUID.Parse` and
                // `bool.Parse`, `ArgumentException` from `Dictionary.Add`.
                let threw_type = case["threw_type"].as_str().expect("a threw type");
                assert!(
                    matches!(threw_type, "FormatException" | "ArgumentException"),
                    "{label}: the recorded throw {threw_type} is not one the pinned parse throws"
                );
                assert!(
                    matches!(outcome, Err(ExperienceClientError::Reply(_))),
                    "{label}: the pinned connector threw {threw_type} and Ferroan answered {outcome:?}"
                );
            } else {
                let answer = outcome.unwrap_or_else(|error| panic!("{label}: {error}"));
                assert_eq!(
                    answer, case["result"],
                    "{label}: the answer differs from the pinned connector's"
                );
            }
        }
        task.abort();
    }

    /// Every recorded hand-made reply: the client posts the pinned
    /// connector's form to the stub, which answers the recorded document,
    /// and both the form and the parsed answer equal the capture's. These
    /// are the replies the pinned service cannot produce, so this is where
    /// the three parse rules are told apart: [`omv_try_parse_id`]'s U+0020
    /// only trim against [`omv_parse_id`]'s leading-space-and-ignored-tail
    /// rule, and [`dotnet_bool`]'s trim. A wrong rule answers a different id
    /// list, skips a pair the pin keeps or errors where the pin answers, and
    /// the case below goes red on it. The five interior-space cases are what
    /// tells [`omv_parse_id`] apart from a rule that collected the first 36
    /// non-space characters wherever they sat: the pin throws on all five.
    ///
    /// The three padding cases at the end of the permission group are the trim
    /// rule's, and each is a different wrong answer. `permissions control bool`
    /// is the one reply a control character reaches: the pin's reader refuses
    /// the document, `ParseXmlResponse` answers `[]` and the scan answers no
    /// permission, so a rule that trimmed U+001C at [`dotnet_bool`] would answer
    /// a pair here where the capture records none. `permissions zero width bool`
    /// and `permissions bom bool` are the two padding characters the reader
    /// *accepts* — U+200B and U+FEFF are legal XML — so each reaches 83 and
    /// records the pin's `FormatException`, which is a rule that trimmed either
    /// of them answering a permission where the capture records a throw. Both
    /// are also recorded character by character in
    /// [`fixtures/experience/whitespace.json`](../../../fixtures/experience/whitespace.json),
    /// which the capture above cannot reach: a reply carries one padding
    /// character at a time, while the record carries all thirty-two.
    ///
    /// The two cases the id rule's length test turns on are `permissions
    /// compact id` and `permissions braced id`, and they are the only ones
    /// whose id is not a dashed 36. The pin's `UUID.TryParse` takes a compact
    /// 32-digit body and a dashed 36, skips U+0020 at either end, and refuses
    /// both wrapped shapes `Uuid::parse_str` takes — `{...}` at 38 and
    /// `urn:uuid:` at 45 — so the first records a pair answered and the
    /// second records none. Together with the dashed cases they pin the gate
    /// in both directions: a rule that dropped the 32 alternative answers
    /// nothing where the capture records a pair, and a rule that dropped the
    /// test altogether lets `parse_str`'s own acceptance decide and answers a
    /// pair where the capture records none. The thirteen spellings behind both
    /// answers, measured against the `OpenMetaverse.Types` assembly the oracle
    /// builds from the pin and not read off the capture, are recorded in
    /// `docs/found/Q641.md`.
    #[tokio::test]
    async fn the_hand_made_replies_pin_the_three_parse_rules() {
        let fixture = replies_fixture();
        let cases = fixture["cases"].as_array().expect("the cases");
        assert_eq!(cases.len(), 32, "the recorded case count");
        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        assert!(client.enabled());
        for case in cases {
            let label = case["label"].as_str().expect("a label");
            stub.set_reply(&hex_decode(case["reply"].as_str().expect("a reply")));
            let outcome = call(&client, case, label).await;
            let bodies = stub.take_bodies();
            assert_eq!(
                bodies.len(),
                1,
                "{label}: the client posted {} forms",
                bodies.len()
            );
            assert_eq!(
                bodies[0],
                case["form"].as_str().expect("a form"),
                "{label}: the form differs from the pinned connector's"
            );
            if case["threw"].as_bool().expect("a threw flag") {
                // Every throw in this capture is a parse's and every recorded
                // type is `FormatException`, which the assert below requires:
                // `UUID.TryParse` skips a bad id and never throws. The ten are
                // `bool.Parse` on the digits and on the two padding characters
                // the reader accepts, U+200B and U+FEFF, and `UUID.Parse` on a
                // leading tab, on an interior space in a dashed or a compact
                // id, on a space standing in for a hex digit, on an interior
                // tab in two reads, and on the `Failure` document.
                let threw_type = case["threw_type"].as_str().expect("a threw type");
                assert_eq!(
                    threw_type, "FormatException",
                    "{label}: the recorded throw {threw_type} is not one the pinned parse throws"
                );
                assert!(
                    matches!(outcome, Err(ExperienceClientError::Reply(_))),
                    "{label}: the pinned connector threw {threw_type} and Ferroan answered {outcome:?}"
                );
            } else {
                let answer = outcome.unwrap_or_else(|error| panic!("{label}: {error}"));
                assert_eq!(
                    answer, case["result"],
                    "{label}: the answer differs from the pinned connector's"
                );
            }
        }
        task.abort();
    }

    /// Every recorded key-value case (Q642, P5.53): the client posts the
    /// pinned connector's `METHOD=accesskvdatabase` form to the stub, which
    /// answers the pinned service's reply bytes, and both the form and the
    /// parsed answer equal the capture's. The capture records what the row
    /// names — `GET`, `CREATE`, `UPDATE`, `DELETE`, `COUNT`, `GETKEYS` and
    /// `SIZE`, `missing` and `exists` among them — and two answers the served
    /// handler gives only when its store failed: the `Failure` document read
    /// as a write's result text, and `GetKeys` answering it as a one-element
    /// list because 480–482 filters on no key name and tests no `result`.
    #[tokio::test]
    async fn the_kv_capture_pins_every_form_and_answer_the_row_names() {
        let fixture = connector_kv_fixture();
        let cases = fixture["cases"].as_array().expect("the cases");
        assert_eq!(cases.len(), 32, "the recorded case count");

        // The row names seven actions and two result texts. A capture that
        // missed one of them would still pass the loop below, so each is
        // required to be present before the loop runs.
        let mut calls: Vec<&str> = Vec::new();
        let mut answers: Vec<String> = Vec::new();
        for case in cases {
            calls.push(case["call"].as_str().expect("a call"));
            match &case["result"] {
                Value::String(text) => answers.push(text.clone()),
                Value::Null => {}
                other => answers.push(other.to_string()),
            }
        }
        for call in [
            "getkeyvalue",
            "createkeyvalue",
            "updatekeyvalue",
            "deletekey",
            "getkeycount",
            "getkeys",
            "getsize",
        ] {
            assert!(
                calls.contains(&call),
                "the capture records no {call} case: {calls:?}"
            );
        }
        for answer in ["success", "exists", "missing", "Failure"] {
            assert!(
                answers.iter().any(|text| text == answer),
                "the capture records no {answer:?} answer, which the row names: {answers:?}"
            );
        }

        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        assert!(client.enabled());
        for case in cases {
            let label = case["label"].as_str().expect("a label");
            stub.set_reply(&hex_decode(case["reply"].as_str().expect("a reply")));
            let outcome = call(&client, case, label).await;
            let bodies = stub.take_bodies();
            assert_eq!(
                bodies.len(),
                1,
                "{label}: the client posted {} forms",
                bodies.len()
            );
            assert_eq!(
                bodies[0],
                case["form"].as_str().expect("a form"),
                "{label}: the form differs from the pinned connector's"
            );
            if case["threw"].as_bool().expect("a threw flag") {
                // The seven calls let every throw reach the caller, and the
                // only parse in the range is `int.Parse` of the count, so the
                // recorded type must be one of the two it throws.
                let threw_type = case["threw_type"].as_str().expect("a threw type");
                assert!(
                    matches!(threw_type, "FormatException" | "OverflowException"),
                    "{label}: the recorded throw {threw_type} is not one the pinned parse throws"
                );
                assert!(
                    matches!(outcome, Err(ExperienceClientError::Reply(_))),
                    "{label}: the pinned connector threw {threw_type} and Ferroan answered {outcome:?}"
                );
            } else {
                let answer = outcome.unwrap_or_else(|error| panic!("{label}: {error}"));
                assert_eq!(
                    answer, case["result"],
                    "{label}: the answer differs from the pinned connector's"
                );
            }
        }
        task.abort();
    }

    /// Every recorded hand-made key-value reply (Q642, P5.53). The pinned
    /// service writes a lower-case `success`, an integer `count` and only
    /// `key_i` fields, so none of this capture's readings is observable
    /// through it: the ordinal `== "success"` compare at 335, 448 and 506
    /// against a case-folded one, the `ContainsKey("value")` guard at 337,
    /// `int.Parse` at 452 and 510 against a parse that answers 0 or truncates,
    /// and `GetKeys` at 480–482 against a rule that kept only the `key_i`
    /// fields. Each wrong reading answers a different value here and the case
    /// below goes red on it.
    #[tokio::test]
    async fn the_kv_replies_pin_the_parse_rules_the_service_cannot_reach() {
        let fixture = replies_kv_fixture();
        let cases = fixture["cases"].as_array().expect("the cases");
        assert_eq!(cases.len(), 33, "the recorded case count");
        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        assert!(client.enabled());
        let mut threw_count = 0;
        for case in cases {
            let label = case["label"].as_str().expect("a label");
            stub.set_reply(&hex_decode(case["reply"].as_str().expect("a reply")));
            let outcome = call(&client, case, label).await;
            let bodies = stub.take_bodies();
            assert_eq!(
                bodies.len(),
                1,
                "{label}: the client posted {} forms",
                bodies.len()
            );
            assert_eq!(
                bodies[0],
                case["form"].as_str().expect("a form"),
                "{label}: the form differs from the pinned connector's"
            );
            if case["threw"].as_bool().expect("a threw flag") {
                threw_count += 1;
                // The three are the count's own parse: `FormatException` for a
                // text that is not an integer, `1,024` among them because
                // `NumberStyles.Integer` takes no group separator, and
                // `OverflowException` past the Int32 range.
                let threw_type = case["threw_type"].as_str().expect("a threw type");
                assert!(
                    matches!(threw_type, "FormatException" | "OverflowException"),
                    "{label}: the recorded throw {threw_type} is not one the pinned parse throws"
                );
                assert!(
                    matches!(outcome, Err(ExperienceClientError::Reply(_))),
                    "{label}: the pinned connector threw {threw_type} and Ferroan answered {outcome:?}"
                );
            } else {
                let answer = outcome.unwrap_or_else(|error| panic!("{label}: {error}"));
                assert_eq!(
                    answer, case["result"],
                    "{label}: the answer differs from the pinned connector's"
                );
            }
        }
        // The capture is only worth its runs if its throws are real: a harness
        // that recorded no throw at all would leave `int.Parse` unpinned.
        assert_eq!(threw_count, 3, "the recorded throw count");
        task.abort();
    }

    /// One recorded call through the client, its answer as a JSON value.
    async fn call(
        client: &ExperienceClient,
        case: &Value,
        label: &str,
    ) -> Result<Value, ExperienceClientError> {
        let input = &case["input"];
        match case["call"].as_str().expect("a call") {
            "getpermissions" => client
                .fetch_experience_permissions(id(input, "agent_id", label))
                .await
                .map(permissions_answer),
            "updatepermission" => client
                .update_experience_permissions(
                    id(input, "agent_id", label),
                    id(input, "experience", label),
                    permission(input["permission"].as_str().expect("a permission"), label),
                )
                .await
                .map(Value::Bool),
            "getexperienceinfos" => client
                .get_experience_infos(&ids(input, "experiences", label))
                .await
                .map(infos_answer),
            "getagentexperiences" => client
                .get_agent_experiences(id(input, "agent_id", label))
                .await
                .map(ids_answer),
            "updateexperienceinfo" => {
                client
                    .update_experience_info(&info(case, label))
                    .await
                    .map(|written| match written {
                        Some(info) => info_answer(&info),
                        None => Value::Null,
                    })
            }
            "findexperiences" => client
                .find_experiences_by_name(input["search"].as_str().expect("a search"))
                .await
                .map(infos_answer),
            "getgroupexperiences" => client
                .get_group_experiences(id(input, "group_id", label))
                .await
                .map(ids_answer),
            "getexperiencesforgroups" => client
                .get_experiences_for_groups(&ids(input, "groups", label))
                .await
                .map(ids_answer),
            // Q642's seven, whose answers are the service's own text, the
            // stored value, the two numbers and the key list.
            "getkeyvalue" => client
                .get_key_value(id(input, "experience", label), text(input, "key", label))
                .await
                .map(|value| value.map_or(Value::Null, Value::String)),
            "createkeyvalue" => client
                .create_key_value(
                    id(input, "experience", label),
                    text(input, "key", label),
                    text(input, "value", label),
                )
                .await
                .map(Value::String),
            "updatekeyvalue" => client
                .update_key_value(
                    id(input, "experience", label),
                    text(input, "key", label),
                    text(input, "value", label),
                    input["check"]
                        .as_bool()
                        .unwrap_or_else(|| panic!("{label}: check is not a flag")),
                    text(input, "original", label),
                )
                .await
                .map(Value::String),
            "deletekey" => client
                .delete_key(id(input, "experience", label), text(input, "key", label))
                .await
                .map(Value::String),
            "getkeycount" => client
                .get_key_count(id(input, "experience", label))
                .await
                .map(|count| json!(count)),
            "getkeys" => client
                .get_keys(
                    id(input, "experience", label),
                    number(input, "start", label),
                    number(input, "count", label),
                )
                .await
                .map(|keys| Value::Array(keys.into_iter().map(Value::String).collect())),
            "getsize" => client
                .get_size(id(input, "experience", label))
                .await
                .map(|count| json!(count)),
            other => panic!("{label}: unrecorded call {other}"),
        }
    }

    /// One recorded input string, borrowed from the case rather than copied.
    fn text<'a>(input: &'a Value, key: &str, label: &str) -> &'a str {
        input[key]
            .as_str()
            .unwrap_or_else(|| panic!("{label}: {key} is not text"))
    }

    /// One recorded input integer, which the key-window cases carry.
    fn number(input: &Value, key: &str, label: &str) -> i32 {
        input[key]
            .as_i64()
            .unwrap_or_else(|| panic!("{label}: {key} is not a number")) as i32
    }

    fn id(input: &Value, key: &str, label: &str) -> Uuid {
        let text = input[key]
            .as_str()
            .unwrap_or_else(|| panic!("{label}: {key} is not text"));
        Uuid::parse_str(text).unwrap_or_else(|error| panic!("{label}: {key}: {error}"))
    }

    fn ids(input: &Value, key: &str, label: &str) -> Vec<Uuid> {
        input[key]
            .as_array()
            .unwrap_or_else(|| panic!("{label}: {key} is not an array"))
            .iter()
            .map(|value| {
                let text = value.as_str().expect("an id");
                Uuid::parse_str(text).unwrap_or_else(|error| panic!("{label}: {text}: {error}"))
            })
            .collect()
    }

    fn permission(text: &str, label: &str) -> ExperiencePermission {
        match text {
            "Allowed" => ExperiencePermission::Allowed,
            "Blocked" => ExperiencePermission::Blocked,
            "None" => ExperiencePermission::None,
            other => panic!("{label}: unrecorded permission {other}"),
        }
    }

    fn info(case: &Value, label: &str) -> ExperienceInfo {
        // The recorded input of an `updateexperienceinfo` case is the info's
        // own ten fields, as `ExperienceInfo.ToDictionary` writes them.
        let object = case["input"]
            .as_object()
            .unwrap_or_else(|| panic!("{label}: the info is not an object"));
        ExperienceInfo {
            public_id: field_id(object, "public_id", label),
            owner_id: field_id(object, "owner_id", label),
            group_id: field_id(object, "group_id", label),
            logo: field_id(object, "logo", label),
            name: field_text(object, "name", label),
            description: field_text(object, "description", label),
            marketplace: field_text(object, "marketplace", label),
            slurl: field_text(object, "slurl", label),
            properties: field_number(object, "properties", label),
            maturity: field_number(object, "maturity", label),
        }
    }

    fn field_id(object: &serde_json::Map<String, Value>, key: &str, label: &str) -> Uuid {
        let text = field_text(object, key, label);
        Uuid::parse_str(&text).unwrap_or_else(|error| panic!("{label}: info {key}: {error}"))
    }

    fn field_text(object: &serde_json::Map<String, Value>, key: &str, label: &str) -> String {
        object[key]
            .as_str()
            .unwrap_or_else(|| panic!("{label}: info {key} is not text"))
            .to_owned()
    }

    fn field_number(object: &serde_json::Map<String, Value>, key: &str, label: &str) -> i32 {
        object[key]
            .as_i64()
            .unwrap_or_else(|| panic!("{label}: info {key} is not a number")) as i32
    }

    fn permissions_answer(permissions: Vec<(Uuid, bool)>) -> Value {
        Value::Array(
            permissions
                .into_iter()
                .map(|(id, allow)| json!([id.to_string(), allow]))
                .collect(),
        )
    }

    fn ids_answer(ids: Vec<Uuid>) -> Value {
        Value::Array(
            ids.into_iter()
                .map(|id| Value::String(id.to_string()))
                .collect(),
        )
    }

    fn infos_answer(infos: Vec<ExperienceInfo>) -> Value {
        Value::Array(infos.iter().map(info_answer).collect())
    }

    /// The answer in `ExperienceInfo.ToDictionary`'s order, the order the
    /// capture's objects carry.
    fn info_answer(info: &ExperienceInfo) -> Value {
        json!({
            "public_id": info.public_id.to_string(),
            "owner_id": info.owner_id.to_string(),
            "group_id": info.group_id.to_string(),
            "name": info.name,
            "description": info.description,
            "logo": info.logo.to_string(),
            "marketplace": info.marketplace,
            "slurl": info.slurl,
            "properties": info.properties,
            "maturity": info.maturity,
        })
    }

    fn hex_decode(text: &str) -> Vec<u8> {
        assert!(text.len().is_multiple_of(2), "an odd hex reply");
        (0..text.len() / 2)
            .map(|index| {
                u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                    .unwrap_or_else(|error| panic!("reply hex: {error}"))
            })
            .collect()
    }

    // ---- the local connector over MySQL ----

    /// The local connector against a real migrated MySQL `Experience` store:
    /// the writes and the reads round-trip through the in-process service.
    /// The store's schema must already exist — the C# oracle's run creates
    /// it (`cargo xtask experience connector-generate`), because
    /// `crates/ferroan-services` does not run the migration — and the rows
    /// this run writes stay, the connector's range having no delete. Skips,
    /// saying so, when `FERROAN_EXPERIENCE_ADO_MYSQL` is unset.
    #[tokio::test]
    async fn the_local_connector_round_trips_over_mysql() {
        let Ok(ado) = std::env::var("FERROAN_EXPERIENCE_ADO_MYSQL") else {
            eprintln!("FERROAN_EXPERIENCE_ADO_MYSQL unset; local experience connector skipped");
            return;
        };
        let mut config = Config::default();
        config.set(
            "Modules",
            "ExperienceService",
            "LocalExperienceServicesConnector",
        );
        config.set(
            "ExperienceService",
            "LocalServiceModule",
            "OpenSim.Services.ExperienceService.dll:ExperienceService",
        );
        config.set(
            "ExperienceService",
            "StorageProvider",
            "OpenSim.Data.MySQL.dll:MySqlExperienceData",
        );
        config.set(
            "ExperienceService",
            "ConnectionString",
            &without_pooling(&ado),
        );
        let client = ExperienceClient::open(&config).await.unwrap();
        assert!(client.enabled(), "the local service did not load");
        // Ids of this run: the store keeps earlier runs' rows, and the row
        // writes have no delete in the connector's range.
        let agent = Uuid::new_v4();
        let group = Uuid::new_v4();
        let experience = Uuid::new_v4();
        let info = ExperienceInfo {
            public_id: experience,
            owner_id: agent,
            group_id: group,
            name: format!("Q641 local {}", &experience.to_string()[..8]),
            description: "A fixture".to_owned(),
            logo: Uuid::nil(),
            marketplace: String::new(),
            slurl: "secondlife://grid/region".to_owned(),
            properties: 4,
            maturity: 13,
        };
        let written = client
            .update_experience_info(&info)
            .await
            .unwrap()
            .expect("the write reads back");
        assert_eq!(written, info);
        assert!(
            client
                .update_experience_permissions(agent, experience, ExperiencePermission::Allowed)
                .await
                .unwrap()
        );
        assert!(
            client
                .fetch_experience_permissions(agent)
                .await
                .unwrap()
                .contains(&(experience, true))
        );
        assert_eq!(
            client.get_experience_infos(&[experience]).await.unwrap(),
            vec![info.clone()]
        );
        assert!(
            client
                .find_experiences_by_name(&info.name)
                .await
                .unwrap()
                .contains(&info)
        );
        assert!(
            client
                .get_agent_experiences(agent)
                .await
                .unwrap()
                .contains(&experience)
        );
        assert!(
            client
                .get_group_experiences(group)
                .await
                .unwrap()
                .contains(&experience)
        );
        assert!(
            client
                .get_experiences_for_groups(&[group])
                .await
                .unwrap()
                .contains(&experience)
        );
        assert!(
            client
                .update_experience_permissions(agent, experience, ExperiencePermission::None)
                .await
                .unwrap()
        );
        assert!(
            !client
                .fetch_experience_permissions(agent)
                .await
                .unwrap()
                .contains(&(experience, true))
        );
    }

    /// The local connector's seven key-value methods over a real migrated
    /// MySQL store (Q642, P5.53). This is the arm neither capture reaches: a
    /// capture of the pinned connector always selects the *remote* connector,
    /// because that is what the region's ini names, so a dispatch wired to the
    /// wrong service method — `get_size` answering the key count, `get_keys`
    /// answering the values, `delete_key` answering the create's — stays green
    /// under both captures and reddens only here. The service's own key-value
    /// answers are Q640's capture's, replayed by `ferroan-services`; what this
    /// pins is that the client's local arm reaches each of them.
    ///
    /// `experience_kv` has no foreign key to `experiences`
    /// (`Experience.migrations` 33–38), so no info row is written and none is
    /// left behind, and the keys the run creates are deleted at the end. The
    /// size assertion is the byte one and not the character one: the value the
    /// store holds at that point is `très`, four characters and five UTF-8
    /// bytes, so a store that counted characters would answer 9 where the pin's
    /// `SUM(LENGTH(key) + LENGTH(value))` answers 10. Both checked updates are
    /// load-bearing and in that order — the stale original answers `mismatch`
    /// whichever way the arm treats `original`, so it is the second one, which
    /// passes the stored value back and answers `success`, that pins the
    /// argument reaching the service at all. Skips, saying so, when
    /// `FERROAN_EXPERIENCE_ADO_MYSQL` is unset.
    #[tokio::test]
    async fn the_local_connector_key_value_round_trips_over_mysql() {
        let Ok(ado) = std::env::var("FERROAN_EXPERIENCE_ADO_MYSQL") else {
            eprintln!("FERROAN_EXPERIENCE_ADO_MYSQL unset; local key-value connector skipped");
            return;
        };
        let mut config = Config::default();
        config.set(
            "Modules",
            "ExperienceService",
            "LocalExperienceServicesConnector",
        );
        config.set(
            "ExperienceService",
            "LocalServiceModule",
            "OpenSim.Services.ExperienceService.dll:ExperienceService",
        );
        config.set(
            "ExperienceService",
            "StorageProvider",
            "OpenSim.Data.MySQL.dll:MySqlExperienceData",
        );
        config.set(
            "ExperienceService",
            "ConnectionString",
            &without_pooling(&ado),
        );
        let client = ExperienceClient::open(&config).await.unwrap();
        assert!(client.enabled(), "the local service did not load");
        // An id of this run: the store keeps earlier runs' rows, and this one
        // leaves none of its own.
        let experience = Uuid::new_v4();
        assert_eq!(
            client.get_key_value(experience, "alpha").await.unwrap(),
            None,
            "a key the experience does not hold"
        );
        assert_eq!(client.get_key_count(experience).await.unwrap(), 0);
        assert_eq!(client.get_size(experience).await.unwrap(), 0);
        assert!(client.get_keys(experience, 0, 10).await.unwrap().is_empty());
        assert_eq!(
            client
                .create_key_value(experience, "alpha", "one")
                .await
                .unwrap(),
            "success"
        );
        assert_eq!(
            client
                .create_key_value(experience, "alpha", "two")
                .await
                .unwrap(),
            "exists",
            "the second create of a held key"
        );
        assert_eq!(
            client
                .get_key_value(experience, "alpha")
                .await
                .unwrap()
                .as_deref(),
            Some("one"),
            "the create did not replace the held value"
        );
        assert_eq!(
            client
                .update_key_value(experience, "alpha", "été", false, "")
                .await
                .unwrap(),
            "success"
        );
        assert_eq!(
            client
                .get_key_value(experience, "alpha")
                .await
                .unwrap()
                .as_deref(),
            Some("été"),
            "the unchecked update did not write"
        );
        assert_eq!(
            client
                .update_key_value(experience, "alpha", "x", true, "one")
                .await
                .unwrap(),
            "mismatch",
            "the checked update with a stale original"
        );
        // The case above answers `mismatch` whichever way the local arm treats
        // `original`: the store holds `été`, so a dropped or blanked argument
        // still leaves `stored != original` and the service still refuses. This
        // one passes the stored value back and answers `success` only if the
        // argument reached the service at all, and it writes a value of the same
        // byte length so the size below still tells bytes from characters.
        assert_eq!(
            client
                .update_key_value(experience, "alpha", "très", true, "été")
                .await
                .unwrap(),
            "success",
            "the checked update whose original is the value the store holds"
        );
        assert_eq!(
            client
                .get_key_value(experience, "alpha")
                .await
                .unwrap()
                .as_deref(),
            Some("très"),
            "the checked update did not write the new value"
        );
        assert_eq!(client.get_key_count(experience).await.unwrap(), 1);
        assert_eq!(
            client.get_size(experience).await.unwrap(),
            10,
            "the pin's SUM(LENGTH(key) + LENGTH(value)) counts bytes: \
             `alpha` is 5 and `très` is 5, where the characters would be 5 and 4"
        );
        assert_eq!(
            client.get_keys(experience, 0, 10).await.unwrap(),
            vec!["alpha".to_string()]
        );
        assert_eq!(
            client.get_keys(experience, 1, 10).await.unwrap(),
            Vec::<String>::new(),
            "a start past the last key"
        );
        assert_eq!(
            client.delete_key(experience, "alpha").await.unwrap(),
            "success"
        );
        assert_eq!(
            client.delete_key(experience, "alpha").await.unwrap(),
            "missing",
            "the second delete of a gone key"
        );
        assert_eq!(client.get_key_count(experience).await.unwrap(), 0);
        assert_eq!(client.get_size(experience).await.unwrap(), 0);
        assert!(client.get_keys(experience, 0, 10).await.unwrap().is_empty());
    }

    /// Ferroan refuses `Pooling` and `Maximum Pool Size`; the C# oracle keeps
    /// them, as
    /// `crates/ferroan-services/tests/experience_service.rs` applies the same
    /// rule.
    fn without_pooling(ado: &str) -> String {
        ado.split(';')
            .filter(|part| {
                let key = part
                    .split_once('=')
                    .map(|(name, _)| name)
                    .unwrap_or(part)
                    .trim()
                    .to_ascii_lowercase()
                    .replace(' ', "");
                key != "pooling" && key != "maximumpoolsize" && !part.trim().is_empty()
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    #[test]
    fn the_remote_key_is_plural_and_the_local_key_singular() {
        // Grid.ini 29 and GridHypergrid.ini 35 name the remote connector
        // under the plural key; Standalone.ini 26 names the local one under
        // the singular. Each key alone selects its connector; a name neither
        // connector answers leaves it off.
        let both = Config::parse(
            "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\nExperienceService = LocalExperienceServicesConnector\n[ExperienceService]\nExperienceServerURI = http://127.0.0.1:9\n",
        )
        .unwrap();
        assert!(matches!(
            ExperienceClient::select(&both).unwrap(),
            Selection::Remote(_)
        ));
        let wrong =
            Config::parse("[Modules]\nExperienceServices = LocalExperienceServicesConnector\n")
                .unwrap();
        assert!(matches!(
            ExperienceClient::select(&wrong).unwrap(),
            Selection::Off
        ));
        let none = Config::parse("[Modules]\nSearchModule = BasicSearchModule\n").unwrap();
        assert!(matches!(
            ExperienceClient::select(&none).unwrap(),
            Selection::Off
        ));
    }

    #[test]
    fn a_selected_remote_connector_needs_its_section_and_uri() {
        // ExperienceServicesConnector.Initialise 32–51 throws on both.
        let missing =
            Config::parse("[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n")
                .unwrap();
        assert!(ExperienceClient::select(&missing).is_err());
        let empty = Config::parse(
            "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n[ExperienceService]\nExperienceServerURI =\n",
        )
        .unwrap();
        assert!(ExperienceClient::select(&empty).is_err());
        let bad = remote_config("not a uri");
        assert!(ExperienceClient::select(&bad).is_err());
    }

    #[test]
    fn the_endpoint_appends_without_trimming_the_uri() {
        // 49 appends without the string constructor's TrimEnd('/'), and the
        // region loads through Initialise.
        let plain = remote_config("http://127.0.0.1:9");
        let Selection::Remote(remote) = ExperienceClient::select(&plain).unwrap() else {
            panic!("remote");
        };
        assert_eq!(remote.endpoint, "http://127.0.0.1:9/experience");
        let slashed = remote_config("http://127.0.0.1:9/");
        let Selection::Remote(remote) = ExperienceClient::select(&slashed).unwrap() else {
            panic!("remote");
        };
        assert_eq!(remote.endpoint, "http://127.0.0.1:9//experience");
    }

    #[tokio::test]
    async fn the_local_connector_gates_and_refuses_what_the_pin_has_no_store_for() {
        // LocalExperienceServicesConnector.Initialise 38–61: a missing
        // section or an empty LocalServiceModule logs and stays off. The
        // load then refuses what the pin has no store for, and a service
        // that cannot load leaves the connector off (open logs and returns
        // an unregistered client), as Initialise returns without enabling.
        let local = Config::parse(
            "[Modules]\nExperienceService = LocalExperienceServicesConnector\n[ExperienceService]\nLocalServiceModule = OpenSim.Services.ExperienceService.dll:ExperienceService\n",
        )
        .unwrap();
        assert!(matches!(
            ExperienceClient::select(&local).unwrap(),
            Selection::Local
        ));
        // No StorageProvider: ExperienceServiceBase 43 throws.
        let client = ExperienceClient::open(&local).await.unwrap();
        assert!(!client.enabled());

        let no_section =
            Config::parse("[Modules]\nExperienceService = LocalExperienceServicesConnector\n")
                .unwrap();
        assert!(matches!(
            ExperienceClient::select(&no_section).unwrap(),
            Selection::Off
        ));
        let no_module = Config::parse(
            "[Modules]\nExperienceService = LocalExperienceServicesConnector\n[ExperienceService]\nStorageProvider = OpenSim.Data.MySQL.dll:MySqlExperienceData\n",
        )
        .unwrap();
        assert!(matches!(
            ExperienceClient::select(&no_module).unwrap(),
            Selection::Off
        ));
        let foreign = Config::parse(
            "[Modules]\nExperienceService = LocalExperienceServicesConnector\n[ExperienceService]\nLocalServiceModule = OpenSim.Services.MuteListService.dll:MuteListService\n",
        )
        .unwrap();
        assert!(matches!(
            ExperienceClient::select(&foreign).unwrap(),
            Selection::Local
        ));
        let client = ExperienceClient::open(&foreign).await.unwrap();
        assert!(!client.enabled());

        // A SQLite provider is refused before any connection is attempted:
        // the pin has no SQLite Experience store.
        let sqlite = Config::parse(
            "[Modules]\nExperienceService = LocalExperienceServicesConnector\n[ExperienceService]\nLocalServiceModule = ExperienceService\nStorageProvider = OpenSim.Data.SQLite.dll:SQLiteExperienceData\nConnectionString = Data Source=x.db\n",
        )
        .unwrap();
        assert!(matches!(
            ExperienceClient::select(&sqlite).unwrap(),
            Selection::Local
        ));
        let client = ExperienceClient::open(&sqlite).await.unwrap();
        assert!(!client.enabled());
    }

    #[tokio::test]
    async fn an_off_connector_answers_disabled() {
        let client = ExperienceClient::open(&Config::parse("[Modules]\n").unwrap())
            .await
            .unwrap();
        assert!(!client.enabled());
        let agent = Uuid::from_u128(1);
        assert!(matches!(
            client.fetch_experience_permissions(agent).await,
            Err(ExperienceClientError::Disabled)
        ));
        assert!(matches!(
            client.get_experiences_for_groups(&[]).await,
            Err(ExperienceClientError::Disabled)
        ));
    }

    // ---- the startup open ----

    /// A full region config from a minimal server ini. The experience keys
    /// are set on `config.server` directly: a connection string carries `;`,
    /// which Nini reads as a comment.
    fn startup_config() -> RegionConfig {
        let server = Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        // The literal's continuations are what make this ini well formed: a `\`
        // at the end of a line eats the newline and the next line's indentation
        // with it, so a `\n` missing before one glues the section below onto the
        // value above instead of opening it, and `bind_ip_address` would read
        // `127.0.0.2[GridService]`. Both halves are asserted here rather than
        // left to whatever error a caller happens to expect, so the glue cannot
        // return unnoticed in any of the four startup tests.
        assert_eq!(
            server.get("Network", "bind_ip_address"),
            Some("127.0.0.2"),
            "the ini's continuation glued the next section onto bind_ip_address"
        );
        assert_eq!(
            server.get("GridService", "GridServerURI"),
            Some("http://127.0.0.1:8003"),
            "the ini's continuation did not open the GridService section"
        );
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        RegionConfig::from_configs(&server, &regions).unwrap()
    }

    /// The gate keys of the local connector, as `Standalone.ini` 26 and
    /// 134–135 set them, with `connection` the store's string.
    fn set_local_gate(config: &mut RegionConfig, connection: &str) {
        config.server.set(
            "Modules",
            "ExperienceService",
            "LocalExperienceServicesConnector",
        );
        config.server.set(
            "ExperienceService",
            "LocalServiceModule",
            "OpenSim.Services.ExperienceService.dll:ExperienceService",
        );
        config.server.set(
            "ExperienceService",
            "StorageProvider",
            "OpenSim.Data.MySQL.dll:MySqlExperienceData",
        );
        config
            .server
            .set("ExperienceService", "ConnectionString", connection);
    }

    #[tokio::test]
    async fn the_startup_open_holds_the_grid_regions_remote_connector() {
        // Grid.ini 29's gate with a usable section: startup opens the remote
        // connector and the config holds it, enabled, for the caps module
        // Q643 ports. With no gate the held client is the off one, answering
        // every read Disabled, as the pin answers while no module has
        // registered the interface.
        let mut config = startup_config();
        config.server.set(
            "Modules",
            "ExperienceServices",
            "RemoteExperienceServicesConnector",
        );
        config.server.set(
            "ExperienceService",
            "ExperienceServerURI",
            "http://127.0.0.1:9",
        );
        config.resolve_experience().await.unwrap();
        assert!(config.experience.enabled());
        let mut plain = startup_config();
        plain.resolve_experience().await.unwrap();
        assert!(!plain.experience.enabled());
        let agent = Uuid::from_u128(1);
        assert!(matches!(
            plain.experience.fetch_experience_permissions(agent).await,
            Err(ExperienceClientError::Disabled)
        ));
    }

    #[tokio::test]
    async fn the_startup_open_stops_a_grid_region_whose_remote_connector_cannot_name_its_service() {
        // ExperienceServicesConnector.Initialise 32–51 throws on both, and
        // the loader calls Initialise outside its catch, so startup stops
        // naming the section and key.
        let mut missing = startup_config();
        missing.server.set(
            "Modules",
            "ExperienceServices",
            "RemoteExperienceServicesConnector",
        );
        let error = missing.resolve_experience().await.unwrap_err().to_string();
        assert!(
            error.contains("[ExperienceService] ExperienceServerURI"),
            "{error}"
        );
        let mut empty = startup_config();
        empty.server.set(
            "Modules",
            "ExperienceServices",
            "RemoteExperienceServicesConnector",
        );
        empty
            .server
            .set("ExperienceService", "ExperienceServerURI", "");
        let error = empty.resolve_experience().await.unwrap_err().to_string();
        assert!(
            error.contains("[ExperienceService] ExperienceServerURI"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn the_startup_open_starts_a_standalone_region_whose_mysql_store_is_absent() {
        // Standalone.ini 26 and 134–135: the local gate with the in-process
        // service's MySQL store. Startup attempts MySQL and answers its
        // absence by logging and staying off, as the pin's Initialise returns
        // without enabling — the region starts. The pin has no SQLite
        // Experience store either: that refusal happens before any
        // connection, and the region starts the same way.
        let mut absent = startup_config();
        set_local_gate(
            &mut absent,
            "Data Source=127.0.0.1;Port=1;Database=ferroan;User ID=ferroan;Password=unused",
        );
        absent.resolve_experience().await.unwrap();
        assert!(!absent.experience.enabled());
        let mut sqlite = startup_config();
        set_local_gate(&mut sqlite, "Data Source=x.db");
        sqlite.server.set(
            "ExperienceService",
            "StorageProvider",
            "OpenSim.Data.SQLite.dll:SQLiteExperienceData",
        );
        sqlite.resolve_experience().await.unwrap();
        assert!(!sqlite.experience.enabled());
    }

    #[tokio::test]
    async fn the_startup_open_enables_a_standalone_regions_local_connector_over_mysql() {
        // The requirement's positive arm, with the round trip's env gate: a
        // standalone config whose MySQL store answers loads the in-process
        // service at startup, and the held client reads through it. Skips,
        // saying so, when `FERROAN_EXPERIENCE_ADO_MYSQL` is unset.
        let Ok(ado) = std::env::var("FERROAN_EXPERIENCE_ADO_MYSQL") else {
            eprintln!("FERROAN_EXPERIENCE_ADO_MYSQL unset; startup open skipped");
            return;
        };
        let mut config = startup_config();
        set_local_gate(&mut config, &without_pooling(&ado));
        config.resolve_experience().await.unwrap();
        assert!(
            config.experience.enabled(),
            "the local service did not load"
        );
        // A read through the held client reaches the store: an unknown agent
        // owns no experience, so the answer is the empty list, not an error.
        let agent = Uuid::new_v4();
        assert!(
            config
                .experience
                .get_agent_experiences(agent)
                .await
                .unwrap()
                .is_empty(),
            "the held client did not answer the empty list from the store"
        );
    }

    #[test]
    fn the_permission_scan_skips_a_bad_id_and_stops_at_the_first_gap() {
        // 73–93: the loop ends at the first index missing either key, and
        // an id that does not parse skips its pair while the scan continues.
        let reply = parse(
            "<?xml version=\"1.0\"?><ServerResponse><uuid_0>66666666-6666-4666-8666-666666666666</uuid_0><perm_0>True</perm_0><uuid_1>nope</uuid_1><perm_1>False</perm_1><uuid_2>77777777-7777-4777-8777-777777777777</uuid_2><perm_2>False</perm_2><uuid_3>88888888-8888-4888-8888-888888888888</uuid_3></ServerResponse>",
        );
        // No perm_3: the scan ends at index 3 even though uuid_3 is there.
        assert_eq!(
            scan_permissions(&reply).unwrap(),
            vec![
                (
                    Uuid::parse_str("66666666-6666-4666-8666-666666666666").unwrap(),
                    true
                ),
                (
                    Uuid::parse_str("77777777-7777-4777-8777-777777777777").unwrap(),
                    false
                ),
            ]
        );
    }

    #[test]
    fn a_bad_bool_or_a_repeated_id_is_the_throw() {
        let reply = parse(
            "<?xml version=\"1.0\"?><ServerResponse><uuid_0>66666666-6666-4666-8666-666666666666</uuid_0><perm_0>yes</perm_0></ServerResponse>",
        );
        assert!(scan_permissions(&reply).is_err());
        let repeated = parse(
            "<?xml version=\"1.0\"?><ServerResponse><uuid_0>66666666-6666-4666-8666-666666666666</uuid_0><perm_0>True</perm_0><uuid_1>66666666-6666-4666-8666-666666666666</uuid_1><perm_1>False</perm_1></ServerResponse>",
        );
        assert!(scan_permissions(&repeated).is_err());
    }

    /// `fixtures/experience/whitespace.json`: the character sets
    /// [`dotnet_bool`] rests on, recorded by `cargo xtask experience
    /// reply-generate` from the runtime the pinned connector runs on and
    /// checked by `reply-verify`. A hand transcription of a probe under the
    /// ignored `.scratch` cannot be re-questioned, and that probe's first run
    /// was wrong — a `(char)code` cast truncating to the low sixteen bits, so
    /// every code point above U+FFFF tested its BMP half and `0x100009` came
    /// back as a tab — so the record is regenerated instead, and the equality
    /// between the two languages' sets is asserted against it below rather than
    /// assumed from it.
    fn whitespace_fixture() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/experience/whitespace.json"
        );
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        assert_eq!(fixture["mode"], json!("experience-whitespace"));
        fixture
    }

    /// Every code point Rust's `char::is_whitespace` answers true for, over both
    /// planes and in the order and with the skips the recorded enumeration made:
    /// the surrogates are not characters and cannot be tested. The supplementary
    /// count is separate because a supplementary `White_Space` character would
    /// reach `char.IsWhiteSpace` as a surrogate pair and neither surrogate
    /// trims, so the basic-plane enumeration loses nothing.
    fn rust_whitespace() -> (Vec<String>, u32) {
        let mut basic: Vec<String> = Vec::new();
        let mut supplementary = 0u32;
        let mut code = 0u32;
        while code <= 0x10FFFF {
            if let Some(character) = char::from_u32(code)
                && character.is_whitespace()
            {
                if code <= 0xFFFF {
                    basic.push(format!("{code:04x}"));
                } else {
                    supplementary += 1;
                }
            }
            code += 1;
        }
        (basic, supplementary)
    }

    /// One recorded row's code point as a character.
    fn recorded_char(entry: &Value) -> char {
        let code = entry["code"].as_str().expect("a recorded code point");
        let number = u32::from_str_radix(code, 16).expect("a hex code point");
        char::from_u32(number).unwrap_or_else(|| panic!("U+{code} is not a character"))
    }

    /// The recorded set, the recorded outsiders and the recorded rows, each read
    /// once so the three lists can be tied together.
    fn recorded_codes(fixture: &Value, key: &str) -> Vec<String> {
        fixture[key]
            .as_array()
            .unwrap_or_else(|| panic!("the recorded {key}"))
            .iter()
            .map(|code| code.as_str().expect("a code point").to_string())
            .collect()
    }

    /// The trim set in both directions, and the two languages' equality against
    /// the record. The two directions are different bugs: a rule that stopped
    /// trimming reddens the first loop, and one that trimmed U+001C at either
    /// end — the fix the first-pass review suggested, and the only way to make a
    /// U+001C-padded permission parse — reddens the second. Neither is derived
    /// from the other's expectation, so a mutant that widens or narrows the set
    /// cannot pass one by satisfying the other. The equality asserted first is
    /// checked by enumerating Rust's own set against the record, not by reading
    /// a transcription of it.
    #[test]
    fn dotnet_bool_trims_exactly_the_set_the_probe_measured() {
        let fixture = whitespace_fixture();
        let recorded = recorded_codes(&fixture, "whitespace");
        let disputed = recorded_codes(&fixture, "disputed");
        let measured: Vec<String> = fixture["measured"]
            .as_array()
            .expect("the measured rows")
            .iter()
            .map(|entry| entry["code"].as_str().expect("a code point").to_string())
            .collect();
        assert_eq!(
            fixture["whitespace_count"].as_u64(),
            Some(recorded.len() as u64),
            "the recorded count and the recorded set disagree"
        );
        assert!(!recorded.is_empty(), "the recorded set is empty");
        assert_eq!(
            measured.len(),
            recorded.len() + disputed.len(),
            "the measured rows are neither the set plus the outsiders"
        );

        let (rust_basic, rust_supplementary) = rust_whitespace();
        assert_eq!(
            rust_basic, recorded,
            "Rust's whitespace set over the basic plane is not the recorded one"
        );
        assert_eq!(
            fixture["enumeration"]["supplementary_space_separators"].as_u64(),
            Some(u64::from(rust_supplementary)),
            "the supplementary bound moved"
        );

        for code in &recorded {
            let number = u32::from_str_radix(code, 16).expect("a hex code point");
            let pad = char::from_u32(number).expect("a basic-plane code point");
            assert_eq!(
                dotnet_bool(&format!("{pad}True")),
                Some(true),
                "U+{code} leading is in the recorded trim set and the runtime trims it"
            );
            assert_eq!(
                dotnet_bool(&format!("True{pad}")),
                Some(true),
                "U+{code} trailing is in the recorded trim set and the runtime trims it"
            );
            assert_eq!(
                dotnet_bool(&format!("False{pad}")),
                Some(false),
                "U+{code} trailing False is in the recorded trim set and the runtime trims it"
            );
        }

        // Every recorded outsider the runtime throws on, this refuses too. The
        // one outsider it does not throw on is the divergence the next test
        // carries, and the assert in the else arm is what keeps that to one.
        let mut diverged = 0usize;
        for entry in fixture["measured"].as_array().expect("the measured rows") {
            let code = entry["code"].as_str().expect("a code point").to_string();
            if recorded.contains(&code) {
                continue;
            }
            assert!(
                disputed.contains(&code),
                "U+{code} is a measured row that is neither the set nor a recorded outsider"
            );
            assert_eq!(
                entry["is_whitespace"].as_bool(),
                Some(false),
                "U+{code} is recorded outside the whitespace set and marked as whitespace"
            );
            if entry["lead"].as_str().expect("an answer") == "THREW FormatException" {
                let pad = recorded_char(entry);
                assert_eq!(
                    dotnet_bool(&format!("{pad}True")),
                    None,
                    "U+{code} leading is outside the set and the runtime throws"
                );
                assert_eq!(
                    dotnet_bool(&format!("True{pad}")),
                    None,
                    "U+{code} trailing is outside the set and the runtime throws"
                );
            } else {
                diverged += 1;
                assert_eq!(
                    code, "0000",
                    "U+{code} is an outsider the runtime neither throws on nor trims"
                );
            }
        }
        assert_eq!(
            diverged, 1,
            "the record no longer carries exactly one divergence"
        );
    }

    /// U+0000, the one character the two rules disagree on, read from the record
    /// rather than asserted from memory: the runtime's `bool.Parse` ignores a
    /// leading or trailing NUL and answers `true`, while its `char.IsWhiteSpace`
    /// calls NUL False and its `Trim` keeps it, so Rust's `trim` leaves it and
    /// [`dotnet_bool`] answers `None`. The test records the disagreement rather
    /// than hiding it, and then proves it cannot arrive: the pin's reader throws
    /// `XmlException` on a document carrying U+0000, as on U+000B, U+000C and
    /// U+001C–U+001F, which XML 1.0 2.2's `Char` production forbids, and
    /// `ParseXmlResponse`'s catch answers `[]`. Our reader refuses the same
    /// characters through `is_xml_char` and answers the same empty map, which is
    /// the second half of the proof and is asserted here rather than left to
    /// another crate's tests.
    #[test]
    fn dotnet_bool_does_not_trim_a_nul_the_pin_ignores() {
        let fixture = whitespace_fixture();
        let row = fixture["measured"]
            .as_array()
            .expect("the measured rows")
            .iter()
            .find(|entry| entry["code"].as_str() == Some("0000"))
            .expect("the recorded NUL row");
        // What the record says the runtime does: the parse ignores the NUL, the
        // predicate calls it not whitespace, the trim keeps it, and the ordinal
        // compare the parse documents fails on the trimmed text.
        assert_eq!(row["is_whitespace"].as_bool(), Some(false));
        assert_eq!(row["lead"].as_str(), Some("true"));
        assert_eq!(row["trail"].as_str(), Some("true"));
        assert_eq!(row["both"].as_str(), Some("true"));
        assert_eq!(row["trim_compare"].as_str(), Some("False"));
        let kept = row["trim"].as_str().expect("what the trim keeps");
        assert_eq!(
            kept.split(' ').next(),
            Some("0000"),
            "the record says the trim keeps the NUL and what it keeps does not start with it"
        );

        // What this answers, and why neither side can meet a reply.
        let nul = char::from_u32(0).expect("a code point");
        assert_eq!(dotnet_bool(&format!("{nul}True")), None);
        assert_eq!(dotnet_bool(&format!("True{nul}")), None);
        assert_eq!(dotnet_bool(&format!("{nul}{nul}False{nul}")), None);
        let document = format!(
            "<?xml version=\"1.0\"?><ServerResponse><uuid_0>66666666-6666-4666-8666-666666666666</uuid_0><perm_0>{nul}True{nul}</perm_0></ServerResponse>"
        );
        assert!(document.contains(nul), "the document carries the NUL");
        let parsed = ferroan_http::parse_xml_response(&document)
            .expect("an unreadable document is the empty map, not an error");
        assert!(
            parsed.is_empty(),
            "the NUL-padded reply read as a map with entries"
        );
        // And the scan reads that empty map as no permission, as the pin's
        // `[]` does: the capture's `permissions control bool` case records the
        // same answer for U+001C, which the same production forbids.
        assert!(
            scan_permissions(&parsed)
                .expect("an empty reply scans")
                .is_empty()
        );
    }
    #[test]
    fn the_id_reads_throw_on_a_failure_document() {
        // The service's Failure document (the service capture's `empty body`
        // step, byte for byte) is not an id list: UUID.Parse throws on it,
        // so the read answers the error and not an empty list.
        let failure = parse(
            "<?xml version=\"1.0\"?>\n<ServerResponse>\n  <result>Failure</result>\n</ServerResponse>",
        );
        assert!(id_list(&failure).is_err());
        // The empty document the service answers for an empty result is
        // empty: the capture's `agent none` step.
        let empty = parse("<?xml version=\"1.0\"?><ServerResponse />");
        assert_eq!(id_list(&empty).unwrap(), Vec::<Uuid>::new());
        // And the `result` string of an infos reply is not a dictionary:
        // the capture's `infos missing` step answers no infos.
        let null =
            parse("<?xml version=\"1.0\"?><ServerResponse><result>null</result></ServerResponse>");
        assert!(dict_infos(&null).unwrap().is_empty());
    }

    /// `doSimplePost`'s three arms that answer `false` without a `result`
    /// text to read (161–179): a reply document naming no `result` field
    /// (168–169), an empty reply (171–172 — the empty document the HTTP
    /// client hands back collapses into the same arm, as `update_info`'s
    /// note says), and a call that throws (174–177: the pin's `MakeRequest`
    /// throws on a final non-2xx status and the `catch` folds it). The
    /// shipped service always carries `result` — the capture's write cases
    /// answer `Success` and `Failure` — so these three arms take hand-made
    /// replies, the way the scan-quirk tests take hand-made documents.
    #[tokio::test]
    async fn the_write_folds_a_missing_result_an_empty_body_and_a_failed_call_into_false() {
        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        let agent = Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap();
        let experience = Uuid::parse_str("66666666-6666-4666-8666-666666666666").unwrap();
        // A document that parses but names no result.
        stub.set_reply(b"<?xml version=\"1.0\"?><ServerResponse />");
        assert!(
            matches!(
                client
                    .update_experience_permissions(agent, experience, ExperiencePermission::Allowed)
                    .await,
                Ok(false)
            ),
            "a reply with no result field is false"
        );
        // An empty body: the pin's empty-reply arm and the empty document
        // the client hands back are the same false.
        stub.set_reply(b"");
        assert!(
            matches!(
                client
                    .update_experience_permissions(agent, experience, ExperiencePermission::Allowed)
                    .await,
                Ok(false)
            ),
            "an empty reply is false"
        );
        // A final non-2xx status: the throw the pin's `catch` folds.
        stub.set_status(500);
        assert!(
            matches!(
                client
                    .update_experience_permissions(agent, experience, ExperiencePermission::Allowed)
                    .await,
                Ok(false)
            ),
            "a failed call is false, not an error"
        );
        task.abort();
    }

    /// 222–231: the info write's null arm — an empty reply is the null, and
    /// because the HTTP client hands back the parsed map rather than the raw
    /// bytes, a document that parses to nothing collapses into the same arm,
    /// as the method's doc records. The pinned service sends neither form for
    /// this method, so the arm takes hand-made replies the way the fold
    /// test's do; without it an empty reply would read the default info the
    /// `ExperienceInfo` constructor gives a map with no fields, not the null.
    #[tokio::test]
    async fn the_info_write_answers_the_null_on_an_empty_reply() {
        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        let info = ExperienceInfo {
            public_id: Uuid::parse_str("66666666-6666-4666-8666-666666666666").unwrap(),
            owner_id: Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
            group_id: Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap(),
            name: "A fixture".to_owned(),
            description: "A fixture".to_owned(),
            logo: Uuid::nil(),
            marketplace: String::new(),
            slurl: "secondlife://grid/region".to_owned(),
            properties: 4,
            maturity: 13,
        };
        // An empty body: the pin's empty-reply null (230).
        stub.set_reply(b"");
        assert_eq!(
            client.update_experience_info(&info).await.unwrap(),
            None,
            "an empty reply is the null"
        );
        // A document that parses to nothing: the collapse the doc names.
        stub.set_reply(b"<?xml version=\"1.0\"?><ServerResponse />");
        assert_eq!(
            client.update_experience_info(&info).await.unwrap(),
            None,
            "a document that parses to nothing is the same null"
        );
        task.abort();
    }

    /// The `ferroan_limit_hits_total` count for one limit id under the refuse
    /// action, read from the registry [`ferroan_diag::refuse`] writes into and
    /// [`ferroan_diag::metrics`] renders. Zero when the registry carries no
    /// such row, which is its state before any call has crossed that bound.
    ///
    /// A caller compares two reads rather than asserting one value: the
    /// registry is process-wide and every test in the binary shares it, so a
    /// delta is the claim that survives a concurrent refusal, while an exact
    /// count is not.
    fn limit_refusals(limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
        for line in ferroan_diag::metrics().lines() {
            if let Some(count) = line.strip_prefix(&prefix) {
                return count
                    .trim()
                    .parse()
                    .unwrap_or_else(|error| panic!("the {limit} counter did not parse: {error}"));
            }
        }
        0
    }

    /// The documented reply bound as an independent value: the 1 MiB the
    /// `http.response-bytes` row of docs/LIMITS.md describes for this
    /// connector's replies. The test below sizes the
    /// offending reply and expects the reported limit from this constant and
    /// not from `MAX_EXPERIENCE_REPLY` on purpose: when both sides derive
    /// from the constant, moving the constant moves them together and the
    /// test stays green, pinning only that the connector's cap binds and not
    /// the documented value. The constant-move mutants (the driver's `m14`
    /// and `m15`) are the runs that prove the difference.
    const DOCUMENTED_REPLY_CAP: usize = 1024 * 1024;

    /// The connector's one outside-input bound, the reply byte cap it hands
    /// the HTTP client, and the limit id its refusal reports under. The doc on
    /// [`ExperienceClientError::Http`] promises the report happens inside the
    /// client before the connector sees the reply, and no other test in the
    /// item answers a reply past the cap, so without this one neither the
    /// bound nor `http.response-bytes` is pinned by a committed run.
    ///
    /// The body is not XML on purpose. The refusal is on the byte count, which
    /// the client takes while it reads and before it parses, so a well-formed
    /// oversized document would leave open which of the two refused it.
    #[tokio::test]
    async fn the_reply_bound_refuses_an_oversized_reply_under_its_limit_id() {
        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        let agent = Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap();

        let before = limit_refusals("http.response-bytes");
        stub.set_reply(&vec![b'x'; DOCUMENTED_REPLY_CAP + 1]);
        let outcome = client.get_agent_experiences(agent).await;
        let after = limit_refusals("http.response-bytes");

        match outcome {
            Err(ExperienceClientError::Http(HttpError::Limit { what, limit, got })) => {
                assert_eq!(what, "reply", "the refusal names what crossed the cap");
                assert_eq!(
                    limit, DOCUMENTED_REPLY_CAP,
                    "the cap that bound the read is the connector's documented \
                     1 MiB, not a moved constant nor the client's 50,000,000 default"
                );
                assert!(
                    got > limit,
                    "the observed size is past the cap: {got} against {limit}"
                );
            }
            other => panic!("an oversized reply is refused, not answered: {other:?}"),
        }
        assert!(
            after > before,
            "the refusal reported itself under http.response-bytes: {before} before, \
             {after} after"
        );
        task.abort();
    }

    /// The local-versus-remote difference both [`ExperienceClientError::Store`]'s
    /// doc and the crate README state: C#'s local connector lets the store's
    /// throw reach the caller, while the served service answers `Failure` over
    /// HTTP and the remote connector folds that into `false`. The remote fold
    /// is pinned by the write test above; nothing drove the local arm, so a
    /// local read answering `Ok` over a failed store, or a remote arm answering
    /// an error where the pin answers `false`, would have passed.
    ///
    /// The refusing store needs no MySQL server. The pin's Experience data
    /// plugin is MySQL only and [`ExperienceStore`]'s backend check answers
    /// `StoreError::Value("the Experience store is MySQL only")` for any other
    /// pool, so every call refuses before any SQL runs — the seam
    /// `crates/ferroan-services/tests/grid_estates_fuzz.rs` uses for its
    /// Experience handler, and the reason this test is not env-gated the way
    /// the round trip is.
    #[tokio::test]
    async fn the_local_connector_lets_a_store_failure_through_where_the_remote_folds_it() {
        let dir = ferroan_testkit::TempDir::new("ferroan-q641-refusing-store");
        let path = dir.path().join("refusing.db");
        // A zero-byte file is an empty SQLite database. The store never
        // reaches it: the refusal is on the backend, before any SQL.
        std::fs::write(&path, []).unwrap();
        let pool = ferroan_db::Pool::connect(
            ferroan_db::Backend::Sqlite,
            &format!("Data Source={};Version=3", path.display()),
        )
        .await
        .unwrap();
        // The rule for a pool handed to a store: the closer is taken before
        // the store takes the pool, and the pool is closed through it at the
        // end — dropping the pool is not enough, the file can stay open after
        // the drop (docs/TESTING.md), and this pool's connect is eager, so
        // the SQLite file is open from here until the close.
        let closer = pool.closer();
        let client = ExperienceClient {
            source: Some(Source::Local(Local {
                service: Arc::new(ExperienceService::new(ExperienceStore::new(pool))),
            })),
            cache: Arc::new(PermissionCache::default()),
        };
        assert!(
            client.enabled(),
            "a local connector over a loaded service is enabled, as the pin's is"
        );

        let agent = Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap();
        let experience = Uuid::parse_str("66666666-6666-4666-8666-666666666666").unwrap();

        // The local read: the store's failure is the answer.
        match client.fetch_experience_permissions(agent).await {
            Err(ExperienceClientError::Store(error)) => assert!(
                error.to_string().contains("MySQL only"),
                "what refused is the store's own rule, not a transport: {error}"
            ),
            other => panic!("a local store failure is the error, not an answer: {other:?}"),
        }
        // The local write, the arm the README's sentence names.
        assert!(
            matches!(
                client
                    .update_experience_permissions(agent, experience, ExperiencePermission::Allowed)
                    .await,
                Err(ExperienceClientError::Store(_))
            ),
            "a local write lets its store failure through"
        );

        // The equivalent remote call folds the service's own failure document
        // into `false` instead of answering an error.
        let (stub, port, task) = Stub::spawn().await;
        stub.set_reply(
            b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <result>Failure</result>\n</ServerResponse>",
        );
        let remote = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        assert!(
            matches!(
                remote
                    .update_experience_permissions(agent, experience, ExperiencePermission::Allowed)
                    .await,
                Ok(false)
            ),
            "the remote connector folds the same failure into false"
        );
        task.abort();
        // Close the pool before the folder goes: a file still open makes the
        // guard's removal warn on stderr instead of failing, which a passing
        // test's captured output hides and the folder leaks. The assert turns
        // a leftover into the failure, with its path.
        closer.close().await;
        dir.assert_removed();
    }

    // ---- the permission cache (Q644) ----

    fn perm_agent(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// A service reply in the shape `FetchExperiencePermissions`'s scan reads:
    /// `uuid_<i>` and `perm_<i>` pairs under a `ServerResponse`.
    fn permission_rows_doc(pairs: &[(Uuid, bool)]) -> String {
        let mut rows = String::from("<?xml version=\"1.0\"?>\n<ServerResponse>\n");
        for (index, (id, allow)) in pairs.iter().enumerate() {
            rows.push_str(&format!(
                "  <uuid_{index}>{id}</uuid_{index}>\n  <perm_{index}>{allow}</perm_{index}>\n"
            ));
        }
        rows.push_str("</ServerResponse>");
        rows
    }

    /// The insertion order the pin's `Dictionary<UUID, bool>` enumeration
    /// gives while no entry is removed: a fresh row goes last and a replaced
    /// row keeps its place (the indexer set at 375), so both list reads
    /// (406-438) enumerate in that order. A cache that popped and re-pushed a
    /// replaced row would enumerate it last and go red on the blocked list.
    /// The `set_agent` at the end is `OnNewClient` 113-116's assignment: the
    /// entry is replaced wholesale, not merged.
    #[test]
    fn the_cache_keeps_entry_order_and_replaces_a_row_in_place() {
        let cache = PermissionCache::default();
        let agent = perm_agent(9);
        let (first, second, third) = (perm_agent(1), perm_agent(2), perm_agent(3));
        cache.set_agent(agent, vec![(first, true), (second, false)]);
        cache.set(agent, third, true);
        assert_eq!(cache.allowed(agent), vec![first, third]);
        assert_eq!(cache.blocked(agent), vec![second]);
        cache.set(agent, first, false);
        assert_eq!(cache.allowed(agent), vec![third]);
        assert_eq!(cache.blocked(agent), vec![first, second]);
        cache.set_agent(agent, vec![(third, true)]);
        assert_eq!(cache.allowed(agent), vec![third]);
        assert_eq!(cache.blocked(agent), Vec::<Uuid>::new());
    }

    /// 355-365: `Allowed` and `Blocked` from the cache, and `None` for both an
    /// experience the entry does not hold and an agent the cache never saw.
    /// The never-seen answer is the one the pin itself gives for an agent
    /// absent from `m_ExperiencePermissions`, and it is what a cold cache
    /// answers for every read.
    #[test]
    fn permission_answers_allowed_blocked_and_the_two_nones() {
        let cache = PermissionCache::default();
        let (agent, seen, unseen, other) =
            (perm_agent(9), perm_agent(1), perm_agent(2), perm_agent(3));
        cache.set_agent(agent, vec![(seen, true)]);
        assert_eq!(cache.permission(agent, seen), ExperiencePermission::Allowed);
        assert_eq!(cache.permission(agent, unseen), ExperiencePermission::None);
        assert_eq!(cache.permission(other, seen), ExperiencePermission::None);
        cache.set(agent, other, false);
        assert_eq!(
            cache.permission(agent, other),
            ExperiencePermission::Blocked
        );
    }

    /// `OnNewClient` 113-116 through the connector: a fill replaces the agent's
    /// entry with the service's reply, and a fill that fails leaves the cache
    /// exactly as it was — the pin's `EventManager` catches the delegate's
    /// throw and continues (EventManager.cs 1317-1331). A fill that ran after
    /// the first login would be the only writer here, so a lazy-fill
    /// implementation that read the service per call would fail the
    /// failed-fill case too.
    #[tokio::test]
    async fn the_fill_replaces_the_entry_and_a_failure_leaves_the_cache() {
        let (stub, port, task) = Stub::spawn().await;
        let client = ExperienceClient::open(&remote_config(&format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        let (agent, first, second, third) =
            (perm_agent(9), perm_agent(1), perm_agent(2), perm_agent(3));
        stub.set_reply(permission_rows_doc(&[(first, true), (second, false)]).as_bytes());
        client.fill_permissions(agent).await;
        assert_eq!(
            client.permission(agent, first),
            ExperiencePermission::Allowed
        );
        assert_eq!(
            client.permission(agent, second),
            ExperiencePermission::Blocked
        );
        // The failed fill: the service answers 500, the connector folds it
        // into an error, and the cache keeps what it held.
        stub.set_status(500);
        stub.set_reply(permission_rows_doc(&[(third, true)]).as_bytes());
        client.fill_permissions(agent).await;
        assert_eq!(
            client.permission(agent, first),
            ExperiencePermission::Allowed
        );
        assert_eq!(client.permission(agent, third), ExperiencePermission::None);
        // A successful re-fill replaces the entry wholesale: the rows the
        // first fill left are gone, and the third is in.
        stub.set_status(200);
        client.fill_permissions(agent).await;
        assert_eq!(client.permission(agent, first), ExperiencePermission::None);
        assert_eq!(
            client.permission(agent, third),
            ExperiencePermission::Allowed
        );
        let bodies = stub.take_bodies();
        assert_eq!(bodies.len(), 3, "one posted form per fill");
        for body in &bodies {
            assert!(
                body.contains("METHOD=getpermissions") && body.contains("agent_id"),
                "the fill posted the connector's getpermissions form, got {body}"
            );
        }
        task.abort();
    }

    fn limit_hits(limit: &str, action: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"{action}\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.trim().parse().ok())
            .unwrap_or(0)
    }

    fn permission_cache_drop_hits() -> u64 {
        limit_hits("region.experience-permission-cache", "drop")
    }

    fn rows_drop_hits() -> u64 {
        limit_hits("region.experience-permission-rows", "drop")
    }

    /// The bound `docs/limits/region.experience-permission-cache.md` records:
    /// 4096 agent entries, the soonest-connected evicted when the 4097th
    /// arrives, and the eviction reported through `drop_bound`'s counter on
    /// the admitting write's route. Both write paths admit through the same
    /// step, and the cold write (372-373) goes first here, so its line is the
    /// id's first report and the ring keeps the route the readout carries —
    /// `set-experience-permissions`, the point of passing the route with the
    /// admission at all. A fill past the cap evicts the same way; its report
    /// is the counter's in this test, the minute's second line for the id
    /// being the log throttle's. The evicted agent reads as an agent the
    /// cache never saw — the answers the pin itself gives for an agent absent
    /// from its dictionary (355-365, 406-438) — and a re-fill of an agent
    /// already held neither evicts nor reports.
    #[test]
    fn the_agent_cap_evicts_the_soonest_connected_and_reports() {
        let cache = PermissionCache::default();
        let (oldest, second, held, writer) = (
            perm_agent(0),
            perm_agent(1),
            perm_agent(2),
            perm_agent(5000),
        );
        let (row, next, spare, written) = (
            perm_agent(42),
            perm_agent(43),
            perm_agent(44),
            perm_agent(45),
        );
        let before = permission_cache_drop_hits();
        for agent in 0..MAX_CACHED_AGENTS as u128 {
            cache.set_agent(perm_agent(agent), vec![]);
        }
        cache.set(oldest, row, true);
        cache.set(second, next, true);
        cache.set(held, spare, true);
        assert_eq!(
            permission_cache_drop_hits(),
            before,
            "filling the cap is not a hit"
        );
        assert_eq!(cache.permission(oldest, row), ExperiencePermission::Allowed);
        // The cold write's admission: the soonest-connected entry goes, and
        // the eviction reports on the write's route — the id's first report,
        // so the ring keeps the line.
        cache.set(writer, written, true);
        assert_eq!(
            permission_cache_drop_hits(),
            before + 1,
            "the write's admission reports the bound once"
        );
        assert!(
            ferroan_diag::render().contains(
                "region.experience-permission-cache hard drop configured=4096 observed=4097 route=set-experience-permissions"
            ),
            "the write's eviction reports on the write route"
        );
        assert_eq!(
            cache.permission(oldest, row),
            ExperiencePermission::None,
            "the write's admission evicts the soonest-connected entry"
        );
        assert!(cache.allowed(oldest).is_empty());
        assert_eq!(
            cache.permission(held, spare),
            ExperiencePermission::Allowed,
            "the eviction leaves a held agent alone"
        );
        assert_eq!(
            cache.permission(writer, written),
            ExperiencePermission::Allowed
        );
        // The fill past the cap: the next soonest-connected entry goes and
        // the counter reports again — the minute's second line for the id is
        // the log throttle's, so this eviction's readout is the counter's.
        cache.set_agent(perm_agent(u128::MAX), vec![]);
        assert_eq!(
            permission_cache_drop_hits(),
            before + 2,
            "the fill's eviction reports the bound again"
        );
        assert_eq!(
            cache.permission(second, next),
            ExperiencePermission::None,
            "the fill's eviction takes the next soonest-connected entry"
        );
        // A re-fill of a held agent keeps its place and does not report.
        cache.set_agent(held, vec![]);
        cache.set(held, oldest, true);
        assert_eq!(
            cache.permission(held, oldest),
            ExperiencePermission::Allowed
        );
        assert_eq!(
            permission_cache_drop_hits(),
            before + 2,
            "a held agent neither evicts nor reports"
        );
    }

    /// The bound `docs/limits/region.experience-permission-rows.md` records:
    /// 4096 rows per agent entry, the pin's per-agent dictionary capping
    /// nothing. The fill past the bound goes first here, so its truncation
    /// line is the id's first report and the ring keeps the route the
    /// readout carries — `on-new-client`. A write past the bound is not
    /// stored — the service write's answer untouched — and reports on the
    /// write's route; its report is the counter's in this test, the minute's
    /// second line for the id being the log throttle's. A dropped row reads
    /// as one the entry does not hold (355-365, 406-438), and a re-write of a
    /// held row replaces it in place without reporting.
    #[test]
    fn the_row_bound_keeps_a_full_entry_from_growing() {
        let cache = PermissionCache::default();
        let agent = perm_agent(9);
        let rows: Vec<(Uuid, bool)> = (0..MAX_CACHED_ROWS_PER_AGENT as u128)
            .map(|i| (perm_agent(1000 + i), true))
            .collect();
        let first = rows[0].0;
        let (overflow, extra) = (perm_agent(500_000), perm_agent(500_001));
        let before = rows_drop_hits();
        // The fill past the bound: the entry keeps the reply's first rows in
        // the reply's order and the excess reports on the fill's route — the
        // id's first report, so the ring keeps the line.
        let mut over = rows.clone();
        over.push((extra, true));
        cache.set_agent(agent, over);
        assert_eq!(
            rows_drop_hits(),
            before + 1,
            "the truncated fill reports once"
        );
        assert!(
            ferroan_diag::render().contains(
                "region.experience-permission-rows hard drop configured=4096 observed=4097 route=on-new-client"
            ),
            "the fill's truncation reports on the fill route"
        );
        assert_eq!(cache.permission(agent, extra), ExperiencePermission::None);
        assert_eq!(cache.allowed(agent).len(), MAX_CACHED_ROWS_PER_AGENT);
        // A refill at the bound exactly is not a hit.
        cache.set_agent(agent, rows.clone());
        assert_eq!(
            rows_drop_hits(),
            before + 1,
            "a refill at the bound reports nothing"
        );
        // The write past the bound: not stored, reported on the write's
        // route — the minute's second line for the id is the log throttle's,
        // so this readout is the counter's.
        cache.set(agent, overflow, true);
        assert_eq!(rows_drop_hits(), before + 2, "the refused row reports");
        assert_eq!(
            cache.permission(agent, overflow),
            ExperiencePermission::None
        );
        assert_eq!(cache.allowed(agent).len(), MAX_CACHED_ROWS_PER_AGENT);
        // A re-write of a held row replaces it in place and does not report.
        cache.set(agent, first, false);
        assert_eq!(
            cache.permission(agent, first),
            ExperiencePermission::Blocked
        );
        assert_eq!(
            rows_drop_hits(),
            before + 2,
            "a held row neither grows nor reports"
        );
        // The wholesale replacement undoes the in-place flip.
        cache.set_agent(agent, rows);
        assert_eq!(
            cache.permission(agent, first),
            ExperiencePermission::Allowed
        );
        assert_eq!(
            rows_drop_hits(),
            before + 2,
            "a replacement at the bound reports nothing"
        );
    }
}

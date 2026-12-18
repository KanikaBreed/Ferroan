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
//   Source/OpenSim.Server.Handlers/Profiles/UserProfilesConnector.cs (60-106)
//   Source/OpenSim.Services.UserProfilesService/UserProfilesService.cs
//     (46-63, the constructor's account-plugin load)
//   Source/OpenSim.Services.UserProfilesService/UserProfilesServiceBase.cs
//     (50-84, the storage load; the store has no realm, so the `Realm` 77
//     reads is read and not passed, as Q34a recorded)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `POST /` for the profiles service: `UserProfilesConnector`'s Rust seat.
//!
//! The connector reads its section, refuses a section that is not there, loads
//! the service plugin, builds the handlers with a `ControlPlaneAccess` and
//! registers the eighteen names on the server (60-106). This is the same
//! assembly: [`ProfilesHttp::open`] reads `[UserProfilesService]` the way the
//! base class reads the storage settings (`[DatabaseService]` first, the
//! section's own values win), opens the store, the account service the section
//! names and the control-plane access, and registers the handlers through
//! [`JsonRpcProfileHandlers::into_registry`]. A section that is not enabled
//! registers nothing, as 71-75 returns before the plugin loads, and the empty
//! registry then answers every method `-32600`. That is the pin's answer and not
//! a stand-in for one: `POST /` is the server's route and not the connector's —
//! `BaseHttpServer.cs` 639-667 reaches `HandleJsonRpcRequests` for every request
//! whose path is `/` whatever the handler table holds, and 1479-1483 is the
//! no-handler arm — so the pin's server answers the same envelope with an empty
//! table. `fixtures/profiles/trust.json` records it twice, once before any
//! connector touches the server and once after the connector a disabled section
//! builds, byte-identically, and `a_disabled_section_registers_nothing` replays
//! the second against the route below. Mounting no route for a disabled section
//! would answer the 404 the pin's *other* content-type arm answers, which the
//! capture's two typed steps record, and would depart from the pin here.
//!
//! The route is the wire layer's `POST /`: the raw `Content-Type` compared
//! exactly, the body read to the wire layer's own bound — a body past it is
//! refused through `profiles.rpc-bytes` with the 500 the in-layer check
//! answers — and the caller's address and shard header placed for the
//! handlers, as `HandleJsonRpcRequests` places them.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::State,
    extract::connect_info::ConnectInfo,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool, PoolCloser};
use ferroan_http::control_plane::ControlPlaneAccess;

use crate::account::{AccountService, AccountStore, SystemClock};

use super::handlers::JsonRpcProfileHandlers;
use super::service::ProfilesService;
use super::store::ProfilesStore;
use super::wire::{
    JsonRpcRegistry, MAX_RPC_BODY_BYTES, WireReply, handle_post_root, refuse_oversize_body,
};

#[derive(Debug, thiserror::Error)]
pub enum ProfilesError {
    #[error("{0}")]
    Config(&'static str),
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Db(#[from] ferroan_db::DbError),
    #[error(transparent)]
    Store(#[from] super::store::StoreError),
    #[error(transparent)]
    Control(#[from] ferroan_http::control_plane::ControlPlaneError),
}

const SECTION: &str = "UserProfilesService";
const STORE: &str = "UserProfiles";

/// The connector and its handler table: the eighteen registrations when the
/// section is enabled, the empty registry when it is not.
pub struct ProfilesHttp {
    registry: JsonRpcRegistry,
    service: Option<Arc<ProfilesService>>,
    /// A handle for the account pool, taken when the open moved it into the
    /// service, so a test that removed the folder can close it first
    /// (docs/TESTING.md). `None` when the section named no account service or
    /// one this build degrades, as `open_accounts` documents.
    accounts_closer: Option<PoolCloser>,
}

impl ProfilesHttp {
    /// Open the connector from configuration, the way the pin's Robust loads
    /// the connector for a section that is listed or present.
    pub async fn open(config: &Config) -> Result<Self, ProfilesError> {
        // UserProfilesConnector.cs 67-69: no section is the pin's exception.
        if !config.section_names().any(|name| name == SECTION) {
            return Err(ProfilesError::Config(
                "No section UserProfilesService in config file",
            ));
        }
        // 71-75: not enabled, and nothing is loaded and nothing registered.
        // The return comes before the plugin load, so a disabled section is
        // the pin's silent disable even when its module name is one this build
        // would refuse.
        if !config_bool(config, SECTION, "Enabled", false)? {
            return Ok(Self {
                registry: JsonRpcRegistry::new(),
                service: None,
                accounts_closer: None,
            });
        }
        // 81-84: the plugin the section names. This build serves the pin's
        // `UserProfilesService` and nothing else, and refuses a name for another
        // plugin — which is a divergence, not the pin's behaviour: the pin's
        // `LoadPlugin` answers null for a name it cannot load or that does not
        // implement the interface, the connector stores that null and Robust
        // starts with eighteen names answering `-32604`. The entry that records
        // the difference is `D-Q34e-a-module-name-this-build-does-not-serve`.
        let module = nonempty(config, SECTION, "LocalServiceModule").ok_or(
            ProfilesError::Config("No LocalServiceModule in config file"),
        )?;
        if module != "UserProfilesService" && !module.ends_with(":UserProfilesService") {
            return Err(ProfilesError::Config(
                "only OpenSim.Services.UserProfilesService.dll:UserProfilesService is served",
            ));
        }
        // UserProfilesServiceBase.cs 63-78: `[DatabaseService]` first, the
        // section's own values win. The realm 77 reads has no seat: the store
        // has none (Q34a), and the pin passes only the connection string to
        // the plugin (80).
        let provider = nonempty(config, SECTION, "StorageProvider")
            .or_else(|| nonempty(config, "DatabaseService", "StorageProvider"))
            .ok_or(ProfilesError::Config("No StorageProvider configured"))?;
        let backend = backend(provider)?;
        let connection = nonempty(config, SECTION, "ConnectionString")
            .or_else(|| nonempty(config, "DatabaseService", "ConnectionString"))
            .ok_or(ProfilesError::Config("No ConnectionString configured"))?;
        let pool = Pool::open(backend, connection, &[STORE]).await?;
        let store = ProfilesStore::new(pool)?;
        // UserProfilesService.cs 46-63: the account plugin the section names,
        // loaded before any handler runs.
        let (accounts, accounts_closer) = open_accounts(config).await?;
        // UserProfilesConnector.cs 86: the handlers with the control-plane
        // access the connector builds from the same config.
        let access = ControlPlaneAccess::from_config(config)?;
        let service = Arc::new(ProfilesService::new(store, accounts));
        let registry =
            JsonRpcProfileHandlers::new(Arc::clone(&service), Arc::new(access)).into_registry();
        Ok(Self {
            registry,
            service: Some(service),
            accounts_closer,
        })
    }

    /// The service, for the replay's clock pin; `None` when the section is not
    /// enabled and nothing was opened.
    pub const fn service(&self) -> Option<&Arc<ProfilesService>> {
        self.service.as_ref()
    }

    /// A handle that closes the profiles pool after the service has moved into
    /// its router.
    pub fn closer(&self) -> Option<PoolCloser> {
        self.service
            .as_ref()
            .map(|service| service.store().closer())
    }

    /// A handle that closes the account pool, when the open opened one.
    pub fn accounts_closer(&self) -> Option<PoolCloser> {
        self.accounts_closer.clone()
    }

    pub fn into_router(self) -> Router {
        Router::new()
            .route("/", post(post_root))
            .with_state(Arc::new(self))
    }
}

/// `BaseHttpServer`'s `POST /` for one request: the content-type switch, the
/// body read to the wire layer's bound, and the caller's address and shard
/// header for the handlers.
async fn post_root(
    State(http): State<Arc<ProfilesHttp>>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Body,
) -> Response {
    // The raw header is compared exactly (BaseHttpServer.cs 661-666); a
    // missing or unreadable one is not the JSON-RPC type and is the 404.
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    // 1460: `request.Headers["X-SecondLife-Shard"] != null`.
    let shard = headers.contains_key("X-SecondLife-Shard");
    let bytes = match axum::body::to_bytes(body, MAX_RPC_BODY_BYTES).await {
        Ok(bytes) => bytes,
        // axum's own limit test, from its `to_bytes` documentation: the
        // error's source is `LengthLimitError` exactly when the read stopped
        // at the cap. Only that case is the bound being hit.
        Err(error) if read_hit_the_cap(&error) => {
            // The read stopped at the cap, so the body's length is unknown;
            // the refusal reports the first size past it, as the friends route
            // reports its query cap, and the 500 the in-layer check answers is
            // the answer.
            return wire_response(refuse_oversize_body(MAX_RPC_BODY_BYTES as u64 + 1));
        }
        // A transport error or an aborted client: the body never crossed the
        // bound, so no limit hit is reported and the readout stays true to
        // the bound it guards. The answer is the layer's own failure answer
        // for a request it could not read, the same 500 with no body the
        // refusal answers.
        Err(_) => return wire_response(WireReply::empty(500)),
    };
    let reply = handle_post_root(content_type, &bytes, peer.ip(), shard, &http.registry).await;
    wire_response(reply)
}

/// Whether a `to_bytes` error is the length limit being hit. axum's
/// documentation for `to_bytes` gives this test — the error's own source is
/// `http_body_util::LengthLimitError` when `Limited` stopped the read at the
/// cap — and every other source is a transport error or an aborted client,
/// which never crossed the bound and must not report a hit on it.
fn read_hit_the_cap(error: &axum::Error) -> bool {
    std::error::Error::source(error)
        .is_some_and(|source| source.is::<http_body_util::LengthLimitError>())
}

/// One wire reply as an HTTP response: the status, the pin's default content
/// type the capture records for every step, and the body bytes.
fn wire_response(reply: WireReply) -> Response {
    // The layer answers 200, 404 and 500; an unknown code would be a bug in
    // this crate, and the pin's own failure answer is the 500.
    let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (
        status,
        [(header::CONTENT_TYPE, reply.content_type)],
        reply.body,
    )
        .into_response()
}

/// `UserProfilesService.cs` 49-60: `[UserProfilesService] UserAccountService`
/// names the plugin the service loads. An empty or missing name leaves C#'s
/// null, and the type checks at 162 and 199 refuse every lookup with
/// [`ACCOUNT_SETTINGS_ERROR`](super::service::ACCOUNT_SETTINGS_ERROR); a name
/// for another plugin is loaded by the pin and refused by the same type check,
/// so it lands here in the same place the null does. Only the pin's
/// `UserAccountService` opens as a store, over the `[UserAccountService]`
/// section `UserAccountServiceBase`'s constructor reads. Every configuration
/// shape that leaves the pin without a service degrades here to the same
/// `(None, None)` and the same refusal: a missing provider or connection
/// string throws in that constructor, `LoadPlugin` catches the throw and
/// answers null (ServerUtils.cs 257-270), and the null meets the type check
/// exactly as a missing name does, so the connector opens and only the two
/// preference methods differ. The divergence that remains is the provider
/// itself: the pin's `UserAccountService` loads the MySQL, PostgreSQL and Null
/// data plugins as readily as the SQLite one — the type check tests the
/// service class, not the provider — so those configurations open working
/// lookups there, while this crate's account store is SQLite alone until
/// P1.A1 (#59) and those configurations degrade to the pin's own unavailable
/// answer here. D-Q34e-account-provider-degrades-to-the-settings-error records
/// the divergence and what closes it. A store that is configured and named but
/// fails to open stays an error: that is infrastructure, not a configuration
/// shape.
async fn open_accounts(
    config: &Config,
) -> Result<(Option<AccountService>, Option<PoolCloser>), ProfilesError> {
    let Some(module) = nonempty(config, SECTION, "UserAccountService") else {
        return Ok((None, None));
    };
    if module != "UserAccountService" && !module.ends_with(":UserAccountService") {
        return Ok((None, None));
    }
    // A provider or a connection string the pin cannot read leaves it a null
    // service behind the same settings-error refusal; only the SQLite store
    // this build opens reaches the pool below.
    let sqlite = nonempty(config, "UserAccountService", "StorageProvider")
        .or_else(|| nonempty(config, "DatabaseService", "StorageProvider"))
        .is_some_and(|provider| provider.contains("SQLite"));
    if !sqlite {
        return Ok((None, None));
    }
    let Some(connection) = nonempty(config, "UserAccountService", "ConnectionString")
        .or_else(|| nonempty(config, "DatabaseService", "ConnectionString"))
    else {
        return Ok((None, None));
    };
    let realm = nonempty(config, "UserAccountService", "Realm").unwrap_or("UserAccounts");
    let pool = Pool::open(Backend::Sqlite, connection, &["UserAccount"]).await?;
    let accounts_closer = pool.closer();
    let store = AccountStore::new(pool, realm)
        .map_err(|error| ProfilesError::Message(error.to_string()))?;
    let accounts = AccountService::open(store, Arc::new(SystemClock))
        .await
        .map_err(|error| ProfilesError::Message(error.to_string()))?;
    Ok((Some(accounts), Some(accounts_closer)))
}

fn backend(provider: &str) -> Result<Backend, ProfilesError> {
    if provider.contains("SQLite") {
        Ok(Backend::Sqlite)
    } else if provider.contains("MySQL") {
        Ok(Backend::Mysql)
    } else if provider.contains("PGSQL") || provider.contains("Postgres") {
        Ok(Backend::Postgres)
    } else {
        Err(ProfilesError::Config(
            "this profiles service opens SQLite, MySQL and PostgreSQL stores",
        ))
    }
}

fn nonempty<'a>(config: &'a Config, section: &str, key: &str) -> Option<&'a str> {
    config.get(section, key).filter(|value| !value.is_empty())
}

/// Nini's `GetBoolean`, over the words the sibling connectors' ports measure:
/// `true`/`yes`/`on` and `false`/`no`/`off` in any casing, the empty value the
/// default, and any other text the error.
fn config_bool(
    config: &Config,
    section: &str,
    key: &str,
    default: bool,
) -> Result<bool, ProfilesError> {
    let Some(text) = config.get(section, key) else {
        return Ok(default);
    };
    if text.is_empty() {
        return Ok(default);
    }
    match text.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Ok(true),
        "false" | "no" | "off" => Ok(false),
        _ => Err(ProfilesError::Message(format!(
            "{section} {key} is not a boolean"
        ))),
    }
}

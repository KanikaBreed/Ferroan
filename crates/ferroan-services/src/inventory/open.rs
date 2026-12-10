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
//   Source/OpenSim.Server.Handlers/Inventory/XInventoryInConnector.cs
//     (the connector's configuration reads 50-76)
//   Source/OpenSim.Services.InventoryService/XInventoryService.cs (the
//     constructor's provider and connection reads 60-103)
//   Source/OpenSim.Framework/ServiceAuth/ServiceAuth.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Open `[InventoryService]` over a migrated `XInventoryStore` database.
//!
//! The connector reads `LocalServiceModule` from `[InventoryService]` and the
//! service reads its provider and connection string the way
//! `XInventoryService` does: the inventory section wins, and an empty value
//! falls through to `[DatabaseService]`. `AllowllHTTPRequestIn` is read from
//! `[Network]` and then from the section, as `ServiceAuth.Create` does.
//!
//! `AuthType` is read the same way, and `TrustedGridAuthentication` is accepted
//! rather than refused, because at the pin it refuses nobody on this route: the
//! authenticator it installs turns a request away only when a
//! `GridTrustContext` of tier Blocked is published for it
//! (`TrustedGridAuthentication.cs` 89-102), and the only publisher is
//! `TrustedHypergridHooks.Classify`, called from the two gatekeeper XML-RPC
//! handlers and from nowhere else (`HypergridHandlers.cs` 117, 151), so
//! `GridTrustContext.Current` is null on `POST /xinventory` and the pin serves
//! every request under the value (`ServiceAuth.cs` 49-63). Refusing it would
//! refuse a configuration the pin serves, and adding a check of our own would
//! add one the pin does not have. `BasicHttpAuthentication`, which asks for
//! credentials this route has no way to check, and any other value still refuse
//! to start. `fixtures/inventory/service.json` records what the pin answers
//! under the value in both sections, and `tests/inventory_service.rs` compares
//! it; a pin move that publishes a trust context on an HTTP transport must
//! revisit this, which `docs/found/Q28d.md` names.
//!
//! The pin loads its storage plugin from the provider's assembly path; the
//! Q28a store speaks SQLite only, so this opens SQLite and refuses the other
//! two backends rather than guessing at their dialects. MySQL and PostgreSQL
//! are P1.5b and P1.5c.
//!
//! This crate does not run the pin's migrations. A database must already be a
//! Tranquillity `XInventoryStore`: SQLite version 3.

use ferroan_config::Config;
use ferroan_db::{Backend, Pool};

use super::http::InventoryHttp;
use super::service::InventoryService;
use super::store::{InventoryStore, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum InventoryError {
    #[error("{0}")]
    Config(&'static str),
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Db(#[from] ferroan_db::DbError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

const SECTION: &str = "InventoryService";
const STORE: &str = "XInventoryStore";

impl InventoryHttp {
    pub async fn open(config: &Config) -> Result<Self, InventoryError> {
        let module = nonempty(config, SECTION, "LocalServiceModule")
            .ok_or(InventoryError::Config("No InventoryService in config file"))?;
        if module != "XInventoryService" && !module.ends_with(":XInventoryService") {
            return Err(InventoryError::Config(
                "only OpenSim.Services.InventoryService.dll:XInventoryService is served",
            ));
        }
        if config_bool(config, "Network", "https_main", false)? {
            return Err(InventoryError::Config(
                "https_main is set and this build serves HTTP only",
            ));
        }
        let auth = auth_type(config);
        // This value is accepted and adds no check, because the authenticator
        // the pin installs for it refuses nobody on this route; the module doc
        // names the lines and the recorded answers.
        if auth != "None" && auth != "TrustedGridAuthentication" {
            return Err(InventoryError::Message(format!(
                "AuthType {auth} is not implemented"
            )));
        }
        let provider = nonempty(config, SECTION, "StorageProvider")
            .or_else(|| nonempty(config, "DatabaseService", "StorageProvider"))
            .ok_or(InventoryError::Config("No StorageProvider configured"))?;
        if !provider.contains("SQLite") {
            return Err(InventoryError::Config(
                "this inventory service opens the SQLite store; MySQL and PostgreSQL are P1.5b and P1.5c",
            ));
        }
        let connection = nonempty(config, SECTION, "ConnectionString")
            .or_else(|| nonempty(config, "DatabaseService", "ConnectionString"))
            .ok_or(InventoryError::Config("No ConnectionString configured"))?;
        // Every fallible config read runs before the pool opens. A `Pool` has no
        // `Drop`, and `close()` is the only deterministic end of its
        // connections, so an error returned after `Pool::open` would drop the
        // pool with connections and pool tasks still alive. The one call that
        // follows, `InventoryStore::open`, re-checks that the pool's backend is
        // SQLite, and this opens it as `Backend::Sqlite` after the provider
        // check above refused any other, so it cannot fail here and no path
        // after the open drops an unclosed pool. A database that is not a
        // migrated `XInventoryStore` is not read at the open; it surfaces as a
        // `StoreError` on the first read, which the handler answers as Failure.
        let reject_shard_header = !config_bool_either(config, "AllowllHTTPRequestIn", false)?;
        let pool = Pool::open(Backend::Sqlite, connection, &[STORE]).await?;
        let store = InventoryStore::open(pool)?;
        Ok(Self::new(InventoryService::new(store), reject_shard_header))
    }
}

fn auth_type(config: &Config) -> &str {
    let mut found = "None";
    for section in ["Network", SECTION] {
        if let Some(value) = nonempty(config, section, "AuthType") {
            found = value;
        }
    }
    found
}

fn config_bool_either(config: &Config, key: &str, default: bool) -> Result<bool, InventoryError> {
    let mut value = default;
    for section in ["Network", SECTION] {
        if config.get(section, key).is_some() {
            value = config_bool(config, section, key, value)?;
        }
    }
    Ok(value)
}

fn config_bool(
    config: &Config,
    section: &str,
    key: &str,
    default: bool,
) -> Result<bool, InventoryError> {
    let Some(text) = config.get(section, key) else {
        return Ok(default);
    };
    if text.is_empty() {
        return Ok(default);
    }
    match text.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Ok(true),
        "false" | "no" | "off" => Ok(false),
        _ => Err(InventoryError::Message(format!(
            "{section} {key} is not a boolean"
        ))),
    }
}

fn nonempty<'a>(config: &'a Config, section: &str, key: &str) -> Option<&'a str> {
    config.get(section, key).filter(|value| !value.is_empty())
}

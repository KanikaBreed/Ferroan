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
//   Source/OpenSim.Services.MuteListService/MuteListService.cs
//   Source/OpenSim.Server.Handlers/MuteList/MuteListServerConnector.cs
//   Source/OpenSim.Framework/ServiceAuth/ServiceAuth.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Open `[MuteListService]` over a migrated `MuteListStore` database.
//!
//! The connector reads `LocalServiceModule` from `[MuteListService]`. The
//! service reads its storage the way `MuteListService`'s constructor does:
//! `[DatabaseService]` first, whose `MuteConnectionString` replaces the
//! connection string when that key is present, and then `[MuteListStore]`,
//! whose two keys replace theirs when present. A key that is present but empty
//! replaces the value with the empty string, as `Nini`'s `GetString` does, and
//! an empty provider is the error C#'s throws.
//!
//! This crate does not run the pin's migrations. A database must already be a
//! Tranquillity `MuteListStore`: SQLite version 1, MySQL version 1 or
//! PostgreSQL version 2.

use std::sync::Arc;

use ferroan_config::Config;
use ferroan_db::{Backend, Pool};

use super::http::MuteListHttp;
use super::model::STORE;
use super::service::MuteListService;
use super::store::MuteListStore;
use crate::account::{Clock, SystemClock};

#[derive(Debug, thiserror::Error)]
pub enum MuteListError {
    #[error("{0}")]
    Config(&'static str),
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Db(#[from] ferroan_db::DbError),
    #[error(transparent)]
    Store(#[from] super::store::StoreError),
}

const SECTION: &str = "MuteListService";

impl MuteListHttp {
    pub async fn open(config: &Config) -> Result<Self, MuteListError> {
        Self::open_with_clock(config, Arc::new(SystemClock) as Arc<dyn Clock>).await
    }

    /// The same, with a clock a test controls. `MuteListService` reads
    /// `Util.UnixTimeSinceEpoch()` itself; nothing in the pin injects one.
    pub async fn open_with_clock(
        config: &Config,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, MuteListError> {
        // The pin's own words, which differ from the friends connector's:
        // `MuteListServerConnector.cs` 52 against `FriendServerConnector.cs` 53.
        let module = nonempty(config, SECTION, "LocalServiceModule").ok_or(
            MuteListError::Config(
                "LocalServiceModule not present in MuteListService config file MuteListService section",
            ),
        )?;
        if module != "MuteListService" && !module.ends_with(":MuteListService") {
            return Err(MuteListError::Config(
                "only OpenSim.Services.MuteListService.dll:MuteListService is served",
            ));
        }
        if config_bool(config, "Network", "https_main", false)? {
            return Err(MuteListError::Config(
                "https_main is set and this build serves HTTP only",
            ));
        }
        let auth = auth_type(config);
        if auth != "None" && auth != "TrustedGridAuthentication" {
            return Err(MuteListError::Message(format!(
                "AuthType {auth} is not implemented"
            )));
        }
        let provider = storage_provider(config)
            .ok_or(MuteListError::Config("No StorageProvider configured"))?;
        let backend = backend(&provider)?;
        let connection = connection_string(config)
            .ok_or(MuteListError::Config("No ConnectionString configured"))?;
        // The shard setting is read before the pool opens: a `Pool` has no
        // `Drop` and `close()` is the only deterministic end of its
        // connections, so an error returned after `Pool::open` would drop the
        // pool with connections and pool tasks still alive. `MuteListStore::new`
        // takes the pool as it is, so nothing else fallible follows the open.
        let reject_shard_header = !config_bool_either(config, "AllowllHTTPRequestIn", false)?;
        let pool = Pool::open(backend, &connection, &[STORE]).await?;
        Ok(Self::new(
            MuteListService::new(MuteListStore::new(pool), clock),
            reject_shard_header,
        ))
    }
}

/// `[DatabaseService] StorageProvider`, replaced by `[MuteListStore]`'s when
/// that key is present, empty included.
fn storage_provider(config: &Config) -> Option<String> {
    match config.get("MuteListStore", "StorageProvider") {
        Some(value) => Some(value.to_string()),
        None => config
            .get("DatabaseService", "StorageProvider")
            .map(str::to_string),
    }
}

/// `[DatabaseService] ConnectionString`, then `MuteConnectionString` when that
/// key is present, then `[MuteListStore] ConnectionString` when present. C#
/// hands an empty result to the plugin, which fails to connect; Ferroan refuses
/// to start on it, as the account, agent-preferences and avatar services do.
fn connection_string(config: &Config) -> Option<String> {
    let mut value = config
        .get("DatabaseService", "ConnectionString")
        .map(str::to_string);
    if let Some(mute) = config.get("DatabaseService", "MuteConnectionString") {
        value = Some(mute.to_string());
    }
    if let Some(store) = config.get("MuteListStore", "ConnectionString") {
        value = Some(store.to_string());
    }
    value.filter(|value| !value.is_empty())
}

fn backend(provider: &str) -> Result<Backend, MuteListError> {
    if provider.contains("SQLite") {
        Ok(Backend::Sqlite)
    } else if provider.contains("MySQL") {
        Ok(Backend::Mysql)
    } else if provider.contains("PGSQL") || provider.contains("Postgres") {
        Ok(Backend::Postgres)
    } else {
        Err(MuteListError::Config(
            "this mute-list service opens SQLite, MySQL and PostgreSQL stores",
        ))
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

fn config_bool_either(config: &Config, key: &str, default: bool) -> Result<bool, MuteListError> {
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
) -> Result<bool, MuteListError> {
    let Some(text) = config.get(section, key) else {
        return Ok(default);
    };
    if text.is_empty() {
        return Ok(default);
    }
    match text.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Ok(true),
        "false" | "no" | "off" => Ok(false),
        _ => Err(MuteListError::Message(format!(
            "{section} {key} is not a boolean"
        ))),
    }
}

fn nonempty<'a>(config: &'a Config, section: &str, key: &str) -> Option<&'a str> {
    config.get(section, key).filter(|value| !value.is_empty())
}

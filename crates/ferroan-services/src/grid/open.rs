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
//   Source/OpenSim.Services.GridService/GridServiceBase.cs (the storage keys
//     38–77)
//   Source/OpenSim.Services.GridService/GridService.cs (the [GridService]
//     settings 65–86)
//   Source/OpenSim.Framework/ServiceAuth/ServiceAuth.cs (Create 39–67)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Opening the grid service from the `[GridService]` section.
//!
//! `GridServiceBase` reads `StorageProvider` and `ConnectionString` from
//! `[DatabaseService]` and lets a present `[GridService]` key override them,
//! empty included; `Realm` defaults to `regions`. The pin loads any
//! `IRegionData` plugin (`GridServiceBase.cs` 74) and the pin has three of
//! them — `NullRegionData.cs` 36, `MySQLRegionData.cs` 37 and
//! `PGSQLRegionData.cs` 42 — and no SQLite one, so a `StorageProvider` naming
//! `OpenSim.Data.PGSQL.dll` is a configuration the pin serves. This opener
//! serves the Null and MySQL stores Q29a ported and refuses every other
//! provider, the PostgreSQL regions store Q29b added to this crate included:
//! a departure from the pin, recorded in docs/found/Q29c.md, because the
//! row's acceptance clause is the Null provider and MySQL and wiring the
//! third store into the opener is not this row's. The pin's
//! `AuthenticationService` key loads an in-process authentication plugin,
//! which this build does not have, so a non-empty value refuses here rather
//! than being ignored — `No authentication possible` is then the
//! registration's answer, as with the pin's absent service
//! (docs/found/Q29c.md). `SuppressConsoleCommands`,
//! `AllowHypergridMapSearch` and the linker keys belong to the console
//! commands, the name lookups and the extra features — later parts of P1.6 —
//! and are not read here.

use std::sync::Arc;

use ferroan_config::Config;
use ferroan_db::Pool;

use crate::regions::{MySqlRegionData, NullRegionData, RegionStore};

use super::http::GridHttp;
use super::service::{GridService, GridSettings, SystemClock};

/// The realm the pin defaults to.
pub const DEFAULT_REALM: &str = "regions";

#[derive(Debug, thiserror::Error)]
pub enum GridError {
    #[error("grid configuration: {0}")]
    Config(&'static str),
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Db(#[from] ferroan_db::DbError),
    #[error(transparent)]
    Store(#[from] crate::regions::RegionStoreError),
}

impl GridHttp {
    pub async fn open(config: &Config) -> Result<Self, GridError> {
        if !matches!(
            config.get("GridService", "LocalServiceModule"),
            Some(
                "GridService"
                    | "OpenSim.Services.GridService.dll"
                    | "OpenSim.Services.GridService.dll:GridService"
            )
        ) {
            return Err(GridError::Config(
                "expected LocalServiceModule OpenSim.Services.GridService.dll:GridService",
            ));
        }
        refuse_transport(config)?;
        authentication_service(config)?;
        // The pin's ServiceAuth.Create adds DisallowLlHttpRequest unless the
        // section or [Network] allows the script HTTP marker in, and the
        // latter section wins (Util.GetConfigVarFromSections).
        let allow_shard = either_bool(config, "AllowllHTTPRequestIn", false)?;

        let provider = setting(config, "StorageProvider").unwrap_or("");
        let mut pool = None;
        let store: Arc<dyn RegionStore> = match provider {
            "OpenSim.Data.Null.dll" | "OpenSim.Data.Null.dll:NullRegionData" => {
                // The connection string only decides the instance: the pin's
                // "!static" keeps its own map and every other value joins the
                // process instance, the first default one winning.
                match setting(config, "ConnectionString") {
                    Some("!static") => Arc::new(NullRegionData::local()),
                    _ => Arc::new(NullRegionData::shared()),
                }
            }
            "OpenSim.Data.MySQL.dll" | "OpenSim.Data.MySQL.dll:MySQLRegionData" => {
                let connection = setting(config, "ConnectionString")
                    .filter(|value| !value.is_empty())
                    .ok_or(GridError::Config("missing ConnectionString"))?;
                let realm = realm(config);
                let db = Pool::open(ferroan_db::Backend::Mysql, connection, &["GridStore"]).await?;
                let mysql = db
                    .mysql()
                    .ok_or(GridError::Config("expected a MySQL pool"))?;
                // MySqlRegionData holds a pool clone, which keeps the shared
                // inner alive after the wrapper drops; the handle keeps the
                // closer and the occupancy readout (docs/TESTING.md).
                let store = MySqlRegionData::new(mysql.clone(), &realm)?;
                pool = Some(db);
                Arc::new(store)
            }
            _ => {
                return Err(GridError::Config(
                    "expected a Null or MySQL StorageProvider",
                ));
            }
        };

        let service = GridService::<dyn RegionStore, SystemClock>::new(
            store,
            Arc::new(SystemClock),
            settings(config)?,
        );
        Ok(Self::with_pool(Arc::new(service), !allow_shard, pool))
    }
}

fn settings(config: &Config) -> Result<GridSettings, GridError> {
    let mut region_flags = Vec::new();
    for (key, value) in config.keys("GridService") {
        if key.starts_with("Region_") {
            region_flags.push((key.to_owned(), value.to_owned()));
        }
    }
    Ok(GridSettings {
        delete_on_unregister: section_bool(config, "DeleteOnUnregister", true)?,
        allow_duplicate_names: section_bool(config, "AllowDuplicateNames", false)?,
        default_region_flags: config
            .get("GridService", "DefaultRegionFlags")
            .unwrap_or("")
            .to_owned(),
        region_flags,
    })
}

/// `GridServiceBase`: a present `[GridService]` key wins, an empty one
/// included; otherwise `[DatabaseService]` answers; otherwise nothing.
fn setting<'a>(config: &'a Config, key: &str) -> Option<&'a str> {
    config
        .get("GridService", key)
        .or_else(|| config.get("DatabaseService", key))
}

fn realm(config: &Config) -> String {
    config
        .get("GridService", "Realm")
        .unwrap_or(DEFAULT_REALM)
        .to_owned()
}

/// `Util.GetConfigVarFromSections` over `[Network]` and the section: the
/// latter section overwrites, and an empty value counts as present.
fn either_bool(config: &Config, key: &str, default: bool) -> Result<bool, GridError> {
    let mut value = default;
    for section in ["Network", "GridService"] {
        let Some(text) = config.get(section, key) else {
            continue;
        };
        value = parse_bool(section, key, text)?;
    }
    Ok(value)
}

/// A `[GridService]`-only boolean, as the pin's `gridConfig.GetBoolean`
/// reads: an absent key is the default, and a present value - the empty one
/// included - must be one the pin's `GetBoolean` answers. The pin's
/// `ArgumentException` refusal fails the service start there; here it fails
/// the open, which is the same observable outcome for a grid client.
fn section_bool(config: &Config, key: &str, default: bool) -> Result<bool, GridError> {
    match config.get("GridService", key) {
        Some(text) => parse_bool("GridService", key, text),
        None => Ok(default),
    }
}

/// The pin's boolean acceptance, probed on .NET 10.0.114 with nini-core
/// 0.9.2.16, the version the pin's own restore resolves: `GetBoolean`
/// answers only a case-insensitive `true` or `false` with the U+0009-U+000D
/// and U+0020 edges Nini's own load trims, and throws `ArgumentException`
/// for `yes`, `no`, `on`, `off`, `1`, `0`, `2`, `-1`, `true x`, the empty
/// value, `xyz`, `T` and `F` alike; an absent key is the default. The
/// branch's former `yes`/`on` acceptance had the pin throwing where it
/// answered, so the set is exactly the probed one.
fn parse_bool(section: &str, key: &str, text: &str) -> Result<bool, GridError> {
    let trimmed =
        text.trim_matches(|c: char| matches!(c, '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' '));
    match trimmed.to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(GridError::Message(format!(
            "{section} {key} is not a boolean"
        ))),
    }
}

fn refuse_transport(config: &Config) -> Result<(), GridError> {
    // An empty `https_main` is a present value the pin's `GetBoolean`
    // throws on (probed), so it refuses here too; only an absent key is
    // the pin's false default.
    let https = match config.get("Network", "https_main") {
        Some(text) => parse_bool("Network", "https_main", text)?,
        None => false,
    };
    if https {
        return Err(GridError::Config(
            "https_main is set and this build serves HTTP only",
        ));
    }
    // `AuthType` is the one key here whose empty value is not a refusal, and the
    // two keys above and below it answer the opposite way, so the difference is
    // measured rather than assumed. The pin reads `AuthType` at `ServiceAuth.cs`
    // 49 through the same `GetConfigVarFromSections` helper, and Nini's
    // `GetString` answers a present empty key with `""` rather than the carried
    // default: probed on nini-core 0.9.2.16 under .NET 10.0.114, `AuthType =`,
    // `AuthType = ""` and a whitespace-only value all store `""` and overwrite
    // the default, while an absent key stores it (the same probe's Boolean arm
    // throws `ArgumentException` on the empty value, which is why `either_bool`
    // above refuses). What the pin then does with `""` is the whole of it:
    // `ServiceAuth.cs` 51-63 switches on the value with no default arm, so `""`
    // matches no case and installs no authenticator exactly as `"None"` does.
    // For this one observable an empty value is therefore the pin's absent key,
    // and the guard keeps it that way. The pin's resolution and this build's part
    // company observably only where `[Network]` names an authenticator this build
    // does not implement and `[GridService]` then empties it: the pin resolves
    // `""` and serves unauthenticated, this build refuses, which is the recorded
    // unimplemented-`AuthType` departure and not this rule. Both halves are
    // recorded in docs/found/Q29c.md.
    let mut auth = "None".to_owned();
    for section in ["Network", "GridService"] {
        if let Some(value) = config.get(section, "AuthType")
            && !value.is_empty()
        {
            auth = value.to_owned();
        }
    }
    if !matches!(auth.as_str(), "None" | "TrustedGridAuthentication") {
        return Err(GridError::Message(format!(
            "AuthType {auth} is not implemented"
        )));
    }
    Ok(())
}

/// The pin loads `IAuthenticationService` from this key. This build has no
/// in-process authentication plugin, so a configured value refuses instead of
/// being silently ignored (docs/found/Q29c.md).
fn authentication_service(config: &Config) -> Result<(), GridError> {
    match config.get("GridService", "AuthenticationService") {
        Some(value) if !value.is_empty() => Err(GridError::Message(
            "GridService AuthenticationService is configured and this build loads no authentication service"
                .to_owned(),
        )),
        _ => Ok(()),
    }
}

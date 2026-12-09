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
//   Source/OpenSim.Server.Handlers/Estate/EstateDataRobustConnector.cs
//   Source/OpenSim.Services.EstateService/EstateDataService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Open `[EstateService]` over a migrated `EstateStore` database.
//!
//! The connector reads `[EstateService] LocalServiceModule`. The service
//! reads the store from `[DatabaseService]` (`StorageProvider`,
//! `ConnectionString`, then `EstateConnectionString` when present), and then
//! from `[EstateDataStore]`, whose keys override. `[EstateService]` itself
//! names no store.

use ferroan_config::Config;
use ferroan_db::{Backend, Pool};

use super::http::EstateHttp;
use super::service::EstateDataService;
use super::store::EstateStore;
use crate::connector;

pub const SECTION: &str = "EstateService";
pub const CONNECTOR: &str = "OpenSim.Server.Handlers.dll:EstateDataRobustConnector";

#[derive(Debug, thiserror::Error)]
pub enum EstateError {
    #[error("{0}")]
    Config(String),
    #[error(transparent)]
    Db(#[from] ferroan_db::DbError),
}

impl EstateHttp {
    /// Whether this process serves the connector (see [`crate::connector`]).
    pub fn selected(config: &Config, listen_port: u16) -> Result<bool, EstateError> {
        connector::selected(config, SECTION, CONNECTOR, listen_port).map_err(EstateError::Config)
    }

    pub async fn open(config: &Config) -> Result<Self, EstateError> {
        if !config.section_names().any(|name| name == SECTION) {
            return Err(EstateError::Config(format!(
                "No section {SECTION} in config file"
            )));
        }
        let module = connector::nonempty(config, SECTION, "LocalServiceModule")
            .ok_or_else(|| EstateError::Config("No LocalServiceModule in config file".into()))?;
        if !matches!(
            module,
            "EstateDataService" | "OpenSim.Services.EstateService.dll:EstateDataService"
        ) {
            return Err(EstateError::Config(
                "only OpenSim.Services.EstateService.dll:EstateDataService is served".into(),
            ));
        }
        connector::require_http(config).map_err(EstateError::Config)?;
        connector::require_no_auth(config, SECTION).map_err(EstateError::Config)?;
        let (provider, connection) = store_settings(config);
        if provider.is_empty() {
            return Err(EstateError::Config("No StorageProvider configured".into()));
        }
        let backend = backend(provider)?;
        let pool = Pool::open(backend, connection, &["EstateStore"]).await?;
        let reject =
            connector::reject_shard_header(config, SECTION).map_err(EstateError::Config)?;
        Ok(Self::new(
            EstateDataService::new(EstateStore::new(pool)),
            reject,
        ))
    }
}

/// `EstateDataService`'s constructor: a key that is present wins, even empty.
fn store_settings(config: &Config) -> (&str, &str) {
    let mut provider = "";
    let mut connection = "";
    if config.section_names().any(|name| name == "DatabaseService") {
        provider = config
            .get("DatabaseService", "StorageProvider")
            .unwrap_or("");
        connection = config
            .get("DatabaseService", "ConnectionString")
            .unwrap_or("");
        connection = config
            .get("DatabaseService", "EstateConnectionString")
            .unwrap_or(connection);
    }
    provider = config
        .get("EstateDataStore", "StorageProvider")
        .unwrap_or(provider);
    connection = config
        .get("EstateDataStore", "ConnectionString")
        .unwrap_or(connection);
    (provider, connection)
}

fn backend(provider: &str) -> Result<Backend, EstateError> {
    if provider.contains("SQLite") {
        Ok(Backend::Sqlite)
    } else if provider.contains("MySQL") {
        Ok(Backend::Mysql)
    } else if provider.contains("PGSQL") || provider.contains("Postgres") {
        Ok(Backend::Postgres)
    } else {
        Err(EstateError::Config(
            "this estate service opens SQLite, MySQL and PostgreSQL stores".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use ferroan_config::Config;

    use super::store_settings;

    #[test]
    fn the_estate_store_section_overrides_the_database_service() {
        let mut config = Config::default();
        config.set(
            "DatabaseService",
            "StorageProvider",
            "OpenSim.Data.MySQL.dll",
        );
        config.set("DatabaseService", "ConnectionString", "grid");
        assert_eq!(store_settings(&config), ("OpenSim.Data.MySQL.dll", "grid"));
        config.set("DatabaseService", "EstateConnectionString", "estates");
        assert_eq!(
            store_settings(&config),
            ("OpenSim.Data.MySQL.dll", "estates")
        );
        config.set(
            "EstateDataStore",
            "StorageProvider",
            "OpenSim.Data.SQLite.dll",
        );
        config.set("EstateDataStore", "ConnectionString", "");
        assert_eq!(store_settings(&config), ("OpenSim.Data.SQLite.dll", ""));
        // `[EstateService]` names no store.
        let mut config = Config::default();
        config.set("EstateService", "StorageProvider", "OpenSim.Data.MySQL.dll");
        assert_eq!(store_settings(&config), ("", ""));
    }
}

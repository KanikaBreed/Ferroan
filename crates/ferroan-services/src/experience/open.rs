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
//   Source/OpenSim.Server.Handlers/Experience/ExperienceServerConnector.cs
//   Source/OpenSim.Services.ExperienceService/ExperienceServiceBase.cs
//   Source/OpenSim.Services.ExperienceService/ExperienceService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Open `[ExperienceService]` over a migrated MySQL `Experience` database.
//!
//! The store is `[DatabaseService]` `StorageProvider` and `ConnectionString`,
//! overridden by the same keys in `[ExperienceService]`. The pin has an
//! Experience store for MySQL only, so any other provider refuses to start.
//! `UserAccountService` in the section is used only by the console commands,
//! which this build does not register.

use ferroan_config::Config;
use ferroan_db::{Backend, Pool};

use super::http::ExperienceHttp;
use super::service::ExperienceService;
use super::store::ExperienceStore;
use crate::connector;

pub const SECTION: &str = "ExperienceService";
pub const CONNECTOR: &str = "OpenSim.Server.Handlers.dll:ExperienceServiceConnector";

#[derive(Debug, thiserror::Error)]
pub enum ExperienceError {
    #[error("{0}")]
    Config(String),
    #[error(transparent)]
    Db(#[from] ferroan_db::DbError),
}

impl ExperienceHttp {
    /// Whether this process serves the connector (see [`crate::connector`]).
    pub fn selected(config: &Config, listen_port: u16) -> Result<bool, ExperienceError> {
        connector::selected(config, SECTION, CONNECTOR, listen_port)
            .map_err(ExperienceError::Config)
    }

    pub async fn open(config: &Config) -> Result<Self, ExperienceError> {
        if !config.section_names().any(|name| name == SECTION) {
            return Err(ExperienceError::Config(format!(
                "No section {SECTION} in config file"
            )));
        }
        let module = connector::nonempty(config, SECTION, "LocalServiceModule").ok_or_else(|| {
            ExperienceError::Config(
                "LocalServiceModule not present in ExperienceService config file ExperienceService section"
                    .into(),
            )
        })?;
        if !matches!(
            module,
            "ExperienceService" | "OpenSim.Services.ExperienceService.dll:ExperienceService"
        ) {
            return Err(ExperienceError::Config(
                "only OpenSim.Services.ExperienceService.dll:ExperienceService is served".into(),
            ));
        }
        connector::require_http(config).map_err(ExperienceError::Config)?;
        connector::require_no_auth(config, SECTION).map_err(ExperienceError::Config)?;
        let (provider, connection) = store_settings(config);
        if provider.is_empty() {
            return Err(ExperienceError::Config(
                "No StorageProvider configured".into(),
            ));
        }
        if !provider.contains("MySQL") {
            return Err(ExperienceError::Config(
                "the pin has an Experience store for MySQL only".into(),
            ));
        }
        let pool = Pool::open(Backend::Mysql, connection, &["Experience"]).await?;
        let reject =
            connector::reject_shard_header(config, SECTION).map_err(ExperienceError::Config)?;
        Ok(Self::new(
            ExperienceService::new(ExperienceStore::new(pool)),
            reject,
        ))
    }
}

/// `ExperienceServiceBase`'s constructor: a key that is present wins, even
/// empty.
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
    }
    provider = config.get(SECTION, "StorageProvider").unwrap_or(provider);
    connection = config
        .get(SECTION, "ConnectionString")
        .unwrap_or(connection);
    (provider, connection)
}

#[cfg(test)]
mod tests {
    use ferroan_config::Config;

    use super::{ExperienceHttp, store_settings};

    #[test]
    fn the_service_section_overrides_the_database_service() {
        let mut config = Config::default();
        config.set(
            "DatabaseService",
            "StorageProvider",
            "OpenSim.Data.MySQL.dll",
        );
        config.set("DatabaseService", "ConnectionString", "grid");
        assert_eq!(store_settings(&config), ("OpenSim.Data.MySQL.dll", "grid"));
        config.set("ExperienceService", "ConnectionString", "experiences");
        assert_eq!(
            store_settings(&config),
            ("OpenSim.Data.MySQL.dll", "experiences")
        );
    }

    #[tokio::test]
    async fn sqlite_and_postgres_are_refused() {
        for provider in ["OpenSim.Data.SQLite.dll", "OpenSim.Data.PGSQL.dll"] {
            let mut config = Config::default();
            config.set(
                "ExperienceService",
                "LocalServiceModule",
                "OpenSim.Services.ExperienceService.dll:ExperienceService",
            );
            config.set("ExperienceService", "StorageProvider", provider);
            config.set("ExperienceService", "ConnectionString", "Data Source=x.db");
            let error = ExperienceHttp::open(&config).await.err().unwrap();
            assert!(error.to_string().contains("MySQL only"), "{provider}");
        }
    }
}

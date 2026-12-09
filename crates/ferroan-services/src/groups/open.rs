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
// Copyright (c) 2026 Ferroan contributors
//
// Ported to Rust for Ferroan from
//   Addons/OpenSim.Addons.Groups/Service/GroupsServiceBase.cs 36-90
//   Addons/OpenSim.Addons.Groups/Remote/GroupsServiceRobustConnector.cs 49-78
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Which ini turns `POST /groups` on, and the two pools it opens.

use ferroan_config::Config;
use ferroan_db::{Backend, Pool};

use super::http::GroupsHttp;
use super::model::DEFAULT_REALM;
use super::service::{GroupsError, GroupsService};
use super::store::GroupsStore;
use crate::connector;
use crate::griduser::{GridUserStore, StoreError as GridUserStoreError};

/// The ini section the connector reads.
pub const SECTION: &str = "Groups";

/// The connector Robust lists in `[ServiceList]` or `[Startup] ServiceConnectors`.
pub const CONNECTOR: &str = "OpenSim.Addons.Groups.dll:GroupsServiceRobustConnector";

/// The `[GridUserService] Realm` default (`GroupsServiceBase.cs` 42).
const USER_REALM: &str = "GridUser";

/// Why the connector could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum GroupsOpenError {
    #[error("{0}")]
    Config(String),
    #[error(transparent)]
    Db(#[from] ferroan_db::DbError),
    #[error(transparent)]
    Store(#[from] GroupsError),
    #[error(transparent)]
    GridUser(#[from] GridUserStoreError),
    #[error(transparent)]
    Groups(#[from] super::store::StoreError),
}

impl GroupsHttp {
    /// Whether this process serves the connector (see [`crate::connector`]).
    pub fn selected(config: &Config, listen_port: u16) -> Result<bool, GroupsOpenError> {
        connector::selected(config, SECTION, CONNECTOR, listen_port)
            .map_err(GroupsOpenError::Config)
    }

    pub async fn open(config: &Config) -> Result<Self, GroupsOpenError> {
        if !config.section_names().any(|name| name == SECTION) {
            return Err(GroupsOpenError::Config(format!(
                "No section {SECTION} in config file"
            )));
        }
        connector::require_http(config).map_err(GroupsOpenError::Config)?;
        connector::require_no_auth(config, SECTION).map_err(GroupsOpenError::Config)?;
        require_no_secret_key(config).map_err(GroupsOpenError::Config)?;

        // `GroupsServiceBase` 46-70: `[Groups]` overrides `[DatabaseService]`,
        // and `[GridUserService]` overrides both for the user store. A key that
        // is present wins, even when its value is empty, as Nini's `GetString`
        // does; only an absent key falls through.
        let (provider, connection) = store_settings(config, SECTION);
        let backend = groups_backend(&provider)?;
        let realm = setting(config, SECTION, "Realm", DEFAULT_REALM);
        let pool = Pool::open(backend, &connection, &["os_groups_Store"]).await?;
        let store = GroupsStore::new(pool, &realm)?;

        let (user_provider, user_connection) = store_settings(config, "GridUserService");
        let user_backend = griduser_backend(&user_provider)?;
        let user_realm = setting(config, "GridUserService", "Realm", USER_REALM);
        let user_pool = Pool::open(user_backend, &user_connection, &["GridUserStore"]).await?;
        let griduser = GridUserStore::new(user_pool, &user_realm)?;

        Ok(Self::new(GroupsService::new(store, griduser)))
    }
}

/// `GroupsServiceBase` 46-70 for one of the two plugins: `[DatabaseService]`
/// first, then `section` over it.
fn store_settings(config: &Config, section: &str) -> (String, String) {
    let provider = setting(config, "DatabaseService", "StorageProvider", "");
    let connection = setting(config, "DatabaseService", "ConnectionString", "");
    (
        setting(config, section, "StorageProvider", &provider),
        setting(config, section, "ConnectionString", &connection),
    )
}

/// One key's value, or `default` when the key is absent. An empty value is a
/// value, as Nini's `GetString(key, default)` answers it.
fn setting(config: &Config, section: &str, key: &str, default: &str) -> String {
    match config.get(section, key) {
        Some(value) => value.to_string(),
        None => default.to_string(),
    }
}

/// The groups store is SQLite only until P1.10b and P1.10c (Q33b, Q33c) land
/// their own stores; `GroupsStore::new` refuses another backend.
fn groups_backend(provider: &str) -> Result<Backend, GroupsOpenError> {
    if provider.contains("SQLite") {
        Ok(Backend::Sqlite)
    } else {
        Err(GroupsOpenError::Config(
            "this groups service opens a SQLite store; MySQL and PostgreSQL are P1.10b and P1.10c"
                .to_string(),
        ))
    }
}

fn griduser_backend(provider: &str) -> Result<Backend, GroupsOpenError> {
    if provider.contains("SQLite") {
        Ok(Backend::Sqlite)
    } else if provider.contains("MySQL") {
        Ok(Backend::Mysql)
    } else if provider.contains("PGSQL") || provider.contains("Postgres") {
        Ok(Backend::Postgres)
    } else {
        Err(GroupsOpenError::Config(
            "this grid user service opens SQLite, MySQL and PostgreSQL stores".to_string(),
        ))
    }
}

/// `[Groups] SecretKey` selects the gate `ProcessRequest` 143-149 applies: the
/// pin answers a 403 with an empty body when the key is set and the request
/// does not carry `X-OpenSim-Groups-Key` (`GroupsSecretKey.Matches`,
/// `GroupsSecretKey.cs` 44-52, a constant-time compare of the two UTF-8 byte
/// sequences). This build does not implement that gate, so mounting the route
/// with a key configured and unused would publish group membership, roles and
/// notices to anyone who can reach the port while the operator believes a key
/// protects it. A configured value this build cannot honour therefore refuses
/// to start, as `AuthType BasicHttpAuthentication` and `https_main` do in
/// [`crate::connector`], and the message does not echo the key. Q33f owns the
/// key-conditional change notifier at 84-111 and 173-179 and is the row that
/// would implement the gate; `docs/found/Q33d.md` records both.
fn require_no_secret_key(config: &Config) -> Result<(), String> {
    if connector::nonempty(config, SECTION, "SecretKey").is_some() {
        return Err(
            "[Groups] SecretKey is set and this build does not implement the pin's key gate"
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `[Groups]` overrides `[DatabaseService]`, and `[GridUserService]`
    /// overrides both for the user store (`GroupsServiceBase.cs` 46-90).
    #[test]
    fn the_two_plugins_take_their_own_sections() {
        let config = Config::parse(
            "[DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=from-database-service\n\
             [Groups]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=from-groups\nRealm=myrealm\n\
             [GridUserService]\nConnectionString=from-griduser\n",
        )
        .expect("config");
        let (provider, connection) = store_settings(&config, SECTION);
        assert!(provider.contains("SQLite"));
        assert_eq!(connection, "from-groups");
        let (user_provider, user_connection) = store_settings(&config, "GridUserService");
        assert!(user_provider.contains("SQLite"));
        assert_eq!(user_connection, "from-griduser");
        assert_eq!(setting(&config, SECTION, "Realm", DEFAULT_REALM), "myrealm");
        assert_eq!(
            setting(&config, "GridUserService", "Realm", USER_REALM),
            USER_REALM
        );
    }

    /// A key that is set refuses to start, and the message does not carry the
    /// key. An absent key and an empty one both open, which is what the pin's
    /// `m_secretKey.Length > 0` guard does at 143.
    #[test]
    fn a_groups_secret_key_refuses_to_open_the_connector() {
        let config = Config::parse("[Groups]\nSecretKey=0123456789abcdef\n").expect("config");
        let error = require_no_secret_key(&config).expect_err("a key refuses");
        assert!(error.contains("SecretKey"), "{error}");
        assert!(
            !error.contains("0123456789abcdef"),
            "the message must not echo the key"
        );
        for ini in ["[Groups]\nRealm=os_groups\n", "[Groups]\nSecretKey=\n"] {
            let config = Config::parse(ini).expect("config");
            require_no_secret_key(&config).expect("no key set");
        }
    }

    /// `open` calls the refusal beside the two `connector` ones and before it
    /// opens a database, so a key refuses without a store to connect to: the
    /// connection string below names a file that does not exist, and reaching
    /// it would fail a different way.
    #[tokio::test]
    async fn a_key_refuses_before_the_connector_opens() {
        let config = Config::parse(
            "[Groups]\n\
             SecretKey=0123456789abcdef\n\
             StorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=Data Source=never-opened.db;Version=3;\n",
        )
        .expect("config");
        let error = match GroupsHttp::open(&config).await {
            Ok(_) => panic!("a key refuses before the connector opens"),
            Err(error) => error,
        };
        assert!(
            matches!(&error, GroupsOpenError::Config(text) if text.contains("SecretKey")),
            "{error:?}"
        );
    }

    /// An empty value is a value: Nini's `GetString(key, default)` answers the
    /// default only for an absent key, so an empty `Realm` does not fall back.
    #[test]
    fn an_empty_value_does_not_fall_back() {
        let config = Config::parse("[Groups]\nRealm=\n").expect("config");
        assert_eq!(setting(&config, SECTION, "Realm", DEFAULT_REALM), "");
        let config = Config::parse("[Groups]\nOther=1\n").expect("config");
        assert_eq!(
            setting(&config, SECTION, "Realm", DEFAULT_REALM),
            DEFAULT_REALM
        );
    }

    #[test]
    fn a_backend_the_groups_store_refuses_is_named() {
        assert!(groups_backend("OpenSim.Data.MySQL.dll").is_err());
        assert_eq!(
            groups_backend("OpenSim.Data.SQLite.dll").ok(),
            Some(Backend::Sqlite)
        );
        assert!(griduser_backend("OpenSim.Data.PGSQL.dll").is_ok());
        assert!(griduser_backend("OpenSim.Data.InMemory.dll").is_err());
    }
}

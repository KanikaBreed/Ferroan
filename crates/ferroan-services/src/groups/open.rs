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

        // `GroupsServiceBase` 46-92: `[Groups]` overrides `[DatabaseService]`,
        // and `[GridUserService]` then overrides what `[Groups]` left. A key
        // that is present wins, even when its value is empty, as Nini's
        // `GetString` does; only an absent key falls through.
        let ((provider, connection), (user_provider, user_connection)) = plugin_settings(config);
        let backend = groups_backend(&provider)?;
        let realm = setting(config, SECTION, "Realm", DEFAULT_REALM);
        let pool = Pool::open(backend, &connection, &["os_groups_Store"]).await?;
        let store = GroupsStore::new(pool, &realm)?;

        let user_backend = griduser_backend(&user_provider)?;
        let user_realm = setting(config, "GridUserService", "Realm", USER_REALM);
        let user_pool = Pool::open(user_backend, &user_connection, &["GridUserStore"]).await?;
        let griduser = GridUserStore::new(user_pool, &user_realm)?;

        Ok(Self::new(GroupsService::new(store, griduser)))
    }
}

/// `GroupsServiceBase` 46-92: the two plugins' `StorageProvider` and
/// `ConnectionString`, the groups pair first. One function, and the one `open`
/// calls, so that the inheritance the test below reads is the inheritance the
/// connector uses: a private function `open` does not call is a build error
/// under this workspace's warnings as errors, so the pair cannot be quietly
/// re-derived from `[DatabaseService]` at the call site.
fn plugin_settings(config: &Config) -> ((String, String), (String, String)) {
    let groups = groups_settings(config);
    let users = grid_user_settings(config, (&groups.0, &groups.1));
    (groups, users)
}

/// `GroupsServiceBase` 51-69 for the groups plugin: `[DatabaseService]` first,
/// then `[Groups]` over it.
fn groups_settings(config: &Config) -> (String, String) {
    let provider = setting(config, "DatabaseService", "StorageProvider", "");
    let connection = setting(config, "DatabaseService", "ConnectionString", "");
    (
        setting(config, SECTION, "StorageProvider", &provider),
        setting(config, SECTION, "ConnectionString", &connection),
    )
}

/// `GroupsServiceBase` 84-90 for the grid-user plugin: `[GridUserService]` over
/// **the two values `[Groups]` resolved**, which is what the pin holds in
/// `dllName` and `connString` when it reaches that block. The pin's own comment
/// at 82 says the section "overrides [DatabaseService]", but the code overrides
/// what `[Groups]` left at 66-67, so a `[Groups] ConnectionString` or
/// `StorageProvider` with no `[GridUserService]` key of its own carries over to
/// the user store — the shipped `GridServer.ini.example` carries only
/// `LocalServiceModule` under `[GridUserService]`, and the pin therefore reads
/// grid users from the groups database and answers an empty `OnlineStatus` for
/// every member. `Realm` does **not** carry over: `usersRealm` keeps its own
/// `"GridUser"` default (45) and only `[GridUserService]` changes it (89).
fn grid_user_settings(config: &Config, groups: (&str, &str)) -> (String, String) {
    let (provider, connection) = groups;
    (
        setting(config, "GridUserService", "StorageProvider", provider),
        setting(config, "GridUserService", "ConnectionString", connection),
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

/// The service reads over the concrete SQLite `GroupsStore`, so this maps
/// SQLite only. `PgGroupsStore` (Q33c, P1.10c) exists with its own oracle
/// and cross-read, but mounting it needs a store abstraction; the MySQL
/// store is P1.10b. `GroupsStore::new` refuses another backend.
fn groups_backend(provider: &str) -> Result<Backend, GroupsOpenError> {
    if provider.contains("SQLite") {
        Ok(Backend::Sqlite)
    } else {
        Err(GroupsOpenError::Config(
            "this groups service opens a SQLite store; MySQL is P1.10b and PostgreSQL needs a store abstraction"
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

    /// `[Groups]` overrides `[DatabaseService]`, and a `[GridUserService]` key
    /// of its own overrides what `[Groups]` left (`GroupsServiceBase.cs`
    /// 46-90).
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
        let ((provider, connection), (user_provider, user_connection)) = plugin_settings(&config);
        assert!(provider.contains("SQLite"));
        assert_eq!(connection, "from-groups");
        assert!(user_provider.contains("SQLite"));
        assert_eq!(user_connection, "from-griduser");
        assert_eq!(setting(&config, SECTION, "Realm", DEFAULT_REALM), "myrealm");
        assert_eq!(
            setting(&config, "GridUserService", "Realm", USER_REALM),
            USER_REALM
        );
    }

    /// A `[GridUserService]` with no key of its own takes the two values
    /// `[Groups]` resolved, not `[DatabaseService]`'s — the inheritance the
    /// pin's comment at 82 does not describe and its code at 87-88 does
    /// (`GroupsServiceBase.cs` 66-67 then 84-90). Reading the user store from
    /// `[DatabaseService]` here would open a database with no grid users in it,
    /// so every member's `OnlineStatus` would answer empty where the pin reads
    /// the groups database and answers `Online`, `unknown` or a date, and the
    /// `GETGROUPMEMBERS` bytes would differ.
    ///
    /// The first case is the shipped `GridServer.ini.example`'s shape, whose
    /// `[GridUserService]` carries only `LocalServiceModule`. Both tests read
    /// `plugin_settings`, the one function `open` calls, so the inheritance is
    /// pinned where the connector takes it and not only in the helper.
    #[test]
    fn the_grid_user_store_inherits_the_groups_settings() {
        let config = Config::parse(
            "[DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=URI=file:database-service.db\n\
             [Groups]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=URI=file:groups.db\nRealm=myrealm\n\
             [GridUserService]\nLocalServiceModule=OpenSim.GridUserServer.dll\n",
        )
        .expect("config");
        let ((_provider, connection), (user_provider, user_connection)) = plugin_settings(&config);
        assert_eq!(connection, "URI=file:groups.db");
        assert!(user_provider.contains("SQLite"));
        assert_eq!(user_connection, "URI=file:groups.db");
        // The realm does not inherit: `[Groups] Realm` is the groups store's.
        assert_eq!(setting(&config, SECTION, "Realm", DEFAULT_REALM), "myrealm");
        assert_eq!(
            setting(&config, "GridUserService", "Realm", USER_REALM),
            USER_REALM
        );

        // With no `[Groups]` section at all, the inheritance is
        // `[DatabaseService]`'s own values, which is what the pin resolves to
        // when `groupsConfig` is null (63-69).
        let config = Config::parse(
            "[DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=URI=file:database-service.db\n\
             [Groups]\nStorageProvider=OpenSim.Data.SQLite.dll\n",
        )
        .expect("config");
        let ((_provider, connection), (user_provider, user_connection)) = plugin_settings(&config);
        assert_eq!(connection, "URI=file:database-service.db");
        assert_eq!(user_connection, "URI=file:database-service.db");
        assert!(user_provider.contains("SQLite"));

        // An empty `[Groups]` value is a value, so it carries over as empty and
        // does not fall back to `[DatabaseService]`'s.
        let config = Config::parse(
            "[DatabaseService]\nConnectionString=URI=file:database-service.db\n\
             [Groups]\nConnectionString=\n",
        )
        .expect("config");
        let ((_provider, connection), (_user_provider, user_connection)) = plugin_settings(&config);
        assert_eq!(connection, "");
        assert_eq!(user_connection, "");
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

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
// Ported from Addons/OpenSim.Addons.Groups/{GroupsModule,GroupsExtendedData}.cs,
// Remote/{GroupsServiceRemoteConnectorModule,GroupsServiceRemoteConnector,GroupsSecretKey}.cs,
// Local/GroupsServiceLocalConnectorModule.cs, Service/{GroupsService,GroupsServiceBase,GroupRules}.cs,
// Hypergrid/GroupsServiceHGConnectorModule.cs,
// Source/OpenSim.Data.SQLite/SQLiteGroupsData.cs, Source/OpenSim.Data/IGroupsData.cs,
// Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/{GroupsModule,XmlRpcGroupsServicesConnectorModule}.cs
// and Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs (RefreshGroupMembership)
// at Tranquillity c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// GetGroupRecord was read again at 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Those files match c401bceecd outside the Jolt module.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Group memberships for the region's parcel overlay.
//!
//! The Remote connector reads Robust. The Local connector reads the SQLite
//! `os_groups` tables the way `GroupsService.GetAgentGroupMemberships` does.
//! `group_exists` is `GetGroupRecord`: a row with that GroupID, or a `RESULT`
//! map from `METHOD=GETGROUP`. `active_membership` is
//! `GroupsService.GetAgentActiveMembership` plus `MembershipOf`, the read
//! `GroupsModule.SendDataUpdate` makes for packet 387.
use crate::{
    config::{RegionConfigError, boolean, boolean_or, check_uri, value},
    grid::GridError,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_http::{Field, FieldMap, FormOptions, post_form_with_client};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::Duration,
};
use uuid::Uuid;

/// Pin8 reads every row. A membership, group, role or role-membership read past
/// this count is refused (`groups.membership-rows`).
const MAX_MEMBERSHIP_ROWS: usize = 4096;
const ROW_FETCH: usize = MAX_MEMBERSHIP_ROWS + 1;
/// Longest selected GroupID, OwnerRoleID, RoleID, Powers or PrincipalID value
/// (`groups.column-bytes`). Measured with `length()` before the value is fetched.
const MAX_COLUMN_BYTES: i64 = 1024;
/// `GroupsBatch.Size`. The IN list is split here. It is not a membership cap.
const GROUP_BATCH: usize = 500;

/// No Debug: the dedicated HTTP client can carry the configured service key.
#[derive(Clone)]
pub struct GroupsClient {
    source: Option<Source>,
    /// `GroupsModule.NoticesEnabled`, read only once a connector answered
    /// every setup gate, as the C# module reads it after its gates.
    notices_enabled: bool,
}

impl Default for GroupsClient {
    /// The shipped default: no connector registered, and notices on
    /// (`RegionServerDefaults.ini`).
    fn default() -> Self {
        Self {
            source: None,
            notices_enabled: true,
        }
    }
}

#[derive(Clone)]
enum Source {
    Remote(Remote),
    Local(LocalStore),
}

#[derive(Clone)]
struct Remote {
    endpoint: String,
    http: reqwest::Client,
}

#[derive(Clone)]
struct LocalStore {
    connection: String,
}

struct StoredGroup {
    owner: Uuid,
    roles: HashMap<Uuid, Option<u64>>,
}

/// The agent's active group as `GroupsModule.SendDataUpdate` copies it: the
/// group name, the selected role's title, and the powers of every role the
/// agent holds there.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveMembership {
    pub group_id: Uuid,
    pub group_name: String,
    pub group_title: String,
    pub group_powers: u64,
}

impl GroupsClient {
    pub fn from_config(config: &Config) -> Result<Self, RegionConfigError> {
        if config.get("Modules", "Setup_GroupsModule") == Some("disabled")
            || !boolean(config, "Groups", "Enabled")?
        {
            return Ok(Self::default());
        }
        let module = config.get("Groups", "Module");
        let connector = config.get("Groups", "ServicesConnectorModule");
        let setup = match (module, connector) {
            (Some("Groups Module V2"), Some("Groups Remote Service Connector")) => {
                "Setup_GroupsServiceRemoteConnectorModule"
            }
            (Some("Groups Module V2"), Some("Groups Local Service Connector")) => {
                "Setup_GroupsServiceLocalConnectorModule"
            }
            (Some("Groups Module V2"), Some("Groups HG Service Connector")) => {
                "Setup_GroupsServiceHGConnectorModule"
            }
            // The legacy module defaults this key to its XML-RPC connector.
            (Some("GroupsModule"), None | Some("XmlRpcGroupsServicesConnector")) => {
                "Setup_XmlRpcGroupsServicesConnectorModule"
            }
            _ => return Ok(Self::default()),
        };
        if config.get("Modules", setup) == Some("disabled") {
            return Ok(Self::default());
        }
        if connector == Some("Groups Local Service Connector") {
            return Ok(Self {
                source: Some(Source::Local(local_store(config)?)),
                notices_enabled: boolean_or(config, "Groups", "NoticesEnabled", true)?,
            });
        }
        if connector != Some("Groups Remote Service Connector") {
            return Err(value(
                "Groups",
                "ServicesConnectorModule",
                "unsupported group membership source; supported pairs: Groups Module V2 with Groups Remote Service Connector, or Groups Module V2 with Groups Local Service Connector on SQLite",
            ));
        }
        let uri = config.get("Groups", "GroupsServerURI").unwrap_or_default();
        check_uri(uri).map_err(|why| value("Groups", "GroupsServerURI", why))?;
        let setting = |key| {
            config
                .get("Groups", key)
                .or_else(|| config.get("Network", key))
                .unwrap_or_default()
        };
        let mut headers = HeaderMap::new();
        if setting("AuthType") == "BasicHttpAuthentication" {
            let credentials = format!(
                "{}:{}",
                setting("HttpAuthUsername"),
                setting("HttpAuthPassword")
            );
            let encoded = format!("Basic {}", STANDARD.encode(credentials));
            let mut auth = HeaderValue::from_str(&encoded)
                .map_err(|_| value("Groups", "AuthType", "invalid credentials"))?;
            auth.set_sensitive(true);
            headers.insert(AUTHORIZATION, auth);
        }
        if let Some(key) = config.get("Groups", "SecretKey").filter(|s| !s.is_empty()) {
            let mut header = HeaderValue::from_str(key)
                .map_err(|_| value("Groups", "SecretKey", "invalid HTTP header value"))?;
            header.set_sensitive(true);
            headers.insert("x-opensim-groups-key", header);
        }
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| value("Groups", "GroupsServerURI", "could not open HTTP client"))?;
        Ok(Self {
            source: Some(Source::Remote(Remote {
                endpoint: format!("{}/groups", uri.trim_end_matches('/')),
                http,
            })),
            notices_enabled: boolean_or(config, "Groups", "NoticesEnabled", true)?,
        })
    }

    /// All group IDs the agent holds a membership row for, including the
    /// memberships with no roles and their zero powers. `IsMemberOf`
    /// (`LandObject.cs` 745-746) is `GetMembershipData(group, user) is not
    /// null`, and the pinned connector answers a record whenever the group
    /// row and the membership row both exist, whatever the powers and with
    /// no active-group filter (`GroupsModule.cs` 933-941 over
    /// `GroupsService.cs` 763-781; the powers answer reads zero roles as
    /// zero at 807, and the remote HTTP path mirrors the same rows at
    /// `GroupsServiceRemoteConnector.cs` 245). Key presence is therefore
    /// the membership and the unsigned mask carries the rights — the
    /// reading `LandObject.IsMemberOf` and `PermissionsModule.IsGroupMember`
    /// (530-544) both depend on. `docs/found/Q647.md` records the chain.
    pub async fn memberships(&self, agent: Uuid) -> Result<BTreeMap<Uuid, u64>, GridError> {
        match &self.source {
            None => Ok(BTreeMap::new()),
            Some(Source::Remote(remote)) => remote_memberships(remote, agent).await,
            Some(Source::Local(store)) => local_memberships(store, agent).await,
        }
    }

    /// `GroupsModule.GetGroupRecord(id)` is not null. No connector, the zero
    /// id, a failed call or no row is false. A store error is no group.
    pub async fn group_exists(&self, group: Uuid) -> bool {
        if group.is_nil() {
            return false;
        }
        match &self.source {
            None => false,
            Some(Source::Remote(remote)) => remote_group_exists(remote, group).await,
            Some(Source::Local(store)) => local_group_exists(store, group).await,
        }
    }

    /// `GroupsModule` loaded: a connector answered every setup gate. The
    /// module registers only on this, and every handler checks it first.
    pub fn registered(&self) -> bool {
        self.source.is_some()
    }

    /// `GroupsModule.NoticesEnabled`, true unless the configuration says false.
    pub fn notices_enabled(&self) -> bool {
        self.notices_enabled
    }

    /// The agent's active group, or `None` when no principal row, no active
    /// group, no group row or no membership row answers — `SendDataUpdate`
    /// then sends the zero defaults. A failed call is an error.
    pub async fn active_membership(
        &self,
        agent: Uuid,
    ) -> Result<Option<ActiveMembership>, GridError> {
        match &self.source {
            None => Ok(None),
            Some(Source::Remote(remote)) => remote_active_membership(remote, agent).await,
            Some(Source::Local(store)) => local_active_membership(store, agent).await,
        }
    }
}

async fn remote_memberships(
    remote: &Remote,
    agent: Uuid,
) -> Result<BTreeMap<Uuid, u64>, GridError> {
    let fields = FieldMap::from_iter([
        ("AgentID".into(), Field::Str(agent.to_string())),
        ("ALL".into(), Field::Str("true".into())),
        (
            "RequestingAgentID".into(),
            Field::Str(Uuid::nil().to_string()),
        ),
        ("METHOD".into(), Field::Str("GETMEMBERSHIP".into())),
    ]);
    let response = post_form_with_client(
        &remote.http,
        &remote.endpoint,
        &fields,
        FormOptions::checked(Duration::from_secs(30), 1024 * 1024),
    )
    .await?;
    memberships(&response)
}

/// `GroupsServiceRemoteConnectorModule` asks for the agent's membership with
/// the same agent twice and `UUID.Zero` as the group, so the connector sends
/// no `GroupID` key and Robust answers with one membership map, not the list
/// `remote_memberships` reads.
async fn remote_active_membership(
    remote: &Remote,
    agent: Uuid,
) -> Result<Option<ActiveMembership>, GridError> {
    let agent_id = agent.to_string();
    let fields = FieldMap::from_iter([
        ("AgentID".into(), Field::Str(agent_id.clone())),
        ("RequestingAgentID".into(), Field::Str(agent_id)),
        ("METHOD".into(), Field::Str("GETMEMBERSHIP".into())),
    ]);
    let response = post_form_with_client(
        &remote.http,
        &remote.endpoint,
        &fields,
        FormOptions::checked(Duration::from_secs(30), 1024 * 1024),
    )
    .await?;
    active_membership(&response)
}

/// `GroupsServiceRemoteConnector.GetGroupRecord`. The zero id never reaches
/// here. `RequestingAgentID` is `UUID.Zero`, and the form order is the
/// connector's insertion order. A `RESULT` map is a record. Anything else,
/// including a failed call, is no record. The reply body is not logged.
async fn remote_group_exists(remote: &Remote, group: Uuid) -> bool {
    let fields = FieldMap::from_iter([
        ("GroupID".into(), Field::Str(group.to_string())),
        (
            "RequestingAgentID".into(),
            Field::Str(Uuid::nil().to_string()),
        ),
        ("METHOD".into(), Field::Str("GETGROUP".into())),
    ]);
    let Ok(response) = post_form_with_client(
        &remote.http,
        &remote.endpoint,
        &fields,
        FormOptions::checked(Duration::from_secs(30), 1024 * 1024),
    )
    .await
    else {
        return false;
    };
    matches!(response.get("RESULT"), Some(Field::Map(_)))
}

/// `GroupsService.GetGroupRecord` reads the first `os_groups_groups` row for
/// this id. The id is `UUID.ToString()`, which is lowercase, and SQLite
/// compares it as stored. A row is a record. Parsing a corrupt cell is not
/// required: a store error is no group.
async fn local_group_exists(store: &LocalStore, group: Uuid) -> bool {
    let Ok(pool) = Pool::open(Backend::Sqlite, &store.connection, &["os_groups_Store"]).await
    else {
        return false;
    };
    let found = match pool.sqlite() {
        Some(sqlite) => group_row(sqlite, group).await,
        None => false,
    };
    pool.close().await;
    found
}

async fn group_row(sqlite: &sqlx::SqlitePool, group: Uuid) -> bool {
    let id = group.to_string();
    if within_column_bytes(
        sqlite,
        &["GroupID"],
        "FROM os_groups_groups WHERE GroupID = ?",
        &[&id],
    )
    .await
    .is_err()
    {
        return false;
    }
    let rows = sqlx::query_as::<_, (String,)>(
        "SELECT GroupID FROM os_groups_groups WHERE GroupID = ? LIMIT 2",
    )
    .bind(&id)
    .fetch_all(sqlite)
    .await;
    matches!(rows, Ok(rows) if !rows.is_empty())
}

/// `[Groups]` overrides `[DatabaseService]` for a key that is present, including
/// an empty value. `GroupsServiceBase` does not read `[SimulationDataStore]`.
fn groups_setting<'a>(
    config: &'a Config,
    key: &'static str,
) -> Result<Option<&'a str>, RegionConfigError> {
    if let Some(text) = config.get("Groups", key) {
        if text.is_empty() {
            let reason = match key {
                "StorageProvider" => "no storage provider configured",
                _ => "no connection string configured",
            };
            return Err(value("Groups", key, reason));
        }
        return Ok(Some(text));
    }
    Ok(config
        .get("DatabaseService", key)
        .filter(|text| !text.is_empty()))
}

fn local_store(config: &Config) -> Result<LocalStore, RegionConfigError> {
    match config.get("Groups", "Realm") {
        None | Some("os_groups") => {}
        Some(_) => {
            return Err(value(
                "Groups",
                "Realm",
                "local memberships read the os_groups tables",
            ));
        }
    }
    let Some(provider) = groups_setting(config, "StorageProvider")? else {
        return Err(value(
            "Groups",
            "StorageProvider",
            "no storage provider configured",
        ));
    };
    if !provider.to_ascii_lowercase().contains("sqlite") {
        return Err(value(
            "Groups",
            "StorageProvider",
            "local memberships read a SQLite os_groups store",
        ));
    }
    let Some(connection) = groups_setting(config, "ConnectionString")? else {
        return Err(value(
            "Groups",
            "ConnectionString",
            "no connection string configured",
        ));
    };
    if ferroan_db::sqlite_filename(connection).is_err() {
        return Err(value(
            "Groups",
            "ConnectionString",
            "not a SQLite connection string",
        ));
    }
    Ok(LocalStore {
        connection: connection.to_owned(),
    })
}

async fn local_memberships(
    store: &LocalStore,
    agent: Uuid,
) -> Result<BTreeMap<Uuid, u64>, GridError> {
    let pool = Pool::open(Backend::Sqlite, &store.connection, &["os_groups_Store"])
        .await
        .map_err(store_error)?;
    let result = match pool.sqlite() {
        Some(sqlite) => read_memberships(sqlite, agent).await,
        None => Err(GridError::Store(
            "the groups connection is not SQLite".to_owned(),
        )),
    };
    pool.close().await;
    result
}

async fn read_memberships(
    sqlite: &sqlx::SqlitePool,
    agent: Uuid,
) -> Result<BTreeMap<Uuid, u64>, GridError> {
    let agent_id = agent.to_string();
    let memberships = membership_ids(sqlite, &agent_id).await?;
    if memberships.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut seen = HashSet::new();
    let mut group_ids = Vec::new();
    for text in &memberships {
        let id = parse_uuid(text);
        if seen.insert(id) {
            // C# looks the group up by UUID.ToString(), which is lowercase.
            group_ids.push(id.to_string());
        }
    }
    let groups = group_rows(sqlite, &group_ids).await?;
    let roles = role_rows(sqlite, &group_ids).await?;
    let held = held_rows(sqlite, &agent_id).await?;
    assemble(&memberships, groups, roles, held, &agent_id)
}

async fn local_active_membership(
    store: &LocalStore,
    agent: Uuid,
) -> Result<Option<ActiveMembership>, GridError> {
    let pool = Pool::open(Backend::Sqlite, &store.connection, &["os_groups_Store"])
        .await
        .map_err(store_error)?;
    let result = match pool.sqlite() {
        Some(sqlite) => read_active_membership(sqlite, agent).await,
        None => Err(GridError::Store(
            "the groups connection is not SQLite".to_owned(),
        )),
    };
    pool.close().await;
    result
}

async fn read_active_membership(
    sqlite: &sqlx::SqlitePool,
    agent: Uuid,
) -> Result<Option<ActiveMembership>, GridError> {
    let agent_id = agent.to_string();
    let Some(active) = active_group(sqlite, &agent_id).await? else {
        return Ok(None);
    };
    let group = parse_uuid(&active);
    // C# looks the group up by UUID.ToString(), which is lowercase.
    let group_id = group.to_string();
    let Some((group_name, owner)) = active_group_row(sqlite, &group_id).await? else {
        return Ok(None);
    };
    let Some(selected) = selected_role(sqlite, &group_id, &agent_id).await? else {
        return Ok(None);
    };
    let selected = parse_uuid(&selected);
    let mut roles: HashMap<Uuid, Option<u64>> = HashMap::new();
    let mut title: Option<String> = None;
    for (role_id, role_title, powers) in active_role_rows(sqlite, &group_id).await? {
        let id = parse_uuid(&role_id);
        // `MembershipOf`: the selected role's title, and `roles.Find` answers
        // the first row with that id.
        if id == selected && title.is_none() {
            title = Some(role_title);
        }
        roles.entry(id).or_insert(parse_powers(&powers));
    }
    let held: Vec<Uuid> = active_held_rows(sqlite, &group_id, &agent_id)
        .await?
        .iter()
        .map(|role| parse_uuid(role))
        .collect();
    Ok(Some(ActiveMembership {
        group_id: group,
        group_name,
        group_title: title.unwrap_or_default(),
        // `MembershipOf`: the powers of every held role, zero when none is
        // held, and the owners role's holders get every bit.
        group_powers: powers_of(&held, &roles, parse_uuid(&owner)),
    }))
}

/// `SQLiteGroupsData.RetrievePrincipal`: the principal row's active group, or
/// none when no row carries that PrincipalID.
async fn active_group(sqlite: &sqlx::SqlitePool, agent: &str) -> Result<Option<String>, GridError> {
    within_column_bytes(
        sqlite,
        &["ActiveGroupID"],
        "FROM os_groups_principals WHERE PrincipalID = ?",
        &[agent],
    )
    .await?;
    let rows = sqlx::query_as::<_, (String,)>(
        "SELECT ActiveGroupID FROM os_groups_principals WHERE PrincipalID = ? LIMIT 2",
    )
    .bind(agent)
    .fetch_all(sqlite)
    .await
    .map_err(store_error)?;
    Ok(rows.into_iter().next().map(|(id,)| id))
}

/// `SQLiteGroupsData.RetrieveGroup`: the group's name and its owners role, or
/// none when no row carries that GroupID.
async fn active_group_row(
    sqlite: &sqlx::SqlitePool,
    group: &str,
) -> Result<Option<(String, String)>, GridError> {
    within_column_bytes(
        sqlite,
        &["Name", "CAST(OwnerRoleID AS TEXT)"],
        "FROM os_groups_groups WHERE GroupID = ?",
        &[group],
    )
    .await?;
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT Name, CAST(OwnerRoleID AS TEXT) FROM os_groups_groups WHERE GroupID = ? LIMIT 2",
    )
    .bind(group)
    .fetch_all(sqlite)
    .await
    .map_err(store_error)?;
    Ok(rows.into_iter().next())
}

/// `SQLiteGroupsData.RetrieveMember`: the agent's membership row, or none
/// when the agent holds no membership in the group.
async fn selected_role(
    sqlite: &sqlx::SqlitePool,
    group: &str,
    agent: &str,
) -> Result<Option<String>, GridError> {
    within_column_bytes(
        sqlite,
        &["SelectedRoleID"],
        "FROM os_groups_membership WHERE GroupID = ? AND PrincipalID = ?",
        &[group, agent],
    )
    .await?;
    let rows = sqlx::query_as::<_, (String,)>(
        "SELECT SelectedRoleID FROM os_groups_membership WHERE GroupID = ? AND PrincipalID = ? LIMIT 2",
    )
    .bind(group)
    .bind(agent)
    .fetch_all(sqlite)
    .await
    .map_err(store_error)?;
    Ok(rows.into_iter().next().map(|(role,)| role))
}

/// `SQLiteGroupsData.RetrieveRoles`: every role of the group, its title and
/// its stored powers.
async fn active_role_rows(
    sqlite: &sqlx::SqlitePool,
    group: &str,
) -> Result<Vec<(String, String, String)>, GridError> {
    within_column_bytes(
        sqlite,
        &["RoleID", "Title", "CAST(Powers AS TEXT)"],
        "FROM os_groups_roles WHERE GroupID = ?",
        &[group],
    )
    .await?;
    let sql = format!(
        "SELECT RoleID, Title, CAST(Powers AS TEXT) FROM os_groups_roles WHERE GroupID = ? LIMIT {ROW_FETCH}"
    );
    let rows: Vec<(String, String, String)> = sqlx::query_as(&sql)
        .bind(group)
        .fetch_all(sqlite)
        .await
        .map_err(store_error)?;
    if rows.len() > MAX_MEMBERSHIP_ROWS {
        return Err(too_many_rows());
    }
    Ok(rows)
}

/// `SQLiteGroupsData.RetrieveMemberRoles`: the roles this agent holds in the
/// group, the `held` list `MembershipOf` powers from.
async fn active_held_rows(
    sqlite: &sqlx::SqlitePool,
    group: &str,
    agent: &str,
) -> Result<Vec<String>, GridError> {
    within_column_bytes(
        sqlite,
        &["RoleID"],
        "FROM os_groups_rolemembership WHERE GroupID = ? AND PrincipalID = ?",
        &[group, agent],
    )
    .await?;
    let sql = format!(
        "SELECT RoleID FROM os_groups_rolemembership WHERE GroupID = ? AND PrincipalID = ? LIMIT {ROW_FETCH}"
    );
    let rows: Vec<(String,)> = sqlx::query_as(&sql)
        .bind(group)
        .bind(agent)
        .fetch_all(sqlite)
        .await
        .map_err(store_error)?;
    if rows.len() > MAX_MEMBERSHIP_ROWS {
        return Err(too_many_rows());
    }
    Ok(rows.into_iter().map(|(role,)| role).collect())
}

async fn membership_ids(sqlite: &sqlx::SqlitePool, agent: &str) -> Result<Vec<String>, GridError> {
    within_column_bytes(
        sqlite,
        &["GroupID"],
        "FROM os_groups_membership WHERE PrincipalID = ?",
        &[agent],
    )
    .await?;
    let sql =
        format!("SELECT GroupID FROM os_groups_membership WHERE PrincipalID = ? LIMIT {ROW_FETCH}");
    let rows: Vec<(String,)> = sqlx::query_as(&sql)
        .bind(agent)
        .fetch_all(sqlite)
        .await
        .map_err(store_error)?;
    if rows.len() > MAX_MEMBERSHIP_ROWS {
        return Err(too_many_rows());
    }
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

async fn group_rows(
    sqlite: &sqlx::SqlitePool,
    ids: &[String],
) -> Result<Vec<(String, String)>, GridError> {
    let mut rows = Vec::new();
    for chunk in ids.chunks(GROUP_BATCH) {
        let mut filter = String::from("FROM os_groups_groups WHERE GroupID IN (");
        push_placeholders(&mut filter, chunk.len());
        filter.push(')');
        let binds: Vec<&str> = chunk.iter().map(String::as_str).collect();
        within_column_bytes(
            sqlite,
            &["GroupID", "CAST(OwnerRoleID AS TEXT)"],
            &filter,
            &binds,
        )
        .await?;
        let room = ROW_FETCH.saturating_sub(rows.len());
        let mut sql = String::from(
            "SELECT GroupID, CAST(OwnerRoleID AS TEXT) FROM os_groups_groups WHERE GroupID IN (",
        );
        push_placeholders(&mut sql, chunk.len());
        sql.push_str(&format!(") LIMIT {room}"));
        let mut query = sqlx::query_as::<_, (String, String)>(&sql);
        for id in chunk {
            query = query.bind(id);
        }
        let batch = query.fetch_all(sqlite).await.map_err(store_error)?;
        if rows.len() + batch.len() > MAX_MEMBERSHIP_ROWS {
            return Err(too_many_rows());
        }
        rows.extend(batch);
    }
    Ok(rows)
}

async fn role_rows(
    sqlite: &sqlx::SqlitePool,
    ids: &[String],
) -> Result<Vec<(String, String, String)>, GridError> {
    let mut rows = Vec::new();
    for chunk in ids.chunks(GROUP_BATCH) {
        let mut filter = String::from("FROM os_groups_roles WHERE GroupID IN (");
        push_placeholders(&mut filter, chunk.len());
        filter.push(')');
        let binds: Vec<&str> = chunk.iter().map(String::as_str).collect();
        within_column_bytes(
            sqlite,
            &["GroupID", "RoleID", "CAST(Powers AS TEXT)"],
            &filter,
            &binds,
        )
        .await?;
        let room = ROW_FETCH.saturating_sub(rows.len());
        let mut sql = String::from(
            "SELECT GroupID, RoleID, CAST(Powers AS TEXT) FROM os_groups_roles WHERE GroupID IN (",
        );
        push_placeholders(&mut sql, chunk.len());
        sql.push_str(&format!(") LIMIT {room}"));
        let mut query = sqlx::query_as::<_, (String, String, String)>(&sql);
        for id in chunk {
            query = query.bind(id);
        }
        let batch = query.fetch_all(sqlite).await.map_err(store_error)?;
        if rows.len() + batch.len() > MAX_MEMBERSHIP_ROWS {
            return Err(too_many_rows());
        }
        rows.extend(batch);
    }
    Ok(rows)
}

async fn held_rows(
    sqlite: &sqlx::SqlitePool,
    agent: &str,
) -> Result<Vec<(String, String, String)>, GridError> {
    within_column_bytes(
        sqlite,
        &["GroupID", "RoleID", "PrincipalID"],
        "FROM os_groups_rolemembership WHERE PrincipalID = ?",
        &[agent],
    )
    .await?;
    let sql = format!(
        "SELECT GroupID, RoleID, PrincipalID FROM os_groups_rolemembership WHERE PrincipalID = ? LIMIT {ROW_FETCH}"
    );
    let rows: Vec<(String, String, String)> = sqlx::query_as(&sql)
        .bind(agent)
        .fetch_all(sqlite)
        .await
        .map_err(store_error)?;
    if rows.len() > MAX_MEMBERSHIP_ROWS {
        return Err(too_many_rows());
    }
    Ok(rows)
}

fn push_placeholders(sql: &mut String, count: usize) {
    for index in 0..count {
        if index > 0 {
            sql.push(',');
        }
        sql.push('?');
    }
}

fn assemble(
    memberships: &[String],
    groups: Vec<(String, String)>,
    roles: Vec<(String, String, String)>,
    held: Vec<(String, String, String)>,
    agent: &str,
) -> Result<BTreeMap<Uuid, u64>, GridError> {
    let mut by_group = HashMap::new();
    for (group_id, owner) in groups {
        let id = parse_uuid(&group_id);
        by_group.entry(id).or_insert_with(|| StoredGroup {
            owner: parse_uuid(&owner),
            roles: HashMap::new(),
        });
    }
    for (group_id, role_id, powers) in roles {
        let id = parse_uuid(&group_id);
        let Some(group) = by_group.get_mut(&id) else {
            continue;
        };
        group
            .roles
            .entry(parse_uuid(&role_id))
            .or_insert(parse_powers(&powers));
    }
    let mut held_by_group: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for (group_id, role_id, principal) in held {
        if !same_principal(&principal, agent) {
            continue;
        }
        held_by_group
            .entry(parse_uuid(&group_id))
            .or_default()
            .push(parse_uuid(&role_id));
    }
    let mut result = BTreeMap::new();
    for group_text in memberships {
        let group = parse_uuid(group_text);
        let Some(stored) = by_group.get(&group) else {
            continue;
        };
        let held_roles = held_by_group.get(&group).map(Vec::as_slice).unwrap_or(&[]);
        result.insert(group, powers_of(held_roles, &stored.roles, stored.owner));
    }
    Ok(result)
}

/// `GroupRules.PowersOf`: the owners role is every bit, even when its stored mask is zero.
fn powers_of(held: &[Uuid], roles: &HashMap<Uuid, Option<u64>>, owner: Uuid) -> u64 {
    if held.is_empty() {
        return 0;
    }
    let mut powers = 0u64;
    for role in held {
        if !owner.is_nil() && *role == owner {
            return u64::MAX;
        }
        if let Some(Some(mask)) = roles.get(role) {
            powers |= *mask;
        }
    }
    powers
}

/// OpenMetaverse `UUID.TryParse`. A failure is nil, which drops that
/// membership when no group row has that id.
fn parse_uuid(text: &str) -> Uuid {
    ferroan_scene::omv_uuid(text)
}

/// `UInt64.TryParse` with `NumberStyles.Integer`: surrounding spaces, a leading
/// `+`, and a leading `-` only when the value is zero.
fn parse_powers(text: &str) -> Option<u64> {
    let trimmed = text.trim_matches(|c: char| matches!(c, '\t'..='\r' | ' '));
    let (negative, digits) = match trimmed.as_bytes().first().copied() {
        Some(b'+') => (false, &trimmed[1..]),
        Some(b'-') => (true, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = digits.parse().ok()?;
    if negative && value != 0 {
        return None;
    }
    Some(value)
}

/// OpenMetaverse `UUID.Parse`: the acceptance of `TryParse`, where a failure
/// throws instead of giving nil. C#'s thrown parse leaves `SendDataUpdate`
/// before it sends the 387, so the remote read refuses the reply: a garbage
/// id is never a zero group.
fn parse_uuid_strict(text: &str) -> Option<Uuid> {
    let trimmed = text.trim_matches(' ');
    if matches!(trimmed.len(), 32 | 36) {
        Uuid::parse_str(trimmed).ok()
    } else {
        None
    }
}

fn same_principal(stored: &str, agent: &str) -> bool {
    stored.eq_ignore_ascii_case(agent)
}

fn byte_select(columns: &[&str]) -> String {
    let parts: Vec<String> = columns
        .iter()
        .map(|column| format!("coalesce(length(CAST(({column}) AS BLOB)),0)"))
        .collect();
    if parts.len() == 1 {
        format!("coalesce(max({}),0)", parts[0])
    } else {
        format!("coalesce(max(max({})),0)", parts.join(", "))
    }
}

async fn within_column_bytes(
    sqlite: &sqlx::SqlitePool,
    columns: &[&str],
    from: &str,
    binds: &[&str],
) -> Result<(), GridError> {
    let sql = format!("SELECT {} {from}", byte_select(columns));
    let mut query = sqlx::query_as::<_, (i64,)>(&sql);
    for value in binds {
        query = query.bind(*value);
    }
    let (longest,) = query.fetch_one(sqlite).await.map_err(store_error)?;
    if longest > MAX_COLUMN_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::GROUPS_COLUMN_BYTES,
            ferroan_diag::Kind::Hard,
            MAX_COLUMN_BYTES as u64,
            longest as u64,
            "groups",
        );
        return Err(GridError::Store(format!(
            "a groups value is longer than {MAX_COLUMN_BYTES} bytes"
        )));
    }
    Ok(())
}

fn too_many_rows() -> GridError {
    ferroan_diag::refuse(
        ferroan_diag::GROUPS_MEMBERSHIP_ROWS,
        ferroan_diag::Kind::Hard,
        MAX_MEMBERSHIP_ROWS as u64,
        ROW_FETCH as u64,
        "groups",
    );
    GridError::Store(format!(
        "the groups read returned more than {MAX_MEMBERSHIP_ROWS} rows"
    ))
}

fn store_error(error: impl std::fmt::Display) -> GridError {
    GridError::Store(error.to_string())
}

fn memberships(response: &FieldMap) -> Result<BTreeMap<Uuid, u64>, GridError> {
    let mut result = BTreeMap::new();
    let rows = match response.get("RESULT") {
        None => return Ok(result),
        Some(Field::Str(s)) if s == "NULL" => return Ok(result),
        Some(Field::Map(rows)) => rows,
        _ => return Err(GridError::InvalidReply),
    };
    for row in rows.values() {
        let Field::Map(row) = row else {
            return Err(GridError::InvalidReply);
        };
        let group = match row.get("GroupID") {
            None => Uuid::nil(),
            Some(Field::Str(s)) => s.parse().map_err(|_| GridError::InvalidReply)?,
            _ => return Err(GridError::InvalidReply),
        };
        let powers = match row.get("GroupPowers") {
            None => 0,
            Some(Field::Str(s)) => s
                .trim_matches(|c| matches!(c, '\t'..='\r' | ' '))
                .parse()
                .map_err(|_| GridError::InvalidReply)?,
            _ => return Err(GridError::InvalidReply),
        };
        result.insert(group, powers);
    }
    Ok(result)
}

/// Robust's `HandleGetMembership` answers with one membership map, or
/// `NullResult`'s `RESULT=NULL` plus a REASON sibling this reader ignores
/// (`GroupsServiceRemoteConnector.GetMembership` 224–244). Every key is
/// present from `GroupMembershipData`; a missing or null key reads as the
/// zero default, as in `SendDataUpdate`. A malformed `GroupID` or
/// `GroupPowers` is an error, not a default: C# reads them with `UUID.Parse`
/// and `UInt64.Parse` (`GroupsExtendedData.cs` 259, 270), which throw there,
/// and a thrown parse leaves `SendDataUpdate` before it sends the 387. The
/// acceptance follows those parses: `parse_uuid_strict` for the id,
/// `parse_powers` for the mask.
fn active_membership(response: &FieldMap) -> Result<Option<ActiveMembership>, GridError> {
    let row = match response.get("RESULT") {
        None => return Ok(None),
        Some(Field::Str(s)) if s == "NULL" => return Ok(None),
        Some(Field::Map(map)) => map,
        _ => return Err(GridError::InvalidReply),
    };
    let group_id = match row.get("GroupID") {
        None | Some(Field::Null) => Uuid::nil(),
        Some(Field::Str(s)) => parse_uuid_strict(s).ok_or(GridError::InvalidReply)?,
        _ => return Err(GridError::InvalidReply),
    };
    let text = |key: &str| match row.get(key) {
        None | Some(Field::Null) => Ok(String::new()),
        Some(Field::Str(s)) => Ok(s.clone()),
        _ => Err(GridError::InvalidReply),
    };
    let group_name = text("GroupName")?;
    let group_title = text("GroupTitle")?;
    let group_powers = match row.get("GroupPowers") {
        None | Some(Field::Null) => 0,
        Some(Field::Str(s)) => parse_powers(s).ok_or(GridError::InvalidReply)?,
        _ => return Err(GridError::InvalidReply),
    };
    Ok(Some(ActiveMembership {
        group_id,
        group_name,
        group_title,
        group_powers,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMBER: &str = include_str!("../../../fixtures/group-memberships/member.xml");
    const OWNER: &str = include_str!("../../../fixtures/group-memberships/owner.xml");
    const NONMEMBER: &str = include_str!("../../../fixtures/group-memberships/nonmember.xml");

    #[test]
    fn all_memberships_and_unsigned_powers_match_pin8() {
        let east = Uuid::from_u128(10);
        for (xml, expected) in [
            (
                MEMBER,
                BTreeMap::from([(east, 33554440), (Uuid::from_u128(11), 0)]),
            ),
            (NONMEMBER, BTreeMap::new()),
            (OWNER, BTreeMap::from([(east, u64::MAX)])),
        ] {
            assert_eq!(
                memberships(&ferroan_http::parse_xml_response(xml).unwrap()).unwrap(),
                expected
            );
        }
        for xml in [
            MEMBER.replace("33554440", "18446744073709551616"),
            MEMBER.replace(&east.to_string(), "broken"),
        ] {
            assert!(memberships(&ferroan_http::parse_xml_response(&xml).unwrap()).is_err());
        }
    }

    /// `UUID.Parse`'s acceptance case by case: space padding and both hex
    /// shapes pass, everything else is refused, and a refusal is `None`
    /// rather than nil so the remote read can reject the reply.
    #[test]
    fn parse_uuid_strict_accepts_what_uuid_parse_accepts() {
        let east = Uuid::from_u128(10);
        let dashed = east.to_string();
        let compact = dashed.replace('-', "");
        assert_eq!(parse_uuid_strict(&dashed), Some(east));
        assert_eq!(parse_uuid_strict(&compact), Some(east));
        assert_eq!(parse_uuid_strict(&format!(" {dashed} ")), Some(east));
        assert_eq!(parse_uuid_strict(&dashed.to_uppercase()), Some(east));
        assert_eq!(parse_uuid_strict("broken"), None);
        assert_eq!(parse_uuid_strict(""), None);
        // The trim is spaces only, as in the `TryParse` port: a tab does not
        // pad, and neither do braces.
        assert_eq!(parse_uuid_strict(&format!("\t{dashed}")), None);
        assert_eq!(parse_uuid_strict(&format!("{{{dashed}}}")), None);
        // The length gate is checked, then the shape: 36 plain hex digits are
        // not a dashed id, and 32 non-hex characters are not compact.
        assert_eq!(parse_uuid_strict(&"0".repeat(36)), None);
        assert_eq!(parse_uuid_strict(&"z".repeat(32)), None);
    }

    /// The remote read rejects what C#'s parse throws on, keeps the zero
    /// defaults for missing and null keys, and answers a NULL or absent
    /// result with no active group (`GroupsServiceRemoteConnector.cs`
    /// 224–244, `GroupsExtendedData.cs` 259, 270).
    #[test]
    fn active_membership_refuses_what_the_csharp_parse_throws_on() {
        let east = Uuid::from_u128(10);
        let row = |body: &str| {
            let xml = format!(
                "<?xml version=\"1.0\"?><ServerResponse><RESULT type=\"List\">{body}</RESULT></ServerResponse>"
            );
            active_membership(&ferroan_http::parse_xml_response(&xml).unwrap())
        };
        let full = |group_id: &str, powers: &str| {
            format!(
                "<GroupID>{group_id}</GroupID><GroupName>East</GroupName><GroupTitle>Member</GroupTitle><GroupPowers>{powers}</GroupPowers>"
            )
        };
        let member = ActiveMembership {
            group_id: east,
            group_name: "East".to_owned(),
            group_title: "Member".to_owned(),
            group_powers: 33554440,
        };
        assert_eq!(
            row(&full(&east.to_string(), "33554440")).unwrap(),
            Some(member.clone())
        );
        // A garbage id or an overflowing mask is refused, never defaulted:
        // C#'s parse throws there and the throw skips the 387.
        assert!(matches!(
            row(&full("broken", "33554440")),
            Err(GridError::InvalidReply)
        ));
        assert!(matches!(
            row(&full(&east.to_string(), "18446744073709551616")),
            Err(GridError::InvalidReply)
        ));
        // `UInt64.Parse` reads `-0` as zero; the old inline parse refused it.
        assert_eq!(
            row(&full(&east.to_string(), "-0")).unwrap(),
            Some(ActiveMembership {
                group_powers: 0,
                ..member
            })
        );
        // A missing key reads as its zero default: no id, no name, no title.
        assert_eq!(
            row("<GroupName>East</GroupName>").unwrap(),
            Some(ActiveMembership {
                group_id: Uuid::nil(),
                group_name: "East".to_owned(),
                group_title: String::new(),
                group_powers: 0,
            })
        );
        // The absent result carries no membership at all.
        assert_eq!(active_membership(&FieldMap::new()).unwrap(), None);
        assert_eq!(
            active_membership(
                &ferroan_http::parse_xml_response(
                    "<?xml version=\"1.0\"?><ServerResponse><RESULT>NULL</RESULT></ServerResponse>"
                )
                .unwrap()
            )
            .unwrap(),
            None
        );
        // A null key is the missing key; a non-string id is refused.
        let nulls = FieldMap::from([(
            "RESULT".to_owned(),
            Field::Map(FieldMap::from([
                ("GroupID".to_owned(), Field::Null),
                ("GroupPowers".to_owned(), Field::Null),
            ])),
        )]);
        assert_eq!(
            active_membership(&nulls).unwrap(),
            Some(ActiveMembership {
                group_id: Uuid::nil(),
                group_name: String::new(),
                group_title: String::new(),
                group_powers: 0,
            })
        );
        let typed = FieldMap::from([(
            "RESULT".to_owned(),
            Field::Map(FieldMap::from([("GroupID".to_owned(), Field::Int(1))])),
        )]);
        assert!(matches!(
            active_membership(&typed),
            Err(GridError::InvalidReply)
        ));
    }

    fn groups() -> Config {
        Config::parse("[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Remote Service Connector\n").unwrap()
    }

    #[tokio::test]
    async fn disabled_groups_and_missing_connectors_supply_no_memberships() {
        assert!(matches!(
            GroupsClient::from_config(&groups()),
            Err(RegionConfigError::Value {
                key: "GroupsServerURI",
                ..
            })
        ));
        let without_connector =
            Config::parse("[Groups]\nEnabled=true\nModule=Groups Module V2").unwrap();
        assert!(
            GroupsClient::from_config(&without_connector)
                .unwrap()
                .memberships(Uuid::nil())
                .await
                .unwrap()
                .is_empty()
        );
        for (section, key, val) in [
            ("Groups", "Enabled", "false"),
            ("Groups", "Module", "Default"),
            ("Groups", "ServicesConnectorModule", "unknown"),
            ("Groups", "ServicesConnectorModule", ""),
            ("Modules", "Setup_GroupsModule", "disabled"),
            (
                "Modules",
                "Setup_GroupsServiceRemoteConnectorModule",
                "disabled",
            ),
        ] {
            let mut config = groups();
            config.set(section, key, val);
            let source = GroupsClient::from_config(&config).unwrap();
            assert!(source.memberships(Uuid::nil()).await.unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn enabled_unsupported_membership_sources_refuse_region_startup() {
        for (module, connector, setup) in [
            (
                "Groups Module V2",
                Some("Groups HG Service Connector"),
                "Setup_GroupsServiceHGConnectorModule",
            ),
            (
                "GroupsModule",
                Some("XmlRpcGroupsServicesConnector"),
                "Setup_XmlRpcGroupsServicesConnectorModule",
            ),
            (
                "GroupsModule",
                None,
                "Setup_XmlRpcGroupsServicesConnectorModule",
            ),
        ] {
            let mut config =
                Config::parse("[Groups]\nEnabled=true\nGroupsServerURI=http://groups.invalid")
                    .unwrap();
            config.set("Groups", "Module", module);
            if let Some(name) = connector {
                config.set("Groups", "ServicesConnectorModule", name);
            }
            // Disabling the Remote connector must not hide the selected HG or XML-RPC service.
            config.set(
                "Modules",
                "Setup_GroupsServiceRemoteConnectorModule",
                "disabled",
            );
            assert!(
                matches!(
                    GroupsClient::from_config(&config),
                    Err(RegionConfigError::Value {
                        key: "ServicesConnectorModule",
                        ..
                    })
                ),
                "{module} {connector:?}"
            );
            config.set("Modules", setup, "disabled");
            let source = GroupsClient::from_config(&config).unwrap();
            assert!(source.memberships(Uuid::nil()).await.unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn membership_redirect_reports_the_original_status() {
        use axum::{Router, response::Redirect, routing::post};
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = groups();
        config.set(
            "Groups",
            "GroupsServerURI",
            &format!("http://{}", socket.local_addr().unwrap()),
        );
        let app = Router::new().route(
            "/groups",
            post(|| async { Redirect::temporary("/elsewhere") }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        let result = GroupsClient::from_config(&config)
            .unwrap()
            .memberships(Uuid::nil())
            .await;
        task.abort();
        assert!(matches!(
            result,
            Err(GridError::Http(ferroan_http::HttpError::Status {
                status: 307
            }))
        ));
    }

    #[tokio::test]
    async fn authenticated_request_uses_the_configured_path_and_both_credentials() {
        use axum::{Router, http::StatusCode, routing::post};
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = groups();
        config.set(
            "Groups",
            "GroupsServerURI",
            &format!("http://{}/private/", socket.local_addr().unwrap()),
        );
        let key = Uuid::new_v4().to_string();
        let user = Uuid::new_v4().to_string();
        let password = Uuid::new_v4().to_string();
        config.set("Network", "AuthType", "None");
        config.set("Groups", "AuthType", "BasicHttpAuthentication");
        config.set("Network", "HttpAuthUsername", &user);
        config.set("Groups", "HttpAuthPassword", &password);
        config.set("Groups", "SecretKey", &key);
        let auth = format!("Basic {}", STANDARD.encode(format!("{user}:{password}")));
        let agent = Uuid::new_v4();
        let app = Router::new().route(
            "/private/groups",
            post(move |headers: HeaderMap, body: String| async move {
                if headers
                    .get("x-opensim-groups-key")
                    .and_then(|v| v.to_str().ok())
                    == Some(&key)
                    && headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&auth)
                    && body
                        == format!(
                            "AgentID={agent}&ALL=true&RequestingAgentID={}&METHOD=GETMEMBERSHIP",
                            Uuid::nil()
                        )
                {
                    (StatusCode::OK, OWNER)
                } else {
                    (StatusCode::FORBIDDEN, "")
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        let client = GroupsClient::from_config(&config).unwrap();
        let result = client.memberships(agent).await;
        task.abort();
        assert_eq!(
            result.unwrap(),
            BTreeMap::from([(Uuid::from_u128(10), u64::MAX)])
        );
    }

    /// The rule the pin's `UInt64.Parse` answers, case by case. The last three
    /// blocks were measured rather than assumed (Q577): .NET 10.0.15 on this
    /// host, `ulong.TryParse` under `NumberStyles.Integer`, invariant culture
    /// and under en-US, ar-SA, hi-IN, th-TH, fa-IR and de-DE, which refused the
    /// same shapes in every one of them.
    #[test]
    fn power_text_follows_uint64_try_parse() {
        assert_eq!(parse_powers(" 8 "), Some(8));
        assert_eq!(parse_powers("8\t"), Some(8));
        assert_eq!(parse_powers("+8"), Some(8));
        assert_eq!(parse_powers(" +8"), Some(8));
        assert_eq!(parse_powers("-0"), Some(0));
        assert_eq!(parse_powers("-00"), Some(0));
        assert_eq!(parse_powers("-1"), None);
        assert_eq!(parse_powers("+ 8"), None);
        assert_eq!(parse_powers("nope"), None);
        assert_eq!(parse_powers(""), None);
        // The digits are ASCII only: no culture's Unicode digit shapes parse.
        assert_eq!(parse_powers("\u{661}\u{662}\u{663}"), None);
        assert_eq!(parse_powers("\u{6f5}"), None);
        assert_eq!(parse_powers("\u{967}\u{968}\u{969}"), None);
        assert_eq!(parse_powers("\u{ff11}\u{ff12}\u{ff13}"), None);
        // The trim is ASCII whitespace and nothing else, so a digit behind
        // NBSP or FIGURE SPACE is not read.
        assert_eq!(parse_powers("\u{b}8"), Some(8));
        assert_eq!(parse_powers("8\u{c}"), Some(8));
        assert_eq!(parse_powers("\u{a0}8"), None);
        assert_eq!(parse_powers("\u{2007}8"), None);
        // A run past `u64::MAX` refuses; the parse does not saturate.
        assert_eq!(parse_powers("18446744073709551615"), Some(u64::MAX));
        assert_eq!(parse_powers("18446744073709551616"), None);
        assert_eq!(parse_powers("99999999999999999999"), None);
        // Leading zeros are no shape of their own; an inner space is not read.
        assert_eq!(parse_powers("000000000000000000008"), Some(8));
        assert_eq!(parse_powers("8 8"), None);
    }

    struct Scratch {
        dir: ferroan_testkit::TempDir,
    }

    impl Scratch {
        fn new() -> Self {
            Self {
                dir: ferroan_testkit::TempDir::new("ferroan-q86"),
            }
        }

        fn groups(&self, name: &str) -> std::path::PathBuf {
            let dest = self.dir.path().join(name);
            std::fs::copy(fixture("db/sqlite/os_groups_Store.db"), &dest).unwrap();
            dest
        }

        fn land(&self) -> std::path::PathBuf {
            let dest = self.dir.path().join("OpenSim.db");
            std::fs::copy(fixture("regionstore/objects.db"), &dest).unwrap();
            dest
        }
    }

    fn fixture(path: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(path)
    }

    fn connection(path: &std::path::Path) -> String {
        format!("Data Source={};Version=3", path.display())
    }

    /// Provider from DatabaseService, connection and realm from Groups, as SQLiteStandalone.ini does.
    fn local_ini(connection: &str) -> Config {
        let mut config = Config::parse(
            "[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Local Service Connector\n",
        )
        .unwrap();
        config.set(
            "DatabaseService",
            "StorageProvider",
            "OpenSim.Data.SQLite.dll",
        );
        config.set("Groups", "ConnectionString", connection);
        config.set("Groups", "Realm", "os_groups");
        config
    }

    async fn apply_sql(path: &std::path::Path, sql: &str) {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(false),
            )
            .await
            .unwrap();
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    fn captured_map(xml: &str) -> BTreeMap<Uuid, u64> {
        memberships(&ferroan_http::parse_xml_response(xml).unwrap()).unwrap()
    }

    /// One recorded agent of the Pin10 membership recording: what the pinned
    /// C# answers locally for the seeded store, and what the pinned remote
    /// connector posts and reads back over the wire.
    struct RecordedAgent {
        agent: Uuid,
        label: String,
        local: Option<ActiveMembership>,
        request: String,
        response: String,
        parsed: Option<ActiveMembership>,
    }

    impl RecordedAgent {
        fn from_value(value: &serde_json::Value) -> Self {
            let membership = |row: &serde_json::Value| {
                if row.is_null() {
                    None
                } else {
                    Some(ActiveMembership {
                        group_id: row["group_id"].as_str().unwrap().parse().unwrap(),
                        group_name: row["group_name"].as_str().unwrap().to_owned(),
                        group_title: row["group_title"].as_str().unwrap().to_owned(),
                        group_powers: row["group_powers"].as_str().unwrap().parse().unwrap(),
                    })
                }
            };
            Self {
                agent: value["agent"].as_str().unwrap().parse().unwrap(),
                label: value["label"].as_str().unwrap().to_owned(),
                local: membership(&value["local"]),
                request: value["remote"]["request"].as_str().unwrap().to_owned(),
                response: value["remote"]["response"].as_str().unwrap().to_owned(),
                parsed: membership(&value["remote"]["parsed"]),
            }
        }
    }

    /// The recording `cargo xtask groups membership-generate` takes at the
    /// pin: the three seed agents' active-membership answers, Local and
    /// Remote, with the request and reply bytes of the wire read.
    fn membership_recording() -> Vec<RecordedAgent> {
        let recording: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/group-memberships/active-membership.json"
        ))
        .unwrap();
        assert!(recording["pin"].as_str().unwrap().starts_with("7dbaf74dd6"));
        recording["agents"]
            .as_array()
            .unwrap()
            .iter()
            .map(RecordedAgent::from_value)
            .collect()
    }

    #[tokio::test]
    async fn local_group_record_follows_the_seeded_row() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        apply_sql(
            &db,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        let east = Uuid::from_u128(10);
        let west = Uuid::from_u128(11);
        assert!(client.group_exists(east).await);
        assert!(client.group_exists(west).await);
        assert!(!client.group_exists(Uuid::from_u128(99)).await);
        assert!(!client.group_exists(Uuid::nil()).await);
        assert!(!GroupsClient::default().group_exists(east).await);
    }

    #[tokio::test]
    async fn the_active_membership_reads_the_seeded_store() {
        let recording = membership_recording();
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        apply_sql(
            &db,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        let east = Uuid::from_u128(10);
        assert!(client.registered());
        assert!(client.notices_enabled());
        // Every recorded agent reads what the pinned C# answered for this
        // seed: the member gets East as Member with 33,554,440, and the
        // owner and the non-member hold no principal row, so both answer no
        // active group.
        for recorded in &recording {
            assert_eq!(
                client.active_membership(recorded.agent).await.unwrap(),
                recorded.local,
                "agent {} ({})",
                recorded.agent,
                recorded.label
            );
        }
        // With a principal row agent two reads East as an owner. The owners
        // role's stored mask is zero and its holders get every bit, the
        // `owner.xml` capture's 18,446,744,073,709,551,615. This state is
        // past the recorded seed, so it stays a Ferroan-side check.
        apply_sql(
            &db,
            "INSERT INTO os_groups_principals(PrincipalID,ActiveGroupID)
             VALUES ('00000000-0000-0000-0000-000000000002','00000000-0000-0000-0000-00000000000a')",
        )
        .await;
        assert_eq!(
            client.active_membership(Uuid::from_u128(2)).await.unwrap(),
            Some(ActiveMembership {
                group_id: east,
                group_name: "East".to_owned(),
                group_title: "Owner".to_owned(),
                group_powers: u64::MAX,
            })
        );
        // The shipped default registers nothing and answers no membership.
        let shipped = GroupsClient::default();
        assert!(!shipped.registered());
        assert!(shipped.notices_enabled());
        assert_eq!(
            shipped.active_membership(Uuid::from_u128(1)).await.unwrap(),
            None
        );
    }

    #[test]
    fn notices_enabled_follows_the_config() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        let mut config = local_ini(&connection(&db));
        config.set("Groups", "NoticesEnabled", "false");
        let client = GroupsClient::from_config(&config).unwrap();
        assert!(client.registered());
        assert!(!client.notices_enabled());
        config.set("Groups", "NoticesEnabled", "true");
        assert!(
            GroupsClient::from_config(&config)
                .unwrap()
                .notices_enabled()
        );
        // The gates short-circuit before the key is read: a disabled module
        // with junk notices text neither registers nor errors.
        config.set("Groups", "Enabled", "false");
        config.set("Groups", "NoticesEnabled", "not-a-bool");
        let client = GroupsClient::from_config(&config).unwrap();
        assert!(!client.registered());
        assert!(client.notices_enabled());
        // Past the gates, junk notices text refuses the region's startup.
        let mut config = local_ini(&connection(&db));
        config.set("Groups", "NoticesEnabled", "not-a-bool");
        assert!(GroupsClient::from_config(&config).is_err());
    }

    #[tokio::test]
    async fn remote_active_membership_posts_the_same_agent_twice() {
        use axum::{Router, http::StatusCode, routing::post};
        let recording = membership_recording();
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = Config::parse(
            "[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Remote Service Connector\n",
        )
        .unwrap();
        config.set(
            "Groups",
            "GroupsServerURI",
            &format!("http://{}/", socket.local_addr().unwrap()),
        );
        // The server answers each recorded request with its recorded reply,
        // and captures what the reader actually posted.
        let posts: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let posts_to_handler = std::sync::Arc::clone(&posts);
        let replies: Vec<(String, String)> = recording
            .iter()
            .map(|recorded| (recorded.request.clone(), recorded.response.clone()))
            .collect();
        let app = Router::new().route(
            "/groups",
            post(move |body: String| {
                let posts = std::sync::Arc::clone(&posts_to_handler);
                let replies = replies.clone();
                async move {
                    posts.lock().unwrap().push(body.clone());
                    match replies.iter().find(|(request, _)| *request == body) {
                        Some((_, response)) => (StatusCode::OK, response.clone()),
                        None => (
                            StatusCode::OK,
                            "<?xml version=\"1.0\"?><ServerResponse><RESULT>NULL</RESULT></ServerResponse>"
                                .to_owned(),
                        ),
                    }
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        let client = GroupsClient::from_config(&config).unwrap();
        // Every recorded agent reads back what the pinned C# connector read,
        // the member's East membership and the two NULL answers alike.
        for recorded in &recording {
            assert_eq!(
                client.active_membership(recorded.agent).await.unwrap(),
                recorded.parsed,
                "agent {} ({})",
                recorded.agent,
                recorded.label
            );
        }
        // The bytes the reader posted are the bytes the pinned connector
        // posted: the same agent as both AgentID and RequestingAgentID,
        // METHOD last, one request per agent in the recording's order.
        let posted: Vec<String> = recording
            .iter()
            .map(|recorded| recorded.request.clone())
            .collect();
        assert_eq!(*posts.lock().unwrap(), posted);
        task.abort();
    }

    #[tokio::test]
    async fn remote_getgroup_posts_the_zero_requesting_agent() {
        use axum::{Router, http::StatusCode, routing::post};
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = Config::parse(
            "[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Remote Service Connector\n",
        )
        .unwrap();
        config.set(
            "Groups",
            "GroupsServerURI",
            &format!("http://{}/", socket.local_addr().unwrap()),
        );
        let east = Uuid::from_u128(10);
        let app = Router::new().route(
            "/groups",
            post(move |body: String| async move {
                let expected = format!(
                    "GroupID={east}&RequestingAgentID={}&METHOD=GETGROUP",
                    Uuid::nil()
                );
                if body == expected {
                    (
                        StatusCode::OK,
                        format!(
                            "<?xml version=\"1.0\"?><ServerResponse><RESULT type=\"List\"><GroupID>{east}</GroupID><Name>East</Name></RESULT></ServerResponse>"
                        ),
                    )
                } else {
                    (
                        StatusCode::OK,
                        "<?xml version=\"1.0\"?><ServerResponse><RESULT>NULL</RESULT></ServerResponse>"
                            .to_owned(),
                    )
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        let client = GroupsClient::from_config(&config).unwrap();
        assert!(client.group_exists(east).await);
        assert!(!client.group_exists(Uuid::from_u128(99)).await);
        assert!(!client.group_exists(Uuid::nil()).await);
        task.abort();
    }

    #[tokio::test]
    async fn local_memberships_match_the_pin8_store() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        apply_sql(
            &db,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        assert_eq!(
            client.memberships(Uuid::from_u128(1)).await.unwrap(),
            captured_map(MEMBER)
        );
        assert_eq!(
            client.memberships(Uuid::from_u128(2)).await.unwrap(),
            captured_map(OWNER)
        );
        assert_eq!(
            client.memberships(Uuid::from_u128(3)).await.unwrap(),
            captured_map(NONMEMBER)
        );
    }

    #[tokio::test]
    async fn local_memberships_paint_the_captured_overlay() {
        let scratch = Scratch::new();
        let groups = scratch.groups("groups.db");
        apply_sql(
            &groups,
            include_str!("../../../fixtures/parcel-overlay/membership.sql"),
        )
        .await;
        let land = scratch.land();
        apply_sql(
            &land,
            include_str!("../../../fixtures/regionstore/parcels.sql"),
        )
        .await;
        apply_sql(
            &land,
            include_str!("../../../fixtures/parcel-overlay/home-region.sql"),
        )
        .await;
        let owner = uuid::uuid!("4f0c8d2e-7a51-4b8e-9c3d-2e6f1a0b7c55");
        let member = uuid::uuid!("8c4e1a70-2b59-4d6f-9e13-5a7c0d8b2f44");
        let home = uuid::uuid!("6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01");
        let map =
            ferroan_scene::parcels::open_parcels(Some(&connection(&land)), home, [256, 256], owner)
                .await
                .unwrap();
        let client = GroupsClient::from_config(&local_ini(&connection(&groups))).unwrap();
        let member_groups = client.memberships(member).await.unwrap();
        let owner_groups = client.memberships(owner).await.unwrap();
        let other = client.memberships(Uuid::from_u128(99)).await.unwrap();
        assert!(member_groups.contains_key(&Uuid::from_u128(3)));
        assert!(owner_groups.is_empty());
        assert!(other.is_empty());
        assert_overlay(
            &map,
            member,
            |group| member_groups.contains_key(&group),
            &std::fs::read(fixture("parcel-overlay/parcel-multi-member.bin")).unwrap(),
        );
        assert_overlay(
            &map,
            owner,
            |group| owner_groups.contains_key(&group),
            &std::fs::read(fixture("parcel-overlay/parcel-multi-owner.bin")).unwrap(),
        );
    }

    fn assert_overlay(
        map: &ferroan_scene::parcels::ParcelMap,
        agent: Uuid,
        is_member: impl Fn(Uuid) -> bool,
        raw: &[u8],
    ) {
        assert_eq!(raw.len(), 4 * 1030);
        let mut packets = map.overlay(agent, is_member);
        for (index, body) in raw.as_chunks::<1030>().0.iter().enumerate() {
            let packet = packets.next().unwrap();
            assert_eq!(packet.sequence_id as usize, index);
            assert_eq!(&body[..4], &packet.sequence_id.to_le_bytes());
            assert_eq!(&body[4..6], &1024u16.to_le_bytes());
            assert_eq!(&body[6..], &packet.data);
        }
        assert!(packets.next().is_none());
    }

    #[tokio::test]
    async fn groups_connection_overrides_the_database_service() {
        let scratch = Scratch::new();
        let seeded = scratch.groups("seeded.db");
        let empty = scratch.groups("empty.db");
        apply_sql(
            &seeded,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        let mut config = Config::parse(
            "[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Local Service Connector\n",
        )
        .unwrap();
        config.set(
            "DatabaseService",
            "StorageProvider",
            "OpenSim.Data.MySQL.dll",
        );
        config.set("DatabaseService", "ConnectionString", &connection(&empty));
        config.set("Groups", "StorageProvider", "OpenSim.Data.SQLite.dll");
        config.set("Groups", "ConnectionString", &connection(&seeded));
        let client = GroupsClient::from_config(&config).unwrap();
        assert_eq!(
            client.memberships(Uuid::from_u128(1)).await.unwrap(),
            captured_map(MEMBER)
        );
    }

    #[tokio::test]
    async fn local_connector_refuses_a_missing_or_non_sqlite_store() {
        let mut config = Config::parse(
            "[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Local Service Connector\n",
        )
        .unwrap();
        assert!(matches!(
            GroupsClient::from_config(&config),
            Err(RegionConfigError::Value {
                key: "StorageProvider",
                ..
            })
        ));
        config.set("Groups", "StorageProvider", "OpenSim.Data.MySQL.dll");
        config.set(
            "Groups",
            "ConnectionString",
            "Server=db.invalid;Database=opensim;",
        );
        assert!(matches!(
            GroupsClient::from_config(&config),
            Err(RegionConfigError::Value {
                key: "StorageProvider",
                ..
            })
        ));
        config.set("Groups", "StorageProvider", "OpenSim.Data.SQLite.dll");
        config.set("Groups", "ConnectionString", "");
        assert!(matches!(
            GroupsClient::from_config(&config),
            Err(RegionConfigError::Value {
                key: "ConnectionString",
                ..
            })
        ));
        config.set(
            "Groups",
            "ConnectionString",
            "Server=db.invalid;Database=opensim;",
        );
        assert!(matches!(
            GroupsClient::from_config(&config),
            Err(RegionConfigError::Value {
                key: "ConnectionString",
                ..
            })
        ));
        config.set(
            "Groups",
            "ConnectionString",
            "Data Source=groups.db;Version=3",
        );
        config.set("Groups", "Realm", "custom");
        assert!(matches!(
            GroupsClient::from_config(&config),
            Err(RegionConfigError::Value { key: "Realm", .. })
        ));
        config.set(
            "Modules",
            "Setup_GroupsServiceLocalConnectorModule",
            "disabled",
        );
        let source = GroupsClient::from_config(&config).unwrap();
        assert!(source.memberships(Uuid::nil()).await.unwrap().is_empty());

        let missing_dir = ferroan_testkit::TempDir::new("ferroan-q86-missing");
        let missing = missing_dir.path().join("missing.db");
        let client = GroupsClient::from_config(&local_ini(&connection(&missing))).unwrap();
        assert!(matches!(
            client.memberships(Uuid::nil()).await,
            Err(GridError::Store(_))
        ));
    }

    #[tokio::test]
    async fn local_store_skips_a_missing_group_and_an_unparsable_mask() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        let agent = Uuid::from_u128(0xbb);
        let masks = Uuid::from_u128(0x100);
        let gone = Uuid::from_u128(0x101);
        let titled = Uuid::from_u128(0x102);
        let negative = Uuid::from_u128(0x103);
        let eight = Uuid::from_u128(0x104);
        let junk = Uuid::from_u128(0x105);
        let four = Uuid::from_u128(0x106);
        let sql = format!(
            "INSERT INTO os_groups_groups(GroupID, Name, OwnerRoleID) VALUES
                ('{masks}', 'masks', '00000000-0000-0000-0000-000000000000'),
                ('{titled}', 'titled', 'not-a-uuid');
             INSERT INTO os_groups_roles(GroupID, RoleID, Name, Powers) VALUES
                ('{masks}', '{negative}', 'negative', -1),
                ('{masks}', '{eight}', 'eight', 8),
                ('{masks}', '{junk}', 'junk', 'nope'),
                ('{titled}', '{four}', 'four', 4);
             INSERT INTO os_groups_membership(GroupID, PrincipalID, SelectedRoleID) VALUES
                ('{masks}', '{agent}', '{eight}'),
                ('{gone}', '{agent}', '00000000-0000-0000-0000-000000000000'),
                ('{titled}', '{agent}', '{four}');
             INSERT INTO os_groups_rolemembership(GroupID, RoleID, PrincipalID) VALUES
                ('{masks}', '{negative}', '{agent}'),
                ('{masks}', '{eight}', '{agent}'),
                ('{masks}', '{junk}', '{agent}'),
                ('{titled}', '{four}', '{agent}');"
        );
        apply_sql(&db, &sql).await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        assert_eq!(
            client.memberships(agent).await.unwrap(),
            BTreeMap::from([(masks, 8), (titled, 4)])
        );
    }

    #[tokio::test]
    async fn an_uppercase_principal_id_is_not_a_membership() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        apply_sql(
            &db,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        let agent = Uuid::from_u128(0xcc);
        let stored = agent.to_string().to_ascii_uppercase();
        apply_sql(
            &db,
            &format!(
                "INSERT INTO os_groups_membership(GroupID, PrincipalID, SelectedRoleID)
                 VALUES ('00000000-0000-0000-0000-00000000000a', '{stored}', '00000000-0000-0000-0000-000000000000')"
            ),
        )
        .await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        assert!(client.memberships(agent).await.unwrap().is_empty());
    }

    #[test]
    fn uuid_text_follows_try_parse() {
        let east = Uuid::from_u128(0xa);
        assert_eq!(parse_uuid(" 00000000-0000-0000-0000-00000000000a"), east);
        assert_eq!(parse_uuid("00000000-0000-0000-0000-00000000000a "), east);
        assert_eq!(parse_uuid("0000000000000000000000000000000a"), east);
        assert_eq!(parse_uuid("00000000-0000-0000-0000-00000000000A"), east);
        assert!(parse_uuid("junk").is_nil());
        assert!(parse_uuid("{00000000-0000-0000-0000-00000000000a}").is_nil());
        assert!(parse_uuid("urn:uuid:00000000-0000-0000-0000-00000000000a").is_nil());
        assert!(parse_uuid("\t00000000-0000-0000-0000-00000000000a").is_nil());
    }

    async fn seeded_member(extra: &str) -> BTreeMap<Uuid, u64> {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        apply_sql(
            &db,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        if !extra.is_empty() {
            apply_sql(&db, extra).await;
        }
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        client.memberships(Uuid::from_u128(1)).await.unwrap()
    }

    fn assert_pin8_member(map: &BTreeMap<Uuid, u64>) {
        assert_eq!(map, &captured_map(MEMBER));
        assert_eq!(map[&Uuid::from_u128(0xa)], 33_554_440);
        assert_eq!(map[&Uuid::from_u128(0xb)], 0);
    }

    #[tokio::test]
    async fn a_junk_group_id_row_is_skipped() {
        let member = "00000000-0000-0000-0000-000000000001";
        let junk_membership = format!(
            "INSERT INTO os_groups_membership(GroupID, PrincipalID, SelectedRoleID)
             VALUES ('junk', '{member}', '00000000-0000-0000-0000-000000000000')"
        );
        let junk_held = format!(
            "INSERT INTO os_groups_rolemembership(GroupID, RoleID, PrincipalID)
             VALUES ('junk', '00000000-0000-0000-0000-000000000000', '{member}')"
        );
        assert_pin8_member(&seeded_member(&junk_membership).await);
        assert_pin8_member(&seeded_member(&junk_held).await);
        assert_pin8_member(&seeded_member(&format!("{junk_membership}; {junk_held}")).await);

        let padded = format!(
            "UPDATE os_groups_membership SET GroupID = ' 00000000-0000-0000-0000-00000000000a'
             WHERE GroupID = '00000000-0000-0000-0000-00000000000a' AND PrincipalID = '{member}'"
        );
        assert_pin8_member(&seeded_member(&padded).await);

        let braced = format!(
            "UPDATE os_groups_membership SET GroupID = '{{00000000-0000-0000-0000-00000000000a}}'
             WHERE GroupID = '00000000-0000-0000-0000-00000000000a' AND PrincipalID = '{member}'"
        );
        let map = seeded_member(&braced).await;
        assert_eq!(map, BTreeMap::from([(Uuid::from_u128(0xb), 0)]));
    }

    #[tokio::test]
    async fn a_second_group_batch_is_read() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        let agent = Uuid::from_u128(0xaa);
        let count = 501;
        let mut groups_sql = String::from("INSERT INTO os_groups_groups(GroupID, Name) VALUES ");
        let mut members_sql = String::from(
            "INSERT INTO os_groups_membership(GroupID, PrincipalID, SelectedRoleID) VALUES ",
        );
        for n in 1..=count {
            let id = format!("00000000-0000-4000-8000-{n:012x}");
            if n > 1 {
                groups_sql.push(',');
                members_sql.push(',');
            }
            groups_sql.push_str(&format!("('{id}','batch-{n}')"));
            members_sql.push_str(&format!(
                "('{id}','{agent}','00000000-0000-0000-0000-000000000000')"
            ));
        }
        let last = format!("00000000-0000-4000-8000-{count:012x}");
        let roles_sql = format!(
            "INSERT INTO os_groups_roles(GroupID, RoleID, Name, Powers) VALUES
                ('{last}', '00000000-0000-0000-0000-000000000001', 'Land', 8);
             INSERT INTO os_groups_rolemembership(GroupID, RoleID, PrincipalID) VALUES
                ('{last}', '00000000-0000-0000-0000-000000000001', '{agent}')"
        );
        apply_sql(&db, &groups_sql).await;
        apply_sql(&db, &members_sql).await;
        apply_sql(&db, &roles_sql).await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        let map = client.memberships(agent).await.unwrap();
        let last_id = last.parse::<Uuid>().unwrap();
        assert_eq!(map.len(), count);
        assert_eq!(map[&last_id], 8);
        assert!(
            map.iter()
                .all(|(id, powers)| *id == last_id || *powers == 0)
        );
    }

    #[tokio::test]
    async fn more_than_4096_membership_rows_are_refused() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        let agent = Uuid::from_u128(0xdd);
        let mut sql = String::from(
            "INSERT INTO os_groups_membership(GroupID, PrincipalID, SelectedRoleID) VALUES ",
        );
        for n in 1..=4097 {
            if n > 1 {
                sql.push(',');
            }
            sql.push_str(&format!(
                "('00000000-0000-4000-8000-{n:012x}','{agent}','00000000-0000-0000-0000-000000000000')"
            ));
        }
        apply_sql(&db, &sql).await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        assert!(matches!(
            client.memberships(agent).await,
            Err(GridError::Store(_))
        ));
        assert!(ferroan_diag::render().contains("groups.membership-rows"));
    }

    #[tokio::test]
    async fn more_than_4096_group_rows_are_refused() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        apply_sql(
            &db,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        apply_sql(
            &db,
            "CREATE TABLE os_groups_groups_open AS SELECT * FROM os_groups_groups;
             DROP TABLE os_groups_groups;
             ALTER TABLE os_groups_groups_open RENAME TO os_groups_groups;
             INSERT INTO os_groups_groups (GroupID, Name, OwnerRoleID)
             SELECT '00000000-0000-0000-0000-00000000000a', 'dup-' || n, '00000000-0000-0000-0000-000000000000'
             FROM (WITH RECURSIVE seq(n) AS (
                 SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 4096
             ) SELECT n FROM seq);",
        )
        .await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        assert!(matches!(
            client.memberships(Uuid::from_u128(1)).await,
            Err(GridError::Store(_))
        ));
        assert!(ferroan_diag::render().contains("groups.membership-rows"));
    }

    /// How many times a limit id has refused in this process, read from
    /// `ferroan_diag::metrics()` — the same shape as the services groups tests'
    /// helper (`crates/ferroan-services/src/groups/tests.rs`).
    fn limit_hits(id: &str) -> u64 {
        ferroan_diag::metrics()
            .lines()
            .find(|line| {
                line.contains(&format!("limit=\"{id}\"")) && line.contains("action=\"refuse\"")
            })
            .and_then(|line| line.rsplit_once(' '))
            .and_then(|(_, count)| count.parse().ok())
            .unwrap_or(0)
    }

    /// The two tests below are the only ones in this crate that move the
    /// `groups.column-bytes` counter, and libtest runs their bodies in parallel
    /// against one process-global diagnostics state, so they share this mutex:
    /// a refusal from one landing between another's `before` snapshot and its
    /// re-read would satisfy the counter delta even when that read never
    /// reported. Each holds the guard for its whole body.
    ///
    /// The rendered ring is not evidence for either: `ferroan_diag` logs at most
    /// one line per id per `RATE_INTERVAL` (60 s, `crates/ferroan-diag/src/lib.rs`
    /// 27) and counts the rest as suppressed without logging them (`take_log`,
    /// 479-505), while `count_hit` (474-477) runs before that check in
    /// `finish_record` (442-458) and always increments. So the second refusal of
    /// the pair leaves no line to find, which is why both tests read the counter.
    static COLUMN_BYTES_SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
        std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

    #[tokio::test]
    async fn a_ten_megabyte_role_id_is_refused() {
        let _serial = COLUMN_BYTES_SERIAL.lock().await;
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        apply_sql(
            &db,
            include_str!("../../../fixtures/group-memberships/seed.sql"),
        )
        .await;
        let mut role_id = String::from("00000000-0000-0000-0000-000000000010");
        role_id.extend(std::iter::repeat_n('a', 10 * 1024 * 1024));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&db)
                    .create_if_missing(false),
            )
            .await
            .unwrap();
        sqlx::query(
            "UPDATE os_groups_roles SET RoleID = ? WHERE GroupID = '00000000-0000-0000-0000-00000000000a' AND Name = 'Land'",
        )
        .bind(&role_id)
        .execute(&pool)
        .await
        .unwrap();
        ferroan_db::close_sqlx_pool(&pool).await;
        drop(role_id);
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        let before = limit_hits(ferroan_diag::GROUPS_COLUMN_BYTES);
        let read = client.memberships(Uuid::from_u128(1)).await;
        assert!(
            matches!(read, Err(GridError::Store(_))),
            "a 10 MiB selected value refuses: {read:?}"
        );
        assert!(
            limit_hits(ferroan_diag::GROUPS_COLUMN_BYTES) > before,
            "the refusal reports through groups.column-bytes"
        );
    }

    // ------------------------------------------------------------- Q577 fuzz

    /// splitmix64 — the deterministic generator the services groups fuzz
    /// (`crates/ferroan-services/tests/groups_fuzz.rs`) uses; a fixed seed
    /// makes every round reproducible, and the round counts below are fixed.
    struct FuzzRng(u64);

    impl FuzzRng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// The edge-case text corpus: the `UUID.TryParse` spellings the pin's
    /// probes pin, integer text the plugin's integer read answers, `LIKE`
    /// metacharacters and Unicode shapes. No raw control character XML 1.0
    /// forbids: `xml_text` drops them, and the pin's reader would never show
    /// one to the connector.
    fn fuzz_corpus() -> &'static [&'static str] {
        &[
            "",
            " ",
            "  padded  ",
            "00000000-0000-0000-0000-000000000000",
            "00000000-0000-0000-0000-00000000000a",
            "0000000000000000000000000000000a",
            "00000000-0000-0000-0000-00000000000A",
            "{00000000-0000-0000-0000-00000000000a}",
            "urn:uuid:00000000-0000-0000-0000-00000000000a",
            "\t00000000-0000-0000-0000-00000000000a",
            " 00000000-0000-0000-0000-00000000000a",
            "00000000-0000-000-0000-00000000000a",
            "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz",
            "not-a-uuid",
            "0",
            "-1",
            "+7",
            "18446744073709551615",
            "18446744073709551616",
            "-0",
            " 8 ",
            "8\t",
            "abc",
            "1.5",
            "12abc",
            "١٢٣",
            "%",
            "_",
            "\\",
            "a'b\"c&d<e>f",
            "café",
            "𝄞",
            "line\nbreak",
            "NULL",
        ]
    }

    /// Escape text for XML element content, dropping the control characters
    /// XML 1.0 forbids (other than tab, line feed and carriage return).
    fn xml_text(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
                c => out.push(c),
            }
        }
        out
    }

    /// One junk id text: a spelling of a seeded `Uuid`, unique per round by
    /// the row counter, from the corpus or the seeded draw.
    fn junk_id(rng: &mut FuzzRng, id: Uuid, counter: usize) -> String {
        let dashed = id.to_string();
        match rng.below(9) {
            0 => dashed.to_ascii_uppercase(),
            1 => id.as_simple().to_string(),
            2 => format!(" {dashed}"),
            3 => format!("  {dashed}  "),
            4 => format!("{{{dashed}}}"),
            5 => format!("urn:uuid:{dashed}"),
            6 => format!("{}-{}-{}", &dashed[..9], &dashed[10..20], counter),
            7 => {
                let mut chars: Vec<char> = dashed.chars().collect();
                chars[30] = 'z';
                chars.into_iter().collect()
            }
            _ => format!("{}-q577-{counter:04}", rng.pick_corpus()),
        }
    }

    impl FuzzRng {
        fn pick_corpus(&mut self) -> &'static str {
            let corpus = fuzz_corpus();
            corpus[(self.next() as usize) % corpus.len()]
        }

        fn uuid(&mut self) -> Uuid {
            let hi = self.next();
            let lo = self.next();
            let mut bytes = [0u8; 16];
            bytes[0..8].copy_from_slice(&hi.to_be_bytes());
            bytes[8..16].copy_from_slice(&lo.to_be_bytes());
            bytes[6] = (bytes[6] & 0x0f) | 0x40;
            bytes[8] = (bytes[8] & 0x3f) | 0x80;
            Uuid::from_bytes(bytes)
        }
    }

    /// Escape text for a SQL literal: single quotes double, as every
    /// statement below builds its literals by hand.
    fn sql_text(text: &str) -> String {
        text.replace('\'', "''")
    }

    /// A generated `ServerResponse` document. `rows` non-empty shapes the
    /// document the way the pin's connector answers a membership read: a
    /// `RESULT` list of row maps, each with a lowercase dashed `GroupID` and
    /// decimal `GroupPowers`, plus the fixture's other fields. An empty
    /// `rows` draws one of the shapes the connector must refuse or skip: a
    /// missing, `NULL`, text or empty `RESULT`, a row that is not a map, a
    /// row with a missing, nested or junk `GroupID` or `GroupPowers`, or a
    /// document nested past the XML depth cap.
    fn fuzz_response(rng: &mut FuzzRng, rows: &[(Uuid, u64)]) -> String {
        if !rows.is_empty() {
            let mut out =
                String::from("<?xml version=\"1.0\"?><ServerResponse><RESULT type=\"List\">");
            for (index, (group, powers)) in rows.iter().enumerate() {
                out.push_str(&format!(
                    "<m-{index} type=\"List\"><Active>True</Active><GroupID>{group}</GroupID>\
                     <GroupName>q577</GroupName><GroupPowers>{powers}</GroupPowers>\
                     <GroupTitle>Member</GroupTitle></m-{index}>"
                ));
            }
            out.push_str("</RESULT></ServerResponse>");
            return out;
        }
        let mut out = String::from("<?xml version=\"1.0\"?><ServerResponse>");
        match rng.below(8) {
            0 => {}
            1 => out.push_str("<RESULT>NULL</RESULT>"),
            2 => out.push_str(&format!("<RESULT>{}</RESULT>", rng.pick_corpus())),
            3 => out.push_str("<RESULT type=\"List\"/>"),
            4 => {
                out.push_str("<RESULT type=\"List\"><m-0>");
                out.push_str(&xml_text(rng.pick_corpus()));
                out.push_str("</m-0></RESULT>");
            }
            5 => {
                out.push_str("<RESULT type=\"List\"><m-0 type=\"List\">");
                match rng.below(4) {
                    0 => {}
                    1 => out.push_str(&format!("<GroupID>{}</GroupID>", {
                        let id = rng.uuid();
                        xml_text(&junk_id(rng, id, 0))
                    })),
                    2 => out.push_str("<GroupID type=\"List\"><a>x</a></GroupID>"),
                    _ => out.push_str(&format!(
                        "<GroupPowers>{}</GroupPowers>",
                        xml_text(rng.pick_corpus())
                    )),
                }
                out.push_str("</m-0></RESULT>");
            }
            6 => {
                out.push_str("<RESULT type=\"List\">");
                let count = 1 + rng.below(3);
                for index in 0..count {
                    out.push_str(&format!("<m-{index} type=\"List\">"));
                    if rng.below(2) == 0 {
                        out.push_str(&format!("<GroupID>{}</GroupID>", {
                            let id = rng.uuid();
                            xml_text(&junk_id(rng, id, index as usize))
                        }));
                    }
                    if rng.below(2) == 0 {
                        out.push_str(&format!(
                            "<GroupPowers>{}</GroupPowers>",
                            xml_text(rng.pick_corpus())
                        ));
                    }
                    out.push_str(&format!(
                        "<GroupName>{}</GroupName>",
                        xml_text(rng.pick_corpus())
                    ));
                    out.push_str(&format!("</m-{index}>"));
                }
                out.push_str("</RESULT>");
            }
            _ => {
                // Past the 64-level depth cap: the parser refuses it, which
                // is the structured refusal the connector's caller sees.
                out.push_str("<RESULT type=\"List\">");
                for _ in 0..70 {
                    out.push_str("<a type=\"List\">");
                }
                out.push('x');
                for _ in 0..70 {
                    out.push_str("</a>");
                }
                out.push_str("</RESULT>");
            }
        }
        out.push_str("</ServerResponse>");
        out
    }

    /// The remote membership parse never panics: generated documents of every
    /// shape the corpus draws answer `Ok` or a structured `GridError`, and a
    /// generated valid document answers the map it seeded. No server and no
    /// network: the documents go through the same `parse_xml_response` the
    /// connector's caller uses.
    #[test]
    fn the_remote_membership_parses_never_panic() {
        let mut rng = FuzzRng(0x0577_5EED_C0DE_2026);
        // The valid documents: the seeded rows come back as the seeded map.
        for round in 0..64 {
            let count = 1 + rng.below(3);
            let rows: Vec<(Uuid, u64)> = (0..count)
                .map(|_| (rng.uuid(), rng.below(u64::MAX)))
                .collect();
            let xml = fuzz_response(&mut rng, &rows);
            let map = memberships(
                &ferroan_http::parse_xml_response(&xml).expect("the generated document parses"),
            )
            .expect("a valid response parses");
            let expected: BTreeMap<Uuid, u64> = rows.into_iter().collect();
            assert_eq!(map, expected, "the valid document of round {round}");
            // The record test `remote_group_exists` applies to the same
            // parse: a `RESULT` map is a record.
            let doc = fuzz_response(&mut rng, &[(Uuid::nil(), 0)]);
            let map = ferroan_http::parse_xml_response(&doc).expect("the record document parses");
            assert!(matches!(map.get("RESULT"), Some(Field::Map(_))));
        }
        // The junk documents: structured, never a panic.
        for _ in 0..512 {
            let xml = fuzz_response(&mut rng, &[]);
            if let Ok(map) = ferroan_http::parse_xml_response(&xml) {
                let _ = memberships(&map);
                let _ = matches!(map.get("RESULT"), Some(Field::Map(_)));
            }
        }
    }

    /// The local membership reads never panic on junk rows: seeded junk group
    /// ids, junk role ids and junk powers text are skipped or refused with a
    /// structured error, and the known-good membership still answers its map.
    #[tokio::test]
    async fn the_local_membership_reads_never_panic_on_junk_rows() {
        let scratch = Scratch::new();
        let db = scratch.groups("groups.db");
        let mut rng = FuzzRng(0x0577_0000_0000_0001);
        let agent = Uuid::from_u128(0x577_1000_0000_0000_0000_0000_0000_0000);
        let gid = Uuid::from_u128(0x577_2000_0000_0000_0000_0000_0000_0000);
        let rol = Uuid::from_u128(0x577_3000_0000_0000_0000_0000_0000_0000);
        let nil = Uuid::nil();
        // The known-good set: the agent holds `rol` in `gid`, whose powers
        // are 8, and the owner role is the nil id, so no owners shortcut.
        let mut sql = format!(
            "INSERT INTO os_groups_groups(GroupID,Name,OwnerRoleID) \
             VALUES ('{gid}','q577-good','{nil}');
             INSERT INTO os_groups_roles(GroupID,RoleID,Name,Powers) \
             VALUES ('{gid}','{rol}','Land','8');
             INSERT INTO os_groups_membership(GroupID,PrincipalID,SelectedRoleID) \
             VALUES ('{gid}','{agent}','{rol}');
             INSERT INTO os_groups_rolemembership(GroupID,RoleID,PrincipalID) \
             VALUES ('{gid}','{rol}','{agent}');"
        );
        // Thirty-two junk rows: memberships under junk group spellings for
        // this agent, roles and held roles under junk role ids with junk
        // powers text, and principals of their own.
        for counter in 0..32 {
            let group_id = rng.uuid();
            let junk_group = junk_id(&mut rng, group_id, counter);
            let role_id = rng.uuid();
            let junk_role = junk_id(&mut rng, role_id, counter + 64);
            let junk_powers = rng.pick_corpus();
            let junk_name = rng.pick_corpus();
            sql.push_str(&format!(
                "INSERT INTO os_groups_membership(GroupID,PrincipalID,SelectedRoleID) \
                 VALUES ('{}','{agent}','{nil}');
                 INSERT INTO os_groups_roles(GroupID,RoleID,Name,Powers) \
                 VALUES ('{gid}','{}','{}','{}');
                 INSERT INTO os_groups_rolemembership(GroupID,RoleID,PrincipalID) \
                 VALUES ('{gid}','{}','q577-other-{counter:04}');",
                sql_text(&junk_group),
                sql_text(&junk_role),
                sql_text(junk_name),
                sql_text(junk_powers),
                sql_text(&junk_role),
            ));
        }
        // The seeding pool's hundred commits need not put the journal on
        // disk: this host's fsync is ~300 ms, and at the default setting the
        // seeding alone spends the whole test waiting on it (the services
        // fuzz seeding pool sets the same two pragmas for the same reason).
        // The rows the test reads are the ones committed before the reader
        // pool opens, so the pragmas change no answer.
        let sql = format!("PRAGMA synchronous = OFF;\nPRAGMA journal_mode = MEMORY;\n{sql}");
        apply_sql(&db, &sql).await;
        let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
        let map = client
            .memberships(agent)
            .await
            .expect("the junk rows answer structured");
        assert_eq!(
            map,
            BTreeMap::from([(gid, 8)]),
            "the junk rows are skipped and the known-good membership answers"
        );
        assert!(client.group_exists(gid).await);
        assert!(!client.group_exists(Uuid::from_u128(0x577_9999)).await);
        assert!(!client.group_exists(nil).await);
    }

    /// The column-byte bound at its edge: a selected value of exactly
    /// `groups.column-bytes` bytes is read without reporting, one byte more
    /// refuses the read with a structured store error and moves that id's
    /// refusal counter. Both halves are attributable to this read: the counter
    /// delta is taken under `COLUMN_BYTES_SERIAL`, and the ring's rendered line
    /// is not evidence because the second refusal of an id inside
    /// `RATE_INTERVAL` is suppressed.
    #[tokio::test]
    async fn the_column_byte_bound_admits_1024_and_refuses_1025() {
        let _serial = COLUMN_BYTES_SERIAL.lock().await;
        for (size, admitted) in [(1024usize, true), (1025, false)] {
            let scratch = Scratch::new();
            let db = scratch.groups("groups.db");
            let agent = Uuid::from_u128(0x577_4000_0000_0000_0000_0000_0000_0000);
            let gid = Uuid::from_u128(0x577_5000_0000_0000_0000_0000_0000_0000);
            let rol = Uuid::from_u128(0x577_6000_0000_0000_0000_0000_0000_0000);
            let nil = Uuid::nil();
            let mut wide = rol.to_string();
            wide.extend(std::iter::repeat_n('a', size - rol.to_string().len()));
            let sql = format!(
                "INSERT INTO os_groups_groups(GroupID,Name,OwnerRoleID) \
                 VALUES ('{gid}','q577-wide','{nil}');
                 INSERT INTO os_groups_roles(GroupID,RoleID,Name,Powers) \
                 VALUES ('{gid}','{rol}','Land','8');
                 INSERT INTO os_groups_roles(GroupID,RoleID,Name,Powers) \
                 VALUES ('{gid}','{wide}','Unheld','0');
                 INSERT INTO os_groups_membership(GroupID,PrincipalID,SelectedRoleID) \
                 VALUES ('{gid}','{agent}','{rol}');
                 INSERT INTO os_groups_rolemembership(GroupID,RoleID,PrincipalID) \
                 VALUES ('{gid}','{rol}','{agent}');"
            );
            apply_sql(&db, &sql).await;
            let client = GroupsClient::from_config(&local_ini(&connection(&db))).unwrap();
            let before = limit_hits(ferroan_diag::GROUPS_COLUMN_BYTES);
            let read = client.memberships(agent).await;
            let after = limit_hits(ferroan_diag::GROUPS_COLUMN_BYTES);
            if admitted {
                assert_eq!(
                    read.expect("a value at the bound is read"),
                    BTreeMap::from([(gid, 8)])
                );
                assert_eq!(
                    after, before,
                    "a value at the bound is read without reporting"
                );
            } else {
                assert!(
                    matches!(read, Err(GridError::Store(_))),
                    "a value one byte past the bound refuses: {read:?}"
                );
                // The delta, not the ring: `a_ten_megabyte_role_id_is_refused`
                // refuses the same id, and whichever of the two reports second
                // has its line suppressed, so a rendered-line assertion here
                // passed or failed on that test's schedule rather than on this
                // read's behaviour. The counter increments on every refusal.
                assert!(
                    after > before,
                    "the 1,025-byte read reports through groups.column-bytes"
                );
            }
        }
    }

    /// The powers parser never panics on seeded text, and every seeded text
    /// reaches it: the decimal-alphabet texts whose trimmed form carries no
    /// minus sign answer what a decimal parse of them answers, the
    /// minus-prefixed ones answer what the pin's minus rule answers, and the
    /// rest — Arabic-Indic digits and corpus junk — answer `None`, as the
    /// table test's measured junk shapes do.
    ///
    /// The value expectations are never `parse_powers`'s own answer: a text of
    /// the decimal alphabet whose trimmed form carries no minus sign must answer
    /// exactly what trimming it and parsing it as `u64` answers, `None`
    /// included past `u64::MAX`, so a parser that invented, transposed or
    /// saturated a digit fails here. The minus sign is where the two rules part
    /// company — the pin answers `Some(0)` for `-0`, which a decimal parse
    /// refuses — so those texts are judged by the rule the table test pins:
    /// `Some(0)` when the rest is zeros and `None` otherwise. The trim, the
    /// sign and the Unicode digits are pinned case by case by
    /// `power_text_follows_uint64_try_parse`, and all three expectations were
    /// cross-checked against .NET's `ulong.TryParse` under the invariant
    /// culture on every one of the 4,096 seeded texts (the record's Notes name
    /// the probe and its version).
    #[test]
    fn the_powers_parser_never_panics_on_seeded_text() {
        let mut rng = FuzzRng(0x0577_0000_0000_0002);
        let mut compared = 0usize;
        let mut minus_rule = 0usize;
        let mut junk = 0usize;
        for _ in 0..PURE_FUZZ_ROUNDS {
            let text = seeded_powers_text(&mut rng);
            if decimal_alphabet(&text) {
                if assert_decimal_text(&text) {
                    compared += 1;
                } else {
                    minus_rule += 1;
                }
            } else {
                // Outside the decimal alphabet, every character the generator
                // can draw is one the parser's trim does not remove and its
                // digit test refuses, so the pin's rule answers `None` — the
                // table test pins the junk shapes it was measured with. A
                // corpus edit that drew a character the parser trims but the
                // alphabet excludes (VT or FF) turns this assertion red rather
                // than skipping the text.
                assert_eq!(parse_powers(&text), None, "the junk text {text:?}");
                junk += 1;
            }
        }
        // The floors are coverage guards, not values: the fixed seed compares
        // 552 of the 4,096 texts against a decimal parse, judges 66 by the
        // minus rule and 3,478 as junk, and a corpus change that cut any of
        // those counts below its floor would leave the sweep testing almost
        // none of them.
        assert!(
            compared >= 512,
            "the seeded sweep compared {compared} texts against a decimal parse"
        );
        assert!(
            minus_rule >= 48,
            "the seeded sweep judged {minus_rule} texts by the minus rule"
        );
        assert!(
            junk >= 2_800,
            "the seeded sweep judged {junk} texts against the junk rule"
        );

        // The decimal alphabet on its own, and half of it as a pure digit run of
        // nineteen to twenty-five digits: a run of twenty or more is what a
        // saturating parser gets wrong, and the seeded sweep above reaches one
        // almost never.
        let mut digits = FuzzRng(0x0577_0000_0000_0003);
        for round in 0..DIGIT_FUZZ_ROUNDS {
            let mut text = String::new();
            if round % 2 == 0 {
                let len = 19 + digits.below(7);
                for _ in 0..len {
                    text.push((b'0' + (digits.next() as u8 % 10)) as char);
                }
            } else {
                let len = 1 + digits.below(12);
                for _ in 0..len {
                    text.push(match digits.below(8) {
                        0..=5 => (b'0' + (digits.next() as u8 % 10)) as char,
                        6 => ' ',
                        _ => ['+', '-', '\t'][(digits.next() as usize) % 3],
                    });
                }
            }
            assert_decimal_text(&text);
        }

        // The boundary itself, spelled out.
        for (text, expected) in [
            ("18446744073709551615", Some(u64::MAX)),
            (" 18446744073709551615 ", Some(u64::MAX)),
            ("+18446744073709551615", Some(u64::MAX)),
            ("18446744073709551616", None),
            (" 18446744073709551616 ", None),
            ("-18446744073709551616", None),
        ] {
            assert_eq!(parse_powers(text), expected, "the boundary {text:?}");
        }
    }

    /// One seeded powers text: digits, the two signs, the spaces and the
    /// whitespace XML 1.0 allows, a corpus character and an Arabic-Indic digit.
    fn seeded_powers_text(rng: &mut FuzzRng) -> String {
        let mut text = String::new();
        let len = rng.below(24);
        for _ in 0..len {
            text.push(match rng.below(5) {
                0 => (b'0' + (rng.next() as u8 % 10)) as char,
                1 => ['+', '-', ' '][(rng.next() as usize) % 3],
                2 => ['\t', '\r', '\n'][(rng.next() as usize) % 3],
                3 => rng.pick_corpus().chars().next().unwrap_or('x'),
                _ => char::from_u32(0x660 + rng.below(10) as u32).unwrap_or('0'),
            });
        }
        text
    }

    /// The alphabet both sides of the comparison share: ASCII digits, the two
    /// signs and the whitespace the parser trims. A text outside it carries a
    /// character whose answer is the pin's rule rather than a decimal parse's,
    /// so the sweep judges those against the rule instead — `None` for every
    /// character this generator can draw outside the alphabet — and not against
    /// a decimal parse.
    fn decimal_alphabet(text: &str) -> bool {
        text.bytes().all(|byte| {
            matches!(
                byte,
                b'0'..=b'9' | b'+' | b'-' | b' ' | b'\t' | b'\r' | b'\n'
            )
        })
    }

    /// One seeded text of the decimal alphabet, judged against the reference
    /// rather than against the parser's own answer. A trimmed text carrying no
    /// minus sign must answer exactly what trimming it and parsing it as `u64`
    /// answers, `None` included past `u64::MAX`. A text whose trimmed form
    /// starts with '-' is judged by the pin's minus rule the table test pins —
    /// `Some(0)` when the rest is zeros, `None` otherwise — a decimal parse
    /// refusing every one of them. `str::trim` is std's and not the parser's,
    /// so the two normalisations agree only on that alphabet, which is why the
    /// sweeps filter on it. Answers whether the decimal comparison ran, so each
    /// sweep counts only real comparisons.
    fn assert_decimal_text(text: &str) -> bool {
        let trimmed = text.trim();
        if let Some(rest) = trimmed.strip_prefix('-') {
            let expected = if !rest.is_empty() && rest.bytes().all(|byte| byte == b'0') {
                Some(0)
            } else {
                None
            };
            assert_eq!(
                parse_powers(text),
                expected,
                "parse_powers({text:?}) disagrees with the pin's minus rule"
            );
            false
        } else {
            assert_eq!(
                parse_powers(text),
                trimmed.parse::<u64>().ok(),
                "parse_powers({text:?}) disagrees with a decimal parse of it"
            );
            true
        }
    }

    /// The pure-function round count of this module's fuzzes.
    const PURE_FUZZ_ROUNDS: usize = 4096;

    /// The decimal-alphabet round count, which is what reaches the overflow
    /// boundary the seeded sweep almost never does.
    const DIGIT_FUZZ_ROUNDS: usize = 512;
}

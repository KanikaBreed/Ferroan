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
//   Source/OpenSim.Data.MySQL/MySQLEstateData.cs (LoadEstateSettings)
//   Source/OpenSim.Data.PGSQL/PGSQLEstateData.cs (LoadEstateSettings)
//   Source/OpenSim.Data.SQLite estate map and manager reads
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//   Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs
//     (GetRegionFlags) at OpenSim-NGC/OpenSim-Tranquillity @
//     7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Estate owner, managers and the estate columns `SendLandProperties`,
//! `EstateManagementModule.GetRegionFlags` and
//! `LandObject.UpdateLandProperties` read for one region.
//!
//! `EstateDataService` (`Source/OpenSim.Services.EstateService/EstateDataService.cs`)
//! reads `[DatabaseService] ConnectionString`, then `EstateConnectionString`,
//! then `[EstateDataStore] ConnectionString`. The provider is `DatabaseService`
//! `StorageProvider`, then `[EstateDataStore] StorageProvider` when that key is
//! present. SQLite stores the region on `estate_map.RegionID` as `UUID.ToString()`.
//! MySQL does the same (`MySQLEstateData.cs` 100). PostgreSQL stores `RegionID`
//! as uuid (`PGSQLEstateData.cs` 103). Managers are `estate_managers.uuid`.
//! `Constants.MaxEstateManagers` is 20. This read stops there. It does not
//! create an estate. The full settings write is [`crate::estate_store`].
//!
//! [`estate_region_flags`] is the pin's
//! `EstateManagementModule.GetRegionFlags`
//! (`Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs`
//! 134–191), the word the sim stats report sends.

use ferroan_db::{Backend, Pool};
use uuid::Uuid;

use crate::estate_store::{StoredEstate, load_estate};
use crate::objects::ObjectStoreKind;
use crate::row_cell::{Cell, CellRow};
use crate::settings::RegionSettings;

/// `Constants.MaxEstateManagers` at the pin.
pub const MAX_ESTATE_MANAGERS: usize = 20;

/// Owner, managers and the estate columns `SendLandProperties`,
/// `EstateManagementModule.GetRegionFlags` and
/// `LandObject.UpdateLandProperties` read. `owner` is `None` when the
/// row has no usable id; the caller keeps its INI owner. A missing settings
/// row leaves the flags at the fresh `EstateSettings` defaults the pin's
/// `DoLoad` returns when its join reads no row: `AllowLandmark`,
/// `AllowSetHome` and `AllowVoice` true, the rest false.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EstateAccess {
    pub owner: Option<Uuid>,
    pub managers: Vec<Uuid>,
    /// `estate_settings.TaxFree`. Nonzero is true.
    pub tax_free: bool,
    /// `estate_settings.AllowEnviromentOverride`, the column's spelling.
    /// Nonzero is true.
    pub allow_environment_override: bool,
    /// `estate_settings.AllowLandmark`. Nonzero is true.
    pub allow_landmark: bool,
    /// `estate_settings.AllowSetHome`. Nonzero is true.
    pub allow_set_home: bool,
    /// `estate_settings.AllowVoice`. Nonzero is true.
    pub allow_voice: bool,
    /// `estate_settings.BlockDwell`. Nonzero is true.
    pub block_dwell: bool,
    /// `estate_settings.ResetHomeOnTeleport`. Nonzero is true.
    pub reset_home_on_teleport: bool,
    /// `estate_settings.DenyMinors`. Nonzero is true.
    /// `LandObject.UpdateLandProperties` forces it onto the parcel's flags
    /// (LandObject.cs 688-693 at Pin10).
    pub deny_minors: bool,
    /// `estate_settings.DenyAnonymous`, forced onto the parcel's flags the
    /// same way (694-699).
    pub deny_anonymous: bool,
}

/// `EstateManagementModule.GetRegionFlags` (`EstateManagementModule.cs`
/// 134–191 at Pin10 `7dbaf74dd6`): the word `statsHeartBeat` passes into the
/// `SimStats` report (`SimStatsReporter.cs` 260–266, 408) and
/// `LLClientView.SendSimStats` writes at offset 18 (6134–6137). It is not the
/// `LLClientView.GetRegionFlags` handshake word (842–919): that one also sets
/// `AllowParcelAccessOverride` from `!TaxFree`, `ExternallyVisible` from
/// `PublicAccess`, `AllowDirectTeleport`, `EstateSkipScripts`, `SunFixed` and
/// the four deny bits, none of which this method sets (TB152, D108).
///
/// `None` stands for the pin's fresh `RegionSettings` or `EstateSettings`,
/// which `RegionInfo`'s getters create when no row loaded: on the region side
/// only `AllowLandResell` and `AllowLandJoinDivide` default true, and on the
/// estate side `AllowLandmark`, `AllowSetHome` and `AllowVoice` do. The bits
/// are the `OpenMetaverse.RegionFlags` values of the pinned 1.2.9 package.
pub fn estate_region_flags(
    settings: Option<&RegionSettings>,
    estate: Option<&EstateAccess>,
) -> u32 {
    // `Scene.RegionInfo.RegionSettings` (140–169), whose fresh object defaults
    // only `AllowLandResell` and `AllowLandJoinDivide` to true.
    let (
        allow_damage,
        block_terraform,
        allow_land_resell,
        disable_collisions,
        disable_scripts,
        disable_physics,
        block_fly,
        restrict_pushing,
        allow_land_join_divide,
        block_show_in_search,
        god_block_search,
        casino,
        sandbox,
    ) = match settings {
        Some(row) => (
            row.allow_damage,
            row.block_terraform,
            row.allow_land_resell,
            row.disable_collisions,
            row.disable_scripts,
            row.disable_physics,
            row.block_fly,
            row.restrict_pushing,
            row.allow_land_join_divide,
            row.block_show_in_search,
            row.god_block_search,
            row.casino,
            row.sandbox,
        ),
        None => (
            false, false, true, false, false, false, false, false, true, false, false, false, false,
        ),
    };
    // `Scene.RegionInfo.EstateSettings` (170–182), whose fresh object defaults
    // only `AllowLandmark`, `AllowSetHome` and `AllowVoice` to true.
    let (
        allow_voice,
        allow_landmark,
        allow_set_home,
        block_dwell,
        reset_home_on_teleport,
        allow_environment_override,
    ) = match estate {
        Some(row) => (
            row.allow_voice,
            row.allow_landmark,
            row.allow_set_home,
            row.block_dwell,
            row.reset_home_on_teleport,
            row.allow_environment_override,
        ),
        None => (true, true, true, false, false, false),
    };
    let mut flags = 0_u32;
    if allow_damage {
        flags |= 1 << 0; // RegionFlags.AllowDamage
    }
    if block_terraform {
        flags |= 1 << 6; // RegionFlags.BlockTerraform
    }
    if !allow_land_resell {
        flags |= 1 << 7; // RegionFlags.BlockLandResell
    }
    if disable_collisions {
        flags |= 1 << 12; // RegionFlags.SkipCollisions
    }
    if disable_scripts {
        flags |= 1 << 13; // RegionFlags.SkipScripts
    }
    if disable_physics {
        flags |= 1 << 14; // RegionFlags.SkipPhysics
    }
    if block_fly {
        flags |= 1 << 19; // RegionFlags.NoFly
    }
    if restrict_pushing {
        flags |= 1 << 22; // RegionFlags.RestrictPushObject
    }
    if allow_land_join_divide {
        flags |= 1 << 26; // RegionFlags.AllowParcelChanges
    }
    if block_show_in_search {
        flags |= 1 << 29; // RegionFlags.BlockParcelSearch
    }
    if god_block_search {
        flags |= 1 << 11; // (RegionFlags)(1 << 11), the pin's literal at 161
    }
    if casino {
        flags |= 1 << 10; // (RegionFlags)(1 << 10), the pin's literal at 163
    }
    if sandbox {
        flags |= 1 << 8; // RegionFlags.Sandbox
    }
    if allow_voice {
        flags |= 1 << 28; // RegionFlags.AllowVoice
    }
    if allow_landmark {
        flags |= 1 << 1; // RegionFlags.AllowLandmark
    }
    if allow_set_home {
        flags |= 1 << 2; // RegionFlags.AllowSetHome
    }
    if block_dwell {
        flags |= 1 << 18; // RegionFlags.BlockDwell
    }
    if reset_home_on_teleport {
        flags |= 1 << 3; // RegionFlags.ResetHomeOnTeleport
    }
    if allow_environment_override {
        flags |= 1 << 9; // RegionFlags.AllowEnvironmentOverride
    }
    flags
}

/// A refused estate request, a missing settings row, or a store read that
/// cannot be used. `Database` keeps the driver message.
#[derive(Debug, thiserror::Error)]
pub enum EstateError {
    /// Estate id 0, an id past `i32::MAX`, a backend this call does not open,
    /// or a link that wrote no row.
    #[error("the estate store refused the request")]
    Refused,
    /// SQLite and PostgreSQL update a settings row and do not insert one.
    /// The lists for that id were still replaced.
    #[error("no row")]
    Missing,
    #[error("estate store database error: {0}")]
    Database(#[source] sqlx::Error),
    #[error("estate store cell {table}.{column} is not usable")]
    BadCell {
        table: &'static str,
        column: &'static str,
    },
    #[error("estate store exceeded {0}")]
    Limit(&'static str),
}

/// `None` when the file is absent or this region has no `estate_map` row.
/// A string that is not a SQLite file is [`EstateError::Refused`].
/// A pool that will not open, including a missing `EstateStore` or a version
/// mismatch, is [`EstateError::Database`] and keeps the driver message.
pub async fn open_estate(
    connection: &str,
    region: Uuid,
) -> Result<Option<EstateAccess>, EstateError> {
    let path = ferroan_db::sqlite_filename(connection).map_err(|_| EstateError::Refused)?;
    if !path.exists() {
        return Ok(None);
    }
    // `InvalidArgument` prints its string as itself, so the driver text stays.
    let pool = Pool::open(Backend::Sqlite, connection, &["EstateStore"])
        .await
        .map_err(|error| EstateError::Database(sqlx::Error::InvalidArgument(error.to_string())))?;
    let result = read_estate(&pool, region).await;
    pool.close().await;
    result
}

/// [`open_estate`] for the configured provider. A missing SQLite file is
/// `None`. A missing MySQL or PostgreSQL row is `None` and is not created.
pub async fn open_estate_on(
    connection: &str,
    kind: ObjectStoreKind,
    region: Uuid,
) -> Result<Option<EstateAccess>, EstateError> {
    if kind == ObjectStoreKind::Sqlite {
        return open_estate(connection, region).await;
    }
    let backend = match kind {
        ObjectStoreKind::Mysql => Backend::Mysql,
        ObjectStoreKind::Postgres => Backend::Postgres,
        ObjectStoreKind::Sqlite => Backend::Sqlite,
    };
    let pool = Pool::open(backend, connection, &["EstateStore"])
        .await
        .map_err(|error| EstateError::Database(sqlx::Error::InvalidArgument(error.to_string())))?;
    let result = read_remote_estate(&pool, kind, region).await;
    pool.close().await;
    result
}

/// [`crate::estate_store::load_estate`] for the configured provider: the full
/// estate row, which is what the `RegionInfo` packet reads, beside the four
/// access columns [`open_estate_on`] returns. The `None` cases are the same —
/// a missing SQLite file, and a MySQL or PostgreSQL store with no row for this
/// region, which is not created.
///
/// Every list this row carries is already bounded inside
/// [`crate::estate_store::load_estate`], which this makes reachable at startup
/// for the first time: each of the seven list queries runs with
/// `LIMIT LIST_FETCH` (4097, one past the cap), the loaded row is checked
/// against `LIST_ROWS` (4096) and the text cells against `TEXT_BYTES`, and a
/// list or a cell past its cap reports `estate.list-rows` or
/// `estate.text-bytes` through ferroan-diag and answers [`EstateError::Limit`].
/// Both ids have a [docs/LIMITS.md](../../../docs/LIMITS.md) row. Startup
/// treats that error as "no estate row", warns, and keeps the C# fresh
/// `EstateSettings` defaults, so a store whose lists are past the cap
/// starts the region rather than refusing it.
pub async fn open_stored_estate_on(
    connection: &str,
    kind: ObjectStoreKind,
    region: Uuid,
) -> Result<Option<StoredEstate>, EstateError> {
    if kind == ObjectStoreKind::Sqlite {
        let path = ferroan_db::sqlite_filename(connection).map_err(|_| EstateError::Refused)?;
        if !path.exists() {
            return Ok(None);
        }
    }
    let backend = match kind {
        ObjectStoreKind::Mysql => Backend::Mysql,
        ObjectStoreKind::Postgres => Backend::Postgres,
        ObjectStoreKind::Sqlite => Backend::Sqlite,
    };
    let pool = Pool::open(backend, connection, &["EstateStore"])
        .await
        .map_err(|error| EstateError::Database(sqlx::Error::InvalidArgument(error.to_string())))?;
    let result = load_estate(&pool, region).await;
    pool.close().await;
    result
}

async fn read_remote_estate(
    pool: &Pool,
    kind: ObjectStoreKind,
    region: Uuid,
) -> Result<Option<EstateAccess>, EstateError> {
    let failed = EstateError::Database;
    let limit = i64::try_from(MAX_ESTATE_MANAGERS).unwrap_or(i64::MAX);
    if kind == ObjectStoreKind::Mysql {
        let mysql = pool.mysql().ok_or(EstateError::Refused)?;
        let Some(row) = sqlx::query(MYSQL_ESTATE_SQL)
            .bind(region.as_hyphenated().to_string())
            .fetch_optional(mysql)
            .await
            .map_err(failed)?
        else {
            return Ok(None);
        };
        let Some(estate_id) = estate_id(&row)? else {
            return Ok(None);
        };
        let managers = sqlx::query(MYSQL_MANAGERS_SQL)
            .bind(estate_id)
            .bind(limit)
            .fetch_all(mysql)
            .await
            .map_err(failed)?;
        return access_from(&row, &managers);
    }
    let postgres = pool.postgres().ok_or(EstateError::Refused)?;
    let Some(row) = sqlx::query(POSTGRES_ESTATE_SQL)
        .bind(region)
        .fetch_optional(postgres)
        .await
        .map_err(failed)?
    else {
        return Ok(None);
    };
    let Some(estate_id) = estate_id(&row)? else {
        return Ok(None);
    };
    let estate_id = i32::try_from(estate_id).map_err(|_| EstateError::Refused)?;
    let managers = sqlx::query(POSTGRES_MANAGERS_SQL)
        .bind(estate_id)
        .bind(limit)
        .fetch_all(postgres)
        .await
        .map_err(failed)?;
    access_from(&row, &managers)
}

fn estate_id(row: &impl CellRow) -> Result<Option<i64>, EstateError> {
    Ok(
        match row
            .read_cell("EstateID")
            .map_err(|_| EstateError::BadCell {
                table: "estate_settings",
                column: "EstateID",
            })? {
            Cell::Int(value) if value > 0 => Some(value),
            _ => None,
        },
    )
}

fn access_from<R: CellRow, M: CellRow>(
    row: &R,
    managers: &[M],
) -> Result<Option<EstateAccess>, EstateError> {
    let mut ids = Vec::new();
    for manager in managers {
        let Some(id) = manager_id(manager)? else {
            continue;
        };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(Some(EstateAccess {
        owner: estate_owner(row)?,
        managers: ids,
        tax_free: estate_flag(row, "TaxFree")?,
        allow_environment_override: estate_flag(row, "AllowEnviromentOverride")?,
        allow_landmark: estate_flag(row, "AllowLandmark")?,
        allow_set_home: estate_flag(row, "AllowSetHome")?,
        allow_voice: estate_flag(row, "AllowVoice")?,
        block_dwell: estate_flag(row, "BlockDwell")?,
        reset_home_on_teleport: estate_flag(row, "ResetHomeOnTeleport")?,
        deny_minors: estate_flag(row, "DenyMinors")?,
        deny_anonymous: estate_flag(row, "DenyAnonymous")?,
    }))
}

const MYSQL_ESTATE_SQL: &str = "SELECT estate_settings.EstateID AS EstateID, estate_settings.EstateOwner AS EstateOwner, estate_settings.TaxFree AS TaxFree, estate_settings.AllowEnviromentOverride AS AllowEnviromentOverride, estate_settings.DenyMinors AS DenyMinors, estate_settings.DenyAnonymous AS DenyAnonymous, estate_settings.AllowLandmark AS AllowLandmark, estate_settings.AllowSetHome AS AllowSetHome, estate_settings.AllowVoice AS AllowVoice, estate_settings.BlockDwell AS BlockDwell, estate_settings.ResetHomeOnTeleport AS ResetHomeOnTeleport FROM estate_map LEFT JOIN estate_settings ON estate_map.EstateID = estate_settings.EstateID WHERE estate_settings.EstateID IS NOT NULL AND RegionID = ? LIMIT 1";

const POSTGRES_ESTATE_SQL: &str = "SELECT estate_settings.\"EstateID\" AS \"EstateID\", estate_settings.\"EstateOwner\" AS \"EstateOwner\", estate_settings.\"TaxFree\" AS \"TaxFree\", estate_settings.\"AllowEnviromentOverride\" AS \"AllowEnviromentOverride\", estate_settings.\"DenyMinors\" AS \"DenyMinors\", estate_settings.\"DenyAnonymous\" AS \"DenyAnonymous\", estate_settings.\"AllowLandmark\" AS \"AllowLandmark\", estate_settings.\"AllowSetHome\" AS \"AllowSetHome\", estate_settings.\"AllowVoice\" AS \"AllowVoice\", estate_settings.\"BlockDwell\" AS \"BlockDwell\", estate_settings.\"ResetHomeOnTeleport\" AS \"ResetHomeOnTeleport\" FROM estate_map LEFT JOIN estate_settings ON estate_map.\"EstateID\" = estate_settings.\"EstateID\" WHERE estate_settings.\"EstateID\" IS NOT NULL AND estate_map.\"RegionID\" = $1 LIMIT 1";

const MYSQL_MANAGERS_SQL: &str =
    "SELECT uuid FROM estate_managers WHERE EstateID = ? ORDER BY uuid LIMIT ?";

const POSTGRES_MANAGERS_SQL: &str =
    "SELECT uuid FROM estate_managers WHERE \"EstateID\" = $1 ORDER BY uuid LIMIT $2";

fn estate_owner(row: &impl CellRow) -> Result<Option<Uuid>, EstateError> {
    match row
        .read_cell("EstateOwner")
        .map_err(|_| EstateError::BadCell {
            table: "estate_settings",
            column: "EstateOwner",
        })? {
        Cell::Text(text) => Ok(parse_agent(&text)),
        Cell::Null => Ok(None),
        _ => Err(EstateError::BadCell {
            table: "estate_settings",
            column: "EstateOwner",
        }),
    }
}

fn estate_flag(row: &impl CellRow, name: &'static str) -> Result<bool, EstateError> {
    match row.read_cell(name).map_err(|_| EstateError::BadCell {
        table: "estate_settings",
        column: name,
    })? {
        Cell::Bool(value) => Ok(value),
        Cell::Int(value) => Ok(value != 0),
        Cell::Text(text) if text == "1" || text.eq_ignore_ascii_case("true") => Ok(true),
        Cell::Text(text) if text == "0" || text.eq_ignore_ascii_case("false") => Ok(false),
        Cell::Null => Ok(false),
        _ => Err(EstateError::BadCell {
            table: "estate_settings",
            column: name,
        }),
    }
}

fn manager_id(row: &impl CellRow) -> Result<Option<Uuid>, EstateError> {
    match row.read_cell("uuid").map_err(|_| EstateError::BadCell {
        table: "estate_managers",
        column: "uuid",
    })? {
        Cell::Text(text) => Ok(parse_agent(&text)),
        Cell::Null => Ok(None),
        _ => Ok(None),
    }
}

/// The `estate_settings` columns `read_estate` maps: the owner, tax-free, the
/// environment override, the two estate deny flags, and the five flags
/// `GetRegionFlags` reads.
type EstateSettingsRow = (String, i64, i64, i64, i64, i64, i64, i64, i64, i64);

async fn read_estate(pool: &Pool, region: Uuid) -> Result<Option<EstateAccess>, EstateError> {
    let Some(sqlite) = pool.sqlite() else {
        return Err(EstateError::Refused);
    };
    let estate: Option<(i64,)> =
        sqlx::query_as("SELECT EstateID FROM estate_map WHERE lower(RegionID) = ?1 LIMIT 1")
            .bind(region.as_hyphenated().to_string())
            .fetch_optional(sqlite)
            .await
            .map_err(EstateError::Database)?;
    let Some((estate,)) = estate else {
        return Ok(None);
    };
    let settings: Option<EstateSettingsRow> = sqlx::query_as(
        "SELECT EstateOwner, TaxFree, AllowEnviromentOverride, DenyMinors, DenyAnonymous, \
         AllowLandmark, AllowSetHome, AllowVoice, BlockDwell, ResetHomeOnTeleport FROM estate_settings \
         WHERE EstateID = ?1 LIMIT 1",
    )
    .bind(estate)
    .fetch_optional(sqlite)
    .await
    .map_err(EstateError::Database)?;
    // The pin's `DoLoad` (`SQLiteEstateData.cs` 108–163) starts from a fresh
    // `EstateSettings` and fills the row over it, returning that object even
    // when its join reads no row. A missing settings row therefore leaves the
    // flags at the fresh defaults, not at false.
    let (
        owner,
        tax_free,
        allow_environment_override,
        deny_minors,
        deny_anonymous,
        allow_landmark,
        allow_set_home,
        allow_voice,
        block_dwell,
        reset_home_on_teleport,
    ) = match settings {
        Some((
            text,
            tax,
            environment,
            minors,
            anonymous,
            landmark,
            set_home,
            voice,
            dwell,
            reset,
        )) => (
            parse_agent(&text),
            tax != 0,
            environment != 0,
            minors != 0,
            anonymous != 0,
            landmark != 0,
            set_home != 0,
            voice != 0,
            dwell != 0,
            reset != 0,
        ),
        None => (
            None, false, false, false, false, true, true, true, false, false,
        ),
    };
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT uuid FROM estate_managers WHERE EstateID = ?1 ORDER BY uuid LIMIT ?2",
    )
    .bind(estate)
    .bind(i64::try_from(MAX_ESTATE_MANAGERS).unwrap_or(i64::MAX))
    .fetch_all(sqlite)
    .await
    .map_err(EstateError::Database)?;
    let mut managers = Vec::new();
    for (text,) in rows {
        let Some(id) = parse_agent(&text) else {
            continue;
        };
        if !managers.contains(&id) {
            managers.push(id);
        }
    }
    Ok(Some(EstateAccess {
        owner,
        managers,
        tax_free,
        allow_environment_override,
        allow_landmark,
        allow_set_home,
        allow_voice,
        block_dwell,
        reset_home_on_teleport,
        deny_minors,
        deny_anonymous,
    }))
}

fn parse_agent(text: &str) -> Option<Uuid> {
    let id = text.trim().parse::<Uuid>().ok()?;
    (!id.is_nil()).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn empty_store(path: &std::path::Path) {
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
        for statement in [
            "CREATE TABLE migrations (name TEXT, version INTEGER)",
            "INSERT INTO migrations (name, version) VALUES ('migrations', 1)",
            "INSERT INTO migrations (name, version) VALUES ('EstateStore', 13)",
            "CREATE TABLE estate_map (RegionID TEXT, EstateID INTEGER)",
            "CREATE TABLE estate_settings (EstateID INTEGER PRIMARY KEY, EstateOwner TEXT, TaxFree INTEGER NOT NULL DEFAULT 0, AllowEnviromentOverride INTEGER NOT NULL DEFAULT 0, DenyMinors INTEGER NOT NULL DEFAULT 0, DenyAnonymous INTEGER NOT NULL DEFAULT 0, AllowLandmark INTEGER NOT NULL DEFAULT 0, AllowSetHome INTEGER NOT NULL DEFAULT 0, AllowVoice INTEGER NOT NULL DEFAULT 0, BlockDwell INTEGER NOT NULL DEFAULT 0, ResetHomeOnTeleport INTEGER NOT NULL DEFAULT 0)",
            "CREATE TABLE estate_managers (EstateID INTEGER, uuid TEXT)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    #[tokio::test]
    async fn a_missing_file_has_no_estate() {
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-missing");
        let path = dir.path().join("missing.db");
        let connection = format!("Data Source={};Version=3", path.display());
        let access = open_estate(&connection, Uuid::from_u128(1)).await.unwrap();
        assert!(access.is_none());
    }

    #[tokio::test]
    async fn a_pool_that_will_not_open_keeps_the_driver_message() {
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-refused");
        let connection = format!("Data Source={};Version=3", dir.path().display());
        let error = open_estate(&connection, Uuid::from_u128(1))
            .await
            .unwrap_err();
        let text = error.to_string();
        assert!(matches!(error, EstateError::Database(_)));
        assert!(text.starts_with("estate store database error: "));
        assert!(text.len() > "estate store database error: ".len());
    }

    #[tokio::test]
    async fn owner_and_managers_come_from_the_region_row() {
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-row");
        let path = dir.path().join("estate.db");
        empty_store(&path).await;
        let region = Uuid::from_u128(0x0e57_a7e0_0000_4000_8000_0000_0000_0001);
        let owner = Uuid::from_u128(0x0e57_a7e0_0000_4000_8000_0000_0000_0002);
        let manager = Uuid::from_u128(0x0e57_a7e0_0000_4000_8000_0000_0000_0003);
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
        sqlx::query("INSERT INTO estate_map (RegionID, EstateID) VALUES (?1, 7)")
            .bind(region.as_hyphenated().to_string().to_ascii_uppercase())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO estate_settings (EstateID, EstateOwner, TaxFree, AllowEnviromentOverride, \
             DenyMinors, DenyAnonymous, AllowLandmark, AllowSetHome, AllowVoice, BlockDwell, \
             ResetHomeOnTeleport) VALUES (7, ?1, 1, 1, 1, 0, 0, 1, 0, 1, 0)",
        )
        .bind(owner.as_hyphenated().to_string())
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO estate_managers (EstateID, uuid) VALUES (7, ?1)")
            .bind(manager.as_hyphenated().to_string())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO estate_managers (EstateID, uuid) VALUES (7, ?1)")
            .bind(manager.as_hyphenated().to_string())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO estate_managers (EstateID, uuid) VALUES (7, 'not-a-uuid')")
            .execute(&pool)
            .await
            .unwrap();
        ferroan_db::close_sqlx_pool(&pool).await;
        let connection = format!("Data Source={};Version=3", path.display());
        let access = open_estate(&connection, region).await.unwrap().unwrap();
        assert_eq!(access.owner, Some(owner));
        assert_eq!(access.managers, vec![manager]);
        assert!(access.tax_free);
        assert!(access.allow_environment_override);
        // The columns `EstateManagementModule.GetRegionFlags` reads, each at a
        // value its neighbours do not share, so a wrong column read is caught.
        assert!(!access.allow_landmark);
        assert!(access.allow_set_home);
        assert!(!access.allow_voice);
        assert!(access.block_dwell);
        assert!(!access.reset_home_on_teleport);
        assert!(access.deny_minors);
        assert!(!access.deny_anonymous);
        assert!(
            open_estate(&connection, Uuid::from_u128(9))
                .await
                .unwrap()
                .is_none()
        );
    }

    /// The estate module's word from a stored row: the flags above map to
    /// their `OpenMetaverse.RegionFlags` bits. With no settings row the fresh
    /// region defaults contribute `AllowParcelChanges` (26) from
    /// `AllowLandJoinDivide`; `TaxFree` is not a bit this method reads.
    #[test]
    fn the_stored_row_maps_to_the_estate_word_bits() {
        let estate = EstateAccess {
            owner: None,
            managers: Vec::new(),
            tax_free: true,
            allow_environment_override: true,
            allow_landmark: false,
            allow_set_home: true,
            allow_voice: false,
            block_dwell: true,
            reset_home_on_teleport: false,
            deny_minors: false,
            deny_anonymous: false,
        };
        let flags = estate_region_flags(None, Some(&estate));
        assert_eq!(flags, (1 << 2) | (1 << 9) | (1 << 18) | (1 << 26));
    }

    /// A fresh region: the pin's `RegionInfo` getters create default settings,
    /// and the word is `AllowLandmark`, `AllowSetHome`, `AllowParcelChanges`
    /// (from `AllowLandJoinDivide`) and `AllowVoice` — 0x14000006, which the
    /// oracle records for the fresh pair.
    #[test]
    fn a_fresh_pair_is_the_four_default_bits() {
        assert_eq!(estate_region_flags(None, None), 0x1400_0006);
    }

    /// The handshake word's extra bits are not the estate method's: a stored
    /// estate that clears `AllowVoice` and sets `ResetHomeOnTeleport` and
    /// `BlockDwell` moves those bits and leaves `ExternallyVisible`,
    /// `AllowDirectTeleport` and `AllowParcelAccessOverride` clear, however
    /// the handshake word was built.
    #[test]
    fn the_estate_word_does_not_carry_the_handshake_bits() {
        let estate = EstateAccess {
            owner: None,
            managers: Vec::new(),
            tax_free: false,
            allow_environment_override: false,
            allow_landmark: true,
            allow_set_home: true,
            allow_voice: false,
            block_dwell: true,
            reset_home_on_teleport: true,
            deny_minors: false,
            deny_anonymous: false,
        };
        let flags = estate_region_flags(None, Some(&estate));
        assert_eq!(flags & (1 << 5), 0, "AllowParcelAccessOverride");
        assert_eq!(flags & (1 << 15), 0, "ExternallyVisible");
        assert_eq!(flags & (1 << 20), 0, "AllowDirectTeleport");
        assert_eq!(flags & (1 << 3), 1 << 3, "ResetHomeOnTeleport");
        assert_eq!(flags & (1 << 18), 1 << 18, "BlockDwell");
        assert_eq!(flags & (1 << 28), 0, "AllowVoice");
        // The four deny bits and SunFixed stay clear: the method never sets
        // them (TB152, D108).
        assert_eq!(
            flags & ((1 << 23) | (1 << 24) | (1 << 25) | (1 << 30) | (1 << 4)),
            0
        );
    }

    fn script_stats_fixture(name: &str) -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/script-stats")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// The region settings a recorded case names, with the pin's fresh defaults
    /// for the flags it does not name (`RegionSettings.cs` 134–470: only
    /// `AllowLandResell` and `AllowLandJoinDivide` default true). The fields
    /// the word does not read carry fixed values.
    fn case_settings(json: &serde_json::Value) -> RegionSettings {
        let flag = |name: &str, default: bool| {
            json.get(name)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(default)
        };
        RegionSettings {
            region_id: Uuid::nil(),
            block_terraform: flag("block_terraform", false),
            block_fly: flag("block_fly", false),
            allow_damage: flag("allow_damage", false),
            restrict_pushing: flag("restrict_pushing", false),
            allow_land_resell: flag("allow_land_resell", true),
            allow_land_join_divide: flag("allow_land_join_divide", true),
            block_show_in_search: flag("block_show_in_search", false),
            agent_limit: 40,
            object_bonus: 1.0,
            maturity: 0,
            disable_scripts: flag("disable_scripts", false),
            disable_collisions: flag("disable_collisions", false),
            disable_physics: flag("disable_physics", false),
            terrain_textures: [Uuid::nil(); 4],
            terrain_pbr: [Uuid::nil(); 4],
            terrain_start_heights: [10.0; 4],
            terrain_height_ranges: [60.0; 4],
            water_height: 20.0,
            terrain_raise_limit: 100.0,
            terrain_lower_limit: -100.0,
            use_estate_sun: true,
            sandbox: flag("sandbox", false),
            sun_vector: [0.0; 3],
            fixed_sun: false,
            sun_position: 0.0,
            covenant: Uuid::nil(),
            covenant_datetime: 0,
            map_tile_id: Uuid::nil(),
            telehub_object: Uuid::nil(),
            parcel_tile_id: Uuid::nil(),
            god_block_search: flag("god_block_search", false),
            casino: flag("casino", false),
            cache_id: None,
            loaded_creation_datetime: 0,
            loaded_creation_id: String::new(),
            spawn_points: Vec::new(),
        }
    }

    /// The estate settings a recorded case names, with the pin's fresh
    /// defaults for the flags it does not name (`EstateSettings.cs` 59–247:
    /// `AllowLandmark`, `AllowSetHome` and `AllowVoice` default true).
    fn case_estate(json: &serde_json::Value) -> EstateAccess {
        let flag = |name: &str, default: bool| {
            json.get(name)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(default)
        };
        EstateAccess {
            owner: None,
            managers: Vec::new(),
            tax_free: flag("tax_free", false),
            allow_environment_override: flag("allow_environment_override", false),
            allow_landmark: flag("allow_landmark", true),
            allow_set_home: flag("allow_set_home", true),
            allow_voice: flag("allow_voice", true),
            block_dwell: flag("block_dwell", false),
            reset_home_on_teleport: flag("reset_home_on_teleport", false),
            deny_minors: flag("deny_minors", false),
            deny_anonymous: flag("deny_anonymous", false),
        }
    }

    /// The word the pinned `EstateManagementModule.GetRegionFlags` computed
    /// for each recorded settings pair, against the oracle's recording
    /// (`fixtures/script-stats`, whose `estate-fresh` and `estate-stored`
    /// cases run the method on a fresh pair and on one with every flag the
    /// method reads flipped away from its default). The expectation is the
    /// recording's and the value is this crate's function's, so a wrong bit,
    /// a wrong fresh default or a dropped flag fails here.
    #[test]
    fn the_estate_word_matches_the_oracle_recording() {
        let cases = script_stats_fixture("cases.json");
        let literals = script_stats_fixture("literals.json");
        let cases = cases.as_array().unwrap();
        let rows = literals["cases"].as_array().unwrap();
        assert_eq!(rows.len(), cases.len());
        let mut estate_cases = 0;
        for (case, row) in cases.iter().zip(rows) {
            assert_eq!(row["name"], case["name"]);
            let (Some(region), Some(estate)) =
                (case.get("region_settings"), case.get("estate_settings"))
            else {
                continue;
            };
            estate_cases += 1;
            let settings = case_settings(region);
            let access = case_estate(estate);
            let word = estate_region_flags(Some(&settings), Some(&access));
            assert_eq!(
                format!("{word:08x}"),
                row["region_flags"].as_str().unwrap(),
                "{} region flags",
                case["name"].as_str().unwrap()
            );
            // An empty pair builds the same word the `None` branch computes,
            // which is what a region with no stored rows installs.
            let empty = |value: &serde_json::Value| {
                value.as_object().is_some_and(serde_json::Map::is_empty)
            };
            if empty(region) && empty(estate) {
                assert_eq!(word, estate_region_flags(None, None));
            }
        }
        assert_eq!(
            estate_cases, 2,
            "the recording carries the two estate cases"
        );
    }
}

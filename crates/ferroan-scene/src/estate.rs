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
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Estate owner, managers, `TaxFree` and `AllowEnviromentOverride` for one region.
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

use ferroan_db::{Backend, Pool};
use uuid::Uuid;

use crate::estate_store::{StoredEstate, load_estate};
use crate::objects::ObjectStoreKind;
use crate::row_cell::{Cell, CellRow};

/// `Constants.MaxEstateManagers` at the pin.
pub const MAX_ESTATE_MANAGERS: usize = 20;

/// Owner, managers and the two estate columns `SendLandProperties` reads.
/// `owner` is `None` when the row has no usable id; the caller keeps its INI
/// owner. A missing settings row leaves both booleans false.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EstateAccess {
    pub owner: Option<Uuid>,
    pub managers: Vec<Uuid>,
    /// `estate_settings.TaxFree`. Nonzero is true.
    pub tax_free: bool,
    /// `estate_settings.AllowEnviromentOverride`, the column's spelling.
    /// Nonzero is true.
    pub allow_environment_override: bool,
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
    }))
}

const MYSQL_ESTATE_SQL: &str = "SELECT estate_settings.EstateID AS EstateID, estate_settings.EstateOwner AS EstateOwner, estate_settings.TaxFree AS TaxFree, estate_settings.AllowEnviromentOverride AS AllowEnviromentOverride FROM estate_map LEFT JOIN estate_settings ON estate_map.EstateID = estate_settings.EstateID WHERE estate_settings.EstateID IS NOT NULL AND RegionID = ? LIMIT 1";

const POSTGRES_ESTATE_SQL: &str = "SELECT estate_settings.\"EstateID\" AS \"EstateID\", estate_settings.\"EstateOwner\" AS \"EstateOwner\", estate_settings.\"TaxFree\" AS \"TaxFree\", estate_settings.\"AllowEnviromentOverride\" AS \"AllowEnviromentOverride\" FROM estate_map LEFT JOIN estate_settings ON estate_map.\"EstateID\" = estate_settings.\"EstateID\" WHERE estate_settings.\"EstateID\" IS NOT NULL AND estate_map.\"RegionID\" = $1 LIMIT 1";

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
    let settings: Option<(String, i64, i64)> = sqlx::query_as(
        "SELECT EstateOwner, TaxFree, AllowEnviromentOverride FROM estate_settings WHERE EstateID = ?1 LIMIT 1",
    )
    .bind(estate)
    .fetch_optional(sqlite)
    .await
    .map_err(EstateError::Database)?;
    let (owner, tax_free, allow_environment_override) = match settings {
        Some((text, tax, environment)) => (parse_agent(&text), tax != 0, environment != 0),
        None => (None, false, false),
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
            "CREATE TABLE estate_settings (EstateID INTEGER PRIMARY KEY, EstateOwner TEXT, TaxFree INTEGER NOT NULL DEFAULT 0, AllowEnviromentOverride INTEGER NOT NULL DEFAULT 0)",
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
            "INSERT INTO estate_settings (EstateID, EstateOwner, TaxFree, AllowEnviromentOverride) VALUES (7, ?1, 1, 1)",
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
        assert!(
            open_estate(&connection, Uuid::from_u128(9))
                .await
                .unwrap()
                .is_none()
        );
    }
}

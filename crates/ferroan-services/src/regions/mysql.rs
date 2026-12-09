/*
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the OpenSimulator Project nor the
 *       names of its contributors may be used to endorse or promote products
 *       derived from this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
 * EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
 * WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
 * DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
 * DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
 * (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
 * LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
 * ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
 * (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
 * SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
 */

// Ported to Rust for Ferroan from
//   Source/OpenSim.Data.MySQL/MySQLRegionData.cs
//   Source/OpenSim.Data.MySQL/MySQLFramework.cs (ExecuteNonQuery)
//   Source/OpenSim.Data.MySQL/Resources/GridStore.migrations (GridStore 10 and 11)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IRegionData` on the MySQL `GridStore` version 11 `regions` table.
//!
//! `MySQLFramework.ExecuteNonQueryWithConnection` catches every exception and
//! answers zero, so a refused statement reaches the caller as `false` and
//! never as an error. The integer columns are bound as strings, as C# binds
//! `posX.ToString()`, and the name search escapes `LIKE` with `escape x'5C'`
//! (`MySQLRegionData.cs` 65–68).
//!
//! Every column is read through `CAST(... AS CHAR)`, which is what C#'s
//! `result[s].ToString()` produces for a text or integer cell and leaves NULL
//! as NULL. The column list is the version 11 schema in order; a migration
//! that adds a column needs it added here, and `require_stores` reports the
//! version change first. C# fills the field map in `Dictionary` order and
//! Ferroan in sorted order, which no statement or reply reads.
//!
//! The two id cells read the way `DBGuid.FromDB` reads them
//! (`MySQLRegionData.cs` 233–234, `DBGuids.cs` 42–65): `uuid` is
//! `varchar(36)`, so the connector hands the reader a string, and a NULL or
//! unparseable cell is the nil UUID and never refuses the lookup; `ScopeID`
//! is `char(36)`, which the connector reads as a `Guid` and throws on when
//! malformed, so a bad cell there refuses the row as the pin's does.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use sqlx::{MySqlPool, Row, mysql::MySqlRow};
use uuid::Uuid;

use super::{
    MAX_RESULTS, MAX_ROW_BYTES, MAXIMUM_REGION_SIZE, RegionData, RegionFlag, RegionFuture,
    RegionStore, RegionStoreError, check, contains, overlaps,
};
use crate::agentprefs::model::parse_uuid;
use ferroan_diag::{REGIONS_RESULTS, REGIONS_ROW_BYTES};

/// The `regions` table of the `GridStore` version 11 migration, in schema
/// order. The first five are read into the row; the rest fill its field map.
pub(super) const COLUMNS: [&str; 38] = [
    "uuid",
    "regionHandle",
    "regionName",
    "regionRecvKey",
    "regionSendKey",
    "regionSecret",
    "regionDataURI",
    "serverIP",
    "serverPort",
    "serverURI",
    "locX",
    "locY",
    "locZ",
    "eastOverrideHandle",
    "westOverrideHandle",
    "southOverrideHandle",
    "northOverrideHandle",
    "regionAssetURI",
    "regionAssetRecvKey",
    "regionAssetSendKey",
    "regionUserURI",
    "regionUserRecvKey",
    "regionUserSendKey",
    "regionMapTexture",
    "serverHttpPort",
    "serverRemotingPort",
    "owner_uuid",
    "originUUID",
    "access",
    "ScopeID",
    "sizeX",
    "sizeY",
    "flags",
    "last_seen",
    "PrincipalID",
    "Token",
    "parcelMapTexture",
    "viewerLocalAddress",
];

/// The five columns `MySQLRegionData.RunCommand` leaves out of the field map
/// (246–255). The comparison is ordinal and exact, as the C# is.
pub(super) const STRUCTURAL: [&str; 5] = ["uuid", "ScopeID", "regionName", "locX", "locY"];

/// `select CAST(\`uuid\` AS CHAR) AS \`uuid\`, ...` over all 38 columns.
static SELECT: LazyLock<String> = LazyLock::new(|| {
    let mut text = String::from("select ");
    for (index, name) in COLUMNS.iter().enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        text.push_str("CAST(`");
        text.push_str(name);
        text.push_str("` AS CHAR) AS `");
        text.push_str(name);
        text.push('`');
    }
    text
});

/// The realm `[GridService] Realm` names; `GridServiceBase.cs` 43 defaults it.
pub const DEFAULT_REALM: &str = "regions";

/// The `regions` store on MySQL. This does not run the `GridStore` migration;
/// the pinned plugin's constructor does.
#[derive(Clone)]
pub struct MySqlRegionData {
    pool: MySqlPool,
    realm: String,
}

impl MySqlRegionData {
    /// Open realm `regions`.
    pub fn open(pool: MySqlPool) -> Result<Self, RegionStoreError> {
        Self::new(pool, DEFAULT_REALM)
    }

    /// Open the table `[GridService] Realm` names. Anything that is not one
    /// identifier is refused, because the name is interpolated.
    pub fn new(pool: MySqlPool, realm: &str) -> Result<Self, RegionStoreError> {
        if !crate::sql_ident(realm) {
            return Err(RegionStoreError::Realm);
        }
        Ok(Self {
            pool,
            realm: realm.to_owned(),
        })
    }

    /// `select CAST(...) AS ..., ... from \<realm\>`, the statement shape every
    /// read uses.
    fn from(&self) -> String {
        format!("{} from `{}`", *SELECT, self.realm)
    }
}

/// `MySQLFramework.ExecuteNonQueryWithConnection` returns zero on a refused
/// statement and logs it. A server message can quote the rejected value, so
/// only the number and the SQL state are kept.
fn wrote(result: Result<sqlx::mysql::MySqlQueryResult, sqlx::Error>) -> bool {
    match result {
        Ok(result) => result.rows_affected() != 0,
        Err(error) => {
            if let Some(db) = error
                .as_database_error()
                .and_then(|e| e.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
            {
                tracing::warn!(
                    number = db.number(),
                    sqlstate = db.code(),
                    "MySQL regions statement failed"
                );
            } else {
                tracing::warn!(error = %error, "MySQL regions statement failed");
            }
            false
        }
    }
}

fn text(row: &MySqlRow, column: &str) -> Result<Option<String>, RegionStoreError> {
    row.try_get::<Option<String>, _>(column)
        .map_err(|_| RegionStoreError::Row)
}

/// `Convert.ToInt32` of a NULL cell throws `InvalidCastException`, because
/// `DBNull.ToInt32` does, so the pinned reader refuses a whole lookup that
/// returns a row with no position (`MySQLRegionData.cs` 237–240, TB271). Ferroan
/// refuses it the same way rather than invent a zero.
fn number(row: &MySqlRow, column: &str) -> Result<i32, RegionStoreError> {
    text(row, column)?
        .and_then(|value| value.parse::<i32>().ok())
        .ok_or(RegionStoreError::Row)
}

/// The `ScopeID` cell. `char(36)` makes MySqlConnector read the cell as a
/// `Guid` and throw `FormatException` on a malformed one (measured against
/// MySqlConnector 2.6.2: "Could not parse CHAR(36) value as Guid"), so
/// `DBGuid.FromDB` never sees a bad string there and the pin refuses the
/// whole lookup; Ferroan refuses it the same way. The `uuid` cell is
/// `varchar(36)` and reads through [`db_guid`] instead.
fn identifier(row: &MySqlRow, column: &str) -> Result<Uuid, RegionStoreError> {
    text(row, column)?
        .and_then(|value| Uuid::parse_str(value.trim_matches(' ')).ok())
        .ok_or(RegionStoreError::Row)
}

/// `DBGuid.FromDB` on the `uuid` cell (`MySQLRegionData.cs` 233,
/// `DBGuids.cs` 42–65). The column is `varchar(36)`, so the connector hands
/// the reader a string, and `FromDB` answers the nil UUID for a NULL cell
/// (44–45) and for a string `UUID.TryParse` rejects (49–53). OpenMetaverse
/// 1.2.9 `UUID.TryParse` accepts a hyphenated 36-character id or 32 hex
/// characters in either case, padded with ASCII spaces only; braces, a
/// `urn:uuid:` prefix and any other text fail, and [`parse_uuid`] is that
/// parser. The shipped schema makes `uuid` a `NOT NULL` primary key, so the
/// NULL branch is fidelity to `FromDB`, not a row this table can hold. A bad
/// id never refuses the lookup: the row stays in every list with the nil
/// UUID, as `cargo xtask grid cross mysql` checks on both sides.
fn db_guid(row: &MySqlRow, column: &str) -> Result<Uuid, RegionStoreError> {
    Ok(text(row, column)?
        .as_deref()
        .and_then(parse_uuid)
        .unwrap_or_default())
}

/// `MySQLRegionData.RunCommand` (217–272). A NULL cell reads as null in the
/// field map and `regionName.ToString()` on a NULL cell reads as the empty
/// string (236), but a NULL among the four numeric cells throws (237–240).
/// The two id cells read through `DBGuid.FromDB` (233–234): [`db_guid`] for
/// the `varchar(36)` `uuid`, [`identifier`] for the `char(36)` `ScopeID`.
fn decode(row: &MySqlRow) -> Result<Arc<RegionData>, RegionStoreError> {
    // The structural cells come first, so the running total below starts from
    // the same terms `validate` sums — the region name, the constant 72 and
    // both id strings — and a refusal mid-loop reports that formula's total
    // at the point it passes the bound.
    let region_name = text(row, "regionName")?.unwrap_or_default();
    let region_id = db_guid(row, "uuid")?;
    let scope_id = identifier(row, "ScopeID")?;
    let loc_x = number(row, "locX")?;
    let loc_y = number(row, "locY")?;
    let size_x = number(row, "sizeX")?;
    let size_y = number(row, "sizeY")?;
    let mut charged = region_name
        .len()
        .saturating_add(72)
        .saturating_add(region_id.to_string().len())
        .saturating_add(scope_id.to_string().len());

    // Every cell is charged as it arrives and the read stops the moment the
    // running total passes the bound — before the copy is inserted and before
    // the next cell is read.
    let mut data = BTreeMap::new();
    for name in COLUMNS {
        if STRUCTURAL.contains(&name) {
            continue;
        }
        let value = text(row, name)?;
        charged = charged
            .saturating_add(name.len())
            .saturating_add(value.as_ref().map_or(0, String::len));
        check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, charged)?;
        data.insert(name.to_owned(), value);
    }
    let region = Arc::new(RegionData::new(
        region_id,
        scope_id,
        region_name,
        loc_x,
        loc_y,
        size_x,
        size_y,
        data,
    ));
    // A row from the server is outside input like any other, so the field and
    // byte bounds a store enforces are enforced on the way back too; the
    // loop above is the early refusal, this stays the aggregate check.
    region.validate()?;
    Ok(region)
}

/// One `select` with the result bound the way `RunCommand` bounds it: every
/// row is read, and the lookup is refused past [`MAX_RESULTS`]. The rows are
/// decoded as they arrive, so a row past [`MAX_ROW_BYTES`] stops the read
/// instead of joining a result set the driver has already buffered in full.
async fn rows(
    pool: &MySqlPool,
    sql: &str,
    binds: &[Option<String>],
) -> Result<Vec<Arc<RegionData>>, RegionStoreError> {
    use futures_util::TryStreamExt;

    let bounded = format!("{sql} limit ?");
    let mut query = sqlx::query(&bounded);
    for bind in binds {
        query = query.bind(bind.as_deref());
    }
    let mut conn = pool.acquire().await?;
    let mut stream = query.bind((MAX_RESULTS + 1) as u32).fetch(&mut *conn);
    let mut found = Vec::new();
    while let Some(row) = stream.try_next().await? {
        check(REGIONS_RESULTS, MAX_RESULTS, found.len() + 1)?;
        found.push(decode(&row)?);
    }
    Ok(found)
}

impl RegionStore for MySqlRegionData {
    /// `MySQLRegionData.Store` (291–349). The caller's row loses its reserved
    /// keys and its name is cut to 128 UTF-16 code units before either
    /// statement is built. `regionName` is bound but the update never sets it.
    fn store(&self, data: Arc<RegionData>) -> RegionFuture<'_, bool> {
        Box::pin(async move {
            data.validate()?;
            data.remove_reserved_fields();
            data.truncate_region_name();

            let fields = data.data();
            let mut names: Vec<&str> = Vec::with_capacity(fields.len());
            let mut values: Vec<Option<String>> = Vec::with_capacity(fields.len());
            for (name, value) in &fields {
                if !crate::sql_ident(name) {
                    // C# interpolates the name, the statement fails, and
                    // ExecuteNonQuery answers zero.
                    return Ok(false);
                }
                check(
                    REGIONS_ROW_BYTES,
                    MAX_ROW_BYTES,
                    name.len().max(value.as_ref().map_or(0, String::len)),
                )?;
                names.push(name);
                values.push(value.clone());
            }

            let mut update = format!(
                "update `{realm}` set locX = ?, locY = ?, sizeX = ?, sizeY = ?",
                realm = self.realm
            );
            let mut binds: Vec<Option<String>> = vec![
                Some(data.pos_x().to_string()),
                Some(data.pos_y().to_string()),
                Some(data.size_x().to_string()),
                Some(data.size_y().to_string()),
            ];
            for name in &names {
                update.push_str(", `");
                update.push_str(name);
                update.push_str("` = ?");
            }
            binds.extend(values.iter().cloned());
            update.push_str(" where uuid = ?");
            binds.push(Some(data.region_id().to_string()));
            let scoped = !data.scope_id().is_nil();
            if scoped {
                update.push_str(" and ScopeID = ?");
                binds.push(Some(data.scope_id().to_string()));
            }

            let mut conn = self.pool.acquire().await?;
            if wrote(execute(&update, &binds, &mut conn).await) {
                return Ok(true);
            }

            // C# adds `?regionName` to both statements. The update never uses
            // it, so a stored row keeps the name it already had.
            let mut insert = format!(
                "insert into `{realm}` (`uuid`, `ScopeID`, `locX`, `locY`, `sizeX`, `sizeY`, `regionName`",
                realm = self.realm
            );
            let mut insert_binds: Vec<Option<String>> = vec![
                Some(data.region_id().to_string()),
                Some(data.scope_id().to_string()),
                Some(data.pos_x().to_string()),
                Some(data.pos_y().to_string()),
                Some(data.size_x().to_string()),
                Some(data.size_y().to_string()),
                Some(data.region_name()),
            ];
            for name in &names {
                insert.push_str(", `");
                insert.push_str(name);
                insert.push('`');
            }
            insert.push(')');
            insert.push_str(" values (?, ?, ?, ?, ?, ?, ?");
            for _ in &names {
                insert.push_str(", ?");
            }
            insert.push(')');
            insert_binds.extend(values.iter().cloned());

            Ok(wrote(execute(&insert, &insert_binds, &mut conn).await))
        })
    }

    fn get_by_id(&self, region_id: Uuid, scope: Uuid) -> RegionFuture<'_, Option<Arc<RegionData>>> {
        Box::pin(async move {
            let mut sql = format!("{} where uuid = ?", self.from());
            let mut binds = vec![Some(region_id.to_string())];
            if !scope.is_nil() {
                sql.push_str(" and ScopeID = ?");
                binds.push(Some(scope.to_string()));
            }
            let found = rows(&self.pool, &sql, &binds).await?;
            Ok(found.into_iter().next())
        })
    }

    fn get_by_name<'a>(
        &'a self,
        pattern: &'a str,
        scope: Uuid,
    ) -> RegionFuture<'a, Option<Vec<Arc<RegionData>>>> {
        Box::pin(async move {
            check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, pattern.len())?;
            // The pattern arrives escaped by Util.EscapeForLike. x'5C' is the
            // backslash whether or not NO_BACKSLASH_ESCAPES is set.
            let mut sql = format!("{} where regionName like ? escape x'5C'", self.from());
            let mut binds = vec![Some(pattern.to_owned())];
            if !scope.is_nil() {
                sql.push_str(" and ScopeID = ?");
                binds.push(Some(scope.to_string()));
            }
            sql.push_str(" order by regionName");
            // MySQL answers an empty list where nothing matched.
            Ok(Some(rows(&self.pool, &sql, &binds).await?))
        })
    }

    fn get_specific<'a>(
        &'a self,
        name: &'a str,
        scope: Uuid,
    ) -> RegionFuture<'a, Option<Arc<RegionData>>> {
        Box::pin(async move {
            check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, name.len())?;
            let mut sql = format!("{} where regionName = ?", self.from());
            let mut binds = vec![Some(name.to_owned())];
            if !scope.is_nil() {
                sql.push_str(" and ScopeID = ?");
                binds.push(Some(scope.to_string()));
            }
            let found = rows(&self.pool, &sql, &binds).await?;
            Ok(found.into_iter().next())
        })
    }

    fn get_at(
        &self,
        pos_x: i32,
        pos_y: i32,
        scope: Uuid,
    ) -> RegionFuture<'_, Option<Arc<RegionData>>> {
        Box::pin(async move {
            // C# searches from the point down by MaximumRegionSize and takes
            // the first row that contains it. The subtraction wraps, as an
            // unchecked C# int does.
            let (sql, binds) = box_query(
                &self.from(),
                pos_x.wrapping_sub(MAXIMUM_REGION_SIZE),
                pos_x,
                pos_y.wrapping_sub(MAXIMUM_REGION_SIZE),
                pos_y,
                scope,
            );
            let found = rows(&self.pool, &sql, &binds).await?;
            Ok(found.into_iter().find(|row| contains(row, pos_x, pos_y)))
        })
    }

    fn get_range(
        &self,
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        scope: Uuid,
    ) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        Box::pin(async move {
            let (sql, binds) = box_query(
                &self.from(),
                start_x.wrapping_sub(MAXIMUM_REGION_SIZE),
                end_x,
                start_y.wrapping_sub(MAXIMUM_REGION_SIZE),
                end_y,
                scope,
            );
            let found = rows(&self.pool, &sql, &binds).await?;
            Ok(found
                .into_iter()
                .filter(|row| overlaps(row, start_x, start_y, end_x, end_y))
                .collect())
        })
    }

    fn delete(&self, region_id: Uuid) -> RegionFuture<'_, bool> {
        Box::pin(async move {
            let mut conn = self.pool.acquire().await?;
            Ok(wrote(
                sqlx::query(&format!("delete from `{}` where uuid = ?", self.realm))
                    .bind(region_id.to_string())
                    .execute(&mut *conn)
                    .await,
            ))
        })
    }

    fn get_flagged(&self, flag: RegionFlag, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        Box::pin(async move {
            let mut sql = format!("{} where (flags & {}) <> 0", self.from(), flag.as_bits());
            let mut binds = Vec::new();
            if !scope.is_nil() {
                sql.push_str(" and ScopeID = ?");
                binds.push(Some(scope.to_string()));
            }
            rows(&self.pool, &sql, &binds).await
        })
    }
}

/// The `locX between ? and ? and locY between ? and ?` shape both position
/// reads use, with the scope clause and its bind when the scope is not zero.
fn box_query(
    from: &str,
    start_x: i32,
    end_x: i32,
    start_y: i32,
    end_y: i32,
    scope: Uuid,
) -> (String, Vec<Option<String>>) {
    let mut sql = format!("{from} where locX between ? and ? and locY between ? and ?");
    let mut binds = vec![
        Some(start_x.to_string()),
        Some(end_x.to_string()),
        Some(start_y.to_string()),
        Some(end_y.to_string()),
    ];
    if !scope.is_nil() {
        sql.push_str(" and ScopeID = ?");
        binds.push(Some(scope.to_string()));
    }
    (sql, binds)
}

async fn execute(
    sql: &str,
    binds: &[Option<String>],
    conn: &mut sqlx::pool::PoolConnection<sqlx::MySql>,
) -> Result<sqlx::mysql::MySqlQueryResult, sqlx::Error> {
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = query.bind(bind.as_deref());
    }
    query.execute(&mut **conn).await
}

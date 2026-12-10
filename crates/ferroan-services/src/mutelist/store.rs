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
//   Source/OpenSim.Data/IMuteListData.cs
//   Source/OpenSim.Data.SQLite/SQLiteMuteListData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLMuteListData.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLMuteListData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IMuteListData` for the three SQL plugins.
//!
//! The three agree on the statements and disagree on three answers:
//!
//! * SQLite and MySQL `Delete` answer true only when a row went. PostgreSQL
//!   answers true always, so deleting a mute that is not there still answers
//!   Success.
//! * SQLite's `MuteListStore` version 1 keys the table on `AgentID` alone, so
//!   one agent keeps one mute and a second store replaces the first. MySQL keys
//!   on the triple and PostgreSQL on the triple since its version 2 (TB34,
//!   fixed at this pin), so an agent keeps many.
//! * MySQL's row converter sets a uuid field from `DBGuid.FromDB`, which is null
//!   for a column that does not parse, so one bad `MuteID` makes the whole `get`
//!   for that agent answer Failure. SQLite and PostgreSQL seed `UUID.Zero` and
//!   answer the zero uuid. See [`UuidField`] and TB263.
//!
//! SQLite and MySQL `Store` bind every column as the text `ToString` gives and
//! are a `REPLACE`. PostgreSQL binds the two ids and the name as text and the
//! three integers as integers, updates on the pin's one unique key
//! (`AgentID`, `MuteID`, `MuteName`) and inserts when that matches nothing.
//!
//! Ferroan stops a read at [`MAX_ROWS`] rows or [`MAX_ROW_BYTES`] of column
//! text and refuses past it, because the service turns every row it read into
//! reply text. The measurement runs in SQL: every cell of a row whose own
//! measured total passes the bound is projected as NULL, so an oversized cell
//! reaches neither the driver nor a Rust `String`, as the inventory and avatar
//! stores do. C#'s plugins return every row the query finds.

use std::collections::BTreeMap;

use ferroan_db::{Backend, Pool};
use ferroan_diag::{self, Kind};
use futures_util::TryStreamExt;
use sqlx::Row;
use uuid::Uuid;

use super::model::{MuteData, MuteRow, TABLE, UuidField};

/// Rows one read may return before Ferroan refuses.
pub const MAX_ROWS: usize = 4096;

/// Total column text one read may keep before Ferroan refuses. A row is at
/// most 36 + 36 + 64 + 11 + 11 + 11 characters at the pin's schema, so this
/// is about 6,200 rows of the widest row, and 4,096 of them stay under 1 MiB:
/// the row count bound trips first.
pub const MAX_ROW_BYTES: usize = 1024 * 1024;

/// The measured total of one row, projected under this name beside the
/// columns, as the friends and inventory stores' `TEXT_BYTES` is.
const TEXT_BYTES: &str = "ferroan_text_bytes";

/// The six columns of the read, in the order the row converter reads them.
const MUTELIST_COLUMNS: [&str; 6] = [
    "AgentID",
    "MuteID",
    "MuteName",
    "MuteType",
    "MuteFlags",
    "Stamp",
];

/// The bytes of one column as the backend measures them, without copying the
/// cell: SQLite has no declared width for a column, so a stored cell can be
/// far wider than the pin's `char(36)`/`varchar(64)`, and the measurement is
/// what keeps an oversized cell out of the driver. `$column` is already
/// quoted for the dialect, so the three agree on one identifier.
fn cell_bytes(backend: Backend, column: &str) -> String {
    match backend {
        Backend::Sqlite => format!("length(CAST({column} AS BLOB))"),
        Backend::Mysql => format!("octet_length({column})"),
        // PostgreSQL has no `octet_length(integer)` and no implicit
        // integer-to-text cast, and the pin's `MuteList` declares `MuteType`,
        // `MuteFlags` and `Stamp` as `int4` (`MuteListStore.migrations`
        // VERSION 1), so every column is cast to its text spelling before the
        // measurement: `::text` of a varchar answers the same octet length
        // `octet_length` already gave, and of an integer the octet length of
        // the decimal text C#'s reader materialises with `Convert.ToString`,
        // which is the text the read keeps.
        Backend::Postgres => format!("octet_length({column}::text)"),
    }
}

/// The measured total of one row: the byte lengths of its six cells, each
/// `$quote`d for the dialect. PostgreSQL folds an unquoted identifier to
/// lower case, so its quoted mixed-case columns must be quoted here exactly
/// as the projection quotes them.
fn measured_total(backend: Backend, quote: fn(&str) -> String) -> String {
    MUTELIST_COLUMNS
        .iter()
        .map(|column| format!("coalesce({}, 0)", cell_bytes(backend, &quote(column))))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The six columns of the read, each wrapped in a `CASE WHEN` that answers
/// NULL once the row's own measured total passes the bound, and the total
/// itself as the one column `read_rows` checks before it decodes any of the
/// row. A `select *` would make the driver copy every cell value before that
/// check runs, copying the oversized cell the bound exists to keep out; the
/// wrapped projection answers NULL for it instead. `$quote` wraps an
/// identifier for the backend, so one body serves the three dialects. The rows
/// and the values of a kept row are the ones the pin reads.
fn projection(total: &str, quote: fn(&str) -> String) -> String {
    MUTELIST_COLUMNS
        .iter()
        .map(|column| {
            let name = quote(column);
            format!("case when ({total}) <= {MAX_ROW_BYTES} then {name} end as {name}")
        })
        .chain(std::iter::once(format!("({total}) as {TEXT_BYTES}")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn backtick(column: &str) -> String {
    format!("`{column}`")
}

fn double_quote(column: &str) -> String {
    format!("\"{column}\"")
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("mute-list database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("a mute-list column is not text, a number or a uuid")]
    Row(String),
    #[error("a mute-list read passed its row or byte bound")]
    Limit,
}

/// One column as the text `IDataReader.ToString` gives. A macro, because
/// `try_get` needs the concrete row type of the pool. Two numeric widths, because
/// the pools do not agree on one: a PostgreSQL `integer` and a MySQL `int` decode
/// as `i32` and as nothing wider, and a SQLite integer as `i64`. C#'s reader hands
/// back one `object` and `Convert.ToString` spells all three the same way.
macro_rules! cell {
    ($row:expr, $name:expr) => {{
        match $row.try_get::<Option<String>, _>($name) {
            Ok(Some(text)) => Ok(text),
            Ok(None) => Ok(String::new()),
            Err(_) => match $row.try_get::<Option<i64>, _>($name) {
                Ok(Some(number)) => Ok(number.to_string()),
                Ok(None) => Ok(String::new()),
                Err(_) => match $row.try_get::<Option<i32>, _>($name) {
                    Ok(Some(number)) => Ok(number.to_string()),
                    Ok(None) => Ok(String::new()),
                    Err(_) => match $row.try_get::<Option<Uuid>, _>($name) {
                        Ok(Some(id)) => Ok(id.to_string()),
                        Ok(None) => Ok(String::new()),
                        Err(_) => Err(StoreError::Row($name.to_string())),
                    },
                },
            },
        }
    }};
}

/// Reads every row of one query, bounding what it keeps as it goes. `$uuid` is
/// the rule this plugin's row converter applies to the uuid columns.
macro_rules! read_rows {
    ($pool:expr, $sql:expr, $uuid:expr, $($bind:expr),*) => {{
        let mut result: Vec<MuteRow> = Vec::new();
        let mut bytes = 0usize;
        let mut stream = sqlx::query(&$sql).bind($($bind),*).fetch($pool);
        while let Some(row) = stream.try_next().await? {
            if result.len() == MAX_ROWS {
                ferroan_diag::refuse(
                    ferroan_diag::MUTELIST_ROWS,
                    Kind::Hard,
                    MAX_ROWS as u64,
                    (MAX_ROWS + 1) as u64,
                    "mutelist",
                );
                return Err(StoreError::Limit);
            }
            // The row's own text, measured by the database: the projection
            // has already answered NULL for every cell of a row past the
            // bound, so the driver copied none of it and refusing here loses
            // nothing the read keeps. The running total below counts the
            // materialized text of the rows that pass, exactly as it did
            // before the measurement was added. The measured total is an
            // integer the three pools spell at two widths — SQLite and a
            // MySQL `bigint` decode it as `i64`, a PostgreSQL `integer` and a
            // MySQL `int` as `i32`, exactly as the `cell!` reads below — so
            // try the wider decode first and fall back to the narrower.
            let declared = row
                .try_get::<i64, _>(TEXT_BYTES)
                .or_else(|_| row.try_get::<i32, _>(TEXT_BYTES).map(i64::from))
                .map_err(StoreError::Db)?;
            if declared > MAX_ROW_BYTES as i64 {
                ferroan_diag::refuse(
                    ferroan_diag::MUTELIST_ROW_BYTES,
                    Kind::Hard,
                    MAX_ROW_BYTES as u64,
                    u64::try_from(declared).unwrap_or(u64::MAX),
                    "mutelist",
                );
                return Err(StoreError::Limit);
            }
            let mut data = BTreeMap::new();
            for column in ["AgentID", "MuteID", "MuteName", "MuteType", "MuteFlags", "Stamp"] {
                let text = cell!(row, column)?;
                bytes = bytes.saturating_add(text.len());
                data.insert(column.to_string(), text);
            }
            if bytes > MAX_ROW_BYTES {
                ferroan_diag::refuse(
                    ferroan_diag::MUTELIST_ROW_BYTES,
                    Kind::Hard,
                    MAX_ROW_BYTES as u64,
                    bytes as u64,
                    "mutelist",
                );
                return Err(StoreError::Limit);
            }
            result.push(MuteRow::new(data, $uuid));
        }
        Ok(result)
    }};
}

pub struct MuteListStore {
    pool: Pool,
}

impl MuteListStore {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub const fn backend(&self) -> Backend {
        self.pool.backend()
    }

    pub async fn close(self) {
        self.pool.close().await;
    }

    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.pool.occupancy()
    }

    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.pool.closer()
    }

    /// `Get(UUID agentID)`, which is `base.Get("AgentID", agentID.ToString())`.
    pub async fn get(&self, agent: Uuid) -> Result<Vec<MuteRow>, StoreError> {
        let principal = agent.to_string();
        match self.backend() {
            Backend::Sqlite => {
                let Some(pool) = self.pool.sqlite() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let total = measured_total(Backend::Sqlite, backtick);
                let sql = format!(
                    "select {} from {TABLE} where `AgentID` in (?)",
                    projection(&total, backtick)
                );
                read_rows!(pool, sql, UuidField::Zero, principal)
            }
            Backend::Mysql => {
                let Some(pool) = self.pool.mysql() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let total = measured_total(Backend::Mysql, backtick);
                let sql = format!(
                    "select {} from {TABLE} where `AgentID` = ?",
                    projection(&total, backtick)
                );
                read_rows!(pool, sql, UuidField::Null, principal)
            }
            Backend::Postgres => {
                let Some(pool) = self.pool.postgres() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let total = measured_total(Backend::Postgres, double_quote);
                let sql = format!(
                    r#"SELECT {} FROM {TABLE} WHERE "AgentID" = $1"#,
                    projection(&total, double_quote)
                );
                read_rows!(pool, sql, UuidField::Zero, principal)
            }
        }
    }

    /// `Store(MuteData)`.
    pub async fn store(&self, data: &MuteData) -> Result<bool, StoreError> {
        match self.backend() {
            Backend::Postgres => {
                let Some(pool) = self.pool.postgres() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                // The pin's `MuteList` has one unique key since version 2, the
                // triple (`AgentID`, `MuteID`, `MuteName`), which is what C#'s
                // `GetConstraints` reads back and what its `UPDATE` matches on.
                // No backslash continuations: this is a raw string, so a `\` at
                // the end of a line is a character of the statement and
                // PostgreSQL rejects it. The fixture caught exactly that.
                let update = format!(
                    r#"UPDATE {TABLE} SET "AgentID" = $1, "MuteID" = $2, "MuteName" = $3,
                       "MuteType" = $4, "MuteFlags" = $5, "Stamp" = $6
                       WHERE "AgentID" = $1 AND "MuteID" = $2 AND "MuteName" = $3"#
                );
                let updated = sqlx::query(&update)
                    .bind(data.agent_id.to_string())
                    .bind(data.mute_id.to_string())
                    .bind(&data.mute_name)
                    .bind(data.mute_type)
                    .bind(data.mute_flags)
                    .bind(data.stamp)
                    .execute(pool)
                    .await?
                    .rows_affected();
                if updated > 0 {
                    return Ok(true);
                }
                let insert = format!(
                    r#"INSERT INTO {TABLE} ("AgentID","MuteID","MuteName","MuteType","MuteFlags","Stamp")
                       VALUES ($1, $2, $3, $4, $5, $6)"#
                );
                let inserted = sqlx::query(&insert)
                    .bind(data.agent_id.to_string())
                    .bind(data.mute_id.to_string())
                    .bind(&data.mute_name)
                    .bind(data.mute_type)
                    .bind(data.mute_flags)
                    .bind(data.stamp)
                    .execute(pool)
                    .await?
                    .rows_affected();
                Ok(inserted > 0)
            }
            Backend::Sqlite | Backend::Mysql => {
                // C# binds every column as the text `ToString` gives, and the
                // column affinity converts the three integers.
                let sql = format!(
                    "replace into {TABLE} (`AgentID`,`MuteID`,`MuteName`,`MuteType`,`MuteFlags`,`Stamp`) \
                     values (?, ?, ?, ?, ?, ?)"
                );
                let changed = match self.backend() {
                    Backend::Sqlite => {
                        let Some(pool) = self.pool.sqlite() else {
                            return Err(StoreError::Db(sqlx::Error::PoolClosed));
                        };
                        sqlx::query(&sql)
                            .bind(data.agent_id.to_string())
                            .bind(data.mute_id.to_string())
                            .bind(&data.mute_name)
                            .bind(data.mute_type.to_string())
                            .bind(data.mute_flags.to_string())
                            .bind(data.stamp.to_string())
                            .execute(pool)
                            .await?
                            .rows_affected()
                    }
                    Backend::Mysql => {
                        let Some(pool) = self.pool.mysql() else {
                            return Err(StoreError::Db(sqlx::Error::PoolClosed));
                        };
                        sqlx::query(&sql)
                            .bind(data.agent_id.to_string())
                            .bind(data.mute_id.to_string())
                            .bind(&data.mute_name)
                            .bind(data.mute_type.to_string())
                            .bind(data.mute_flags.to_string())
                            .bind(data.stamp.to_string())
                            .execute(pool)
                            .await?
                            .rows_affected()
                    }
                    Backend::Postgres => 0,
                };
                Ok(changed > 0)
            }
        }
    }

    /// `Delete(UUID agentID, UUID muteID, string muteName)`. PostgreSQL answers
    /// true whether or not a row went.
    pub async fn delete(&self, agent: Uuid, mute: Uuid, name: &str) -> Result<bool, StoreError> {
        let principal = agent.to_string();
        let mute_id = mute.to_string();
        match self.backend() {
            Backend::Sqlite => {
                let Some(pool) = self.pool.sqlite() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = format!(
                    "delete from {TABLE} where `AgentID` = ? and `MuteID` = ? and `MuteName` = ?"
                );
                let changed = sqlx::query(&sql)
                    .bind(&principal)
                    .bind(&mute_id)
                    .bind(name)
                    .execute(pool)
                    .await?
                    .rows_affected();
                Ok(changed > 0)
            }
            Backend::Mysql => {
                let Some(pool) = self.pool.mysql() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = format!(
                    "delete from {TABLE} where AgentID = ? and MuteID = ? and MuteName = ?"
                );
                let changed = sqlx::query(&sql)
                    .bind(&principal)
                    .bind(&mute_id)
                    .bind(name)
                    .execute(pool)
                    .await?
                    .rows_affected();
                Ok(changed > 0)
            }
            Backend::Postgres => {
                let Some(pool) = self.pool.postgres() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = format!(
                    r#"DELETE FROM {TABLE} WHERE "AgentID" = $1 and "MuteID" = $2 and "MuteName" = $3"#
                );
                sqlx::query(&sql)
                    .bind(&principal)
                    .bind(&mute_id)
                    .bind(name)
                    .execute(pool)
                    .await?;
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! The measurement SQL each dialect builds, without a live server. The
    //! PostgreSQL arm answers `octet_length(col::text)` because the pin's
    //! `MuteList` declares `MuteType`, `MuteFlags` and `Stamp` as `int4` and
    //! PostgreSQL has no `octet_length(integer)` — the review round's fix,
    //! recorded in `docs/found/Q579.md`. A regression to the bare form fails
    //! here; the pin-migrated replay stays `postgres_mutelist_http_matches_the_pin`.

    use super::*;

    /// One column measured each way, exactly as the three dialects spell it.
    #[test]
    fn each_backend_measures_a_column_its_own_way() {
        let quoted = double_quote("MuteType");
        assert_eq!(
            cell_bytes(Backend::Sqlite, &quoted),
            "length(CAST(\"MuteType\" AS BLOB))"
        );
        assert_eq!(
            cell_bytes(Backend::Mysql, &backtick("MuteType")),
            "octet_length(`MuteType`)"
        );
        assert_eq!(
            cell_bytes(Backend::Postgres, &quoted),
            "octet_length(\"MuteType\"::text)"
        );
    }

    /// The PostgreSQL total casts all six columns to text, and the bare form
    /// PostgreSQL rejects is refused too: `octet_length("MuteType")` without
    /// the cast answers `function octet_length(integer) does not exist` for
    /// the three int4 columns of the pin's schema.
    #[test]
    fn the_postgres_total_casts_every_column_to_text() {
        let total = measured_total(Backend::Postgres, double_quote);
        for column in MUTELIST_COLUMNS {
            let quoted = double_quote(column);
            assert!(
                total.contains(&format!("coalesce(octet_length({quoted}::text), 0)")),
                "the PostgreSQL total does not measure {column} as text: {total}"
            );
            assert!(
                !total.contains(&format!("octet_length({quoted})")),
                "the PostgreSQL total measures {column} without its text cast: {total}"
            );
        }
        // The pin's three int4 columns by name: the defect was theirs.
        for column in ["MuteType", "MuteFlags", "Stamp"] {
            assert!(
                total.contains(&format!("\"{column}\"::text")),
                "the PostgreSQL total lost the int4 column's text cast: {total}"
            );
        }
    }

    /// The whole PostgreSQL total, summed in the row converter's column order.
    #[test]
    fn the_postgres_total_is_the_six_cast_columns_summed() {
        let expected = [
            "coalesce(octet_length(\"AgentID\"::text), 0)",
            "coalesce(octet_length(\"MuteID\"::text), 0)",
            "coalesce(octet_length(\"MuteName\"::text), 0)",
            "coalesce(octet_length(\"MuteType\"::text), 0)",
            "coalesce(octet_length(\"MuteFlags\"::text), 0)",
            "coalesce(octet_length(\"Stamp\"::text), 0)",
        ]
        .join(" + ");
        assert_eq!(measured_total(Backend::Postgres, double_quote), expected);
    }

    /// The projection wraps every column in the bound and answers the measured
    /// total once more under its own name, PostgreSQL identifiers quoted.
    #[test]
    fn the_projection_wraps_every_column_and_answers_the_total() {
        let total = measured_total(Backend::Postgres, double_quote);
        let projected = projection(&total, double_quote);
        for column in MUTELIST_COLUMNS {
            let quoted = double_quote(column);
            assert!(
                projected.contains(&format!(
                    "case when ({total}) <= {MAX_ROW_BYTES} then {quoted} end as {quoted}"
                )),
                "the projection lost the bound for {column}: {projected}"
            );
        }
        assert!(
            projected.ends_with(&format!("({total}) as {TEXT_BYTES}")),
            "the projection lost the measured total: {projected}"
        );
    }
}

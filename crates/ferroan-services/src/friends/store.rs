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
//   Source/OpenSim.Data/IFriendsData.cs
//   Source/OpenSim.Data/SqlLike.cs
//   Source/OpenSim.Data.SQLite/SQLiteFriendsData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLFriendsData.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLFriendsData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IFriendsData` for the three SQL plugins.
//!
//! The three backends do not agree on the text lookup, and the disagreement is
//! observable, so each is ported as it is:
//!
//! * SQLite matches `PrincipalID` exactly, for the uuid lookup and for the
//!   text lookup alike, and its `CASE` answers an integer `-1` where the other
//!   two answer text.
//! * MySQL matches the text lookup as a prefix with `SqlLike` escaping (TB47,
//!   fixed at this pin), so a uuid also finds its Hypergrid `uuid;url;name`
//!   row, and an empty id finds nothing.
//! * PostgreSQL parses the text id as a uuid and answers no rows when it is not
//!   one, so a Hypergrid id finds nothing there, and its `Delete(string, string)`
//!   refuses an id that is not a uuid. Its `GetFriends(Guid)` overload converts
//!   instead of calling itself (TB48, fixed at this pin).
//!
//! SQLite and MySQL `Store` are a `REPLACE` of `PrincipalID`, `Friend` and
//! `Flags`. `Offered` is not in that column list, so a replace deletes the row
//! and re-inserts it with `Offered` at its default. PostgreSQL updates the row
//! on the pin's one unique key and inserts when that matches nothing, and its
//! `UPDATE` leaves `Offered` alone.
//!
//! SQLite and MySQL `Delete` answer true whether or not a row went.
//!
//! Ferroan stops a read at [`MAX_ROWS`] rows or [`MAX_ROW_BYTES`] of column
//! text and refuses past it, because the reply copies every row it read. The
//! measurement runs in SQL: every cell of a row whose own measured total
//! passes the bound is projected as NULL, so an oversized cell reaches
//! neither the driver nor a Rust `String`, as the inventory and avatar stores
//! do. C#'s plugins return every row the query finds. The realm is used as C#
//! uses it: unquoted in the table position, and checked as an identifier by
//! [`FriendsStore::new`].

use std::collections::BTreeMap;

use ferroan_db::{Backend, Pool};
use ferroan_diag::{self, Kind};
use futures_util::TryStreamExt;
use sqlx::Row;

use super::model::FriendRow;
use crate::dotnet::like_prefix_pattern;

/// Rows one read may return before Ferroan refuses.
pub const MAX_ROWS: usize = 4096;

/// Total column text one read may keep before Ferroan refuses. A row is at
/// most 36 + 255 + 16 + 32 + 16 characters at the pin's schema, so this is
/// about 2,950 rows of the widest row; 4,096 rows of uuid-width text, near
/// 100 bytes a row, are 400 KB, so the row count bound normally trips first.
pub const MAX_ROW_BYTES: usize = 1024 * 1024;

/// The measured total of one row, projected under this name beside the
/// columns, as the inventory store's `TEXT_BYTES` is.
const TEXT_BYTES: &str = "ferroan_text_bytes";

/// The bytes of one column as the backend measures them, without copying the
/// cell: SQLite has no declared width for a column, so a stored cell can be
/// far wider than the pin's `char(36)`/`varchar(255)`, and the measurement is
/// what keeps an oversized cell out of the driver.
fn cell_bytes(backend: Backend, column: &str) -> String {
    match backend {
        Backend::Sqlite => format!("length(CAST({column} AS BLOB))"),
        Backend::Mysql | Backend::Postgres => format!("octet_length({column})"),
    }
}

/// The measured total of one joined row: the five text sources the read
/// keeps. `TheirFlags` is measured through `b.Flags`, the column it is built
/// from; the two-character `-1` a missing reverse row answers is not stored
/// text and the running total below counts the materialized text anyway.
fn measured_total(backend: Backend, columns: [&str; 5]) -> String {
    columns
        .iter()
        .map(|column| format!("coalesce({}, 0)", cell_bytes(backend, column)))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The five columns of the read, each wrapped in a `CASE WHEN` that answers
/// NULL once the row's own measured total passes the bound, and the total
/// itself as the one column `read_rows` checks before it decodes any of the
/// row. A `select a.*` would make the driver copy every cell value before
/// that check runs, copying the oversized cell the bound exists to keep out;
/// the wrapped projection answers NULL for it instead. The rows and the
/// values of a kept row are the ones the pin reads. Unquoted: the statement
/// SQLite and MySQL share.
fn projection(total: &str) -> String {
    format!(
        "case when ({total}) <= {MAX_ROW_BYTES} then a.PrincipalID end as PrincipalID, \
         case when ({total}) <= {MAX_ROW_BYTES} then a.Friend end as Friend, \
         case when ({total}) <= {MAX_ROW_BYTES} then a.Flags end as Flags, \
         case when ({total}) <= {MAX_ROW_BYTES} then a.Offered end as Offered, \
         case when ({total}) <= {MAX_ROW_BYTES} \
         then case when b.Flags is null then -1 else b.Flags end end as TheirFlags, \
         ({total}) as {TEXT_BYTES}"
    )
}

/// The same projection with PostgreSQL's quoted identifiers, and the
/// `'-1'` text the pin's PostgreSQL join answers for a missing reverse row.
fn projection_postgres(total: &str) -> String {
    format!(
        r#"case when ({total}) <= {MAX_ROW_BYTES} then a."PrincipalID" end as "PrincipalID",
           case when ({total}) <= {MAX_ROW_BYTES} then a."Friend" end as "Friend",
           case when ({total}) <= {MAX_ROW_BYTES} then a."Flags" end as "Flags",
           case when ({total}) <= {MAX_ROW_BYTES} then a."Offered" end as "Offered",
           case when ({total}) <= {MAX_ROW_BYTES}
                then case when b."Flags" is null then '-1' else b."Flags" end end as "TheirFlags",
           ({total}) as {TEXT_BYTES}"#
    )
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("friends table name is not an identifier")]
    Realm,
    #[error("friends database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("a friends column is not text, a number or a uuid")]
    Row(String),
    #[error("a friends read passed its row or byte bound")]
    Limit,
}

/// One column as the text `IDataReader.ToString` gives. SQLite has no declared
/// type for the `CASE` that builds `TheirFlags`, so a row with no reverse
/// friendship arrives there as the integer `-1` and as text elsewhere; a
/// PostgreSQL `char(16)` arrives padded. Every spelling reads as the same .NET
/// string, and `FriendRow::my_flags` applies `Convert.ToInt32` to it.
///
/// A macro, because `try_get` needs the concrete row type of the pool.
macro_rules! cell {
    ($row:expr, $name:expr) => {{
        match $row.try_get::<Option<String>, _>($name) {
            Ok(Some(text)) => Ok(text),
            Ok(None) => Ok(String::new()),
            Err(_) => match $row.try_get::<Option<i64>, _>($name) {
                Ok(Some(number)) => Ok(number.to_string()),
                Ok(None) => Ok(String::new()),
                Err(_) => match $row.try_get::<Option<uuid::Uuid>, _>($name) {
                    Ok(Some(id)) => Ok(id.to_string()),
                    Ok(None) => Ok(String::new()),
                    Err(_) => Err(StoreError::Row($name.to_string())),
                },
            },
        }
    }};
}

/// Reads every row of one query, bounding what it keeps as it goes.
macro_rules! read_rows {
    ($pool:expr, $sql:expr, $($bind:expr),*) => {{
        let mut result: Vec<FriendRow> = Vec::new();
        let mut bytes = 0usize;
        let mut stream = sqlx::query(&$sql).bind($($bind),*).fetch($pool);
        while let Some(row) = stream.try_next().await? {
            if result.len() == MAX_ROWS {
                ferroan_diag::refuse(
                    ferroan_diag::FRIENDS_ROWS,
                    Kind::Hard,
                    MAX_ROWS as u64,
                    (MAX_ROWS + 1) as u64,
                    "friends",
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
                    ferroan_diag::FRIENDS_ROW_BYTES,
                    Kind::Hard,
                    MAX_ROW_BYTES as u64,
                    u64::try_from(declared).unwrap_or(u64::MAX),
                    "friends",
                );
                return Err(StoreError::Limit);
            }
            let principal_id = cell!(row, "PrincipalID")?;
            let friend = cell!(row, "Friend")?;
            let flags = cell!(row, "Flags")?;
            let offered = cell!(row, "Offered")?;
            let their_flags = cell!(row, "TheirFlags")?;
            bytes = bytes
                .saturating_add(principal_id.len())
                .saturating_add(friend.len())
                .saturating_add(flags.len())
                .saturating_add(offered.len())
                .saturating_add(their_flags.len());
            if bytes > MAX_ROW_BYTES {
                ferroan_diag::refuse(
                    ferroan_diag::FRIENDS_ROW_BYTES,
                    Kind::Hard,
                    MAX_ROW_BYTES as u64,
                    bytes as u64,
                    "friends",
                );
                return Err(StoreError::Limit);
            }
            let mut data = BTreeMap::new();
            data.insert("Flags".to_string(), flags);
            data.insert("Offered".to_string(), offered);
            data.insert("TheirFlags".to_string(), their_flags);
            result.push(FriendRow {
                principal_id,
                friend,
                data,
            });
        }
        Ok(result)
    }};
}

pub struct FriendsStore {
    pool: Pool,
    realm: String,
}

impl FriendsStore {
    pub fn new(pool: Pool, realm: &str) -> Result<Self, StoreError> {
        if !crate::sql_ident(realm) {
            return Err(StoreError::Realm);
        }
        Ok(Self {
            pool,
            realm: realm.to_string(),
        })
    }

    pub const fn backend(&self) -> Backend {
        self.pool.backend()
    }

    pub fn realm(&self) -> &str {
        &self.realm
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

    /// `GetFriends(UUID)`. All three bind the principal as text: the pin's
    /// `Friends.PrincipalID` is `char(36)` on SQLite, `varchar(255)` on MySQL
    /// and `varchar(255)` on PostgreSQL after version 3, and C#'s
    /// `PGSQLFriendsData` passes `principalID.ToString()` to its parameter.
    pub async fn get_friends(&self, principal: &str) -> Result<Vec<FriendRow>, StoreError> {
        match self.backend() {
            Backend::Sqlite => {
                let Some(pool) = self.pool.sqlite() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = select_exact(&self.realm, Backend::Sqlite);
                read_rows!(pool, sql, principal)
            }
            Backend::Mysql => {
                let Some(pool) = self.pool.mysql() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = select_exact(&self.realm, Backend::Mysql);
                read_rows!(pool, sql, principal)
            }
            Backend::Postgres => {
                let Some(pool) = self.pool.postgres() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = select_postgres(&self.realm);
                read_rows!(pool, sql, principal)
            }
        }
    }

    /// `GetFriends(string)`. Each backend reads it its own way, above.
    pub async fn get_friends_text(&self, principal: &str) -> Result<Vec<FriendRow>, StoreError> {
        match self.backend() {
            Backend::Sqlite => self.get_friends(principal).await,
            Backend::Postgres => {
                // `PGSQLFriendsData.GetFriends(string)` parses the id and hands
                // it to the uuid overload, which binds the canonical spelling,
                // so a 32-hex or spaced id reads the same row. A Hypergrid id
                // is not a uuid and finds nothing.
                let Some(id) = crate::dotnet::parse_uuid(principal) else {
                    return Ok(Vec::new());
                };
                self.get_friends(&id.to_string()).await
            }
            Backend::Mysql => {
                // `MySQLFriendsData.GetFriends(string)` returns no rows for an
                // empty id before it builds a pattern, which would match
                // every principal.
                if principal.is_empty() {
                    return Ok(Vec::new());
                }
                let Some(pool) = self.pool.mysql() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = select_prefix(&self.realm, Backend::Mysql);
                read_rows!(pool, sql, like_prefix_pattern(principal))
            }
        }
    }

    /// `Store`, writing the one `Flags` column the friends service puts in the
    /// row's dictionary.
    pub async fn store(
        &self,
        principal: &str,
        friend: &str,
        flags: &str,
    ) -> Result<bool, StoreError> {
        match self.backend() {
            Backend::Postgres => {
                let Some(pool) = self.pool.postgres() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                // The pin's `Friends` table has one unique key, the primary
                // key on (`PrincipalID`, `Friend`), which is what C#'s
                // `GetConstraints` reads back and what its `UPDATE` matches on.
                let table = self.realm.as_str();
                let update = format!(
                    "UPDATE {table} SET \"PrincipalID\" = $1, \"Friend\" = $2, \"Flags\" = $3 \
                     WHERE \"PrincipalID\" = $1 AND \"Friend\" = $2"
                );
                let updated = sqlx::query(&update)
                    .bind(principal)
                    .bind(friend)
                    .bind(flags)
                    .execute(pool)
                    .await?
                    .rows_affected();
                if updated > 0 {
                    return Ok(true);
                }
                let insert = format!(
                    "INSERT INTO {table} (\"PrincipalID\",\"Friend\",\"Flags\") VALUES ($1, $2, $3)"
                );
                let inserted = sqlx::query(&insert)
                    .bind(principal)
                    .bind(friend)
                    .bind(flags)
                    .execute(pool)
                    .await?
                    .rows_affected();
                Ok(inserted > 0)
            }
            Backend::Sqlite | Backend::Mysql => {
                let sql = replace_sql(&self.realm);
                let changed = match self.backend() {
                    Backend::Sqlite => {
                        let Some(pool) = self.pool.sqlite() else {
                            return Err(StoreError::Db(sqlx::Error::PoolClosed));
                        };
                        sqlx::query(&sql)
                            .bind(principal)
                            .bind(friend)
                            .bind(flags)
                            .execute(pool)
                            .await?
                            .rows_affected()
                    }
                    Backend::Mysql => {
                        let Some(pool) = self.pool.mysql() else {
                            return Err(StoreError::Db(sqlx::Error::PoolClosed));
                        };
                        sqlx::query(&sql)
                            .bind(principal)
                            .bind(friend)
                            .bind(flags)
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

    /// `Delete(string, string)`. SQLite and MySQL answer true whether or not a
    /// row went; PostgreSQL refuses an id that is not a uuid.
    pub async fn delete(&self, principal: &str, friend: &str) -> Result<bool, StoreError> {
        match self.backend() {
            Backend::Postgres => {
                // `Delete(string, string)` refuses an id that is not a uuid and
                // otherwise binds the parsed id's own text.
                let Some(id) = crate::dotnet::parse_uuid(principal) else {
                    return Ok(false);
                };
                self.delete_postgres(&id.to_string(), friend).await
            }
            Backend::Sqlite => {
                let Some(pool) = self.pool.sqlite() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = delete_sql(&self.realm);
                sqlx::query(&sql)
                    .bind(principal)
                    .bind(friend)
                    .execute(pool)
                    .await?;
                Ok(true)
            }
            Backend::Mysql => {
                let Some(pool) = self.pool.mysql() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let sql = delete_sql(&self.realm);
                sqlx::query(&sql)
                    .bind(principal)
                    .bind(friend)
                    .execute(pool)
                    .await?;
                Ok(true)
            }
        }
    }

    /// `Delete(UUID, string)`, which PostgreSQL reaches through either of its
    /// two overloads and which binds the principal as text, as C# does.
    async fn delete_postgres(&self, principal: &str, friend: &str) -> Result<bool, StoreError> {
        let Some(pool) = self.pool.postgres() else {
            return Err(StoreError::Db(sqlx::Error::PoolClosed));
        };
        let sql = delete_postgres_sql(&self.realm);
        sqlx::query(&sql)
            .bind(principal)
            .bind(friend)
            .execute(pool)
            .await?;
        Ok(true)
    }
}

/// The five text sources of one joined row, as SQLite and MySQL spell them.
const JOINED_COLUMNS: [&str; 5] = [
    "a.PrincipalID",
    "a.Friend",
    "a.Flags",
    "a.Offered",
    "b.Flags",
];

fn select_exact(realm: &str, backend: Backend) -> String {
    let total = measured_total(backend, JOINED_COLUMNS);
    format!(
        "select {} from {realm} as a left join {realm} as b \
         on a.PrincipalID = b.Friend and a.Friend = b.PrincipalID \
         where a.PrincipalID = ?",
        projection(&total)
    )
}

fn select_prefix(realm: &str, backend: Backend) -> String {
    let total = measured_total(backend, JOINED_COLUMNS);
    format!(
        "select {} from {realm} as a left join {realm} as b \
         on a.PrincipalID = b.Friend and a.Friend = b.PrincipalID \
         where a.PrincipalID LIKE ? ESCAPE '!'",
        projection(&total)
    )
}

fn select_postgres(realm: &str) -> String {
    let total = measured_total(
        Backend::Postgres,
        [
            r#"a."PrincipalID""#,
            r#"a."Friend""#,
            r#"a."Flags""#,
            r#"a."Offered""#,
            r#"b."Flags""#,
        ],
    );
    format!(
        r#"select {} from {realm} as a left join {realm} as b
           on a."PrincipalID" = b."Friend" and a."Friend" = b."PrincipalID"
           where a."PrincipalID" = $1"#,
        projection_postgres(&total)
    )
}

fn replace_sql(realm: &str) -> String {
    format!("replace into {realm} (`PrincipalID`,`Friend`,`Flags`) values (?, ?, ?)")
}

fn delete_sql(realm: &str) -> String {
    format!("delete from {realm} where PrincipalID = ? and Friend = ?")
}

fn delete_postgres_sql(realm: &str) -> String {
    format!("delete from {realm} where \"PrincipalID\" = $1 and \"Friend\" = $2")
}

#[cfg(test)]
mod tests {
    //! The measurement SQL the friends read builds for each dialect, without
    //! a live server — the friends sibling of the mute-list module's pins,
    //! which `docs/found/Q579.md` records the fifth review pass asked for.
    //! The friends PostgreSQL arm keeps the bare `octet_length(column)`:
    //! every column of the pin's `Friends` table is `varchar`/`char` from
    //! VERSION 3 on (the review verified the path live, and the replays
    //! verify it again whenever `FERROAN_FRIENDS_ADO_POSTGRES` is set), so
    //! PostgreSQL resolves `octet_length` over text and the missing
    //! integer arm that broke the mute list has no column here to break.
    //! A regression in any dialect's measurement, column list, bound or
    //! join fails here; the pin-migrated replays stay
    //! `mysql_friends_http_matches_the_pin` and
    //! `postgres_friends_http_matches_the_pin`.

    use super::*;

    /// One column measured each way, exactly as the three dialects spell it.
    /// SQLite has no declared width to measure, so it measures the stored
    /// cell as a BLOB; MySQL and PostgreSQL share the bare form.
    #[test]
    fn each_backend_measures_a_column_its_own_way() {
        assert_eq!(
            cell_bytes(Backend::Sqlite, "a.Flags"),
            "length(CAST(a.Flags AS BLOB))"
        );
        assert_eq!(
            cell_bytes(Backend::Mysql, "a.Flags"),
            "octet_length(a.Flags)"
        );
        assert_eq!(
            cell_bytes(Backend::Postgres, r#"b."Flags""#),
            r#"octet_length(b."Flags")"#
        );
    }

    /// The whole total per dialect: the five joined text sources in the
    /// read's order, each measured its own way, unquoted for SQLite and
    /// MySQL and quoted for PostgreSQL exactly as `select_postgres` spells
    /// them.
    #[test]
    fn the_total_sums_the_five_joined_columns_per_dialect() {
        let sqlite = [
            "coalesce(length(CAST(a.PrincipalID AS BLOB)), 0)",
            "coalesce(length(CAST(a.Friend AS BLOB)), 0)",
            "coalesce(length(CAST(a.Flags AS BLOB)), 0)",
            "coalesce(length(CAST(a.Offered AS BLOB)), 0)",
            "coalesce(length(CAST(b.Flags AS BLOB)), 0)",
        ]
        .join(" + ");
        assert_eq!(measured_total(Backend::Sqlite, JOINED_COLUMNS), sqlite);
        let mysql = [
            "coalesce(octet_length(a.PrincipalID), 0)",
            "coalesce(octet_length(a.Friend), 0)",
            "coalesce(octet_length(a.Flags), 0)",
            "coalesce(octet_length(a.Offered), 0)",
            "coalesce(octet_length(b.Flags), 0)",
        ]
        .join(" + ");
        assert_eq!(measured_total(Backend::Mysql, JOINED_COLUMNS), mysql);
        let postgres = [
            r#"coalesce(octet_length(a."PrincipalID"), 0)"#,
            r#"coalesce(octet_length(a."Friend"), 0)"#,
            r#"coalesce(octet_length(a."Flags"), 0)"#,
            r#"coalesce(octet_length(a."Offered"), 0)"#,
            r#"coalesce(octet_length(b."Flags"), 0)"#,
        ]
        .join(" + ");
        assert_eq!(
            measured_total(
                Backend::Postgres,
                [
                    r#"a."PrincipalID""#,
                    r#"a."Friend""#,
                    r#"a."Flags""#,
                    r#"a."Offered""#,
                    r#"b."Flags""#,
                ]
            ),
            postgres
        );
    }

    /// The shared projection wraps every column in the bound, builds
    /// `TheirFlags` from `b.Flags` with the missing-reverse-row `-1`, and
    /// answers the measured total once more under its own name — the
    /// statement SQLite and MySQL share.
    #[test]
    fn the_projection_wraps_every_column_and_answers_the_total() {
        let total = measured_total(Backend::Mysql, JOINED_COLUMNS);
        let projected = projection(&total);
        for (column, alias) in [
            ("a.PrincipalID", "PrincipalID"),
            ("a.Friend", "Friend"),
            ("a.Flags", "Flags"),
            ("a.Offered", "Offered"),
        ] {
            assert!(
                projected.contains(&format!(
                    "case when ({total}) <= {MAX_ROW_BYTES} then {column} end as {alias}"
                )),
                "the projection lost the bound for {column}: {projected}"
            );
        }
        assert!(
            projected.contains(&format!(
                "case when ({total}) <= {MAX_ROW_BYTES} \
                 then case when b.Flags is null then -1 else b.Flags end end as TheirFlags"
            )),
            "the projection lost the TheirFlags arm: {projected}"
        );
        assert!(
            projected.ends_with(&format!("({total}) as {TEXT_BYTES}")),
            "the projection lost the measured total: {projected}"
        );
    }

    /// The PostgreSQL projection quotes every identifier and answers the
    /// `'-1'` text the pin's PostgreSQL join answers for a missing reverse
    /// row.
    #[test]
    fn the_postgres_projection_quotes_and_answers_text_minus_one() {
        let total = measured_total(
            Backend::Postgres,
            [
                r#"a."PrincipalID""#,
                r#"a."Friend""#,
                r#"a."Flags""#,
                r#"a."Offered""#,
                r#"b."Flags""#,
            ],
        );
        let projected = projection_postgres(&total);
        for (column, alias) in [
            (r#"a."PrincipalID""#, r#""PrincipalID""#),
            (r#"a."Friend""#, r#""Friend""#),
            (r#"a."Flags""#, r#""Flags""#),
            (r#"a."Offered""#, r#""Offered""#),
        ] {
            assert!(
                projected.contains(&format!(
                    r#"case when ({total}) <= {MAX_ROW_BYTES} then {column} end as {alias}"#
                )),
                "the PostgreSQL projection lost the bound for {column}: {projected}"
            );
        }
        assert!(
            projected.contains(
                r#"then case when b."Flags" is null then '-1' else b."Flags" end end as "TheirFlags""#
            ),
            "the PostgreSQL projection lost the '-1' TheirFlags arm: {projected}"
        );
        assert!(
            projected.ends_with(&format!("({total}) as {TEXT_BYTES}")),
            "the PostgreSQL projection lost the measured total: {projected}"
        );
    }

    /// The three selects join the realm to itself the way the pin's read
    /// does, filter on the principal (`?` for SQLite and MySQL, `$1` and
    /// the quoted identifier for PostgreSQL, `LIKE … ESCAPE '!'` for the
    /// prefix read), and embed the measurement their backend builds.
    #[test]
    fn the_selects_join_and_filter_as_the_pin_reads() {
        let exact = select_exact("Friends", Backend::Mysql);
        assert!(
            exact.contains(
                "from Friends as a left join Friends as b \
                            on a.PrincipalID = b.Friend and a.Friend = b.PrincipalID \
                            where a.PrincipalID = ?"
            ),
            "the exact select lost the join or the filter: {exact}"
        );
        assert!(
            exact.contains(&measured_total(Backend::Mysql, JOINED_COLUMNS)),
            "the exact select does not measure the MySQL total: {exact}"
        );
        let prefix = select_prefix("Friends", Backend::Sqlite);
        assert!(
            prefix.contains("where a.PrincipalID LIKE ? ESCAPE '!'"),
            "the prefix select lost its escape filter: {prefix}"
        );
        assert!(
            prefix.contains(&measured_total(Backend::Sqlite, JOINED_COLUMNS)),
            "the prefix select does not measure the SQLite total: {prefix}"
        );
        let postgres = select_postgres("Friends");
        for fragment in [
            "from Friends as a left join Friends as b",
            r#"on a."PrincipalID" = b."Friend" and a."Friend" = b."PrincipalID""#,
            r#"where a."PrincipalID" = $1"#,
        ] {
            assert!(
                postgres.contains(fragment),
                "the PostgreSQL select lost {fragment}: {postgres}"
            );
        }
        let total = measured_total(
            Backend::Postgres,
            [
                r#"a."PrincipalID""#,
                r#"a."Friend""#,
                r#"a."Flags""#,
                r#"a."Offered""#,
                r#"b."Flags""#,
            ],
        );
        assert!(
            postgres.contains(&total),
            "the PostgreSQL select does not measure the quoted total: {postgres}"
        );
    }
}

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
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs
//   Source/OpenSim.Data.SQLite/SQLiteAgentPreferencesData.cs
//   Source/OpenSim.Data.MySQL/MySQLAgentPreferencesData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLAgentPreferencesData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `IAgentPreferencesData` for the three SQL plugins.
//!
//! SQLite and MySQL `Store` are `REPLACE` of the dictionary columns.
//! PostgreSQL updates the row and inserts when that matches nothing. Column
//! text is what `IDataReader` returns from `ToString`: booleans are `True`
//! and `False`, and PostgreSQL `char` values keep their trailing spaces.
//! PostgreSQL binds a boolean with `value == "true"`, so the service's `"1"`
//! is stored false.

use std::collections::BTreeMap;

use ferroan_db::{Backend, Pool};
use sqlx::Row;
use uuid::Uuid;

use super::model::{double_text, stored_keys};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("agent preferences table name is not an identifier")]
    Realm,
    #[error("agent preferences database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("agent preferences value is not a number")]
    Number,
    #[error("agent preferences boolean is not a value the SQLite driver accepts")]
    Flag,
}

pub struct AgentPrefsStore {
    pool: Pool,
    realm: String,
}

impl AgentPrefsStore {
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

    pub async fn close(self) {
        self.pool.close().await;
    }

    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.pool.occupancy()
    }

    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.pool.closer()
    }

    pub async fn get_prefs(
        &self,
        principal_id: &str,
    ) -> Result<Option<BTreeMap<String, String>>, StoreError> {
        match self.backend() {
            Backend::Sqlite => self.get_sqlite(principal_id).await,
            Backend::Mysql => self.get_mysql(principal_id).await,
            Backend::Postgres => self.get_postgres(principal_id).await,
        }
    }

    pub async fn store(&self, data: &BTreeMap<String, String>) -> Result<bool, StoreError> {
        let values = stored_values(data)?;
        match self.backend() {
            Backend::Sqlite => self.replace_sqlite(&values).await,
            Backend::Mysql => self.replace_mysql(&values).await,
            Backend::Postgres => self.upsert_postgres(&values).await,
        }
    }

    pub async fn delete_principal(&self, principal_id: &str) -> Result<bool, StoreError> {
        let sql = format!(
            "DELETE FROM {} WHERE {} = {}",
            qtable(self.backend(), &self.realm),
            qcol(self.backend(), "PrincipalID"),
            placeholder(self.backend(), 1)
        );
        let changed = match self.backend() {
            Backend::Sqlite => {
                let Some(pool) = self.pool.sqlite() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                sqlx::query(&sql)
                    .bind(principal_id)
                    .execute(pool)
                    .await?
                    .rows_affected()
            }
            Backend::Mysql => {
                let Some(pool) = self.pool.mysql() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                sqlx::query(&sql)
                    .bind(principal_id)
                    .execute(pool)
                    .await?
                    .rows_affected()
            }
            Backend::Postgres => {
                let Some(pool) = self.pool.postgres() else {
                    return Err(StoreError::Db(sqlx::Error::PoolClosed));
                };
                let Ok(id) = Uuid::parse_str(principal_id) else {
                    return Ok(false);
                };
                sqlx::query(&sql)
                    .bind(id)
                    .execute(pool)
                    .await?
                    .rows_affected()
            }
        };
        Ok(changed > 0)
    }

    async fn get_sqlite(
        &self,
        principal_id: &str,
    ) -> Result<Option<BTreeMap<String, String>>, StoreError> {
        let Some(pool) = self.pool.sqlite() else {
            return Err(StoreError::Db(sqlx::Error::PoolClosed));
        };
        let sql = select_sql(Backend::Sqlite, &self.realm);
        let row = sqlx::query(&sql)
            .bind(principal_id)
            .fetch_optional(pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(map_of([
            ("PrincipalID", row.try_get::<String, _>("PrincipalID")?),
            ("AccessPrefs", row.try_get::<String, _>("AccessPrefs")?),
            ("HoverHeight", double_text(row.try_get("HoverHeight")?)),
            ("Language", row.try_get::<String, _>("Language")?),
            ("LanguageIsPublic", sqlite_flag(&row)?),
            ("PermEveryone", i64_text(row.try_get("PermEveryone")?)),
            ("PermGroup", i64_text(row.try_get("PermGroup")?)),
            ("PermNextOwner", i64_text(row.try_get("PermNextOwner")?)),
        ])))
    }

    async fn get_mysql(
        &self,
        principal_id: &str,
    ) -> Result<Option<BTreeMap<String, String>>, StoreError> {
        let Some(pool) = self.pool.mysql() else {
            return Err(StoreError::Db(sqlx::Error::PoolClosed));
        };
        let sql = select_sql(Backend::Mysql, &self.realm);
        let row = sqlx::query(&sql)
            .bind(principal_id)
            .fetch_optional(pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(map_of([
            ("PrincipalID", row.try_get::<String, _>("PrincipalID")?),
            ("AccessPrefs", row.try_get::<String, _>("AccessPrefs")?),
            ("HoverHeight", double_text(row.try_get("HoverHeight")?)),
            ("Language", row.try_get::<String, _>("Language")?),
            (
                "LanguageIsPublic",
                bool_text(row.try_get::<i8, _>("LanguageIsPublic")? != 0),
            ),
            ("PermEveryone", i32_text(row.try_get("PermEveryone")?)),
            ("PermGroup", i32_text(row.try_get("PermGroup")?)),
            ("PermNextOwner", i32_text(row.try_get("PermNextOwner")?)),
        ])))
    }

    async fn get_postgres(
        &self,
        principal_id: &str,
    ) -> Result<Option<BTreeMap<String, String>>, StoreError> {
        let Some(pool) = self.pool.postgres() else {
            return Err(StoreError::Db(sqlx::Error::PoolClosed));
        };
        let sql = select_sql(Backend::Postgres, &self.realm);
        let id = Uuid::parse_str(principal_id).unwrap_or(Uuid::nil());
        let row = sqlx::query(&sql).bind(id).fetch_optional(pool).await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let principal: Uuid = row.try_get("PrincipalID")?;
        Ok(Some(map_of([
            ("PrincipalID", principal.to_string()),
            (
                "AccessPrefs",
                pad(&row.try_get::<String, _>("AccessPrefs")?, 2),
            ),
            ("HoverHeight", double_text(row.try_get("HoverHeight")?)),
            ("Language", pad(&row.try_get::<String, _>("Language")?, 5)),
            (
                "LanguageIsPublic",
                bool_text(row.try_get("LanguageIsPublic")?),
            ),
            ("PermEveryone", i32_text(row.try_get("PermEveryone")?)),
            ("PermGroup", i32_text(row.try_get("PermGroup")?)),
            ("PermNextOwner", i32_text(row.try_get("PermNextOwner")?)),
        ])))
    }

    async fn replace_sqlite(&self, values: &Stored) -> Result<bool, StoreError> {
        let Some(pool) = self.pool.sqlite() else {
            return Err(StoreError::Db(sqlx::Error::PoolClosed));
        };
        let sql = replace_sql(Backend::Sqlite, &self.realm);
        let changed = sqlx::query(&sql)
            .bind(&values.principal)
            .bind(&values.access)
            .bind(values.hover)
            .bind(&values.language)
            .bind(i64::from(values.visible))
            .bind(i64::from(values.everyone))
            .bind(i64::from(values.group))
            .bind(i64::from(values.next))
            .execute(pool)
            .await?
            .rows_affected();
        Ok(changed > 0)
    }

    async fn replace_mysql(&self, values: &Stored) -> Result<bool, StoreError> {
        let Some(pool) = self.pool.mysql() else {
            return Err(StoreError::Db(sqlx::Error::PoolClosed));
        };
        let sql = replace_sql(Backend::Mysql, &self.realm);
        let changed = sqlx::query(&sql)
            .bind(&values.principal)
            .bind(&values.access)
            .bind(values.hover)
            .bind(&values.language)
            .bind(i8::from(values.visible))
            .bind(values.everyone)
            .bind(values.group)
            .bind(values.next)
            .execute(pool)
            .await?
            .rows_affected();
        Ok(changed > 0)
    }

    async fn upsert_postgres(&self, values: &Stored) -> Result<bool, StoreError> {
        let Some(pool) = self.pool.postgres() else {
            return Err(StoreError::Db(sqlx::Error::PoolClosed));
        };
        let id = Uuid::parse_str(&values.principal).unwrap_or(Uuid::nil());
        let visible = values.public_text == "true";
        let table = qtable(Backend::Postgres, &self.realm);
        let update = format!(
            "UPDATE {table} SET \"AccessPrefs\" = $2, \"HoverHeight\" = $3, \"Language\" = $4, \
             \"LanguageIsPublic\" = $5, \"PermEveryone\" = $6, \"PermGroup\" = $7, \
             \"PermNextOwner\" = $8 WHERE \"PrincipalID\" = $1"
        );
        let updated = sqlx::query(&update)
            .bind(id)
            .bind(&values.access)
            .bind(values.hover)
            .bind(&values.language)
            .bind(visible)
            .bind(values.everyone)
            .bind(values.group)
            .bind(values.next)
            .execute(pool)
            .await?
            .rows_affected();
        if updated > 0 {
            return Ok(true);
        }
        let insert = format!(
            "INSERT INTO {table} (\"PrincipalID\", \"AccessPrefs\", \"HoverHeight\", \"Language\", \
             \"LanguageIsPublic\", \"PermEveryone\", \"PermGroup\", \"PermNextOwner\") \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"
        );
        let inserted = sqlx::query(&insert)
            .bind(id)
            .bind(&values.access)
            .bind(values.hover)
            .bind(&values.language)
            .bind(visible)
            .bind(values.everyone)
            .bind(values.group)
            .bind(values.next)
            .execute(pool)
            .await?
            .rows_affected();
        Ok(inserted > 0)
    }
}

struct Stored {
    principal: String,
    access: String,
    hover: f64,
    language: String,
    public_text: String,
    visible: bool,
    everyone: i32,
    group: i32,
    next: i32,
}

fn stored_values(data: &BTreeMap<String, String>) -> Result<Stored, StoreError> {
    let text = |key: &str| data.get(key).cloned().ok_or(StoreError::Number);
    let public_text = text("LanguageIsPublic")?;
    Ok(Stored {
        principal: text("PrincipalID")?,
        access: text("AccessPrefs")?,
        hover: text("HoverHeight")?
            .parse()
            .map_err(|_| StoreError::Number)?,
        language: text("Language")?,
        visible: public_text != "0",
        public_text,
        everyone: try_i32(&text("PermEveryone")?),
        group: try_i32(&text("PermGroup")?),
        next: try_i32(&text("PermNextOwner")?),
    })
}

fn try_i32(text: &str) -> i32 {
    text.parse().unwrap_or(0)
}

fn map_of<const N: usize>(pairs: [(&str, String); N]) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

fn bool_text(value: bool) -> String {
    if value { "True" } else { "False" }.to_string()
}

/// `System.Data.SQLite` returns a boolean for a `BOOLEAN` column, and
/// `ToString` is `True` or `False`. Numeric zero is false. The words `true`,
/// `t`, `yes`, `y` and `on`, and the empty string, are true. `false`, `f`,
/// `no`, `n` and `off` are false. Any other text makes the reader throw.
fn sqlite_flag(row: &sqlx::sqlite::SqliteRow) -> Result<String, StoreError> {
    if let Ok(value) = row.try_get::<i64, _>("LanguageIsPublic") {
        return Ok(bool_text(value != 0));
    }
    if let Ok(value) = row.try_get::<f64, _>("LanguageIsPublic") {
        return Ok(bool_text(value != 0.0));
    }
    let text: String = row.try_get("LanguageIsPublic")?;
    let visible = match text.to_ascii_lowercase().as_str() {
        "" | "1" | "y" | "yes" | "t" | "true" | "on" => true,
        "0" | "n" | "no" | "f" | "false" | "off" => false,
        _ => return Err(StoreError::Flag),
    };
    Ok(bool_text(visible))
}

fn i64_text(value: i64) -> String {
    value.to_string()
}

fn i32_text(value: i32) -> String {
    value.to_string()
}

fn pad(text: &str, width: usize) -> String {
    let mut out = text.to_string();
    while out.chars().count() < width {
        out.push(' ');
    }
    out
}

fn select_sql(backend: Backend, realm: &str) -> String {
    let cols: Vec<String> = stored_keys()
        .iter()
        .map(|name| qcol(backend, name))
        .collect();
    format!(
        "SELECT {} FROM {} WHERE {} = {}",
        cols.join(", "),
        qtable(backend, realm),
        qcol(backend, "PrincipalID"),
        placeholder(backend, 1)
    )
}

fn replace_sql(backend: Backend, realm: &str) -> String {
    let cols: Vec<String> = stored_keys()
        .iter()
        .map(|name| qcol(backend, name))
        .collect();
    let marks: Vec<String> = (1..=cols.len())
        .map(|index| placeholder(backend, index))
        .collect();
    format!(
        "REPLACE INTO {} ({}) VALUES ({})",
        qtable(backend, realm),
        cols.join(", "),
        marks.join(", ")
    )
}

fn qtable(backend: Backend, realm: &str) -> String {
    match backend {
        Backend::Postgres => realm.to_string(),
        Backend::Sqlite | Backend::Mysql => format!("`{realm}`"),
    }
}

fn qcol(backend: Backend, name: &str) -> String {
    match backend {
        Backend::Postgres => format!("\"{name}\""),
        Backend::Sqlite | Backend::Mysql => format!("`{name}`"),
    }
}

fn placeholder(backend: Backend, index: usize) -> String {
    match backend {
        Backend::Postgres => format!("${index}"),
        Backend::Sqlite | Backend::Mysql => "?".to_string(),
    }
}

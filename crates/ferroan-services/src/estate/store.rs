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
//   Source/OpenSim.Data/IEstateDataStore.cs
//   Source/OpenSim.Data/DBGuid.cs
//   Source/OpenSim.Data.SQLite/SQLiteEstateData.cs
//   Source/OpenSim.Data.MySQL/MySQLEstateData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLEstateData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `IEstateDataStore` for the Robust estate service on SQLite, MySQL and
//! PostgreSQL. The SQL is the pin's, so case, padding and row order come from
//! the database as they do for C#.
//!
//! The three stores differ where the routes can see it:
//!
//! - A region or id with no settings row loads the default estate (id 0) on
//!   SQLite and PostgreSQL. MySQL returns null, except for id 0, which it
//!   loads as the default.
//! - A new estate is `MAX(EstateID)` past 100 plus one on SQLite, the
//!   auto-increment on MySQL (then stored again), and the `estate_settings_id`
//!   sequence (start 100, step 100) on PostgreSQL.
//! - The settings write updates a row on SQLite and PostgreSQL and replaces
//!   it on MySQL, so only MySQL creates an estate it was sent.
//! - `GetEstatesByOwner` on PostgreSQL binds an OpenMetaverse `UUID`, which
//!   Npgsql cannot write, so it throws (TB260).
//!
//! Bans load through `AddBan` before the access lists, so `DenyAnonymous`
//! drops every ban but the owner's (TB213). Every list, ban and id read stops
//! at `estate.list-rows` and SQLite text cells at `estate.text-bytes`.

use ferroan_db::{Backend, Pool};
use sqlx::Row;
use uuid::Uuid;

use super::model::{EstateBan, EstateSettings, LIST_ROWS, list_limit};
use crate::agentprefs::model::{double_text, float_text, parse_uuid};

/// One past [`LIST_ROWS`], so a longer result is seen and refused.
const LIST_FETCH: i64 = LIST_ROWS as i64 + 1;
/// `estate.text-bytes`: one SQLite settings text cell, read or written.
const TEXT_BYTES: usize = 255;

/// `m_FieldMap` keys: the `m_` fields of `EstateSettings` in declaration order.
const COLUMNS: [&str; 28] = [
    "EstateID",
    "EstateName",
    "AllowLandmark",
    "AllowParcelChanges",
    "AllowSetHome",
    "ParentEstateID",
    "BillableFactor",
    "PricePerMeter",
    "RedirectGridX",
    "RedirectGridY",
    "UseGlobalTime",
    "FixedSun",
    "SunPosition",
    "AllowVoice",
    "AllowDirectTeleport",
    "DenyAnonymous",
    "DenyIdentified",
    "DenyTransacted",
    "AbuseEmailToEstateOwner",
    "BlockDwell",
    "EstateSkipScripts",
    "ResetHomeOnTeleport",
    "TaxFree",
    "PublicAccess",
    "AbuseEmail",
    "EstateOwner",
    "DenyMinors",
    "AllowEnviromentOverride",
];

/// The six id lists in the order the stores load and save them.
const LISTS: [&str; 6] = [
    "estate_managers",
    "estate_users",
    "estate_groups",
    "estate_allowed_experiences",
    "estate_key_experiences",
    "estate_blocked_experiences",
];

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("estate store: {0}")]
    Db(#[from] sqlx::Error),
    #[error("estate store: {0}")]
    Pool(#[from] ferroan_db::DbError),
    /// A value the C# store would throw on, or one past a Ferroan bound.
    #[error("estate store: {0}")]
    Value(&'static str),
}

pub struct EstateStore {
    pool: Pool,
}

/// One settings value as the stores bind it.
enum Cell {
    Text(String),
    Flag(bool),
    Unsigned(u32),
    Int(i32),
    Single(f32),
    Double(f64),
    Id(Uuid),
}

impl EstateStore {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub fn backend(&self) -> Backend {
        self.pool.backend()
    }

    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.pool.occupancy()
    }

    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.pool.closer()
    }

    /// `LoadEstateSettings(UUID regionID, bool create)`.
    pub async fn load_by_region(
        &self,
        region: Uuid,
        create: bool,
    ) -> Result<Option<EstateSettings>, StoreError> {
        let where_sql = match self.backend() {
            Backend::Postgres => {
                " from estate_map left join estate_settings on estate_map.\"EstateID\" = estate_settings.\"EstateID\"  where estate_settings.\"EstateID\" is not null and \"RegionID\" = $1"
            }
            Backend::Mysql => {
                " from estate_map left join estate_settings on estate_map.EstateID = estate_settings.EstateID where estate_settings.EstateID is not null and RegionID = ?"
            }
            Backend::Sqlite => {
                " from estate_map left join estate_settings on estate_map.EstateID = estate_settings.EstateID where estate_settings.EstateID is not null and RegionID = ?1"
            }
        };
        let key = match self.backend() {
            Backend::Postgres => Key::Id(region),
            _ => Key::Text(region.to_string()),
        };
        let found = self.read_settings(where_sql, &key).await?;
        let mut es = match found {
            Some(es) => es,
            None => {
                let mut es = EstateSettings::default();
                if create {
                    self.create(&mut es).await?;
                    self.link_region(region, signed(es.estate_id)?).await?;
                } else if self.backend() == Backend::Mysql {
                    return Ok(None);
                }
                es
            }
        };
        self.load_lists(&mut es).await?;
        Ok(Some(es))
    }

    /// `LoadEstateSettings(int estateID)`.
    pub async fn load_by_id(&self, estate_id: i32) -> Result<Option<EstateSettings>, StoreError> {
        let where_sql = match self.backend() {
            Backend::Postgres => " from estate_settings where \"EstateID\" = $1",
            Backend::Mysql => " from estate_settings where EstateID = ?",
            Backend::Sqlite => " from estate_settings where estate_settings.EstateID = ?1",
        };
        let key = match self.backend() {
            Backend::Sqlite => Key::Text(estate_id.to_string()),
            _ => Key::Int(estate_id),
        };
        let mut es = self
            .read_settings(where_sql, &key)
            .await?
            .unwrap_or_default();
        self.load_lists(&mut es).await?;
        if self.backend() == Backend::Mysql && i64::from(es.estate_id) != i64::from(estate_id) {
            return Ok(None);
        }
        Ok(Some(es))
    }

    /// `LoadEstateSettingsAll`: every id from `GetEstatesAll`, loaded by id.
    pub async fn load_all(&self) -> Result<Vec<EstateSettings>, StoreError> {
        let sql = match self.backend() {
            Backend::Postgres => "select \"EstateID\" from estate_settings",
            Backend::Mysql => "select estateID from estate_settings",
            Backend::Sqlite => "select EstateID from estate_settings",
        };
        let ids = self.ids(sql, None).await?;
        let mut all = Vec::with_capacity(ids.len());
        for id in ids {
            // MySQL could return null if the row went away; ToMap on it throws.
            all.push(
                self.load_by_id(id)
                    .await?
                    .ok_or(StoreError::Value("estate went away during the read"))?,
            );
        }
        Ok(all)
    }

    /// `GetEstates(string search)`.
    pub async fn by_name(&self, name: &str) -> Result<Vec<i32>, StoreError> {
        let sql = match self.backend() {
            Backend::Postgres => {
                "select \"EstateID\" from estate_settings where lower(\"EstateName\") = lower($1)"
            }
            Backend::Mysql => "select estateID from estate_settings where EstateName = ?",
            Backend::Sqlite => {
                "select EstateID from estate_settings where estate_settings.EstateName = ?1"
            }
        };
        self.ids(sql, Some(name)).await
    }

    /// `GetEstatesByOwner(UUID ownerID)`.
    pub async fn by_owner(&self, owner: Uuid) -> Result<Vec<i32>, StoreError> {
        let sql = match self.backend() {
            // Npgsql has no mapping for an OpenMetaverse UUID (TB260).
            Backend::Postgres => {
                return Err(StoreError::Value(
                    "the pin's PostgreSQL owner search cannot bind its parameter",
                ));
            }
            Backend::Mysql => "select estateID from estate_settings where EstateOwner = ?",
            Backend::Sqlite => {
                "select EstateID from estate_settings where estate_settings.EstateOwner = ?1"
            }
        };
        self.ids(sql, Some(&owner.to_string())).await
    }

    /// `LinkRegion`: replace the region's `estate_map` row in one transaction.
    /// MySQL and PostgreSQL report a database error as false; SQLite throws.
    pub async fn link_region(&self, region: Uuid, estate_id: i32) -> Result<bool, StoreError> {
        let result = self.link_inner(region, estate_id).await;
        match (self.backend(), result) {
            (_, Ok(linked)) => Ok(linked),
            (Backend::Sqlite, Err(error)) => Err(error),
            (_, Err(StoreError::Db(error))) => {
                tracing::warn!("estate service: link region failed: {error}");
                Ok(false)
            }
            (_, Err(error)) => Err(error),
        }
    }

    /// `GetRegions(int estateID)`.
    pub async fn regions(&self, estate_id: i32) -> Result<Vec<Uuid>, StoreError> {
        let mut out = Vec::new();
        match self.backend() {
            Backend::Sqlite => {
                let rows =
                    sqlx::query("select RegionID from estate_map where EstateID = ?1 LIMIT ?2")
                        .bind(estate_id)
                        .bind(LIST_FETCH)
                        .fetch_all(self.sqlite()?)
                        .await?;
                bounded(rows.len(), "estate service regions")?;
                for row in rows {
                    // `new UUID(string)` throws on a bad stored id.
                    let text: String = row.try_get(0)?;
                    out.push(parse_uuid(&text).ok_or(StoreError::Value("bad RegionID"))?);
                }
            }
            Backend::Mysql => {
                // The pin catches a read error and returns what it has.
                let rows =
                    match sqlx::query("select RegionID from estate_map where EstateID = ? LIMIT ?")
                        .bind(estate_id.to_string())
                        .bind(LIST_FETCH)
                        .fetch_all(self.mysql()?)
                        .await
                    {
                        Ok(rows) => rows,
                        Err(error) => {
                            tracing::warn!("estate service: error reading estate map: {error}");
                            return Ok(out);
                        }
                    };
                bounded(rows.len(), "estate service regions")?;
                for row in rows {
                    let text: String = row.try_get(0)?;
                    out.push(db_guid(&text));
                }
            }
            Backend::Postgres => {
                let rows = sqlx::query(
                    "select \"RegionID\" from estate_map where \"EstateID\" = $1 LIMIT $2",
                )
                .bind(estate_id)
                .bind(LIST_FETCH)
                .fetch_all(self.postgres()?)
                .await?;
                bounded(rows.len(), "estate service regions")?;
                for row in rows {
                    out.push(row.try_get::<Uuid, _>(0)?);
                }
            }
        }
        Ok(out)
    }

    /// `StoreEstateSettings`: the settings row, then the bans and the six lists.
    pub async fn store(&self, es: &EstateSettings) -> Result<(), StoreError> {
        check_write(es)?;
        match self.backend() {
            Backend::Sqlite => {
                let assignments = COLUMNS[1..]
                    .iter()
                    .enumerate()
                    .map(|(index, name)| format!("{name} = ?{}", index + 2))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!("update estate_settings set {assignments} where EstateID = ?1");
                let mut query = sqlx::query(&sql).bind(es.estate_id.to_string());
                for cell in &cells(es)[1..] {
                    query = query.bind(text_value(cell));
                }
                query.execute(self.sqlite()?).await?;
            }
            Backend::Mysql => {
                let sql = format!(
                    "replace into estate_settings ({}) values ( {})",
                    COLUMNS.join(","),
                    vec!["?"; COLUMNS.len()].join(", ")
                );
                let mut query = sqlx::query(&sql);
                for cell in &cells(es) {
                    query = query.bind(text_value(cell));
                }
                query.execute(self.mysql()?).await?;
            }
            Backend::Postgres => {
                let assignments = COLUMNS[1..]
                    .iter()
                    .enumerate()
                    .map(|(index, name)| format!("\"{name}\" = ${}", index + 1))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!(
                    "UPDATE estate_settings SET {assignments} WHERE \"EstateID\" = ${}",
                    COLUMNS.len()
                );
                let mut query = sqlx::query(&sql);
                for cell in &cells(es)[1..] {
                    query = bind_pg(query, cell)?;
                }
                query
                    .bind(signed(es.estate_id)?)
                    .execute(self.postgres()?)
                    .await?;
            }
        }
        self.save_bans(es).await?;
        let lists = [
            &es.managers,
            &es.access,
            &es.groups,
            &es.allowed_experiences,
            &es.key_experiences,
            &es.blocked_experiences,
        ];
        for (table, ids) in LISTS.iter().zip(lists) {
            self.save_list(es.estate_id, table, ids).await?;
        }
        Ok(())
    }

    /// `DoCreate`. The id is the store's next one; MySQL then stores the
    /// estate again through `Save`.
    async fn create(&self, es: &mut EstateSettings) -> Result<(), StoreError> {
        match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let max: Option<i64> =
                    sqlx::query_scalar("select MAX(EstateID) FROM estate_settings")
                        .fetch_one(pool)
                        .await?;
                let floor = u32::try_from(max.unwrap_or(0).max(100))
                    .map_err(|_| StoreError::Value("EstateID past uint"))?;
                es.estate_id = floor
                    .checked_add(1)
                    .ok_or(StoreError::Value("EstateID past uint"))?;
                let sql = format!(
                    "insert into estate_settings ({}) values ( {})",
                    COLUMNS.join(","),
                    (1..=COLUMNS.len())
                        .map(|n| format!("?{n}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let mut query = sqlx::query(&sql);
                for cell in &cells(es) {
                    query = query.bind(text_value(cell));
                }
                query.execute(pool).await?;
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                let sql = format!(
                    "insert into estate_settings ({}) values ( {})",
                    COLUMNS[1..].join(","),
                    vec!["?"; COLUMNS.len() - 1].join(", ")
                );
                let mut connection = pool.acquire().await?;
                let mut query = sqlx::query(&sql);
                for cell in &cells(es)[1..] {
                    query = query.bind(text_value(cell));
                }
                query.execute(&mut *connection).await?;
                let id: u64 = sqlx::query_scalar("select LAST_INSERT_ID() as id")
                    .fetch_one(&mut *connection)
                    .await?;
                drop(connection);
                es.estate_id =
                    u32::try_from(id).map_err(|_| StoreError::Value("EstateID past uint"))?;
                Box::pin(self.store(es)).await?;
            }
            Backend::Postgres => {
                let pool = self.postgres()?;
                let sql = format!(
                    "insert into estate_settings (\"{}\") values ( {} )",
                    COLUMNS[1..].join("\",\""),
                    (1..COLUMNS.len())
                        .map(|n| format!("${n}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let mut connection = pool.acquire().await?;
                let mut query = sqlx::query(&sql);
                for cell in &cells(es)[1..] {
                    query = bind_pg(query, cell)?;
                }
                let inserted = query.execute(&mut *connection).await?.rows_affected();
                if inserted > 0 {
                    let id: i32 = sqlx::query_scalar("Select cast(lastval() as int) as ID ;")
                        .fetch_one(&mut *connection)
                        .await?;
                    es.estate_id =
                        u32::try_from(id).map_err(|_| StoreError::Value("negative EstateID"))?;
                }
            }
        }
        Ok(())
    }

    async fn link_inner(&self, region: Uuid, estate_id: i32) -> Result<bool, StoreError> {
        match self.backend() {
            Backend::Sqlite => {
                let mut tx = self.sqlite()?.begin().await?;
                sqlx::query("delete from estate_map where RegionID = ?1")
                    .bind(region.to_string())
                    .execute(&mut *tx)
                    .await?;
                let done = sqlx::query("insert into estate_map values (?1, ?2)")
                    .bind(region.to_string())
                    .bind(estate_id.to_string())
                    .execute(&mut *tx)
                    .await?;
                finish(tx, done.rows_affected()).await
            }
            Backend::Mysql => {
                let mut tx = self.mysql()?.begin().await?;
                sqlx::query("delete from estate_map where RegionID = ?")
                    .bind(region.to_string())
                    .execute(&mut *tx)
                    .await?;
                let done = sqlx::query("insert into estate_map values (?, ?)")
                    .bind(region.to_string())
                    .bind(estate_id)
                    .execute(&mut *tx)
                    .await?;
                finish(tx, done.rows_affected()).await
            }
            Backend::Postgres => {
                let mut tx = self.postgres()?.begin().await?;
                sqlx::query("delete from estate_map where \"RegionID\" = $1")
                    .bind(region)
                    .execute(&mut *tx)
                    .await?;
                let done = sqlx::query("insert into estate_map values ($1, $2)")
                    .bind(region)
                    .bind(estate_id)
                    .execute(&mut *tx)
                    .await?;
                finish(tx, done.rows_affected()).await
            }
        }
    }

    async fn read_settings(
        &self,
        where_sql: &str,
        key: &Key,
    ) -> Result<Option<EstateSettings>, StoreError> {
        match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let measure = format!(
                    "select max(length(CAST(estate_settings.EstateName AS BLOB)), length(CAST(estate_settings.AbuseEmail AS BLOB)), length(CAST(estate_settings.EstateOwner AS BLOB))){where_sql}"
                );
                let size: Option<Option<i64>> = bind_key(sqlx::query_scalar(&measure), key)
                    .fetch_optional(pool)
                    .await?;
                if let Some(Some(bytes)) = size
                    && usize::try_from(bytes).map_or(true, |bytes| bytes > TEXT_BYTES)
                {
                    text_limit(bytes, "estate service settings read");
                    return Err(StoreError::Value(
                        "settings text cell past estate.text-bytes",
                    ));
                }
                let sql = format!(
                    "select estate_settings.{}{where_sql}",
                    COLUMNS.join(",estate_settings.")
                );
                let row = bind_key_sqlite(sqlx::query(&sql), key)
                    .fetch_optional(pool)
                    .await?;
                row.map(|row| sqlite_settings(&row)).transpose()
            }
            Backend::Mysql => {
                let sql = format!(
                    "select estate_settings.{}{where_sql}",
                    COLUMNS.join(",estate_settings.")
                );
                let row = bind_key_mysql(sqlx::query(&sql), key)
                    .fetch_optional(self.mysql()?)
                    .await?;
                row.map(|row| mysql_settings(&row)).transpose()
            }
            Backend::Postgres => {
                let sql = format!(
                    "select estate_settings.\"{}\"{where_sql}",
                    COLUMNS.join("\",estate_settings.\"")
                );
                let row = bind_key_pg(sqlx::query(&sql), key)
                    .fetch_optional(self.postgres()?)
                    .await?;
                row.map(|row| postgres_settings(&row)).transpose()
            }
        }
    }

    /// `LoadBanList` and the six `LoadUUIDList` calls, in the stores' order.
    async fn load_lists(&self, es: &mut EstateSettings) -> Result<(), StoreError> {
        es.bans.clear();
        for ban in self.read_bans(es.estate_id).await? {
            es.add_loaded_ban(ban);
        }
        es.managers = self.read_list(es.estate_id, LISTS[0]).await?;
        es.access = self.read_list(es.estate_id, LISTS[1]).await?;
        es.groups = self.read_list(es.estate_id, LISTS[2]).await?;
        es.allowed_experiences = self.read_list(es.estate_id, LISTS[3]).await?;
        es.key_experiences = self.read_list(es.estate_id, LISTS[4]).await?;
        es.blocked_experiences = self.read_list(es.estate_id, LISTS[5]).await?;
        Ok(())
    }

    async fn read_bans(&self, estate_id: u32) -> Result<Vec<EstateBan>, StoreError> {
        let mut bans = Vec::new();
        match self.backend() {
            Backend::Sqlite => {
                let rows = sqlx::query(
                    "select bannedUUID, banningUUID, banTime from estateban where EstateID = ?1 LIMIT ?2",
                )
                .bind(i64::from(estate_id))
                .bind(LIST_FETCH)
                .fetch_all(self.sqlite()?)
                .await?;
                bounded(rows.len(), "estate service bans")?;
                for row in rows {
                    bans.push(EstateBan::loaded(
                        db_guid(&row.try_get::<String, _>(0)?),
                        db_guid(&row.try_get::<String, _>(1)?),
                        i32::try_from(row.try_get::<i64, _>(2)?)
                            .map_err(|_| StoreError::Value("banTime past int"))?,
                    ));
                }
            }
            Backend::Mysql => {
                let rows = sqlx::query(
                    "select bannedUUID, banningUUID, banTime from estateban where EstateID = ? LIMIT ?",
                )
                .bind(estate_id)
                .bind(LIST_FETCH)
                .fetch_all(self.mysql()?)
                .await?;
                bounded(rows.len(), "estate service bans")?;
                for row in rows {
                    bans.push(EstateBan::loaded(
                        db_guid(&row.try_get::<String, _>(0)?),
                        db_guid(&row.try_get::<String, _>(1)?),
                        row.try_get::<i32, _>(2)?,
                    ));
                }
            }
            Backend::Postgres => {
                let rows = sqlx::query(
                    "select \"bannedUUID\", \"banningUUID\", \"banTime\" from estateban where \"EstateID\" = $1 LIMIT $2",
                )
                .bind(signed(estate_id)?)
                .bind(LIST_FETCH)
                .fetch_all(self.postgres()?)
                .await?;
                bounded(rows.len(), "estate service bans")?;
                for row in rows {
                    bans.push(EstateBan::loaded(
                        row.try_get(0)?,
                        row.try_get(1)?,
                        row.try_get(2)?,
                    ));
                }
            }
        }
        Ok(bans)
    }

    async fn read_list(&self, estate_id: u32, table: &str) -> Result<Vec<Uuid>, StoreError> {
        let mut ids = Vec::new();
        match self.backend() {
            Backend::Sqlite => {
                let sql = format!("select uuid from {table} where EstateID = ?1 LIMIT ?2");
                let rows = sqlx::query(&sql)
                    .bind(i64::from(estate_id))
                    .bind(LIST_FETCH)
                    .fetch_all(self.sqlite()?)
                    .await?;
                bounded(rows.len(), "estate service list")?;
                for row in rows {
                    ids.push(db_guid(&row.try_get::<String, _>(0)?));
                }
            }
            Backend::Mysql => {
                let sql = format!("select uuid from {table} where EstateID = ? LIMIT ?");
                let rows = sqlx::query(&sql)
                    .bind(estate_id)
                    .bind(LIST_FETCH)
                    .fetch_all(self.mysql()?)
                    .await?;
                bounded(rows.len(), "estate service list")?;
                for row in rows {
                    ids.push(db_guid(&row.try_get::<String, _>(0)?));
                }
            }
            Backend::Postgres => {
                let sql = format!("select uuid from {table} where \"EstateID\" = $1 LIMIT $2");
                let rows = sqlx::query(&sql)
                    .bind(signed(estate_id)?)
                    .bind(LIST_FETCH)
                    .fetch_all(self.postgres()?)
                    .await?;
                bounded(rows.len(), "estate service list")?;
                for row in rows {
                    ids.push(row.try_get::<Uuid, _>(0)?);
                }
            }
        }
        Ok(ids)
    }

    /// `SaveBanList`. SQLite runs the delete and the inserts in one
    /// transaction; MySQL and PostgreSQL do not.
    async fn save_bans(&self, es: &EstateSettings) -> Result<(), StoreError> {
        match self.backend() {
            Backend::Sqlite => {
                let mut tx = self.sqlite()?.begin().await?;
                sqlx::query("delete from estateban where EstateID = ?1")
                    .bind(es.estate_id.to_string())
                    .execute(&mut *tx)
                    .await?;
                for ban in &es.bans {
                    sqlx::query("insert into estateban (EstateID, bannedUUID, bannedIp, bannedIpHostMask, bannedNameMask, banningUUID, banTime) values ( ?1, ?2, '', '', '', ?3, ?4 )")
                        .bind(es.estate_id.to_string())
                        .bind(ban.banned_user.to_string())
                        .bind(ban.banning_user.to_string())
                        .bind(ban.ban_time)
                        .execute(&mut *tx)
                        .await?;
                }
                tx.commit().await?;
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                sqlx::query("delete from estateban where EstateID = ?")
                    .bind(es.estate_id.to_string())
                    .execute(pool)
                    .await?;
                for ban in &es.bans {
                    sqlx::query("insert into estateban (EstateID, bannedUUID, bannedIp, bannedIpHostMask, bannedNameMask, banningUUID, banTime) values ( ?, ?, '', '', '', ?, ?)")
                        .bind(es.estate_id.to_string())
                        .bind(ban.banned_user.to_string())
                        .bind(ban.banning_user.to_string())
                        .bind(ban.ban_time)
                        .execute(pool)
                        .await?;
                }
            }
            Backend::Postgres => {
                let pool = self.postgres()?;
                let id = signed(es.estate_id)?;
                sqlx::query("delete from estateban where \"EstateID\" = $1")
                    .bind(id)
                    .execute(pool)
                    .await?;
                for ban in &es.bans {
                    sqlx::query("insert into estateban (\"EstateID\", \"bannedUUID\",\"bannedIp\", \"bannedIpHostMask\", \"bannedNameMask\", \"banningUUID\",\"banTime\" ) values ( $1, $2, '','','', $3, $4 )")
                        .bind(id)
                        .bind(ban.banned_user)
                        .bind(ban.banning_user)
                        .bind(ban.ban_time)
                        .execute(pool)
                        .await?;
                }
            }
        }
        Ok(())
    }

    /// `SaveUUIDList`, with the same transaction split as the bans.
    async fn save_list(&self, estate_id: u32, table: &str, ids: &[Uuid]) -> Result<(), StoreError> {
        match self.backend() {
            Backend::Sqlite => {
                let mut tx = self.sqlite()?.begin().await?;
                sqlx::query(&format!("delete from {table} where EstateID = ?1"))
                    .bind(estate_id.to_string())
                    .execute(&mut *tx)
                    .await?;
                let insert = format!("insert into {table} (EstateID, uuid) values ( ?1, ?2 )");
                for id in ids {
                    sqlx::query(&insert)
                        .bind(estate_id.to_string())
                        .bind(id.to_string())
                        .execute(&mut *tx)
                        .await?;
                }
                tx.commit().await?;
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                sqlx::query(&format!("delete from {table} where EstateID = ?"))
                    .bind(estate_id.to_string())
                    .execute(pool)
                    .await?;
                let insert = format!("insert into {table} (EstateID, uuid) values ( ?, ? )");
                for id in ids {
                    sqlx::query(&insert)
                        .bind(estate_id.to_string())
                        .bind(id.to_string())
                        .execute(pool)
                        .await?;
                }
            }
            Backend::Postgres => {
                let pool = self.postgres()?;
                let estate = signed(estate_id)?;
                sqlx::query(&format!("delete from {table} where \"EstateID\" = $1"))
                    .bind(estate)
                    .execute(pool)
                    .await?;
                let insert = format!("insert into {table} (\"EstateID\", uuid) values ( $1, $2 )");
                for id in ids {
                    sqlx::query(&insert)
                        .bind(estate)
                        .bind(*id)
                        .execute(pool)
                        .await?;
                }
            }
        }
        Ok(())
    }

    /// An id column read, bounded by `estate.list-rows`.
    async fn ids(&self, sql: &str, text: Option<&str>) -> Result<Vec<i32>, StoreError> {
        let mut out = Vec::new();
        match self.backend() {
            Backend::Sqlite => {
                let sql = format!("{sql} LIMIT {LIST_FETCH}");
                let mut query = sqlx::query_scalar::<_, i64>(&sql);
                if let Some(text) = text {
                    query = query.bind(text);
                }
                let rows = query.fetch_all(self.sqlite()?).await?;
                bounded(rows.len(), "estate service ids")?;
                for id in rows {
                    out.push(
                        i32::try_from(id).map_err(|_| StoreError::Value("EstateID past int"))?,
                    );
                }
            }
            Backend::Mysql => {
                let sql = format!("{sql} LIMIT {LIST_FETCH}");
                let mut query = sqlx::query_scalar::<_, u32>(&sql);
                if let Some(text) = text {
                    query = query.bind(text);
                }
                let rows = query.fetch_all(self.mysql()?).await?;
                bounded(rows.len(), "estate service ids")?;
                for id in rows {
                    out.push(
                        i32::try_from(id).map_err(|_| StoreError::Value("EstateID past int"))?,
                    );
                }
            }
            Backend::Postgres => {
                let sql = format!("{sql} LIMIT {LIST_FETCH}");
                let mut query = sqlx::query_scalar::<_, i32>(&sql);
                if let Some(text) = text {
                    query = query.bind(text);
                }
                let rows = query.fetch_all(self.postgres()?).await?;
                bounded(rows.len(), "estate service ids")?;
                out = rows;
            }
        }
        Ok(out)
    }

    fn sqlite(&self) -> Result<&sqlx::SqlitePool, StoreError> {
        self.pool
            .sqlite()
            .ok_or(StoreError::Value("not a SQLite pool"))
    }

    fn mysql(&self) -> Result<&sqlx::MySqlPool, StoreError> {
        self.pool
            .mysql()
            .ok_or(StoreError::Value("not a MySQL pool"))
    }

    fn postgres(&self) -> Result<&sqlx::PgPool, StoreError> {
        self.pool
            .postgres()
            .ok_or(StoreError::Value("not a PostgreSQL pool"))
    }
}

enum Key {
    Text(String),
    Int(i32),
    Id(Uuid),
}

fn bind_key<'q, O>(
    query: sqlx::query::QueryScalar<'q, sqlx::Sqlite, O, sqlx::sqlite::SqliteArguments<'q>>,
    key: &Key,
) -> sqlx::query::QueryScalar<'q, sqlx::Sqlite, O, sqlx::sqlite::SqliteArguments<'q>> {
    match key {
        Key::Text(text) => query.bind(text.clone()),
        Key::Int(id) => query.bind(*id),
        Key::Id(id) => query.bind(id.to_string()),
    }
}

fn bind_key_sqlite<'q>(
    query: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>,
    key: &Key,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    match key {
        Key::Text(text) => query.bind(text.clone()),
        Key::Int(id) => query.bind(*id),
        Key::Id(id) => query.bind(id.to_string()),
    }
}

fn bind_key_mysql<'q>(
    query: sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments>,
    key: &Key,
) -> sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments> {
    match key {
        Key::Text(text) => query.bind(text.clone()),
        Key::Int(id) => query.bind(*id),
        Key::Id(id) => query.bind(id.to_string()),
    }
}

fn bind_key_pg<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    key: &Key,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match key {
        Key::Text(text) => query.bind(text.clone()),
        Key::Int(id) => query.bind(*id),
        Key::Id(id) => query.bind(*id),
    }
}

async fn finish<DB: sqlx::Database>(
    tx: sqlx::Transaction<'_, DB>,
    affected: u64,
) -> Result<bool, StoreError> {
    if affected == 0 {
        tx.rollback().await?;
        Ok(false)
    } else {
        tx.commit().await?;
        Ok(true)
    }
}

/// The settings in `COLUMNS` order.
fn cells(es: &EstateSettings) -> [Cell; 28] {
    [
        Cell::Unsigned(es.estate_id),
        Cell::Text(es.estate_name.clone()),
        Cell::Flag(es.allow_landmark),
        Cell::Flag(es.allow_parcel_changes),
        Cell::Flag(es.allow_set_home),
        Cell::Unsigned(es.parent_estate_id),
        Cell::Single(es.billable_factor),
        Cell::Int(es.price_per_meter),
        Cell::Int(es.redirect_grid_x),
        Cell::Int(es.redirect_grid_y),
        Cell::Flag(es.use_global_time),
        Cell::Flag(es.fixed_sun),
        Cell::Double(es.sun_position),
        Cell::Flag(es.allow_voice),
        Cell::Flag(es.allow_direct_teleport),
        Cell::Flag(es.deny_anonymous),
        Cell::Flag(es.deny_identified),
        Cell::Flag(es.deny_transacted),
        Cell::Flag(es.abuse_email_to_estate_owner),
        Cell::Flag(es.block_dwell),
        Cell::Flag(es.estate_skip_scripts),
        Cell::Flag(es.reset_home_on_teleport),
        Cell::Flag(es.tax_free),
        Cell::Flag(es.public_access),
        Cell::Text(es.abuse_email.clone()),
        Cell::Id(es.estate_owner),
        Cell::Flag(es.deny_minors),
        Cell::Flag(es.allow_environment_override),
    ]
}

/// SQLite and MySQL bind every value as text: `"1"`/`"0"` for a bool and
/// `ToString()` for the rest.
fn text_value(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) => text.clone(),
        Cell::Flag(true) => "1".to_string(),
        Cell::Flag(false) => "0".to_string(),
        Cell::Unsigned(value) => value.to_string(),
        Cell::Int(value) => value.to_string(),
        Cell::Single(value) => float_text(*value),
        Cell::Double(value) => double_text(*value),
        Cell::Id(id) => id.to_string(),
    }
}

/// PostgreSQL binds typed values through `PGSQLManager.CreateParameter`.
fn bind_pg<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    cell: &Cell,
) -> Result<sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>, StoreError> {
    Ok(match cell {
        Cell::Text(text) => query.bind(text.clone()),
        Cell::Flag(flag) => query.bind(*flag),
        Cell::Unsigned(value) => query.bind(signed(*value)?),
        Cell::Int(value) => query.bind(*value),
        Cell::Single(value) => query.bind(f64::from(*value)),
        Cell::Double(value) => query.bind(*value),
        Cell::Id(id) => query.bind(*id),
    })
}

fn check_write(es: &EstateSettings) -> Result<(), StoreError> {
    for text in [&es.estate_name, &es.abuse_email] {
        if text.len() > TEXT_BYTES {
            text_limit(text.len() as i64, "estate service settings write");
            return Err(StoreError::Value("settings text past estate.text-bytes"));
        }
    }
    let longest = [
        es.managers.len(),
        es.access.len(),
        es.groups.len(),
        es.allowed_experiences.len(),
        es.key_experiences.len(),
        es.blocked_experiences.len(),
        es.bans.len(),
    ]
    .into_iter()
    .max()
    .unwrap_or(0);
    if longest > LIST_ROWS {
        list_limit(longest, "estate service write");
        return Err(StoreError::Value("estate list past estate.list-rows"));
    }
    Ok(())
}

fn text_limit(observed: i64, context: &'static str) {
    ferroan_diag::refuse(
        ferroan_diag::ESTATE_TEXT_BYTES,
        ferroan_diag::Kind::Hard,
        TEXT_BYTES as u64,
        u64::try_from(observed).unwrap_or(u64::MAX),
        context,
    );
}

fn bounded(rows: usize, context: &'static str) -> Result<(), StoreError> {
    if rows > LIST_ROWS {
        list_limit(rows, context);
        return Err(StoreError::Value("estate rows past estate.list-rows"));
    }
    Ok(())
}

/// `(int)es.EstateID` for the PostgreSQL parameters and `LinkRegion`.
fn signed(id: u32) -> Result<i32, StoreError> {
    i32::try_from(id).map_err(|_| StoreError::Value("EstateID past int"))
}

/// `DBGuid.FromDB` on a string, and `UUID.TryParse` in the SQLite store: an
/// id that does not parse is the zero id.
fn db_guid(text: &str) -> Uuid {
    parse_uuid(text).unwrap_or_default()
}

fn u32_cell(value: i64) -> Result<u32, StoreError> {
    u32::try_from(value).map_err(|_| StoreError::Value("unsigned estate column out of range"))
}

fn i32_cell(value: i64) -> Result<i32, StoreError> {
    i32::try_from(value).map_err(|_| StoreError::Value("int estate column out of range"))
}

/// `Convert.ChangeType` over the SQLite reader's typed values.
fn sqlite_settings(row: &sqlx::sqlite::SqliteRow) -> Result<EstateSettings, StoreError> {
    let int = |name: &str| row.try_get::<i64, _>(name).map_err(StoreError::from);
    let flag = |name: &str| int(name).and_then(i32_cell).map(|v| v != 0);
    let real = |name: &str| row.try_get::<f64, _>(name).map_err(StoreError::from);
    let text = |name: &str| {
        row.try_get::<Option<String>, _>(name)
            .map(Option::unwrap_or_default)
            .map_err(StoreError::from)
    };
    Ok(EstateSettings {
        estate_id: u32_cell(int("EstateID")?)?,
        estate_name: text("EstateName")?,
        allow_landmark: flag("AllowLandmark")?,
        allow_parcel_changes: flag("AllowParcelChanges")?,
        allow_set_home: flag("AllowSetHome")?,
        parent_estate_id: u32_cell(int("ParentEstateID")?)?,
        billable_factor: real("BillableFactor")? as f32,
        price_per_meter: i32_cell(int("PricePerMeter")?)?,
        redirect_grid_x: i32_cell(int("RedirectGridX")?)?,
        redirect_grid_y: i32_cell(int("RedirectGridY")?)?,
        use_global_time: flag("UseGlobalTime")?,
        fixed_sun: flag("FixedSun")?,
        sun_position: real("SunPosition")?,
        allow_voice: flag("AllowVoice")?,
        allow_direct_teleport: flag("AllowDirectTeleport")?,
        deny_anonymous: flag("DenyAnonymous")?,
        deny_identified: flag("DenyIdentified")?,
        deny_transacted: flag("DenyTransacted")?,
        abuse_email_to_estate_owner: flag("AbuseEmailToEstateOwner")?,
        block_dwell: flag("BlockDwell")?,
        estate_skip_scripts: flag("EstateSkipScripts")?,
        reset_home_on_teleport: flag("ResetHomeOnTeleport")?,
        tax_free: flag("TaxFree")?,
        public_access: flag("PublicAccess")?,
        abuse_email: text("AbuseEmail")?,
        estate_owner: db_guid(&text("EstateOwner")?),
        deny_minors: flag("DenyMinors")?,
        allow_environment_override: flag("AllowEnviromentOverride")?,
        ..EstateSettings::default()
    })
}

/// MySqlConnector's typed values, as `FieldInfo.SetValue` takes them.
fn mysql_settings(row: &sqlx::mysql::MySqlRow) -> Result<EstateSettings, StoreError> {
    let unsigned = |name: &str| row.try_get::<u32, _>(name).map_err(StoreError::from);
    let int = |name: &str| row.try_get::<i32, _>(name).map_err(StoreError::from);
    let flag = |name: &str| {
        row.try_get::<i8, _>(name)
            .map(|v| v != 0)
            .map_err(StoreError::from)
    };
    // A NULL EstateName is `SetValue(es, DBNull)`, which throws.
    let text = |name: &str| row.try_get::<String, _>(name).map_err(StoreError::from);
    Ok(EstateSettings {
        estate_id: unsigned("EstateID")?,
        estate_name: text("EstateName")?,
        allow_landmark: flag("AllowLandmark")?,
        allow_parcel_changes: flag("AllowParcelChanges")?,
        allow_set_home: flag("AllowSetHome")?,
        parent_estate_id: unsigned("ParentEstateID")?,
        billable_factor: row.try_get::<f32, _>("BillableFactor")?,
        price_per_meter: int("PricePerMeter")?,
        redirect_grid_x: int("RedirectGridX")?,
        redirect_grid_y: int("RedirectGridY")?,
        use_global_time: flag("UseGlobalTime")?,
        fixed_sun: flag("FixedSun")?,
        sun_position: row.try_get::<f64, _>("SunPosition")?,
        allow_voice: flag("AllowVoice")?,
        allow_direct_teleport: flag("AllowDirectTeleport")?,
        deny_anonymous: flag("DenyAnonymous")?,
        deny_identified: flag("DenyIdentified")?,
        deny_transacted: flag("DenyTransacted")?,
        abuse_email_to_estate_owner: flag("AbuseEmailToEstateOwner")?,
        block_dwell: flag("BlockDwell")?,
        estate_skip_scripts: flag("EstateSkipScripts")?,
        reset_home_on_teleport: flag("ResetHomeOnTeleport")?,
        tax_free: flag("TaxFree")?,
        public_access: flag("PublicAccess")?,
        abuse_email: text("AbuseEmail")?,
        estate_owner: db_guid(&text("EstateOwner")?),
        deny_minors: flag("DenyMinors")?,
        allow_environment_override: flag("AllowEnviromentOverride")?,
        ..EstateSettings::default()
    })
}

/// Npgsql's typed values. `Convert.ToSingle` narrows `BillableFactor`.
fn postgres_settings(row: &sqlx::postgres::PgRow) -> Result<EstateSettings, StoreError> {
    let unsigned = |name: &str| {
        row.try_get::<i32, _>(name)
            .map_err(StoreError::from)
            .and_then(|v| u32_cell(i64::from(v)))
    };
    let int = |name: &str| row.try_get::<i32, _>(name).map_err(StoreError::from);
    let flag = |name: &str| row.try_get::<bool, _>(name).map_err(StoreError::from);
    let text = |name: &str| {
        row.try_get::<Option<String>, _>(name)
            .map(Option::unwrap_or_default)
            .map_err(StoreError::from)
    };
    Ok(EstateSettings {
        estate_id: unsigned("EstateID")?,
        estate_name: text("EstateName")?,
        allow_landmark: flag("AllowLandmark")?,
        allow_parcel_changes: flag("AllowParcelChanges")?,
        allow_set_home: flag("AllowSetHome")?,
        parent_estate_id: unsigned("ParentEstateID")?,
        billable_factor: row.try_get::<f64, _>("BillableFactor")? as f32,
        price_per_meter: int("PricePerMeter")?,
        redirect_grid_x: int("RedirectGridX")?,
        redirect_grid_y: int("RedirectGridY")?,
        use_global_time: flag("UseGlobalTime")?,
        fixed_sun: flag("FixedSun")?,
        sun_position: row.try_get::<f64, _>("SunPosition")?,
        allow_voice: flag("AllowVoice")?,
        allow_direct_teleport: flag("AllowDirectTeleport")?,
        deny_anonymous: flag("DenyAnonymous")?,
        deny_identified: flag("DenyIdentified")?,
        deny_transacted: flag("DenyTransacted")?,
        abuse_email_to_estate_owner: flag("AbuseEmailToEstateOwner")?,
        block_dwell: flag("BlockDwell")?,
        estate_skip_scripts: flag("EstateSkipScripts")?,
        reset_home_on_teleport: flag("ResetHomeOnTeleport")?,
        tax_free: flag("TaxFree")?,
        public_access: flag("PublicAccess")?,
        abuse_email: text("AbuseEmail")?,
        estate_owner: row.try_get::<Uuid, _>("EstateOwner")?,
        deny_minors: flag("DenyMinors")?,
        allow_environment_override: flag("AllowEnviromentOverride")?,
        ..EstateSettings::default()
    })
}

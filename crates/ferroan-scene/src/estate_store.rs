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

// Ported from Source/OpenSim.Data.SQLite/SQLiteEstateData.cs,
// Source/OpenSim.Data.MySQL/MySQLEstateData.cs,
// Source/OpenSim.Data.PGSQL/{PGSQLEstateData.cs, PGSQLManager.cs},
// Source/OpenSim.Framework/{EstateSettings.cs, EstateBan.cs}
// and Resources/EstateStore.migrations in those three data trees
// at KanikaBreed/OpenSim-Tranquillity c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Estate settings and the access lists on SQLite, MySQL and PostgreSQL.
//!
//! `StoreEstateSettings` is `SQLiteEstateData.cs` 230, `MySQLEstateData.cs` 249
//! and `PGSQLEstateData.cs` 249 at Pin8 `c401bceecd`. Each one rewrites
//! `estate_settings` and then replaces `estateban`, `estate_managers`,
//! `estate_users`, `estate_groups`, `estate_allowed_experiences`,
//! `estate_key_experiences` and `estate_blocked_experiences`. SQLite and
//! PostgreSQL only update the settings row. A missing row is reported after
//! those lists are replaced, and it is not inserted. MySQL uses `REPLACE`.
//! `LinkRegion` (SQLite 484, MySQL 523, PostgreSQL 545) is [`link_region`]: it
//! replaces `estate_map` for one region and is not part of the settings write.
//! An `EstateID` of 0 is refused, and so is an id above `i32::MAX`. An id
//! below 100 is stored as given. `load_estate` keeps the store's row order.
//! The unit tests cover SQLite. `cargo xtask estate cross` is the MySQL and
//! PostgreSQL evidence.

use ferroan_db::Pool;
use sqlx::QueryBuilder;
use sqlx::Row;
use uuid::Uuid;

use crate::estate::EstateError;

/// Rows kept from one list, including the regions mapped to one estate.
const LIST_ROWS: usize = 4096;
/// One past [`LIST_ROWS`]. A longer result is refused, not truncated.
const LIST_FETCH: i64 = 4097;
/// SQLite cells read as text, including an integer or real column that holds
/// text, and `estateban.banTime`. The same size is refused on write. MySQL's
/// `EstateName` is `varchar(64)`, so a name between 65 and 255 bytes is
/// refused by that column and not by this bound.
const TEXT_BYTES: i64 = 255;
const SETTINGS: &str = "estate_settings";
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

/// One `estateban` row. Pin8 stores empty host columns and reads them back as
/// `0.0.0.0`, so those columns are not part of the estate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EstateBan {
    pub banned: Uuid,
    pub banner: Uuid,
    pub time: i32,
}

/// One estate, the settings row plus the lists `StoreEstateSettings` writes
/// and the regions `LinkRegion` has mapped to it.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq)]
pub struct StoredEstate {
    pub estate_id: u32,
    pub regions: Vec<Uuid>,
    pub name: String,
    pub owner: Uuid,
    pub abuse_email: String,
    pub parent_estate_id: u32,
    pub price_per_meter: i32,
    pub redirect_grid_x: i32,
    pub redirect_grid_y: i32,
    pub billable_factor: f32,
    pub sun_position: f64,
    pub allow_landmark: bool,
    pub allow_parcel_changes: bool,
    pub allow_set_home: bool,
    pub use_global_time: bool,
    pub fixed_sun: bool,
    pub allow_voice: bool,
    pub allow_direct_teleport: bool,
    pub deny_anonymous: bool,
    pub deny_identified: bool,
    pub deny_transacted: bool,
    pub abuse_email_to_estate_owner: bool,
    pub block_dwell: bool,
    pub estate_skip_scripts: bool,
    pub reset_home_on_teleport: bool,
    pub tax_free: bool,
    pub public_access: bool,
    pub deny_minors: bool,
    pub allow_environment_override: bool,
    pub managers: Vec<Uuid>,
    pub users: Vec<Uuid>,
    pub groups: Vec<Uuid>,
    pub allowed_experiences: Vec<Uuid>,
    pub key_experiences: Vec<Uuid>,
    pub blocked_experiences: Vec<Uuid>,
    pub bans: Vec<EstateBan>,
}

/// Write `estate` the way that backend's `StoreEstateSettings` does. The
/// store must already be at the pinned `EstateStore` migration. This writes
/// the settings row and the lists. It does not write `estate_map`; that is
/// [`link_region`]. SQLite and PostgreSQL only update. A missing settings row
/// is [`EstateError::Missing`] after the lists are replaced. MySQL uses
/// `REPLACE`, which inserts when the row is absent.
pub async fn write_estate(pool: &Pool, estate: &StoredEstate) -> Result<(), EstateError> {
    if estate.estate_id == 0 {
        return Err(EstateError::Refused);
    }
    estate_i32(estate.estate_id)?;
    parent_i32(estate.parent_estate_id)?;
    within_write(estate)?;
    if let Some(sqlite) = pool.sqlite() {
        write_sqlite(sqlite, estate).await
    } else if let Some(mysql) = pool.mysql() {
        write_mysql(mysql, estate).await
    } else if let Some(postgres) = pool.postgres() {
        write_postgres(postgres, estate).await
    } else {
        Err(EstateError::Refused)
    }
}

/// Replace `estate_map` for `region` the way `LinkRegion` does. `regions` on
/// [`StoredEstate`] stays the read side.
pub async fn link_region(pool: &Pool, region: Uuid, estate_id: u32) -> Result<(), EstateError> {
    if estate_id == 0 {
        return Err(EstateError::Refused);
    }
    let id = estate_i32(estate_id)?;
    if let Some(sqlite) = pool.sqlite() {
        link_sqlite(sqlite, region, &estate_id.to_string()).await
    } else if let Some(mysql) = pool.mysql() {
        link_mysql(mysql, region, id).await
    } else if let Some(postgres) = pool.postgres() {
        link_postgres(postgres, region, id).await
    } else {
        Err(EstateError::Refused)
    }
}

/// The estate mapped to `region`, or `None` when the map has no row.
/// List order is the order the store returned. A list longer than
/// [`LIST_ROWS`], or a SQLite TEXT cell longer than [`TEXT_BYTES`], is refused.
pub async fn load_estate(pool: &Pool, region: Uuid) -> Result<Option<StoredEstate>, EstateError> {
    if let Some(sqlite) = pool.sqlite() {
        load_sqlite(sqlite, region).await
    } else if let Some(mysql) = pool.mysql() {
        load_mysql(mysql, region).await
    } else if let Some(postgres) = pool.postgres() {
        load_postgres(postgres, region).await
    } else {
        Err(EstateError::Refused)
    }
}

fn db(error: sqlx::Error) -> EstateError {
    EstateError::Database(error)
}

fn estate_i32(id: u32) -> Result<i32, EstateError> {
    i32::try_from(id).map_err(|_| EstateError::Refused)
}

fn parent_i32(id: u32) -> Result<i32, EstateError> {
    i32::try_from(id).map_err(|_| EstateError::Refused)
}

fn within_write(estate: &StoredEstate) -> Result<(), EstateError> {
    let longest = (estate.name.len() as u64).max(estate.abuse_email.len() as u64);
    if longest > TEXT_BYTES as u64 {
        return Err(text_limit(longest));
    }
    let lists = [
        estate.managers.len(),
        estate.users.len(),
        estate.groups.len(),
        estate.allowed_experiences.len(),
        estate.key_experiences.len(),
        estate.blocked_experiences.len(),
        estate.bans.len(),
    ];
    if let Some(observed) = lists.into_iter().find(|len| *len > LIST_ROWS) {
        return Err(list_limit(observed as u64));
    }
    Ok(())
}

fn list_limit(observed: u64) -> EstateError {
    ferroan_diag::refuse(
        ferroan_diag::ESTATE_LIST_ROWS,
        ferroan_diag::Kind::Hard,
        LIST_ROWS as u64,
        observed,
        "estate",
    );
    EstateError::Limit(ferroan_diag::ESTATE_LIST_ROWS)
}

fn text_limit(observed: u64) -> EstateError {
    ferroan_diag::refuse(
        ferroan_diag::ESTATE_TEXT_BYTES,
        ferroan_diag::Kind::Hard,
        TEXT_BYTES as u64,
        observed,
        "estate",
    );
    EstateError::Limit(ferroan_diag::ESTATE_TEXT_BYTES)
}

fn bad(table: &'static str, column: &'static str) -> EstateError {
    EstateError::BadCell { table, column }
}

fn uuid_text(id: Uuid) -> String {
    id.as_hyphenated().to_string()
}

async fn write_sqlite(pool: &sqlx::SqlitePool, estate: &StoredEstate) -> Result<(), EstateError> {
    let id = i64::from(estate_i32(estate.estate_id)?);
    let parent = i64::from(parent_i32(estate.parent_estate_id)?);
    // A missing settings row is reported and not inserted. `sqlite3_changes`
    // counts a matched row even when the stored values do not change, so this
    // lookup is not a workaround for that count.
    let present = sqlx::query("SELECT 1 FROM estate_settings WHERE EstateID = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    if present.is_some() {
        let mut update = QueryBuilder::new("UPDATE estate_settings SET ");
        push_sqlite_assignments(&mut update, estate, parent);
        update.push(" WHERE EstateID = ").push_bind(id);
        update.build().execute(pool).await.map_err(db)?;
    }
    let id_text = estate.estate_id.to_string();
    save_sqlite_bans(pool, &id_text, &estate.bans).await?;
    save_sqlite_ids(pool, "estate_managers", &id_text, &estate.managers).await?;
    save_sqlite_ids(pool, "estate_users", &id_text, &estate.users).await?;
    save_sqlite_ids(pool, "estate_groups", &id_text, &estate.groups).await?;
    save_sqlite_ids(
        pool,
        "estate_allowed_experiences",
        &id_text,
        &estate.allowed_experiences,
    )
    .await?;
    save_sqlite_ids(
        pool,
        "estate_key_experiences",
        &id_text,
        &estate.key_experiences,
    )
    .await?;
    save_sqlite_ids(
        pool,
        "estate_blocked_experiences",
        &id_text,
        &estate.blocked_experiences,
    )
    .await?;
    if present.is_none() {
        return Err(EstateError::Missing);
    }
    Ok(())
}

fn push_sqlite_assignments(
    query: &mut QueryBuilder<'_, sqlx::Sqlite>,
    estate: &StoredEstate,
    parent: i64,
) {
    query
        .push("EstateName = ")
        .push_bind(estate.name.clone())
        .push(", AllowLandmark = ")
        .push_bind(i64::from(estate.allow_landmark))
        .push(", AllowParcelChanges = ")
        .push_bind(i64::from(estate.allow_parcel_changes))
        .push(", AllowSetHome = ")
        .push_bind(i64::from(estate.allow_set_home))
        .push(", ParentEstateID = ")
        .push_bind(parent)
        .push(", BillableFactor = ")
        .push_bind(sqlite_billable(estate.billable_factor))
        .push(", PricePerMeter = ")
        .push_bind(i64::from(estate.price_per_meter))
        .push(", RedirectGridX = ")
        .push_bind(i64::from(estate.redirect_grid_x))
        .push(", RedirectGridY = ")
        .push_bind(i64::from(estate.redirect_grid_y))
        .push(", UseGlobalTime = ")
        .push_bind(i64::from(estate.use_global_time))
        .push(", FixedSun = ")
        .push_bind(i64::from(estate.fixed_sun))
        .push(", SunPosition = ")
        .push_bind(estate.sun_position)
        .push(", AllowVoice = ")
        .push_bind(i64::from(estate.allow_voice))
        .push(", AllowDirectTeleport = ")
        .push_bind(i64::from(estate.allow_direct_teleport))
        .push(", DenyAnonymous = ")
        .push_bind(i64::from(estate.deny_anonymous))
        .push(", DenyIdentified = ")
        .push_bind(i64::from(estate.deny_identified))
        .push(", DenyTransacted = ")
        .push_bind(i64::from(estate.deny_transacted))
        .push(", AbuseEmailToEstateOwner = ")
        .push_bind(i64::from(estate.abuse_email_to_estate_owner))
        .push(", BlockDwell = ")
        .push_bind(i64::from(estate.block_dwell))
        .push(", EstateSkipScripts = ")
        .push_bind(i64::from(estate.estate_skip_scripts))
        .push(", ResetHomeOnTeleport = ")
        .push_bind(i64::from(estate.reset_home_on_teleport))
        .push(", TaxFree = ")
        .push_bind(i64::from(estate.tax_free))
        .push(", PublicAccess = ")
        .push_bind(i64::from(estate.public_access))
        .push(", AbuseEmail = ")
        .push_bind(estate.abuse_email.clone())
        .push(", EstateOwner = ")
        .push_bind(uuid_text(estate.owner))
        .push(", DenyMinors = ")
        .push_bind(i64::from(estate.deny_minors))
        .push(", AllowEnviromentOverride = ")
        .push_bind(i64::from(estate.allow_environment_override));
}

// Pin9 binds every non-bool field with `ToString()` (`SQLiteEstateData.cs`
// 222 and 256). For a float that text is the shortest round-trip, and the
// REAL column stores the double nearest to it. `f32` Display is that text.
// A parse failure keeps the f32 bits.
fn sqlite_billable(factor: f32) -> f64 {
    match factor.to_string().parse::<f64>() {
        Ok(value) => value,
        Err(_) => f64::from(factor),
    }
}

async fn save_sqlite_ids(
    pool: &sqlx::SqlitePool,
    table: &str,
    estate_id: &str,
    ids: &[Uuid],
) -> Result<(), EstateError> {
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query(&format!("DELETE FROM {table} WHERE EstateID = ?1"))
        .bind(estate_id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    for id in ids {
        sqlx::query(&format!(
            "INSERT INTO {table} (EstateID, uuid) VALUES (?1, ?2)"
        ))
        .bind(estate_id)
        .bind(uuid_text(*id))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    Ok(())
}

async fn save_sqlite_bans(
    pool: &sqlx::SqlitePool,
    estate_id: &str,
    bans: &[EstateBan],
) -> Result<(), EstateError> {
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query("DELETE FROM estateban WHERE EstateID = ?1")
        .bind(estate_id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    for ban in bans {
        sqlx::query(
            "INSERT INTO estateban (EstateID, bannedUUID, bannedIp, bannedIpHostMask, \
             bannedNameMask, banningUUID, banTime) VALUES (?1, ?2, '', '', '', ?3, ?4)",
        )
        .bind(estate_id)
        .bind(uuid_text(ban.banned))
        .bind(uuid_text(ban.banner))
        .bind(i64::from(ban.time))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    Ok(())
}

async fn link_sqlite(
    pool: &sqlx::SqlitePool,
    region: Uuid,
    estate_id: &str,
) -> Result<(), EstateError> {
    let region = uuid_text(region);
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query("DELETE FROM estate_map WHERE RegionID = ?1")
        .bind(&region)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let inserted = sqlx::query("INSERT INTO estate_map (RegionID, EstateID) VALUES (?1, ?2)")
        .bind(&region)
        .bind(estate_id)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
    if inserted == 0 {
        return Err(EstateError::Refused);
    }
    tx.commit().await.map_err(db)?;
    Ok(())
}

async fn write_mysql(pool: &sqlx::MySqlPool, estate: &StoredEstate) -> Result<(), EstateError> {
    let id = estate_i32(estate.estate_id)?;
    let parent = parent_i32(estate.parent_estate_id)?;
    let mut replace = QueryBuilder::new(
        "REPLACE INTO estate_settings (EstateID, EstateName, AllowLandmark, \
         AllowParcelChanges, AllowSetHome, ParentEstateID, BillableFactor, \
         PricePerMeter, RedirectGridX, RedirectGridY, UseGlobalTime, FixedSun, \
         SunPosition, AllowVoice, AllowDirectTeleport, DenyAnonymous, \
         DenyIdentified, DenyTransacted, AbuseEmailToEstateOwner, BlockDwell, \
         EstateSkipScripts, ResetHomeOnTeleport, TaxFree, PublicAccess, \
         AbuseEmail, EstateOwner, DenyMinors, AllowEnviromentOverride) VALUES (",
    );
    replace.push_bind(id);
    replace.push(", ");
    push_mysql_values(&mut replace, estate, parent);
    replace.push(")");
    replace.build().execute(pool).await.map_err(db)?;
    save_mysql_bans(pool, id, &estate.bans).await?;
    save_mysql_ids(pool, "estate_managers", id, &estate.managers).await?;
    save_mysql_ids(pool, "estate_users", id, &estate.users).await?;
    save_mysql_ids(pool, "estate_groups", id, &estate.groups).await?;
    save_mysql_ids(
        pool,
        "estate_allowed_experiences",
        id,
        &estate.allowed_experiences,
    )
    .await?;
    save_mysql_ids(pool, "estate_key_experiences", id, &estate.key_experiences).await?;
    save_mysql_ids(
        pool,
        "estate_blocked_experiences",
        id,
        &estate.blocked_experiences,
    )
    .await?;
    Ok(())
}

fn push_mysql_values(
    query: &mut QueryBuilder<'_, sqlx::MySql>,
    estate: &StoredEstate,
    parent: i32,
) {
    query
        .push_bind(estate.name.clone())
        .push(", ")
        .push_bind(i32::from(estate.allow_landmark))
        .push(", ")
        .push_bind(i32::from(estate.allow_parcel_changes))
        .push(", ")
        .push_bind(i32::from(estate.allow_set_home))
        .push(", ")
        .push_bind(parent)
        .push(", ")
        .push_bind(f64::from(estate.billable_factor))
        .push(", ")
        .push_bind(estate.price_per_meter)
        .push(", ")
        .push_bind(estate.redirect_grid_x)
        .push(", ")
        .push_bind(estate.redirect_grid_y)
        .push(", ")
        .push_bind(i32::from(estate.use_global_time))
        .push(", ")
        .push_bind(i32::from(estate.fixed_sun))
        .push(", ")
        .push_bind(estate.sun_position)
        .push(", ")
        .push_bind(i32::from(estate.allow_voice))
        .push(", ")
        .push_bind(i32::from(estate.allow_direct_teleport))
        .push(", ")
        .push_bind(i32::from(estate.deny_anonymous))
        .push(", ")
        .push_bind(i32::from(estate.deny_identified))
        .push(", ")
        .push_bind(i32::from(estate.deny_transacted))
        .push(", ")
        .push_bind(i32::from(estate.abuse_email_to_estate_owner))
        .push(", ")
        .push_bind(i32::from(estate.block_dwell))
        .push(", ")
        .push_bind(i32::from(estate.estate_skip_scripts))
        .push(", ")
        .push_bind(i32::from(estate.reset_home_on_teleport))
        .push(", ")
        .push_bind(i32::from(estate.tax_free))
        .push(", ")
        .push_bind(i32::from(estate.public_access))
        .push(", ")
        .push_bind(estate.abuse_email.clone())
        .push(", ")
        .push_bind(uuid_text(estate.owner))
        .push(", ")
        .push_bind(i32::from(estate.deny_minors))
        .push(", ")
        .push_bind(i32::from(estate.allow_environment_override));
}

async fn save_mysql_ids(
    pool: &sqlx::MySqlPool,
    table: &str,
    estate_id: i32,
    ids: &[Uuid],
) -> Result<(), EstateError> {
    let id_text = estate_id.to_string();
    sqlx::query(&format!("DELETE FROM {table} WHERE EstateID = ?"))
        .bind(&id_text)
        .execute(pool)
        .await
        .map_err(db)?;
    for id in ids {
        sqlx::query(&format!(
            "INSERT INTO {table} (EstateID, uuid) VALUES (?, ?)"
        ))
        .bind(&id_text)
        .bind(uuid_text(*id))
        .execute(pool)
        .await
        .map_err(db)?;
    }
    Ok(())
}

async fn save_mysql_bans(
    pool: &sqlx::MySqlPool,
    estate_id: i32,
    bans: &[EstateBan],
) -> Result<(), EstateError> {
    let id_text = estate_id.to_string();
    sqlx::query("DELETE FROM estateban WHERE EstateID = ?")
        .bind(&id_text)
        .execute(pool)
        .await
        .map_err(db)?;
    for ban in bans {
        sqlx::query(
            "INSERT INTO estateban (EstateID, bannedUUID, bannedIp, bannedIpHostMask, \
             bannedNameMask, banningUUID, banTime) VALUES (?, ?, '', '', '', ?, ?)",
        )
        .bind(&id_text)
        .bind(uuid_text(ban.banned))
        .bind(uuid_text(ban.banner))
        .bind(ban.time)
        .execute(pool)
        .await
        .map_err(db)?;
    }
    Ok(())
}

async fn link_mysql(
    pool: &sqlx::MySqlPool,
    region: Uuid,
    estate_id: i32,
) -> Result<(), EstateError> {
    let mut tx = pool.begin().await.map_err(db)?;
    let region = uuid_text(region);
    sqlx::query("DELETE FROM estate_map WHERE RegionID = ?")
        .bind(&region)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let inserted = sqlx::query("INSERT INTO estate_map (RegionID, EstateID) VALUES (?, ?)")
        .bind(&region)
        .bind(estate_id)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
    if inserted == 0 {
        return Err(EstateError::Refused);
    }
    tx.commit().await.map_err(db)?;
    Ok(())
}

async fn write_postgres(pool: &sqlx::PgPool, estate: &StoredEstate) -> Result<(), EstateError> {
    let id = estate_i32(estate.estate_id)?;
    let parent = parent_i32(estate.parent_estate_id)?;
    let present = sqlx::query("SELECT 1 FROM estate_settings WHERE \"EstateID\" = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    if present.is_some() {
        let mut update = QueryBuilder::new("UPDATE estate_settings SET ");
        push_postgres_assignments(&mut update, estate, parent);
        update.push(" WHERE \"EstateID\" = ").push_bind(id);
        update.build().execute(pool).await.map_err(db)?;
    }
    save_postgres_bans(pool, id, &estate.bans).await?;
    save_postgres_ids(pool, "estate_managers", id, &estate.managers).await?;
    save_postgres_ids(pool, "estate_users", id, &estate.users).await?;
    save_postgres_ids(pool, "estate_groups", id, &estate.groups).await?;
    save_postgres_ids(
        pool,
        "estate_allowed_experiences",
        id,
        &estate.allowed_experiences,
    )
    .await?;
    save_postgres_ids(pool, "estate_key_experiences", id, &estate.key_experiences).await?;
    save_postgres_ids(
        pool,
        "estate_blocked_experiences",
        id,
        &estate.blocked_experiences,
    )
    .await?;
    if present.is_none() {
        return Err(EstateError::Missing);
    }
    Ok(())
}

fn push_postgres_assignments(
    query: &mut QueryBuilder<'_, sqlx::Postgres>,
    estate: &StoredEstate,
    parent: i32,
) {
    query
        .push("\"EstateName\" = ")
        .push_bind(estate.name.clone())
        .push(", \"AllowLandmark\" = ")
        .push_bind(estate.allow_landmark)
        .push(", \"AllowParcelChanges\" = ")
        .push_bind(estate.allow_parcel_changes)
        .push(", \"AllowSetHome\" = ")
        .push_bind(estate.allow_set_home)
        .push(", \"ParentEstateID\" = ")
        .push_bind(parent)
        .push(", \"BillableFactor\" = ")
        .push_bind(f64::from(estate.billable_factor))
        .push(", \"PricePerMeter\" = ")
        .push_bind(estate.price_per_meter)
        .push(", \"RedirectGridX\" = ")
        .push_bind(estate.redirect_grid_x)
        .push(", \"RedirectGridY\" = ")
        .push_bind(estate.redirect_grid_y)
        .push(", \"UseGlobalTime\" = ")
        .push_bind(estate.use_global_time)
        .push(", \"FixedSun\" = ")
        .push_bind(estate.fixed_sun)
        .push(", \"SunPosition\" = ")
        .push_bind(estate.sun_position)
        .push(", \"AllowVoice\" = ")
        .push_bind(estate.allow_voice)
        .push(", \"AllowDirectTeleport\" = ")
        .push_bind(estate.allow_direct_teleport)
        .push(", \"DenyAnonymous\" = ")
        .push_bind(estate.deny_anonymous)
        .push(", \"DenyIdentified\" = ")
        .push_bind(estate.deny_identified)
        .push(", \"DenyTransacted\" = ")
        .push_bind(estate.deny_transacted)
        .push(", \"AbuseEmailToEstateOwner\" = ")
        .push_bind(estate.abuse_email_to_estate_owner)
        .push(", \"BlockDwell\" = ")
        .push_bind(estate.block_dwell)
        .push(", \"EstateSkipScripts\" = ")
        .push_bind(estate.estate_skip_scripts)
        .push(", \"ResetHomeOnTeleport\" = ")
        .push_bind(estate.reset_home_on_teleport)
        .push(", \"TaxFree\" = ")
        .push_bind(estate.tax_free)
        .push(", \"PublicAccess\" = ")
        .push_bind(estate.public_access)
        .push(", \"AbuseEmail\" = ")
        .push_bind(estate.abuse_email.clone())
        .push(", \"EstateOwner\" = ")
        .push_bind(estate.owner)
        .push(", \"DenyMinors\" = ")
        .push_bind(estate.deny_minors)
        .push(", \"AllowEnviromentOverride\" = ")
        .push_bind(estate.allow_environment_override);
}

async fn save_postgres_ids(
    pool: &sqlx::PgPool,
    table: &str,
    estate_id: i32,
    ids: &[Uuid],
) -> Result<(), EstateError> {
    sqlx::query(&format!("DELETE FROM {table} WHERE \"EstateID\" = $1"))
        .bind(estate_id)
        .execute(pool)
        .await
        .map_err(db)?;
    for id in ids {
        sqlx::query(&format!(
            "INSERT INTO {table} (\"EstateID\", uuid) VALUES ($1, $2)"
        ))
        .bind(estate_id)
        .bind(*id)
        .execute(pool)
        .await
        .map_err(db)?;
    }
    Ok(())
}

async fn save_postgres_bans(
    pool: &sqlx::PgPool,
    estate_id: i32,
    bans: &[EstateBan],
) -> Result<(), EstateError> {
    sqlx::query("DELETE FROM estateban WHERE \"EstateID\" = $1")
        .bind(estate_id)
        .execute(pool)
        .await
        .map_err(db)?;
    for ban in bans {
        sqlx::query(
            "INSERT INTO estateban (\"EstateID\", \"bannedUUID\", \"bannedIp\", \
             \"bannedIpHostMask\", \"bannedNameMask\", \"banningUUID\", \"banTime\") \
             VALUES ($1, $2, '', '', '', $3, $4)",
        )
        .bind(estate_id)
        .bind(ban.banned)
        .bind(ban.banner)
        .bind(ban.time)
        .execute(pool)
        .await
        .map_err(db)?;
    }
    Ok(())
}

async fn link_postgres(
    pool: &sqlx::PgPool,
    region: Uuid,
    estate_id: i32,
) -> Result<(), EstateError> {
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query("DELETE FROM estate_map WHERE \"RegionID\" = $1")
        .bind(region)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let inserted =
        sqlx::query("INSERT INTO estate_map (\"RegionID\", \"EstateID\") VALUES ($1, $2)")
            .bind(region)
            .bind(estate_id)
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
    if inserted == 0 {
        return Err(EstateError::Refused);
    }
    tx.commit().await.map_err(db)?;
    Ok(())
}

const SQLITE_SELECT: &str = "SELECT \
    CAST(s.EstateID AS TEXT), CAST(s.EstateName AS TEXT), \
    CAST(s.AllowLandmark AS TEXT), CAST(s.AllowParcelChanges AS TEXT), \
    CAST(s.AllowSetHome AS TEXT), CAST(s.ParentEstateID AS TEXT), \
    s.BillableFactor, CAST(s.PricePerMeter AS TEXT), \
    CAST(s.RedirectGridX AS TEXT), CAST(s.RedirectGridY AS TEXT), \
    CAST(s.UseGlobalTime AS TEXT), CAST(s.FixedSun AS TEXT), \
    s.SunPosition, CAST(s.AllowVoice AS TEXT), \
    CAST(s.AllowDirectTeleport AS TEXT), CAST(s.DenyAnonymous AS TEXT), \
    CAST(s.DenyIdentified AS TEXT), CAST(s.DenyTransacted AS TEXT), \
    CAST(s.AbuseEmailToEstateOwner AS TEXT), CAST(s.BlockDwell AS TEXT), \
    CAST(s.EstateSkipScripts AS TEXT), CAST(s.ResetHomeOnTeleport AS TEXT), \
    CAST(s.TaxFree AS TEXT), CAST(s.PublicAccess AS TEXT), \
    CAST(s.AbuseEmail AS TEXT), CAST(s.EstateOwner AS TEXT), \
    CAST(s.DenyMinors AS TEXT), CAST(s.AllowEnviromentOverride AS TEXT) \
    FROM estate_map AS m \
    LEFT JOIN estate_settings AS s ON m.EstateID = s.EstateID \
    WHERE s.EstateID IS NOT NULL AND m.RegionID = ?1";

async fn load_sqlite(
    pool: &sqlx::SqlitePool,
    region: Uuid,
) -> Result<Option<StoredEstate>, EstateError> {
    sqlite_settings_text(pool, region).await?;
    let row = sqlx::query(SQLITE_SELECT)
        .bind(uuid_text(region))
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let (cells, billable, sun) = sqlite_cells(&row)?;
    let id = parse_i32(&cells[0], SETTINGS, COLUMNS[0])?;
    finish(
        cells,
        EstateLists {
            regions: read_sqlite_ids(pool, "estate_map", "RegionID", id).await?,
            managers: read_sqlite_ids(pool, "estate_managers", "uuid", id).await?,
            users: read_sqlite_ids(pool, "estate_users", "uuid", id).await?,
            groups: read_sqlite_ids(pool, "estate_groups", "uuid", id).await?,
            allowed: read_sqlite_ids(pool, "estate_allowed_experiences", "uuid", id).await?,
            keys: read_sqlite_ids(pool, "estate_key_experiences", "uuid", id).await?,
            blocked: read_sqlite_ids(pool, "estate_blocked_experiences", "uuid", id).await?,
            bans: read_sqlite_bans(pool, id).await?,
        },
        Some((billable, sun)),
    )
    .map(Some)
}

const SQLITE_TEXT_LENGTHS: &str = "SELECT coalesce(max(\
    ifnull(length(CAST(s.EstateID AS BLOB)), 0), \
    ifnull(length(CAST(s.EstateName AS BLOB)), 0), \
    ifnull(length(CAST(s.AllowLandmark AS BLOB)), 0), \
    ifnull(length(CAST(s.AllowParcelChanges AS BLOB)), 0), \
    ifnull(length(CAST(s.AllowSetHome AS BLOB)), 0), \
    ifnull(length(CAST(s.ParentEstateID AS BLOB)), 0), \
    ifnull(length(CAST(s.BillableFactor AS BLOB)), 0), \
    ifnull(length(CAST(s.PricePerMeter AS BLOB)), 0), \
    ifnull(length(CAST(s.RedirectGridX AS BLOB)), 0), \
    ifnull(length(CAST(s.RedirectGridY AS BLOB)), 0), \
    ifnull(length(CAST(s.UseGlobalTime AS BLOB)), 0), \
    ifnull(length(CAST(s.FixedSun AS BLOB)), 0), \
    ifnull(length(CAST(s.SunPosition AS BLOB)), 0), \
    ifnull(length(CAST(s.AllowVoice AS BLOB)), 0), \
    ifnull(length(CAST(s.AllowDirectTeleport AS BLOB)), 0), \
    ifnull(length(CAST(s.DenyAnonymous AS BLOB)), 0), \
    ifnull(length(CAST(s.DenyIdentified AS BLOB)), 0), \
    ifnull(length(CAST(s.DenyTransacted AS BLOB)), 0), \
    ifnull(length(CAST(s.AbuseEmailToEstateOwner AS BLOB)), 0), \
    ifnull(length(CAST(s.BlockDwell AS BLOB)), 0), \
    ifnull(length(CAST(s.EstateSkipScripts AS BLOB)), 0), \
    ifnull(length(CAST(s.ResetHomeOnTeleport AS BLOB)), 0), \
    ifnull(length(CAST(s.TaxFree AS BLOB)), 0), \
    ifnull(length(CAST(s.PublicAccess AS BLOB)), 0), \
    ifnull(length(CAST(s.AbuseEmail AS BLOB)), 0), \
    ifnull(length(CAST(s.EstateOwner AS BLOB)), 0), \
    ifnull(length(CAST(s.DenyMinors AS BLOB)), 0), \
    ifnull(length(CAST(s.AllowEnviromentOverride AS BLOB)), 0)), 0), \
    coalesce((SELECT max(length(CAST(banTime AS BLOB))) FROM estateban AS b \
              WHERE b.EstateID = s.EstateID), 0) \
    FROM estate_map AS m \
    LEFT JOIN estate_settings AS s ON m.EstateID = s.EstateID \
    WHERE s.EstateID IS NOT NULL AND m.RegionID = ?1";

async fn sqlite_settings_text(pool: &sqlx::SqlitePool, region: Uuid) -> Result<(), EstateError> {
    let row: Option<(i64, i64)> = sqlx::query_as(SQLITE_TEXT_LENGTHS)
        .bind(uuid_text(region))
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    if let Some((settings, ban_time)) = row {
        let longest = settings.max(ban_time);
        if longest > TEXT_BYTES {
            return Err(text_limit(longest as u64));
        }
    }
    Ok(())
}

async fn sqlite_column_bytes(
    pool: &sqlx::SqlitePool,
    table: &'static str,
    column: &'static str,
    estate_id: i64,
) -> Result<(), EstateError> {
    let sql = format!(
        "SELECT coalesce(max(length(CAST({column} AS BLOB))),0) FROM {table} WHERE EstateID = ?1"
    );
    let (longest,): (i64,) = sqlx::query_as(&sql)
        .bind(estate_id)
        .fetch_one(pool)
        .await
        .map_err(db)?;
    if longest > TEXT_BYTES {
        return Err(text_limit(longest as u64));
    }
    Ok(())
}

fn sqlite_cells(row: &sqlx::sqlite::SqliteRow) -> Result<([String; 28], f64, f64), EstateError> {
    let mut cells = std::array::from_fn(|_| String::new());
    for (index, cell) in cells.iter_mut().enumerate() {
        if index == 6 || index == 12 {
            continue;
        }
        let value: Option<String> = row
            .try_get(index)
            .map_err(|_| bad(SETTINGS, COLUMNS[index]))?;
        *cell = value.unwrap_or_default();
    }
    let billable: f64 = row.try_get(6).map_err(|_| bad(SETTINGS, COLUMNS[6]))?;
    let sun: f64 = row.try_get(12).map_err(|_| bad(SETTINGS, COLUMNS[12]))?;
    Ok((cells, billable, sun))
}

async fn read_sqlite_ids(
    pool: &sqlx::SqlitePool,
    table: &'static str,
    column: &'static str,
    estate_id: i32,
) -> Result<Vec<Uuid>, EstateError> {
    let id = i64::from(estate_id);
    sqlite_column_bytes(pool, table, column, id).await?;
    let sql = format!(
        "SELECT CAST({column} AS TEXT) AS id FROM {table} WHERE EstateID = ?1 LIMIT {LIST_FETCH}"
    );
    let rows: Vec<(Option<String>,)> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_all(pool)
        .await
        .map_err(db)?;
    if rows.len() > LIST_ROWS {
        return Err(list_limit(rows.len() as u64));
    }
    rows.into_iter()
        .map(|(text,)| parse_uuid(text.as_deref().unwrap_or_default(), table, column))
        .collect()
}

async fn read_sqlite_bans(
    pool: &sqlx::SqlitePool,
    estate_id: i32,
) -> Result<Vec<EstateBan>, EstateError> {
    let id = i64::from(estate_id);
    sqlite_column_bytes(pool, "estateban", "bannedUUID", id).await?;
    sqlite_column_bytes(pool, "estateban", "banningUUID", id).await?;
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT CAST(bannedUUID AS TEXT), CAST(banningUUID AS TEXT), CAST(banTime AS TEXT) \
         FROM estateban WHERE EstateID = ?1 LIMIT {LIST_FETCH}"
    ))
    .bind(id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    if rows.len() > LIST_ROWS {
        return Err(list_limit(rows.len() as u64));
    }
    rows.into_iter()
        .map(|(banned, banner, time)| {
            Ok(EstateBan {
                banned: parse_uuid(
                    banned.as_deref().unwrap_or_default(),
                    "estateban",
                    "bannedUUID",
                )?,
                banner: parse_uuid(
                    banner.as_deref().unwrap_or_default(),
                    "estateban",
                    "banningUUID",
                )?,
                time: parse_i32(time.as_deref().unwrap_or_default(), "estateban", "banTime")?,
            })
        })
        .collect()
}

const MYSQL_SELECT: &str = "SELECT \
    CAST(s.EstateID AS CHAR), CAST(s.EstateName AS CHAR), \
    CAST(s.AllowLandmark AS CHAR), CAST(s.AllowParcelChanges AS CHAR), \
    CAST(s.AllowSetHome AS CHAR), CAST(s.ParentEstateID AS CHAR), \
    CAST(s.BillableFactor AS CHAR), CAST(s.PricePerMeter AS CHAR), \
    CAST(s.RedirectGridX AS CHAR), CAST(s.RedirectGridY AS CHAR), \
    CAST(s.UseGlobalTime AS CHAR), CAST(s.FixedSun AS CHAR), \
    CAST(s.SunPosition AS CHAR), CAST(s.AllowVoice AS CHAR), \
    CAST(s.AllowDirectTeleport AS CHAR), CAST(s.DenyAnonymous AS CHAR), \
    CAST(s.DenyIdentified AS CHAR), CAST(s.DenyTransacted AS CHAR), \
    CAST(s.AbuseEmailToEstateOwner AS CHAR), CAST(s.BlockDwell AS CHAR), \
    CAST(s.EstateSkipScripts AS CHAR), CAST(s.ResetHomeOnTeleport AS CHAR), \
    CAST(s.TaxFree AS CHAR), CAST(s.PublicAccess AS CHAR), \
    CAST(s.AbuseEmail AS CHAR), CAST(s.EstateOwner AS CHAR), \
    CAST(s.DenyMinors AS CHAR), CAST(s.AllowEnviromentOverride AS CHAR) \
    FROM estate_map AS m \
    LEFT JOIN estate_settings AS s ON m.EstateID = s.EstateID \
    WHERE s.EstateID IS NOT NULL AND m.RegionID = ?";

async fn load_mysql(
    pool: &sqlx::MySqlPool,
    region: Uuid,
) -> Result<Option<StoredEstate>, EstateError> {
    let row = sqlx::query(MYSQL_SELECT)
        .bind(uuid_text(region))
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let cells = mysql_cells(&row)?;
    let id = parse_i32(&cells[0], SETTINGS, COLUMNS[0])?;
    finish(
        cells,
        EstateLists {
            regions: read_mysql_ids(pool, "estate_map", "RegionID", id).await?,
            managers: read_mysql_ids(pool, "estate_managers", "uuid", id).await?,
            users: read_mysql_ids(pool, "estate_users", "uuid", id).await?,
            groups: read_mysql_ids(pool, "estate_groups", "uuid", id).await?,
            allowed: read_mysql_ids(pool, "estate_allowed_experiences", "uuid", id).await?,
            keys: read_mysql_ids(pool, "estate_key_experiences", "uuid", id).await?,
            blocked: read_mysql_ids(pool, "estate_blocked_experiences", "uuid", id).await?,
            bans: read_mysql_bans(pool, id).await?,
        },
        None,
    )
    .map(Some)
}

fn mysql_cells(row: &sqlx::mysql::MySqlRow) -> Result<[String; 28], EstateError> {
    text_cells(|index| row.try_get(index))
}

async fn read_mysql_ids(
    pool: &sqlx::MySqlPool,
    table: &'static str,
    column: &'static str,
    estate_id: i32,
) -> Result<Vec<Uuid>, EstateError> {
    let sql = format!(
        "SELECT CAST({column} AS CHAR) AS id FROM {table} WHERE EstateID = ? LIMIT {LIST_FETCH}"
    );
    let rows: Vec<(Option<String>,)> = sqlx::query_as(&sql)
        .bind(estate_id)
        .fetch_all(pool)
        .await
        .map_err(db)?;
    bounded_ids(rows, table, column)
}

async fn read_mysql_bans(
    pool: &sqlx::MySqlPool,
    estate_id: i32,
) -> Result<Vec<EstateBan>, EstateError> {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT CAST(bannedUUID AS CHAR), CAST(banningUUID AS CHAR), CAST(banTime AS CHAR) \
         FROM estateban WHERE EstateID = ? LIMIT {LIST_FETCH}"
    ))
    .bind(estate_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    bounded_bans(rows)
}

const POSTGRES_SELECT: &str = "SELECT \
    s.\"EstateID\"::text, s.\"EstateName\"::text, \
    s.\"AllowLandmark\"::text, s.\"AllowParcelChanges\"::text, \
    s.\"AllowSetHome\"::text, s.\"ParentEstateID\"::text, \
    s.\"BillableFactor\"::text, s.\"PricePerMeter\"::text, \
    s.\"RedirectGridX\"::text, s.\"RedirectGridY\"::text, \
    s.\"UseGlobalTime\"::text, s.\"FixedSun\"::text, \
    s.\"SunPosition\"::text, s.\"AllowVoice\"::text, \
    s.\"AllowDirectTeleport\"::text, s.\"DenyAnonymous\"::text, \
    s.\"DenyIdentified\"::text, s.\"DenyTransacted\"::text, \
    s.\"AbuseEmailToEstateOwner\"::text, s.\"BlockDwell\"::text, \
    s.\"EstateSkipScripts\"::text, s.\"ResetHomeOnTeleport\"::text, \
    s.\"TaxFree\"::text, s.\"PublicAccess\"::text, \
    s.\"AbuseEmail\"::text, s.\"EstateOwner\"::text, \
    s.\"DenyMinors\"::text, s.\"AllowEnviromentOverride\"::text \
    FROM estate_map AS m \
    LEFT JOIN estate_settings AS s ON m.\"EstateID\" = s.\"EstateID\" \
    WHERE s.\"EstateID\" IS NOT NULL AND m.\"RegionID\" = $1";

async fn load_postgres(
    pool: &sqlx::PgPool,
    region: Uuid,
) -> Result<Option<StoredEstate>, EstateError> {
    let row = sqlx::query(POSTGRES_SELECT)
        .bind(region)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let cells = postgres_cells(&row)?;
    let id = parse_i32(&cells[0], SETTINGS, COLUMNS[0])?;
    finish(
        cells,
        EstateLists {
            regions: read_postgres_ids(pool, "estate_map", "RegionID", id).await?,
            managers: read_postgres_ids(pool, "estate_managers", "uuid", id).await?,
            users: read_postgres_ids(pool, "estate_users", "uuid", id).await?,
            groups: read_postgres_ids(pool, "estate_groups", "uuid", id).await?,
            allowed: read_postgres_ids(pool, "estate_allowed_experiences", "uuid", id).await?,
            keys: read_postgres_ids(pool, "estate_key_experiences", "uuid", id).await?,
            blocked: read_postgres_ids(pool, "estate_blocked_experiences", "uuid", id).await?,
            bans: read_postgres_bans(pool, id).await?,
        },
        None,
    )
    .map(Some)
}

fn postgres_cells(row: &sqlx::postgres::PgRow) -> Result<[String; 28], EstateError> {
    text_cells(|index| row.try_get(index))
}

async fn read_postgres_ids(
    pool: &sqlx::PgPool,
    table: &'static str,
    column: &'static str,
    estate_id: i32,
) -> Result<Vec<Uuid>, EstateError> {
    let sql = format!(
        "SELECT \"{column}\"::text AS id FROM {table} WHERE \"EstateID\" = $1 LIMIT {LIST_FETCH}"
    );
    let rows: Vec<(Option<String>,)> = sqlx::query_as(&sql)
        .bind(estate_id)
        .fetch_all(pool)
        .await
        .map_err(db)?;
    bounded_ids(rows, table, column)
}

async fn read_postgres_bans(
    pool: &sqlx::PgPool,
    estate_id: i32,
) -> Result<Vec<EstateBan>, EstateError> {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT \"bannedUUID\"::text, \"banningUUID\"::text, \"banTime\"::text \
         FROM estateban WHERE \"EstateID\" = $1 LIMIT {LIST_FETCH}"
    ))
    .bind(estate_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    bounded_bans(rows)
}

fn text_cells(
    get: impl Fn(usize) -> Result<Option<String>, sqlx::Error>,
) -> Result<[String; 28], EstateError> {
    let mut cells = std::array::from_fn(|_| String::new());
    for (index, cell) in cells.iter_mut().enumerate() {
        let value = get(index).map_err(|_| bad(SETTINGS, COLUMNS[index]))?;
        *cell = value.unwrap_or_default();
    }
    Ok(cells)
}

fn bounded_ids(
    rows: Vec<(Option<String>,)>,
    table: &'static str,
    column: &'static str,
) -> Result<Vec<Uuid>, EstateError> {
    if rows.len() > LIST_ROWS {
        return Err(list_limit(rows.len() as u64));
    }
    rows.into_iter()
        .map(|(text,)| parse_uuid(text.as_deref().unwrap_or_default(), table, column))
        .collect()
}

fn bounded_bans(
    rows: Vec<(Option<String>, Option<String>, Option<String>)>,
) -> Result<Vec<EstateBan>, EstateError> {
    if rows.len() > LIST_ROWS {
        return Err(list_limit(rows.len() as u64));
    }
    rows.into_iter()
        .map(|(banned, banner, time)| {
            Ok(EstateBan {
                banned: parse_uuid(
                    banned.as_deref().unwrap_or_default(),
                    "estateban",
                    "bannedUUID",
                )?,
                banner: parse_uuid(
                    banner.as_deref().unwrap_or_default(),
                    "estateban",
                    "banningUUID",
                )?,
                time: parse_i32(time.as_deref().unwrap_or_default(), "estateban", "banTime")?,
            })
        })
        .collect()
}

struct EstateLists {
    regions: Vec<Uuid>,
    managers: Vec<Uuid>,
    users: Vec<Uuid>,
    groups: Vec<Uuid>,
    allowed: Vec<Uuid>,
    keys: Vec<Uuid>,
    blocked: Vec<Uuid>,
    bans: Vec<EstateBan>,
}

fn finish(
    cells: [String; 28],
    lists: EstateLists,
    reals: Option<(f64, f64)>,
) -> Result<StoredEstate, EstateError> {
    let (billable, sun) = match reals {
        Some((billable, sun)) => (f32_factor(billable)?, finite_sun(sun)?),
        None => (
            f32_factor(parse_f64(&cells[6], SETTINGS, COLUMNS[6])?)?,
            finite_sun(parse_f64(&cells[12], SETTINGS, COLUMNS[12])?)?,
        ),
    };
    let column = |index: usize| COLUMNS[index];
    Ok(StoredEstate {
        estate_id: parse_u32(&cells[0], SETTINGS, column(0))?,
        regions: lists.regions,
        name: cells[1].clone(),
        allow_landmark: flag(&cells[2], SETTINGS, column(2))?,
        allow_parcel_changes: flag(&cells[3], SETTINGS, column(3))?,
        allow_set_home: flag(&cells[4], SETTINGS, column(4))?,
        parent_estate_id: parse_u32(&cells[5], SETTINGS, column(5))?,
        billable_factor: billable,
        price_per_meter: parse_i32(&cells[7], SETTINGS, column(7))?,
        redirect_grid_x: parse_i32(&cells[8], SETTINGS, column(8))?,
        redirect_grid_y: parse_i32(&cells[9], SETTINGS, column(9))?,
        use_global_time: flag(&cells[10], SETTINGS, column(10))?,
        fixed_sun: flag(&cells[11], SETTINGS, column(11))?,
        sun_position: sun,
        allow_voice: flag(&cells[13], SETTINGS, column(13))?,
        allow_direct_teleport: flag(&cells[14], SETTINGS, column(14))?,
        deny_anonymous: flag(&cells[15], SETTINGS, column(15))?,
        deny_identified: flag(&cells[16], SETTINGS, column(16))?,
        deny_transacted: flag(&cells[17], SETTINGS, column(17))?,
        abuse_email_to_estate_owner: flag(&cells[18], SETTINGS, column(18))?,
        block_dwell: flag(&cells[19], SETTINGS, column(19))?,
        estate_skip_scripts: flag(&cells[20], SETTINGS, column(20))?,
        reset_home_on_teleport: flag(&cells[21], SETTINGS, column(21))?,
        tax_free: flag(&cells[22], SETTINGS, column(22))?,
        public_access: flag(&cells[23], SETTINGS, column(23))?,
        abuse_email: cells[24].clone(),
        owner: parse_uuid(&cells[25], SETTINGS, column(25))?,
        deny_minors: flag(&cells[26], SETTINGS, column(26))?,
        allow_environment_override: flag(&cells[27], SETTINGS, column(27))?,
        managers: lists.managers,
        users: lists.users,
        groups: lists.groups,
        allowed_experiences: lists.allowed,
        key_experiences: lists.keys,
        blocked_experiences: lists.blocked,
        bans: lists.bans,
    })
}

fn f32_factor(value: f64) -> Result<f32, EstateError> {
    let factor = value as f32;
    if factor.is_finite() {
        Ok(factor)
    } else {
        Err(bad(SETTINGS, "BillableFactor"))
    }
}

fn finite_sun(value: f64) -> Result<f64, EstateError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(bad(SETTINGS, "SunPosition"))
    }
}

fn flag(text: &str, table: &'static str, column: &'static str) -> Result<bool, EstateError> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "t" | "true" => Ok(true),
        "0" | "f" | "false" => Ok(false),
        _ => Err(bad(table, column)),
    }
}

fn parse_u32(text: &str, table: &'static str, column: &'static str) -> Result<u32, EstateError> {
    text.trim().parse().map_err(|_| bad(table, column))
}

fn parse_i32(text: &str, table: &'static str, column: &'static str) -> Result<i32, EstateError> {
    text.trim().parse().map_err(|_| bad(table, column))
}

fn parse_f64(text: &str, table: &'static str, column: &'static str) -> Result<f64, EstateError> {
    let value: f64 = text.trim().parse().map_err(|_| bad(table, column))?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(bad(table, column))
    }
}

fn parse_uuid(text: &str, table: &'static str, column: &'static str) -> Result<Uuid, EstateError> {
    text.trim().parse().map_err(|_| bad(table, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &[&str] = &[
        "CREATE TABLE migrations (name TEXT, version INTEGER)",
        "INSERT INTO migrations (name, version) VALUES ('migrations', 1)",
        "INSERT INTO migrations (name, version) VALUES ('EstateStore', 13)",
        "CREATE TABLE estate_map (RegionID TEXT, EstateID INTEGER)",
        "CREATE UNIQUE INDEX estate_map_region_id ON estate_map(RegionID)",
        "CREATE TABLE estate_settings (
            EstateID INTEGER PRIMARY KEY,
            EstateName TEXT,
            AllowLandmark INTEGER,
            AllowParcelChanges INTEGER,
            AllowSetHome INTEGER,
            ParentEstateID INTEGER,
            BillableFactor REAL,
            PricePerMeter INTEGER,
            RedirectGridX INTEGER,
            RedirectGridY INTEGER,
            UseGlobalTime INTEGER,
            FixedSun INTEGER,
            SunPosition REAL,
            AllowVoice INTEGER,
            AllowDirectTeleport INTEGER,
            DenyAnonymous INTEGER,
            DenyIdentified INTEGER,
            DenyTransacted INTEGER,
            AbuseEmailToEstateOwner INTEGER,
            BlockDwell INTEGER,
            EstateSkipScripts INTEGER,
            ResetHomeOnTeleport INTEGER,
            TaxFree INTEGER,
            PublicAccess INTEGER,
            AbuseEmail TEXT,
            EstateOwner TEXT,
            DenyMinors INTEGER,
            AllowEnviromentOverride INTEGER
        )",
        "CREATE TABLE estate_managers (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_users (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_groups (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_allowed_experiences (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_key_experiences (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_blocked_experiences (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estateban (
            EstateID INTEGER,
            bannedUUID TEXT,
            bannedIp TEXT,
            bannedIpHostMask TEXT,
            bannedNameMask TEXT,
            banningUUID TEXT,
            banTime INTEGER
        )",
    ];

    fn sample(region: Uuid) -> StoredEstate {
        StoredEstate {
            estate_id: 120,
            regions: vec![region],
            name: " North Estate ".to_owned(),
            owner: Uuid::from_u128(1),
            abuse_email: " abuse@example.com ".to_owned(),
            parent_estate_id: 7,
            price_per_meter: 3,
            redirect_grid_x: 4,
            redirect_grid_y: 5,
            billable_factor: 1.5,
            sun_position: 1.0 / 3.0,
            allow_landmark: false,
            allow_parcel_changes: false,
            allow_set_home: false,
            use_global_time: true,
            fixed_sun: true,
            allow_voice: false,
            allow_direct_teleport: false,
            deny_anonymous: false,
            deny_identified: true,
            deny_transacted: true,
            abuse_email_to_estate_owner: true,
            block_dwell: true,
            estate_skip_scripts: true,
            reset_home_on_teleport: true,
            tax_free: true,
            public_access: false,
            deny_minors: true,
            allow_environment_override: true,
            managers: vec![Uuid::from_u128(0x11), Uuid::from_u128(0x10)],
            users: vec![Uuid::from_u128(0x21), Uuid::from_u128(0x20)],
            groups: vec![Uuid::from_u128(0x31), Uuid::from_u128(0x30)],
            allowed_experiences: vec![Uuid::from_u128(0x40)],
            key_experiences: vec![Uuid::from_u128(0x50)],
            blocked_experiences: vec![Uuid::from_u128(0x60)],
            bans: vec![
                EstateBan {
                    banned: Uuid::from_u128(0x72),
                    banner: Uuid::from_u128(0x73),
                    time: 1_700_000_001,
                },
                EstateBan {
                    banned: Uuid::from_u128(0x70),
                    banner: Uuid::from_u128(0x71),
                    time: 1_700_000_000,
                },
            ],
        }
    }

    fn flipped(estate: &StoredEstate) -> StoredEstate {
        StoredEstate {
            estate_id: estate.estate_id,
            regions: estate.regions.clone(),
            name: " Decoy Estate ".to_owned(),
            owner: Uuid::from_u128(2),
            abuse_email: " decoy@example.com ".to_owned(),
            parent_estate_id: estate.parent_estate_id + 1,
            price_per_meter: estate.price_per_meter + 1,
            redirect_grid_x: estate.redirect_grid_x + 1,
            redirect_grid_y: estate.redirect_grid_y + 1,
            billable_factor: estate.billable_factor + 1.0,
            sun_position: estate.sun_position + 1.0,
            allow_landmark: !estate.allow_landmark,
            allow_parcel_changes: !estate.allow_parcel_changes,
            allow_set_home: !estate.allow_set_home,
            use_global_time: !estate.use_global_time,
            fixed_sun: !estate.fixed_sun,
            allow_voice: !estate.allow_voice,
            allow_direct_teleport: !estate.allow_direct_teleport,
            deny_anonymous: !estate.deny_anonymous,
            deny_identified: !estate.deny_identified,
            deny_transacted: !estate.deny_transacted,
            abuse_email_to_estate_owner: !estate.abuse_email_to_estate_owner,
            block_dwell: !estate.block_dwell,
            estate_skip_scripts: !estate.estate_skip_scripts,
            reset_home_on_teleport: !estate.reset_home_on_teleport,
            tax_free: !estate.tax_free,
            public_access: !estate.public_access,
            deny_minors: !estate.deny_minors,
            allow_environment_override: !estate.allow_environment_override,
            managers: vec![Uuid::from_u128(0xa1)],
            users: vec![Uuid::from_u128(0xa2)],
            groups: vec![Uuid::from_u128(0xa3)],
            allowed_experiences: vec![Uuid::from_u128(0xa4)],
            key_experiences: vec![Uuid::from_u128(0xa5)],
            blocked_experiences: vec![Uuid::from_u128(0xa6)],
            bans: vec![EstateBan {
                banned: Uuid::from_u128(0xa7),
                banner: Uuid::from_u128(0xa8),
                time: 42,
            }],
        }
    }

    async fn count(sqlite: &sqlx::SqlitePool, sql: &str) -> i64 {
        let (count,): (i64,) = sqlx::query_as(sql).fetch_one(sqlite).await.unwrap();
        count
    }

    async fn open_pool(path: &std::path::Path) -> Pool {
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let raw = sqlx::SqlitePool::connect(&url).await.unwrap();
        for statement in SCHEMA {
            sqlx::query(statement).execute(&raw).await.unwrap();
        }
        ferroan_db::close_sqlx_pool(&raw).await;
        Pool::open(
            ferroan_db::Backend::Sqlite,
            &format!("Data Source={};Version=3", path.display()),
            &["EstateStore"],
        )
        .await
        .unwrap()
    }

    #[test]
    fn sqlite_billable_is_the_double_nearest_to_the_shortest_text() {
        let stored = sqlite_billable(1.1f32);
        assert_eq!(stored.to_bits(), 0x3ff1_9999_9999_999a);
        assert_ne!(stored.to_bits(), f64::from(1.1f32).to_bits());
    }

    #[tokio::test]
    async fn a_missing_settings_row_is_reported_and_a_full_write_restores_every_field() {
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-write");
        let path = dir.path().join("estate.db");
        let pool = open_pool(&path).await;
        let region = Uuid::from_u128(0x0e57_a7e1_0000_4000_8000_0000_0000_0001);
        let sqlite = pool.sqlite().unwrap();
        let estate = sample(region);
        let missing = write_estate(&pool, &estate).await.unwrap_err();
        assert!(matches!(missing, EstateError::Missing));
        assert_eq!(
            count(sqlite, "SELECT COUNT(*) FROM estate_settings").await,
            0
        );
        assert_eq!(
            count(sqlite, "SELECT COUNT(*) FROM estate_managers").await,
            estate.managers.len() as i64
        );
        assert_eq!(
            count(sqlite, "SELECT COUNT(*) FROM estateban").await,
            estate.bans.len() as i64
        );
        sqlx::query("INSERT INTO estate_settings (EstateID) VALUES (120)")
            .execute(sqlite)
            .await
            .unwrap();
        link_region(&pool, region, estate.estate_id).await.unwrap();
        let decoy = flipped(&estate);
        write_estate(&pool, &decoy).await.unwrap();
        let loaded = load_estate(&pool, region).await.unwrap().unwrap();
        assert_eq!(loaded, decoy);
        assert_eq!(loaded.managers, decoy.managers);
        write_estate(&pool, &estate).await.unwrap();
        let restored = load_estate(&pool, region).await.unwrap().unwrap();
        assert_eq!(restored, estate);
        assert_eq!(restored.name, " North Estate ");
        assert_eq!(restored.abuse_email, " abuse@example.com ");
        assert_eq!(restored.billable_factor, 1.5f32);
        assert_eq!(restored.sun_position, 1.0 / 3.0);
        assert!(restored.tax_free);
        assert_eq!(restored.managers, estate.managers);
        assert_eq!(restored.bans, estate.bans);
        sqlx::query("UPDATE estate_map SET EstateID = 7 WHERE RegionID = ?1")
            .bind(uuid_text(region))
            .execute(sqlite)
            .await
            .unwrap();
        write_estate(&pool, &estate).await.unwrap();
        let (mapped,): (i64,) =
            sqlx::query_as("SELECT EstateID FROM estate_map WHERE RegionID = ?1")
                .bind(uuid_text(region))
                .fetch_one(sqlite)
                .await
                .unwrap();
        assert_eq!(mapped, 7);
        link_region(&pool, region, estate.estate_id).await.unwrap();
        let linked = load_estate(&pool, region).await.unwrap().unwrap();
        assert_eq!(linked.regions, vec![region]);
        assert_eq!(linked.estate_id, 120);
        drop(pool);
        let connection = format!("Data Source={};Version=3", path.display());
        let access = crate::estate::open_estate(&connection, region)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(access.owner, Some(estate.owner));
        assert!(access.tax_free);
        assert!(access.allow_environment_override);
        assert_eq!(access.managers.len(), 2);
    }

    /// The entry point startup calls: `open_stored_estate_on` opens its own
    /// pool from the connection string instead of taking one the caller holds,
    /// and its row is what `RegionInfoModel::new` reads. The narrower
    /// `open_estate` above is the same shape, but this is the read the
    /// `RegionInfo` packet's estate fields come from, and it had no test that
    /// touched a real store.
    #[tokio::test]
    async fn open_stored_estate_on_reads_the_seeded_row_through_its_own_pool() {
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-open-on");
        let path = dir.path().join("estate.db");
        let region = Uuid::from_u128(0x0e57_a7e3_0000_4000_8000_0000_0000_0001);
        let estate = sample(region);
        {
            let pool = open_pool(&path).await;
            let sqlite = pool.sqlite().unwrap();
            sqlx::query("INSERT INTO estate_settings (EstateID) VALUES (?)")
                .bind(i64::from(estate.estate_id))
                .execute(sqlite)
                .await
                .unwrap();
            write_estate(&pool, &estate).await.unwrap();
            link_region(&pool, region, estate.estate_id).await.unwrap();
            pool.close().await;
        }
        let connection = format!("Data Source={};Version=3", path.display());
        let loaded = crate::estate::open_stored_estate_on(
            &connection,
            crate::objects::ObjectStoreKind::Sqlite,
            region,
        )
        .await
        .unwrap()
        .expect("the seeded row");
        assert_eq!(loaded, estate);
        // The three lists are the ones a short read would silently drop.
        assert_eq!(loaded.managers, estate.managers);
        assert_eq!(loaded.bans, estate.bans);
        assert_eq!(loaded.regions, vec![region]);

        // A region with no `estate_map` row is `None`, not an error.
        let unmapped = Uuid::from_u128(0x0e57_a7e3_0000_4000_8000_0000_0000_0002);
        let none = crate::estate::open_stored_estate_on(
            &connection,
            crate::objects::ObjectStoreKind::Sqlite,
            unmapped,
        )
        .await
        .unwrap();
        assert!(none.is_none());

        // A missing SQLite file is `None`, decided before any pool is opened.
        let absent = dir.path().join("absent.db");
        let missing = crate::estate::open_stored_estate_on(
            &format!("Data Source={};Version=3", absent.display()),
            crate::objects::ObjectStoreKind::Sqlite,
            region,
        )
        .await
        .unwrap();
        assert!(missing.is_none());
    }

    #[tokio::test]
    async fn an_unset_or_oversized_estate_id_is_refused() {
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-zero");
        let path = dir.path().join("estate.db");
        let pool = open_pool(&path).await;
        let mut estate = sample(Uuid::from_u128(1));
        estate.estate_id = 0;
        let error = write_estate(&pool, &estate).await.unwrap_err();
        assert!(matches!(error, EstateError::Refused));
        estate.estate_id = (i32::MAX as u32) + 1;
        let error = write_estate(&pool, &estate).await.unwrap_err();
        assert!(matches!(error, EstateError::Refused));
        estate.estate_id = 120;
        estate.parent_estate_id = (i32::MAX as u32) + 1;
        let error = write_estate(&pool, &estate).await.unwrap_err();
        assert!(matches!(error, EstateError::Refused));
        drop(pool);
    }

    #[tokio::test]
    // The counter lock is a test-only serializer, as in `settings.rs`: each
    // `#[tokio::test]` runs on its own current-thread runtime and no other task
    // on that thread asks for this lock, so holding the guard across the awaits
    // cannot deadlock. This test raises `estate.text-bytes` and
    // `estate.list-rows` many times, so without the lock it would also break
    // the exact deltas in `a_refused_estate_row_reports_its_limit_id_on_load`.
    #[allow(clippy::await_holding_lock)]
    async fn an_oversized_list_or_text_cell_is_refused_on_write_and_on_load() {
        // Serializes the two tests that raise the estate bound ids.
        let _limits = crate::parcels::limits_lock();
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-limit");
        let path = dir.path().join("estate.db");
        let pool = open_pool(&path).await;
        let region = Uuid::from_u128(0x0e57_a7e1_0000_4000_8000_0000_0000_0002);
        let sqlite = pool.sqlite().unwrap();
        let mut estate = sample(region);
        estate.managers = (0..=LIST_ROWS)
            .map(|index| Uuid::from_u128(index as u128))
            .collect();
        let error = write_estate(&pool, &estate).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_LIST_ROWS)
        ));
        assert_eq!(
            count(sqlite, "SELECT COUNT(*) FROM estate_managers").await,
            0
        );
        estate.managers.clear();
        estate.name = "n".repeat(TEXT_BYTES as usize + 1);
        let error = write_estate(&pool, &estate).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_TEXT_BYTES)
        ));
        assert!(!error.to_string().contains(&estate.name));
        sqlx::query("INSERT INTO estate_settings (EstateID, EstateName) VALUES (120, ?1)")
            .bind("ok")
            .execute(sqlite)
            .await
            .unwrap();
        link_region(&pool, region, 120).await.unwrap();
        let blob = "a".repeat(TEXT_BYTES as usize + 1);
        sqlx::query("UPDATE estate_settings SET EstateName = ?1 WHERE EstateID = 120")
            .bind(&blob)
            .execute(sqlite)
            .await
            .unwrap();
        let error = load_estate(&pool, region).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_TEXT_BYTES)
        ));
        assert!(!error.to_string().contains(&blob));
        sqlx::query("UPDATE estate_settings SET EstateName = 'ok' WHERE EstateID = 120")
            .execute(sqlite)
            .await
            .unwrap();
        for index in 0..=LIST_ROWS {
            sqlx::query("INSERT INTO estate_users (EstateID, uuid) VALUES (120, ?1)")
                .bind(uuid_text(Uuid::from_u128(index as u128)))
                .execute(sqlite)
                .await
                .unwrap();
        }
        let error = load_estate(&pool, region).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_LIST_ROWS)
        ));
        sqlx::query("DELETE FROM estate_users")
            .execute(sqlite)
            .await
            .unwrap();
        let estate = sample(region);
        write_estate(&pool, &estate).await.unwrap();
        // A digit string becomes a short REAL under INTEGER affinity. Letters stay TEXT.
        let long = "b".repeat(TEXT_BYTES as usize + 1);
        sqlx::query("UPDATE estate_settings SET PricePerMeter = ?1 WHERE EstateID = 120")
            .bind(&long)
            .execute(sqlite)
            .await
            .unwrap();
        let error = load_estate(&pool, region).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_TEXT_BYTES)
        ));
        assert!(!error.to_string().contains(&long));
        sqlx::query("UPDATE estate_settings SET PricePerMeter = 3 WHERE EstateID = 120")
            .execute(sqlite)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO estateban (EstateID, bannedUUID, bannedIp, bannedIpHostMask, \
             bannedNameMask, banningUUID, banTime) \
             VALUES (120, '00000000-0000-0000-0000-000000000001', '', '', '', \
             '00000000-0000-0000-0000-000000000002', ?1)",
        )
        .bind(&long)
        .execute(sqlite)
        .await
        .unwrap();
        let error = load_estate(&pool, region).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_TEXT_BYTES)
        ));
        assert!(!error.to_string().contains(&long));
        sqlx::query("DELETE FROM estateban")
            .execute(sqlite)
            .await
            .unwrap();
        let bad_cell = "not-a-number";
        sqlx::query("UPDATE estate_settings SET PricePerMeter = ?1 WHERE EstateID = 120")
            .bind(bad_cell)
            .execute(sqlite)
            .await
            .unwrap();
        let error = load_estate(&pool, region).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::BadCell {
                table: "estate_settings",
                column: "PricePerMeter",
            }
        ));
        assert!(!error.to_string().contains(bad_cell));
        drop(pool);
    }

    /// A bound the estate row crosses reports its own limit id, which is the
    /// half of [`EstateError::Limit`] the variant does not carry.
    ///
    /// Region start treats a refused row as "no row": the model keeps the C#
    /// fresh `EstateSettings` defaults, the region starts rather than refusing,
    /// and `crates/ferroan-region/src/main.rs` deliberately does not report the
    /// same id a second time at that call site. So this counter is the only
    /// readout that separates "the store has no row" from "a bound refused the
    /// row", and the test the variant alone is checked in proves neither.
    ///
    /// The counter is process-global and cargo runs one binary's tests in
    /// parallel, so the lock is held for the whole test and each assertion is
    /// an equality: one refusal is due for the oversize cell and one for the
    /// oversize list, and a second raiser of either id elsewhere in the binary
    /// fails these loudly instead of satisfying a `>`.
    #[tokio::test]
    // The counter lock is a test-only serializer, as in `settings.rs`: each
    // `#[tokio::test]` runs on its own current-thread runtime and no other task
    // on that thread asks for this lock, so holding the guard across the awaits
    // cannot deadlock. The other test in this module that raises both estate ids
    // takes the same lock, so the two equalities below are exact.
    #[allow(clippy::await_holding_lock)]
    async fn a_refused_estate_row_reports_its_limit_id_on_load() {
        let _limits = crate::parcels::limits_lock();
        let dir = ferroan_testkit::TempDir::new("ferroan-estate-limit-id");
        let path = dir.path().join("estate.db");
        let pool = open_pool(&path).await;
        let region = Uuid::from_u128(0x0e57_a7e1_0000_4000_8000_0000_0000_0003);
        let sqlite = pool.sqlite().unwrap();
        let estate = sample(region);
        let estate_id = i64::from(estate.estate_id);
        // SQLite only updates a settings row and answers `Missing` when there
        // is none, so the row is planted as the test above plants it.
        sqlx::query("INSERT INTO estate_settings (EstateID, EstateName) VALUES (?1, ?2)")
            .bind(estate_id)
            .bind(estate.name.as_str())
            .execute(sqlite)
            .await
            .unwrap();
        // `write_estate` does not write `estate_map` either, and `load_estate`
        // looks the region up there, so the link is what makes the read reach
        // the row at all.
        link_region(&pool, region, estate.estate_id).await.unwrap();

        // The text cell, past `estate.text-bytes`. `sqlite_settings_text`
        // measures the longest cell of the settings row and the ban time, so
        // this is the one raise and the load stops there.
        let text_before = crate::parcels::limit_hits(ferroan_diag::ESTATE_TEXT_BYTES, "refuse");
        sqlx::query("UPDATE estate_settings SET EstateName = ?1 WHERE EstateID = ?2")
            .bind("a".repeat(TEXT_BYTES as usize + 1))
            .bind(estate_id)
            .execute(sqlite)
            .await
            .unwrap();
        let error = load_estate(&pool, region).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_TEXT_BYTES)
        ));
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::ESTATE_TEXT_BYTES, "refuse"),
            text_before + 1,
            "the oversize cell reports estate.text-bytes exactly once"
        );

        sqlx::query("UPDATE estate_settings SET EstateName = ?1 WHERE EstateID = ?2")
            .bind(estate.name.as_str())
            .bind(estate_id)
            .execute(sqlite)
            .await
            .unwrap();

        // The list, past `estate.list-rows`. `sqlite_column_bytes` measures the
        // longest cell and not the total, so 4097 short UUIDs stay under the
        // text bound and the row count is what refuses.
        let list_before = crate::parcels::limit_hits(ferroan_diag::ESTATE_LIST_ROWS, "refuse");
        for index in 0..=LIST_ROWS {
            sqlx::query("INSERT INTO estate_users (EstateID, uuid) VALUES (?1, ?2)")
                .bind(estate_id)
                .bind(uuid_text(Uuid::from_u128(index as u128)))
                .execute(sqlite)
                .await
                .unwrap();
        }
        let error = load_estate(&pool, region).await.unwrap_err();
        assert!(matches!(
            error,
            EstateError::Limit(ferroan_diag::ESTATE_LIST_ROWS)
        ));
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::ESTATE_LIST_ROWS, "refuse"),
            list_before + 1,
            "the oversize list reports estate.list-rows exactly once"
        );
        drop(pool);
    }
}

/// Q587: a deterministic, bounded fuzz of the estate row decoders.
///
/// `load_estate` reaches these conversions only after its SQL bounds have run:
/// the 255-byte text preflight on every settings column and on `banTime`,
/// `LIMIT 4097` on each list, and the `LIST_ROWS` count check. What is left is
/// the conversion of each cell, and that is what this drives. A hand-edited or
/// corrupt `estate_settings` row holds arbitrary text in all 28 columns, and
/// none of it may panic: the store is opened at region start, so a panic here
/// takes the region down on a row the database is allowed to hold.
///
/// Inputs come from a fixed-seed generator and a literal table of the texts a
/// real row holds and the texts a corrupt one holds, so a failure names the
/// same cells in every profile. The iteration count is fixed and each input is
/// 28 short strings, so this runs in milliseconds. The SQL bounds themselves
/// are covered by the store tests above and by `cargo xtask estate cross`.
#[cfg(test)]
mod row_fuzz {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// Iterations of the seeded cell fuzz.
    const ITERATIONS: usize = 1_500;

    /// Longest generated cell text, in bytes.
    const MAX_CELL: usize = 96;

    /// The reals each row is read with: the SQLite path supplies both from the
    /// row, and the two non-finite cases are what a corrupt REAL column holds.
    const REALS: [Option<(f64, f64)>; 4] = [
        None,
        Some((1.5, 0.25)),
        Some((f64::NAN, 0.0)),
        Some((f64::INFINITY, f64::NEG_INFINITY)),
    ];

    /// Runs `body`, turning a panic into an `Err` so the caller can name the
    /// cells that caused it.
    fn run<T>(body: impl FnOnce() -> T) -> Result<T, ()> {
        catch_unwind(AssertUnwindSafe(body)).map_err(|_| ())
    }

    /// xorshift64* over a fixed seed. No dependency, no clock, no thread id.
    struct Rng(u64);

    impl Rng {
        const fn new(seed: u64) -> Self {
            Self(seed | 1)
        }

        fn next_u64(&mut self) -> u64 {
            let mut word = self.0;
            word ^= word >> 12;
            word ^= word << 25;
            word ^= word >> 27;
            self.0 = word;
            word.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: usize) -> usize {
            debug_assert!(n > 0);
            (self.next_u64() % n as u64) as usize
        }

        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[self.below(items.len())]
        }

        fn chance(&mut self, percent: u64) -> bool {
            self.next_u64() % 100 < percent
        }
    }

    /// Texts a real `estate_settings` row holds, and the texts a corrupt,
    /// hand-edited or wrong-column-typed one holds. The numeric ones cover both
    /// sides of every Rust integer boundary the columns are parsed into, the
    /// spellings a .NET `TryParse` accepts and the ones it does not, the three
    /// UUID forms, and the whitespace and non-ASCII characters `str::trim`
    /// removes but .NET does not.
    const CELL_FRAGMENTS: &[&str] = &[
        "",
        " ",
        "0",
        "1",
        "-1",
        "+7",
        " 7 ",
        "7 ",
        "\t7",
        "2147483647",
        "-2147483648",
        "2147483648",
        "4294967295",
        "4294967296",
        "99999999999999999999999",
        "1.5",
        "-0.0",
        "1e5",
        "1e400",
        "1e-400",
        "inf",
        "INF",
        "Infinity",
        "NaN",
        "nan",
        "true",
        "TRUE",
        "True",
        "false",
        "t",
        "f",
        "T",
        "F",
        "yes",
        "0x10",
        "1_000",
        "1,5",
        "12abc",
        "abc12",
        "00000000-0000-0000-0000-000000000000",
        "00000000000000000000000000000000",
        "{00000000-0000-0000-0000-000000000000}",
        "urn:uuid:00000000-0000-0000-0000-000000000000",
        "not-a-uuid",
        "\u{e9}",
        "\u{4e2d}",
        "\u{feff}7",
        "7\u{feff}",
        "\u{a0}7",
        "7\u{a0}",
        "7\0",
        "\u{200b}",
    ];

    fn generate_cell(rng: &mut Rng) -> String {
        if rng.chance(25) {
            return (*rng.pick(CELL_FRAGMENTS)).to_string();
        }
        let mut text = String::new();
        let parts = 1 + rng.below(4);
        for _ in 0..parts {
            if text.len() >= MAX_CELL {
                break;
            }
            text.push_str(rng.pick(CELL_FRAGMENTS));
            if rng.chance(30) {
                text.push(' ');
            }
        }
        truncate_on_boundary(&mut text, MAX_CELL);
        text
    }

    fn truncate_on_boundary(text: &mut String, limit: usize) {
        if text.len() <= limit {
            return;
        }
        let mut cut = limit;
        while cut > 0 && !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }

    fn empty_lists() -> EstateLists {
        EstateLists {
            regions: Vec::new(),
            managers: Vec::new(),
            users: Vec::new(),
            groups: Vec::new(),
            allowed: Vec::new(),
            keys: Vec::new(),
            blocked: Vec::new(),
            bans: Vec::new(),
        }
    }

    /// Every variant a cell can produce. `Database` is not here: it comes from
    /// the driver, not from a row.
    fn from_a_cell(error: &EstateError) -> bool {
        matches!(
            error,
            EstateError::Refused
                | EstateError::Missing
                | EstateError::BadCell { .. }
                | EstateError::Limit(_)
        )
    }

    /// `finish` over 28 generated cells, with and without the SQLite reals.
    /// Every column is converted in the order the row is read, so one input
    /// reaches every helper.
    #[test]
    fn fuzz_finish_over_generated_cells() {
        let mut rng = Rng::new(0x0587_0006);
        let mut accepted = 0usize;
        let total = ITERATIONS * REALS.len();
        for iteration in 0..ITERATIONS {
            // A third of the rows start from one that converts and corrupt a few
            // columns of it. Without those, a generator of random cells reaches
            // only the refusal path and the test would not prove the conversion
            // side either.
            let cells: [String; 28] = if rng.chance(40) {
                let mut cells = valid_cells();
                for _ in 0..rng.below(4) {
                    cells[rng.below(cells.len())] = generate_cell(&mut rng);
                }
                cells
            } else {
                std::array::from_fn(|_| generate_cell(&mut rng))
            };
            for reals in REALS {
                match run(|| finish(cells.clone(), empty_lists(), reals)) {
                    Ok(Ok(_estate)) => accepted += 1,
                    Ok(Err(error)) => assert!(
                        from_a_cell(&error),
                        "iteration {iteration}: an undocumented refusal {error:?} on {cells:?}"
                    ),
                    Err(()) => panic!("iteration {iteration}: finish panicked on {cells:?}"),
                }
            }
        }
        // A floor, not a target: the control that proves the converting path is
        // `a_corrupted_column_is_refused_by_its_own_name`, which asserts a valid
        // row converts and that every corrupted column is refused by its own
        // name. This only proves the random rows reached both sides.
        assert!(
            accepted > ITERATIONS / 100,
            "only {accepted} of {total} generated rows converted, so the fuzz reached \
             only one side of the conversion"
        );
    }

    /// One row every column of which converts: the values a written estate
    /// holds, as `estate_settings` stores them. `EstateName` and `AbuseEmail`
    /// are the two columns `finish` copies without converting.
    fn valid_cells() -> [String; 28] {
        let mut cells: [String; 28] = std::array::from_fn(|_| "1".to_string());
        cells[0] = "120".to_string();
        cells[1] = "An estate".to_string();
        cells[5] = "0".to_string();
        cells[6] = "1.0".to_string();
        cells[7] = "10".to_string();
        cells[12] = "0.0".to_string();
        cells[24] = "abuse@example.invalid".to_string();
        cells[25] = "00000000-0000-0000-0000-000000000120".to_string();
        cells
    }

    /// The control for the fuzz above. A valid row converts, and corrupting one
    /// column is refused naming **that** column and never a neighbour's. Without
    /// this the fuzz would also pass if `finish` refused every row and named
    /// nothing.
    ///
    /// The values are the ones this test writes, not ones read back from an
    /// implementation, and the conformance of a stored estate to the C# schema
    /// is the store tests above and `cargo xtask estate cross`, not this.
    #[test]
    fn a_corrupted_column_is_refused_by_its_own_name() {
        let valid = valid_cells();
        let estate = run(|| finish(valid.clone(), empty_lists(), None))
            .expect("no panic")
            .expect("a valid row was refused");
        assert_eq!(estate.estate_id, 120);
        assert_eq!(estate.name, "An estate");
        assert_eq!(estate.price_per_meter, 10);
        assert_eq!(estate.abuse_email, "abuse@example.invalid");

        let mut refused = 0usize;
        for index in 0..28 {
            let mut cells = valid.clone();
            cells[index] = "not-a-value".to_string();
            match run(|| finish(cells, empty_lists(), None)) {
                // EstateName and AbuseEmail are copied, not converted.
                Ok(Ok(_)) => {}
                Ok(Err(EstateError::BadCell { table, column })) => {
                    assert_eq!(table, SETTINGS, "column {index} named table {table}");
                    assert_eq!(
                        column, COLUMNS[index],
                        "column {index} was refused as {column}"
                    );
                    refused += 1;
                }
                Ok(Err(other)) => panic!("column {index}: {other:?}"),
                Err(()) => panic!("column {index}: finish panicked"),
            }
        }
        assert!(
            refused >= 20,
            "only {refused} of 28 corrupted columns were refused, so the control is weak"
        );
    }

    /// Runs one conversion and requires that it either yields a value or
    /// refuses with `BadCell` naming the column the caller handed it. Returns
    /// whether it refused, so the caller can show the control fired.
    fn conversion<T>(
        helper: &str,
        result: Result<Result<T, EstateError>, ()>,
        column: &'static str,
        where_: &str,
    ) -> bool {
        match result {
            Ok(Ok(_)) => false,
            Ok(Err(EstateError::BadCell {
                table,
                column: named,
            })) => {
                assert_eq!(table, SETTINGS, "{helper} refused with table {table}");
                assert_eq!(named, column, "{helper} refused with {named} on {where_}");
                true
            }
            Ok(Err(other)) => panic!("{helper} refused with {other:?} on {where_}"),
            Err(()) => panic!("{helper} panicked on {where_}"),
        }
    }

    /// Each conversion on its own, so a refusal names the helper and not the
    /// column order inside `finish`. Every conversion here takes its table and
    /// column from the caller, so a refusal that names a different column than
    /// the one handed in is the wrong error and fails the test.
    #[test]
    fn fuzz_the_individual_conversions() {
        let mut rng = Rng::new(0x0587_0007);
        let mut refused = 0usize;
        for iteration in 0..ITERATIONS {
            let cell = generate_cell(&mut rng);
            let column = COLUMNS[rng.below(COLUMNS.len())];
            let where_ = format!("iteration {iteration}, column {column}, cell {cell:?}");
            refused += usize::from(conversion(
                "flag",
                run(|| flag(&cell, SETTINGS, column)),
                column,
                &where_,
            ));
            refused += usize::from(conversion(
                "parse_u32",
                run(|| parse_u32(&cell, SETTINGS, column)),
                column,
                &where_,
            ));
            refused += usize::from(conversion(
                "parse_i32",
                run(|| parse_i32(&cell, SETTINGS, column)),
                column,
                &where_,
            ));
            refused += usize::from(conversion(
                "parse_f64",
                run(|| parse_f64(&cell, SETTINGS, column)),
                column,
                &where_,
            ));
            refused += usize::from(conversion(
                "parse_uuid",
                run(|| parse_uuid(&cell, SETTINGS, column)),
                column,
                &where_,
            ));
            let bits = rng.next_u64();
            refused += usize::from(conversion(
                "f32_factor",
                run(|| f32_factor(f64::from_bits(bits))),
                "BillableFactor",
                &where_,
            ));
            let bits = rng.next_u64();
            refused += usize::from(conversion(
                "finite_sun",
                run(|| finite_sun(f64::from_bits(bits))),
                "SunPosition",
                &where_,
            ));
        }
        assert!(
            refused >= ITERATIONS,
            "only {refused} of {} conversions refused, so the control is weak",
            ITERATIONS * 7
        );
    }
}

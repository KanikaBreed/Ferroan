// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Estate settings, the region map and the access lists on SQLite, MySQL and
//! PostgreSQL.
//!
//! `StoreEstateSettings` is `SQLiteEstateData.cs` 230, `MySQLEstateData.cs` 249
//! and `PGSQLEstateData.cs` 249 at Pin8 `c401bceecd`. Each one rewrites
//! `estate_settings` and then replaces `estateban`, `estate_managers`,
//! `estate_users`, `estate_groups`, `estate_allowed_experiences`,
//! `estate_key_experiences` and `estate_blocked_experiences`. `LinkRegion`
//! (SQLite 484, MySQL 523, PostgreSQL 545) replaces `estate_map` for one
//! region. An `EstateID` of 0 is refused: that is the unset field, and
//! `DoCreate` treats an id below 100 as "assign one". This write stores the
//! id it is given, including an id below 100.

use ferroan_db::Pool;
use sqlx::QueryBuilder;
use sqlx::Row;
use uuid::Uuid;

use crate::estate::{EstateError, failure};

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
    pub billable_factor: f64,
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

/// Write `estate` the way that backend's `StoreEstateSettings` and
/// `LinkRegion` do. The store must already be at the pinned `EstateStore`
/// migration. A missing settings row is inserted; a later write updates it
/// and replaces every list.
pub async fn write_estate(pool: &Pool, estate: &StoredEstate) -> Result<(), EstateError> {
    if estate.estate_id == 0 {
        return Err(failure("an estate write needs an EstateID"));
    }
    if let Some(sqlite) = pool.sqlite() {
        write_sqlite(sqlite, estate).await
    } else if let Some(mysql) = pool.mysql() {
        write_mysql(mysql, estate).await
    } else if let Some(postgres) = pool.postgres() {
        write_postgres(postgres, estate).await
    } else {
        Err(failure(
            "the estate store is not SQLite, MySQL or PostgreSQL",
        ))
    }
}

/// The estate mapped to `region`, or `None` when the map has no row.
/// Lists are ordered by uuid text, then ban time, matching a sorted Pin8 dump.
pub async fn load_estate(pool: &Pool, region: Uuid) -> Result<Option<StoredEstate>, EstateError> {
    if let Some(sqlite) = pool.sqlite() {
        load_sqlite(sqlite, region).await
    } else if let Some(mysql) = pool.mysql() {
        load_mysql(mysql, region).await
    } else if let Some(postgres) = pool.postgres() {
        load_postgres(postgres, region).await
    } else {
        Err(failure(
            "the estate store is not SQLite, MySQL or PostgreSQL",
        ))
    }
}

fn db(error: sqlx::Error) -> EstateError {
    failure(error.to_string())
}

fn estate_i32(id: u32) -> Result<i32, EstateError> {
    i32::try_from(id).map_err(|_| failure("EstateID does not fit a signed 32-bit column"))
}

fn parent_i32(id: u32) -> Result<i32, EstateError> {
    i32::try_from(id).map_err(|_| failure("ParentEstateID does not fit a signed 32-bit column"))
}

fn uuid_text(id: Uuid) -> String {
    id.as_hyphenated().to_string()
}

async fn write_sqlite(pool: &sqlx::SqlitePool, estate: &StoredEstate) -> Result<(), EstateError> {
    let id = i64::from(estate.estate_id);
    let parent = i64::from(parent_i32(estate.parent_estate_id)?);
    // `sqlite3_changes` ignores an UPDATE that stores the same values, so a
    // second write of an unchanged estate must not fall through to INSERT.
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
    } else {
        let mut insert = QueryBuilder::new(
            "INSERT INTO estate_settings (EstateID, EstateName, AllowLandmark, \
             AllowParcelChanges, AllowSetHome, ParentEstateID, BillableFactor, \
             PricePerMeter, RedirectGridX, RedirectGridY, UseGlobalTime, FixedSun, \
             SunPosition, AllowVoice, AllowDirectTeleport, DenyAnonymous, \
             DenyIdentified, DenyTransacted, AbuseEmailToEstateOwner, BlockDwell, \
             EstateSkipScripts, ResetHomeOnTeleport, TaxFree, PublicAccess, \
             AbuseEmail, EstateOwner, DenyMinors, AllowEnviromentOverride) VALUES (",
        );
        insert.push_bind(id);
        insert.push(", ");
        push_sqlite_values(&mut insert, estate, parent);
        insert.push(")");
        insert.build().execute(pool).await.map_err(db)?;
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
    for region in &estate.regions {
        link_sqlite(pool, *region, &id_text).await?;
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
        .push_bind(estate.billable_factor)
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

fn push_sqlite_values(
    query: &mut QueryBuilder<'_, sqlx::Sqlite>,
    estate: &StoredEstate,
    parent: i64,
) {
    query
        .push_bind(estate.name.clone())
        .push(", ")
        .push_bind(i64::from(estate.allow_landmark))
        .push(", ")
        .push_bind(i64::from(estate.allow_parcel_changes))
        .push(", ")
        .push_bind(i64::from(estate.allow_set_home))
        .push(", ")
        .push_bind(parent)
        .push(", ")
        .push_bind(estate.billable_factor)
        .push(", ")
        .push_bind(i64::from(estate.price_per_meter))
        .push(", ")
        .push_bind(i64::from(estate.redirect_grid_x))
        .push(", ")
        .push_bind(i64::from(estate.redirect_grid_y))
        .push(", ")
        .push_bind(i64::from(estate.use_global_time))
        .push(", ")
        .push_bind(i64::from(estate.fixed_sun))
        .push(", ")
        .push_bind(estate.sun_position)
        .push(", ")
        .push_bind(i64::from(estate.allow_voice))
        .push(", ")
        .push_bind(i64::from(estate.allow_direct_teleport))
        .push(", ")
        .push_bind(i64::from(estate.deny_anonymous))
        .push(", ")
        .push_bind(i64::from(estate.deny_identified))
        .push(", ")
        .push_bind(i64::from(estate.deny_transacted))
        .push(", ")
        .push_bind(i64::from(estate.abuse_email_to_estate_owner))
        .push(", ")
        .push_bind(i64::from(estate.block_dwell))
        .push(", ")
        .push_bind(i64::from(estate.estate_skip_scripts))
        .push(", ")
        .push_bind(i64::from(estate.reset_home_on_teleport))
        .push(", ")
        .push_bind(i64::from(estate.tax_free))
        .push(", ")
        .push_bind(i64::from(estate.public_access))
        .push(", ")
        .push_bind(estate.abuse_email.clone())
        .push(", ")
        .push_bind(uuid_text(estate.owner))
        .push(", ")
        .push_bind(i64::from(estate.deny_minors))
        .push(", ")
        .push_bind(i64::from(estate.allow_environment_override));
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
        return Err(failure("estate_map insert did not write a row"));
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
    for region in &estate.regions {
        link_mysql(pool, *region, id).await?;
    }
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
        .push_bind(estate.billable_factor)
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
        return Err(failure("estate_map insert did not write a row"));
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
    } else {
        let mut insert = QueryBuilder::new(
            "INSERT INTO estate_settings (\"EstateID\", \"EstateName\", \"AllowLandmark\", \
             \"AllowParcelChanges\", \"AllowSetHome\", \"ParentEstateID\", \"BillableFactor\", \
             \"PricePerMeter\", \"RedirectGridX\", \"RedirectGridY\", \"UseGlobalTime\", \
             \"FixedSun\", \"SunPosition\", \"AllowVoice\", \"AllowDirectTeleport\", \
             \"DenyAnonymous\", \"DenyIdentified\", \"DenyTransacted\", \
             \"AbuseEmailToEstateOwner\", \"BlockDwell\", \"EstateSkipScripts\", \
             \"ResetHomeOnTeleport\", \"TaxFree\", \"PublicAccess\", \"AbuseEmail\", \
             \"EstateOwner\", \"DenyMinors\", \"AllowEnviromentOverride\") VALUES (",
        );
        insert.push_bind(id);
        insert.push(", ");
        push_postgres_values(&mut insert, estate, parent);
        insert.push(")");
        insert.build().execute(pool).await.map_err(db)?;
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
    for region in &estate.regions {
        link_postgres(pool, *region, id).await?;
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
        .push_bind(estate.billable_factor)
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

fn push_postgres_values(
    query: &mut QueryBuilder<'_, sqlx::Postgres>,
    estate: &StoredEstate,
    parent: i32,
) {
    query
        .push_bind(estate.name.clone())
        .push(", ")
        .push_bind(estate.allow_landmark)
        .push(", ")
        .push_bind(estate.allow_parcel_changes)
        .push(", ")
        .push_bind(estate.allow_set_home)
        .push(", ")
        .push_bind(parent)
        .push(", ")
        .push_bind(estate.billable_factor)
        .push(", ")
        .push_bind(estate.price_per_meter)
        .push(", ")
        .push_bind(estate.redirect_grid_x)
        .push(", ")
        .push_bind(estate.redirect_grid_y)
        .push(", ")
        .push_bind(estate.use_global_time)
        .push(", ")
        .push_bind(estate.fixed_sun)
        .push(", ")
        .push_bind(estate.sun_position)
        .push(", ")
        .push_bind(estate.allow_voice)
        .push(", ")
        .push_bind(estate.allow_direct_teleport)
        .push(", ")
        .push_bind(estate.deny_anonymous)
        .push(", ")
        .push_bind(estate.deny_identified)
        .push(", ")
        .push_bind(estate.deny_transacted)
        .push(", ")
        .push_bind(estate.abuse_email_to_estate_owner)
        .push(", ")
        .push_bind(estate.block_dwell)
        .push(", ")
        .push_bind(estate.estate_skip_scripts)
        .push(", ")
        .push_bind(estate.reset_home_on_teleport)
        .push(", ")
        .push_bind(estate.tax_free)
        .push(", ")
        .push_bind(estate.public_access)
        .push(", ")
        .push_bind(estate.abuse_email.clone())
        .push(", ")
        .push_bind(estate.owner)
        .push(", ")
        .push_bind(estate.deny_minors)
        .push(", ")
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
        return Err(failure("estate_map insert did not write a row"));
    }
    tx.commit().await.map_err(db)?;
    Ok(())
}

const SQLITE_SELECT: &str = "SELECT \
    CAST(s.EstateID AS TEXT), CAST(s.EstateName AS TEXT), \
    CAST(s.AllowLandmark AS TEXT), CAST(s.AllowParcelChanges AS TEXT), \
    CAST(s.AllowSetHome AS TEXT), CAST(s.ParentEstateID AS TEXT), \
    CAST(s.BillableFactor AS TEXT), CAST(s.PricePerMeter AS TEXT), \
    CAST(s.RedirectGridX AS TEXT), CAST(s.RedirectGridY AS TEXT), \
    CAST(s.UseGlobalTime AS TEXT), CAST(s.FixedSun AS TEXT), \
    CAST(s.SunPosition AS TEXT), CAST(s.AllowVoice AS TEXT), \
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
    let row = sqlx::query(SQLITE_SELECT)
        .bind(uuid_text(region))
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let cells = sqlite_cells(&row)?;
    let id = parse_i32(&cells[0])?;
    finish(
        cells,
        EstateLists {
            regions: read_sqlite_ids(
                pool,
                "SELECT CAST(RegionID AS TEXT) AS id FROM estate_map WHERE EstateID = ?1",
                id,
            )
            .await?,
            managers: read_sqlite_ids(
                pool,
                "SELECT CAST(uuid AS TEXT) AS id FROM estate_managers WHERE EstateID = ?1",
                id,
            )
            .await?,
            users: read_sqlite_ids(
                pool,
                "SELECT CAST(uuid AS TEXT) AS id FROM estate_users WHERE EstateID = ?1",
                id,
            )
            .await?,
            groups: read_sqlite_ids(
                pool,
                "SELECT CAST(uuid AS TEXT) AS id FROM estate_groups WHERE EstateID = ?1",
                id,
            )
            .await?,
            allowed: read_sqlite_ids(
                pool,
                "SELECT CAST(uuid AS TEXT) AS id FROM estate_allowed_experiences WHERE EstateID = ?1",
                id,
            )
            .await?,
            keys: read_sqlite_ids(
                pool,
                "SELECT CAST(uuid AS TEXT) AS id FROM estate_key_experiences WHERE EstateID = ?1",
                id,
            )
            .await?,
            blocked: read_sqlite_ids(
                pool,
                "SELECT CAST(uuid AS TEXT) AS id FROM estate_blocked_experiences WHERE EstateID = ?1",
                id,
            )
            .await?,
            bans: read_sqlite_bans(pool, id).await?,
        },
    )
    .map(Some)
}

fn sqlite_cells(row: &sqlx::sqlite::SqliteRow) -> Result<[String; 28], EstateError> {
    let mut cells = std::array::from_fn(|_| String::new());
    for (index, cell) in cells.iter_mut().enumerate() {
        let value: Option<String> = row.try_get(index).map_err(db)?;
        *cell = value.unwrap_or_default();
    }
    Ok(cells)
}

async fn read_sqlite_ids(
    pool: &sqlx::SqlitePool,
    sql: &str,
    estate_id: i32,
) -> Result<Vec<Uuid>, EstateError> {
    let rows: Vec<(Option<String>,)> = sqlx::query_as(sql)
        .bind(i64::from(estate_id))
        .fetch_all(pool)
        .await
        .map_err(db)?;
    rows.into_iter()
        .map(|(text,)| parse_uuid(text.as_deref().unwrap_or_default()))
        .collect()
}

async fn read_sqlite_bans(
    pool: &sqlx::SqlitePool,
    estate_id: i32,
) -> Result<Vec<EstateBan>, EstateError> {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT CAST(bannedUUID AS TEXT), CAST(banningUUID AS TEXT), CAST(banTime AS TEXT) \
         FROM estateban WHERE EstateID = ?1",
    )
    .bind(i64::from(estate_id))
    .fetch_all(pool)
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|(banned, banner, time)| {
            Ok(EstateBan {
                banned: parse_uuid(banned.as_deref().unwrap_or_default())?,
                banner: parse_uuid(banner.as_deref().unwrap_or_default())?,
                time: parse_i32(time.as_deref().unwrap_or_default())?,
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
    let id = parse_i32(&cells[0])?;
    finish(
        cells,
        EstateLists {
            regions: read_mysql_ids(
                pool,
                "SELECT CAST(RegionID AS CHAR) AS id FROM estate_map WHERE EstateID = ?",
                id,
            )
            .await?,
            managers: read_mysql_ids(
                pool,
                "SELECT CAST(uuid AS CHAR) AS id FROM estate_managers WHERE EstateID = ?",
                id,
            )
            .await?,
            users: read_mysql_ids(
                pool,
                "SELECT CAST(uuid AS CHAR) AS id FROM estate_users WHERE EstateID = ?",
                id,
            )
            .await?,
            groups: read_mysql_ids(
                pool,
                "SELECT CAST(uuid AS CHAR) AS id FROM estate_groups WHERE EstateID = ?",
                id,
            )
            .await?,
            allowed: read_mysql_ids(
                pool,
                "SELECT CAST(uuid AS CHAR) AS id FROM estate_allowed_experiences WHERE EstateID = ?",
                id,
            )
            .await?,
            keys: read_mysql_ids(
                pool,
                "SELECT CAST(uuid AS CHAR) AS id FROM estate_key_experiences WHERE EstateID = ?",
                id,
            )
            .await?,
            blocked: read_mysql_ids(
                pool,
                "SELECT CAST(uuid AS CHAR) AS id FROM estate_blocked_experiences WHERE EstateID = ?",
                id,
            )
            .await?,
            bans: read_mysql_bans(pool, id).await?,
        },
    )
    .map(Some)
}

fn mysql_cells(row: &sqlx::mysql::MySqlRow) -> Result<[String; 28], EstateError> {
    let mut cells = std::array::from_fn(|_| String::new());
    for (index, cell) in cells.iter_mut().enumerate() {
        let value: Option<String> = row.try_get(index).map_err(db)?;
        *cell = value.unwrap_or_default();
    }
    Ok(cells)
}

async fn read_mysql_ids(
    pool: &sqlx::MySqlPool,
    sql: &str,
    estate_id: i32,
) -> Result<Vec<Uuid>, EstateError> {
    let rows: Vec<(Option<String>,)> = sqlx::query_as(sql)
        .bind(estate_id)
        .fetch_all(pool)
        .await
        .map_err(db)?;
    rows.into_iter()
        .map(|(text,)| parse_uuid(text.as_deref().unwrap_or_default()))
        .collect()
}

async fn read_mysql_bans(
    pool: &sqlx::MySqlPool,
    estate_id: i32,
) -> Result<Vec<EstateBan>, EstateError> {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT CAST(bannedUUID AS CHAR), CAST(banningUUID AS CHAR), CAST(banTime AS CHAR) \
         FROM estateban WHERE EstateID = ?",
    )
    .bind(estate_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|(banned, banner, time)| {
            Ok(EstateBan {
                banned: parse_uuid(banned.as_deref().unwrap_or_default())?,
                banner: parse_uuid(banner.as_deref().unwrap_or_default())?,
                time: parse_i32(time.as_deref().unwrap_or_default())?,
            })
        })
        .collect()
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
    let id = parse_i32(&cells[0])?;
    finish(
        cells,
        EstateLists {
            regions: read_postgres_ids(
                pool,
                "SELECT \"RegionID\"::text AS id FROM estate_map WHERE \"EstateID\" = $1",
                id,
            )
            .await?,
            managers: read_postgres_ids(
                pool,
                "SELECT uuid::text AS id FROM estate_managers WHERE \"EstateID\" = $1",
                id,
            )
            .await?,
            users: read_postgres_ids(
                pool,
                "SELECT uuid::text AS id FROM estate_users WHERE \"EstateID\" = $1",
                id,
            )
            .await?,
            groups: read_postgres_ids(
                pool,
                "SELECT uuid::text AS id FROM estate_groups WHERE \"EstateID\" = $1",
                id,
            )
            .await?,
            allowed: read_postgres_ids(
                pool,
                "SELECT uuid::text AS id FROM estate_allowed_experiences WHERE \"EstateID\" = $1",
                id,
            )
            .await?,
            keys: read_postgres_ids(
                pool,
                "SELECT uuid::text AS id FROM estate_key_experiences WHERE \"EstateID\" = $1",
                id,
            )
            .await?,
            blocked: read_postgres_ids(
                pool,
                "SELECT uuid::text AS id FROM estate_blocked_experiences WHERE \"EstateID\" = $1",
                id,
            )
            .await?,
            bans: read_postgres_bans(pool, id).await?,
        },
    )
    .map(Some)
}

fn postgres_cells(row: &sqlx::postgres::PgRow) -> Result<[String; 28], EstateError> {
    let mut cells = std::array::from_fn(|_| String::new());
    for (index, cell) in cells.iter_mut().enumerate() {
        let value: Option<String> = row.try_get(index).map_err(db)?;
        *cell = value.unwrap_or_default();
    }
    Ok(cells)
}

async fn read_postgres_ids(
    pool: &sqlx::PgPool,
    sql: &str,
    estate_id: i32,
) -> Result<Vec<Uuid>, EstateError> {
    let rows: Vec<(Option<String>,)> = sqlx::query_as(sql)
        .bind(estate_id)
        .fetch_all(pool)
        .await
        .map_err(db)?;
    rows.into_iter()
        .map(|(text,)| parse_uuid(text.as_deref().unwrap_or_default()))
        .collect()
}

async fn read_postgres_bans(
    pool: &sqlx::PgPool,
    estate_id: i32,
) -> Result<Vec<EstateBan>, EstateError> {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT \"bannedUUID\"::text, \"banningUUID\"::text, \"banTime\"::text \
         FROM estateban WHERE \"EstateID\" = $1",
    )
    .bind(estate_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|(banned, banner, time)| {
            Ok(EstateBan {
                banned: parse_uuid(banned.as_deref().unwrap_or_default())?,
                banner: parse_uuid(banner.as_deref().unwrap_or_default())?,
                time: parse_i32(time.as_deref().unwrap_or_default())?,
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

fn finish(cells: [String; 28], lists: EstateLists) -> Result<StoredEstate, EstateError> {
    let EstateLists {
        mut regions,
        mut managers,
        mut users,
        mut groups,
        mut allowed,
        mut keys,
        mut blocked,
        mut bans,
    } = lists;
    sort_ids(&mut regions);
    sort_ids(&mut managers);
    sort_ids(&mut users);
    sort_ids(&mut groups);
    sort_ids(&mut allowed);
    sort_ids(&mut keys);
    sort_ids(&mut blocked);
    bans.sort_by(|left, right| {
        uuid_text(left.banned)
            .cmp(&uuid_text(right.banned))
            .then(left.time.cmp(&right.time))
            .then(uuid_text(left.banner).cmp(&uuid_text(right.banner)))
    });
    Ok(StoredEstate {
        estate_id: parse_u32(&cells[0])?,
        regions,
        name: cells[1].trim().to_owned(),
        allow_landmark: flag(&cells[2])?,
        allow_parcel_changes: flag(&cells[3])?,
        allow_set_home: flag(&cells[4])?,
        parent_estate_id: parse_u32(&cells[5])?,
        billable_factor: parse_f64(&cells[6])?,
        price_per_meter: parse_i32(&cells[7])?,
        redirect_grid_x: parse_i32(&cells[8])?,
        redirect_grid_y: parse_i32(&cells[9])?,
        use_global_time: flag(&cells[10])?,
        fixed_sun: flag(&cells[11])?,
        sun_position: parse_f64(&cells[12])?,
        allow_voice: flag(&cells[13])?,
        allow_direct_teleport: flag(&cells[14])?,
        deny_anonymous: flag(&cells[15])?,
        deny_identified: flag(&cells[16])?,
        deny_transacted: flag(&cells[17])?,
        abuse_email_to_estate_owner: flag(&cells[18])?,
        block_dwell: flag(&cells[19])?,
        estate_skip_scripts: flag(&cells[20])?,
        reset_home_on_teleport: flag(&cells[21])?,
        tax_free: flag(&cells[22])?,
        public_access: flag(&cells[23])?,
        abuse_email: cells[24].trim().to_owned(),
        owner: parse_uuid(&cells[25])?,
        deny_minors: flag(&cells[26])?,
        allow_environment_override: flag(&cells[27])?,
        managers,
        users,
        groups,
        allowed_experiences: allowed,
        key_experiences: keys,
        blocked_experiences: blocked,
        bans,
    })
}

fn sort_ids(ids: &mut [Uuid]) {
    ids.sort_by_key(|id| uuid_text(*id));
}

fn flag(text: &str) -> Result<bool, EstateError> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "t" | "true" => Ok(true),
        "0" | "f" | "false" => Ok(false),
        other => Err(failure(format!("bad estate flag {other}"))),
    }
}

fn parse_u32(text: &str) -> Result<u32, EstateError> {
    text.trim()
        .parse()
        .map_err(|_| failure(format!("bad estate integer {text}")))
}

fn parse_i32(text: &str) -> Result<i32, EstateError> {
    text.trim()
        .parse()
        .map_err(|_| failure(format!("bad estate integer {text}")))
}

fn parse_f64(text: &str) -> Result<f64, EstateError> {
    let value: f64 = text
        .trim()
        .parse()
        .map_err(|_| failure(format!("bad estate number {text}")))?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(failure(format!("bad estate number {text}")))
    }
}

fn parse_uuid(text: &str) -> Result<Uuid, EstateError> {
    text.trim()
        .parse()
        .map_err(|_| failure(format!("bad estate uuid {text}")))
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
            name: "North Estate".to_owned(),
            owner: Uuid::from_u128(1),
            abuse_email: "abuse@example.com".to_owned(),
            parent_estate_id: 7,
            price_per_meter: 3,
            redirect_grid_x: 4,
            redirect_grid_y: 5,
            billable_factor: 1.5,
            sun_position: 1.25,
            allow_landmark: false,
            allow_parcel_changes: false,
            allow_set_home: false,
            use_global_time: true,
            fixed_sun: true,
            allow_voice: false,
            allow_direct_teleport: false,
            deny_anonymous: true,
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
            managers: vec![Uuid::from_u128(0x10), Uuid::from_u128(0x11)],
            users: vec![Uuid::from_u128(0x20)],
            groups: vec![Uuid::from_u128(0x30)],
            allowed_experiences: vec![Uuid::from_u128(0x40)],
            key_experiences: vec![Uuid::from_u128(0x50)],
            blocked_experiences: vec![Uuid::from_u128(0x60)],
            bans: vec![EstateBan {
                banned: Uuid::from_u128(0x70),
                banner: Uuid::from_u128(0x71),
                time: 1_700_000_000,
            }],
        }
    }

    async fn open_pool(path: &std::path::Path) -> Pool {
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let raw = sqlx::SqlitePool::connect(&url).await.unwrap();
        for statement in SCHEMA {
            sqlx::query(statement).execute(&raw).await.unwrap();
        }
        raw.close().await;
        Pool::open(
            ferroan_db::Backend::Sqlite,
            &format!("Data Source={};Version=3", path.display()),
            &["EstateStore"],
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_second_write_replaces_the_lists_and_the_region_map() {
        let path = std::env::temp_dir().join(format!(
            "ferroan-estate-write-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_file(&path);
        let pool = open_pool(&path).await;
        let region = Uuid::from_u128(0x0e57_a7e1_0000_4000_8000_0000_0000_0001);
        let sqlite = pool.sqlite().unwrap();
        sqlx::query("INSERT INTO estate_map (RegionID, EstateID) VALUES (?1, 7)")
            .bind(uuid_text(region))
            .execute(sqlite)
            .await
            .unwrap();
        let mut estate = sample(region);
        estate.managers.push(Uuid::from_u128(0xff));
        estate.name = "Decoy Estate".to_owned();
        write_estate(&pool, &estate).await.unwrap();
        estate.managers.pop();
        estate.name = "North Estate".to_owned();
        write_estate(&pool, &estate).await.unwrap();
        let loaded = load_estate(&pool, region).await.unwrap().unwrap();
        assert_eq!(loaded, estate);
        write_estate(&pool, &estate).await.unwrap();
        let again = load_estate(&pool, region).await.unwrap().unwrap();
        assert_eq!(again, estate);
        let mapped: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM estate_map WHERE RegionID = ?1")
            .bind(uuid_text(region))
            .fetch_one(sqlite)
            .await
            .unwrap();
        assert_eq!(mapped.0, 1);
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
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn an_unset_estate_id_is_refused() {
        let path = std::env::temp_dir().join(format!(
            "ferroan-estate-zero-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_file(&path);
        let pool = open_pool(&path).await;
        let mut estate = sample(Uuid::from_u128(1));
        estate.estate_id = 0;
        let error = write_estate(&pool, &estate).await.unwrap_err();
        assert!(error.to_string().contains("EstateID"));
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }
}

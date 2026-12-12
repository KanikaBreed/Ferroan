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
// Ported to Rust for Ferroan from SQLiteSimulationData.LoadRegionSettings,
// StoreRegionSettings, buildRegionSettings, LoadSpawnPoints, RegionSettings
// and Source/OpenSim.Region.Framework/Scenes/Scene.cs (terrain PBR defaults) at
// OpenSim-Tranquillity `dev-build` @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// MySQLSimulationData.LoadRegionSettings and the spawn-point read, and
// PGSQLSimulationData.LoadRegionSettings and the spawn-point read, at
// OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// The writer ports SQLiteSimulationData.StoreRegionSettings,
// fillRegionSettingsRow and StoreSpawnPoints, MySQLSimulationData.
// StoreRegionSettings, FillRegionSettingsCommand and SaveSpawnPoints,
// PGSQLSimulationData.StoreRegionSettings, CreateRegionSettingParameters and
// SaveSpawnPoints, and RegionSettings.Save at
// OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a.
// Those store functions are unchanged from the two pins above; Pin10 changed
// only the SQLite reader's NULL handling, which this file already follows.
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Region settings and spawn points from a region store.
//!
//! A missing SQLite file leaves the caller on fresh handshake defaults. In an
//! existing SQLite store, first open saves a settings row and its cache id.
//! MySQL (`LoadRegionSettings` at `MySQLSimulationData.cs` 839) and PostgreSQL
//! (`PGSQLSimulationData.cs` 958) read an existing row. A missing row on those
//! two backends is not inserted: Pin9 would store a fresh `RegionSettings`,
//! and the handshake the viewer receives is the fresh defaults either way.
//! A zero classic texture takes the shipped default. On SQLite an entirely
//! empty PBR set inherits the four resolved classic textures and is saved.
//! MySQL and PostgreSQL apply that fill in memory and do not write it.
//! Elevations clamp to −100..4000, water to 0..8000, the raise limit to 0..200
//! and the lower limit to −200..0. Spawn points stay in insertion order, as
//! pitch, yaw and distance relative to the telehub. More than 256 rows is
//! `region.spawn-points`: each backend fetches `LIMIT 257`, keeps the first
//! 256 in that order, reports the hit, and the region still loads. A null or
//! unreadable cell keeps the fresh default and the region still loads (TB70,
//! D53). A terrain save persists a missing cache id. Otherwise a null cache id
//! leaves the handshake on its existing id. Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`.
//!
//! [`store_region_settings`] is the writer: `StoreRegionSettings` at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, SQLite `SQLiteSimulationData.cs`
//! 367 (`fillRegionSettingsRow` 2517, `StoreSpawnPoints` 392), MySQL
//! `MySQLSimulationData.cs` 953 (`FillRegionSettingsCommand` 1824,
//! `SaveSpawnPoints` 2182) and PostgreSQL `PGSQLSimulationData.cs` 1000
//! (`CreateRegionSettingParameters` 1638, `SaveSpawnPoints` 2096). Those
//! functions are unchanged since the two pins above. It replaces the region's
//! row and all of its spawn points in one transaction on every backend. C#
//! commits the row and the spawn statements separately on MySQL and
//! PostgreSQL, where a failed spawn insert leaves the row committed with its
//! spawns missing; Ferroan's one transaction rolls both back together, the
//! D140 and TB205 reasoning applied to this writer. Startup does not call the
//! writer; the OAR load rows do (`ArchiveReadRequest.cs` 775 for the telehub
//! fix-up and 1251 for a load), where `RegionSettings.Save()` invokes the
//! `OnSave` handler each store's `LoadRegionSettings` wires to
//! `StoreRegionSettings` (SQLiteSimulationData.cs 493 and 502,
//! MySQLSimulationData.cs 860 and 866, PGSQLSimulationData.cs 972 and 985).
//!
//! The writer stores what the C# `RegionSettings` properties hold, not what
//! this file's struct retains: `SunVector`, `FixedSun` and `SunPosition` are
//! inert properties whose getters are constants (`RegionSettings.cs` 377–381,
//! 397–401 and 403–407), so Pin stores 0 for those columns whatever a legacy
//! row held. A zero
//! classic texture is stored as the shipped default, as the property setter
//! substitutes it, and the elevation, water and limit setters clamp; a NaN
//! clamps to the maximum because `Utils.Clamp` compares through
//! `Double.CompareTo`, which ranks NaN above every value. The spawn list is
//! bounded by `region.spawn-points` on the way in, truncated and reported like
//! a read. MySQL and PostgreSQL also carry `loaded_creation_datetime` and
//! `loaded_creation_id`; the SQLite table has no such columns, so a SQLite
//! load keeps the fresh 0 and empty string. C# maps a NULL
//! `loaded_creation_id` to the empty string when it loads a row, and writes
//! that string back.

use ferroan_db::{Backend, Pool};
use ferroan_diag::{Action, Hit, Kind, REGION_SPAWN_POINTS};
use sqlx::Row;
use uuid::Uuid;

use crate::ObjectError;
use crate::objects::ObjectStoreKind;

/// Rows kept from a store. Pin9 reads every row. A one-byte telehub block can
/// name 255 of them; the load keeps one more and reports anything past that.
pub const MAX_SPAWN_POINTS: i64 = 256;
const SPAWN_FETCH: i64 = MAX_SPAWN_POINTS + 1;

const MIN_TERRAIN: f64 = -100.0;
const MAX_TERRAIN: f64 = 4000.0;
const MIN_WATER: f64 = 0.0;
const MAX_WATER: f64 = 8000.0;
/// `DEFAULT_TERRAIN_TEXTURE_1` to `_4` (`RegionSettings.cs`). The OAR
/// settings load substitutes them through the classic texture setter when it
/// copies a zero, as [`prepared`] does on the write side.
pub(crate) const DEFAULT_TEXTURES: [u128; 4] = [
    0xb8d3_965a_ad78_bf43_699b_bff8_eca6_c975,
    0xabb7_83e6_3e93_26c0_248a_2476_6685_5da3,
    0x179c_dabd_398a_9b6b_1391_4dc3_33ba_321f,
    0xbeb1_69c7_11ea_fff2_efe5_0f24_dc88_1df2,
];

/// One spawn offset. Pitch, yaw and distance are relative to the telehub.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnPoint {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

/// One region's stored settings after the same clamps and texture substitution
/// a successful load applies. FixedSun is inert. The legacy sun position and
/// vector columns are retained as data and have no handshake fields.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionSettings {
    pub region_id: Uuid,
    pub block_terraform: bool,
    pub block_fly: bool,
    pub allow_damage: bool,
    pub restrict_pushing: bool,
    pub allow_land_resell: bool,
    pub allow_land_join_divide: bool,
    pub block_show_in_search: bool,
    pub agent_limit: i32,
    pub object_bonus: f64,
    pub maturity: i32,
    pub disable_scripts: bool,
    pub disable_collisions: bool,
    pub disable_physics: bool,
    pub terrain_textures: [Uuid; 4],
    pub terrain_pbr: [Uuid; 4],
    /// Elevation1 in wire order: SW, NW, SE, NE.
    pub terrain_start_heights: [f64; 4],
    /// Elevation2 in the same order. It is not Elevation2 minus Elevation1.
    pub terrain_height_ranges: [f64; 4],
    pub water_height: f64,
    pub terrain_raise_limit: f64,
    pub terrain_lower_limit: f64,
    pub use_estate_sun: bool,
    pub sandbox: bool,
    pub sun_vector: [f64; 3],
    pub fixed_sun: bool,
    pub sun_position: f64,
    pub covenant: Uuid,
    pub covenant_datetime: i32,
    pub map_tile_id: Uuid,
    pub telehub_object: Uuid,
    pub parcel_tile_id: Uuid,
    pub god_block_search: bool,
    pub casino: bool,
    /// A terrain save initializes a null or unreadable cell. Otherwise the
    /// caller keeps its id when this is `None`.
    pub cache_id: Option<Uuid>,
    /// `RegionSettings.LoadedCreationDateTime`. MySQL and PostgreSQL carry it
    /// in the row; the SQLite table has no column, so a SQLite load keeps 0.
    pub loaded_creation_datetime: i32,
    /// `RegionSettings.LoadedCreationID`. A NULL cell loads as the empty
    /// string, as `BuildRegionSettings` maps it, and the writer stores that
    /// string. SQLite has no column and keeps the empty string.
    pub loaded_creation_id: String,
    pub spawn_points: Vec<SpawnPoint>,
}

/// Where the settings came from. `None` means there is no row to apply:
/// the SQLite file is missing, or MySQL or PostgreSQL has no row for this region.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsSource {
    Row(Option<Box<RegionSettings>>),
}

/// Open the region store and load one region's settings. A missing SQLite file
/// gives `Row(None)`. A missing SQLite row is initialized. A missing MySQL or
/// PostgreSQL row is `Row(None)` and is not inserted. A store that cannot be
/// read is an error.
pub async fn open_region_settings(
    connection: &str,
    region: Uuid,
    kind: ObjectStoreKind,
) -> Result<SettingsSource, ObjectError> {
    if kind == ObjectStoreKind::Sqlite {
        let path = ferroan_db::sqlite_filename(connection)
            .map_err(|error| ObjectError::Store(error.to_string()))?;
        if !path.exists() {
            return Ok(SettingsSource::Row(None));
        }
    }
    let backend = match kind {
        ObjectStoreKind::Sqlite => Backend::Sqlite,
        ObjectStoreKind::Mysql => Backend::Mysql,
        ObjectStoreKind::Postgres => Backend::Postgres,
    };
    let pool = Pool::open(backend, connection, &["RegionStore"])
        .await
        .map_err(|error| ObjectError::Store(error.to_string()))?;
    let result = match kind {
        ObjectStoreKind::Sqlite => read_region_settings(&pool, region).await,
        ObjectStoreKind::Mysql | ObjectStoreKind::Postgres => {
            read_remote_settings(&pool, region).await
        }
    };
    pool.close().await;
    result
}

async fn read_region_settings(pool: &Pool, region: Uuid) -> Result<SettingsSource, ObjectError> {
    let Some(sqlite) = pool.sqlite() else {
        return Err(ObjectError::Store("connection is not SQLite".to_owned()));
    };
    let wanted = region.as_hyphenated().to_string();
    let stored = sqlx::query(SETTINGS_SQL)
        .bind(&wanted)
        .fetch_optional(sqlite)
        .await
        .map_err(|error| ObjectError::Store(error.to_string()))?;
    let row = if let Some(row) = stored {
        row
    } else {
        insert_default_settings(sqlite, &wanted).await?
    };
    let settings = resolve_terrain_settings(sqlite, read_settings_row(&row, region)?).await?;
    let spawns = sqlx::query(SPAWN_SQL)
        .bind(&wanted)
        .bind(SPAWN_FETCH)
        .fetch_all(sqlite)
        .await
        .map_err(|error| ObjectError::Store(error.to_string()))?;
    let spawns = bound_spawns(spawns);
    let mut spawn_points = Vec::with_capacity(spawns.len());
    for spawn in &spawns {
        spawn_points.push(read_spawn(spawn)?);
    }
    Ok(SettingsSource::Row(Some(Box::new(RegionSettings {
        spawn_points,
        ..settings
    }))))
}

/// The store's read half: one region's stored row and spawn points exactly
/// as they stand, with no `Scene.Init` terrain fill. A C# readback instance
/// reads a row this way; the OAR settings fixture comparison uses it to
/// check what a load wrote.
#[cfg(test)]
pub(crate) async fn read_stored_settings(
    pool: &Pool,
    region: Uuid,
) -> Result<Option<RegionSettings>, ObjectError> {
    let Some(sqlite) = pool.sqlite() else {
        return Err(ObjectError::Store("connection is not SQLite".to_owned()));
    };
    let wanted = region.as_hyphenated().to_string();
    let Some(row) = sqlx::query(SETTINGS_SQL)
        .bind(&wanted)
        .fetch_optional(sqlite)
        .await
        .map_err(|error| ObjectError::Store(error.to_string()))?
    else {
        return Ok(None);
    };
    let settings = read_settings_row(&row, region)?;
    let spawns = sqlx::query(SPAWN_SQL)
        .bind(&wanted)
        .bind(SPAWN_FETCH)
        .fetch_all(sqlite)
        .await
        .map_err(|error| ObjectError::Store(error.to_string()))?;
    let mut spawn_points = Vec::with_capacity(spawns.len());
    for spawn in bound_spawns(spawns) {
        spawn_points.push(read_spawn(&spawn)?);
    }
    Ok(Some(RegionSettings {
        spawn_points,
        ..settings
    }))
}

const MYSQL_SETTINGS_SQL: &str = "\
SELECT regionUUID AS region_uuid, block_terraform, block_fly, allow_damage, \
restrict_pushing, allow_land_resell, allow_land_join_divide, block_show_in_search, \
agent_limit, object_bonus, maturity, disable_scripts, disable_collisions, \
disable_physics, terrain_texture_1, terrain_texture_2, terrain_texture_3, \
terrain_texture_4, TerrainPBR1 AS terrain_pbr_1, TerrainPBR2 AS terrain_pbr_2, \
TerrainPBR3 AS terrain_pbr_3, TerrainPBR4 AS terrain_pbr_4, \
elevation_1_sw, elevation_1_nw, elevation_1_se, elevation_1_ne, \
elevation_2_sw, elevation_2_nw, elevation_2_se, elevation_2_ne, \
water_height, terrain_raise_limit, terrain_lower_limit, use_estate_sun, Sandbox AS sandbox, \
sunvectorx, sunvectory, sunvectorz, fixed_sun, sun_position, covenant, \
covenant_datetime, loaded_creation_datetime, loaded_creation_id, \
map_tile_ID AS map_tile_id, TelehubObject AS telehub_object, \
parcel_tile_ID AS parcel_tile_id, block_search, casino, cacheID AS cache_id \
FROM regionsettings WHERE regionUUID = ? LIMIT 1";

const POSTGRES_SETTINGS_SQL: &str = "\
SELECT \"regionUUID\" AS region_uuid, \"block_terraform\", \"block_fly\", \"allow_damage\", \
\"restrict_pushing\", \"allow_land_resell\", \"allow_land_join_divide\", \"block_show_in_search\", \
\"agent_limit\", \"object_bonus\", \"maturity\", \"disable_scripts\", \"disable_collisions\", \
\"disable_physics\", \"terrain_texture_1\", \"terrain_texture_2\", \"terrain_texture_3\", \
\"terrain_texture_4\", \"TerrainPBR1\" AS terrain_pbr_1, \"TerrainPBR2\" AS terrain_pbr_2, \
\"TerrainPBR3\" AS terrain_pbr_3, \"TerrainPBR4\" AS terrain_pbr_4, \
\"elevation_1_sw\", \"elevation_1_nw\", \"elevation_1_se\", \"elevation_1_ne\", \
\"elevation_2_sw\", \"elevation_2_nw\", \"elevation_2_se\", \"elevation_2_ne\", \
\"water_height\", \"terrain_raise_limit\", \"terrain_lower_limit\", \"use_estate_sun\", \"Sandbox\" AS sandbox, \
\"sunvectorx\", \"sunvectory\", \"sunvectorz\", \"fixed_sun\", \"sun_position\", \"covenant\", \
\"covenant_datetime\", \"loaded_creation_datetime\", \"loaded_creation_id\", \
\"map_tile_ID\" AS map_tile_id, \"TelehubObject\" AS telehub_object, \
\"parcel_tile_ID\" AS parcel_tile_id, \"block_search\", \"casino\", \"cacheID\" AS cache_id \
FROM regionsettings WHERE \"regionUUID\" = $1 LIMIT 1";

const MYSQL_SPAWN_SQL: &str = "\
SELECT Yaw AS yaw, Pitch AS pitch, Distance AS distance \
FROM spawn_points WHERE RegionID = ? LIMIT ?";

const POSTGRES_SPAWN_SQL: &str = "\
SELECT \"Yaw\" AS yaw, \"Pitch\" AS pitch, \"Distance\" AS distance \
FROM spawn_points WHERE \"RegionUUID\" = $1 LIMIT $2";

async fn read_remote_settings(pool: &Pool, region: Uuid) -> Result<SettingsSource, ObjectError> {
    let failed = |error: sqlx::Error| ObjectError::Store(error.to_string());
    if let Some(mysql) = pool.mysql() {
        let stored = sqlx::query(MYSQL_SETTINGS_SQL)
            .bind(region.as_hyphenated().to_string())
            .fetch_optional(mysql)
            .await
            .map_err(failed)?;
        let Some(row) = stored else {
            return Ok(SettingsSource::Row(None));
        };
        let mut settings = fill_terrain_defaults(read_any_row(&row, region)?);
        let spawns = sqlx::query(MYSQL_SPAWN_SQL)
            .bind(region.as_hyphenated().to_string())
            .bind(SPAWN_FETCH)
            .fetch_all(mysql)
            .await
            .map_err(failed)?;
        for spawn in &bound_spawns(spawns) {
            settings.spawn_points.push(read_any_spawn(spawn)?);
        }
        return Ok(SettingsSource::Row(Some(Box::new(settings))));
    }
    if let Some(postgres) = pool.postgres() {
        let stored = sqlx::query(POSTGRES_SETTINGS_SQL)
            .bind(region)
            .fetch_optional(postgres)
            .await
            .map_err(failed)?;
        let Some(row) = stored else {
            return Ok(SettingsSource::Row(None));
        };
        let mut settings = fill_terrain_defaults(read_any_row(&row, region)?);
        let spawns = sqlx::query(POSTGRES_SPAWN_SQL)
            .bind(region)
            .bind(SPAWN_FETCH)
            .fetch_all(postgres)
            .await
            .map_err(failed)?;
        for spawn in &bound_spawns(spawns) {
            settings.spawn_points.push(read_any_spawn(spawn)?);
        }
        return Ok(SettingsSource::Row(Some(Box::new(settings))));
    }
    Err(ObjectError::Store(
        "connection is not MySQL or PostgreSQL".to_owned(),
    ))
}

/// `StoreRegionSettings` and the spawn-point replacement that follows it on
/// every backend, for one region's settings row. The row and all of the
/// region's spawn points are replaced in one transaction. C# commits the row
/// and the spawn statements separately; the same cells result, and a failed
/// insert leaves the previous state instead of a half-written region
/// (D140, TB205).
///
/// The stored values are what the C# `RegionSettings` properties hold: see
/// [`prepared`]. A `None` cache id is stored as NULL; a C# object always has
/// one, and that state only reaches here from a NULL or unreadable stored
/// cell, which the writer preserves rather than inventing an id for.
pub async fn store_region_settings(
    pool: &Pool,
    settings: &RegionSettings,
) -> Result<(), ObjectError> {
    let stored = prepared(settings);
    let failed = |error: sqlx::Error| ObjectError::Store(error.to_string());
    if let Some(sqlite) = pool.sqlite() {
        store_sqlite(sqlite, &stored).await.map_err(failed)
    } else if let Some(mysql) = pool.mysql() {
        store_mysql(mysql, &stored).await.map_err(failed)
    } else if let Some(postgres) = pool.postgres() {
        store_postgres(postgres, &stored).await.map_err(failed)
    } else {
        Err(ObjectError::Store(
            "connection is not SQLite, MySQL or PostgreSQL".to_owned(),
        ))
    }
}

/// [`store_region_settings`] for a caller that does not hold a pool: open the
/// store, store the row and close it, the way [`open_region_settings`] reads.
/// The `Save()` of a region-info write (Q616) runs once per viewer request,
/// so a pool per write costs nothing the write is not already paying for.
pub async fn store_region_settings_on(
    connection: &str,
    kind: ObjectStoreKind,
    settings: &RegionSettings,
) -> Result<(), ObjectError> {
    let backend = match kind {
        ObjectStoreKind::Sqlite => Backend::Sqlite,
        ObjectStoreKind::Mysql => Backend::Mysql,
        ObjectStoreKind::Postgres => Backend::Postgres,
    };
    let pool = Pool::open(backend, connection, &["RegionStore"])
        .await
        .map_err(|error| ObjectError::Store(error.to_string()))?;
    let result = store_region_settings(&pool, settings).await;
    pool.close().await;
    result
}

/// The values the C# `RegionSettings` properties hold for this struct. The
/// classic texture setter substitutes the shipped default for a zero texture
/// (`RegionSettings.cs` 227–255); the PBR setters do not. The elevation,
/// water and limit setters clamp through `Utils.Clamp`, which ranks a NaN
/// above every value and so stores the maximum. `SunVector`, `FixedSun` and
/// `SunPosition` are inert properties whose getters are constants
/// (`RegionSettings.cs` 377–407), so Pin stores those whatever a legacy row
/// kept. The spawn list is bounded like a read, `region.spawn-points`.
fn prepared(settings: &RegionSettings) -> RegionSettings {
    let mut stored = settings.clone();
    for (id, default) in stored.terrain_textures.iter_mut().zip(DEFAULT_TEXTURES) {
        if id.is_nil() {
            *id = Uuid::from_u128(default);
        }
    }
    stored.terrain_start_heights = stored
        .terrain_start_heights
        .map(|height| clamp_csharp(height, MIN_TERRAIN, MAX_TERRAIN));
    stored.terrain_height_ranges = stored
        .terrain_height_ranges
        .map(|height| clamp_csharp(height, MIN_TERRAIN, MAX_TERRAIN));
    stored.water_height = clamp_csharp(stored.water_height, MIN_WATER, MAX_WATER);
    stored.terrain_raise_limit = clamp_csharp(stored.terrain_raise_limit, 0.0, 200.0);
    stored.terrain_lower_limit = clamp_csharp(stored.terrain_lower_limit, -200.0, 0.0);
    stored.sun_vector = [0.0; 3];
    stored.fixed_sun = false;
    stored.sun_position = 0.0;
    stored.spawn_points = bound_spawns(stored.spawn_points);
    stored
}

/// `Utils.Clamp` (`Util.cs` 644): above the maximum returns the maximum,
/// below the minimum returns the minimum. .NET's `Double.CompareTo` ranks a
/// NaN above every value, so a NaN returns the maximum. The OAR settings
/// load applies the same comparison through the property setters.
pub(crate) fn clamp_csharp(value: f64, min: f64, max: f64) -> f64 {
    if value.is_nan() {
        return max;
    }
    if value > max {
        max
    } else if value < min {
        min
    } else {
        value
    }
}

fn bit(value: bool) -> i32 {
    i32::from(value)
}

/// `fillRegionSettingsRow` updates the found row or adds a new one; every
/// column of the SQLite table is in that fill, so one upsert leaves the same
/// cells on both paths. Then `StoreSpawnPoints`: the region's rows go, and
/// the list goes in, in order.
const SQLITE_STORE_SETTINGS: &str = "INSERT INTO regionsettings (
regionUUID, block_terraform, block_fly, allow_damage, restrict_pushing,
allow_land_resell, allow_land_join_divide, block_show_in_search,
agent_limit, object_bonus, maturity, disable_scripts, disable_collisions,
disable_physics, terrain_texture_1, terrain_texture_2, terrain_texture_3,
terrain_texture_4, TerrainPBR1, TerrainPBR2, TerrainPBR3, TerrainPBR4,
elevation_1_nw, elevation_2_nw, elevation_1_ne, elevation_2_ne,
elevation_1_se, elevation_2_se, elevation_1_sw, elevation_2_sw,
water_height, terrain_raise_limit, terrain_lower_limit, use_estate_sun,
fixed_sun, sun_position, sandbox, covenant, covenant_datetime,
sunvectorx, sunvectory, sunvectorz, map_tile_ID, TelehubObject,
parcel_tile_ID, block_search, casino, cacheID)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30,
?31, ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42, ?43, ?44, ?45,
?46, ?47, ?48)
ON CONFLICT(regionUUID) DO UPDATE SET
block_terraform = excluded.block_terraform, block_fly = excluded.block_fly,
allow_damage = excluded.allow_damage, restrict_pushing = excluded.restrict_pushing,
allow_land_resell = excluded.allow_land_resell,
allow_land_join_divide = excluded.allow_land_join_divide,
block_show_in_search = excluded.block_show_in_search,
agent_limit = excluded.agent_limit, object_bonus = excluded.object_bonus,
maturity = excluded.maturity, disable_scripts = excluded.disable_scripts,
disable_collisions = excluded.disable_collisions,
disable_physics = excluded.disable_physics,
terrain_texture_1 = excluded.terrain_texture_1,
terrain_texture_2 = excluded.terrain_texture_2,
terrain_texture_3 = excluded.terrain_texture_3,
terrain_texture_4 = excluded.terrain_texture_4,
TerrainPBR1 = excluded.TerrainPBR1, TerrainPBR2 = excluded.TerrainPBR2,
TerrainPBR3 = excluded.TerrainPBR3, TerrainPBR4 = excluded.TerrainPBR4,
elevation_1_nw = excluded.elevation_1_nw,
elevation_2_nw = excluded.elevation_2_nw, elevation_1_ne = excluded.elevation_1_ne,
elevation_2_ne = excluded.elevation_2_ne, elevation_1_se = excluded.elevation_1_se,
elevation_2_se = excluded.elevation_2_se, elevation_1_sw = excluded.elevation_1_sw,
elevation_2_sw = excluded.elevation_2_sw, water_height = excluded.water_height,
terrain_raise_limit = excluded.terrain_raise_limit,
terrain_lower_limit = excluded.terrain_lower_limit,
use_estate_sun = excluded.use_estate_sun, fixed_sun = excluded.fixed_sun,
sun_position = excluded.sun_position, sandbox = excluded.sandbox,
covenant = excluded.covenant, covenant_datetime = excluded.covenant_datetime,
sunvectorx = excluded.sunvectorx, sunvectory = excluded.sunvectory,
sunvectorz = excluded.sunvectorz, map_tile_ID = excluded.map_tile_ID,
TelehubObject = excluded.TelehubObject, parcel_tile_ID = excluded.parcel_tile_ID,
block_search = excluded.block_search, casino = excluded.casino,
cacheID = excluded.cacheID";

async fn store_sqlite(
    sqlite: &sqlx::SqlitePool,
    stored: &RegionSettings,
) -> Result<(), sqlx::Error> {
    let id = stored.region_id.as_hyphenated().to_string();
    let cache = stored
        .cache_id
        .map(|cache_id| cache_id.as_hyphenated().to_string());
    let mut tx = sqlite.begin().await?;
    sqlx::query(SQLITE_STORE_SETTINGS)
        .bind(&id)
        .bind(bit(stored.block_terraform))
        .bind(bit(stored.block_fly))
        .bind(bit(stored.allow_damage))
        .bind(bit(stored.restrict_pushing))
        .bind(bit(stored.allow_land_resell))
        .bind(bit(stored.allow_land_join_divide))
        .bind(bit(stored.block_show_in_search))
        .bind(stored.agent_limit)
        .bind(stored.object_bonus)
        .bind(stored.maturity)
        .bind(bit(stored.disable_scripts))
        .bind(bit(stored.disable_collisions))
        .bind(bit(stored.disable_physics))
        .bind(stored.terrain_textures[0].as_hyphenated().to_string())
        .bind(stored.terrain_textures[1].as_hyphenated().to_string())
        .bind(stored.terrain_textures[2].as_hyphenated().to_string())
        .bind(stored.terrain_textures[3].as_hyphenated().to_string())
        .bind(stored.terrain_pbr[0].as_hyphenated().to_string())
        .bind(stored.terrain_pbr[1].as_hyphenated().to_string())
        .bind(stored.terrain_pbr[2].as_hyphenated().to_string())
        .bind(stored.terrain_pbr[3].as_hyphenated().to_string())
        // The elevation columns interleave NW, NE, SE, SW in the C# column
        // list; the struct keeps wire order SW, NW, SE, NE.
        .bind(stored.terrain_start_heights[1])
        .bind(stored.terrain_height_ranges[1])
        .bind(stored.terrain_start_heights[3])
        .bind(stored.terrain_height_ranges[3])
        .bind(stored.terrain_start_heights[2])
        .bind(stored.terrain_height_ranges[2])
        .bind(stored.terrain_start_heights[0])
        .bind(stored.terrain_height_ranges[0])
        .bind(stored.water_height)
        .bind(stored.terrain_raise_limit)
        .bind(stored.terrain_lower_limit)
        .bind(bit(stored.use_estate_sun))
        .bind(bit(stored.fixed_sun))
        .bind(stored.sun_position)
        .bind(bit(stored.sandbox))
        .bind(stored.covenant.as_hyphenated().to_string())
        .bind(stored.covenant_datetime)
        .bind(stored.sun_vector[0])
        .bind(stored.sun_vector[1])
        .bind(stored.sun_vector[2])
        .bind(stored.map_tile_id.as_hyphenated().to_string())
        .bind(stored.telehub_object.as_hyphenated().to_string())
        .bind(stored.parcel_tile_id.as_hyphenated().to_string())
        .bind(bit(stored.god_block_search))
        .bind(bit(stored.casino))
        .bind(cache.as_deref())
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM spawn_points WHERE RegionID = ?1")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    for point in &stored.spawn_points {
        sqlx::query(
            "INSERT INTO spawn_points (RegionID, Yaw, Pitch, Distance) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(&id)
        .bind(f64::from(point.yaw))
        .bind(f64::from(point.pitch))
        .bind(f64::from(point.distance))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// `StoreRegionSettings` on MySQL: the `REPLACE INTO` of
/// `FillRegionSettingsCommand` (`MySQLSimulationData.cs` 953 and 1824), then
/// `SaveSpawnPoints` (2182). The column list is C#'s, including
/// `loaded_creation_datetime` and `loaded_creation_id`, which the SQLite
/// table does not have.
const MYSQL_STORE_SETTINGS: &str = "REPLACE INTO regionsettings (regionUUID, \
block_terraform, block_fly, allow_damage, restrict_pushing, allow_land_resell, \
allow_land_join_divide, block_show_in_search, agent_limit, object_bonus, maturity, \
disable_scripts, disable_collisions, disable_physics, terrain_texture_1, \
terrain_texture_2, terrain_texture_3, terrain_texture_4, elevation_1_nw, \
elevation_2_nw, elevation_1_ne, elevation_2_ne, elevation_1_se, elevation_2_se, \
elevation_1_sw, elevation_2_sw, water_height, terrain_raise_limit, \
terrain_lower_limit, use_estate_sun, fixed_sun, sun_position, covenant, \
covenant_datetime, Sandbox, sunvectorx, sunvectory, sunvectorz, \
loaded_creation_datetime, loaded_creation_id, map_tile_ID, block_search, casino, \
TelehubObject, parcel_tile_ID, cacheID, TerrainPBR1, TerrainPBR2, TerrainPBR3, \
TerrainPBR4) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
?, ?, ?, ?, ?)";

async fn store_mysql(
    mysql: &sqlx::mysql::MySqlPool,
    stored: &RegionSettings,
) -> Result<(), sqlx::Error> {
    let id = stored.region_id.as_hyphenated().to_string();
    let cache = stored
        .cache_id
        .map(|cache_id| cache_id.as_hyphenated().to_string());
    let mut tx = mysql.begin().await?;
    sqlx::query(MYSQL_STORE_SETTINGS)
        .bind(&id)
        .bind(bit(stored.block_terraform))
        .bind(bit(stored.block_fly))
        .bind(bit(stored.allow_damage))
        .bind(bit(stored.restrict_pushing))
        .bind(bit(stored.allow_land_resell))
        .bind(bit(stored.allow_land_join_divide))
        .bind(bit(stored.block_show_in_search))
        .bind(stored.agent_limit)
        .bind(stored.object_bonus)
        .bind(stored.maturity)
        .bind(bit(stored.disable_scripts))
        .bind(bit(stored.disable_collisions))
        .bind(bit(stored.disable_physics))
        .bind(stored.terrain_textures[0].as_hyphenated().to_string())
        .bind(stored.terrain_textures[1].as_hyphenated().to_string())
        .bind(stored.terrain_textures[2].as_hyphenated().to_string())
        .bind(stored.terrain_textures[3].as_hyphenated().to_string())
        // The elevation columns interleave NW, NE, SE, SW in the C# column
        // list; the struct keeps wire order SW, NW, SE, NE.
        .bind(stored.terrain_start_heights[1])
        .bind(stored.terrain_height_ranges[1])
        .bind(stored.terrain_start_heights[3])
        .bind(stored.terrain_height_ranges[3])
        .bind(stored.terrain_start_heights[2])
        .bind(stored.terrain_height_ranges[2])
        .bind(stored.terrain_start_heights[0])
        .bind(stored.terrain_height_ranges[0])
        .bind(stored.water_height)
        .bind(stored.terrain_raise_limit)
        .bind(stored.terrain_lower_limit)
        .bind(bit(stored.use_estate_sun))
        .bind(bit(stored.fixed_sun))
        .bind(stored.sun_position)
        .bind(stored.covenant.as_hyphenated().to_string())
        .bind(stored.covenant_datetime)
        .bind(bit(stored.sandbox))
        .bind(stored.sun_vector[0])
        .bind(stored.sun_vector[1])
        .bind(stored.sun_vector[2])
        .bind(stored.loaded_creation_datetime)
        .bind(&stored.loaded_creation_id)
        .bind(stored.map_tile_id.as_hyphenated().to_string())
        .bind(bit(stored.god_block_search))
        .bind(bit(stored.casino))
        .bind(stored.telehub_object.as_hyphenated().to_string())
        .bind(stored.parcel_tile_id.as_hyphenated().to_string())
        .bind(cache.as_deref())
        .bind(stored.terrain_pbr[0].as_hyphenated().to_string())
        .bind(stored.terrain_pbr[1].as_hyphenated().to_string())
        .bind(stored.terrain_pbr[2].as_hyphenated().to_string())
        .bind(stored.terrain_pbr[3].as_hyphenated().to_string())
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM spawn_points WHERE RegionID = ?")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    for point in &stored.spawn_points {
        sqlx::query(
            "INSERT INTO spawn_points (RegionID, Yaw, Pitch, Distance) VALUES (?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(f64::from(point.yaw))
        .bind(f64::from(point.pitch))
        .bind(f64::from(point.distance))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// `StoreRegionSettings` on PostgreSQL: the `INSERT ... ON CONFLICT DO
/// UPDATE` of `PGSQLSimulationData.cs` 1000 with `CreateRegionSettingParameters`
/// (1638), then `SaveSpawnPoints` (2096). C# commits the upsert in its own
/// transaction and runs the spawn statements on further connections; Ferroan
/// runs all of them in one (D140, TB205). The `DO UPDATE` list is C#'s; every
/// column takes the inserted value, which is what `excluded` names.
const POSTGRES_STORE_SETTINGS: &str = "INSERT INTO regionsettings (\"regionUUID\", \
block_terraform, block_fly, allow_damage, restrict_pushing, allow_land_resell, \
allow_land_join_divide, block_show_in_search, agent_limit, object_bonus, maturity, \
disable_scripts, disable_collisions, disable_physics, terrain_texture_1, \
terrain_texture_2, terrain_texture_3, terrain_texture_4, elevation_1_nw, \
elevation_2_nw, elevation_1_ne, elevation_2_ne, elevation_1_se, elevation_2_se, \
elevation_1_sw, elevation_2_sw, water_height, terrain_raise_limit, \
terrain_lower_limit, use_estate_sun, fixed_sun, sun_position, covenant, \
covenant_datetime, \"Sandbox\", sunvectorx, sunvectory, sunvectorz, \
loaded_creation_datetime, loaded_creation_id, \"map_tile_ID\", block_search, casino, \
\"TelehubObject\", \"parcel_tile_ID\", \"cacheID\", \"TerrainPBR1\", \"TerrainPBR2\", \
\"TerrainPBR3\", \"TerrainPBR4\") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, \
$11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26, \
$27, $28, $29, $30, $31, $32, $33, $34, $35, $36, $37, $38, $39, $40, $41, $42, \
$43, $44, $45, $46, $47, $48, $49, $50) ON CONFLICT (\"regionUUID\") DO UPDATE SET \
\"regionUUID\" = excluded.\"regionUUID\", block_terraform = excluded.block_terraform, \
block_fly = excluded.block_fly, allow_damage = excluded.allow_damage, \
restrict_pushing = excluded.restrict_pushing, \
allow_land_resell = excluded.allow_land_resell, \
allow_land_join_divide = excluded.allow_land_join_divide, \
block_show_in_search = excluded.block_show_in_search, \
agent_limit = excluded.agent_limit, object_bonus = excluded.object_bonus, \
maturity = excluded.maturity, disable_scripts = excluded.disable_scripts, \
disable_collisions = excluded.disable_collisions, \
disable_physics = excluded.disable_physics, \
terrain_texture_1 = excluded.terrain_texture_1, \
terrain_texture_2 = excluded.terrain_texture_2, \
terrain_texture_3 = excluded.terrain_texture_3, \
terrain_texture_4 = excluded.terrain_texture_4, \
elevation_1_nw = excluded.elevation_1_nw, elevation_2_nw = excluded.elevation_2_nw, \
elevation_1_ne = excluded.elevation_1_ne, elevation_2_ne = excluded.elevation_2_ne, \
elevation_1_se = excluded.elevation_1_se, elevation_2_se = excluded.elevation_2_se, \
elevation_1_sw = excluded.elevation_1_sw, elevation_2_sw = excluded.elevation_2_sw, \
water_height = excluded.water_height, \
terrain_raise_limit = excluded.terrain_raise_limit, \
terrain_lower_limit = excluded.terrain_lower_limit, \
use_estate_sun = excluded.use_estate_sun, fixed_sun = excluded.fixed_sun, \
sun_position = excluded.sun_position, covenant = excluded.covenant, \
covenant_datetime = excluded.covenant_datetime, \"Sandbox\" = excluded.\"Sandbox\", \
sunvectorx = excluded.sunvectorx, sunvectory = excluded.sunvectory, \
sunvectorz = excluded.sunvectorz, \
loaded_creation_datetime = excluded.loaded_creation_datetime, \
loaded_creation_id = excluded.loaded_creation_id, \
\"map_tile_ID\" = excluded.\"map_tile_ID\", block_search = excluded.block_search, \
casino = excluded.casino, \"TelehubObject\" = excluded.\"TelehubObject\", \
\"parcel_tile_ID\" = excluded.\"parcel_tile_ID\", \"cacheID\" = excluded.\"cacheID\", \
\"TerrainPBR1\" = excluded.\"TerrainPBR1\", \"TerrainPBR2\" = excluded.\"TerrainPBR2\", \
\"TerrainPBR3\" = excluded.\"TerrainPBR3\", \"TerrainPBR4\" = excluded.\"TerrainPBR4\"";

async fn store_postgres(
    postgres: &sqlx::postgres::PgPool,
    stored: &RegionSettings,
) -> Result<(), sqlx::Error> {
    let cache = stored.cache_id;
    let mut tx = postgres.begin().await?;
    sqlx::query(POSTGRES_STORE_SETTINGS)
        .bind(stored.region_id)
        .bind(stored.block_terraform)
        .bind(stored.block_fly)
        .bind(stored.allow_damage)
        .bind(stored.restrict_pushing)
        .bind(stored.allow_land_resell)
        .bind(stored.allow_land_join_divide)
        .bind(stored.block_show_in_search)
        .bind(stored.agent_limit)
        .bind(stored.object_bonus)
        .bind(stored.maturity)
        .bind(stored.disable_scripts)
        .bind(stored.disable_collisions)
        .bind(stored.disable_physics)
        .bind(stored.terrain_textures[0])
        .bind(stored.terrain_textures[1])
        .bind(stored.terrain_textures[2])
        .bind(stored.terrain_textures[3])
        // The elevation columns interleave NW, NE, SE, SW in the C# column
        // list; the struct keeps wire order SW, NW, SE, NE.
        .bind(stored.terrain_start_heights[1])
        .bind(stored.terrain_height_ranges[1])
        .bind(stored.terrain_start_heights[3])
        .bind(stored.terrain_height_ranges[3])
        .bind(stored.terrain_start_heights[2])
        .bind(stored.terrain_height_ranges[2])
        .bind(stored.terrain_start_heights[0])
        .bind(stored.terrain_height_ranges[0])
        .bind(stored.water_height)
        .bind(stored.terrain_raise_limit)
        .bind(stored.terrain_lower_limit)
        .bind(stored.use_estate_sun)
        .bind(stored.fixed_sun)
        .bind(stored.sun_position)
        .bind(stored.covenant)
        .bind(stored.covenant_datetime)
        .bind(stored.sandbox)
        .bind(stored.sun_vector[0])
        .bind(stored.sun_vector[1])
        .bind(stored.sun_vector[2])
        .bind(stored.loaded_creation_datetime)
        .bind(&stored.loaded_creation_id)
        .bind(stored.map_tile_id.as_hyphenated().to_string())
        .bind(stored.god_block_search)
        .bind(stored.casino)
        .bind(stored.telehub_object)
        .bind(stored.parcel_tile_id)
        .bind(cache)
        .bind(stored.terrain_pbr[0])
        .bind(stored.terrain_pbr[1])
        .bind(stored.terrain_pbr[2])
        .bind(stored.terrain_pbr[3])
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM spawn_points WHERE \"RegionUUID\" = $1")
        .bind(stored.region_id)
        .execute(&mut *tx)
        .await?;
    for point in &stored.spawn_points {
        sqlx::query("INSERT INTO spawn_points (\"RegionUUID\", \"Yaw\", \"Pitch\", \"Distance\") VALUES ($1, $2, $3, $4)")
            .bind(stored.region_id)
            .bind(f64::from(point.yaw))
            .bind(f64::from(point.pitch))
            .bind(f64::from(point.distance))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

fn fill_terrain_defaults(mut settings: RegionSettings) -> RegionSettings {
    if !needs_terrain_save(&settings) {
        return settings;
    }
    for (id, default) in settings.terrain_textures.iter_mut().zip(DEFAULT_TEXTURES) {
        if id.is_nil() {
            *id = Uuid::from_u128(default);
        }
    }
    if settings.terrain_pbr.iter().all(Uuid::is_nil) {
        settings.terrain_pbr = settings.terrain_textures;
    }
    settings
}

fn read_any_row(
    row: &impl crate::row_cell::CellRow,
    region: Uuid,
) -> Result<RegionSettings, ObjectError> {
    let textures = [
        any_uuid(row, "terrain_texture_1")?,
        any_uuid(row, "terrain_texture_2")?,
        any_uuid(row, "terrain_texture_3")?,
        any_uuid(row, "terrain_texture_4")?,
    ];
    let pbr = [
        any_uuid(row, "terrain_pbr_1")?,
        any_uuid(row, "terrain_pbr_2")?,
        any_uuid(row, "terrain_pbr_3")?,
        any_uuid(row, "terrain_pbr_4")?,
    ];
    Ok(RegionSettings {
        region_id: region,
        block_terraform: any_flag(row, "block_terraform", false)?,
        block_fly: any_flag(row, "block_fly", false)?,
        allow_damage: any_flag(row, "allow_damage", false)?,
        restrict_pushing: any_flag(row, "restrict_pushing", false)?,
        allow_land_resell: any_flag(row, "allow_land_resell", true)?,
        allow_land_join_divide: any_flag(row, "allow_land_join_divide", true)?,
        block_show_in_search: any_flag(row, "block_show_in_search", false)?,
        agent_limit: any_integer(row, "agent_limit", 40)?,
        object_bonus: any_number(row, "object_bonus", 1.0)?,
        maturity: any_integer(row, "maturity", 0)?,
        disable_scripts: any_flag(row, "disable_scripts", false)?,
        disable_collisions: any_flag(row, "disable_collisions", false)?,
        disable_physics: any_flag(row, "disable_physics", false)?,
        terrain_textures: textures,
        terrain_pbr: pbr,
        terrain_start_heights: [
            any_clamped(row, "elevation_1_sw", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
            any_clamped(row, "elevation_1_nw", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
            any_clamped(row, "elevation_1_se", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
            any_clamped(row, "elevation_1_ne", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
        ],
        terrain_height_ranges: [
            any_clamped(row, "elevation_2_sw", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
            any_clamped(row, "elevation_2_nw", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
            any_clamped(row, "elevation_2_se", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
            any_clamped(row, "elevation_2_ne", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
        ],
        water_height: any_clamped(row, "water_height", 20.0, MIN_WATER, MAX_WATER)?,
        terrain_raise_limit: any_clamped(row, "terrain_raise_limit", 100.0, 0.0, 200.0)?,
        terrain_lower_limit: any_clamped(row, "terrain_lower_limit", -100.0, -200.0, 0.0)?,
        use_estate_sun: any_flag(row, "use_estate_sun", true)?,
        sandbox: any_flag(row, "sandbox", false)?,
        sun_vector: [
            any_number(row, "sunvectorx", 0.0)?,
            any_number(row, "sunvectory", 0.0)?,
            any_number(row, "sunvectorz", 0.0)?,
        ],
        fixed_sun: false,
        sun_position: any_number(row, "sun_position", 0.0)?,
        covenant: any_uuid(row, "covenant")?,
        covenant_datetime: any_integer(row, "covenant_datetime", 0)?,
        loaded_creation_datetime: any_integer(row, "loaded_creation_datetime", 0)?,
        loaded_creation_id: any_loaded_creation_id(row)?,
        map_tile_id: any_uuid(row, "map_tile_id")?,
        telehub_object: any_uuid(row, "telehub_object")?,
        parcel_tile_id: any_uuid(row, "parcel_tile_id")?,
        god_block_search: any_flag(row, "block_search", false)?,
        casino: any_flag(row, "casino", false)?,
        cache_id: any_cache_id(row)?,
        spawn_points: Vec::new(),
    })
}

fn read_any_spawn(row: &impl crate::row_cell::CellRow) -> Result<SpawnPoint, ObjectError> {
    Ok(SpawnPoint {
        yaw: finite_f32(any_number(row, "yaw", 0.0)?),
        pitch: finite_f32(any_number(row, "pitch", 0.0)?),
        distance: finite_f32(any_number(row, "distance", 0.0)?),
    })
}

fn any_cell(
    row: &impl crate::row_cell::CellRow,
    name: &str,
) -> Result<crate::row_cell::Cell, ObjectError> {
    row.read_cell(name).map_err(ObjectError::Store)
}

fn any_flag(
    row: &impl crate::row_cell::CellRow,
    name: &str,
    default: bool,
) -> Result<bool, ObjectError> {
    Ok(match any_cell(row, name)? {
        crate::row_cell::Cell::Missing => return Err(missing(name)),
        crate::row_cell::Cell::Null => {
            warn_default(name);
            default
        }
        crate::row_cell::Cell::Int(value) => value != 0,
        crate::row_cell::Cell::Float(value) => value != 0.0,
        crate::row_cell::Cell::Bool(value) => value,
        crate::row_cell::Cell::Text(text) if truthy(&text) => true,
        crate::row_cell::Cell::Text(text) if falsy(&text) => false,
        crate::row_cell::Cell::Text(_) | crate::row_cell::Cell::Bytes(_) => {
            warn_default(name);
            default
        }
    })
}

fn any_number(
    row: &impl crate::row_cell::CellRow,
    name: &str,
    default: f64,
) -> Result<f64, ObjectError> {
    Ok(match any_cell(row, name)? {
        crate::row_cell::Cell::Missing => return Err(missing(name)),
        crate::row_cell::Cell::Null => {
            warn_default(name);
            default
        }
        crate::row_cell::Cell::Int(value) => value as f64,
        crate::row_cell::Cell::Float(value) => value,
        crate::row_cell::Cell::Bool(value) => {
            if value {
                1.0
            } else {
                0.0
            }
        }
        crate::row_cell::Cell::Text(text) => text.trim().parse::<f64>().unwrap_or_else(|_| {
            warn_default(name);
            default
        }),
        crate::row_cell::Cell::Bytes(_) => {
            warn_default(name);
            default
        }
    })
}

fn any_clamped(
    row: &impl crate::row_cell::CellRow,
    name: &str,
    default: f64,
    min: f64,
    max: f64,
) -> Result<f64, ObjectError> {
    Ok(any_number(row, name, default)?.clamp(min, max))
}

fn any_integer(
    row: &impl crate::row_cell::CellRow,
    name: &str,
    default: i32,
) -> Result<i32, ObjectError> {
    let value = any_number(row, name, f64::from(default))?;
    if value.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value) {
        Ok(value as i32)
    } else {
        warn_default(name);
        Ok(default)
    }
}

fn any_uuid(row: &impl crate::row_cell::CellRow, name: &str) -> Result<Uuid, ObjectError> {
    Ok(match any_cell(row, name)? {
        crate::row_cell::Cell::Missing => return Err(missing(name)),
        crate::row_cell::Cell::Text(text) => match text.trim().parse::<Uuid>() {
            Ok(id) => id,
            Err(_) => {
                warn_default(name);
                Uuid::nil()
            }
        },
        crate::row_cell::Cell::Null
        | crate::row_cell::Cell::Int(_)
        | crate::row_cell::Cell::Float(_)
        | crate::row_cell::Cell::Bool(_)
        | crate::row_cell::Cell::Bytes(_) => {
            warn_default(name);
            Uuid::nil()
        }
    })
}

fn any_cache_id(row: &impl crate::row_cell::CellRow) -> Result<Option<Uuid>, ObjectError> {
    Ok(match any_cell(row, "cache_id")? {
        crate::row_cell::Cell::Missing => return Err(missing("cacheID")),
        crate::row_cell::Cell::Null => None,
        crate::row_cell::Cell::Text(text) => match text.trim().parse::<Uuid>() {
            Ok(id) => Some(id),
            Err(_) => {
                log::warn!("region settings cacheID could not be read");
                None
            }
        },
        crate::row_cell::Cell::Int(_)
        | crate::row_cell::Cell::Float(_)
        | crate::row_cell::Cell::Bool(_)
        | crate::row_cell::Cell::Bytes(_) => {
            log::warn!("region settings cacheID could not be read");
            None
        }
    })
}

fn needs_terrain_save(settings: &RegionSettings) -> bool {
    settings.terrain_textures.iter().any(Uuid::is_nil)
        || settings.terrain_pbr.iter().all(Uuid::is_nil)
}

/// `BuildRegionSettings` maps a NULL `loaded_creation_id` to the empty string
/// and casts any other cell; a missing column or a non-text cell is the same
/// cast failure and stops the load as an error.
fn any_loaded_creation_id(row: &impl crate::row_cell::CellRow) -> Result<String, ObjectError> {
    match any_cell(row, "loaded_creation_id")? {
        crate::row_cell::Cell::Missing => Err(missing("loaded_creation_id")),
        crate::row_cell::Cell::Null => Ok(String::new()),
        crate::row_cell::Cell::Text(text) => Ok(text),
        crate::row_cell::Cell::Int(_)
        | crate::row_cell::Cell::Float(_)
        | crate::row_cell::Cell::Bool(_)
        | crate::row_cell::Cell::Bytes(_) => Err(ObjectError::Store(
            "region settings loaded_creation_id is not text".to_owned(),
        )),
    }
}

async fn resolve_terrain_settings(
    sqlite: &sqlx::SqlitePool,
    stored: RegionSettings,
) -> Result<RegionSettings, ObjectError> {
    if !needs_terrain_save(&stored) {
        return Ok(stored);
    }

    // Another opener or editor may have repaired the row since the first read.
    let region = stored.region_id;
    let wanted = region.to_string();
    let mut tx = sqlite
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(store_error)?;
    let row = sqlx::query(SETTINGS_SQL)
        .bind(&wanted)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
    let mut current = read_settings_row(&row, region)?;
    if needs_terrain_save(&current) {
        for (id, default) in current.terrain_textures.iter_mut().zip(DEFAULT_TEXTURES) {
            if id.is_nil() {
                *id = Uuid::from_u128(default);
            }
        }
        let pbr_columns = if current.terrain_pbr.iter().all(Uuid::is_nil) {
            current.terrain_pbr = current.terrain_textures;
            ", TerrainPBR1=?1, TerrainPBR2=?2, TerrainPBR3=?3, TerrainPBR4=?4"
        } else {
            ""
        };
        let update = format!("UPDATE regionsettings SET terrain_texture_1=?1, terrain_texture_2=?2,
            terrain_texture_3=?3, terrain_texture_4=?4, cacheID=?5{pbr_columns} WHERE regionUUID=?6");
        let ids = current.terrain_textures.map(|id| id.to_string());
        let cache_id = current.cache_id.unwrap_or_else(Uuid::new_v4);
        sqlx::query(&update)
            .bind(&ids[0])
            .bind(&ids[1])
            .bind(&ids[2])
            .bind(&ids[3])
            .bind(cache_id.to_string())
            .bind(&wanted)
            .execute(&mut *tx)
            .await
            .map_err(store_error)?;
        current.cache_id = Some(cache_id);
    }
    tx.commit().await.map_err(store_error)?;
    Ok(current)
}

async fn insert_default_settings(
    sqlite: &sqlx::SqlitePool,
    wanted: &str,
) -> Result<sqlx::sqlite::SqliteRow, ObjectError> {
    // Concurrent first opens must agree on the id chosen by the winner.
    let mut tx = sqlite.begin().await.map_err(store_error)?;
    let textures = DEFAULT_TEXTURES.map(|id| Uuid::from_u128(id).to_string());
    let inserted = sqlx::query(INSERT_DEFAULTS)
        .bind(wanted)
        .bind(Uuid::new_v4().to_string())
        .bind(&textures[0])
        .bind(&textures[1])
        .bind(&textures[2])
        .bind(&textures[3])
        .bind(Uuid::nil().to_string())
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
    if inserted.rows_affected() == 1 {
        sqlx::query("DELETE FROM spawn_points WHERE RegionID = ?")
            .bind(wanted)
            .execute(&mut *tx)
            .await
            .map_err(store_error)?;
    }
    let row = sqlx::query(SETTINGS_SQL)
        .bind(wanted)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
    tx.commit().await.map_err(store_error)?;
    Ok(row)
}

fn store_error(error: sqlx::Error) -> ObjectError {
    ObjectError::Store(error.to_string())
}

// RegionSettings defaults after scene startup, including resolved terrain textures.
const INSERT_DEFAULTS: &str = "INSERT INTO regionsettings (
regionUUID, cacheID, block_terraform, block_fly, allow_damage, restrict_pushing,
allow_land_resell, allow_land_join_divide, block_show_in_search, agent_limit, object_bonus,
maturity, disable_scripts, disable_collisions, disable_physics,
terrain_texture_1, terrain_texture_2, terrain_texture_3, terrain_texture_4,
TerrainPBR1, TerrainPBR2, TerrainPBR3, TerrainPBR4,
elevation_1_nw, elevation_2_nw, elevation_1_ne, elevation_2_ne,
elevation_1_se, elevation_2_se, elevation_1_sw, elevation_2_sw,
water_height, terrain_raise_limit, terrain_lower_limit, use_estate_sun,
fixed_sun, sun_position, sandbox, covenant)
VALUES (?1, ?2, 0,0,0,0, 1,1,0,40,1, 0,0,0,0, ?3,?4,?5,?6, ?3,?4,?5,?6,
10,60,10,60,10,60,10,60,20,100,-100,1,0,0,0,?7)
ON CONFLICT(regionUUID) DO NOTHING";

const SETTINGS_SQL: &str = "\
SELECT regionUUID AS region_uuid, block_terraform, block_fly, allow_damage, \
restrict_pushing, allow_land_resell, allow_land_join_divide, block_show_in_search, \
agent_limit, object_bonus, maturity, disable_scripts, disable_collisions, \
disable_physics, terrain_texture_1, terrain_texture_2, terrain_texture_3, \
terrain_texture_4, TerrainPBR1 AS terrain_pbr_1, TerrainPBR2 AS terrain_pbr_2, \
TerrainPBR3 AS terrain_pbr_3, TerrainPBR4 AS terrain_pbr_4, \
elevation_1_sw, elevation_1_nw, elevation_1_se, elevation_1_ne, \
elevation_2_sw, elevation_2_nw, elevation_2_se, elevation_2_ne, \
water_height, terrain_raise_limit, terrain_lower_limit, use_estate_sun, sandbox, \
sunvectorx, sunvectory, sunvectorz, fixed_sun, sun_position, covenant, \
covenant_datetime, map_tile_ID AS map_tile_id, TelehubObject AS telehub_object, \
parcel_tile_ID AS parcel_tile_id, block_search, casino, cacheID AS cache_id \
FROM regionsettings WHERE regionUUID = ?1 LIMIT 1";

const SPAWN_SQL: &str = "\
SELECT Yaw AS yaw, Pitch AS pitch, Distance AS distance \
FROM spawn_points WHERE RegionID = ?1 ORDER BY rowid LIMIT ?2";

fn bound_spawns<T>(mut rows: Vec<T>) -> Vec<T> {
    let observed = rows.len() as u64;
    let configured = MAX_SPAWN_POINTS as u64;
    if observed > configured {
        ferroan_diag::hit(&Hit {
            id: REGION_SPAWN_POINTS,
            kind: Kind::Hard,
            configured,
            observed,
            action: Action::Truncate,
            route: "region",
            agent_id: None,
        });
        rows.truncate(configured as usize);
    }
    rows
}

fn read_settings_row(
    row: &sqlx::sqlite::SqliteRow,
    region: Uuid,
) -> Result<RegionSettings, ObjectError> {
    let textures = [
        uuid_cell(row, "terrain_texture_1")?,
        uuid_cell(row, "terrain_texture_2")?,
        uuid_cell(row, "terrain_texture_3")?,
        uuid_cell(row, "terrain_texture_4")?,
    ];
    let pbr = [
        uuid_cell(row, "terrain_pbr_1")?,
        uuid_cell(row, "terrain_pbr_2")?,
        uuid_cell(row, "terrain_pbr_3")?,
        uuid_cell(row, "terrain_pbr_4")?,
    ];
    Ok(RegionSettings {
        region_id: region,
        block_terraform: flag(row, "block_terraform", false)?,
        block_fly: flag(row, "block_fly", false)?,
        allow_damage: flag(row, "allow_damage", false)?,
        restrict_pushing: flag(row, "restrict_pushing", false)?,
        allow_land_resell: flag(row, "allow_land_resell", true)?,
        allow_land_join_divide: flag(row, "allow_land_join_divide", true)?,
        block_show_in_search: flag(row, "block_show_in_search", false)?,
        agent_limit: integer(row, "agent_limit", 40)?,
        object_bonus: number(row, "object_bonus", 1.0)?,
        maturity: integer(row, "maturity", 0)?,
        disable_scripts: flag(row, "disable_scripts", false)?,
        disable_collisions: flag(row, "disable_collisions", false)?,
        disable_physics: flag(row, "disable_physics", false)?,
        terrain_textures: textures,
        terrain_pbr: pbr,
        terrain_start_heights: [
            clamped(row, "elevation_1_sw", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
            clamped(row, "elevation_1_nw", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
            clamped(row, "elevation_1_se", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
            clamped(row, "elevation_1_ne", 10.0, MIN_TERRAIN, MAX_TERRAIN)?,
        ],
        terrain_height_ranges: [
            clamped(row, "elevation_2_sw", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
            clamped(row, "elevation_2_nw", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
            clamped(row, "elevation_2_se", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
            clamped(row, "elevation_2_ne", 60.0, MIN_TERRAIN, MAX_TERRAIN)?,
        ],
        water_height: clamped(row, "water_height", 20.0, MIN_WATER, MAX_WATER)?,
        terrain_raise_limit: clamped(row, "terrain_raise_limit", 100.0, 0.0, 200.0)?,
        terrain_lower_limit: clamped(row, "terrain_lower_limit", -100.0, -200.0, 0.0)?,
        use_estate_sun: flag(row, "use_estate_sun", true)?,
        sandbox: flag(row, "sandbox", false)?,
        sun_vector: [
            number(row, "sunvectorx", 0.0)?,
            number(row, "sunvectory", 0.0)?,
            number(row, "sunvectorz", 0.0)?,
        ],
        fixed_sun: false,
        sun_position: number(row, "sun_position", 0.0)?,
        covenant: uuid_cell(row, "covenant")?,
        covenant_datetime: integer(row, "covenant_datetime", 0)?,
        // The SQLite table has no loaded_creation columns and C#'s
        // buildRegionSettings leaves the fresh object's fields: 0 and null,
        // which the empty string mirrors (the writer never stores them here).
        loaded_creation_datetime: 0,
        loaded_creation_id: String::new(),
        map_tile_id: uuid_cell(row, "map_tile_id")?,
        telehub_object: uuid_cell(row, "telehub_object")?,
        parcel_tile_id: uuid_cell(row, "parcel_tile_id")?,
        god_block_search: flag(row, "block_search", false)?,
        casino: flag(row, "casino", false)?,
        cache_id: cache_id(row)?,
        spawn_points: Vec::new(),
    })
}

fn read_spawn(row: &sqlx::sqlite::SqliteRow) -> Result<SpawnPoint, ObjectError> {
    Ok(SpawnPoint {
        yaw: finite_f32(number(row, "yaw", 0.0)?),
        pitch: finite_f32(number(row, "pitch", 0.0)?),
        distance: finite_f32(number(row, "distance", 0.0)?),
    })
}

fn finite_f32(value: f64) -> f32 {
    let narrow = value as f32;
    if narrow.is_finite() { narrow } else { 0.0 }
}

fn flag(row: &sqlx::sqlite::SqliteRow, name: &str, default: bool) -> Result<bool, ObjectError> {
    Ok(match cell(row, name)? {
        Cell::Missing => return Err(missing(name)),
        Cell::Null => {
            warn_default(name);
            default
        }
        Cell::Int(value) => value != 0,
        Cell::Float(value) => value != 0.0,
        Cell::Bool(value) => value,
        Cell::Text(text) if truthy(&text) => true,
        Cell::Text(text) if falsy(&text) => false,
        Cell::Text(_) => {
            warn_default(name);
            default
        }
    })
}

fn number(row: &sqlx::sqlite::SqliteRow, name: &str, default: f64) -> Result<f64, ObjectError> {
    Ok(match cell(row, name)? {
        Cell::Missing => return Err(missing(name)),
        Cell::Null => {
            warn_default(name);
            default
        }
        Cell::Int(value) => value as f64,
        Cell::Float(value) => value,
        Cell::Bool(value) => {
            if value {
                1.0
            } else {
                0.0
            }
        }
        Cell::Text(text) => text.trim().parse::<f64>().unwrap_or_else(|_| {
            warn_default(name);
            default
        }),
    })
}

fn clamped(
    row: &sqlx::sqlite::SqliteRow,
    name: &str,
    default: f64,
    min: f64,
    max: f64,
) -> Result<f64, ObjectError> {
    Ok(number(row, name, default)?.clamp(min, max))
}

fn integer(row: &sqlx::sqlite::SqliteRow, name: &str, default: i32) -> Result<i32, ObjectError> {
    let value = number(row, name, f64::from(default))?;
    if value.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value) {
        Ok(value as i32)
    } else {
        warn_default(name);
        Ok(default)
    }
}

fn uuid_cell(row: &sqlx::sqlite::SqliteRow, name: &str) -> Result<Uuid, ObjectError> {
    Ok(match cell(row, name)? {
        Cell::Missing => return Err(missing(name)),
        Cell::Text(text) => match text.trim().parse::<Uuid>() {
            Ok(id) => id,
            Err(_) => {
                warn_default(name);
                Uuid::nil()
            }
        },
        Cell::Null | Cell::Int(_) | Cell::Float(_) | Cell::Bool(_) => {
            warn_default(name);
            Uuid::nil()
        }
    })
}

fn cache_id(row: &sqlx::sqlite::SqliteRow) -> Result<Option<Uuid>, ObjectError> {
    Ok(match cell(row, "cache_id")? {
        Cell::Missing => return Err(missing("cacheID")),
        Cell::Null => None,
        Cell::Text(text) => match text.trim().parse::<Uuid>() {
            Ok(id) => Some(id),
            Err(_) => {
                log::warn!("region settings cacheID could not be read");
                None
            }
        },
        Cell::Int(_) | Cell::Float(_) | Cell::Bool(_) => {
            log::warn!("region settings cacheID could not be read");
            None
        }
    })
}

enum Cell {
    Missing,
    Null,
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(String),
}

fn cell(row: &sqlx::sqlite::SqliteRow, name: &str) -> Result<Cell, ObjectError> {
    match row.try_get::<Option<i64>, _>(name) {
        Ok(Some(value)) => return Ok(Cell::Int(value)),
        Ok(None) => return Ok(Cell::Null),
        Err(error) if missing_column(&error) => return Ok(Cell::Missing),
        Err(_) => {}
    }
    match row.try_get::<Option<f64>, _>(name) {
        Ok(Some(value)) => return Ok(Cell::Float(value)),
        Ok(None) => return Ok(Cell::Null),
        Err(error) if missing_column(&error) => return Ok(Cell::Missing),
        Err(_) => {}
    }
    match row.try_get::<Option<bool>, _>(name) {
        Ok(Some(value)) => return Ok(Cell::Bool(value)),
        Ok(None) => return Ok(Cell::Null),
        Err(error) if missing_column(&error) => return Ok(Cell::Missing),
        Err(_) => {}
    }
    match row.try_get::<Option<String>, _>(name) {
        Ok(Some(value)) => Ok(Cell::Text(value)),
        Ok(None) => Ok(Cell::Null),
        Err(error) if missing_column(&error) => Ok(Cell::Missing),
        Err(error) => Err(ObjectError::Store(format!("{name}: {error}"))),
    }
}

fn missing_column(error: &sqlx::Error) -> bool {
    matches!(error, sqlx::Error::ColumnNotFound(_))
}

fn missing(name: &str) -> ObjectError {
    ObjectError::Store(format!("region settings column {name} is missing"))
}

fn warn_default(name: &str) {
    log::warn!("region settings column {name} could not be read; the load keeps the fresh default");
}

fn truthy(text: &str) -> bool {
    text.eq_ignore_ascii_case("true") || text == "1"
}

fn falsy(text: &str) -> bool {
    text.eq_ignore_ascii_case("false") || text == "0"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::ObjectStoreKind;
    use crate::test_store::CopiedStore;

    const REGION: &str = "11111111-1111-1111-1111-111111111111";

    fn dump() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/regionstore/settings.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn loaded(source: SettingsSource) -> RegionSettings {
        match source {
            SettingsSource::Row(Some(settings)) => *settings,
            SettingsSource::Row(None) => panic!("expected a settings row"),
        }
    }

    #[tokio::test]
    async fn regionstore_settings_match_the_committed_dump() {
        let dump = dump();
        assert_eq!(dump["pin"], "41f18f983bb2bfc82e033fed410d361ba57d5aa4");
        assert_eq!(dump["region"], REGION);
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let region = Uuid::parse_str(REGION).unwrap();
        let settings = loaded(
            open_region_settings(&connection, region, ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
        );
        assert_eq!(settings.region_id, region);
        assert_eq!(
            settings.allow_damage,
            dump["allow_damage"].as_bool().unwrap()
        );
        assert_eq!(
            settings.block_terraform,
            dump["block_terraform"].as_bool().unwrap()
        );
        assert_eq!(settings.block_fly, dump["block_fly"].as_bool().unwrap());
        assert_eq!(
            settings.restrict_pushing,
            dump["restrict_pushing"].as_bool().unwrap()
        );
        assert_eq!(
            settings.allow_land_resell,
            dump["allow_land_resell"].as_bool().unwrap()
        );
        assert_eq!(
            settings.allow_land_join_divide,
            dump["allow_land_join_divide"].as_bool().unwrap()
        );
        assert_eq!(
            settings.block_show_in_search,
            dump["block_show_in_search"].as_bool().unwrap()
        );
        assert_eq!(settings.sandbox, dump["sandbox"].as_bool().unwrap());
        assert_eq!(settings.casino, dump["casino"].as_bool().unwrap());
        assert_eq!(
            settings.god_block_search,
            dump["god_block_search"].as_bool().unwrap()
        );
        assert_eq!(
            settings.disable_scripts,
            dump["disable_scripts"].as_bool().unwrap()
        );
        assert_eq!(
            settings.disable_collisions,
            dump["disable_collisions"].as_bool().unwrap()
        );
        assert_eq!(
            settings.disable_physics,
            dump["disable_physics"].as_bool().unwrap()
        );
        assert!(!settings.fixed_sun);
        assert!(!dump["fixed_sun"].as_bool().unwrap());
        assert!(dump["fixed_sun_column"].as_bool().unwrap());
        assert_eq!(
            settings.agent_limit,
            dump["agent_limit"].as_i64().unwrap() as i32
        );
        assert_eq!(
            settings.object_bonus,
            dump["object_bonus"].as_f64().unwrap()
        );
        assert_eq!(settings.maturity, dump["maturity"].as_i64().unwrap() as i32);
        assert_eq!(settings.water_height, 42.5);
        assert_eq!(
            settings.water_height,
            f64::from(dump["water_height"].as_f64().unwrap() as f32)
        );
        assert_eq!(settings.terrain_start_heights[0], -100.0);
        assert_eq!(settings.terrain_height_ranges[3], 4000.0);
        assert_eq!(
            settings.terrain_raise_limit,
            dump["terrain_raise_limit"].as_f64().unwrap()
        );
        assert_eq!(
            settings.terrain_lower_limit,
            dump["terrain_lower_limit"].as_f64().unwrap()
        );
        assert_eq!(
            settings.use_estate_sun,
            dump["use_estate_sun"].as_bool().unwrap()
        );
        assert_eq!(
            settings.covenant,
            Uuid::parse_str(dump["covenant"].as_str().unwrap()).unwrap()
        );
        assert_eq!(
            settings.covenant_datetime,
            dump["covenant_datetime"].as_i64().unwrap() as i32
        );
        assert_eq!(
            settings.map_tile_id,
            Uuid::parse_str(dump["map_tile_id"].as_str().unwrap()).unwrap()
        );
        assert_eq!(
            settings.telehub_object,
            Uuid::parse_str(dump["telehub_object"].as_str().unwrap()).unwrap()
        );
        assert_eq!(
            settings.parcel_tile_id,
            Uuid::parse_str(dump["parcel_tile_id"].as_str().unwrap()).unwrap()
        );
        assert_eq!(
            settings.cache_id.unwrap().as_hyphenated().to_string(),
            dump["cache_id"].as_str().unwrap()
        );
        let textures = dump["terrain_textures"].as_array().unwrap();
        let pbr = dump["terrain_pbr"].as_array().unwrap();
        for index in 0..4 {
            assert_eq!(
                settings.terrain_textures[index],
                Uuid::parse_str(textures[index].as_str().unwrap()).unwrap()
            );
            assert_eq!(
                settings.terrain_pbr[index],
                Uuid::parse_str(pbr[index].as_str().unwrap()).unwrap()
            );
            assert_eq!(
                settings.terrain_start_heights[index],
                f64::from(dump["terrain_start_heights"][index].as_f64().unwrap() as f32)
            );
            assert_eq!(
                settings.terrain_height_ranges[index],
                f64::from(dump["terrain_height_ranges"][index].as_f64().unwrap() as f32)
            );
        }
        assert!(settings.terrain_pbr[0].is_nil());
        assert_eq!(
            settings.terrain_textures[0],
            Uuid::from_u128(DEFAULT_TEXTURES[0])
        );
        let column = dump["sun_vector_column"].as_array().unwrap();
        assert_eq!(settings.sun_vector[0], column[0].as_f64().unwrap());
        assert_eq!(settings.sun_vector[1], column[1].as_f64().unwrap());
        assert_eq!(settings.sun_vector[2], column[2].as_f64().unwrap());
        assert_eq!(
            settings.sun_position,
            dump["sun_position_column"].as_f64().unwrap()
        );
        assert_eq!(dump["sun_vector"][0].as_f64().unwrap(), 0.0);
        assert_eq!(dump["sun_position"].as_f64().unwrap(), 0.0);
        let points = dump["spawn_points"].as_array().unwrap();
        assert_eq!(settings.spawn_points.len(), points.len());
        assert_eq!(settings.spawn_points.len(), 2);
        for (point, dumped) in settings.spawn_points.iter().zip(points) {
            assert_eq!(point.yaw, dumped["yaw"].as_f64().unwrap() as f32);
            assert_eq!(point.pitch, dumped["pitch"].as_f64().unwrap() as f32);
            assert_eq!(point.distance, dumped["distance"].as_f64().unwrap() as f32);
        }
    }

    #[tokio::test]
    async fn regionstore_missing_settings_share_one_persistent_cache_id() {
        assert_eq!(dump()["missing_cache_persists"], true);
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let load = || open_region_settings(&connection, Uuid::nil(), ObjectStoreKind::Sqlite);
        let (a, b) = tokio::join!(load(), load());
        let a = loaded(a.unwrap());
        assert!(a.cache_id.is_some_and(|id| !id.is_nil()));
        assert_eq!(a.cache_id, loaded(b.unwrap()).cache_id);
        assert_eq!(a.cache_id, loaded(load().await.unwrap()).cache_id);
    }

    #[tokio::test]
    async fn regionstore_empty_pbr_matches_the_csharp_scene_save() {
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let region = Uuid::parse_str(REGION).unwrap();
        let path = ferroan_db::sqlite_filename(&connection).unwrap();
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
            .await
            .unwrap();
        sqlx::query("UPDATE regionsettings SET cacheID=NULL, TerrainPBR1=?1, TerrainPBR2=?1, TerrainPBR3=?1, TerrainPBR4=?1 WHERE regionUUID=?2")
            .bind(Uuid::nil().to_string()).bind(REGION).execute(&pool).await.unwrap();
        let load = || open_region_settings(&connection, region, ObjectStoreKind::Sqlite);
        let original = loaded(load().await.unwrap());
        assert!(original.cache_id.is_some_and(|id| !id.is_nil()));
        assert_eq!(original.terrain_pbr, original.terrain_textures);
        assert_eq!(
            serde_json::json!(original.terrain_pbr.map(|id| id.to_string())),
            dump()["saved_pbr_from_empty"]
        );
        let classic: String =
            sqlx::query_scalar("SELECT terrain_texture_1 FROM regionsettings WHERE regionUUID=?")
                .bind(REGION)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(classic, original.terrain_textures[0].to_string());
        sqlx::query("UPDATE regionsettings SET terrain_texture_2=? WHERE regionUUID=?")
            .bind(Uuid::new_v4().to_string())
            .bind(REGION)
            .execute(&pool)
            .await
            .unwrap();
        let reopened = loaded(load().await.unwrap());
        assert_eq!(reopened.cache_id, original.cache_id);
        assert_ne!(reopened.terrain_textures, original.terrain_textures);
        assert_eq!(reopened.terrain_pbr, original.terrain_textures);
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    #[tokio::test]
    async fn regionstore_zero_classic_texture_is_saved_without_writing_partial_pbr() {
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let region = Uuid::parse_str(REGION).unwrap();
        let pool = settings_test_pool(&connection).await;
        sqlx::query(
            "UPDATE regionsettings SET terrain_texture_2=?, cacheID=NULL WHERE regionUUID=?",
        )
        .bind(Uuid::nil().to_string())
        .bind(REGION)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("CREATE TRIGGER keep_partial_pbr BEFORE UPDATE OF TerrainPBR1, TerrainPBR2, TerrainPBR3, TerrainPBR4 ON regionsettings BEGIN SELECT RAISE(ABORT, 'PBR set is populated'); END")
            .execute(&pool).await.unwrap();
        let load = || open_region_settings(&connection, region, ObjectStoreKind::Sqlite);
        let first = loaded(load().await.unwrap());
        assert_eq!(
            serde_json::json!(first.terrain_pbr.map(|id| id.to_string())),
            dump()["terrain_pbr"]
        );
        let stored: String =
            sqlx::query_scalar("SELECT terrain_texture_2 FROM regionsettings WHERE regionUUID=?")
                .bind(REGION)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(stored, Uuid::from_u128(DEFAULT_TEXTURES[1]).to_string());
        assert!(first.cache_id.is_some_and(|id| !id.is_nil()));
        assert_eq!(loaded(load().await.unwrap()).cache_id, first.cache_id);
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    #[tokio::test]
    async fn regionstore_first_insert_clears_only_its_orphan_spawn_points() {
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let pool = settings_test_pool(&connection).await;
        let new_region = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO spawn_points (RegionID, Yaw, Pitch, Distance) VALUES (?, 1, 2, 3)",
        )
        .bind(new_region.to_string())
        .execute(&pool)
        .await
        .unwrap();
        let settings = loaded(
            open_region_settings(&connection, new_region, ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
        );
        assert!(settings.spawn_points.is_empty());
        // A caller that lost the insert race must keep the existing region's spawns.
        insert_default_settings(&pool, REGION).await.unwrap();
        let counts: Vec<(String, i64)> =
            sqlx::query_as("SELECT RegionID, COUNT(*) FROM spawn_points GROUP BY RegionID")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(counts, [(REGION.to_owned(), 2)]);
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    #[tokio::test]
    // The counter lock is a test-only serializer. Each `#[tokio::test]` runs
    // on its own current-thread runtime and no other task on that thread asks
    // for this lock, so holding the guard across the awaits cannot deadlock.
    #[allow(clippy::await_holding_lock)]
    async fn regionstore_spawn_points_keep_the_first_rows_and_report_the_rest() {
        // The writer bound test reports the same limit id; serialize the two.
        let _limits = crate::parcels::limits_lock();
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let region = Uuid::parse_str(REGION).unwrap();
        let pool = settings_test_pool(&connection).await;
        for n in 0..(MAX_SPAWN_POINTS - 2) {
            sqlx::query(
                "INSERT INTO spawn_points (RegionID, Yaw, Pitch, Distance) VALUES (?, ?, 0, 1)",
            )
            .bind(REGION)
            .bind(n)
            .execute(&pool)
            .await
            .unwrap();
        }
        let before = crate::parcels::limit_hits(REGION_SPAWN_POINTS, "truncate");
        let full = loaded(
            open_region_settings(&connection, region, ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
        );
        assert_eq!(full.spawn_points.len(), MAX_SPAWN_POINTS as usize);
        assert_eq!(
            crate::parcels::limit_hits(REGION_SPAWN_POINTS, "truncate"),
            before
        );
        sqlx::query(
            "INSERT INTO spawn_points (RegionID, Yaw, Pitch, Distance) VALUES (?, 1000, 0, 1)",
        )
        .bind(REGION)
        .execute(&pool)
        .await
        .unwrap();
        let kept = loaded(
            open_region_settings(&connection, region, ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
        );
        assert_eq!(kept.spawn_points.len(), MAX_SPAWN_POINTS as usize);
        assert!(
            kept.spawn_points.iter().all(|point| point.yaw != 1000.0),
            "the 257th row was kept"
        );
        assert_eq!(
            crate::parcels::limit_hits(REGION_SPAWN_POINTS, "truncate"),
            before + 1
        );
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    #[tokio::test]
    async fn regionstore_terrain_save_rechecks_the_row_under_the_write_lock() {
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let pool = settings_test_pool(&connection).await;
        let region = Uuid::parse_str(REGION).unwrap();
        let texture = Uuid::new_v4();
        let cache = Uuid::new_v4();
        let mut editor = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("UPDATE regionsettings SET terrain_texture_1=?, TerrainPBR1=?, cacheID=? WHERE regionUUID=?")
            .bind(texture.to_string()).bind(texture.to_string()).bind(cache.to_string()).bind(REGION)
            .execute(&mut *editor).await.unwrap();
        // The loader sees the old row while the editor's repair is uncommitted.
        let row = sqlx::query(SETTINGS_SQL)
            .bind(REGION)
            .fetch_one(&pool)
            .await
            .unwrap();
        let stale = read_settings_row(&row, region).unwrap();
        assert!(stale.terrain_textures[0].is_nil());
        sqlx::query("CREATE TRIGGER already_repaired BEFORE UPDATE ON regionsettings BEGIN SELECT RAISE(ABORT, 'redundant settings save'); END")
            .execute(&mut *editor).await.unwrap();
        editor.commit().await.unwrap();

        // Even a now-clean row must be re-read under the write lock. With a
        // zero busy timeout, contention is observable without scheduling sleeps.
        let writer = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let busy = resolve_terrain_settings(&pool, stale.clone())
            .await
            .unwrap_err();
        assert!(busy.to_string().contains("database is locked"), "{busy}");
        writer.commit().await.unwrap();

        let fresh = resolve_terrain_settings(&pool, stale).await.unwrap();
        assert_eq!(fresh.terrain_textures[0], texture);
        assert_eq!(fresh.terrain_pbr[0], texture);
        assert_eq!(fresh.cache_id, Some(cache));
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    async fn settings_test_pool(connection: &str) -> sqlx::SqlitePool {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(ferroan_db::sqlite_filename(connection).unwrap())
            .busy_timeout(std::time::Duration::ZERO);
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_null_covenant_keeps_the_region() {
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let path = ferroan_db::sqlite_filename(&connection).unwrap();
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
        sqlx::query("UPDATE regionsettings SET covenant = NULL WHERE regionUUID = ?1")
            .bind(REGION)
            .execute(&pool)
            .await
            .unwrap();
        ferroan_db::close_sqlx_pool(&pool).await;
        let settings = loaded(
            open_region_settings(
                &connection,
                Uuid::parse_str(REGION).unwrap(),
                ObjectStoreKind::Sqlite,
            )
            .await
            .unwrap(),
        );
        assert!(settings.covenant.is_nil());
        assert_eq!(settings.water_height, 42.5);
        assert_eq!(settings.spawn_points.len(), 2);
    }

    #[tokio::test]
    async fn a_missing_file_and_another_database_leave_no_row() {
        let dir = ferroan_testkit::TempDir::new("ferroan-settings-missing");
        let path = dir.path().join("missing.db");
        let connection = format!("Data Source={};Version=3", path.display());
        assert!(matches!(
            open_region_settings(&connection, Uuid::from_u128(1), ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
            SettingsSource::Row(None)
        ));
        // Port 1 is closed. The open must fail on that connection, not skip the backend.
        let mysql = open_region_settings(
            "Data Source=127.0.0.1;Port=1;Database=ferroan;User ID=ferroan;Password=unused",
            Uuid::nil(),
            ObjectStoreKind::Mysql,
        )
        .await
        .unwrap_err();
        assert!(mysql.to_string().contains("mysql"), "{mysql}");
        let postgres = open_region_settings(
            "Host=127.0.0.1;Port=1;Database=ferroan;Username=ferroan;Password=unused;SSL Mode=Disable",
            Uuid::nil(),
            ObjectStoreKind::Postgres,
        )
        .await
        .unwrap_err();
        assert!(postgres.to_string().contains("postgres"), "{postgres}");
    }

    #[tokio::test]
    async fn regionstore_settings_oracle_reload_matches_the_committed_dump() {
        if std::env::var("FERROAN_REGIONSTORE").ok().as_deref() != Some("1") {
            eprintln!("regionstore settings oracle reload skipped");
            return;
        }
        let dll = std::env::var("FERROAN_REGIONSTORE_ORACLE").unwrap();
        let dump = dump();
        let pin = dump["pin"].as_str().unwrap();
        let store = CopiedStore::new("regionstore/settings.db");
        let connection = store.connection();
        let path = ferroan_db::sqlite_filename(&connection).unwrap();
        let output = std::process::Command::new("dotnet")
            .arg(&dll)
            .args(["settings-load", &path.display().to_string(), REGION, pin])
            .env("MSBUILDDISABLENODEREUSE", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let fresh: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(fresh, dump);
    }

    // ---- The P2.0e4.w2 writer ----

    /// The decoy region for the writer evidence. Distinct from the
    /// environment and reopen regions so tests on one container do not meet.
    const DECOY_REGION: u128 = 0x7e45_0000_0000_4000_8000_0000_0000_0225;

    fn uid(text: &str) -> Uuid {
        Uuid::parse_str(text).unwrap()
    }

    /// The Rust mirror of the oracle's `DecoySettings`: the same values in
    /// the same fields. The raw-row compare in the round trips fails if the
    /// two drift. The inert sun fields carry values a naive writer would
    /// store; Pin never does, and the writer must overwrite them.
    fn decoy(region: Uuid) -> RegionSettings {
        RegionSettings {
            region_id: region,
            block_terraform: true,
            block_fly: true,
            allow_damage: true,
            restrict_pushing: true,
            allow_land_resell: false,
            allow_land_join_divide: false,
            block_show_in_search: true,
            agent_limit: 23,
            object_bonus: 3.5,
            maturity: 18,
            disable_scripts: true,
            disable_collisions: true,
            disable_physics: true,
            terrain_textures: [
                uid("e1000000-0000-4000-8000-000000000001"),
                uid("e1000000-0000-4000-8000-000000000002"),
                uid("e1000000-0000-4000-8000-000000000003"),
                uid("e1000000-0000-4000-8000-000000000004"),
            ],
            terrain_pbr: [
                uid("e2000000-0000-4000-8000-000000000001"),
                uid("e2000000-0000-4000-8000-000000000002"),
                uid("e2000000-0000-4000-8000-000000000003"),
                uid("e2000000-0000-4000-8000-000000000004"),
            ],
            // Wire order SW, NW, SE, NE.
            terrain_start_heights: [12.5, 13.5, 14.5, 15.5],
            terrain_height_ranges: [62.5, 63.5, 64.5, 65.5],
            water_height: 52.5,
            terrain_raise_limit: 150.0,
            terrain_lower_limit: -150.0,
            use_estate_sun: false,
            sandbox: true,
            sun_vector: [0.25, -0.5, 0.75],
            fixed_sun: true,
            sun_position: 1.25,
            covenant: uid("e3000000-0000-4000-8000-000000000001"),
            covenant_datetime: 1700000123,
            map_tile_id: uid("e4000000-0000-4000-8000-000000000001"),
            telehub_object: uid("e5000000-0000-4000-8000-000000000001"),
            parcel_tile_id: uid("e6000000-0000-4000-8000-000000000001"),
            god_block_search: true,
            casino: true,
            cache_id: Some(uid("e7000000-0000-4000-8000-000000000001")),
            loaded_creation_datetime: 1700000456,
            loaded_creation_id: "decoy-original-region".to_owned(),
            spawn_points: vec![
                SpawnPoint {
                    yaw: 0.5,
                    pitch: 0.25,
                    distance: 3.0,
                },
                SpawnPoint {
                    yaw: -1.0,
                    pitch: 0.125,
                    distance: 8.5,
                },
                SpawnPoint {
                    yaw: 12.25,
                    pitch: -0.5,
                    distance: 7.75,
                },
            ],
        }
    }

    fn scratch_region_store(name: &str) -> (ferroan_testkit::TempDir, String) {
        let dir = ferroan_testkit::TempDir::new(&format!("ferroan-settings-writer-{name}"));
        let path = dir.path().join("RegionStore.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/db/sqlite/RegionStore.db"),
            &path,
        )
        .unwrap();
        (
            dir,
            format!("URI=file:{};UseUTF16Encoding=True", path.display()),
        )
    }

    async fn scratch_pool(connection: &str) -> Pool {
        Pool::open(Backend::Sqlite, connection, &["RegionStore"])
            .await
            .unwrap()
    }

    /// Every field the oracle dump records, against a loaded struct. The
    /// inert sun fields compare as the constants Pin stores.
    fn assert_settings_dump(settings: &RegionSettings, dump: &serde_json::Value) {
        let text = |id: Uuid| id.as_hyphenated().to_string();
        assert_eq!(
            dump["cache_id"].as_str(),
            Some(text(settings.cache_id.expect("a written row keeps its cache id")).as_str())
        );
        for (index, expected) in dump["terrain_textures"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                expected.as_str(),
                Some(text(settings.terrain_textures[index]).as_str()),
                "terrain_textures[{index}]"
            );
        }
        for (index, expected) in dump["terrain_pbr"].as_array().unwrap().iter().enumerate() {
            assert_eq!(
                expected.as_str(),
                Some(text(settings.terrain_pbr[index]).as_str()),
                "terrain_pbr[{index}]"
            );
        }
        for (index, expected) in dump["terrain_start_heights"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                expected.as_f64(),
                Some(settings.terrain_start_heights[index]),
                "terrain_start_heights[{index}]"
            );
        }
        for (index, expected) in dump["terrain_height_ranges"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                expected.as_f64(),
                Some(settings.terrain_height_ranges[index]),
                "terrain_height_ranges[{index}]"
            );
        }
        assert_eq!(dump["water_height"].as_f64(), Some(settings.water_height));
        assert_eq!(dump["allow_damage"].as_bool(), Some(settings.allow_damage));
        assert_eq!(
            dump["block_terraform"].as_bool(),
            Some(settings.block_terraform)
        );
        assert_eq!(dump["block_fly"].as_bool(), Some(settings.block_fly));
        assert_eq!(
            dump["restrict_pushing"].as_bool(),
            Some(settings.restrict_pushing)
        );
        assert_eq!(
            dump["allow_land_resell"].as_bool(),
            Some(settings.allow_land_resell)
        );
        assert_eq!(
            dump["allow_land_join_divide"].as_bool(),
            Some(settings.allow_land_join_divide)
        );
        assert_eq!(
            dump["block_show_in_search"].as_bool(),
            Some(settings.block_show_in_search)
        );
        assert_eq!(dump["sandbox"].as_bool(), Some(settings.sandbox));
        assert_eq!(dump["casino"].as_bool(), Some(settings.casino));
        assert_eq!(
            dump["god_block_search"].as_bool(),
            Some(settings.god_block_search)
        );
        assert_eq!(
            dump["disable_scripts"].as_bool(),
            Some(settings.disable_scripts)
        );
        assert_eq!(
            dump["disable_collisions"].as_bool(),
            Some(settings.disable_collisions)
        );
        assert_eq!(
            dump["disable_physics"].as_bool(),
            Some(settings.disable_physics)
        );
        // The inert properties: the load keeps the getter constants.
        assert!(!settings.fixed_sun, "FixedSun is inert");
        assert_eq!(dump["fixed_sun"].as_bool(), Some(false));
        let sun = dump["sun_vector"].as_array().unwrap();
        assert_eq!(sun.len(), 3);
        for (index, expected) in sun.iter().enumerate() {
            assert_eq!(expected.as_f64(), Some(0.0), "sun_vector[{index}] is inert");
        }
        assert_eq!(settings.sun_vector, [0.0; 3]);
        assert_eq!(dump["sun_position"].as_f64(), Some(0.0));
        assert_eq!(
            dump["agent_limit"].as_i64(),
            Some(i64::from(settings.agent_limit))
        );
        assert_eq!(dump["object_bonus"].as_f64(), Some(settings.object_bonus));
        assert_eq!(
            dump["maturity"].as_i64(),
            Some(i64::from(settings.maturity))
        );
        assert_eq!(
            dump["terrain_raise_limit"].as_f64(),
            Some(settings.terrain_raise_limit)
        );
        assert_eq!(
            dump["terrain_lower_limit"].as_f64(),
            Some(settings.terrain_lower_limit)
        );
        assert_eq!(
            dump["use_estate_sun"].as_bool(),
            Some(settings.use_estate_sun)
        );
        assert_eq!(
            dump["covenant"].as_str(),
            Some(text(settings.covenant).as_str())
        );
        assert_eq!(
            dump["covenant_datetime"].as_i64(),
            Some(i64::from(settings.covenant_datetime))
        );
        assert_eq!(
            dump["map_tile_id"].as_str(),
            Some(text(settings.map_tile_id).as_str())
        );
        assert_eq!(
            dump["telehub_object"].as_str(),
            Some(text(settings.telehub_object).as_str())
        );
        assert_eq!(
            dump["parcel_tile_id"].as_str(),
            Some(text(settings.parcel_tile_id).as_str())
        );
        assert_eq!(
            dump["loaded_creation_datetime"].as_i64(),
            Some(i64::from(settings.loaded_creation_datetime))
        );
        assert_eq!(
            dump["loaded_creation_id"].as_str(),
            Some(settings.loaded_creation_id.as_str())
        );
        let mut got: Vec<_> = settings
            .spawn_points
            .iter()
            .map(|point| {
                (
                    point.yaw.to_bits(),
                    point.pitch.to_bits(),
                    point.distance.to_bits(),
                )
            })
            .collect();
        got.sort_unstable();
        let mut want: Vec<_> = dump["spawn_points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|point| {
                let yaw = point["yaw"].as_f64().unwrap() as f32;
                let pitch = point["pitch"].as_f64().unwrap() as f32;
                let distance = point["distance"].as_f64().unwrap() as f32;
                (yaw.to_bits(), pitch.to_bits(), distance.to_bits())
            })
            .collect();
        want.sort_unstable();
        assert_eq!(got, want, "spawn points");
        assert!(!got.is_empty());
    }

    #[derive(Clone, Debug, PartialEq)]
    struct RawDump {
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
    }

    fn backend_of(pool: &Pool) -> Backend {
        if pool.sqlite().is_some() {
            Backend::Sqlite
        } else if pool.mysql().is_some() {
            Backend::Mysql
        } else if pool.postgres().is_some() {
            Backend::Postgres
        } else {
            panic!("the pool is not a region store");
        }
    }

    /// The stored cells as text the way the estate cross compares them:
    /// SQLite adds `typeof`, MySQL and PostgreSQL cast each column. Both
    /// dumps come from this one function, so a compare is between what two
    /// writers left in the same columns of the same engine.
    async fn raw_dump(pool: &Pool, region: Uuid) -> (RawDump, RawDump) {
        let settings = raw_table(pool, "regionsettings", region, "regionUUID").await;
        let spawns = raw_table(
            pool,
            "spawn_points",
            region,
            if backend_of(pool) == Backend::Postgres {
                "RegionUUID"
            } else {
                "RegionID"
            },
        )
        .await;
        (settings, spawns)
    }

    async fn raw_table(pool: &Pool, table: &str, region: Uuid, region_column: &str) -> RawDump {
        let backend = backend_of(pool);
        let columns = raw_columns(pool, table).await;
        let mut exprs = Vec::with_capacity(columns.len());
        for column in &columns {
            assert!(
                column
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
                "refusing sql name {column}"
            );
            exprs.push(match backend {
                Backend::Sqlite => {
                    format!("typeof(\"{column}\") || ':' || ifnull(CAST(\"{column}\" AS TEXT), '')")
                }
                Backend::Mysql => format!("CAST(`{column}` AS CHAR)"),
                Backend::Postgres => format!("\"{column}\"::text"),
            });
        }
        let quoted = match backend {
            Backend::Mysql => format!("`{region_column}`"),
            _ => format!("\"{region_column}\""),
        };
        let select = format!(
            "SELECT {} FROM {table} WHERE {quoted} = {}",
            exprs.join(", "),
            if backend == Backend::Postgres {
                "$1"
            } else {
                "?"
            }
        );
        let mut rows = if let Some(sqlite) = pool.sqlite() {
            let fetched = sqlx::query(&select)
                .bind(region.as_hyphenated().to_string())
                .fetch_all(sqlite)
                .await
                .unwrap();
            text_rows(&fetched)
        } else if let Some(mysql) = pool.mysql() {
            let fetched = sqlx::query(&select)
                .bind(region.as_hyphenated().to_string())
                .fetch_all(mysql)
                .await
                .unwrap();
            text_rows(&fetched)
        } else {
            let fetched = sqlx::query(&select)
                .bind(region)
                .fetch_all(pool.postgres().unwrap())
                .await
                .unwrap();
            text_rows(&fetched)
        };
        rows.sort();
        RawDump { columns, rows }
    }

    /// A dump with the named columns projected out, for a compare that must
    /// ignore the columns the pin's PostgreSQL loader drops (TB258).
    fn raw_without(dump: &RawDump, names: &[&str]) -> RawDump {
        let keep: Vec<usize> = dump
            .columns
            .iter()
            .enumerate()
            .filter(|(_, column)| !names.contains(&column.as_str()))
            .map(|(index, _)| index)
            .collect();
        RawDump {
            columns: keep.iter().map(|&i| dump.columns[i].clone()).collect(),
            rows: dump
                .rows
                .iter()
                .map(|row| keep.iter().map(|&i| row[i].clone()).collect())
                .collect(),
        }
    }

    async fn raw_columns(pool: &Pool, table: &str) -> Vec<String> {
        let sql = match backend_of(pool) {
            Backend::Sqlite => {
                format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid")
            }
            Backend::Mysql => format!(
                "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = '{table}' \
                 ORDER BY ORDINAL_POSITION"
            ),
            Backend::Postgres => format!(
                "SELECT column_name FROM information_schema.columns \
                 WHERE table_schema = 'public' AND table_name = '{table}' \
                 ORDER BY ordinal_position"
            ),
        };
        let mut names = Vec::new();
        if let Some(sqlite) = pool.sqlite() {
            for row in sqlx::query(&sql).fetch_all(sqlite).await.unwrap() {
                names.push(row.try_get::<String, _>(0).unwrap());
            }
        } else if let Some(mysql) = pool.mysql() {
            for row in sqlx::query(&sql).fetch_all(mysql).await.unwrap() {
                names.push(row.try_get::<String, _>(0).unwrap());
            }
        } else {
            for row in sqlx::query(&sql)
                .fetch_all(pool.postgres().unwrap())
                .await
                .unwrap()
            {
                names.push(row.try_get::<String, _>(0).unwrap());
            }
        }
        assert!(!names.is_empty(), "{table} has no columns");
        names
    }

    fn text_rows<R>(rows: &[R]) -> Vec<Vec<Option<String>>>
    where
        R: sqlx::Row,
        usize: sqlx::ColumnIndex<R>,
        for<'a> Option<String>: sqlx::Decode<'a, R::Database>,
        Option<String>: sqlx::Type<R::Database>,
    {
        let mut matrix = Vec::with_capacity(rows.len());
        for row in rows {
            let width = row.columns().len();
            let mut cells = Vec::with_capacity(width);
            for index in 0..width {
                cells.push(
                    row.try_get(index)
                        .map_err(|error| error.to_string())
                        .unwrap(),
                );
            }
            matrix.push(cells);
        }
        matrix
    }

    fn oracle(dll: &str, args: &[&str]) -> serde_json::Value {
        let output = std::process::Command::new("dotnet")
            .arg(dll)
            .args(args)
            .env("MSBUILDDISABLENODEREUSE", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    #[tokio::test]
    async fn regionsettings_writer_stores_the_decoy_cells() {
        let (_dir, connection) = scratch_region_store("cells");
        let pool = scratch_pool(&connection).await;
        let region = Uuid::from_u128(DECOY_REGION);
        let id = region.as_hyphenated().to_string();
        store_region_settings(&pool, &decoy(region)).await.unwrap();
        let sqlite = pool.sqlite().unwrap();
        let row = sqlx::query(
            "SELECT block_terraform, allow_land_resell, agent_limit, object_bonus, maturity, \
             water_height, fixed_sun, sun_position, sunvectorx, covenant_datetime, cacheID, \
             terrain_texture_1, TerrainPBR1, covenant, map_tile_ID, TelehubObject, \
             parcel_tile_ID, elevation_1_nw, elevation_2_sw, elevation_1_sw \
             FROM regionsettings WHERE regionUUID = ?",
        )
        .bind(&id)
        .fetch_one(sqlite)
        .await
        .unwrap();
        let cell = |name: &str| row.try_get::<i64, _>(name).unwrap();
        let real = |name: &str| row.try_get::<f64, _>(name).unwrap();
        let text = |name: &str| row.try_get::<String, _>(name).unwrap();
        assert_eq!(cell("block_terraform"), 1);
        assert_eq!(cell("allow_land_resell"), 0);
        assert_eq!(cell("agent_limit"), 23);
        assert_eq!(real("object_bonus"), 3.5);
        assert_eq!(cell("maturity"), 18);
        assert_eq!(real("water_height"), 52.5);
        // The inert sun properties store their getter constants, not the
        // legacy data the struct kept.
        assert_eq!(cell("fixed_sun"), 0);
        assert_eq!(real("sun_position"), 0.0);
        assert_eq!(real("sunvectorx"), 0.0);
        assert_eq!(cell("covenant_datetime"), 1700000123);
        assert_eq!(text("cacheID"), "e7000000-0000-4000-8000-000000000001");
        assert_eq!(
            text("terrain_texture_1"),
            "e1000000-0000-4000-8000-000000000001"
        );
        assert_eq!(text("TerrainPBR1"), "e2000000-0000-4000-8000-000000000001");
        assert_eq!(text("covenant"), "e3000000-0000-4000-8000-000000000001");
        assert_eq!(text("map_tile_ID"), "e4000000-0000-4000-8000-000000000001");
        assert_eq!(
            text("TelehubObject"),
            "e5000000-0000-4000-8000-000000000001"
        );
        assert_eq!(
            text("parcel_tile_ID"),
            "e6000000-0000-4000-8000-000000000001"
        );
        // The elevation columns interleave NW, NE, SE, SW; the struct keeps
        // wire order SW, NW, SE, NE.
        assert_eq!(real("elevation_1_nw"), 13.5);
        assert_eq!(real("elevation_2_sw"), 62.5);
        assert_eq!(real("elevation_1_sw"), 12.5);
        // The three decoy spawn rows, in list order.
        let spawns: Vec<(f64, f64, f64)> = sqlx::query_as(
            "SELECT Yaw, Pitch, Distance FROM spawn_points WHERE RegionID = ? ORDER BY rowid",
        )
        .bind(&id)
        .fetch_all(sqlite)
        .await
        .unwrap();
        assert_eq!(
            spawns,
            vec![(0.5, 0.25, 3.0), (-1.0, 0.125, 8.5), (12.25, -0.5, 7.75)]
        );
        // The SQLite table has no loaded_creation columns.
        let names: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('regionsettings')")
                .fetch_all(sqlite)
                .await
                .unwrap();
        assert!(!names.iter().any(|name| name.starts_with("loaded_creation")));
        pool.close().await;
    }

    #[tokio::test]
    async fn regionsettings_writer_applies_the_csharp_setter_semantics() {
        let (_dir, connection) = scratch_region_store("setters");
        let pool = scratch_pool(&connection).await;
        let region = Uuid::from_u128(DECOY_REGION);
        let id = region.as_hyphenated().to_string();
        let mut odd = decoy(region);
        odd.terrain_textures = [Uuid::nil(); 4];
        odd.terrain_pbr = [Uuid::nil(); 4];
        odd.terrain_start_heights = [5000.0, -150.0, f64::NAN, 12.5];
        odd.terrain_height_ranges = [f64::NAN, 62.5, -150.0, 65.5];
        odd.water_height = 9000.0;
        odd.terrain_raise_limit = 300.0;
        odd.terrain_lower_limit = -300.0;
        odd.cache_id = None;
        store_region_settings(&pool, &odd).await.unwrap();
        let sqlite = pool.sqlite().unwrap();
        let row = sqlx::query(
            "SELECT terrain_texture_1, TerrainPBR1, elevation_1_sw, elevation_1_nw, \
             elevation_1_se, elevation_1_ne, elevation_2_sw, elevation_2_nw, elevation_2_se, \
             elevation_2_ne, water_height, terrain_raise_limit, terrain_lower_limit, cacheID \
             FROM regionsettings WHERE regionUUID = ?",
        )
        .bind(&id)
        .fetch_one(sqlite)
        .await
        .unwrap();
        let real = |name: &str| row.try_get::<f64, _>(name).unwrap();
        // The classic-texture setter substitutes the shipped default
        // (RegionSettings.cs 109, DEFAULT_TERRAIN_TEXTURE_1). The literal is
        // hardcoded, not read from DEFAULT_TEXTURES, so a divergence between
        // the two fails here. The PBR setter does not substitute, and the
        // load-side fill is not the writer's.
        assert_eq!(
            row.try_get::<String, _>("terrain_texture_1").unwrap(),
            "b8d3965a-ad78-bf43-699b-bff8eca6c975"
        );
        assert_eq!(
            row.try_get::<String, _>("TerrainPBR1").unwrap(),
            Uuid::nil().to_string()
        );
        // Utils.Clamp ranks a NaN above every value, so a NaN clamps to the
        // maximum; the others clamp to the terrain, water and limit ranges.
        assert_eq!(real("elevation_1_sw"), 4000.0);
        assert_eq!(real("elevation_1_nw"), -100.0);
        assert_eq!(real("elevation_1_se"), 4000.0);
        assert_eq!(real("elevation_1_ne"), 12.5);
        assert_eq!(real("elevation_2_sw"), 4000.0);
        assert_eq!(real("elevation_2_nw"), 62.5);
        assert_eq!(real("elevation_2_se"), -100.0);
        assert_eq!(real("elevation_2_ne"), 65.5);
        assert_eq!(real("water_height"), 8000.0);
        assert_eq!(real("terrain_raise_limit"), 200.0);
        assert_eq!(real("terrain_lower_limit"), -200.0);
        // A C# object always has a cache id; this state only comes from a
        // NULL or unreadable cell, and the writer preserves it as NULL.
        assert_eq!(row.try_get::<Option<String>, _>("cacheID").unwrap(), None);
        pool.close().await;
    }

    #[tokio::test]
    async fn regionsettings_writer_replaces_the_row_and_spawn_points() {
        let (_dir, connection) = scratch_region_store("replace");
        let pool = scratch_pool(&connection).await;
        let region = Uuid::from_u128(DECOY_REGION);
        let other = Uuid::from_u128(DECOY_REGION + 1);
        let id = region.as_hyphenated().to_string();
        let other_id = other.as_hyphenated().to_string();
        let sqlite = pool.sqlite().unwrap();
        // A stale life of the region: one row and one spawn.
        let mut stale = decoy(region);
        stale.agent_limit = 99;
        stale.spawn_points = vec![SpawnPoint {
            yaw: 99.0,
            pitch: 99.0,
            distance: 99.0,
        }];
        store_region_settings(&pool, &stale).await.unwrap();
        // The decoy write updates that row and replaces its spawns.
        store_region_settings(&pool, &decoy(region)).await.unwrap();
        let (agent_limit,): (i64,) =
            sqlx::query_as("SELECT agent_limit FROM regionsettings WHERE regionUUID = ?")
                .bind(&id)
                .fetch_one(sqlite)
                .await
                .unwrap();
        assert_eq!(agent_limit, 23);
        let spawns: Vec<f64> =
            sqlx::query_scalar("SELECT Yaw FROM spawn_points WHERE RegionID = ? ORDER BY rowid")
                .bind(&id)
                .fetch_all(sqlite)
                .await
                .unwrap();
        assert_eq!(spawns, vec![0.5, -1.0, 12.25]);
        // A second write keeps one row: the update path, not a duplicate.
        let mut changed = decoy(region);
        changed.water_height = 60.25;
        changed.spawn_points = vec![SpawnPoint {
            yaw: 7.5,
            pitch: -0.25,
            distance: 1.5,
        }];
        store_region_settings(&pool, &changed).await.unwrap();
        let rows: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM regionsettings WHERE regionUUID = ?")
                .bind(&id)
                .fetch_one(sqlite)
                .await
                .unwrap();
        assert_eq!(rows.0, 1);
        let spawns: Vec<f64> =
            sqlx::query_scalar("SELECT Yaw FROM spawn_points WHERE RegionID = ? ORDER BY rowid")
                .bind(&id)
                .fetch_all(sqlite)
                .await
                .unwrap();
        assert_eq!(spawns, vec![7.5]);
        // The insert path for a region that had no row, and the other region
        // keeps its own row and spawns.
        store_region_settings(&pool, &decoy(other)).await.unwrap();
        let kept: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM regionsettings WHERE regionUUID = ?")
                .bind(&other_id)
                .fetch_one(sqlite)
                .await
                .unwrap();
        assert_eq!(kept.0, 1);
        let other_spawns: Vec<f64> =
            sqlx::query_scalar("SELECT Yaw FROM spawn_points WHERE RegionID = ? ORDER BY rowid")
                .bind(&other_id)
                .fetch_all(sqlite)
                .await
                .unwrap();
        assert_eq!(other_spawns, vec![0.5, -1.0, 12.25]);
        pool.close().await;
    }

    #[tokio::test]
    async fn regionsettings_writer_readback_keeps_the_csharp_object_view() {
        let (_dir, connection) = scratch_region_store("readback");
        let region = Uuid::from_u128(DECOY_REGION);
        let pool = scratch_pool(&connection).await;
        store_region_settings(&pool, &decoy(region)).await.unwrap();
        pool.close().await;
        let written = loaded(
            open_region_settings(&connection, region, ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
        );
        let mut expected = decoy(region);
        // The inert properties come back as the constants Pin stores, and the
        // SQLite table has no loaded_creation columns, so those read fresh.
        expected.sun_vector = [0.0; 3];
        expected.fixed_sun = false;
        expected.sun_position = 0.0;
        expected.loaded_creation_datetime = 0;
        expected.loaded_creation_id = String::new();
        assert_eq!(written, expected);
    }

    #[tokio::test]
    // The counter lock is a test-only serializer; see the read-side bound test
    // above for why holding it across the awaits is safe here.
    #[allow(clippy::await_holding_lock)]
    async fn regionsettings_writer_bounds_spawn_points_like_a_read() {
        let _limits = crate::parcels::limits_lock();
        let (_dir, connection) = scratch_region_store("bound");
        let region = Uuid::from_u128(DECOY_REGION);
        let id = region.as_hyphenated().to_string();
        let pool = scratch_pool(&connection).await;
        let mut many = decoy(region);
        many.spawn_points = (0..MAX_SPAWN_POINTS + 44)
            .map(|n| SpawnPoint {
                yaw: n as f32,
                pitch: 0.0,
                distance: 1.0,
            })
            .collect();
        let before = crate::parcels::limit_hits(REGION_SPAWN_POINTS, "truncate");
        store_region_settings(&pool, &many).await.unwrap();
        let sqlite = pool.sqlite().unwrap();
        let (count,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM spawn_points WHERE RegionID = ?")
                .bind(&id)
                .fetch_one(sqlite)
                .await
                .unwrap();
        assert_eq!(count, MAX_SPAWN_POINTS);
        assert_eq!(
            crate::parcels::limit_hits(REGION_SPAWN_POINTS, "truncate"),
            before + 1
        );
        // The kept rows are the first 256 in list order.
        let last: (f64,) = sqlx::query_as(
            "SELECT Yaw FROM spawn_points WHERE RegionID = ? ORDER BY rowid DESC LIMIT 1",
        )
        .bind(&id)
        .fetch_one(sqlite)
        .await
        .unwrap();
        assert_eq!(last.0, (MAX_SPAWN_POINTS - 1) as f64);
        pool.close().await;
    }

    /// The writer's headline deviation from the pin: one transaction, so a
    /// spawn insert that fails after the row write rolls the row back. C#
    /// commits the row and the spawn statements separately (MySQL and
    /// PostgreSQL), so there a failed spawn insert leaves the new row with no
    /// spawns. This is the D140 and TB205 reasoning applied to the writer.
    /// The test drives SQLite because a unit test reaches no container; each
    /// backend's writer runs its row and spawn statements in one transaction
    /// of its own, and the rollback of an uncommitted transaction is the
    /// driver's, not the backend's.
    #[tokio::test]
    async fn regionsettings_writer_rolls_the_row_back_when_a_spawn_fails() {
        let (_dir, connection) = scratch_region_store("rollback");
        let region = Uuid::from_u128(DECOY_REGION);
        let id = region.as_hyphenated().to_string();
        let pool = scratch_pool(&connection).await;
        let sqlite = pool.sqlite().unwrap();
        // A first good write to roll back against.
        let mut first = decoy(region);
        first.water_height = 11.0;
        first.agent_limit = 44;
        first.spawn_points = vec![SpawnPoint {
            yaw: 1.0,
            pitch: 2.0,
            distance: 3.0,
        }];
        store_region_settings(&pool, &first).await.unwrap();
        // An ABORT trigger refuses every spawn insert from here on.
        sqlx::query(
            "CREATE TRIGGER spawn_abort BEFORE INSERT ON spawn_points \
             BEGIN SELECT RAISE(ABORT, 'spawn insert refused'); END",
        )
        .execute(sqlite)
        .await
        .unwrap();
        // The decoy write upserts the row and deletes the spawn points before
        // its insert aborts, and the whole transaction rolls back.
        let mut second = decoy(region);
        second.water_height = 22.0;
        second.agent_limit = 77;
        assert!(
            store_region_settings(&pool, &second).await.is_err(),
            "the aborted spawn insert must fail the write"
        );
        let (water_height, agent_limit): (f64, i64) = sqlx::query_as(
            "SELECT water_height, agent_limit FROM regionsettings WHERE regionUUID = ?",
        )
        .bind(&id)
        .fetch_one(sqlite)
        .await
        .unwrap();
        assert_eq!(water_height, 11.0);
        assert_eq!(agent_limit, 44);
        // The first write's spawn point survived the rolled-back delete.
        let spawns: Vec<f64> =
            sqlx::query_scalar("SELECT Yaw FROM spawn_points WHERE RegionID = ? ORDER BY rowid")
                .bind(&id)
                .fetch_all(sqlite)
                .await
                .unwrap();
        assert_eq!(spawns, vec![1.0]);
        pool.close().await;
    }

    /// The SQLite round trip under `cargo xtask regionstore verify`: the pin
    /// stores its decoy, Ferroan reads that row, Ferroan writes its mirror,
    /// and the stored cells are the pin's cells.
    #[tokio::test]
    async fn regionstore_settings_writer_round_trip_matches_the_pin() {
        if std::env::var("FERROAN_REGIONSTORE").ok().as_deref() != Some("1") {
            eprintln!("regionstore settings writer oracle load skipped");
            return;
        }
        let dll = std::env::var("FERROAN_REGIONSTORE_ORACLE").unwrap();
        let pin = ferroan_db::TRANQUILLITY_REVISION;
        let (_dir, connection) = scratch_region_store("oracle");
        let region = Uuid::from_u128(DECOY_REGION);
        let id = region.as_hyphenated().to_string();
        let pool = scratch_pool(&connection).await;
        let path = ferroan_db::sqlite_filename(&connection).unwrap();
        let db = path.display().to_string();

        let decoy_dump = oracle(&dll, &["settings-store", &db, &id, pin]);
        assert_eq!(decoy_dump["pin"].as_str(), Some(pin));
        assert_eq!(decoy_dump["region"].as_str(), Some(id.as_str()));
        // The pin's own load of the row it wrote. On SQLite the loaded object
        // differs from the decoy only where the table has no column.
        let read_dump = oracle(&dll, &["settings-read", &db, &id, pin]);
        let mut expected = decoy_dump.clone();
        expected["loaded_creation_datetime"] = serde_json::json!(0);
        expected["loaded_creation_id"] = serde_json::json!("");
        assert_eq!(read_dump, expected, "the pin's load of its own row");

        // Ferroan reads the row the pin wrote.
        let ferroan = loaded(
            open_region_settings(&connection, region, ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
        );
        assert_settings_dump(&ferroan, &read_dump);

        // Ferroan writes its mirror of the same decoy.
        let pin_raw = raw_dump(&pool, region).await;
        assert!(!pin_raw.0.rows.is_empty());
        assert_eq!(pin_raw.1.rows.len(), 3);
        store_region_settings(&pool, &decoy(region)).await.unwrap();
        let ferroan_raw = raw_dump(&pool, region).await;
        assert_eq!(
            pin_raw, ferroan_raw,
            "the stored row differs from the pin's"
        );

        // The pin reads Ferroan's row as the same object. The resave runs the
        // pin's writer through the OnSave wiring its own loader adds; on
        // SQLite the loader is faithful, so the rewrite is cell-identical and
        // this step is a stability check, not proof the wiring fired. The
        // PostgreSQL cross test is where the write is observable, through that
        // loader's gapped reader (TB258).
        let after = oracle(&dll, &["settings-read", &db, &id, pin]);
        assert_eq!(after, read_dump, "the pin read of Ferroan's row");
        let resaved = oracle(&dll, &["settings-resave", &db, &id, pin]);
        assert_eq!(resaved, read_dump, "the pin's resave changed the object");
        let resaved_raw = raw_dump(&pool, region).await;
        assert_eq!(
            ferroan_raw, resaved_raw,
            "the pin's resave changed the cells"
        );

        // The update path: a changed write, seen by both readers.
        let mut changed = decoy(region);
        changed.water_height = 60.25;
        changed.agent_limit = 31;
        changed.spawn_points = vec![SpawnPoint {
            yaw: 7.5,
            pitch: -0.25,
            distance: 1.5,
        }];
        store_region_settings(&pool, &changed).await.unwrap();
        let changed_dump = oracle(&dll, &["settings-read", &db, &id, pin]);
        assert_eq!(changed_dump["water_height"].as_f64(), Some(60.25));
        assert_eq!(changed_dump["agent_limit"].as_i64(), Some(31));
        assert_eq!(changed_dump["spawn_points"].as_array().unwrap().len(), 1);
        let reloaded = loaded(
            open_region_settings(&connection, region, ObjectStoreKind::Sqlite)
                .await
                .unwrap(),
        );
        assert_settings_dump(&reloaded, &changed_dump);
        let raw = raw_dump(&pool, region).await;
        assert_eq!(raw.0.rows.len(), 1);
        assert_eq!(raw.1.rows.len(), 1);
        pool.close().await;
    }

    struct WriterCross {
        kind: ObjectStoreKind,
        connection: String,
        ado: String,
        prefix: &'static str,
    }

    fn writer_cross(kind: ObjectStoreKind) -> Option<WriterCross> {
        if std::env::var("FERROAN_REGIONSTORE_CROSS").ok().as_deref() != Some("1") {
            return None;
        }
        let (url, ado, prefix) = match kind {
            ObjectStoreKind::Mysql => (
                "FERROAN_REGIONSTORE_MYSQL",
                "FERROAN_REGIONSTORE_MYSQL_ADO",
                "mysql-",
            ),
            ObjectStoreKind::Postgres => (
                "FERROAN_REGIONSTORE_POSTGRES",
                "FERROAN_REGIONSTORE_POSTGRES_ADO",
                "postgres-",
            ),
            ObjectStoreKind::Sqlite => return None,
        };
        Some(WriterCross {
            kind,
            connection: std::env::var(url).ok()?,
            ado: std::env::var(ado).ok()?,
            prefix,
        })
    }

    async fn settings_writer_swap(cross: WriterCross) {
        let dll = std::env::var("FERROAN_REGIONSTORE_ORACLE").unwrap();
        let pin = ferroan_db::TRANQUILLITY_REVISION;
        let region = Uuid::from_u128(DECOY_REGION);
        let id = region.as_hyphenated().to_string();
        let backend = match cross.kind {
            ObjectStoreKind::Mysql => Backend::Mysql,
            ObjectStoreKind::Postgres => Backend::Postgres,
            ObjectStoreKind::Sqlite => Backend::Sqlite,
        };
        let pool = Pool::open(backend, &cross.connection, &["RegionStore"])
            .await
            .unwrap();
        // A row left by an earlier run must not hide the insert path.
        if let Some(mysql) = pool.mysql() {
            sqlx::query("DELETE FROM regionsettings WHERE regionUUID = ?")
                .bind(&id)
                .execute(mysql)
                .await
                .unwrap();
            sqlx::query("DELETE FROM spawn_points WHERE RegionID = ?")
                .bind(&id)
                .execute(mysql)
                .await
                .unwrap();
        } else if let Some(postgres) = pool.postgres() {
            sqlx::query("DELETE FROM regionsettings WHERE \"regionUUID\" = $1")
                .bind(region)
                .execute(postgres)
                .await
                .unwrap();
            sqlx::query("DELETE FROM spawn_points WHERE \"RegionUUID\" = $1")
                .bind(region)
                .execute(postgres)
                .await
                .unwrap();
        }

        let decoy_dump = oracle(
            &dll,
            &[
                &format!("{}settings-store", cross.prefix),
                &cross.ado,
                &id,
                pin,
            ],
        );
        assert_eq!(decoy_dump["pin"].as_str(), Some(pin));
        // MySQL and PostgreSQL carry loaded_creation_datetime and
        // loaded_creation_id, so the pin's load sees exactly the decoy —
        // except on PostgreSQL, whose loader never maps block_search or
        // casino (PGSQLSimulationData.cs 1077–1141, TB258): those two keep
        // the fresh defaults whatever the row holds.
        let read_dump = oracle(
            &dll,
            &[
                &format!("{}settings-read", cross.prefix),
                &cross.ado,
                &id,
                pin,
            ],
        );
        let mut expected = decoy_dump.clone();
        if cross.kind == ObjectStoreKind::Postgres {
            expected["casino"] = serde_json::json!(false);
            expected["god_block_search"] = serde_json::json!(false);
        }
        assert_eq!(read_dump, expected, "the pin's load of its own row");

        let ferroan = loaded(
            open_region_settings(&cross.connection, region, cross.kind)
                .await
                .unwrap(),
        );
        // Ferroan's reader maps both columns (read_any_row), so its object
        // view carries the stored flags where the pin's PostgreSQL load
        // dropped them. Compare every field against the pin's dump with
        // those two taken from Ferroan, and pin the gap itself.
        let view = if cross.kind == ObjectStoreKind::Postgres {
            assert_eq!(read_dump["casino"], serde_json::json!(false));
            assert_eq!(read_dump["god_block_search"], serde_json::json!(false));
            let mut view = read_dump.clone();
            view["casino"] = serde_json::json!(ferroan.casino);
            view["god_block_search"] = serde_json::json!(ferroan.god_block_search);
            view
        } else {
            read_dump.clone()
        };
        assert_settings_dump(&ferroan, &view);

        let pin_raw = raw_dump(&pool, region).await;
        assert!(!pin_raw.0.rows.is_empty());
        assert_eq!(pin_raw.1.rows.len(), 3);
        store_region_settings(&pool, &decoy(region)).await.unwrap();
        let ferroan_raw = raw_dump(&pool, region).await;
        assert_eq!(
            pin_raw, ferroan_raw,
            "the stored row differs from the pin's"
        );

        let after = oracle(
            &dll,
            &[
                &format!("{}settings-read", cross.prefix),
                &cross.ado,
                &id,
                pin,
            ],
        );
        assert_eq!(after, read_dump, "the pin read of Ferroan's row");
        let resaved = oracle(
            &dll,
            &[
                &format!("{}settings-resave", cross.prefix),
                &cross.ado,
                &id,
                pin,
            ],
        );
        assert_eq!(resaved, read_dump, "the pin's resave changed the object");
        let resaved_raw = raw_dump(&pool, region).await;
        if cross.kind == ObjectStoreKind::Postgres {
            // The pin's resave loads through the gapped reader and saves the
            // loaded object, so it rewrites block_search and casino to false
            // (TB258). Every other column is unchanged, and Ferroan's own
            // row keeps the stored true in both.
            let dropped = ["block_search", "casino"];
            assert_eq!(
                raw_without(&ferroan_raw.0, &dropped),
                raw_without(&resaved_raw.0, &dropped),
                "the pin's resave changed a column its loader does not drop"
            );
            for name in dropped {
                let index = ferroan_raw
                    .0
                    .columns
                    .iter()
                    .position(|column| column == name)
                    .unwrap();
                assert_eq!(ferroan_raw.0.rows[0][index].as_deref(), Some("true"));
                assert_eq!(resaved_raw.0.rows[0][index].as_deref(), Some("false"));
            }
        } else {
            // MySQL's loader is faithful, so the pin's rewrite is
            // cell-identical: a stability check, not proof the wiring fired.
            assert_eq!(
                ferroan_raw, resaved_raw,
                "the pin's resave changed the cells"
            );
        }

        let mut changed = decoy(region);
        changed.water_height = 60.25;
        changed.agent_limit = 31;
        changed.spawn_points = vec![SpawnPoint {
            yaw: 7.5,
            pitch: -0.25,
            distance: 1.5,
        }];
        store_region_settings(&pool, &changed).await.unwrap();
        let changed_dump = oracle(
            &dll,
            &[
                &format!("{}settings-read", cross.prefix),
                &cross.ado,
                &id,
                pin,
            ],
        );
        assert_eq!(changed_dump["water_height"].as_f64(), Some(60.25));
        assert_eq!(changed_dump["agent_limit"].as_i64(), Some(31));
        assert_eq!(changed_dump["spawn_points"].as_array().unwrap().len(), 1);
        let reloaded = loaded(
            open_region_settings(&cross.connection, region, cross.kind)
                .await
                .unwrap(),
        );
        let changed_view = if cross.kind == ObjectStoreKind::Postgres {
            let mut view = changed_dump.clone();
            view["casino"] = serde_json::json!(reloaded.casino);
            view["god_block_search"] = serde_json::json!(reloaded.god_block_search);
            view
        } else {
            changed_dump.clone()
        };
        assert_settings_dump(&reloaded, &changed_view);
        let raw = raw_dump(&pool, region).await;
        assert_eq!(raw.0.rows.len(), 1);
        assert_eq!(raw.1.rows.len(), 1);
        pool.close().await;
    }

    #[tokio::test]
    async fn regionstore_mysql_settings_writer_matches_the_pin() {
        let Some(cross) = writer_cross(ObjectStoreKind::Mysql) else {
            eprintln!("regionstore mysql settings writer skipped");
            return;
        };
        settings_writer_swap(cross).await;
    }

    #[tokio::test]
    async fn regionstore_postgres_settings_writer_matches_the_pin() {
        let Some(cross) = writer_cross(ObjectStoreKind::Postgres) else {
            eprintln!("regionstore postgres settings writer skipped");
            return;
        };
        settings_writer_swap(cross).await;
    }
}

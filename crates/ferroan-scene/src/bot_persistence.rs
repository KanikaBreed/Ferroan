// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.OptionalModules/World/NPC/BotPersistenceManager.cs
//     (`BotPersistError` 33–43, `PersistentBotRecord` 48–74, the configuration
//      fields 85–94 and the runtime fields 97–109, `Initialize` 116–167 with
//      its section test 121–127, its `Enabled` test 129–134, its nine reads
//      136–144 and the per-region path 146–152, `InitializeDatabase` 169–224
//      with the WAL pragma 176–181 and the table and three indexes 183–223,
//      `IsEnabled` 234–241, `SetPersistent` 250–380 with its disabled and
//      already-persistent tests 253–260, its capacity call 282–285, its TTL
//      arithmetic 287–292, its appearance serialisation 294–310 and its insert
//      318–364, `RemovePersistent` 385–422, `IsPersistent` 427–431 and
//      `CheckCapacityLimits` 599–647)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The bot persistence file, its schema and its caps (Q632, P5.45a).
//!
//! The pin keeps one SQLite file per region for the persistent bots and
//! rebuilds them when the region loads. This row ports the three parts the
//! TASKS row names — the file, the schema and the caps — and nothing else:
//! [`BotPersistenceConfig`] is the `[BotPersistence]` section as `Initialize`
//! reads it (121–144), [`region_database_file`] is the per-region path it
//! builds from it (146–152), [`PERSISTENT_BOTS_SCHEMA`] and [`SCHEMA_STATEMENTS`]
//! are the table and the three indexes it creates (183–223), [`BotPersistError`]
//! is the eight codes at 33–43, and [`BotPersistenceStore::capacity`] is the
//! three-count test at 599–647 that decides whether one more bot may be stored.
//!
//! What Q633 (P5.45b) added here. The respawn queue, the cleanup pass, the
//! position save and the admin controls the two console commands reach are now
//! in this file — [`BotPersistenceStore::load_persistent_bots`],
//! [`BotPersistenceStore::run_cleanup`], [`BotPersistenceStore::save_all_positions`]
//! and [`BotPersistenceStore::list_active_bots`] with its two clears — each
//! taking the scene reads it makes through [`BotPersistenceWorld`], as this row
//! left `SetPersistent`'s. The console commands' own lines are rendered in
//! `crate::bot` from `BotManager.cs` 1836–1887. The five `bot*` script calls
//! stay on P4.S26 (Q550), and wiring this store into the running frame — the
//! `RegionLoaded` sequence and the timers the frame loop drives at the four
//! intervals of `BotPersistenceManager.cs` 140–144 — is the integration these
//! methods are ready for, not a behaviour this row leaves unport. The outfit and
//! tag maps are P5.47c (Q638), so this row's insert stores SQL NULL in `tags`
//! and `custom_data`: the pin fills `custom_data` with `DBNull.Value` on every
//! insert (357) and takes `tags` from `BotManager.GetBotTags` (313), and
//! Ferroan's bot session holds no tags until Q638.
//!
//! The three reads bound every stored cell the file holds. The pin reads them
//! with no cap — `UUID.Parse(reader.GetString(...))` for the six ids (940–945),
//! `GetString` for the two names (946–947), `DateTime.Parse` for the three
//! timestamps (965–968) and `GetString` behind an `IsDBNull` test for
//! `tags`/`custom_data` (953–954) — and the table declares no length SQLite
//! enforces on any of them (188–215), so a file seeded elsewhere with a wide
//! cell would materialise it in full. Each read's SELECT therefore fetches every
//! such cell through `substr(CAST(cell AS BLOB), 1, bound + 1)` — the cast
//! because `substr` counts characters for a TEXT column — and charges the bytes
//! the fetch carries: the two names against [`NAME_BYTES`] under
//! `region.bot-name-bytes`, every other cell against [`CELL_BYTES`] under
//! `region.bot-persistent-cell-bytes`. What a refusal does to its row follows
//! the column's class: a name, a uuid or a timestamp refuses it, the shape the
//! pin's own parse throws into its catch (975–979, 1324–1327); the two optional
//! columns degrade to the pin's own NULL; and an over-length `expires_at`
//! refuses the row rather than reading as no expiry, which would make it
//! immortal to the cleanup's expiry test (792–797). The record of the two
//! numbers, the per-column behaviour and the deferral it supersedes is
//! `docs/decisions/D-Q633-persistence-read-column-bounds.md`.
//!
//! The scene-side half of `SetPersistent` is the caller's. The pin reads the
//! bot's presence, the parcel under it and its rez rights before it reaches the
//! capacity test (262–285); those are scene and land reads this crate reaches
//! through the frame, and the row that wires them is Q550.
//! [`PersistentBotWrite`] therefore takes the values the pin would have read —
//! the ids, the names, the position, the rotation and the appearance bytes —
//! and the store does the work the pin does in its own file: the disabled and
//! already-persistent tests, the three caps in their order, the TTL arithmetic,
//! the insert and the persistent set.
//!
//! Three behaviours of the pin are worth naming because they are not what a
//! reader expects.
//!
//! The caps have no "unlimited" gate. `CheckCapacityLimits` compares
//! `count >= cap` (611, 624, 636) with no `> 0` test in front, so a configured
//! `0` or a negative value refuses every bot, where the NPC cap of P5.40 treats
//! both as unlimited (`NPCModule.cs` 162–166).
//!
//! The three database failures are not failures. A capacity query that throws
//! answers `REGION_CAP` as a fail-safe deny (642–646), and an insert that throws
//! answers `NOT_FOUND` (374–379), each beside a log line. This port returns the
//! same codes and logs the same cause through `ferroan-diag`, so a refusal
//! still leaves a readout.
//!
//! The persistent set is memory. `m_persistentBotIDs` (104) is filled only by
//! `SetPersistent` (366–367) and emptied by the removals; `Initialize` does not
//! read the table into it, so a store that opens over a file an earlier process
//! wrote starts empty and [`BotPersistenceStore::is_persistent`] answers false
//! for every row until Q633's `LoadPersistentBots` runs.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, TimeDelta, Utc};
use glam::{Quat, Vec3};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use uuid::Uuid;

/// The config section `Initialize` looks up (121). Nini matches the section
/// name exactly, so `[botpersistence]` is not this section and leaves
/// persistence off, as `section-missing` and `section-lower-miss` in
/// `fixtures/bot-persistence/store.txt` record.
pub const SECTION: &str = "BotPersistence";

/// `config.GetString("DatabaseFile", "botpersistence.db")` (136).
pub const DEFAULT_DATABASE_FILE: &str = "botpersistence.db";
/// `config.GetInt("MaxPerParcel", 10)` (137), one of the three caps the row
/// turns into `docs/LIMITS.md` ids.
pub const DEFAULT_MAX_PER_PARCEL: i32 = 10;
/// `config.GetInt("MaxPerOwner", 15)` (138).
pub const DEFAULT_MAX_PER_OWNER: i32 = 15;
/// `config.GetInt("MaxPerRegion", 50)` (139).
pub const DEFAULT_MAX_PER_REGION: i32 = 50;
/// `config.GetBoolean("SeparateAgentPool", false)` (140). Q633 reads it; this
/// row parses it and stores it without acting on it.
pub const DEFAULT_SEPARATE_AGENT_POOL: bool = false;
/// `config.GetInt("DefaultTTL", 604800)` (141), seven days in seconds.
pub const DEFAULT_TTL_SECONDS: i32 = 604_800;
/// `config.GetInt("PositionSaveInterval", 60)` (142). Q633's timer.
pub const DEFAULT_POSITION_SAVE_INTERVAL: i32 = 60;
/// `config.GetInt("CleanupInterval", 21600)` (143), six hours. Q633's timer.
pub const DEFAULT_CLEANUP_INTERVAL: i32 = 21_600;
/// `config.GetInt("RespawnRate", 2)` (144). Q633's stagger.
pub const DEFAULT_RESPAWN_RATE: i32 = 2;

/// Bytes one stored appearance may carry: the same 1 MiB
/// `region.npc-appearance-bytes` puts on an NPC create (Q628), which bounds the
/// same class of value. The pin reads no cap — `SetPersistent` packs the
/// presence's appearance and writes the result (294–310, 353–354) whatever its
/// size — so this is Ferroan's bound, charged before any byte is bound into the
/// statement and reported under [`SET_ROUTE`].
pub const APPEARANCE_BYTES: u64 = 1024 * 1024;

/// Bytes each of the two stored names may carry: the 255 the pin itself writes
/// these strings in (`Util.StringToBytes256` truncates there, `Util.cs`
/// 2880–2883), and the same number `region.npc-name-bytes` and
/// `region.bot-outfit-name-bytes` use. Charged before either is bound or kept,
/// under [`SET_ROUTE`], and charged again on every read that fetches one
/// (Q633), under the route of the read.
pub const NAME_BYTES: u64 = 255;

/// Bytes one other stored cell of `persistent_bots` may carry on a read (Q633):
/// the six uuid cells, the three timestamps and `tags`/`custom_data`. The pin
/// reads all of them with no cap — the six id columns are `UUID.Parse` of
/// `reader.GetString` (940–945, 1310–1311, 1316), the three timestamps are
/// `DateTime.Parse` (965–968), and `tags`/`custom_data` are `GetString` behind an
/// `IsDBNull` test (953–954) — and none of the three declarations bounds a
/// length SQLite enforces (188–215), so a file seeded elsewhere with a wide cell
/// would materialise it in full. 64 KiB is far past the widest cell the pin's own
/// writers produce — 36 characters for a `UUID.ToString()`, the round-trip
/// timestamp's 28, and `NULL` for `custom_data` on every insert (357) with `tags`
/// a JSON array of the bot's tag strings (313–316) — and is the same 64 KiB
/// `extra.bytes` puts on a stored per-object payload. Charged per cell, under the
/// route of the read that fetched it.
pub const CELL_BYTES: u64 = 64 * 1024;

/// The route the store reports a persistence refusal under.
pub const SET_ROUTE: &str = "bot.set-persistent";
/// The route the store reports a removal refusal under.
pub const REMOVE_ROUTE: &str = "bot.remove-persistent";
/// The route the capacity test reports a cap under.
pub const CAPACITY_ROUTE: &str = "bot.capacity";
/// The route a database failure the pin swallows is logged under.
pub const STORE_ROUTE: &str = "bot.persistence";
/// The route `RunCleanup` (778–853) logs its swallowed failure under (851). Q633.
pub const CLEANUP_ROUTE: &str = "bot.cleanup";
/// The route `SaveAllPositions` (684–764) logs its swallowed failure under (762).
/// Q633.
pub const POSITION_SAVE_ROUTE: &str = "bot.position-save";
/// The route `LoadPersistentBots` (903–1016) logs its swallowed load failure
/// under (977). Q633.
pub const LOAD_ROUTE: &str = "bot.load-persistent";
/// The route the admin controls — `DeactivateRecord` (1204), `ClearAll` (1237),
/// `ClearOwner` (1279) and `ListActiveBots` (1326) — log their swallowed failures
/// under. Q633.
pub const ADMIN_ROUTE: &str = "bot.admin";

/// The eight codes `BotPersistError` (33–43) declares. The values are the
/// pin's own literals and the oracle's `error-codes` scenario names each
/// constant beside them, so a reading that shifted the table would not match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotPersistError {
    /// `OK = 0` (35).
    Ok,
    /// `NOT_FOUND = -1` (36): the bot is unknown, the caller does not own it,
    /// or the insert failed (378).
    NotFound,
    /// `NO_PERMISSION = -2` (37). The pin returns it for a missing parcel and
    /// for a failed rez-right test (273, 277); both are scene reads this row
    /// leaves to its caller.
    NoPermission,
    /// `PARCEL_CAP = -3` (38), `MaxPerParcel`.
    ParcelCap,
    /// `OWNER_CAP = -4` (39), `MaxPerOwner`.
    OwnerCap,
    /// `REGION_CAP = -5` (40), `MaxPerRegion`. Also the fail-safe answer of a
    /// capacity query that throws (645).
    RegionCap,
    /// `DISABLED = -6` (41): the section is absent, `Enabled` is false, or the
    /// database did not open.
    Disabled,
    /// `ALREADY = -7` (42): the bot is already in the persistent set.
    Already,
}

impl BotPersistError {
    /// The integer the pin returns. The enum carries no payload, so this is the
    /// whole of the pin's `int` result.
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::Ok => 0,
            Self::NotFound => -1,
            Self::NoPermission => -2,
            Self::ParcelCap => -3,
            Self::OwnerCap => -4,
            Self::RegionCap => -5,
            Self::Disabled => -6,
            Self::Already => -7,
        }
    }
}

/// The `[BotPersistence]` section as `Initialize` (121–144) resolves it.
///
/// The fields are the pin's own (85–94) and the defaults are the field
/// initialisers, not the `GetInt` fallbacks: `Initialize` returns at 126 or 133
/// before it reads any of them, so a missing section or `Enabled = false`
/// leaves the caps at 10, 15 and 50, the TTL at 604800 and the three intervals
/// at 60, 21600 and 2 whatever the section sets. [`Self::disabled`] is that
/// state, and `database_file` is `None` because `m_databasePath` is still null
/// (86): the read at 136 sits below the two returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotPersistenceConfig {
    /// `m_gridEnabled` (85), set at 124, 129 or 165.
    pub enabled: bool,
    /// `m_databasePath` (86), read at 136. `None` until the section is enabled.
    pub database_file: Option<String>,
    /// `m_maxPerParcel` (87), read at 137.
    pub max_per_parcel: i32,
    /// `m_maxPerOwner` (88), read at 138.
    pub max_per_owner: i32,
    /// `m_maxPerRegion` (89), read at 139.
    pub max_per_region: i32,
    /// `m_separateAgentPool` (90), read at 140.
    pub separate_agent_pool: bool,
    /// `m_defaultTTLSeconds` (91), read at 141.
    pub default_ttl_seconds: i32,
    /// `m_positionSaveInterval` (92), read at 142. Q633's timer.
    pub position_save_interval: i32,
    /// `m_cleanupInterval` (93), read at 143. Q633's timer.
    pub cleanup_interval: i32,
    /// `m_respawnRate` (94), read at 144. Q633's stagger.
    pub respawn_rate: i32,
}

impl Default for BotPersistenceConfig {
    /// The field initialisers at 85–94, which is also the state a missing
    /// section or `Enabled = false` leaves (124–126, 130–133).
    fn default() -> Self {
        Self {
            enabled: false,
            database_file: None,
            max_per_parcel: DEFAULT_MAX_PER_PARCEL,
            max_per_owner: DEFAULT_MAX_PER_OWNER,
            max_per_region: DEFAULT_MAX_PER_REGION,
            separate_agent_pool: DEFAULT_SEPARATE_AGENT_POOL,
            default_ttl_seconds: DEFAULT_TTL_SECONDS,
            position_save_interval: DEFAULT_POSITION_SAVE_INTERVAL,
            cleanup_interval: DEFAULT_CLEANUP_INTERVAL,
            respawn_rate: DEFAULT_RESPAWN_RATE,
        }
    }
}

impl BotPersistenceConfig {
    /// A configuration whose section is absent or whose `Enabled` is false:
    /// `m_gridEnabled` false (124, 130) and every other field at its initial
    /// (85–94), because `Initialize` returns before it reads them.
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            database_file: None,
            max_per_parcel: DEFAULT_MAX_PER_PARCEL,
            max_per_owner: DEFAULT_MAX_PER_OWNER,
            max_per_region: DEFAULT_MAX_PER_REGION,
            separate_agent_pool: DEFAULT_SEPARATE_AGENT_POOL,
            default_ttl_seconds: DEFAULT_TTL_SECONDS,
            position_save_interval: DEFAULT_POSITION_SAVE_INTERVAL,
            cleanup_interval: DEFAULT_CLEANUP_INTERVAL,
            respawn_rate: DEFAULT_RESPAWN_RATE,
        }
    }
}

/// The per-region database path, `Initialize` 146–152.
///
/// The pin combines the process base directory with the configured
/// `DatabaseFile`, takes that path's directory, its file name without the
/// extension and its extension, and joins the directory with
/// `<stem>_<region id><ext>`. Three consequences are visible in the result and
/// are why the row names the file `botpersistence_<region id>.db`:
///
/// - an absolute `DatabaseFile` discards the base directory, because
///   `Path.Combine` answers its second argument;
/// - a configured file with no extension keeps none, so the region's file is
///   `botpersistence_<region id>`;
/// - a leading dot is the extension, not part of the name, so `DatabaseFile =
///   ".hidden"` gives `_REGIONID.hidden` — see [`split_stem_and_extension`];
/// - the directory is never empty. `GetDirectoryName` answers null only for a
///   root, and the pin's `dbDir ?? "."` (151) turns that into the working
///   directory.
///
/// `base_directory` is `AppDomain.CurrentDomain.BaseDirectory` (148), which the
/// caller supplies; this function reads no process directory of its own.
#[must_use]
pub fn region_database_file(
    base_directory: &Path,
    database_file: &str,
    region_id: Uuid,
) -> PathBuf {
    let configured = Path::new(database_file);
    let combined = if configured.is_absolute() {
        configured.to_path_buf()
    } else {
        base_directory.join(configured)
    };
    // `Path.Combine(dbDir ?? ".", ...)` (151): a path with no parent has a null
    // directory and becomes the working directory.
    let directory = match combined.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = combined
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, extension) = split_stem_and_extension(&name);
    directory.join(format!("{stem}_{region_id}{extension}"))
}

/// `Path.GetFileNameWithoutExtension` and `Path.GetExtension` over one file
/// name (149–150).
///
/// Measured against .NET 10, and then recorded by the oracle, which creates a
/// file for four of these names and reads its base name back: `.hidden` is
/// `dotfile-database`'s and `trailing.`, `a..b` and `..` are `file-name-split`'s,
/// compared by `the_last_dot_wins_and_a_leading_one_is_an_extension` and
/// `three_configured_names_build_a_different_file_than_the_pin`. There is no
/// dotfile case. The extension is everything from the last `.`, so `.hidden` has
/// the stem
/// empty and the extension `.hidden`, and the pin's join at 151–152 then writes
/// `_REGIONID.hidden`. A `.` in the last position is not an extension —
/// `trailing.` keeps the whole name as its stem and gains nothing — which is
/// also why `..` answers the stem `.` and no extension. A name with no dot has
/// an empty extension.
///
/// | name | stem | extension |
/// | --- | --- | --- |
/// | `botpersistence.db` | `botpersistence` | `.db` |
/// | `a.b.db` | `a.b` | `.db` |
/// | `noext` | `noext` | *(empty)* |
/// | `.hidden` | *(empty)* | `.hidden` |
/// | `trailing.` | `trailing` | *(empty)* |
/// | `..` | `.` | *(empty)* |
/// | `a..b` | `a.` | `.b` |
fn split_stem_and_extension(name: &str) -> (String, String) {
    let Some(index) = name.rfind('.') else {
        return (name.to_owned(), String::new());
    };
    if index + 1 == name.len() {
        return (name[..index].to_owned(), String::new());
    }
    (name[..index].to_owned(), name[index..].to_owned())
}

/// The table and the three indexes, `InitializeDatabase`'s command text
/// (186–221), verbatim from the pin including its blank lines. This is the text
/// the oracle's `schema-columns` scenario is measured against; the statements
/// Ferroan executes are [`SCHEMA_STATEMENTS`], and
/// `the_schema_statements_are_the_pins_schema_verbatim` holds the two together
/// so neither can drift.
pub const PERSISTENT_BOTS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS persistent_bots (
    bot_id          TEXT PRIMARY KEY,
    owner_id        TEXT NOT NULL,
    creator_script  TEXT NOT NULL,
    creator_object  TEXT NOT NULL,
    region_id       TEXT NOT NULL,
    parcel_id       TEXT NOT NULL,

    bot_first_name  TEXT NOT NULL,
    bot_last_name   TEXT NOT NULL,

    position_x      REAL NOT NULL,
    position_y      REAL NOT NULL,
    position_z      REAL NOT NULL,
    rotation_x      REAL NOT NULL DEFAULT 0,
    rotation_y      REAL NOT NULL DEFAULT 0,
    rotation_z      REAL NOT NULL DEFAULT 0,
    rotation_w      REAL NOT NULL DEFAULT 1,

    appearance_data BLOB,

    tags            TEXT,
    custom_data     TEXT,

    active          INTEGER NOT NULL DEFAULT 1,
    deactivation_reason TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    expires_at      TEXT
);

CREATE INDEX IF NOT EXISTS idx_pb_owner ON persistent_bots(owner_id);
CREATE INDEX IF NOT EXISTS idx_pb_region ON persistent_bots(region_id, active);
CREATE INDEX IF NOT EXISTS idx_pb_parcel ON persistent_bots(parcel_id, active);
";

/// The four statements of [`PERSISTENT_BOTS_SCHEMA`] in the pin's order, which
/// is the order `InitializeDatabase` runs them in (183–223). SQLite's own
/// parser takes them one at a time here because sqlx prepares one statement per
/// call; each is a verbatim piece of the const above.
pub const SCHEMA_STATEMENTS: [&str; 4] = [
    "CREATE TABLE IF NOT EXISTS persistent_bots (
    bot_id          TEXT PRIMARY KEY,
    owner_id        TEXT NOT NULL,
    creator_script  TEXT NOT NULL,
    creator_object  TEXT NOT NULL,
    region_id       TEXT NOT NULL,
    parcel_id       TEXT NOT NULL,

    bot_first_name  TEXT NOT NULL,
    bot_last_name   TEXT NOT NULL,

    position_x      REAL NOT NULL,
    position_y      REAL NOT NULL,
    position_z      REAL NOT NULL,
    rotation_x      REAL NOT NULL DEFAULT 0,
    rotation_y      REAL NOT NULL DEFAULT 0,
    rotation_z      REAL NOT NULL DEFAULT 0,
    rotation_w      REAL NOT NULL DEFAULT 1,

    appearance_data BLOB,

    tags            TEXT,
    custom_data     TEXT,

    active          INTEGER NOT NULL DEFAULT 1,
    deactivation_reason TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    expires_at      TEXT
)",
    "CREATE INDEX IF NOT EXISTS idx_pb_owner ON persistent_bots(owner_id)",
    "CREATE INDEX IF NOT EXISTS idx_pb_region ON persistent_bots(region_id, active)",
    "CREATE INDEX IF NOT EXISTS idx_pb_parcel ON persistent_bots(parcel_id, active)",
];

/// The pragma `InitializeDatabase` runs before the table (176–181), for crash
/// safety. It changes the file's journal mode, so the file the pin writes and
/// the file Ferroan writes carry the same `-wal` and `-shm` neighbours.
pub const JOURNAL_MODE_WAL: &str = "PRAGMA journal_mode=WAL;";

/// One bot's stored row: the values `SetPersistent` (250–380) reads out of the
/// scene and then writes.
///
/// The pin takes five arguments and reads the rest from the bot's
/// `ScenePresence`, the parcel under it and the region (262–285, 344–352). Those
/// reads are the caller's — see the module documentation — so the caller hands
/// them over here already resolved.
#[derive(Debug, Clone)]
pub struct PersistentBotWrite {
    /// `bot_id` (188), the bot's own key.
    pub bot_id: Uuid,
    /// `owner_id` (189).
    pub owner_id: Uuid,
    /// `creator_script` (190), the script item that asked for the bot.
    pub creator_script: Uuid,
    /// `creator_object` (191), the part the cleanup pass orphans on.
    pub creator_object: Uuid,
    /// `parcel_id` (193), `parcel.LandData.GlobalID` (279).
    pub parcel_id: Uuid,
    /// `bot_first_name` (195), `sp.Firstname ?? "Bot"` (344).
    pub first_name: String,
    /// `bot_last_name` (196), `sp.Lastname ?? "Resident"` (345).
    pub last_name: String,
    /// `position_x`, `position_y` and `position_z` (198–200),
    /// `sp.AbsolutePosition` (346–348).
    pub position: Vec3,
    /// `rotation_x` to `rotation_w` (201–204), `sp.Rotation` (349–352).
    pub rotation: Quat,
    /// `appearance_data` (206), the bot's own appearance: the UTF-8 bytes of the
    /// LLSD XML `SerializeLLSDXmlString` gives the presence's packed appearance
    /// (294–310). `None` stores SQL NULL, which is what the pin stores when the
    /// presence has no appearance (295–296) or when packing throws (305–309).
    pub appearance: Option<Vec<u8>>,
    /// The `ttlSeconds` argument (251). Zero or negative falls back to
    /// [`BotPersistenceConfig::default_ttl_seconds`] (290).
    pub ttl_seconds: i32,
}

/// Why [`BotPersistenceStore::initialize`] could not open the region's file.
///
/// The pin does not answer an error here: `Initialize` catches (162–166), logs
/// `Failed to initialize database`, sets `m_gridEnabled` false and returns
/// normally, leaving persistence off. Ferroan hands the cause to its caller so
/// the caller can log it and leave the store off the same way; a caller that
/// swallows it reproduces the pin exactly.
#[derive(Debug, thiserror::Error)]
pub enum BotPersistenceError {
    /// The region's file could not be opened or its schema not created.
    #[error("bot persistence database {path}: {source}")]
    Database {
        /// The file the pin would have built (146–152).
        path: PathBuf,
        /// The driver's own cause, which the pin logs at 164.
        #[source]
        source: sqlx::Error,
    },
    /// An enabled section whose `DatabaseFile` is null, which the config read
    /// cannot produce and the pin would combine as a null path.
    #[error("the [BotPersistence] section is enabled with no DatabaseFile")]
    NoDatabaseFile,
    /// The region's file's path carries a `;`, which the pin's
    /// `Data Source={dbPath}` (172) cannot carry: System.Data.SQLite reads that
    /// value as a connection-string keyword, splits the whole string at `;` and
    /// throws on a part with no `=` in it, so the catch at 162–166 logs it and
    /// leaves persistence off with no file opened. The pin's own answer for
    /// `"bots;x.db"` is recorded in `fixtures/bot-persistence/store.txt`'s
    /// `connect-string` scenario; [D254](../../../docs/DECISIONS.md) records the
    /// measurement and the one name this refusal is wider than.
    #[error(
        "bot persistence database {path}: the path carries ';' which the pin's Data Source= cannot carry"
    )]
    SeparatorInDatabasePath {
        /// The file the pin would have built (146–152) and refused to open.
        path: PathBuf,
    },
}

/// The region's persistent-bot store.
///
/// One instance is one region's file. The pin keeps one per `BotManager` and
/// replaces it on every region load (`BotManager.cs` 157, 177, 218–226), which
/// is TB241 and Q633's problem, not this row's.
#[derive(Debug)]
pub struct BotPersistenceStore {
    config: BotPersistenceConfig,
    region_id: Uuid,
    database_file: Option<PathBuf>,
    pool: Option<SqlitePool>,
    /// `m_initialized` (105). [`Self::is_enabled`] is the section's `Enabled`
    /// and this together, so a database that would not open leaves persistence
    /// off exactly as the pin's catch at 162–166 does.
    initialized: bool,
    /// `m_persistentBotIDs` (104). See the module documentation: `Initialize`
    /// does not read the table into it.
    persistent: Mutex<HashSet<Uuid>>,
    /// `m_respawnQueue` (103), the validated records `LoadPersistentBots`
    /// (982–996) queued and `OnRespawnTick` (1065) dequeues one at a time. Q633.
    /// The pin drains it on a `System.Timers.Timer` at `1000 / RespawnRate` ms
    /// (1011–1015); Ferroan's frame loop drives [`Self::respawn_next`] at that
    /// rate once the store is wired, so the queue and the rate are the port and
    /// the timer scheduling is the wiring's.
    respawn_queue: Mutex<VecDeque<PersistentBotRecord>>,
    /// `m_dirtyAppearance` (109): the bots whose appearance changed since the
    /// last save and so get their appearance column rewritten by the next
    /// [`Self::save_all_positions`]. `MarkAppearanceDirty` (560–565) adds,
    /// `SaveAllPositions` (692–697) snapshots and clears, and the removals and
    /// `OnRegionShutdown` (866–874) also touch it. Q633.
    dirty_appearance: Mutex<HashSet<Uuid>>,
}

impl BotPersistenceStore {
    /// `Initialize` (116–167) for the store's own half: build the region's path
    /// (146–152), open it, run the WAL pragma (176–181) and create the table
    /// and the three indexes (183–223).
    ///
    /// A configuration whose section is absent or whose `Enabled` is false
    /// answers `Ok` with [`Self::is_enabled`] false and no file, because the pin
    /// returns at 126 or 133 before it touches the database. An enabled
    /// configuration whose file cannot be opened answers `Err`, which is the
    /// pin's catch at 162–166.
    ///
    /// # Errors
    ///
    /// [`BotPersistenceError::Database`] when the section is enabled and the
    /// file or its schema fails, [`BotPersistenceError::NoDatabaseFile`] when an
    /// enabled section carries no `DatabaseFile`, and
    /// [`BotPersistenceError::SeparatorInDatabasePath`] when the file's path
    /// carries a `;` the pin's `Data Source=` would throw on.
    pub async fn initialize(
        config: &BotPersistenceConfig,
        base_directory: &Path,
        region_id: Uuid,
    ) -> Result<Self, BotPersistenceError> {
        if !config.enabled {
            // 122–134: no section, or `Enabled` false. Nothing is read and no
            // file is built, so `m_databasePath` stays null and the caps stay
            // at their field initials.
            return Ok(Self::off(config, region_id));
        }
        let Some(database_file) = config.database_file.as_deref() else {
            return Err(BotPersistenceError::NoDatabaseFile);
        };
        let path = region_database_file(base_directory, database_file, region_id);
        // The pin hands this joined path to the engine as `Data Source={dbPath}`
        // (172), a connection-string keyword value System.Data.SQLite splits at
        // `;` and reads every other character of literally. A `;` therefore
        // leaves a part with no `=` in it, the parse throws, and the catch at
        // 162–166 logs it and leaves persistence off with no file opened; the
        // fixture's `connect-string` scenario records the pin answering that way
        // for `"bots;x.db"`. Ferroan refuses the same name here rather than open
        // a file the pin would not have opened. The refusal is wider than the
        // pin's throw in one case, a `;` the engine would have read as another
        // keyword pair, and [D254](../../../docs/DECISIONS.md) records it.
        if path.as_os_str().as_encoded_bytes().contains(&b';') {
            return Err(BotPersistenceError::SeparatorInDatabasePath { path });
        }
        // `create_if_missing` is `?mode=rwc`'s `c`, as the pin's
        // `SQLiteConnection.Open` (174) does over a path that need not exist
        // yet. The path reaches `sqlite3_open_v2` as itself and not through a
        // URL, so a `?`, a `%` escape and a `#` name the file they spell, which
        // is what `connect-string` records the pin opening for all three:
        // sqlx-sqlite 0.8.6's `SqliteConnectOptions::from_str` — the parse
        // `PoolOptions::connect` runs — splits at the first `?`
        // (`src/options/parse.rs` 174) and percent-decodes the database part
        // (29), where `filename` is carried untouched to the open
        // (`src/connection/establish.rs` 60-68, 192-198).
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(|source| BotPersistenceError::Database {
                path: path.clone(),
                source,
            })?;
        // 176–181, then 183–223. The pragma runs before the table exactly as
        // the pin runs it, and a failure of either leaves persistence off.
        let opened = async {
            sqlx::query(JOURNAL_MODE_WAL).execute(&pool).await?;
            for statement in SCHEMA_STATEMENTS {
                sqlx::query(statement).execute(&pool).await?;
            }
            Ok::<_, sqlx::Error>(())
        };
        if let Err(source) = opened.await {
            ferroan_db::close_sqlx_pool(&pool).await;
            return Err(BotPersistenceError::Database { path, source });
        }
        Ok(Self {
            config: config.clone(),
            region_id,
            database_file: Some(path),
            pool: Some(pool),
            initialized: true,
            persistent: Mutex::new(HashSet::new()),
            respawn_queue: Mutex::new(VecDeque::new()),
            dirty_appearance: Mutex::new(HashSet::new()),
        })
    }

    /// A store whose section is off: no pool, no file, `m_initialized` false
    /// (105) and the persistent set empty (104).
    fn off(config: &BotPersistenceConfig, region_id: Uuid) -> Self {
        Self {
            config: config.clone(),
            region_id,
            database_file: None,
            pool: None,
            initialized: false,
            persistent: Mutex::new(HashSet::new()),
            respawn_queue: Mutex::new(VecDeque::new()),
            dirty_appearance: Mutex::new(HashSet::new()),
        }
    }

    /// `IsEnabled` (234–241): the section's `Enabled` and that the database
    /// opened. The pin's comment at 238–239 records that a region-level
    /// `AllowBotPersistence` toggle does not exist yet, so nothing else is
    /// consulted.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.config.enabled && self.initialized
    }

    /// `IsPersistent` (427–431). The pin consults no table, so this answers from
    /// memory alone.
    #[must_use]
    pub fn is_persistent(&self, bot: Uuid) -> bool {
        self.set()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&bot)
    }

    /// The region's id, the `region_id` column's value (280).
    #[must_use]
    pub fn region_id(&self) -> Uuid {
        self.region_id
    }

    /// The region's file, once open (146–152).
    #[must_use]
    pub fn database_file(&self) -> Option<&Path> {
        self.database_file.as_deref()
    }

    /// The resolved configuration.
    #[must_use]
    pub const fn config(&self) -> &BotPersistenceConfig {
        &self.config
    }

    fn set(&self) -> &Mutex<HashSet<Uuid>> {
        &self.persistent
    }

    /// `CheckCapacityLimits` (599–647): the three caps in the pin's order, each
    /// a count of active rows, each refused at or above its cap.
    ///
    /// The order is the pin's and is observable: region first (606–613), then
    /// owner (616–626), then parcel (629–638). A store at both the region and
    /// the owner cap answers `RegionCap`, which is what tells this order apart
    /// from any other; the fixture's `caps-defaults` scenario records that case
    /// from the pin.
    ///
    /// There is no unlimited gate. `>=` against a configured `0` or a negative
    /// cap is true for every count, so both refuse every bot — unlike the NPC
    /// cap of P5.40, whose `> 0` test makes the same two values unlimited.
    ///
    /// A query that throws answers `RegionCap` as the pin's fail-safe deny
    /// (642–646) and logs the cause, so a broken database refuses rather than
    /// admitting.
    pub async fn capacity(&self, owner: Uuid, parcel: Uuid) -> BotPersistError {
        let Some(pool) = self.pool.as_ref() else {
            // `IsEnabled` is false. The pin reaches the test only from behind
            // it (253, 387, 465, 658, 780), so this answers DISABLED.
            return BotPersistError::Disabled;
        };
        let region = self.region_id.to_string();
        let owner_id = owner.to_string();
        let parcel_id = parcel.to_string();
        let counts = async {
            let region_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM persistent_bots WHERE region_id = ? AND active = 1",
            )
            .bind(&region)
            .fetch_one(pool)
            .await?;
            let owner_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM persistent_bots
WHERE owner_id = ? AND region_id = ? AND active = 1",
            )
            .bind(&owner_id)
            .bind(&region)
            .fetch_one(pool)
            .await?;
            let parcel_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM persistent_bots WHERE parcel_id = ? AND active = 1",
            )
            .bind(&parcel_id)
            .fetch_one(pool)
            .await?;
            Ok::<_, sqlx::Error>((region_count, owner_count, parcel_count))
        };
        let (region_count, owner_count, parcel_count) = match counts.await {
            Ok(counts) => counts,
            Err(source) => {
                // 642–646: fail safe, deny.
                ferroan_diag::log_error(CAPACITY_ROUTE, &source);
                return BotPersistError::RegionCap;
            }
        };
        let caps = [
            (
                self.config.max_per_region,
                region_count,
                BotPersistError::RegionCap,
                ferroan_diag::BOT_PERSISTENT_PER_REGION,
            ),
            (
                self.config.max_per_owner,
                owner_count,
                BotPersistError::OwnerCap,
                ferroan_diag::BOT_PERSISTENT_PER_OWNER,
            ),
            (
                self.config.max_per_parcel,
                parcel_count,
                BotPersistError::ParcelCap,
                ferroan_diag::BOT_PERSISTENT_PER_PARCEL,
            ),
        ];
        for (cap, count, code, limit) in caps {
            // 611, 624 and 636: `count >= cap`, with no `> 0` gate in front.
            if count >= i64::from(cap) {
                ferroan_diag::refuse(
                    limit,
                    ferroan_diag::Kind::Hard,
                    u64::try_from(cap).unwrap_or(0),
                    u64::try_from(count).unwrap_or(u64::MAX),
                    CAPACITY_ROUTE,
                );
                return code;
            }
        }
        BotPersistError::Ok
    }

    /// `SetPersistent` (250–380) for the store's own half: the disabled and
    /// already-persistent tests (253–260), the capacity test (282–285), the TTL
    /// arithmetic (287–292), the two bounds and the insert (318–364).
    ///
    /// The pin's permission, presence and parcel reads (262–280) are the
    /// caller's; this row does not reach the scene. The insert is the pin's
    /// `INSERT OR REPLACE` with the same column list and the same value order,
    /// so a row written here and a row written by the pin occupy the same
    /// columns. `active` is 1 (336), `tags` and `custom_data` are SQL NULL
    /// (355–357 — the pin writes `DBNull` for `custom_data` on every insert and
    /// takes `tags` from a map Ferroan does not have until Q638), and the three
    /// timestamps are the round-trip text `DateTime.UtcNow.ToString("o")`
    /// produces (358–361).
    ///
    /// An insert that throws answers `NotFound` as the pin does (374–379) and
    /// logs the cause, so this never answers an error.
    pub async fn set_persistent(&self, write: &PersistentBotWrite) -> BotPersistError {
        if !self.is_enabled() {
            return BotPersistError::Disabled;
        }
        // 256–260, before the scene reads the pin makes at 262–280.
        if self.is_persistent(write.bot_id) {
            return BotPersistError::Already;
        }
        // 282–285.
        let cap = self.capacity(write.owner_id, write.parcel_id).await;
        if cap != BotPersistError::Ok {
            return cap;
        }
        // Ferroan's own bounds, which the pin does not have: the appearance and
        // the two names are bytes and text from outside, charged before any of
        // them reaches the statement.
        if !within_bounds(write, SET_ROUTE) {
            return BotPersistError::NotFound;
        }
        let Some(pool) = self.pool.as_ref() else {
            return BotPersistError::Disabled;
        };
        // 287–292.
        let now = Utc::now();
        let effective_ttl = if write.ttl_seconds > 0 {
            write.ttl_seconds
        } else {
            self.config.default_ttl_seconds
        };
        // `DateTime.AddSeconds` of an i32 count cannot leave the `DateTime`
        // range (292), so the checked addition is a formality; a wrapping answer
        // would store a date the pin never could.
        let expires_at = if effective_ttl > 0 {
            TimeDelta::try_seconds(i64::from(effective_ttl))
                .and_then(|delta| now.checked_add_signed(delta))
        } else {
            None
        };
        let created = round_trip(&now);
        let region_id = self.region_id.to_string();
        let appearance = write.appearance.as_deref();
        let inserted = async {
            sqlx::query(
                "INSERT OR REPLACE INTO persistent_bots
    (bot_id, owner_id, creator_script, creator_object, region_id, parcel_id,
     bot_first_name, bot_last_name,
     position_x, position_y, position_z,
     rotation_x, rotation_y, rotation_z, rotation_w,
     appearance_data, tags, custom_data,
     active, created_at, updated_at, expires_at)
VALUES
    (?, ?, ?, ?, ?, ?,
     ?, ?,
     ?, ?, ?,
     ?, ?, ?, ?,
     ?, NULL, NULL,
     1, ?, ?, ?)",
            )
            .bind(write.bot_id.to_string())
            .bind(write.owner_id.to_string())
            .bind(write.creator_script.to_string())
            .bind(write.creator_object.to_string())
            .bind(&region_id)
            .bind(write.parcel_id.to_string())
            .bind(&write.first_name)
            .bind(&write.last_name)
            .bind(write.position.x)
            .bind(write.position.y)
            .bind(write.position.z)
            .bind(write.rotation.x)
            .bind(write.rotation.y)
            .bind(write.rotation.z)
            .bind(write.rotation.w)
            .bind(appearance)
            .bind(&created)
            .bind(&created)
            .bind(expires_at.as_ref().map(round_trip))
            .execute(pool)
            .await?;
            Ok::<_, sqlx::Error>(())
        };
        if let Err(source) = inserted.await {
            // 374–379: the pin logs and answers NOT_FOUND.
            ferroan_diag::log_error(STORE_ROUTE, &source);
            return BotPersistError::NotFound;
        }
        // 366–367.
        self.set()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(write.bot_id);
        BotPersistError::Ok
    }

    /// `RemovePersistent` (385–422): the disabled test, the set test, the
    /// delete and the two set removals.
    ///
    /// The bot carries on as a non-persistent bot, as the pin's comment at 383
    /// says: this deletes the row and forgets the key, and touches no presence.
    /// The pin's permission test (389–390) is the caller's, as in
    /// [`Self::set_persistent`]. A delete that throws answers `NotFound` as the
    /// pin does (416–421).
    pub async fn remove_persistent(&self, bot: Uuid) -> BotPersistError {
        if !self.is_enabled() {
            return BotPersistError::Disabled;
        }
        // 392–396.
        if !self.is_persistent(bot) {
            return BotPersistError::NotFound;
        }
        let Some(pool) = self.pool.as_ref() else {
            return BotPersistError::Disabled;
        };
        let bot_id = bot.to_string();
        let deleted = async {
            sqlx::query("DELETE FROM persistent_bots WHERE bot_id = ?")
                .bind(&bot_id)
                .execute(pool)
                .await?;
            Ok::<_, sqlx::Error>(())
        };
        if let Err(source) = deleted.await {
            ferroan_diag::log_error(REMOVE_ROUTE, &source);
            return BotPersistError::NotFound;
        }
        // 407–411.
        self.set()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&bot);
        BotPersistError::Ok
    }

    /// The journal mode the file reports, read back after the pragma ran.
    ///
    /// This exists so a test can hold the WAL pragma (176–181) against the file
    /// the pin's own `InitializeDatabase` wrote; production code never asks.
    pub async fn journal_mode(&self) -> Option<String> {
        let pool = self.pool.as_ref()?;
        sqlx::query_scalar::<_, String>("PRAGMA journal_mode;")
            .fetch_one(pool)
            .await
            .ok()
    }

    /// Close the pool, so a caller's scratch folder can be removed.
    pub async fn close(&self) {
        if let Some(pool) = self.pool.as_ref() {
            ferroan_db::close_sqlx_pool(pool).await;
        }
    }

    // ── Q633 (P5.45b): respawn, cleanup, position save and admin ────────────

    /// The size of `m_persistentBotIDs` (104), the count `ValidateForRespawn`
    /// (1041) tests the region cap against. It is the in-memory set, not a table
    /// count, so on a store `Initialize` just opened it is zero and the cap
    /// clause never refuses on a fresh load — the pin's behaviour, `Initialize`
    /// (116–167) not reading the table into the set.
    #[must_use]
    pub fn persistent_count(&self) -> usize {
        self.set()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// `MarkAppearanceDirty` (560–565): mark one bot's appearance dirty so the
    /// next [`Self::save_all_positions`] rewrites its appearance column. The
    /// `IsPersistent` gate (561) is the pin's: a bot not in the set is not marked.
    pub fn mark_appearance_dirty(&self, bot: Uuid) {
        if !self.is_persistent(bot) {
            return;
        }
        self.dirty_appearance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(bot);
    }

    /// `DeactivateRecord` (1184–1207): take one row inactive with a reason and
    /// drop it from the persistent set. The `active = 1` guard (1192) means a row
    /// already inactive is left alone and answers no rows. A failure is logged and
    /// swallowed as the pin does (1202–1206), so this never answers an error.
    pub async fn deactivate_record(&self, bot: Uuid, reason: &str) {
        let Some(pool) = self.pool.as_ref() else {
            return;
        };
        let bot_id = bot.to_string();
        let now = round_trip(&Utc::now());
        let deactivated = async {
            sqlx::query(
                "UPDATE persistent_bots SET active = 0, deactivation_reason = ?, updated_at = ?
WHERE bot_id = ? AND active = 1",
            )
            .bind(reason)
            .bind(&now)
            .bind(&bot_id)
            .execute(pool)
            .await?;
            Ok::<_, sqlx::Error>(())
        };
        if let Err(source) = deactivated.await {
            ferroan_diag::log_error(ADMIN_ROUTE, &source);
            return;
        }
        // 1199–1200.
        self.set()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&bot);
    }

    /// `UpdateBotIDInDb` (1155–1175): move a row to the key a respawn gave the bot
    /// when it could not have its old one (1135–1136). A failure is logged and
    /// swallowed as the pin does (1170–1174).
    pub async fn update_bot_id_in_db(&self, old_id: Uuid, new_id: Uuid) {
        let Some(pool) = self.pool.as_ref() else {
            return;
        };
        let old = old_id.to_string();
        let new = new_id.to_string();
        let now = round_trip(&Utc::now());
        let updated = async {
            sqlx::query("UPDATE persistent_bots SET bot_id = ?, updated_at = ? WHERE bot_id = ?")
                .bind(&new)
                .bind(&now)
                .bind(&old)
                .execute(pool)
                .await?;
            Ok::<_, sqlx::Error>(())
        };
        if let Err(source) = updated.await {
            ferroan_diag::log_error(STORE_ROUTE, &source);
        }
    }

    /// `SpawnBot`'s persistent-set move (1138–1142): drop the old key and add the
    /// new one, the two steps a respawn takes once the NPC is back. Memory only;
    /// the row move is [`Self::update_bot_id_in_db`].
    pub fn move_persistent_id(&self, old_id: Uuid, new_id: Uuid) {
        let mut set = self
            .set()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set.remove(&old_id);
        set.insert(new_id);
    }

    /// Bound a region read at the configured `MaxPerRegion`.
    ///
    /// The pin reads every active row of the region with no `LIMIT` (922–931 for
    /// the load, 806 for the orphan sweep, 1296–1301 for the list); the only
    /// thing keeping that read bounded is the write-side invariant at 606–613,
    /// where a row is inserted only while the region's active count is below the
    /// cap. A store file holding more active rows than the cap — a cap lowered
    /// between restarts, or one seeded elsewhere — breaks that invariant, and
    /// each read would size a `Vec`, a per-row loop and the respawn queue from
    /// the unbounded count. Each read fetches one row past the cap to tell "at
    /// the cap" from "over it"; this reports `region.bot-persistent-active-rows`
    /// under the read's `route` and keeps the cap's worth when the file holds
    /// more. A legitimate region — active rows at or below the cap — is never
    /// truncated and never reports, so the bound changes nothing the pin's own
    /// write path allows.
    fn bound_active_rows(&self, rows: &mut Vec<sqlx::sqlite::SqliteRow>, route: &str) {
        let cap = usize::try_from(self.config.max_per_region).unwrap_or(0);
        if rows.len() > cap {
            ferroan_diag::refuse(
                ferroan_diag::BOT_PERSISTENT_ACTIVE_ROWS,
                ferroan_diag::Kind::Hard,
                u64::try_from(self.config.max_per_region).unwrap_or(0),
                rows.len() as u64,
                route,
            );
            rows.truncate(cap);
        }
    }

    /// `ListActiveBots` (1287–1330): the active rows of this region in the
    /// SELECT's `created_at ASC` order (1301), the ten columns the `list
    /// persistent bots` console command prints. A query or row that fails is
    /// logged and answers the empty list, as the pin's catch (1324–1327) does.
    /// The read is bounded at `MaxPerRegion` by [`Self::bound_active_rows`], and
    /// every stored text cell of it is fetched through a bounded `substr` and
    /// charged by [`Self::active_bot_from_row`], the module's read paragraph
    /// naming the two ids and what a refusal does to the row.
    pub async fn list_active_bots(&self) -> Vec<ActiveBot> {
        let Some(pool) = self.pool.as_ref() else {
            return Vec::new();
        };
        let region = self.region_id.to_string();
        // Every stored text cell of this read is fetched through
        // `substr(CAST(cell AS BLOB), 1, bound + 1)` and charged by
        // `active_bot_from_row`, so a file seeded elsewhere with a wide cell
        // reports instead of materialising it. The cast is what makes the
        // fetch byte-exact: `substr` counts characters for a TEXT column. The
        // `ORDER BY` names the table's own column, because an unqualified
        // `created_at` now matches the bounded fetch's alias and not the column
        // the pin orders by (1301).
        let rows = async {
            sqlx::query(
                "SELECT substr(CAST(bot_id AS BLOB), 1, ?4) AS bot_id,
       substr(CAST(owner_id AS BLOB), 1, ?4) AS owner_id,
       substr(CAST(bot_first_name AS BLOB), 1, ?3) AS bot_first_name,
       substr(CAST(bot_last_name AS BLOB), 1, ?3) AS bot_last_name,
       position_x, position_y, position_z,
       substr(CAST(parcel_id AS BLOB), 1, ?4) AS parcel_id,
       substr(CAST(created_at AS BLOB), 1, ?4) AS created_at,
       substr(CAST(expires_at AS BLOB), 1, ?4) AS expires_at
FROM persistent_bots
WHERE region_id = ?1 AND active = 1
ORDER BY persistent_bots.created_at ASC
LIMIT ?2",
            )
            .bind(&region)
            .bind(self.config.max_per_region.max(0).saturating_add(1))
            .bind(fetch_length(NAME_BYTES))
            .bind(fetch_length(CELL_BYTES))
            .fetch_all(pool)
            .await
        };
        let mut rows = match rows.await {
            Ok(rows) => rows,
            Err(source) => {
                ferroan_diag::log_error(ADMIN_ROUTE, &source);
                return Vec::new();
            }
        };
        self.bound_active_rows(&mut rows, ADMIN_ROUTE);
        let mut result = Vec::with_capacity(rows.len());
        for row in &rows {
            let parsed = self.active_bot_from_row(row, ADMIN_ROUTE);
            match parsed {
                Some(bot) => result.push(bot),
                None => {
                    // The pin's `UUID.Parse`/`DateTime.Parse` (1310–1318) throw on
                    // a column that is not one, and the catch at 1324 logs and
                    // answers the list built so far. Ferroan logs and answers the
                    // rows it could read.
                    ferroan_diag::log_error(ADMIN_ROUTE, &ReadFailure);
                    break;
                }
            }
        }
        result
    }

    /// One row of [`Self::list_active_bots`]' read. Every stored text cell is
    /// bounded in SQL and charged here: a refused name, uuid or timestamp
    /// refuses the row, which is the shape the pin's `UUID.Parse` and
    /// `DateTime.Parse` (1310–1318) throw into its catch (1324–1327), and the
    /// caller answers the list built so far.
    fn active_bot_from_row(&self, row: &sqlx::sqlite::SqliteRow, route: &str) -> Option<ActiveBot> {
        use sqlx::Row;
        // The three position columns are REAL, which sqlx-sqlite decodes as f64;
        // the pin wrote f32 values (948–949), so the f64→f32 cast is exact.
        Some(ActiveBot {
            bot_id: bounded_uuid(row, "bot_id", route)?,
            owner_id: bounded_uuid(row, "owner_id", route)?,
            first_name: bounded_name(row, "bot_first_name", route)?,
            last_name: bounded_name(row, "bot_last_name", route)?,
            position: Vec3::new(
                row.try_get::<f64, _>("position_x").ok()? as f32,
                row.try_get::<f64, _>("position_y").ok()? as f32,
                row.try_get::<f64, _>("position_z").ok()? as f32,
            ),
            parcel_id: bounded_uuid(row, "parcel_id", route)?,
            created_at: bounded_time(row, "created_at", route)?,
            expires_at: bounded_expiry(row, route)?,
        })
    }

    /// `ClearAllPersistentBots` (1212–1240): take every active row of this region
    /// inactive with reason `admin_clear` and empty the persistent set, answering
    /// the rows it took. A failure is logged and answers zero, as the pin's catch
    /// (1235–1239) does.
    pub async fn clear_all_persistent_bots(&self) -> usize {
        let Some(pool) = self.pool.as_ref() else {
            return 0;
        };
        let region = self.region_id.to_string();
        let now = round_trip(&Utc::now());
        let cleared = async {
            let result = sqlx::query(
                "UPDATE persistent_bots SET active = 0, deactivation_reason = 'admin_clear', updated_at = ?
WHERE region_id = ? AND active = 1",
            )
            .bind(&now)
            .bind(&region)
            .execute(pool)
            .await?;
            Ok::<_, sqlx::Error>(result.rows_affected() as usize)
        };
        match cleared.await {
            Ok(count) => {
                // 1228–1229.
                self.set()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clear();
                count
            }
            Err(source) => {
                ferroan_diag::log_error(ADMIN_ROUTE, &source);
                0
            }
        }
    }

    /// `ClearOwnerPersistentBots` (1245–1282): take every active row of this
    /// region owned by `owner` inactive with reason `admin_clear_owner`, then
    /// rebuild the persistent set dropping the ids `world.bot_owner` attributes to
    /// that owner (1262–1273), answering the rows it took. A failure is logged and
    /// answers zero, as the pin's catch (1277–1281) does.
    pub async fn clear_owner_persistent_bots(
        &self,
        owner: Uuid,
        world: &impl BotPersistenceWorld,
    ) -> usize {
        let Some(pool) = self.pool.as_ref() else {
            return 0;
        };
        let region = self.region_id.to_string();
        let owner_id = owner.to_string();
        let now = round_trip(&Utc::now());
        let cleared = async {
            let result = sqlx::query(
                "UPDATE persistent_bots SET active = 0, deactivation_reason = 'admin_clear_owner', updated_at = ?
WHERE region_id = ? AND owner_id = ? AND active = 1",
            )
            .bind(&now)
            .bind(&region)
            .bind(&owner_id)
            .execute(pool)
            .await?;
            Ok::<_, sqlx::Error>(result.rows_affected() as usize)
        };
        match cleared.await {
            Ok(count) => {
                // 1262–1273: rebuild the set, dropping this owner's bots. The
                // owners are resolved *outside* the lock and the set is then taken
                // once: `world.bot_owner` is a caller-supplied read that may re-enter
                // the store, and calling it while the set's mutex is held would
                // deadlock a non-reentrant lock the moment the scene's `GetBotOwner`
                // asks the store anything (1268's `GetBotOwner` is the pin's own read
                // here, made safe by never crossing it with the guard).
                let ids: Vec<Uuid> = self
                    .set()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .iter()
                    .copied()
                    .collect();
                let owned: Vec<Uuid> = ids
                    .into_iter()
                    .filter(|id| world.bot_owner(*id) == owner)
                    .collect();
                let mut set = self
                    .set()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                for id in owned {
                    set.remove(&id);
                }
                count
            }
            Err(source) => {
                ferroan_diag::log_error(ADMIN_ROUTE, &source);
                0
            }
        }
    }

    /// `RunCleanup` (778–853): expire the rows whose `expires_at` has passed and
    /// orphan the rows whose creator object is gone, both for this region only.
    ///
    /// The expiry is the pin's text comparison (792–797): `expires_at < @now`
    /// against the round-trip text, sound only while every value carries the same
    /// fixed-width form, which [`round_trip`] guarantees. The orphan sweep (800–
    /// 841) reads each active row's `creator_object`, and a row whose creator
    /// parses and `world.creator_object_exists` answers false for is taken
    /// inactive with reason `orphaned` and dropped from the persistent set; a row
    /// whose creator does not parse is left alone, as the pin's `UUID.TryParse`
    /// (814) leaves it. A failure is logged once and stops the sweep where the
    /// pin's single catch (849–852) stops it: the expiry and the orphan-read
    /// failures answer the counts so far, and an orphan whose UPDATE (833) throws
    /// breaks the loop — its removal from the set (836–840) sits after 833 and the
    /// throw skips it, later orphans are not attempted, and the rows the pin's
    /// autocommit already wrote stay written. The orphan sweep's read is bounded at
    /// `MaxPerRegion` by [`Self::bound_active_rows`], which reports
    /// `region.bot-persistent-active-rows` when a file holds more active rows
    /// than the cap, and its two cells are fetched through a bounded `substr`
    /// and charged under `region.bot-persistent-cell-bytes`: a wide one leaves
    /// the row alone, the answer the pin's `UUID.TryParse` (814) gives a creator
    /// that does not parse.
    pub async fn run_cleanup(&self, world: &impl BotPersistenceWorld) -> CleanupReport {
        let Some(pool) = self.pool.as_ref() else {
            return CleanupReport::default();
        };
        let region = self.region_id.to_string();
        let now = round_trip(&Utc::now());
        let mut report = CleanupReport::default();
        // 1. Mark expired bots inactive (790–798).
        let expired = async {
            let result = sqlx::query(
                "UPDATE persistent_bots SET active = 0, deactivation_reason = 'expired'
WHERE region_id = ? AND active = 1 AND expires_at IS NOT NULL AND expires_at < ?",
            )
            .bind(&region)
            .bind(&now)
            .execute(pool)
            .await?;
            Ok::<_, sqlx::Error>(result.rows_affected() as usize)
        };
        match expired.await {
            Ok(count) => report.expired = count,
            Err(source) => {
                ferroan_diag::log_error(CLEANUP_ROUTE, &source);
                return report;
            }
        }
        // 2. Collect the orphaned rows (800–823): active rows whose creator object
        // parses and is gone. Bounded at `MaxPerRegion` by `bound_active_rows`.
        // The sweep's two cells are fetched through the same bounded `substr` as
        // the other two reads', so a wide `bot_id` or `creator_object` in a file
        // seeded elsewhere reports instead of materialising.
        let orphans = async {
            sqlx::query(
                "SELECT substr(CAST(bot_id AS BLOB), 1, ?3) AS bot_id,
       substr(CAST(creator_object AS BLOB), 1, ?3) AS creator_object
FROM persistent_bots
WHERE region_id = ?1 AND active = 1
LIMIT ?2",
            )
            .bind(&region)
            .bind(self.config.max_per_region.max(0).saturating_add(1))
            .bind(fetch_length(CELL_BYTES))
            .fetch_all(pool)
            .await
        };
        let mut orphans = match orphans.await {
            Ok(orphans) => orphans,
            Err(source) => {
                ferroan_diag::log_error(CLEANUP_ROUTE, &source);
                return report;
            }
        };
        self.bound_active_rows(&mut orphans, CLEANUP_ROUTE);
        let mut to_orphan = Vec::new();
        for row in &orphans {
            // A cell past the bound reports and leaves the row alone, the same
            // answer the pin's `UUID.TryParse` (814) gives a creator that does
            // not parse.
            let Some(bot_id) = bounded_store_cell(row, "bot_id", CLEANUP_ROUTE) else {
                continue;
            };
            let Some(creator) = bounded_store_cell(row, "creator_object", CLEANUP_ROUTE) else {
                continue;
            };
            // 814: `UUID.TryParse` — an unparseable creator is never orphaned.
            let Ok(creator_uuid) = Uuid::parse_str(&creator) else {
                continue;
            };
            if !world.creator_object_exists(creator_uuid) {
                to_orphan.push((bot_id, creator_uuid));
            }
        }
        // 3. Deactivate each orphan and drop it from the set (825–841).
        for (bot_id, _) in &to_orphan {
            let deactivated = async {
                sqlx::query(
                    "UPDATE persistent_bots SET active = 0, deactivation_reason = 'orphaned'
WHERE bot_id = ? AND active = 1",
                )
                .bind(bot_id)
                .execute(pool)
                .await
            };
            match deactivated.await {
                Ok(result) => {
                    report.orphaned += result.rows_affected() as usize;
                    // 836–840: the removal sits after the UPDATE (833), so the
                    // pin's throw skips it and the failed orphan stays in the
                    // set; an UPDATE that succeeded and matched no row removes.
                    if let Ok(bot_uuid) = Uuid::parse_str(bot_id) {
                        self.set()
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .remove(&bot_uuid);
                    }
                }
                Err(source) => {
                    // 833's throw unwinds the loop inside the single try (787):
                    // the catch (849–852) logs once and the sweep stops here.
                    ferroan_diag::log_error(CLEANUP_ROUTE, &source);
                    break;
                }
            }
        }
        report
    }

    /// `SaveAllPositions` (684–764): rewrite the position, rotation and — for a
    /// dirty bot whose presence still carries an appearance — the appearance
    /// column of every active row this store holds, in one transaction, and clear
    /// the dirty set. `world.presence_pose` supplies what the pin reads off
    /// `m_scene.GetScenePresence` (705, 743–752); a bot whose presence is gone is
    /// skipped (706). The dirty set is snapshotted and cleared before the writes
    /// (692–697), so a bot that was dirty but is skipped or refused stays cleared,
    /// as the pin's does. A row whose UPDATE throws aborts the save the way the
    /// pin's single catch (760–763) does: the transaction rolls back — nothing is
    /// saved — the method answers 0 and one error is logged. An over-size
    /// appearance — past [`APPEARANCE_BYTES`], the bound the insert charges under
    /// its own route — is refused with a `region.bot-appearance-bytes` report
    /// under the save's route, and the row falls back to the pin's own
    /// position-and-rotation statement (735–741), so the position still saves and
    /// the over-size bytes never reach the file.
    ///
    /// Answers how many rows it wrote, which the pin's void return does not; the
    /// frame loop and the tests read it, the pin's behaviour does not depend on it.
    pub async fn save_all_positions(&self, world: &impl BotPersistenceWorld) -> usize {
        let Some(pool) = self.pool.as_ref() else {
            return 0;
        };
        let bot_ids: Vec<Uuid> = self
            .set()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .copied()
            .collect();
        if bot_ids.is_empty() {
            return 0;
        }
        // 692–697: snapshot and clear the dirty set.
        let dirty: HashSet<Uuid> = self
            .dirty_appearance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .drain()
            .collect();
        let now = round_trip(&Utc::now());
        let mut written = 0usize;
        let mut transaction = match pool.begin().await {
            Ok(transaction) => transaction,
            Err(source) => {
                ferroan_diag::log_error(POSITION_SAVE_ROUTE, &source);
                return 0;
            }
        };
        for bot_id in &bot_ids {
            let Some(pose) = world.presence_pose(*bot_id) else {
                // 706: no presence, no write.
                continue;
            };
            let id = bot_id.to_string();
            // 710: `dirtySet.Contains(botID) && sp.Appearance != null`. The
            // appearance is bytes a presence carries, so Ferroan's bound charges
            // it before the statement — the same `region.bot-appearance-bytes`
            // the insert charges — and an over-size one falls back to the pin's
            // own position-and-rotation statement (735–741) instead of reaching
            // the file; a non-dirty bot's appearance is not written either way,
            // so it is not charged either.
            let appearance = if dirty.contains(bot_id) {
                pose.appearance
                    .and_then(|bytes| charge_appearance(bytes, POSITION_SAVE_ROUTE))
            } else {
                None
            };
            let with_appearance = appearance.is_some();
            let outcome = if with_appearance {
                // 723–731: position, rotation and appearance.
                sqlx::query(
                    "UPDATE persistent_bots SET
    position_x = ?, position_y = ?, position_z = ?,
    rotation_x = ?, rotation_y = ?, rotation_z = ?, rotation_w = ?,
    appearance_data = ?, updated_at = ?
WHERE bot_id = ? AND active = 1",
                )
                .bind(pose.position.x)
                .bind(pose.position.y)
                .bind(pose.position.z)
                .bind(pose.rotation.x)
                .bind(pose.rotation.y)
                .bind(pose.rotation.z)
                .bind(pose.rotation.w)
                .bind(appearance)
                .bind(&now)
                .bind(&id)
                .execute(&mut *transaction)
                .await
            } else {
                // 735–741: position and rotation only.
                sqlx::query(
                    "UPDATE persistent_bots SET
    position_x = ?, position_y = ?, position_z = ?,
    rotation_x = ?, rotation_y = ?, rotation_z = ?, rotation_w = ?,
    updated_at = ?
WHERE bot_id = ? AND active = 1",
                )
                .bind(pose.position.x)
                .bind(pose.position.y)
                .bind(pose.position.z)
                .bind(pose.rotation.x)
                .bind(pose.rotation.y)
                .bind(pose.rotation.z)
                .bind(pose.rotation.w)
                .bind(&now)
                .bind(&id)
                .execute(&mut *transaction)
                .await
            };
            match outcome {
                Ok(result) => written += result.rows_affected() as usize,
                Err(source) => {
                    // 753's throw unwinds the foreach inside the single try
                    // (699), and the catch (760–763) logs once: the `using` at
                    // 701 disposes the transaction uncommitted, so nothing is
                    // saved. Roll it back here and answer 0 — the rows the
                    // statements before the throw wrote are not persisted. A
                    // rollback that itself fails logs under the same route; the
                    // pin has no counterpart, the path being unreachable while
                    // the connection lives.
                    ferroan_diag::log_error(POSITION_SAVE_ROUTE, &source);
                    if let Err(rollback) = transaction.rollback().await {
                        ferroan_diag::log_error(POSITION_SAVE_ROUTE, &rollback);
                    }
                    return 0;
                }
            }
        }
        if let Err(source) = transaction.commit().await {
            ferroan_diag::log_error(POSITION_SAVE_ROUTE, &source);
        }
        written
    }

    /// `LoadPersistentBots` (903–1016): run the cleanup first (914), read every
    /// active row of this region in `created_at ASC` order (922–931), validate
    /// each (`ValidateForRespawn`, 1018–1046), deactivate the refusals and queue
    /// the rest. Answers the [`RespawnPlan`]: the queue, the deactivated count and
    /// the stagger interval `1000 / max(1, RespawnRate)` (1011), or a `None`
    /// interval when the queue is empty and the pin starts no timer (1000–1005).
    ///
    /// A disabled store answers the empty plan without touching the table (905–
    /// 909). A load that fails is logged and answers the empty plan, as the pin's
    /// catch (975–979) does. The queue is stored for [`Self::respawn_next`]; the
    /// spawn each dequeue feeds is the caller's, as Q632 left `SetPersistent`'s
    /// scene half. The active-row read is bounded at `MaxPerRegion` by
    /// [`Self::bound_active_rows`], which reports `region.bot-persistent-active-
    /// rows` when a file holds more active rows than the cap, so the queue it
    /// builds never exceeds the cap. Each record's `appearance_data` column is
    /// bounded like the save's write: the SELECT fetches it through
    /// `substr(appearance_data, 1, APPEARANCE_BYTES + 1)` and
    /// `charge_appearance` refuses what the fetch carries, so a file seeded
    /// elsewhere with an over-size blob never materialises it — the column
    /// reads as no appearance under the load's route, and with the row-count
    /// bound the load's memory stays bounded. Every other stored text cell of
    /// the row is bounded the same way and charged by
    /// [`Self::persistent_bot_from_row`]: the two names under
    /// `region.bot-name-bytes`, the six uuid cells, the three timestamps and the
    /// two optional columns under `region.bot-persistent-cell-bytes`, the
    /// module's read paragraph naming what each class's refusal does.
    pub async fn load_persistent_bots(&self, world: &impl BotPersistenceWorld) -> RespawnPlan {
        if !self.is_enabled() {
            return RespawnPlan::default();
        }
        // 1. Run cleanup first (914).
        let cleanup = self.run_cleanup(world).await;
        let _ = cleanup;
        // 2. Load all active records (917–979).
        let Some(pool) = self.pool.as_ref() else {
            return RespawnPlan::default();
        };
        let region = self.region_id.to_string();
        // Every stored cell of this read is bounded in SQL, so nothing a file
        // seeded elsewhere holds wider than its bound is ever materialised and
        // the charges below measure fetches that carry at most one byte past
        // their bound — the refuse-before-allocate shape D160 records for the
        // glob and substitution bounds. The appearance fetch is at most one byte
        // past `APPEARANCE_BYTES`; the two names at most one past `NAME_BYTES`;
        // every other text cell at most one past `CELL_BYTES`, through a cast
        // that makes `substr` count bytes rather than characters. The `ORDER BY`
        // names the table's own column, because an unqualified `created_at` now
        // matches the bounded fetch's alias and not the column the pin orders by
        // (931).
        let appearance_fetch = fetch_length(APPEARANCE_BYTES);
        let rows = async {
            sqlx::query(
                "SELECT substr(CAST(bot_id AS BLOB), 1, ?4) AS bot_id,
       substr(CAST(owner_id AS BLOB), 1, ?4) AS owner_id,
       substr(CAST(creator_script AS BLOB), 1, ?4) AS creator_script,
       substr(CAST(creator_object AS BLOB), 1, ?4) AS creator_object,
       substr(CAST(region_id AS BLOB), 1, ?4) AS region_id,
       substr(CAST(parcel_id AS BLOB), 1, ?4) AS parcel_id,
       substr(CAST(bot_first_name AS BLOB), 1, ?3) AS bot_first_name,
       substr(CAST(bot_last_name AS BLOB), 1, ?3) AS bot_last_name,
       position_x, position_y, position_z,
       rotation_x, rotation_y, rotation_z, rotation_w,
       substr(appearance_data, 1, ?5) AS appearance_data,
       substr(CAST(tags AS BLOB), 1, ?4) AS tags,
       substr(CAST(custom_data AS BLOB), 1, ?4) AS custom_data,
       substr(CAST(created_at AS BLOB), 1, ?4) AS created_at,
       substr(CAST(updated_at AS BLOB), 1, ?4) AS updated_at,
       substr(CAST(expires_at AS BLOB), 1, ?4) AS expires_at
FROM persistent_bots
WHERE region_id = ?1 AND active = 1
ORDER BY persistent_bots.created_at ASC
LIMIT ?2",
            )
            .bind(&region)
            .bind(self.config.max_per_region.max(0).saturating_add(1))
            .bind(fetch_length(NAME_BYTES))
            .bind(fetch_length(CELL_BYTES))
            .bind(appearance_fetch)
            .fetch_all(pool)
            .await
        };
        let mut rows = match rows.await {
            Ok(rows) => rows,
            Err(source) => {
                ferroan_diag::log_error(LOAD_ROUTE, &source);
                return RespawnPlan::default();
            }
        };
        self.bound_active_rows(&mut rows, LOAD_ROUTE);
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            match self.persistent_bot_from_row(row, LOAD_ROUTE) {
                Some(record) => records.push(record),
                None => {
                    ferroan_diag::log_error(LOAD_ROUTE, &ReadFailure);
                    return RespawnPlan::default();
                }
            }
        }
        // 3. Validate each record (981–996).
        let mut queue = Vec::new();
        let mut deactivated = 0usize;
        for record in records {
            match self.validate_for_respawn(&record, world) {
                Some(reason) => {
                    self.deactivate_record(record.bot_id, &reason).await;
                    deactivated += 1;
                }
                None => queue.push(record),
            }
        }
        // 4. The stagger interval (998–1015).
        let to_spawn = queue.len();
        let interval_ms = if to_spawn == 0 {
            None
        } else {
            Some(1000.0 / f64::from(i32::max(1, self.config.respawn_rate)))
        };
        // Store the queue for `respawn_next`.
        {
            let mut stored = self
                .respawn_queue
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            stored.clear();
            stored.extend(queue.iter().cloned());
        }
        RespawnPlan {
            queue,
            deactivated,
            interval_ms,
        }
    }

    /// One row of [`Self::load_persistent_bots`]' read. Every stored cell is
    /// bounded in SQL and charged here: a refused name, uuid or timestamp
    /// refuses the row and the caller answers the empty plan, the shape the
    /// pin's `UUID.Parse` and `DateTime.Parse` (940–945, 965–968) throw into its
    /// catch (975–979); the two optional columns degrade to the pin's own absent
    /// shape instead, as the appearance column does.
    fn persistent_bot_from_row(
        &self,
        row: &sqlx::sqlite::SqliteRow,
        route: &str,
    ) -> Option<PersistentBotRecord> {
        use sqlx::Row;
        Some(PersistentBotRecord {
            bot_id: bounded_uuid(row, "bot_id", route)?,
            owner_id: bounded_uuid(row, "owner_id", route)?,
            creator_script: bounded_uuid(row, "creator_script", route)?,
            creator_object: bounded_uuid(row, "creator_object", route)?,
            region_id: bounded_uuid(row, "region_id", route)?,
            parcel_id: bounded_uuid(row, "parcel_id", route)?,
            first_name: bounded_name(row, "bot_first_name", route)?,
            last_name: bounded_name(row, "bot_last_name", route)?,
            position: Vec3::new(
                row.try_get::<f64, _>("position_x").ok()? as f32,
                row.try_get::<f64, _>("position_y").ok()? as f32,
                row.try_get::<f64, _>("position_z").ok()? as f32,
            ),
            rotation: Quat::from_xyzw(
                row.try_get::<f64, _>("rotation_x").ok()? as f32,
                row.try_get::<f64, _>("rotation_y").ok()? as f32,
                row.try_get::<f64, _>("rotation_z").ok()? as f32,
                row.try_get::<f64, _>("rotation_w").ok()? as f32,
            ),
            // The column is bounded like the write side, and the fetch is
            // bounded too: the load's SELECT carries
            // `substr(appearance_data, 1, APPEARANCE_BYTES + 1)`, so an over-size
            // blob is never materialised — the charge measures a fetch that can
            // carry at most one byte past the bound and refuses it. The refused
            // column reads as no appearance, the shape the pin has for a presence
            // without one (295–296), and reports.
            appearance: row
                .try_get::<Option<Vec<u8>>, _>("appearance_data")
                .ok()
                .flatten()
                .and_then(|bytes| charge_appearance(bytes, route)),
            // Both columns are optional, so a cell past the bound degrades to
            // the pin's own absent shape — SQL NULL (953–954), which is what
            // every row Ferroan and the pin write holds today — and reports,
            // instead of refusing a row whose respawn needs neither column.
            tags_json: bounded_store_cell(row, "tags", route),
            custom_data_json: bounded_store_cell(row, "custom_data", route),
            created_at: bounded_time(row, "created_at", route)?,
            updated_at: bounded_time(row, "updated_at", route)?,
            expires_at: bounded_expiry(row, route)?,
        })
    }

    /// `ValidateForRespawn` (1018–1046): `None` when the record may respawn, the
    /// pin's refusal reason otherwise. The four checks in the pin's order — the
    /// parcel under the position, the owner's rez rights there, the owner's ban,
    /// then the region cap against the in-memory set (1041), which is zero on a
    /// fresh load so the cap clause never refuses one.
    fn validate_for_respawn(
        &self,
        record: &PersistentBotRecord,
        world: &impl BotPersistenceWorld,
    ) -> Option<String> {
        // 1021–1029: the parcel under the position, else `parcel_not_found`. The
        // `else` is the pin's `if (parcel == null) return "parcel_not_found"`; a
        // `?` here would answer the function's `None` — its "valid" — and queue a
        // bot under no parcel.
        let Some(parcel) = world.parcel_at(record.position.x, record.position.y) else {
            return Some("parcel_not_found".to_owned());
        };
        // 1031–1032: the owner's rez rights there, else `permission_denied`.
        let agent_group = world.agent_group_id(record.owner_id);
        if !check_rez_rights(record.owner_id, &parcel, agent_group) {
            return Some("permission_denied".to_owned());
        }
        // 1034–1036: the owner banned from the region.
        if world.owner_banned(record.owner_id) {
            return Some("owner_banned".to_owned());
        }
        // 1038–1043: the region cap against the in-memory set. The cap is a
        // signed config value, converted with the same guard `bound_active_rows`
        // uses rather than `as usize`, which wrapped a negative cap to
        // `usize::MAX` and so never refused while the read bound truncated every
        // row; `unwrap_or(0)` makes a negative cap refuse every record, as the
        // pin's `count >= m_maxPerRegion` does for a negative `m_maxPerRegion`.
        let cap = usize::try_from(self.config.max_per_region).unwrap_or(0);
        if self.persistent_count() >= cap {
            return Some("cap_exceeded".to_owned());
        }
        None
    }

    /// `OnRespawnTick`'s dequeue (1065): the next record to spawn, or `None` when
    /// the queue is empty — the pin's `m_respawnQueue.Count == 0` case (1050–
    /// 1058), which stops and disposes the respawn timer. The spawn the record
    /// feeds (`SpawnBot`, 1069–1153) is the caller's: it reseats the NPC, applies
    /// the saved appearance and rotation, and reports the outcome back through
    /// [`Self::update_bot_id_in_db`], [`Self::move_persistent_id`] and
    /// [`Self::deactivate_record`].
    #[must_use]
    pub fn respawn_next(&self) -> Option<PersistentBotRecord> {
        self.respawn_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
    }

    /// Whether the respawn queue still holds records, the `m_respawnQueue.Count
    /// == 0` test (1050) that tells the frame loop the stagger is done.
    #[must_use]
    pub fn respawn_pending(&self) -> bool {
        !self
            .respawn_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty()
    }

    /// `OnBotRemoved` (1340–1348): when a bot the store holds is removed, take its
    /// row inactive with reason `bot_removed` and drop it from the dirty set. A bot
    /// not in the persistent set is left alone (1342).
    pub async fn on_bot_removed(&self, bot: Uuid) {
        if !self.is_persistent(bot) {
            return;
        }
        self.deactivate_record(bot, "bot_removed").await;
        self.dirty_appearance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&bot);
    }

    /// `OnRegionShutdown` (862–893): mark every persistent bot's appearance dirty,
    /// run the final save, and close the file. The pin stops its three timers here
    /// (880–885); Ferroan's frame loop owns them, so the queue is simply left for
    /// the store's drop and the close is this store's half. A disabled store does
    /// nothing (864).
    pub async fn on_region_shutdown(&self, world: &impl BotPersistenceWorld) {
        if !self.is_enabled() {
            return;
        }
        // 866–874: mark all appearances dirty so they get saved.
        {
            let ids: Vec<Uuid> = self
                .set()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .copied()
                .collect();
            let mut dirty = self
                .dirty_appearance
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for id in ids {
                dirty.insert(id);
            }
        }
        // 877: final save.
        self.save_all_positions(world).await;
        // 888–889: close the database.
        self.close().await;
    }
}

/// A row column that is not what its type says it is — a UUID or timestamp that
/// will not parse. The pin's `UUID.Parse`/`DateTime.Parse` throw on these and the
/// surrounding catch logs; Ferroan logs the same shape of failure under the same
/// route. There is no source to hand `log_error`, so this carries the message.
#[derive(Debug)]
struct ReadFailure;

impl std::fmt::Display for ReadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a persistent_bots column did not parse")
    }
}

impl std::error::Error for ReadFailure {}

/// Charge [`APPEARANCE_BYTES`] over one appearance blob and answer it, or `None`
/// with a `region.bot-appearance-bytes` report under `route`. The pin reads no
/// cap on this column anywhere — `SetPersistent` writes whatever the presence
/// carries (294–310, 353–354), `SaveAllPositions` binds `sp.Appearance`
/// (743–752) and `LoadPersistentBots` reads the column back (917–979) — so this
/// is Ferroan's bound, the same class as [`BotPersistenceStore::bound_active_rows`]:
/// a legitimate value is never refused (the test is `>`, and the insert admits
/// at the bound), and an over-size one never reaches the statement or the
/// record. The load's SELECT fetches the column through
/// `substr(appearance_data, 1, APPEARANCE_BYTES + 1)`, so the over-size bytes
/// are never materialised on that path either.
fn charge_appearance(bytes: Vec<u8>, route: &str) -> Option<Vec<u8>> {
    let total = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if total > APPEARANCE_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::BOT_APPEARANCE_BYTES,
            ferroan_diag::Kind::Hard,
            APPEARANCE_BYTES,
            total,
            route,
        );
        None
    } else {
        Some(bytes)
    }
}

/// The `substr` length one bounded cell is fetched at: the bound, plus the one
/// byte past it that tells an over-length cell from one at it, so the charge
/// measures a fetch that can carry at most one byte more than the bound.
/// `i64::MAX` is unreachable for the two bounds this file fetches and would
/// fetch the whole cell rather than bound it, so the conversion is total here.
fn fetch_length(bound: u64) -> i64 {
    i64::try_from(bound.saturating_add(1)).unwrap_or(i64::MAX)
}

/// Charge one stored text cell the read's SELECT fetched through
/// `substr(CAST(cell AS BLOB), 1, bound + 1)` and answer its text, or `None`
/// with a report under `limit` and `route` past `bound`.
///
/// The fetch casts to BLOB because `substr` counts characters for a TEXT column
/// and would let a cell of multibyte text reach the driver at up to four times
/// the bound in bytes; the cast makes it count bytes, the same reason
/// `environment.rs`'s measured cell casts (`environment.rs` 556–557). The charge is
/// then on bytes, and the cell that reaches it carries at most `bound + 1` of
/// them.
///
/// `None` answers three cases, and the caller decides what each means for its
/// row: a cell that is SQL NULL, a cell past `bound` — which reports, with the
/// bytes the fetch carried as the observed value, a lower bound for the cell's
/// own length the way the load's appearance column already does — and a cell
/// that is not valid UTF-8, the shape the row's own decode failure has.
fn charge_cell_bytes(
    bytes: Vec<u8>,
    bound: u64,
    limit: &'static str,
    route: &str,
) -> Option<String> {
    let total = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if total > bound {
        ferroan_diag::refuse(limit, ferroan_diag::Kind::Hard, bound, total, route);
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// [`charge_cell_bytes`] over the cell a row's SELECT fetched, where SQL NULL
/// and an absent answer are the same thing.
fn charge_cell(
    cell: Option<Vec<u8>>,
    bound: u64,
    limit: &'static str,
    route: &str,
) -> Option<String> {
    charge_cell_bytes(cell?, bound, limit, route)
}

/// One stored text cell of a read's row, fetched through
/// `substr(CAST(cell AS BLOB), 1, bound + 1)` and charged against `bound`.
fn bounded_cell(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
    bound: u64,
    limit: &'static str,
    route: &str,
) -> Option<String> {
    use sqlx::Row;
    charge_cell(
        row.try_get::<Option<Vec<u8>>, _>(column).ok().flatten(),
        bound,
        limit,
        route,
    )
}

/// A cell of `persistent_bots` that is neither one of the two names nor the
/// appearance blob — the six uuid cells, the three timestamps and
/// `tags`/`custom_data` — charged against [`CELL_BYTES`] under
/// `region.bot-persistent-cell-bytes`.
fn bounded_store_cell(row: &sqlx::sqlite::SqliteRow, column: &str, route: &str) -> Option<String> {
    bounded_cell(
        row,
        column,
        CELL_BYTES,
        ferroan_diag::BOT_PERSISTENT_CELL_BYTES,
        route,
    )
}

/// One of the two names, charged against [`NAME_BYTES`] under
/// `region.bot-name-bytes` — the bound the insert already charges, now charged
/// again on every read that fetches it.
fn bounded_name(row: &sqlx::sqlite::SqliteRow, column: &str, route: &str) -> Option<String> {
    bounded_cell(row, column, NAME_BYTES, ferroan_diag::BOT_NAME_BYTES, route)
}

/// A uuid cell: [`bounded_store_cell`], then the `UUID.Parse` the pin makes of
/// it (940–945, 1310–1311, 1316). A cell that parses to no uuid is the row's own
/// decode failure and reports nothing, as it did before the bound.
fn bounded_uuid(row: &sqlx::sqlite::SqliteRow, column: &str, route: &str) -> Option<Uuid> {
    bounded_store_cell(row, column, route).and_then(|text| Uuid::parse_str(&text).ok())
}

/// A timestamp cell: [`bounded_store_cell`], then the `DateTime.Parse` the pin
/// makes of it (965–968, 1317–1318).
fn bounded_time(row: &sqlx::sqlite::SqliteRow, column: &str, route: &str) -> Option<DateTime<Utc>> {
    bounded_store_cell(row, column, route).and_then(|text| parse_stored_time(&text))
}

/// `expires_at`, where SQL NULL and a cell past the bound must stay apart. NULL
/// is the pin's "no expiry" (`IsDBNull`, 967 and 1318) and answers `Some(None)`;
/// a wide cell refuses the row rather than reading as no expiry, which would
/// make the row immortal to the cleanup's expiry test (792–797).
fn bounded_expiry(row: &sqlx::sqlite::SqliteRow, route: &str) -> Option<Option<DateTime<Utc>>> {
    use sqlx::Row;
    match row
        .try_get::<Option<Vec<u8>>, _>("expires_at")
        .ok()
        .flatten()
    {
        None => Some(None),
        Some(bytes) => charge_cell_bytes(
            bytes,
            CELL_BYTES,
            ferroan_diag::BOT_PERSISTENT_CELL_BYTES,
            route,
        )
        .and_then(|text| parse_stored_time(&text))
        .map(Some),
    }
}

/// Charge the two bounds this row adds before any of `write` is bound into a
/// statement: the appearance bytes against [`APPEARANCE_BYTES`] and each name
/// against [`NAME_BYTES`], each reporting its own id under `route` and answering
/// false past it.
///
/// The pin reads neither cap. `SetPersistent` writes whatever the presence
/// carries (294–310, 344–345), so these are Ferroan's bounds, listed in
/// `docs/LIMITS.md` beside `region.npc-appearance-bytes` and
/// `region.bot-outfit-name-bytes`, which bound the same two classes of value at
/// the same numbers.
fn within_bounds(write: &PersistentBotWrite, route: &str) -> bool {
    if let Some(appearance) = write.appearance.as_deref() {
        let total = u64::try_from(appearance.len()).unwrap_or(u64::MAX);
        if total > APPEARANCE_BYTES {
            ferroan_diag::refuse(
                ferroan_diag::BOT_APPEARANCE_BYTES,
                ferroan_diag::Kind::Hard,
                APPEARANCE_BYTES,
                total,
                route,
            );
            return false;
        }
    }
    for name in [&write.first_name, &write.last_name] {
        let total = u64::try_from(name.len()).unwrap_or(u64::MAX);
        if total > NAME_BYTES {
            ferroan_diag::refuse(
                ferroan_diag::BOT_NAME_BYTES,
                ferroan_diag::Kind::Hard,
                NAME_BYTES,
                total,
                route,
            );
            return false;
        }
    }
    true
}

/// `DateTime.ToString("o")` (358–361): the round-trip form, seven fractional
/// digits and a `Z`, because `DateTime.UtcNow` carries `Kind::Utc`.
///
/// The three timestamps are stored as TEXT and the pin's expiry test compares
/// two of them as text (`expires_at < @now`, 794), which is sound only while
/// every value carries the same fixed-width form and the same offset. That is
/// what this function guarantees, and `the_three_timestamps_are_the_round_trip_form`
/// holds it.
fn round_trip(moment: &DateTime<Utc>) -> String {
    // .NET's `DateTime` carries 100 ns ticks and `"o"` prints seven of them
    // (358–361). chrono's own fraction specifiers stop at three, six or nine,
    // so the seven digits are built here: its nanoseconds truncated to the
    // 100 ns the pin's clock has, zero padded to the fixed width 794's text
    // comparison needs.
    let ticks = moment.timestamp_subsec_nanos() / 100;
    format!("{}.{ticks:07}Z", moment.format("%Y-%m-%dT%H:%M:%S"))
}

// ── Q633 (P5.45b): respawn, cleanup, position save and the two console
// commands. The methods below are `BotPersistenceManager.cs`'s own; the scene
// reads they make through `m_scene` and `m_botManager` come from the caller
// through [`BotPersistenceWorld`], as Q632 left `SetPersistent`'s presence,
// parcel and land reads to its caller. ───────────────────────────────────────

/// `ParcelFlags.CreateObjects` (587), the everyone-can-rez bit. The pin casts the
/// OpenMetaverse enum at 582 and 587; the oracle prints both values out of the
/// assembly it links (`CreateObjects 64`, `CreateGroupObjects 67108864`), and
/// [`check_rez_rights`] tests the two the same way.
pub const PARCEL_FLAG_CREATE_OBJECTS: u32 = 64;
/// `ParcelFlags.CreateGroupObjects` (582), the group-member rez bit.
pub const PARCEL_FLAG_CREATE_GROUP_OBJECTS: u32 = 67_108_864;

/// The parcel a position resolves to, the three fields `CheckRezRights`
/// (571–592) reads off `parcel.LandData`: the owner, the group and the flags.
/// The land channel answers it from `GetLandObject` (1024).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotParcel {
    /// `land.OwnerID` (576).
    pub owner_id: Uuid,
    /// `land.GroupID` (580).
    pub group_id: Uuid,
    /// `land.Flags` (582, 587).
    pub flags: u32,
}

/// A persistent bot's current pose for [`BotPersistenceStore::save_all_positions`]:
/// the three values `SaveAllPositions` reads off the presence (743–752) plus the
/// packed appearance it writes when the bot is dirty (710–731).
///
/// The appearance is the UTF-8 bytes of the LLSD XML `SerializeLLSDXmlString`
/// gives the packed look (716–720), already packed by the caller, or `None` for
/// the SQL NULL the pin stores when the presence has no appearance (295–296) or
/// packing throws (305–309).
#[derive(Debug, Clone)]
pub struct PersistentBotPose {
    /// `sp.AbsolutePosition` (743–745).
    pub position: Vec3,
    /// `sp.Rotation` (746–749).
    pub rotation: Quat,
    /// The packed appearance bytes, or `None` (see [`PersistentBotPose`]).
    pub appearance: Option<Vec<u8>>,
}

/// One row `LoadPersistentBots` (903–1016) read back and validated, the fields
/// of `PersistentBotRecord` (48–74) the load's SELECT (922–968) fills. This is
/// what the respawn queue holds and what [`BotPersistenceStore::respawn_next`]
/// hands to the caller's spawn.
#[derive(Debug, Clone)]
pub struct PersistentBotRecord {
    /// `bot_id` (940).
    pub bot_id: Uuid,
    /// `owner_id` (941).
    pub owner_id: Uuid,
    /// `creator_script` (942), the script item `RespawnBot` re-registers.
    pub creator_script: Uuid,
    /// `creator_object` (943), the part the cleanup pass orphans on.
    pub creator_object: Uuid,
    /// `region_id` (944).
    pub region_id: Uuid,
    /// `parcel_id` (945).
    pub parcel_id: Uuid,
    /// `bot_first_name` (946).
    pub first_name: String,
    /// `bot_last_name` (947).
    pub last_name: String,
    /// `position` (948–949), the three `GetFloat` columns.
    pub position: Vec3,
    /// `rotation` (950–952), the four `GetFloat` columns.
    pub rotation: Quat,
    /// `appearance_data` (958–962), the BLOB or `None`.
    pub appearance: Option<Vec<u8>>,
    /// `tags` (953). Q632 stores SQL NULL and Q638 fills it, so this is `None`
    /// for every row Ferroan wrote and `SpawnBot`'s tag restore (1119–1132) has
    /// nothing to restore from one.
    pub tags_json: Option<String>,
    /// `custom_data` (954), SQL NULL on every row Ferroan wrote (Q632's note).
    pub custom_data_json: Option<String>,
    /// `created_at` (965).
    pub created_at: DateTime<Utc>,
    /// `updated_at` (966).
    pub updated_at: DateTime<Utc>,
    /// `expires_at` (967–968), `None` when the column is SQL NULL.
    pub expires_at: Option<DateTime<Utc>>,
}

/// One row `ListActiveBots` (1287–1330) read for the `list persistent bots`
/// console command: the ten columns its SELECT (1296–1301) fills.
#[derive(Debug, Clone)]
pub struct ActiveBot {
    /// `bot_id` (1310).
    pub bot_id: Uuid,
    /// `owner_id` (1311).
    pub owner_id: Uuid,
    /// `bot_first_name` (1312).
    pub first_name: String,
    /// `bot_last_name` (1313).
    pub last_name: String,
    /// `position` (1314–1315), the three `GetFloat` columns.
    pub position: Vec3,
    /// `parcel_id` (1316).
    pub parcel_id: Uuid,
    /// `created_at` (1317).
    pub created_at: DateTime<Utc>,
    /// `expires_at` (1318), `None` when the column is SQL NULL.
    pub expires_at: Option<DateTime<Utc>>,
}

/// What [`BotPersistenceStore::load_persistent_bots`] decided: the validated
/// records to respawn in the pin's order, how many it deactivated, and the
/// stagger interval the respawn timer would run at (1011).
#[derive(Debug, Clone, Default)]
pub struct RespawnPlan {
    /// The records that passed `ValidateForRespawn` (985–996), in the SELECT's
    /// `created_at ASC` order (931). Empty when nothing valid was found, which
    /// is the pin's `toSpawn == 0` early return (1000–1005): no timer starts.
    pub queue: Vec<PersistentBotRecord>,
    /// How many records `ValidateForRespawn` refused and `DeactivateRecord`
    /// (990) took out (the pin's `deactivated`).
    pub deactivated: usize,
    /// `1000.0 / Math.Max(1, m_respawnRate)` (1011), milliseconds between two
    /// `OnRespawnTick` fires. `None` when the queue is empty and the pin starts
    /// no timer (1000–1005).
    pub interval_ms: Option<f64>,
}

/// What [`BotPersistenceStore::run_cleanup`] did: the two counts the pin logs
/// at 845–846.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanupReport {
    /// Rows the expiry UPDATE (792–797) took inactive.
    pub expired: usize,
    /// Rows the orphan sweep (800–841) took inactive.
    pub orphaned: usize,
}

/// The scene reads the pin's `BotPersistenceManager` makes through `m_scene`
/// (98) and `m_botManager` (99) that this crate does not hold. The caller
/// supplies them — the frame's scene for a wired store, the oracle's doubles for
/// the recording — exactly as Q632 left `SetPersistent`'s presence, parcel and
/// rez-right reads to its caller.
///
/// Every method answers the one read the pin makes at the cited line; none of
/// them decides anything the manager decides itself.
pub trait BotPersistenceWorld {
    /// `m_scene.GetScenePresence(botID)` then `sp.AbsolutePosition`,
    /// `sp.Rotation` and the packed `sp.Appearance` for the position save
    /// (705, 743–752, 710–720). `None` when the presence is gone (706), which
    /// skips that bot.
    fn presence_pose(&self, bot: Uuid) -> Option<PersistentBotPose>;

    /// `m_scene.GetSceneObjectPart(creatorObject)` for the orphan sweep
    /// (817–819): whether the part the row names still exists. The pin null-tests
    /// the answer and orphans the row when it is null.
    fn creator_object_exists(&self, creator: Uuid) -> bool;

    /// `m_scene.LandChannel.GetLandObject(rec.Position.X, rec.Position.Y)` for
    /// `ValidateForRespawn` (1024): the parcel under a position, or `None` for
    /// the `parcel_not_found` refusal (1028–1029).
    fn parcel_at(&self, x: f32, y: f32) -> Option<BotParcel>;

    /// `GetAgentGroupID(ownerID)` (594–598), the `sp?.ControllingClient?
    /// .ActiveGroupId ?? UUID.Zero` `CheckRezRights` (580) compares the parcel's
    /// group against.
    fn agent_group_id(&self, owner: Uuid) -> Uuid;

    /// `m_scene.RegionInfo.EstateSettings.IsBanned(rec.OwnerID)` (1035) for the
    /// `owner_banned` refusal.
    fn owner_banned(&self, owner: Uuid) -> bool;

    /// `m_botManager.GetBotOwner(id)` (1268) for `ClearOwnerPersistentBots`'
    /// persistent-set rebuild (1262–1273): the owner a live bot id belongs to.
    fn bot_owner(&self, bot: Uuid) -> Uuid;
}

/// `CheckRezRights` (571–592): whether `owner` may rez on `parcel`. The pin's
/// three clauses in its order — the owner, a group member with the group bit,
/// then everyone with the create bit — and the null-parcel refusal at 573.
///
/// `agent_group_id` is `GetAgentGroupID` (594–598), read once per call as the
/// pin reads it inside the group clause's second test (580).
fn check_rez_rights(owner: Uuid, parcel: &BotParcel, agent_group_id: Uuid) -> bool {
    // 576–577: the owner of the parcel.
    if parcel.owner_id == owner {
        return true;
    }
    // 580–585: a group member with the group rez bit, the group the agent is in.
    if parcel.group_id != Uuid::nil()
        && parcel.group_id == agent_group_id
        && (parcel.flags & PARCEL_FLAG_CREATE_GROUP_OBJECTS) != 0
    {
        return true;
    }
    // 587–588: everyone can rez.
    (parcel.flags & PARCEL_FLAG_CREATE_OBJECTS) != 0
}

/// Parse one stored timestamp back to an instant. The three columns are written
/// by [`round_trip`] (358–361) and read by `DateTime.Parse` (965–968, 1317–1318),
/// so the text is the round-trip form and [`DateTime::parse_from_rfc3339`] reads
/// it; `None` on text that is not, which the load and list turns into the row's
/// absence rather than a panic.
fn parse_stored_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|moment| moment.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Row;
    use std::collections::HashMap;

    /// Read one of the three timestamp columns back. The pin parses them with
    /// `DateTime.Parse` (965–968), which accepts the round-trip form; Q633's
    /// load is the production reader, and nothing in this row reads a column
    /// back, so the helper lives with the tests that do.
    fn parse_round_trip(text: &str) -> Option<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|moment| moment.with_timezone(&Utc))
    }

    /// A fixed region id, so the file names the tests build are literals.
    fn region() -> Uuid {
        Uuid::parse_str("11111111-2222-3333-4444-555555555555").expect("a literal")
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// A write with fixed values, so a test changes one field and nothing else.
    fn write(bot: Uuid, owner: Uuid, parcel: Uuid) -> PersistentBotWrite {
        PersistentBotWrite {
            bot_id: bot,
            owner_id: owner,
            creator_script: id(0xC0),
            creator_object: id(0xB0),
            parcel_id: parcel,
            first_name: "Bot".to_owned(),
            last_name: "Resident".to_owned(),
            position: Vec3::new(128.0, 256.0, 300.0),
            rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
            appearance: Some(b"<osd/>".to_vec()),
            ttl_seconds: 0,
        }
    }

    /// An enabled configuration at the pin's defaults.
    fn enabled() -> BotPersistenceConfig {
        BotPersistenceConfig {
            enabled: true,
            database_file: Some(DEFAULT_DATABASE_FILE.to_owned()),
            ..BotPersistenceConfig::disabled()
        }
    }

    /// The counter reading every limit-counter test takes, so a process-global
    /// counter is read across the lock (`crate::parcels::limits_lock`).
    fn limit_hits(limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
        for line in ferroan_diag::metrics().lines() {
            if let Some(rest) = line.strip_prefix(&prefix) {
                return rest.parse().expect("the counter is a number");
            }
        }
        0
    }

    /// How many error lines the diagnostic ring carries for one route. The ring
    /// is process-global and bounded, so the count of occurrences is read across
    /// it rather than a single `contains`, which another test's line for the same
    /// route could satisfy. A test takes the count before the call it is about to
    /// make and compares against `before + 1`.
    fn route_errors(route: &str) -> usize {
        let needle = format!("error route={route} ");
        ferroan_diag::render()
            .lines()
            .filter(|line| line.contains(&needle))
            .count()
    }

    /// Breaks the store's own file through a second connection, the way a full
    /// disk, a locked file or a hand-edited schema would. The store's pool is
    /// left alone, so the failure comes from the statement the store is about to
    /// make and not from a connection this test closed.
    async fn break_the_file(store: &BotPersistenceStore, sql: &str) {
        let path = store.database_file().expect("an open store").to_path_buf();
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
            .await
            .expect("the file is open for a second connection");
        sqlx::query(sql)
            .execute(&pool)
            .await
            .expect("the statement is valid SQLite");
        ferroan_db::close_sqlx_pool(&pool).await;
    }

    /// How many rows carry one bot's id, active or not. The pin's DELETE at
    /// 400–405 removes the row rather than clearing `active`, so a removal that
    /// answered OK and left the row reads here as 1 — the same reading the
    /// oracle's `CountBot` gives it.
    async fn rows_for(store: &BotPersistenceStore, bot: Uuid) -> i64 {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM persistent_bots WHERE bot_id = ?")
            .bind(bot.to_string())
            .fetch_one(store.pool.as_ref().expect("open"))
            .await
            .expect("count")
    }

    /// How many active rows the region's file carries, the reading the oracle's
    /// `CountRegion` gives it.
    async fn region_rows(store: &BotPersistenceStore) -> i64 {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM persistent_bots WHERE region_id = ? AND active = 1",
        )
        .bind(store.region_id().to_string())
        .fetch_one(store.pool.as_ref().expect("open"))
        .await
        .expect("count")
    }

    /// One recorded number, parsed.
    fn recorded_number(table: &Fixture, scenario: &str, key: &str) -> i64 {
        recorded(table, scenario, key)
            .parse()
            .unwrap_or_else(|error| {
                panic!("the fixture's {scenario} {key} is not a number: {error}")
            })
    }

    /// One recorded error code, parsed as the `i32` the pin's own constants are.
    fn recorded_code(table: &Fixture, scenario: &str, key: &str) -> i32 {
        recorded(table, scenario, key)
            .parse()
            .unwrap_or_else(|error| {
                panic!("the fixture's {scenario} {key} is not a number: {error}")
            })
    }

    /// The ids one cap walk uses, arranged so that only the cap under test can
    /// answer. The pin runs its three tests in the order region, owner and parcel
    /// (611, 624, 636), so a walk that left two rows on one parcel would let the
    /// parcel cap answer for the owner cap and hide which test fired.
    fn walk_ids(cap: &str, index: u128, base: u128) -> (Uuid, Uuid, Uuid) {
        match cap {
            "region" => (
                id(base + index),
                id(0x20_0000 + index),
                id(0x30_0000 + index),
            ),
            "owner" => (id(base + index), id(0x20_0000), id(0x30_0000 + index)),
            "parcel" => (id(base + index), id(0x40_0000 + index), id(0x30_0000)),
            other => panic!("no cap named {other:?}"),
        }
    }

    /// The error the pin answers for one of its three caps.
    fn cap_error(cap: &str) -> BotPersistError {
        match cap {
            "region" => BotPersistError::RegionCap,
            "owner" => BotPersistError::OwnerCap,
            "parcel" => BotPersistError::ParcelCap,
            other => panic!("no cap named {other:?}"),
        }
    }

    /// The bot-id floor the cap walks use. Each walk builds its store over its own
    /// temporary directory, so two walks sharing this floor cannot collide.
    const WALK_BASE: u128 = 0x50_0000;

    /// Drive one cap to the boundary the fixture recorded, in a store of its own,
    /// and compare the walk against every key that cap carries.
    ///
    /// The oracle ran each cap on its own with the other two left at their
    /// defaults, and this does the same: with all three configured at one value
    /// the region test fires first and the other two boundaries could not be
    /// observed at all. The two boundary keys are rebuilt from the driven `limit`
    /// rather than written out, so a fixture whose limit moved would name a key
    /// this walk never drove and fail, instead of passing against a number nothing
    /// compared.
    async fn drive_cap_to_its_recorded_boundary(
        config: &BotPersistenceConfig,
        table: &Fixture,
        scenario: &str,
        prefix: &str,
        cap: &str,
        limit: i32,
        code_key: &str,
    ) {
        let dir =
            ferroan_testkit::TempDir::new(&format!("ferroan-bot-persistence-walk-{prefix}{cap}"));
        let store = BotPersistenceStore::initialize(config, dir.path(), region())
            .await
            .expect("open");
        assert_eq!(store.config().max_per_region, config.max_per_region);
        assert_eq!(store.config().max_per_owner, config.max_per_owner);
        assert_eq!(store.config().max_per_parcel, config.max_per_parcel);
        let mut admitted = 0;
        let mut refusal = None;
        for index in 0..=(limit.max(0) as u128 * 2) {
            let (bot, owner, parcel) = walk_ids(cap, index, WALK_BASE);
            match store.set_persistent(&write(bot, owner, parcel)).await {
                BotPersistError::Ok => admitted += 1,
                other => {
                    refusal = Some(other);
                    break;
                }
            }
        }
        assert_eq!(admitted, limit, "the {cap} cap admitted past its limit");
        assert_eq!(
            refusal,
            Some(cap_error(cap)),
            "the {cap} cap did not refuse at its limit"
        );
        assert_eq!(
            refusal
                .map(|code| code.code().to_string())
                .unwrap_or_default(),
            recorded(table, scenario, code_key),
            "the {cap} cap's refusal code is not the one the pin answered"
        );
        let admitted_at = format!("{prefix}{cap}_admitted_at_{}_existing", limit - 1);
        let refused_at = format!("{prefix}{cap}_refused_at_{}_existing", limit);
        assert!(
            recorded_bool(table, scenario, &admitted_at),
            "the fixture records no admission one row below the {cap} limit"
        );
        assert!(
            recorded_bool(table, scenario, &refused_at),
            "the fixture records no refusal at the {cap} limit"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[test]
    fn the_eight_error_codes_are_the_pins_literals() {
        // BotPersistError 33–43. The eight literals are the pin's own and the
        // oracle's `error-codes` scenario names each constant beside them, so a
        // reading that shifted the table — or one that started at 1 — fails.
        assert_eq!(BotPersistError::Ok.code(), 0);
        assert_eq!(BotPersistError::NotFound.code(), -1);
        assert_eq!(BotPersistError::NoPermission.code(), -2);
        assert_eq!(BotPersistError::ParcelCap.code(), -3);
        assert_eq!(BotPersistError::OwnerCap.code(), -4);
        assert_eq!(BotPersistError::RegionCap.code(), -5);
        assert_eq!(BotPersistError::Disabled.code(), -6);
        assert_eq!(BotPersistError::Already.code(), -7);
        let codes: Vec<i32> = [
            BotPersistError::Ok,
            BotPersistError::NotFound,
            BotPersistError::NoPermission,
            BotPersistError::ParcelCap,
            BotPersistError::OwnerCap,
            BotPersistError::RegionCap,
            BotPersistError::Disabled,
            BotPersistError::Already,
        ]
        .iter()
        .map(|code| code.code())
        .collect();
        assert_eq!(codes, [0, -1, -2, -3, -4, -5, -6, -7]);
    }

    #[test]
    fn a_disabled_config_keeps_the_field_initials() {
        // 85–94 with the two early returns at 124–126 and 130–133: a missing
        // section and `Enabled = false` both leave every field at its initial,
        // the caps included, because the reads at 136–144 sit below both.
        let config = BotPersistenceConfig::disabled();
        assert!(!config.enabled);
        assert_eq!(config.database_file, None);
        assert_eq!(config.max_per_parcel, 10);
        assert_eq!(config.max_per_owner, 15);
        assert_eq!(config.max_per_region, 50);
        assert!(!config.separate_agent_pool);
        assert_eq!(config.default_ttl_seconds, 604_800);
        assert_eq!(config.position_save_interval, 60);
        assert_eq!(config.cleanup_interval, 21_600);
        assert_eq!(config.respawn_rate, 2);
        assert_eq!(config, BotPersistenceConfig::default());
        assert_eq!(SECTION, "BotPersistence");
        assert_eq!(DEFAULT_DATABASE_FILE, "botpersistence.db");
    }

    #[test]
    fn the_region_file_carries_the_region_id_between_stem_and_extension() {
        // 146–152. `botpersistence.db` is the default at 136, so the stock
        // region's file is `botpersistence_<region id>.db`, the name the row
        // quotes.
        let built = region_database_file(
            Path::new("/opt/regionserver"),
            DEFAULT_DATABASE_FILE,
            region(),
        );
        assert_eq!(
            built,
            PathBuf::from(
                "/opt/regionserver/botpersistence_11111111-2222-3333-4444-555555555555.db"
            )
        );
        assert_eq!(
            built.file_name().and_then(|name| name.to_str()),
            Some("botpersistence_11111111-2222-3333-4444-555555555555.db")
        );
        // The directory is the base's, not the file's: 147–148 take the
        // directory of the combined path.
        assert_eq!(built.parent(), Some(Path::new("/opt/regionserver")));
    }

    #[test]
    fn a_configured_file_keeps_its_own_stem_and_extension() {
        // 149–150 take both from the configured value, so a `custom.db` gives
        // `custom_<id>.db`, a value with no extension gives none, and the
        // extension is the one after the last dot.
        let base = Path::new("/opt/regionserver");
        let suffix = "11111111-2222-3333-4444-555555555555";
        assert_eq!(
            region_database_file(base, "custom.db", region()),
            PathBuf::from(format!("/opt/regionserver/custom_{suffix}.db"))
        );
        assert_eq!(
            region_database_file(base, "noext", region()),
            PathBuf::from(format!("/opt/regionserver/noext_{suffix}"))
        );
        assert_eq!(
            region_database_file(base, "a.b.db", region()),
            PathBuf::from(format!("/opt/regionserver/a.b_{suffix}.db"))
        );
    }

    #[test]
    fn the_last_dot_wins_and_a_leading_one_is_an_extension() {
        // 149–152 against the three base names the pinned `Initialize` really
        // produced: `dotfile-database`'s `.hidden` and `file-name-split`'s
        // `trailing.` and `a..b`. Each recorded value is `Path.GetFileName` of the
        // file that run created, so neither column is transcribed: `Path.GetExtension`
        // scans back to the last `.` with no dotfile case, so `.hidden` has an
        // empty stem and the region's file starts with the underscore; a `.` in the
        // last position is not an extension, so `trailing.` gains none; and `a..b`
        // takes the dot at index 2 and keeps `a.` as the stem.
        let table = oracle();
        let created = oracle_region_id(&table);
        let base = Path::new("/opt/regionserver");
        for (name, scenario, key) in [
            (".hidden", "dotfile-database", "db_basename"),
            ("trailing.", "file-name-split", "trailing_basename"),
            ("a..b", "file-name-split", "dots_basename"),
        ] {
            let basename = recorded(&table, scenario, key);
            assert_eq!(
                region_database_file(base, name, created),
                base.join(basename.as_str()),
                "{name}: the pin created {basename}"
            );
        }
        // The split itself, for the two names no file is created from here: `..` is
        // a divergence, which the test below holds, and an empty value builds a
        // path beside the base directory on both sides for different reasons.
        assert_eq!(
            split_stem_and_extension(".."),
            (String::from("."), String::new())
        );
        assert_eq!(split_stem_and_extension(""), (String::new(), String::new()));
    }

    /// Three configured `DatabaseFile` values where this port builds a different
    /// path from the pin, recorded rather than chased. Both columns are committed
    /// evidence. The pin's is the directory and the file name its own 147–152 join
    /// produces, recorded by the oracle relative to
    /// `AppDomain.CurrentDomain.BaseDirectory` and cross-checked there against the
    /// files the pinned `Initialize` really created; this port's is
    /// `region_database_file` over `/opt/regionserver`.
    ///
    /// | `DatabaseFile` | the pin builds | this port builds |
    /// | --- | --- | --- |
    /// | `..` | `/opt/regionserver/._REGION` | `/opt/regionserver/_REGION` |
    /// | *(empty)* | `/opt/regionserver/_REGION` | `/opt/regionserver_REGION` |
    /// | `data/` | `/opt/regionserver/data/_REGION` | `/opt/regionserver/data_REGION` |
    ///
    /// The empty row's pin column read `/opt/_REGION` until 14 December 2026, taken
    /// from a scratch probe that has since been discarded. The oracle now replays
    /// the same four calls over the real base directory, which always ends in a
    /// separator, and answers the base itself. The divergence stands; the recorded
    /// column did not, which is what moving the measurement into the oracle found.
    ///
    /// The other names the probe covered agree, `data/bot.db`, `/var/db/bot.db` and
    /// `/` among them, and the oracle covers four from the files the pin created:
    /// `.hidden` and `trailing.` and `a..b`, which agree, in
    /// `the_last_dot_wins_and_a_leading_one_is_an_extension`. The difference is
    /// where each side reads the name from: 149–150 take the stem and the extension
    /// off the *configured string* and 147–148 take the directory off the combined
    /// path's last separator, while this port takes all three off Rust's `Path`
    /// decomposition of the combined path. The two rules coincide for every name
    /// that is not a parent reference, an empty string or a trailing separator.
    ///
    /// Mirroring .NET would mean hand-rolling `Path.Combine` (its absolute and
    /// empty second-argument cases), `GetDirectoryName` (the text before the last
    /// separator, null when that is empty) and the file-name rule (the text after
    /// the last separator, with no trimming of trailing separators), which is a new
    /// surface for three names no operator sets on purpose. This port's three paths
    /// are all files in a directory that exists, so all three still produce a
    /// database; the difference is where it lands. The pin's `data/` path is not
    /// one of them, because SQLite will not create the directory, which is why the
    /// oracle records that column from the arithmetic and not from a file.
    /// [D251](../../../docs/DECISIONS.md) keeps the decision and
    /// [docs/found/Q632.md](../../../docs/found/Q632.md) the measurement. This test
    /// is the record: a fix to either column makes it fail, and whoever makes it has
    /// to update the table, D251, the found entry and the oracle together.
    #[test]
    fn three_configured_names_build_a_different_file_than_the_pin() {
        let base = Path::new("/opt/regionserver");
        let suffix = "11111111-2222-3333-4444-555555555555";
        // This port's column for all three.
        assert_eq!(
            (
                region_database_file(base, "..", region()),
                region_database_file(base, "", region()),
                region_database_file(base, "data/", region()),
            ),
            (
                PathBuf::from(format!("/opt/regionserver/_{suffix}")),
                PathBuf::from(format!("/opt/regionserver_{suffix}")),
                PathBuf::from(format!("/opt/regionserver/data_{suffix}")),
            ),
            "the three recorded divergences from the pin's 147–152 join"
        );
        // The pin's column for all three, from the oracle's replay of 147–152.
        // That replay is cross-checked inside the oracle against the files the
        // pinned `Initialize` really created, and `parent_basename` is a fourth
        // reading of the `..` name, so a helper that drifted would fail there
        // before it could reach this comparison.
        let table = oracle();
        let id = oracle_region_id(&table);
        assert!(
            recorded_bool(&table, "file-name-split", "parent_created"),
            "the oracle did not create the pin's file for `..`"
        );
        assert_eq!(
            recorded(&table, "file-name-split", "parent_filename"),
            recorded(&table, "file-name-split", "parent_basename"),
            "the oracle's two readings of the `..` name disagree"
        );
        // The directory the oracle records is relative to its own base, so `.` is
        // the base itself and not a component to join: `base.join(".")` would carry
        // a literal `.` component and make the comparison below differ for that
        // reason alone, which is a vacuous divergence.
        let pin_path = |dirname_key: &str, filename_key: &str| -> PathBuf {
            let dirname = recorded(&table, "file-name-split", dirname_key);
            let filename = recorded(&table, "file-name-split", filename_key);
            let dir = if dirname == "." {
                base.to_path_buf()
            } else {
                base.join(dirname)
            };
            dir.join(filename)
        };
        for (configured, dirname_key, filename_key, expected) in [
            (
                "..",
                "parent_dirname",
                "parent_filename",
                format!("/opt/regionserver/._{id}"),
            ),
            (
                "",
                "empty_dirname",
                "empty_filename",
                format!("/opt/regionserver/_{id}"),
            ),
            (
                "data/",
                "trailingsep_dirname",
                "trailingsep_filename",
                format!("/opt/regionserver/data/_{id}"),
            ),
        ] {
            let pin = pin_path(dirname_key, filename_key);
            assert_eq!(
                pin,
                PathBuf::from(expected),
                "the oracle's pin column for {configured:?} is not the table's"
            );
            assert_ne!(
                region_database_file(base, configured, id),
                pin,
                "the two sides agree on {configured:?}, so D251 no longer records a divergence"
            );
        }
    }

    #[test]
    fn an_absolute_configured_file_discards_the_base_directory() {
        // `Path.Combine` answers its second argument when that is absolute, so
        // 148's combine keeps the configured directory and not the base.
        let built =
            region_database_file(Path::new("/opt/regionserver"), "/var/db/bot.db", region());
        assert_eq!(
            built,
            PathBuf::from("/var/db/bot_11111111-2222-3333-4444-555555555555.db")
        );
    }

    #[test]
    fn a_relative_configured_file_sits_in_the_base_directory() {
        // 147–148 combine the base with a relative value, so a subdirectory in
        // the configured file is kept and the region's file sits beside it.
        let built = region_database_file(Path::new("/opt/regionserver"), "data/bot.db", region());
        assert_eq!(
            built,
            PathBuf::from("/opt/regionserver/data/bot_11111111-2222-3333-4444-555555555555.db")
        );
    }

    #[test]
    fn the_schema_statements_are_the_pins_schema_verbatim() {
        // The four statements are pieces of the const in the pin's order, so
        // neither can drift from the text the fixture records.
        for statement in SCHEMA_STATEMENTS {
            assert!(
                PERSISTENT_BOTS_SCHEMA.contains(statement),
                "a statement is not in the pin's schema text: {statement}"
            );
        }
        assert_eq!(PERSISTENT_BOTS_SCHEMA.matches("CREATE TABLE").count(), 1);
        assert_eq!(PERSISTENT_BOTS_SCHEMA.matches("CREATE INDEX").count(), 3);
        // Every column the pin declares, with its type and its constraints.
        for column in [
            "bot_id          TEXT PRIMARY KEY",
            "owner_id        TEXT NOT NULL",
            "creator_script  TEXT NOT NULL",
            "creator_object  TEXT NOT NULL",
            "region_id       TEXT NOT NULL",
            "parcel_id       TEXT NOT NULL",
            "bot_first_name  TEXT NOT NULL",
            "bot_last_name   TEXT NOT NULL",
            "position_x      REAL NOT NULL",
            "position_y      REAL NOT NULL",
            "position_z      REAL NOT NULL",
            "rotation_x      REAL NOT NULL DEFAULT 0",
            "rotation_y      REAL NOT NULL DEFAULT 0",
            "rotation_z      REAL NOT NULL DEFAULT 0",
            "rotation_w      REAL NOT NULL DEFAULT 1",
            "appearance_data BLOB",
            "tags            TEXT",
            "custom_data     TEXT",
            "active          INTEGER NOT NULL DEFAULT 1",
            "deactivation_reason TEXT",
            "created_at      TEXT NOT NULL",
            "updated_at      TEXT NOT NULL",
            "expires_at      TEXT",
        ] {
            assert!(PERSISTENT_BOTS_SCHEMA.contains(column), "{column}");
        }
        assert!(PERSISTENT_BOTS_SCHEMA.contains("idx_pb_owner ON persistent_bots(owner_id)"));
        assert!(
            PERSISTENT_BOTS_SCHEMA.contains("idx_pb_region ON persistent_bots(region_id, active)")
        );
        assert!(
            PERSISTENT_BOTS_SCHEMA.contains("idx_pb_parcel ON persistent_bots(parcel_id, active)")
        );
        assert_eq!(JOURNAL_MODE_WAL, "PRAGMA journal_mode=WAL;");
    }

    #[tokio::test]
    async fn a_disabled_config_opens_no_file_and_answers_disabled() {
        // 122–134: neither early return touches the database, so no file is
        // built and every operation answers DISABLED (-6).
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-off");
        let store = BotPersistenceStore::initialize(
            &BotPersistenceConfig::disabled(),
            dir.path(),
            region(),
        )
        .await
        .expect("a disabled config never fails");
        assert!(!store.is_enabled());
        assert!(store.database_file().is_none());
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), id(3))).await,
            BotPersistError::Disabled
        );
        assert_eq!(
            store.remove_persistent(id(1)).await,
            BotPersistError::Disabled
        );
        assert_eq!(
            store.capacity(id(2), id(3)).await,
            BotPersistError::Disabled
        );
        assert!(!store.is_persistent(id(1)));
        // The folder holds nothing: no `botpersistence_<id>.db`, no WAL pair.
        let written: Vec<_> = std::fs::read_dir(dir.path())
            .expect("the scratch folder")
            .collect();
        assert!(written.is_empty(), "a disabled store wrote {written:?}");
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn an_enabled_config_without_a_file_refuses_without_creating_one() {
        // The pin's `Initialize` always has a `DatabaseFile` string to read
        // (136), so this branch is Ferroan's own guard: an enabled
        // configuration that carries no file name refuses before any path is
        // built, and the folder stays empty.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-no-file");
        let config = BotPersistenceConfig {
            enabled: true,
            ..BotPersistenceConfig::disabled()
        };
        let error = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect_err("an enabled store with no file name must refuse");
        assert!(matches!(error, BotPersistenceError::NoDatabaseFile));
        let written: Vec<_> = std::fs::read_dir(dir.path())
            .expect("the scratch folder")
            .collect();
        assert!(written.is_empty(), "the refusal wrote {written:?}");
        dir.assert_removed();
    }

    #[tokio::test]
    async fn an_enabled_config_builds_the_regions_file_with_the_pins_schema() {
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-open");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("the scratch folder is writable");
        assert!(store.is_enabled());
        let built = store.database_file().expect("open").to_path_buf();
        assert_eq!(
            built.file_name().and_then(|name| name.to_str()),
            Some("botpersistence_11111111-2222-3333-4444-555555555555.db")
        );
        assert!(built.exists(), "the file was created");
        // 176–181: the WAL pragma ran, so the mode reads back as wal.
        assert_eq!(store.journal_mode().await.as_deref(), Some("wal"));
        store.close().await;
        dir.assert_removed();
    }

    /// The four configured names `connect-string` records that the store has to
    /// *create* a file for, in the fixture's order.
    ///
    /// `?` is not a legal Windows filename character, so on that host SQLite
    /// cannot create the file the pin created for `bots?v2.db` and there is
    /// nothing for this comparison to compare; the gate drops that one label and
    /// keeps the other three, which are legal there. macOS allows `?` in a name,
    /// so this is gated on `windows` and not on `unix`.
    #[cfg(not(windows))]
    const CONNECT_FILE_LABELS: [&str; 4] = ["question", "percent", "hash", "badescape"];
    #[cfg(windows)]
    const CONNECT_FILE_LABELS: [&str; 3] = ["percent", "hash", "badescape"];

    /// The four characters a configured `DatabaseFile` can carry that the pin's
    /// `Data Source={dbPath}` (172) reads as part of the file's name: `?`, a
    /// valid `%` escape, `#` and an invalid `%` escape.
    ///
    /// The comparison is the recording's, not a second transcription of the same
    /// rule: `connect-string` carries the base name of the file the pinned
    /// `Initialize` really created for each name, read off the file it made, and
    /// this checks Ferroan's built path against that. The two columns before it
    /// are the premise — the pin created exactly that file and nothing else in
    /// the directory — so a case that proved nothing fails here rather than
    /// passing quietly. `question` and `percent` are the two that tell the
    /// connect string apart: a URL form splits `bots?v2.db` at its `?` and
    /// percent-decodes `50%2Ff.db` into a subdirectory, and neither answers an
    /// `Ok` store over the name the pin opened. The labels are
    /// [`CONNECT_FILE_LABELS`], which drops `question` on Windows.
    #[tokio::test]
    async fn the_connect_string_opens_the_file_the_configured_name_names() {
        let table = oracle();
        // The id the pin ran, so the file this store builds carries the same name
        // the recording's `basename` column carries and the comparison is of the
        // whole name and not of a shape.
        let oracle_region = oracle_region_id(&table);
        for label in CONNECT_FILE_LABELS {
            let key = |suffix: &str| format!("{label}_{suffix}");
            let dir =
                ferroan_testkit::TempDir::new(&format!("ferroan-bot-persistence-connect-{label}"));
            assert!(
                recorded_bool(&table, "connect-string", &key("file_created")),
                "{label}: the pin created no file, so this case proves nothing"
            );
            assert_eq!(
                recorded(&table, "connect-string", &key("stray")),
                "0",
                "{label}: the pin created something beside the file the name says"
            );
            // The pin's own 159–160 line ran and its catch at 162–166 did not, so
            // the file above is one the pin opened and initialised and not one it
            // happened to leave behind.
            assert!(
                recorded_bool(&table, "connect-string", &key("log_is_initialized")),
                "{label}: the pin logged no initialised line"
            );
            assert!(
                !recorded_bool(&table, "connect-string", &key("log_is_initialize_failure")),
                "{label}: the pin's catch ran, so this case is not an open"
            );
            let config = BotPersistenceConfig {
                enabled: true,
                database_file: Some(recorded(&table, "connect-string", &key("configured"))),
                ..BotPersistenceConfig::disabled()
            };
            let store = BotPersistenceStore::initialize(&config, dir.path(), oracle_region)
                .await
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert!(store.is_enabled(), "{label}: persistence stayed off");
            let want = recorded(&table, "connect-string", &key("basename"));
            let built = store.database_file().expect("open");
            assert_eq!(
                built.file_name().and_then(|name| name.to_str()),
                Some(want.as_str()),
                "{label}: Ferroan built a different file than the pin opened"
            );
            assert!(
                built.exists(),
                "{label}: the file the pin opens was not created"
            );
            store.close().await;
            dir.assert_removed();
        }
    }

    /// A `;` that survives Nini's comment rule reaches the pin's
    /// `Data Source={dbPath}` (172), and System.Data.SQLite splits the
    /// connection string there: the text after it is a part with no `=`, the
    /// parse throws, and the catch at 162–166 logs it, sets `m_gridEnabled`
    /// false and opens no file. `connect-string` records all three of those for
    /// `"bots;x.db"`, and Ferroan answers the same way — an `Err` its caller
    /// turns into persistence off, over an empty folder.
    ///
    /// The pin's own log line says which branch ran, so the refusal is not
    /// inferred from three fields that could agree by accident:
    /// `quotedsemicolon_log_is_initialize_failure` is the catch at 162–166's
    /// line and `quotedsemicolon_log_is_initialized` the 159–160 one.
    ///
    /// The unquoted `bots;x.db` beside it is the other half: Nini cuts the value
    /// at the `;`, so the name the pin reads is `bots` and persistence comes on
    /// over `bots_<region id>` — with no extension, `Path.GetExtension("bots")`
    /// answering the empty string. Ferroan's reader cuts the same way
    /// (`crates/ferroan-config/src/parse.rs` 420, 457-463), which is why the
    /// refusal below tests the resolved path and not the configured string: a
    /// base directory carrying a `;` reaches the pin's connection string too,
    /// and the pin throws on that as well.
    #[tokio::test]
    async fn a_semicolon_in_the_path_refuses_the_way_the_pin_does() {
        let table = oracle();
        let oracle_region = oracle_region_id(&table);
        for flag in ["enabled", "initialized", "file_created"] {
            assert!(
                !recorded_bool(&table, "connect-string", &format!("quotedsemicolon_{flag}")),
                "the pin left `quotedsemicolon_{flag}` on, so this case is not a refusal"
            );
        }
        assert!(
            recorded_bool(
                &table,
                "connect-string",
                "quotedsemicolon_log_is_initialize_failure"
            ),
            "the pin logged no failure line, so its catch did not run"
        );
        assert!(
            !recorded_bool(
                &table,
                "connect-string",
                "quotedsemicolon_log_is_initialized"
            ),
            "the pin logged an initialised line for a name it refused"
        );
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-semicolon");
        let config = BotPersistenceConfig {
            enabled: true,
            database_file: Some(recorded(
                &table,
                "connect-string",
                "quotedsemicolon_configured",
            )),
            ..BotPersistenceConfig::disabled()
        };
        let error = BotPersistenceStore::initialize(&config, dir.path(), oracle_region)
            .await
            .expect_err("the pin leaves persistence off for this name");
        assert!(
            matches!(error, BotPersistenceError::SeparatorInDatabasePath { .. }),
            "the refusal was {error:?}, not the separator one"
        );
        let written: Vec<_> = std::fs::read_dir(dir.path())
            .expect("the scratch folder")
            .collect();
        assert!(written.is_empty(), "the refusal wrote {written:?}");
        dir.assert_removed();

        // The unquoted text never reaches the path: the pin reads `bots` and
        // opens `bots_<region id>.db` with persistence on.
        let plain = recorded(&table, "connect-string", "semicolon_configured");
        assert_eq!(plain, "bots", "Nini delivered {plain:?}, not the cut name");
        assert!(
            recorded_bool(&table, "connect-string", "semicolon_enabled"),
            "the pin left persistence off for the cut name"
        );
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-cut");
        let config = BotPersistenceConfig {
            enabled: true,
            database_file: Some(plain),
            ..BotPersistenceConfig::disabled()
        };
        let store = BotPersistenceStore::initialize(&config, dir.path(), oracle_region)
            .await
            .expect("the cut name opens");
        assert!(store.is_enabled());
        assert_eq!(
            store
                .database_file()
                .expect("open")
                .file_name()
                .and_then(|name| name.to_str()),
            Some(recorded(&table, "connect-string", "semicolon_basename").as_str())
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_table_and_the_three_indexes_exist_under_the_pins_names() {
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-schema");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let pool = store.pool.as_ref().expect("open");
        let rows = sqlx::query("SELECT name, type FROM sqlite_master ORDER BY type DESC, name")
            .fetch_all(pool)
            .await
            .expect("sqlite_master");
        let mut tables = Vec::new();
        let mut indexes = Vec::new();
        for row in &rows {
            let name: String = row.try_get("name").expect("name");
            let kind: String = row.try_get("type").expect("type");
            if kind == "table" {
                tables.push(name);
            } else if kind == "index" {
                indexes.push(name);
            }
        }
        assert!(tables.contains(&"persistent_bots".to_owned()), "{tables:?}");
        // Four, not the three the pin's text creates (218–220): SQLite adds
        // `sqlite_autoindex_persistent_bots_1` of its own for the
        // `bot_id TEXT PRIMARY KEY` at 188, a rowid table's primary key being
        // backed by a unique index the engine names and creates. Both files
        // carry it, because both are made by one engine, and a comparison that
        // counted only the pin's three statements would miss it.
        assert_eq!(
            indexes,
            vec![
                "idx_pb_owner".to_owned(),
                "idx_pb_parcel".to_owned(),
                "idx_pb_region".to_owned(),
                "sqlite_autoindex_persistent_bots_1".to_owned(),
            ],
            "{indexes:?}"
        );
        store.close().await;
        dir.assert_removed();
    }

    /// Every column of `persistent_bots` as SQLite reports it: name, declared
    /// type, the NOT NULL flag, the default text and the primary-key position.
    /// The values are the pin's declaration at 187–216 read back out of a file,
    /// and the fixture's `schema-columns` scenario records the same dump from a
    /// file the pinned `InitializeDatabase` created.
    async fn column_dump(
        store: &BotPersistenceStore,
    ) -> Vec<(String, String, i64, Option<String>, i64)> {
        let pool = store.pool.as_ref().expect("open");
        let rows = sqlx::query(
            "SELECT name, type, \"notnull\", dflt_value, pk \
             FROM pragma_table_info('persistent_bots')",
        )
        .fetch_all(pool)
        .await
        .expect("table_info");
        rows.iter()
            .map(|row| {
                (
                    row.try_get("name").expect("name"),
                    row.try_get("type").expect("type"),
                    row.try_get("notnull").expect("notnull"),
                    row.try_get("dflt_value").expect("dflt"),
                    row.try_get("pk").expect("pk"),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn every_column_matches_the_pins_declaration() {
        // The column-for-column comparison. A column renamed, retyped, dropped
        // or given a different default or key position fails here, and
        // `the_store_matches_the_persistence_oracle` compares the same dump
        // against the file the pin created.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-columns");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let columns = column_dump(&store).await;
        // A TEXT PRIMARY KEY is not NOT NULL in SQLite and reports pk 1; that
        // is the engine's own reading of 188, measured, not assumed.
        // Twenty-three columns, of which the insert at 324–336 writes
        // twenty-two: `deactivation_reason` (212) is nullable with no default,
        // so the pin leaves it out and Q633's deactivations fill it.
        let expected: [(&str, &str, i64, Option<&str>, i64); 23] = [
            ("bot_id", "TEXT", 0, None, 1),
            ("owner_id", "TEXT", 1, None, 0),
            ("creator_script", "TEXT", 1, None, 0),
            ("creator_object", "TEXT", 1, None, 0),
            ("region_id", "TEXT", 1, None, 0),
            ("parcel_id", "TEXT", 1, None, 0),
            ("bot_first_name", "TEXT", 1, None, 0),
            ("bot_last_name", "TEXT", 1, None, 0),
            ("position_x", "REAL", 1, None, 0),
            ("position_y", "REAL", 1, None, 0),
            ("position_z", "REAL", 1, None, 0),
            ("rotation_x", "REAL", 1, Some("0"), 0),
            ("rotation_y", "REAL", 1, Some("0"), 0),
            ("rotation_z", "REAL", 1, Some("0"), 0),
            ("rotation_w", "REAL", 1, Some("1"), 0),
            ("appearance_data", "BLOB", 0, None, 0),
            ("tags", "TEXT", 0, None, 0),
            ("custom_data", "TEXT", 0, None, 0),
            ("active", "INTEGER", 1, Some("1"), 0),
            ("deactivation_reason", "TEXT", 0, None, 0),
            ("created_at", "TEXT", 1, None, 0),
            ("updated_at", "TEXT", 1, None, 0),
            ("expires_at", "TEXT", 0, None, 0),
        ];
        assert_eq!(columns.len(), expected.len(), "{columns:#?}");
        for (column, want) in columns.iter().zip(expected.iter()) {
            assert_eq!(
                (
                    column.0.as_str(),
                    column.1.as_str(),
                    column.2,
                    column.3.as_deref(),
                    column.4
                ),
                (want.0, want.1, want.2, want.3, want.4),
                "column {}",
                column.0
            );
        }
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn a_second_set_of_the_same_bot_is_already() {
        // 256–260, before the scene reads the pin makes at 262–280.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-already");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let bot = id(1);
        assert_eq!(
            store.set_persistent(&write(bot, id(2), id(3))).await,
            BotPersistError::Ok
        );
        assert!(store.is_persistent(bot));
        assert_eq!(
            store.set_persistent(&write(bot, id(2), id(3))).await,
            BotPersistError::Already
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_region_cap_refuses_at_the_cap_and_admits_below_it() {
        // 606–613 with a configured 3: `count >= cap`, so two active rows admit
        // the third and three refuse the fourth. The boundary pair at each cap
        // is what tells `>=` from `>`.
        let mut config = enabled();
        config.max_per_region = 3;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-regioncap");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        for index in 0..3 {
            assert_eq!(
                store
                    .set_persistent(&write(id(100 + index), id(200), id(300)))
                    .await,
                BotPersistError::Ok,
                "row {index}"
            );
        }
        assert_eq!(
            store.capacity(id(200), id(300)).await,
            BotPersistError::RegionCap
        );
        assert_eq!(
            store
                .set_persistent(&write(id(103), id(200), id(300)))
                .await,
            BotPersistError::RegionCap
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_owner_cap_refuses_at_fifteen_and_admits_at_fourteen() {
        // 616–626 with the default 15 (138). The region cap is raised so only
        // the owner cap is reached, and every row has its own parcel so the
        // parcel cap is not.
        let mut config = enabled();
        config.max_per_region = 40;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-owner");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        for index in 0..14 {
            assert_eq!(
                store
                    .set_persistent(&write(id(1000 + index), id(7), id(2000 + index)))
                    .await,
                BotPersistError::Ok,
                "owner row {index}"
            );
        }
        assert_eq!(
            store
                .set_persistent(&write(id(1014), id(7), id(2100)))
                .await,
            BotPersistError::Ok,
            "the fifteenth is admitted below the cap"
        );
        assert_eq!(
            store
                .set_persistent(&write(id(1015), id(7), id(2101)))
                .await,
            BotPersistError::OwnerCap,
            "the sixteenth is refused at the cap"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_parcel_cap_refuses_at_ten_and_admits_at_nine() {
        // 629–638 with the default 10 (137). Each row has its own owner and the
        // region cap is raised, so only the parcel cap is reached.
        let mut config = enabled();
        config.max_per_region = 40;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-parcel");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        for index in 0..9 {
            assert_eq!(
                store
                    .set_persistent(&write(id(3000 + index), id(4000 + index), id(9)))
                    .await,
                BotPersistError::Ok,
                "parcel row {index}"
            );
        }
        assert_eq!(
            store
                .set_persistent(&write(id(3009), id(4009), id(9)))
                .await,
            BotPersistError::Ok,
            "the tenth is admitted below the cap"
        );
        assert_eq!(
            store
                .set_persistent(&write(id(3010), id(4010), id(9)))
                .await,
            BotPersistError::ParcelCap,
            "the eleventh is refused at the cap"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_region_cap_is_tested_before_the_owner_and_the_parcel() {
        // 606–638 in order. The first case reaches the region cap alone; the
        // second reaches the region and the owner caps together and still
        // answers REGION_CAP, which no other order gives. The fixture's
        // `caps-defaults` scenario records the same from the pin.
        let mut config = enabled();
        config.max_per_region = 1;
        config.max_per_owner = 1;
        config.max_per_parcel = 5;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-order");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), id(3))).await,
            BotPersistError::Ok
        );
        // Region full, owner and parcel free.
        assert_eq!(
            store.capacity(id(12), id(13)).await,
            BotPersistError::RegionCap
        );
        // Region full, owner also full: the region still answers first.
        assert_eq!(
            store.set_persistent(&write(id(21), id(2), id(13))).await,
            BotPersistError::RegionCap
        );
        store.close().await;
        dir.assert_removed();
    }

    // The three caps' readouts are measured in
    // `tests/bot_persistence_cap_readout.rs`, not here: `ferroan_diag`'s
    // counters are process global and six tests in this module drive a cap to
    // its limit, so a delta read inside the module counts their hits. That test
    // is one binary with one test inside it, for the reason
    // `crates/ferroan-http/tests/built_query_readout.rs` gives.

    #[tokio::test]
    async fn a_cap_of_zero_or_below_refuses_every_bot() {
        // 611, 624 and 636 compare `count >= cap` with no `> 0` gate, unlike
        // the NPC cap's (`NPCModule.cs` 162–166), where a configured 0 and a
        // negative value are both unlimited. Here both refuse the first bot.
        // The oracle records the boundary pairs at the defaults and at a
        // configured 2, but configures no cap of 0 or a negative value, so the
        // refusal below rests on this reading of the source, not on a recorded
        // verdict.
        for cap in [0, -1, i32::MIN] {
            let mut config = enabled();
            config.max_per_region = cap;
            let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-zerocap");
            let store = BotPersistenceStore::initialize(&config, dir.path(), region())
                .await
                .expect("open");
            assert_eq!(
                store.set_persistent(&write(id(1), id(2), id(3))).await,
                BotPersistError::RegionCap,
                "cap {cap}"
            );
            store.close().await;
            dir.assert_removed();
        }
    }

    #[tokio::test]
    async fn the_ttl_falls_back_to_the_default_and_stores_the_round_trip_form() {
        // 287–292: a zero or negative argument takes `DefaultTTL` and a
        // positive one is used as given.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-ttl");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let pool = store.pool.as_ref().expect("open");
        for (bot, ttl, want) in [
            (1_u128, 0, 604_800_i64),
            (2, -5, 604_800),
            (3, 60, 60),
            (4, i32::MAX, i64::from(i32::MAX)),
        ] {
            let mut row = write(id(bot), id(100 + bot), id(200 + bot));
            row.ttl_seconds = ttl;
            assert_eq!(
                store.set_persistent(&row).await,
                BotPersistError::Ok,
                "ttl {ttl}"
            );
            let row =
                sqlx::query("SELECT created_at, expires_at FROM persistent_bots WHERE bot_id = ?")
                    .bind(id(bot).to_string())
                    .fetch_one(pool)
                    .await
                    .expect("the row");
            let created: String = row.try_get("created_at").expect("created");
            let expires: Option<String> = row.try_get("expires_at").expect("expires");
            assert_round_trip(&created);
            let expires = expires.expect("a positive or default TTL gives an expiry");
            assert_round_trip(&expires);
            let until = parse_round_trip(&expires).expect("the expires text");
            let from = parse_round_trip(&created).expect("the created text");
            assert_eq!(
                (until - from).num_seconds(),
                want,
                "ttl {ttl} gave the wrong span"
            );
        }
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn a_default_ttl_of_zero_stores_no_expiry() {
        // 290–292: `effectiveTTL > 0` is the whole test, so a configured 0 and
        // a zero argument both leave `expires_at` NULL, as 291 and 360–361 say.
        let mut config = enabled();
        config.default_ttl_seconds = 0;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-nottl");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        let mut row = write(id(1), id(2), id(3));
        row.ttl_seconds = 0;
        assert_eq!(store.set_persistent(&row).await, BotPersistError::Ok);
        let expires: Option<String> =
            sqlx::query_scalar("SELECT expires_at FROM persistent_bots WHERE bot_id = ?")
                .bind(id(1).to_string())
                .fetch_one(store.pool.as_ref().expect("open"))
                .await
                .expect("the row");
        assert!(expires.is_none());
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_appearance_is_stored_as_the_bots_own_bytes_and_null_when_absent() {
        // 294–310 and 353–354: the column holds the appearance bytes packed for
        // this bot, and SQL NULL when there are none. The fixture's
        // `appearance-data` scenario records the same from the pin, where the
        // bytes are the LLSD XML of the bot's own presence.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-look");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let pool = store.pool.as_ref().expect("open");
        let marker = b"<osd><map><key>bot-marker</key><key>owner-marker</key></map></osd>";
        let mut row = write(id(1), id(2), id(3));
        row.appearance = Some(marker.to_vec());
        assert_eq!(store.set_persistent(&row).await, BotPersistError::Ok);
        let mut bare = write(id(4), id(5), id(6));
        bare.appearance = None;
        assert_eq!(store.set_persistent(&bare).await, BotPersistError::Ok);
        let stored = sqlx::query(
            "SELECT appearance_data, tags, custom_data FROM persistent_bots WHERE bot_id = ?",
        )
        .bind(id(1).to_string())
        .fetch_one(pool)
        .await
        .expect("the row");
        let appearance: Option<Vec<u8>> = stored.try_get("appearance_data").expect("blob");
        assert_eq!(appearance.as_deref(), Some(&marker[..]));
        // 355–357: tags and custom_data are NULL on this row's insert.
        let tags: Option<String> = stored.try_get("tags").expect("tags");
        let custom: Option<String> = stored.try_get("custom_data").expect("custom");
        assert!(tags.is_none() && custom.is_none());
        let bare: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT appearance_data FROM persistent_bots WHERE bot_id = ?")
                .bind(id(4).to_string())
                .fetch_one(pool)
                .await
                .expect("the row");
        assert!(bare.is_none());
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn an_appearance_past_the_bound_is_refused_and_reported() {
        // Ferroan's bound, not the pin's: AGENTS.md section 6 bounds every size
        // from outside, and the appearance is bytes a presence carries. The
        // refusal reports `region.bot-appearance-bytes` and answers the code the
        // pin's own catch answers, so a caller cannot tell the two apart.
        //
        // The whole bound in one test because the refusals move a process-global
        // counter: every phase that raises this id lives here, and no other test
        // in the binary passes an over-size appearance through any path, so this
        // test is the id's only delta reader. Three separate delta-reading tests
        // raced instead — with the window widened the pair went red 4/4 and the
        // second raiser landed inside the window (`left: 3, right: 2`) — so the
        // save and load phases joined the insert's rather than standing beside
        // it, the way npc.rs's cap gate holds all of its refusals in one test.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-bound");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let before = limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES);
        let mut row = write(id(1), id(2), id(3));
        row.appearance = Some(vec![b'x'; APPEARANCE_BYTES as usize + 1]);
        assert_eq!(store.set_persistent(&row).await, BotPersistError::NotFound);
        assert_eq!(
            limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES),
            before + 1,
            "the refusal reports region.bot-appearance-bytes"
        );
        // Nothing was stored, so the cap slot is still free.
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM persistent_bots")
            .fetch_one(store.pool.as_ref().expect("open"))
            .await
            .expect("count");
        assert_eq!(count, 0);
        // At the bound it is admitted, so the test is `>` and not `>=`.
        let mut at = write(id(4), id(5), id(6));
        let admitted = vec![b'x'; APPEARANCE_BYTES as usize];
        at.appearance = Some(admitted.clone());
        assert_eq!(store.set_persistent(&at).await, BotPersistError::Ok);

        // The save's write path, which the pin does not bound: a dirty bot's
        // over-size appearance is refused with the same report, and the row
        // still writes through the pin's own position-and-rotation statement
        // (735–741), so the position saves and the column keeps the bytes the
        // insert admitted.
        store.mark_appearance_dirty(id(4));
        let before = limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES);
        let world = TestWorld::default().with_pose(
            id(4),
            PersistentBotPose {
                position: Vec3::new(10.0, 20.0, 30.0),
                rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
                appearance: Some(vec![b'z'; APPEARANCE_BYTES as usize + 1]),
            },
        );
        assert_eq!(
            store.save_all_positions(&world).await,
            1,
            "the fallback statement still writes the row"
        );
        assert_eq!(
            limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES),
            before + 1,
            "the save's refusal reports the same id"
        );
        let saved =
            sqlx::query("SELECT appearance_data, position_x FROM persistent_bots WHERE bot_id = ?")
                .bind(id(4).to_string())
                .fetch_one(store.pool.as_ref().expect("open"))
                .await
                .expect("the row");
        let appearance: Option<Vec<u8>> = saved.try_get("appearance_data").expect("blob");
        assert_eq!(
            appearance.as_deref(),
            Some(&admitted[..]),
            "the column keeps the bytes the insert admitted"
        );
        let position_x: f64 = saved.try_get("position_x").expect("position");
        assert_eq!(position_x, 10.0, "the fallback wrote the position");

        // An appearance at the bound is written by the save too: no report, and
        // the column carries the bound's worth.
        store.mark_appearance_dirty(id(4));
        let before = limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES);
        let at_bound = vec![b'y'; APPEARANCE_BYTES as usize];
        let world = TestWorld::default().with_pose(
            id(4),
            PersistentBotPose {
                position: Vec3::new(11.0, 21.0, 31.0),
                rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
                appearance: Some(at_bound.clone()),
            },
        );
        assert_eq!(store.save_all_positions(&world).await, 1);
        assert_eq!(
            limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES),
            before,
            "at the bound nothing is reported"
        );
        let rewritten = sqlx::query("SELECT appearance_data FROM persistent_bots WHERE bot_id = ?")
            .bind(id(4).to_string())
            .fetch_one(store.pool.as_ref().expect("open"))
            .await
            .expect("the row");
        let written_appearance: Option<Vec<u8>> =
            rewritten.try_get("appearance_data").expect("blob");
        assert_eq!(written_appearance.as_deref(), Some(&at_bound[..]));

        // The load's read side: a file seeded elsewhere with an over-size blob
        // must not pull an unbounded blob into the record. The pin reads the
        // column back with no cap (917–979); the bound reports under the load's
        // route and the over-size column reads as no appearance, the shape the
        // pin has for a presence without one (295–296). Both rows still load
        // and queue.
        seed_active(&store, region(), id(7000), id(8000), id(9000), id(9500), 60).await;
        seed_active(&store, region(), id(7001), id(8001), id(9000), id(9500), 50).await;
        let over = vec![b'q'; APPEARANCE_BYTES as usize + 1];
        let through = vec![b'w'; APPEARANCE_BYTES as usize];
        for (bot, bytes) in [(id(7000), &over), (id(7001), &through)] {
            sqlx::query("UPDATE persistent_bots SET appearance_data = ? WHERE bot_id = ?")
                .bind(bytes)
                .bind(bot.to_string())
                .execute(store.pool.as_ref().expect("open"))
                .await
                .expect("the blob");
        }
        let before = limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES);
        // The creator object exists, so the cleanup's sweep — which runs before
        // the load — leaves both seeded rows active and queues them in the
        // created_at ASC order. (The sweep does orphan `id(4)`, whose creator
        // has no part in this world; nothing below asserts it.)
        let world = TestWorld::default().with_part(id(9000));
        let plan = store.load_persistent_bots(&world).await;
        assert_eq!(plan.queue.len(), 2, "both rows still load and queue");
        assert_eq!(
            plan.queue[0].bot_id,
            id(7000),
            "the created_at ASC order holds"
        );
        assert!(
            plan.queue[0].appearance.is_none(),
            "the over-size column reads as no appearance"
        );
        assert_eq!(plan.queue[1].bot_id, id(7001));
        assert_eq!(
            plan.queue[1].appearance.as_deref(),
            Some(&through[..]),
            "at the bound the column reads through"
        );
        assert_eq!(
            limit_hits(ferroan_diag::BOT_APPEARANCE_BYTES),
            before + 1,
            "only the over-size column reports"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn a_name_past_the_bound_is_refused_and_reported() {
        // The same bound over the two names, each checked on its own so a wide
        // last name is not missed behind a short first one.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-name");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let before = limit_hits(ferroan_diag::BOT_NAME_BYTES);
        let mut first = write(id(1), id(2), id(3));
        first.first_name = "x".repeat(NAME_BYTES as usize + 1);
        assert_eq!(
            store.set_persistent(&first).await,
            BotPersistError::NotFound
        );
        assert_eq!(limit_hits(ferroan_diag::BOT_NAME_BYTES), before + 1);
        let mut last = write(id(4), id(5), id(6));
        last.last_name = "x".repeat(NAME_BYTES as usize + 1);
        assert_eq!(store.set_persistent(&last).await, BotPersistError::NotFound);
        assert_eq!(limit_hits(ferroan_diag::BOT_NAME_BYTES), before + 2);
        let mut at = write(id(7), id(8), id(9));
        at.last_name = "x".repeat(NAME_BYTES as usize);
        assert_eq!(store.set_persistent(&at).await, BotPersistError::Ok);
        store.close().await;
        dir.assert_removed();

        // The read side, which the pin does not bound at all: `LoadPersistentBots`
        // reads the two columns into records (946–947) and `ListActiveBots` into
        // console rows (1312–1313), both through `reader.GetString`, so a file
        // seeded elsewhere with a wide name would materialise it into the respawn
        // queue or the list. Both reads now fetch each name through
        // `substr(CAST(name AS BLOB), 1, NAME_BYTES + 1)` and charge it, under
        // the read's own route. A wide name refuses its row, which is the shape
        // the pin's own decode failure has: the list answers the rows built
        // before it and stops (1324–1327), the load answers the empty plan
        // (975–979). This test stays the id's only delta reader, so the read
        // phases join the insert's rather than standing beside it.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-name-read");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        // The wide name is on the newer row, so the older one reads first and the
        // list's answer proves it stopped at the wide one rather than at the cap.
        seed_active(&store, region(), id(7000), id(8000), id(9000), id(9500), 60).await;
        seed_active(&store, region(), id(7001), id(8001), id(9000), id(9500), 50).await;
        set_column(
            &store,
            id(7001),
            "bot_first_name",
            Some(&"x".repeat(NAME_BYTES as usize + 1)),
        )
        .await;
        let world = TestWorld::default().with_part(id(9000));

        let before = limit_hits(ferroan_diag::BOT_NAME_BYTES);
        let listed = store.list_active_bots().await;
        assert_eq!(
            listed.len(),
            1,
            "the list carries the row before the wide name and stops at it"
        );
        assert_eq!(listed[0].bot_id, id(7000));
        assert_eq!(
            limit_hits(ferroan_diag::BOT_NAME_BYTES),
            before + 1,
            "the list reports region.bot-name-bytes"
        );

        let before = limit_hits(ferroan_diag::BOT_NAME_BYTES);
        let plan = store.load_persistent_bots(&world).await;
        assert!(
            plan.queue.is_empty(),
            "the load answers the empty plan, as the pin's catch does"
        );
        assert_eq!(plan.deactivated, 0, "the refused row is never validated");
        assert_eq!(plan.interval_ms, None, "an empty queue starts no timer");
        assert_eq!(
            limit_hits(ferroan_diag::BOT_NAME_BYTES),
            before + 1,
            "the load reports the same id under its own route"
        );
        store.close().await;
        dir.assert_removed();

        // At the bound both names read through on both reads and report nothing,
        // so the test is `>` and not `>=` on the read side as on the write side.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-name-at");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        seed_active(&store, region(), id(7002), id(8002), id(9000), id(9500), 60).await;
        let at_bound = "y".repeat(NAME_BYTES as usize);
        set_column(&store, id(7002), "bot_last_name", Some(&at_bound)).await;
        let before = limit_hits(ferroan_diag::BOT_NAME_BYTES);
        let listed = store.list_active_bots().await;
        assert_eq!(listed.len(), 1, "the row at the bound is listed");
        assert_eq!(listed[0].last_name, at_bound, "the whole name reads back");
        let plan = store.load_persistent_bots(&world).await;
        assert_eq!(plan.queue.len(), 1, "the row at the bound queues");
        assert_eq!(plan.queue[0].last_name, at_bound);
        assert_eq!(
            limit_hits(ferroan_diag::BOT_NAME_BYTES),
            before,
            "at the bound nothing is reported"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn an_over_length_cell_is_bounded_on_every_read_and_reported() {
        // Ferroan's bound, not the pin's: the pin reads every cell of these three
        // reads with nothing in front of it — `UUID.Parse(reader.GetString(...))`
        // for the six ids (940–945, 1310–1311, 1316), `DateTime.Parse` for the three
        // timestamps (965–968) and `GetString` behind an `IsDBNull` test for
        // `tags`/`custom_data` (953–954) — and the table declares no length SQLite
        // enforces on any of them (188–215), so a file seeded elsewhere with a wide
        // cell materialises it in full and, on the load, into every record the
        // respawn queue holds. Each read now fetches every such cell through
        // `substr(CAST(cell AS BLOB), 1, CELL_BYTES + 1)` and charges it per cell
        // under `region.bot-persistent-cell-bytes`, under the route of the read.
        //
        // The whole bound in one test because the refusals move a process-global
        // counter, the way `an_appearance_past_the_bound_is_refused_and_reported`
        // holds all of that id's phases: no other test in the binary passes an
        // over-length cell through any of the three reads.
        let world = TestWorld::default().with_part(id(9000));
        let wide = "z".repeat(CELL_BYTES as usize + 1);

        // The two optional columns degrade: a wide `tags` or `custom_data` reads
        // as the pin's own absent shape, SQL NULL, and the row still loads and
        // queues. A cell inside the bound reads through on the third row, so the
        // two `is_none` assertions are not satisfied by a decode that answers
        // nothing.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-cell-optional");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        seed_active(&store, region(), id(7000), id(8000), id(9000), id(9500), 60).await;
        seed_active(&store, region(), id(7001), id(8001), id(9000), id(9500), 50).await;
        seed_active(&store, region(), id(7002), id(8002), id(9000), id(9500), 40).await;
        set_column(&store, id(7000), "tags", Some(&wide)).await;
        set_column(&store, id(7001), "custom_data", Some(&wide)).await;
        set_column(&store, id(7002), "tags", Some(r#"["patrol","guard"]"#)).await;
        let before = limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES);
        let plan = store.load_persistent_bots(&world).await;
        assert_eq!(
            plan.queue.len(),
            3,
            "neither optional column refuses its row, in the created_at ASC order"
        );
        assert_eq!(plan.queue[0].bot_id, id(7000));
        assert!(
            plan.queue[0].tags_json.is_none(),
            "the wide tags read as the pin's NULL"
        );
        assert!(
            plan.queue[1].custom_data_json.is_none(),
            "the wide custom_data reads as the pin's NULL"
        );
        assert_eq!(
            plan.queue[2].tags_json.as_deref(),
            Some(r#"["patrol","guard"]"#),
            "a cell inside the bound reads through"
        );
        assert_eq!(
            limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES),
            before + 2,
            "each wide optional column reports once"
        );
        store.close().await;
        dir.assert_removed();

        // The identity cells refuse their row: a wide `owner_id`, `created_at` or
        // `expires_at` is that row's own decode failure, so the load answers the
        // empty plan and deactivates nothing, the shape the pin's parse throws
        // into its catch (975–979). A wide `expires_at` must not read as no
        // expiry, which would make the row immortal to the cleanup's expiry test
        // (792–797); the empty plan is what proves it refused instead. `bot_id`
        // is not here because the sweep reads it too, and its two reads are driven
        // below where each count is the read's alone.
        for column in ["owner_id", "created_at", "expires_at", "updated_at"] {
            let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-cell-identity");
            let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
                .await
                .expect("open");
            seed_active(&store, region(), id(7003), id(8003), id(9000), id(9500), 60).await;
            set_column(&store, id(7003), column, Some(&wide)).await;
            let before = limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES);
            let plan = store.load_persistent_bots(&world).await;
            assert!(
                plan.queue.is_empty(),
                "a wide {column} refuses the row, so the load answers the empty plan"
            );
            assert_eq!(plan.deactivated, 0, "the refused row is never validated");
            assert_eq!(
                limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES),
                before + 1,
                "the load reports the wide {column} once"
            );
            store.close().await;
            dir.assert_removed();
        }

        // The sweep's two cells, read directly so each count is the sweep's alone:
        // a wide cell leaves the row alone, the answer the pin's `UUID.TryParse`
        // (814) gives a creator that does not parse, and reports under the
        // cleanup's route.
        for column in ["bot_id", "creator_object"] {
            let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-cell-sweep");
            let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
                .await
                .expect("open");
            seed_active(&store, region(), id(7004), id(8004), id(9000), id(9500), 60).await;
            set_column(&store, id(7004), column, Some(&wide)).await;
            let before = limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES);
            let report = store.run_cleanup(&world).await;
            assert_eq!(report.orphaned, 0, "a wide {column} orphans nothing");
            assert_eq!(report.expired, 0, "and expires nothing");
            let active: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM persistent_bots WHERE active = 1")
                    .fetch_one(&pool(&store).await)
                    .await
                    .expect("the count");
            assert_eq!(active, 1, "the row stays active for a later read");
            assert_eq!(
                limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES),
                before + 1,
                "the sweep reports the wide {column} once"
            );
            store.close().await;
            dir.assert_removed();
        }

        // The list read, whose answer is the rows built before the refusal: a wide
        // `bot_id` or `owner_id` empties it and reports once under the admin
        // route.
        for column in ["bot_id", "owner_id"] {
            let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-cell-list");
            let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
                .await
                .expect("open");
            seed_active(&store, region(), id(7005), id(8005), id(9000), id(9500), 60).await;
            set_column(&store, id(7005), column, Some(&wide)).await;
            let before = limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES);
            let listed = store.list_active_bots().await;
            assert!(listed.is_empty(), "a wide {column} empties the list");
            assert_eq!(
                limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES),
                before + 1,
                "the list reports the wide {column} once"
            );
            store.close().await;
            dir.assert_removed();
        }

        // A cell at the bound reads through, so the test is `>` and not `>=` on
        // the read side as on the write side: 64 KiB of `tags` loads and reports
        // nothing.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-cell-at");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        seed_active(&store, region(), id(7006), id(8006), id(9000), id(9500), 60).await;
        let at_bound = "b".repeat(CELL_BYTES as usize);
        set_column(&store, id(7006), "tags", Some(&at_bound)).await;
        let before = limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES);
        let plan = store.load_persistent_bots(&world).await;
        assert_eq!(plan.queue.len(), 1, "the row at the bound queues");
        assert_eq!(
            plan.queue[0].tags_json.as_deref(),
            Some(at_bound.as_str()),
            "the whole cell reads back"
        );
        assert_eq!(
            limit_hits(ferroan_diag::BOT_PERSISTENT_CELL_BYTES),
            before,
            "at the bound nothing is reported"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_region_reads_are_bounded_at_the_cap_and_report() {
        // AGENTS.md section 6 bounds every size that comes from outside. The pin
        // reads every active row of the region with no `LIMIT` (922–931 for the
        // load, 806 for the orphan sweep, 1296–1301 for the list); the only thing
        // keeping that read bounded is the write-side invariant at 606–613, where
        // a row is inserted only while the region's active count is below the cap.
        // A file holding more active rows than the cap — a cap lowered between
        // restarts, or one seeded elsewhere — breaks that invariant, and each read
        // would size a `Vec`, a per-row loop and the respawn queue from the
        // unbounded count. Each read fetches one row past the cap, reports
        // `region.bot-persistent-active-rows` and keeps the cap's worth. Seeded
        // past a cap of two the way that break leaves the table.
        let mut config = enabled();
        config.max_per_region = 2;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-read-bound");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        for index in 0..3 {
            seed_active(
                &store,
                region(),
                id(7000 + index),
                id(8000 + index),
                id(9000),
                id(9500),
                60 - index as i64,
            )
            .await;
        }

        // The list read answers the cap's worth, not the file's three, and
        // reports once. The list takes no world, so nothing else intervenes.
        let before = limit_hits(ferroan_diag::BOT_PERSISTENT_ACTIVE_ROWS);
        let listed = store.list_active_bots().await;
        assert_eq!(
            listed.len(),
            2,
            "the list keeps the cap's worth, not the file's three"
        );
        assert_eq!(
            limit_hits(ferroan_diag::BOT_PERSISTENT_ACTIVE_ROWS),
            before + 1,
            "the list reports region.bot-persistent-active-rows"
        );

        // The load read bounds the respawn queue at the cap. It runs the cleanup
        // first, whose orphan sweep is bounded by the same helper, so two reports
        // fire: one for the sweep, one for the load. The creator object exists, so
        // the sweep deactivates nothing and all three rows are still active when
        // the load reads them; the in-memory set stays empty (the raw insert did
        // not go through `set_persistent`), so the cap clause passes and both
        // kept rows queue.
        let before = limit_hits(ferroan_diag::BOT_PERSISTENT_ACTIVE_ROWS);
        let world = TestWorld::default().with_part(id(9000));
        let plan = store.load_persistent_bots(&world).await;
        assert_eq!(
            plan.queue.len(),
            2,
            "the respawn queue is bounded at the cap, not the file's three"
        );
        assert_eq!(
            limit_hits(ferroan_diag::BOT_PERSISTENT_ACTIVE_ROWS),
            before + 2,
            "the orphan sweep and the load each report once"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn deactivate_record_takes_the_row_inactive_and_drops_the_set_entry() {
        // `DeactivateRecord` (1184–1207): the row goes inactive with the reason
        // handed in, the persistent-set entry is dropped (1199–1200), and the
        // `active = 1` guard (1192) leaves an already-inactive row's reason alone.
        // The oracle records no verdict for this method, so the assertion is the
        // pin's own column writes, read back through the store's pool.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-deactivate");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), id(3))).await,
            BotPersistError::Ok
        );
        assert!(store.is_persistent(id(1)));
        store.deactivate_record(id(1), "test_reason").await;
        assert_eq!(active_flag(&store, id(1)).await, 0, "the row is inactive");
        assert_eq!(
            reason_of(&store, id(1)).await,
            "test_reason",
            "with the reason handed in"
        );
        assert!(!store.is_persistent(id(1)), "the set entry is dropped");
        // 1192: a second call matches no active row, so the first reason stands.
        store.deactivate_record(id(1), "second").await;
        assert_eq!(
            reason_of(&store, id(1)).await,
            "test_reason",
            "the active = 1 guard holds the first reason"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn on_bot_removed_takes_a_held_bot_inactive_and_leaves_a_stranger() {
        // `OnBotRemoved` (1340–1348): a bot the store holds is taken inactive with
        // reason `bot_removed`, dropped from the set and the dirty set; a bot it
        // does not hold is left alone (1342), so a stranger's row stays active and
        // untouched.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-removed");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), id(3))).await,
            BotPersistError::Ok
        );
        store.mark_appearance_dirty(id(1));
        store.on_bot_removed(id(1)).await;
        assert_eq!(
            active_flag(&store, id(1)).await,
            0,
            "the held bot is inactive"
        );
        assert_eq!(
            reason_of(&store, id(1)).await,
            "bot_removed",
            "with the removal reason"
        );
        assert!(!store.is_persistent(id(1)), "and dropped from the set");
        // A stranger — a row the store does not hold in its set — is left alone.
        seed_active(&store, region(), id(9), id(10), id(11), id(12), 0).await;
        store.on_bot_removed(id(9)).await;
        assert_eq!(
            active_flag(&store, id(9)).await,
            1,
            "the stranger's row stays active"
        );
        assert_eq!(reason_of(&store, id(9)).await, "<null>", "untouched");
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_respawn_database_half_moves_the_row_and_the_set_entry() {
        // `UpdateBotIDInDb` (1155–1175) moves the row to the key a respawn gave
        // when the bot could not have its old one; `move_persistent_id` (1138–1142)
        // is the in-memory half, dropping the old key and adding the new. The two
        // are separate: the row move touches the table and leaves the set on the
        // old key, the set move changes only memory.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-idmove");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), id(3))).await,
            BotPersistError::Ok
        );
        // The row move: the old key stops naming a row, the new one starts.
        store.update_bot_id_in_db(id(1), id(7)).await;
        assert_eq!(
            rows_for(&store, id(1)).await,
            0,
            "the old key no longer names a row"
        );
        assert_eq!(
            rows_for(&store, id(7)).await,
            1,
            "the row now answers the new key"
        );
        // `update_bot_id_in_db` left the set on the old key; `move_persistent_id`
        // moves it.
        assert!(
            store.is_persistent(id(1)),
            "the set still holds the old key"
        );
        store.move_persistent_id(id(1), id(7));
        assert!(!store.is_persistent(id(1)), "the old key left the set");
        assert!(store.is_persistent(id(7)), "the new key joined the set");
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_region_shutdown_rewrites_every_persistent_bots_appearance() {
        // `OnRegionShutdown` (862–893) marks every persistent bot's appearance
        // dirty (866–874), runs the final save (877) and closes the file (888–
        // 889). The mark-all step is what this row adds over `save-positions`: a
        // bot left clean at create is still saved, because the shutdown dirties
        // the whole set first. Two bots are seeded, only one marked dirty, each
        // given a pose with an appearance of its own; the shutdown closes the
        // store, so the file is reopened through a second connection — the way
        // `break_the_file` does — to read both appearance columns.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-shutdown");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let path = store.database_file().expect("an open store").to_path_buf();
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), id(3))).await,
            BotPersistError::Ok
        );
        assert_eq!(
            store.set_persistent(&write(id(4), id(5), id(6))).await,
            BotPersistError::Ok
        );
        // Only the first bot is dirty at create; the second is left clean, so a
        // save without the mark-all step would leave its appearance unwritten.
        store.mark_appearance_dirty(id(1));
        let world = TestWorld::default()
            .with_pose(
                id(1),
                PersistentBotPose {
                    position: Vec3::new(10.0, 0.0, 0.0),
                    rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
                    appearance: Some(b"<osd/><first/>".to_vec()),
                },
            )
            .with_pose(
                id(4),
                PersistentBotPose {
                    position: Vec3::new(20.0, 0.0, 0.0),
                    rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
                    appearance: Some(b"<osd/><second/>".to_vec()),
                },
            );
        store.on_region_shutdown(&world).await;
        use sqlx::Row;
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
            .await
            .expect("the file survives the close");
        for (bot, want) in [
            (id(1), b"<osd/><first/>".as_slice()),
            (id(4), b"<osd/><second/>".as_slice()),
        ] {
            let got: Option<Vec<u8>> =
                sqlx::query("SELECT appearance_data FROM persistent_bots WHERE bot_id = ?")
                    .bind(bot.to_string())
                    .fetch_one(&pool)
                    .await
                    .expect("a row")
                    .try_get("appearance_data")
                    .expect("a BLOB column");
            assert_eq!(
                got.as_deref(),
                Some(want),
                "the shutdown saved every persistent bot's appearance, the clean one included"
            );
        }
        ferroan_db::close_sqlx_pool(&pool).await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn the_persistent_set_is_memory_and_not_the_table() {
        // 104 and 427–431: `Initialize` does not read the table into
        // `m_persistentBotIDs`, so a row an earlier process wrote is not
        // persistent until `SetPersistent` says so. Q633's `LoadPersistentBots`
        // is what fills it, and this test holds the gap the pin leaves.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-set");
        let bot = id(1);
        let first = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            first.set_persistent(&write(bot, id(2), id(3))).await,
            BotPersistError::Ok
        );
        first.close().await;
        let second = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert!(
            !second.is_persistent(bot),
            "the row is in the file, not in the set"
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM persistent_bots")
            .fetch_one(second.pool.as_ref().expect("open"))
            .await
            .expect("count");
        assert_eq!(count, 1, "the file kept the row");
        second.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn a_remove_deletes_the_row_and_forgets_the_key() {
        // 385–422. The bot carries on as a non-persistent bot: the row goes and
        // the key goes, and nothing else is touched. The DELETE is `WHERE bot_id
        // = @id` (400–405), so a second bot's row has to survive the first one's
        // removal. The fixture's `remove-persistent` records `other_bot_rows 1`
        // for exactly that, and a port that deleted by region, by parcel or by
        // owner would answer OK and pass a test that counted the table alone.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-remove");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let bot = id(1);
        let other = id(2);
        assert_eq!(
            store.set_persistent(&write(bot, id(3), id(4))).await,
            BotPersistError::Ok
        );
        assert_eq!(
            store.set_persistent(&write(other, id(3), id(5))).await,
            BotPersistError::Ok
        );
        assert_eq!(store.remove_persistent(bot).await, BotPersistError::Ok);
        assert!(!store.is_persistent(bot));
        assert!(
            store.is_persistent(other),
            "407–411 removes one key and not the set"
        );
        assert_eq!(rows_for(&store, bot).await, 0, "the removed row is gone");
        assert_eq!(
            rows_for(&store, other).await,
            1,
            "the other bot's row survives its neighbour's removal"
        );
        // 392–396: an unknown key is NOT_FOUND, and removing twice is too.
        assert_eq!(
            store.remove_persistent(bot).await,
            BotPersistError::NotFound
        );
        assert_eq!(rows_for(&store, other).await, 1);
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn a_removed_frees_its_cap_slot() {
        // The cap counts active rows (608, 620, 633), so a delete releases the
        // slot the pin's cleanup would otherwise have to.
        let mut config = enabled();
        config.max_per_parcel = 1;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-slot");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        let parcel = id(9);
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), parcel)).await,
            BotPersistError::Ok
        );
        assert_eq!(
            store.set_persistent(&write(id(3), id(4), parcel)).await,
            BotPersistError::ParcelCap
        );
        assert_eq!(store.remove_persistent(id(1)).await, BotPersistError::Ok);
        assert_eq!(
            store.set_persistent(&write(id(5), id(6), parcel)).await,
            BotPersistError::Ok
        );
        store.close().await;
        dir.assert_removed();
    }

    #[test]
    fn the_three_timestamps_are_the_round_trip_form() {
        // 358–361 write `DateTime.UtcNow.ToString("o")` and 794 compares two of
        // them as text, so the form has to be fixed-width with an offset: a
        // later instant must be the greater string.
        let moment = parse_round_trip("2026-12-14T01:02:03.0040050Z").expect("a literal");
        assert_eq!(round_trip(&moment), "2026-12-14T01:02:03.0040050Z");
        let earlier = round_trip(&moment);
        let later = round_trip(&(moment + TimeDelta::seconds(1)));
        assert!(later > earlier, "{later} is not above {earlier}");
        assert_round_trip(&later);
        // A sub-millisecond instant keeps seven digits, which is the tick
        // resolution .NET's `fffffff` gives and RFC 3339's three do not.
        let fine = parse_round_trip("2026-12-14T01:02:03.0000001Z").expect("a literal");
        assert_eq!(round_trip(&fine), "2026-12-14T01:02:03.0000001Z");
    }

    /// The oracle's fixture, parsed into scenario blocks.
    ///
    /// `tools/bot-persistence-oracle` compiles the pinned
    /// `BotPersistenceManager.cs` and records what it decided; this reads the
    /// recording. A value the run draws is a relation in the fixture and is
    /// compared as one, so a .NET patch change or a different scratch folder
    /// alters no byte here.
    fn oracle() -> std::collections::HashMap<String, std::collections::HashMap<String, String>> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bot-persistence/store.txt");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let mut table: std::collections::HashMap<
            String,
            std::collections::HashMap<String, String>,
        > = Default::default();
        let mut block: Option<String> = None;
        for line in text.lines() {
            if let Some(name) = line.strip_prefix("scenario ") {
                block = Some(name.to_owned());
                table.entry(name.to_owned()).or_default();
                continue;
            }
            let Some(name) = block.as_deref() else {
                continue;
            };
            // A value may carry spaces — `table_sql` holds a whole statement —
            // so only the first space separates.
            let Some((key, value)) = line.split_once(' ') else {
                continue;
            };
            table
                .get_mut(name)
                .expect("the scenario was opened")
                .insert(key.to_owned(), value.to_owned());
        }
        table
    }

    /// One recorded key, failing by name when the scenario or the key is gone.
    /// The parsed fixture: one map per scenario, one string per key.
    type Fixture = std::collections::HashMap<String, std::collections::HashMap<String, String>>;

    fn recorded(table: &Fixture, scenario: &str, key: &str) -> String {
        table
            .get(scenario)
            .unwrap_or_else(|| panic!("the fixture has no {scenario} scenario"))
            .get(key)
            .unwrap_or_else(|| panic!("the fixture's {scenario} records no {key}"))
            .clone()
    }

    /// A flag recorded as `true` or `false`.
    fn recorded_bool(
        table: &std::collections::HashMap<String, std::collections::HashMap<String, String>>,
        scenario: &str,
        key: &str,
    ) -> bool {
        let value = recorded(table, scenario, key);
        match value.as_str() {
            "true" => true,
            "false" => false,
            other => panic!("{scenario} {key} is {other:?}, not a flag"),
        }
    }

    /// The region id the oracle ran, from the file name it recorded. The path
    /// rule is compared against the pin's own answer for that id, so the
    /// literal is the fixture's and not a second transcription.
    fn oracle_region_id(
        table: &std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    ) -> Uuid {
        let basename = recorded(table, "defaults", "db_basename");
        let stem = basename
            .strip_prefix("botpersistence_")
            .and_then(|rest| rest.strip_suffix(".db"))
            .unwrap_or_else(|| panic!("{basename:?} is not botpersistence_<id>.db"));
        Uuid::parse_str(stem).unwrap_or_else(|error| panic!("{stem:?}: {error}"))
    }

    /// The pinned `RemovePersistent`'s answers, eight of the fixture's ten keys.
    /// The two it does not reach are `wrong_owner_code` and `wrong_owner_bot_rows`:
    /// the pin tests permission at 389 before the set test at 392–396, so a caller
    /// that does not own a *persistent* bot is answered NOT_FOUND and its row
    /// survives — which is what keeps the region's persistent set from being an
    /// oracle over an unowned caller, the leak `SetPersistent` has at 256–263.
    /// This port's `remove_persistent` takes no owner, because the pin's permission
    /// test reads the scene through `BotManager.CheckPermission`, so that pair is
    /// the reference Q550 reproduces when it wires the five `bot*` calls. Nothing
    /// here can answer it and no test here pretends to.
    #[tokio::test]
    async fn the_removal_verdicts_match_the_persistence_oracle() {
        let table = oracle();
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-remove-oracle");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        // The scenario's own rows: bots 1 and 2 under one owner, bot 3 under
        // another, so the region count is three and no owner cap is near.
        for bot in 1..=3 {
            let owner = if bot == 3 { id(12) } else { id(11) };
            assert_eq!(
                store
                    .set_persistent(&write(id(bot), owner, id(20 + bot)))
                    .await,
                BotPersistError::Ok,
                "bot {bot} was not persisted"
            );
        }
        assert_eq!(
            region_rows(&store).await,
            recorded_number(&table, "remove-persistent", "rows_after_three_sets"),
            "the rows this store holds are not the rows the scenario inserted"
        );

        let bot = id(1);
        let other = id(2);
        assert_eq!(
            store.remove_persistent(bot).await.code(),
            recorded_code(&table, "remove-persistent", "remove_code"),
            "the pin answered OK for the removal"
        );
        assert_eq!(
            rows_for(&store, bot).await,
            recorded_number(&table, "remove-persistent", "removed_bot_rows"),
            "the removed bot's row count"
        );
        assert_eq!(
            rows_for(&store, other).await,
            recorded_number(&table, "remove-persistent", "other_bot_rows"),
            "the DELETE is per bot, so the other row survives"
        );
        assert_eq!(
            region_rows(&store).await,
            recorded_number(&table, "remove-persistent", "removed_region_rows"),
            "the region's row count after the removal"
        );
        // 392–396: the key is out of the set, so the second removal is NOT_FOUND
        // and touches no row.
        assert_eq!(
            store.remove_persistent(bot).await.code(),
            recorded_code(&table, "remove-persistent", "repeat_remove_code"),
            "the pin answered NOT_FOUND for the repeat"
        );
        assert_eq!(
            rows_for(&store, bot).await,
            recorded_number(&table, "remove-persistent", "repeat_removed_bot_rows"),
            "the repeat removed nothing"
        );
        // 387–388: the disabled branch reaches no table at all.
        let off = BotPersistenceStore::initialize(
            &BotPersistenceConfig::disabled(),
            dir.path(),
            region(),
        )
        .await
        .expect("a disabled config never fails");
        assert_eq!(
            off.remove_persistent(bot).await.code(),
            recorded_code(&table, "remove-persistent", "disabled_code"),
            "the pin answered DISABLED without a database"
        );
        store.close().await;
        off.close().await;
        dir.assert_removed();
    }

    /// One column's stored value, in the shape its declared type gives it. The
    /// fixture records every column as text, so a REAL is compared as a number and
    /// never as a formatting of one.
    #[derive(Debug, PartialEq)]
    enum Stored {
        Null,
        Text(String),
        Real(f64),
        Int(i64),
    }

    /// The four columns the run draws at runtime, which `row-columns` excludes and
    /// `ttl` and `appearance-data` record as relations instead.
    const DRAWN: [&str; 4] = ["created_at", "updated_at", "expires_at", "appearance_data"];

    /// The row the pinned `SetPersistent` wrote, column by column.
    ///
    /// The insert at 318–364 names 22 of the table's 23 columns — it omits
    /// `deactivation_reason` — and binds 21 of them in a fixed order; the one it
    /// does not bind is `active`, which takes the SQL literal `1` at 336, while
    /// `tags` and `custom_data` are bound even though both usually carry
    /// `DBNull.Value` (355–357), so 22 named columns, 21 binds and one literal is
    /// the whole arithmetic and the SQL text carries no `?` at all. Nine of
    /// those binds are read from the presence, the two names, the three position
    /// components and the four rotation components, and are written to columns no
    /// other test in this file reads back; the two creator keys come from the
    /// method's arguments. A transposed bind would leave every one of those tests
    /// green while writing rows the cleanup pass and Q633's respawn read.
    ///
    /// Both scenarios feed this test: `schema-columns` says what type each column
    /// is and `row-columns` says what the pin put in it, for a bot the oracle placed
    /// at an explicit position under explicit names. This test writes those same
    /// values and asserts each column holds the one the pin held, so the comparison
    /// is position by position and not a count. The store is built over the
    /// oracle's region id because `region_id` is one of the compared columns.
    #[tokio::test]
    async fn the_row_columns_match_the_persistence_oracle() {
        let table = oracle();
        let region = oracle_region_id(&table);
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-row");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region)
            .await
            .expect("open");
        let pool = store.pool.as_ref().expect("open");
        let uuid = |key: &str| {
            Uuid::parse_str(&recorded(&table, "row-columns", key))
                .unwrap_or_else(|error| panic!("{key}: {error}"))
        };
        let number = |key: &str| {
            recorded(&table, "row-columns", key)
                .parse::<f32>()
                .unwrap_or_else(|error| panic!("{key}: {error}"))
        };
        let written = PersistentBotWrite {
            bot_id: uuid("column_bot_id"),
            owner_id: uuid("column_owner_id"),
            creator_script: uuid("column_creator_script"),
            creator_object: uuid("column_creator_object"),
            parcel_id: uuid("column_parcel_id"),
            first_name: recorded(&table, "row-columns", "column_bot_first_name"),
            last_name: recorded(&table, "row-columns", "column_bot_last_name"),
            position: Vec3::new(
                number("column_position_x"),
                number("column_position_y"),
                number("column_position_z"),
            ),
            rotation: Quat::from_xyzw(
                number("column_rotation_x"),
                number("column_rotation_y"),
                number("column_rotation_z"),
                number("column_rotation_w"),
            ),
            appearance: Some(b"<osd/>".to_vec()),
            ttl_seconds: 0,
        };
        assert_eq!(store.set_persistent(&written).await, BotPersistError::Ok);

        // The dump is every column the table has except the four the run draws, so
        // a column added to the table shows up here as a name with no value.
        let listed = recorded(&table, "row-columns", "columns_dumped");
        let mut dumped: Vec<&str> = listed.split(' ').collect();
        dumped.sort_unstable();
        let declared: Vec<String> = table
            .get("schema-columns")
            .expect("the fixture has a schema-columns scenario")
            .keys()
            .filter(|key| key.starts_with("column_") && *key != "column_count")
            .map(|key| key["column_".len()..].to_owned())
            .filter(|name| !DRAWN.contains(&name.as_str()))
            .collect();
        let mut declared = declared;
        declared.sort();
        assert_eq!(
            dumped,
            declared.iter().map(String::as_str).collect::<Vec<_>>(),
            "the columns this test read are not the table's columns minus the drawn four"
        );
        assert_eq!(
            dumped.len(),
            recorded(&table, "row-columns", "column_count_dumped")
                .parse::<usize>()
                .expect("a number"),
            "the recorded count and the recorded names disagree"
        );

        for column in &dumped {
            let kind = recorded(&table, "schema-columns", &format!("column_{column}"))
                .split(' ')
                .next()
                .unwrap_or("TEXT")
                .to_owned();
            let sql = format!("SELECT {column} FROM persistent_bots WHERE bot_id = ?");
            let stored = match kind.as_str() {
                "TEXT" => sqlx::query_scalar::<_, Option<String>>(&sql)
                    .bind(written.bot_id.to_string())
                    .fetch_one(pool)
                    .await
                    .expect("the column reads")
                    .map_or(Stored::Null, Stored::Text),
                "REAL" => sqlx::query_scalar::<_, Option<f64>>(&sql)
                    .bind(written.bot_id.to_string())
                    .fetch_one(pool)
                    .await
                    .expect("the column reads")
                    .map_or(Stored::Null, Stored::Real),
                "INTEGER" => sqlx::query_scalar::<_, Option<i64>>(&sql)
                    .bind(written.bot_id.to_string())
                    .fetch_one(pool)
                    .await
                    .expect("the column reads")
                    .map_or(Stored::Null, Stored::Int),
                other => panic!("schema-columns declares {other} for {column}"),
            };
            let want = recorded(&table, "row-columns", &format!("column_{column}"));
            match (&stored, kind.as_str()) {
                (Stored::Null, _) => {
                    assert_eq!(want, "<null>", "{column} is not null in the pin's row")
                }
                (Stored::Text(got), "TEXT") => assert_eq!(got, &want, "{column}"),
                (Stored::Real(got), "REAL") => assert_eq!(
                    *got,
                    want.parse::<f64>().expect("a number"),
                    "{column} holds a different number from the pin's row"
                ),
                (Stored::Int(got), "INTEGER") => assert_eq!(
                    *got,
                    want.parse::<i64>().expect("a number"),
                    "{column} holds a different number from the pin's row"
                ),
                (other, kind) => panic!("{column} is declared {kind} and stored {other:?}"),
            }
        }
        store.close().await;
        dir.assert_removed();
    }

    /// The three database-failure paths this module documents and the pin has:
    /// a capacity query that throws, an insert that throws and a delete that
    /// throws. Nothing else in this file reaches them, so a change that answered
    /// `Ok`, or propagated the driver's error instead of the pin's code, would
    /// stay green without these.
    #[tokio::test]
    async fn a_broken_database_refuses_rather_than_admitting() {
        // 642–646: the pin's catch logs and answers REGION_CAP, a fail-safe
        // deny. The region count is the first of the three queries (604–610), so
        // the answer is the region's code and not the parcel's, and
        // `SetPersistent` reaches the capacity test at 282–285 before its insert,
        // so the same broken file answers there too and never reaches 374–379.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-broken");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        break_the_file(&store, "DROP TABLE persistent_bots").await;
        let before = route_errors(CAPACITY_ROUTE);
        assert_eq!(
            store.capacity(id(2), id(3)).await,
            BotPersistError::RegionCap
        );
        assert_eq!(
            route_errors(CAPACITY_ROUTE),
            before + 1,
            "the failing query leaves a readout the pin's log line alone does not"
        );
        assert_eq!(
            store.set_persistent(&write(id(1), id(2), id(3))).await,
            BotPersistError::RegionCap
        );
        assert!(
            !store.is_persistent(id(1)),
            "a refused write stays out of the set"
        );
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn an_insert_that_throws_answers_not_found() {
        // 374–379: the pin logs and answers NOT_FOUND, the same code it answers
        // for a bot that does not exist. A trigger is the only way to reach this
        // catch from a test, because the three count queries at 604–640 have to
        // keep succeeding for the capacity test at 282–285 to let the insert run;
        // dropping the table answers REGION_CAP first, as the test above holds.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-insert");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        break_the_file(
            &store,
            "CREATE TRIGGER q632_block_insert BEFORE INSERT ON persistent_bots \
             BEGIN SELECT RAISE(ABORT, 'q632 blocked'); END",
        )
        .await;
        let bot = id(1);
        let before = route_errors(STORE_ROUTE);
        assert_eq!(
            store.set_persistent(&write(bot, id(2), id(3))).await,
            BotPersistError::NotFound
        );
        assert_eq!(
            route_errors(STORE_ROUTE),
            before + 1,
            "the insert's failure leaves a readout under bot.persistence"
        );
        assert!(
            !store.is_persistent(bot),
            "366–367 is not reached when the insert throws"
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM persistent_bots")
            .fetch_one(store.pool.as_ref().expect("open"))
            .await
            .expect("count");
        assert_eq!(count, 0, "the refused row is not in the table");
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn a_delete_that_throws_answers_not_found() {
        // 416–421: the same shape on the other door. The row goes in first, so
        // `is_persistent` is true at 392–396 and the delete is the statement that
        // throws. A refused delete leaves the key in the set, as 407–411 is after
        // the catch, so a later removal is attempted again rather than answered
        // NOT_FOUND for a key the store has forgotten.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-delete");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        let bot = id(1);
        assert_eq!(
            store.set_persistent(&write(bot, id(2), id(3))).await,
            BotPersistError::Ok
        );
        break_the_file(
            &store,
            "CREATE TRIGGER q632_block_delete BEFORE DELETE ON persistent_bots \
             BEGIN SELECT RAISE(ABORT, 'q632 blocked'); END",
        )
        .await;
        let before = route_errors(REMOVE_ROUTE);
        assert_eq!(
            store.remove_persistent(bot).await,
            BotPersistError::NotFound
        );
        assert_eq!(
            route_errors(REMOVE_ROUTE),
            before + 1,
            "the delete's failure leaves a readout under bot.remove-persistent"
        );
        assert!(
            store.is_persistent(bot),
            "407–411 is not reached when the delete throws"
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM persistent_bots")
            .fetch_one(store.pool.as_ref().expect("open"))
            .await
            .expect("count");
        assert_eq!(count, 1, "the row survives a delete that threw");
        store.close().await;
        dir.assert_removed();
    }

    #[tokio::test]
    async fn a_file_that_cannot_carry_the_schema_answers_err() {
        // 162–166: an enabled configuration whose file cannot be opened answers
        // Err. The two branches fail in different places and both are covered:
        // a base directory that does not exist fails at the connect (533–540),
        // and a file that is not a database opens and then fails the WAL pragma
        // or the CREATE TABLE, which is the branch that closes the pool at 551
        // before it returns.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-unwritable");
        let built = "botpersistence_11111111-2222-3333-4444-555555555555.db";
        let missing = dir.path().join("no-such-directory");
        let error = BotPersistenceStore::initialize(&enabled(), &missing, region())
            .await
            .expect_err("a directory that does not exist cannot hold the file");
        match &error {
            BotPersistenceError::Database { path, .. } => assert_eq!(
                path,
                &missing.join(built),
                "the error names the file the pin would have built (146–152)"
            ),
            other => panic!("{other:?} is not a Database error"),
        }

        std::fs::write(dir.path().join(built), b"this is not a SQLite file")
            .expect("the scratch folder is writable");
        let error = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect_err("a file that is not a database cannot carry the schema");
        match &error {
            BotPersistenceError::Database { path, .. } => {
                assert_eq!(path, &dir.path().join(built))
            }
            other => panic!("{other:?} is not a Database error"),
        }
        dir.assert_removed();
    }

    /// Q632's closing comparison, part one: the eight codes, the file name, the
    /// WAL pragma, the whole column dump and the four indexes, against the file
    /// the pinned `InitializeDatabase` and `SetPersistent` created.
    ///
    /// The column dump is the comparison `docs/LIMITS.md` and the review lessons
    /// ask for — column for column, not a count. Two things it catches that a
    /// count would not: SQLite stores `CREATE TABLE persistent_bots (` without
    /// the `IF NOT EXISTS` the pin's statement carries (the fixture's
    /// `table_sql`), and the file holds a **fourth** index,
    /// `sqlite_autoindex_persistent_bots_1`, which SQLite creates for the
    /// `bot_id TEXT PRIMARY KEY` and which no statement in the pin names.
    #[tokio::test]
    async fn the_store_matches_the_persistence_oracle() {
        let table = oracle();
        // 33–43: the eight codes, each named by the fixture's own key.
        for (key, code) in [
            ("ok", BotPersistError::Ok),
            ("not_found", BotPersistError::NotFound),
            ("no_permission", BotPersistError::NoPermission),
            ("parcel_cap", BotPersistError::ParcelCap),
            ("owner_cap", BotPersistError::OwnerCap),
            ("region_cap", BotPersistError::RegionCap),
            ("disabled", BotPersistError::Disabled),
            ("already", BotPersistError::Already),
        ] {
            assert_eq!(
                code.code().to_string(),
                recorded(&table, "error-codes", key),
                "{key}"
            );
        }
        // 146–152: the per-region name, against the id the pin ran.
        let region = oracle_region_id(&table);
        assert_eq!(region.to_string(), "00000632-0000-4000-8000-000000a00001");
        assert_eq!(
            region_database_file(Path::new("/oracle/run"), DEFAULT_DATABASE_FILE, region),
            Path::new("/oracle/run/botpersistence_00000632-0000-4000-8000-000000a00001.db")
        );
        assert_eq!(
            recorded(&table, "defaults", "db_basename"),
            "botpersistence_00000632-0000-4000-8000-000000a00001.db"
        );
        assert!(recorded_bool(&table, "defaults", "db_dir_matches_resolved"));
        // 149–152 for a configured name that is entirely extension. The fixture's
        // `db_basename` is read off the file the pinned `Initialize` really
        // created, so this is the pin's answer to `.hidden` and not this port's:
        // the leading dot is the extension, the stem is empty, and the region's
        // file therefore begins with the underscore.
        let dotfile = recorded(&table, "dotfile-database", "db_basename");
        assert_eq!(dotfile, "_00000632-0000-4000-8000-000000a00001.hidden");
        assert_eq!(
            recorded(&table, "dotfile-database", "database_file"),
            ".hidden"
        );
        assert!(recorded_bool(&table, "dotfile-database", "file_created"));
        assert!(recorded_bool(
            &table,
            "dotfile-database",
            "db_dir_matches_resolved"
        ));
        assert_eq!(
            region_database_file(Path::new("/oracle/run"), ".hidden", region),
            Path::new("/oracle/run").join(&dotfile)
        );

        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-oracle");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region)
            .await
            .expect("the scratch folder is writable");
        assert!(store.is_enabled());
        assert_eq!(
            recorded(&table, "defaults", "database_file"),
            DEFAULT_DATABASE_FILE
        );
        assert!(recorded_bool(&table, "defaults", "file_created"));
        assert!(recorded_bool(&table, "defaults", "initialized"));
        assert_eq!(
            store.journal_mode().await.as_deref(),
            Some(recorded(&table, "defaults", "journal_mode").as_str())
        );

        // 187–216: every column, name for name, in the pin's order.
        let columns = column_dump(&store).await;
        assert_eq!(
            columns.len(),
            recorded(&table, "schema-columns", "column_count")
                .parse::<usize>()
                .expect("a number"),
            "the column count differs from the file the pin created"
        );
        assert_eq!(
            recorded(&table, "schema-columns", "table_name"),
            "persistent_bots"
        );
        for column in &columns {
            let default = column.3.as_deref().unwrap_or("none");
            // The key carries the name; the value is the four remaining fields.
            let want = format!("{} {} {} {}", column.1, column.2, default, column.4);
            assert_eq!(
                want,
                recorded(&table, "schema-columns", &format!("column_{}", column.0)),
                "column {}",
                column.0
            );
        }

        // 218–220 plus the engine's own index for the primary key at 188.
        let pool = store.pool.as_ref().expect("open");
        let rows =
            sqlx::query("SELECT name, sql FROM sqlite_master WHERE type = 'index' ORDER BY name")
                .fetch_all(pool)
                .await
                .expect("the indexes");
        let mut indexes = Vec::new();
        for row in &rows {
            let name: String = row.try_get("name").expect("name");
            let sql: Option<String> = row.try_get("sql").expect("sql");
            indexes.push((name, sql.unwrap_or_else(|| "none".to_owned())));
        }
        assert_eq!(
            indexes.len(),
            recorded(&table, "schema-columns", "index_count")
                .parse::<usize>()
                .expect("a number"),
            "the pin's file holds {indexes:#?} besides the engine's own"
        );
        assert_eq!(
            recorded(&table, "schema-columns", "explicit_index_count"),
            "3"
        );
        assert_eq!(
            recorded(&table, "schema-columns", "implicit_autoindex_count"),
            "1"
        );
        for (name, sql) in &indexes {
            assert_eq!(
                sql.as_str(),
                recorded(&table, "schema-columns", &format!("index_{name}")),
                "index {name}"
            );
        }
        assert!(
            indexes
                .iter()
                .any(|(name, _)| name == "sqlite_autoindex_persistent_bots_1")
        );
        store.close().await;
        dir.assert_removed();
    }

    /// Q632's closing comparison, part two: the three caps at their defaults and
    /// at configured values, the order they are tested in, the TTL arithmetic
    /// and the two nullable columns.
    ///
    /// Each cap is driven through the real `SetPersistent`, so the rows are
    /// written by the code under test and counted by the code under test, and
    /// the verdict is compared with the one the pinned `SetPersistent` and
    /// `CheckCapacityLimits` recorded for the same counts.
    #[tokio::test]
    async fn the_caps_and_the_ttl_match_the_persistence_oracle() {
        let table = oracle();
        let region = oracle_region_id(&table);

        // `caps-defaults`: the region cap at its default 50, driven to the
        // boundary the pin recorded.
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-oracle-caps");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region)
            .await
            .expect("open");
        assert_eq!(
            store.config().max_per_region,
            recorded(&table, "caps-defaults", "region_limit")
                .parse::<i32>()
                .expect("a number")
        );
        assert_eq!(
            store.config().max_per_owner,
            recorded(&table, "caps-defaults", "owner_limit")
                .parse::<i32>()
                .expect("a number")
        );
        assert_eq!(
            store.config().max_per_parcel,
            recorded(&table, "caps-defaults", "parcel_limit")
                .parse::<i32>()
                .expect("a number")
        );
        // One owner and one parcel would be refused by their own caps first, so
        // the region walk gives every row its own owner and its own parcel.
        let limit: i32 = recorded(&table, "caps-defaults", "region_limit")
            .parse()
            .expect("a number");
        let mut admitted = 0;
        let mut refusal = None;
        for index in 0..=(limit * 2) {
            let code = store
                .set_persistent(&write(
                    Uuid::from_u128(0x10_0000 + index as u128),
                    Uuid::from_u128(0x20_0000 + index as u128),
                    Uuid::from_u128(0x30_0000 + index as u128),
                ))
                .await;
            match code {
                BotPersistError::Ok => admitted += 1,
                other => {
                    refusal = Some(other);
                    break;
                }
            }
        }
        assert_eq!(admitted, limit, "the region cap admitted past its limit");
        assert_eq!(
            refusal,
            Some(BotPersistError::RegionCap),
            "the region cap did not refuse"
        );
        assert_eq!(
            refusal
                .map(|code| code.code().to_string())
                .unwrap_or_default(),
            recorded(&table, "caps-defaults", "region_refusal_code")
        );
        assert!(recorded_bool(
            &table,
            "caps-defaults",
            "region_admitted_at_49_existing"
        ));
        assert!(recorded_bool(
            &table,
            "caps-defaults",
            "region_refused_at_50_existing"
        ));
        assert_eq!(recorded(&table, "caps-defaults", "order_region_rows"), "50");
        assert_eq!(recorded(&table, "caps-defaults", "order_owner_rows"), "15");
        // The order case: region and owner both full answers the region's code.
        assert!(recorded_bool(
            &table,
            "caps-defaults",
            "order_is_region_cap"
        ));
        assert!(!recorded_bool(
            &table,
            "caps-defaults",
            "order_is_owner_cap"
        ));
        assert_eq!(
            recorded(&table, "caps-defaults", "order_code"),
            BotPersistError::RegionCap.code().to_string()
        );
        assert_eq!(
            store
                .capacity(Uuid::from_u128(0x20_0000), Uuid::from_u128(0x30_0000))
                .await,
            BotPersistError::RegionCap
        );
        store.close().await;
        dir.assert_removed();

        // The owner and parcel caps at their defaults, each driven in a store of
        // its own. The region walk above gives every row its own owner and its own
        // parcel, so it cannot answer for either of these two, and neither of them
        // can answer for it.
        for cap in ["owner", "parcel"] {
            let limit = recorded_code(&table, "caps-defaults", &format!("{cap}_limit"));
            drive_cap_to_its_recorded_boundary(
                &enabled(),
                &table,
                "caps-defaults",
                "",
                cap,
                limit,
                &format!("{cap}_refusal_code"),
            )
            .await;
        }

        // `caps-configured`: the oracle ran each cap on its own, with the other
        // two left at their defaults, because with all three at 2 the region test
        // fires first and the other two boundaries could not be observed at all.
        // This does the same and drives each one's own boundary, so a configured
        // owner or parcel cap reaches `set_persistent` instead of being compared as
        // a constant against its own error code.
        assert!(recorded_bool(
            &table,
            "caps-configured",
            "configured_values_read_back"
        ));
        let default_region = recorded_code(&table, "caps-defaults", "region_limit");
        let default_owner = recorded_code(&table, "caps-defaults", "owner_limit");
        let default_parcel = recorded_code(&table, "caps-defaults", "parcel_limit");
        for cap in ["region", "owner", "parcel"] {
            let limit = recorded_code(
                &table,
                "caps-configured",
                &format!("configured_{cap}_limit"),
            );
            let mut config = enabled();
            match cap {
                "region" => config.max_per_region = limit,
                "owner" => config.max_per_owner = limit,
                "parcel" => config.max_per_parcel = limit,
                other => panic!("no cap named {other:?}"),
            }
            // The configured value lands on its own cap and leaves the other two
            // at the pin's defaults, which is what `configured_values_read_back`
            // records for the pin's own reflection read.
            assert_eq!(
                config.max_per_region,
                if cap == "region" {
                    limit
                } else {
                    default_region
                }
            );
            assert_eq!(
                config.max_per_owner,
                if cap == "owner" { limit } else { default_owner }
            );
            assert_eq!(
                config.max_per_parcel,
                if cap == "parcel" {
                    limit
                } else {
                    default_parcel
                }
            );
            drive_cap_to_its_recorded_boundary(
                &config,
                &table,
                "caps-configured",
                "configured_",
                cap,
                limit,
                &format!("configured_{cap}_refusal_code"),
            )
            .await;
        }
    }

    /// Q632's closing comparison, part three: the TTL arithmetic at 287–292 and
    /// the two columns the pin writes SQL NULL into (355–357, 360–361).
    ///
    /// The heartbeat relations in the fixture's `ttl` scenario are
    /// `TouchHeartbeat` (528–555), which Q550's calls reach and this row does
    /// not port; the four this test compares are the ones `SetPersistent`
    /// decides. The appearance relations about LLSD XML and the marker word are
    /// the pin's serialisation at 294–310, which Ferroan's caller performs; what
    /// is compared here is what the store does with the bytes it is given.
    #[tokio::test]
    async fn the_ttl_and_the_appearance_columns_match_the_persistence_oracle() {
        let table = oracle();
        let region = oracle_region_id(&table);
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-oracle-ttl");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region)
            .await
            .expect("open");
        let pool = store.pool.as_ref().expect("open");

        // A zero and a negative argument both take `DefaultTTL` (290).
        for (bot, ttl, key) in [
            (1_u128, 0_i32, "ttl_zero_falls_back_to_default"),
            (2, -5, "ttl_negative_falls_back_to_default"),
        ] {
            let mut row = write(
                Uuid::from_u128(bot),
                Uuid::from_u128(100 + bot),
                Uuid::from_u128(200 + bot),
            );
            row.ttl_seconds = ttl;
            assert_eq!(store.set_persistent(&row).await, BotPersistError::Ok);
            let expires: Option<String> =
                sqlx::query_scalar("SELECT expires_at FROM persistent_bots WHERE bot_id = ?")
                    .bind(Uuid::from_u128(bot).to_string())
                    .fetch_one(pool)
                    .await
                    .expect("the row");
            let expires = expires.expect("the default TTL gives an expiry");
            assert_round_trip(&expires);
            assert!(recorded_bool(&table, "ttl", key));
        }
        assert!(recorded_bool(&table, "ttl", "ttl_positive_used_as_given"));
        assert!(recorded_bool(&table, "ttl", "timestamp_format_round_trips"));
        // A positive argument is its own span.
        let mut given = write(
            Uuid::from_u128(3),
            Uuid::from_u128(103),
            Uuid::from_u128(203),
        );
        given.ttl_seconds = 60;
        assert_eq!(store.set_persistent(&given).await, BotPersistError::Ok);
        let spans =
            sqlx::query("SELECT created_at, expires_at FROM persistent_bots WHERE bot_id = ?")
                .bind(Uuid::from_u128(3).to_string())
                .fetch_one(pool)
                .await
                .expect("the row");
        let created: String = spans.try_get("created_at").expect("created");
        let expires: Option<String> = spans.try_get("expires_at").expect("expires");
        let from = parse_round_trip(&created).expect("created");
        let until = parse_round_trip(expires.as_deref().expect("expires")).expect("expires");
        assert_eq!((until - from).num_seconds(), 60);

        // `default_ttl_zero_with_zero_seconds_stores_null`: 291 and 360–361.
        store.close().await;
        dir.assert_removed();
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-oracle-nottl");
        let mut config = enabled();
        config.default_ttl_seconds = 0;
        let store = BotPersistenceStore::initialize(&config, dir.path(), region)
            .await
            .expect("open");
        let mut row = write(Uuid::from_u128(9), Uuid::from_u128(10), Uuid::from_u128(11));
        row.ttl_seconds = 0;
        assert_eq!(store.set_persistent(&row).await, BotPersistError::Ok);
        let expires: Option<String> =
            sqlx::query_scalar("SELECT expires_at FROM persistent_bots WHERE bot_id = ?")
                .bind(Uuid::from_u128(9).to_string())
                .fetch_one(store.pool.as_ref().expect("open"))
                .await
                .expect("the row");
        assert!(expires.is_none());
        assert!(recorded_bool(
            &table,
            "ttl",
            "default_ttl_zero_with_zero_seconds_stores_null"
        ));
        // 358–359 write `now` into both NOT NULL columns on an insert, so a
        // fresh row's two instants are the same instant; the fixture records
        // that as its own relation rather than as a date.
        let instants = sqlx::query(
            "SELECT created_at, updated_at, expires_at FROM persistent_bots WHERE bot_id = ?",
        )
        .bind(Uuid::from_u128(9).to_string())
        .fetch_one(store.pool.as_ref().expect("open"))
        .await
        .expect("the row");
        let created: String = instants.try_get("created_at").expect("created");
        let updated: String = instants.try_get("updated_at").expect("updated");
        assert_eq!(created, updated, "the insert wrote two instants");
        assert!(recorded_bool(
            &table,
            "ttl",
            "same_row_keeps_created_and_updated"
        ));
        // `null_appearance_stores_sql_null` and the two columns this row leaves
        // NULL (355–357).
        let stored = sqlx::query(
            "SELECT appearance_data, tags, custom_data FROM persistent_bots WHERE bot_id = ?",
        )
        .bind(Uuid::from_u128(9).to_string())
        .fetch_one(store.pool.as_ref().expect("open"))
        .await
        .expect("the row");
        let appearance: Option<Vec<u8>> = stored.try_get("appearance_data").expect("blob");
        assert!(appearance.is_some(), "the row's own appearance is stored");
        let tags: Option<String> = stored.try_get("tags").expect("tags");
        let custom: Option<String> = stored.try_get("custom_data").expect("custom");
        assert!(
            tags.is_none() && custom.is_none(),
            "Q638 and Q550 fill these"
        );
        store.close().await;
        dir.assert_removed();

        // A null appearance stores SQL NULL (295–296).
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-persistence-oracle-null");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region)
            .await
            .expect("open");
        let mut bare = write(
            Uuid::from_u128(21),
            Uuid::from_u128(22),
            Uuid::from_u128(23),
        );
        bare.appearance = None;
        assert_eq!(store.set_persistent(&bare).await, BotPersistError::Ok);
        let appearance: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT appearance_data FROM persistent_bots WHERE bot_id = ?")
                .bind(Uuid::from_u128(21).to_string())
                .fetch_one(store.pool.as_ref().expect("open"))
                .await
                .expect("the row");
        assert!(appearance.is_none());
        assert!(recorded_bool(
            &table,
            "appearance-data",
            "null_appearance_stores_sql_null"
        ));
        assert!(recorded_bool(
            &table,
            "appearance-data",
            "appearance_column_non_null"
        ));
        store.close().await;
        dir.assert_removed();
    }

    /// The round-trip form: twenty characters of date and time, a point, seven
    /// fractional digits and a `Z`, and it parses back to the same instant.
    fn assert_round_trip(text: &str) {
        assert_eq!(text.len(), 28, "{text:?} is not the round-trip width");
        assert!(text.ends_with('Z'), "{text:?}");
        let parsed = parse_round_trip(text).unwrap_or_else(|| panic!("{text:?} does not parse"));
        assert_eq!(round_trip(&parsed), text, "{text:?} did not survive");
    }

    // ── Q633 (P5.45b): the respawn, cleanup, position-save and admin verdicts
    // against the persistence oracle's four new scenarios. The ids are the
    // oracle's own literals (`BotId`, `OwnerId`, `ParcelId`, `ObjectId`), so a
    // queue order or a row the pin recorded is the row this port produced. ─────

    fn obot(n: u32) -> Uuid {
        Uuid::parse_str(&format!("00000632-0000-4000-8000-000000b0{n:04}")).expect("literal")
    }
    fn oowner(n: u32) -> Uuid {
        Uuid::parse_str(&format!("00000632-0000-4000-8000-000000c0{n:04}")).expect("literal")
    }
    fn oparcel(n: u32) -> Uuid {
        Uuid::parse_str(&format!("00000632-0000-4000-8000-000000d0{n:04}")).expect("literal")
    }
    fn oobject(n: u32) -> Uuid {
        Uuid::parse_str(&format!("00000632-0000-4000-8000-000000f0{n:04}")).expect("literal")
    }
    fn oscrypt(n: u32) -> Uuid {
        Uuid::parse_str(&format!("00000632-0000-4000-8000-000000e0{n:04}")).expect("literal")
    }

    /// The scene reads the Q633 methods make, fed by the test. `parcel_at`
    /// answers the one band the oracle's first parcel covers (`[0, 1000)`), with
    /// the create bit set so `check_rez_rights` passes for every owner, exactly
    /// as the oracle's `StubLandChannel` does; an X outside it answers `None`,
    /// the `parcel_not_found` refusal.
    #[derive(Default)]
    struct TestWorld {
        poses: HashMap<Uuid, PersistentBotPose>,
        parts: HashSet<Uuid>,
        banned: HashSet<Uuid>,
        owners: HashMap<Uuid, Uuid>,
        /// A parcel that replaces the create-bit default inside the band, so a
        /// test can drive a rez refusal (Q633, self-review finding 3). `None`
        /// keeps the default every other test relies on.
        parcel: Option<BotParcel>,
    }

    impl TestWorld {
        fn with_pose(mut self, bot: Uuid, pose: PersistentBotPose) -> Self {
            self.poses.insert(bot, pose);
            self
        }
        fn with_part(mut self, creator: Uuid) -> Self {
            self.parts.insert(creator);
            self
        }
        fn with_owner(mut self, bot: Uuid, owner: Uuid) -> Self {
            self.owners.insert(bot, owner);
            self
        }
        fn with_parcel(mut self, parcel: BotParcel) -> Self {
            self.parcel = Some(parcel);
            self
        }
        /// Put an owner on the region's ban list, so `owner_banned` answers true
        /// for them and `ValidateForRespawn`'s ban clause (1034–1036) refuses
        /// their records (Q633, self-review finding 3).
        fn with_banned(mut self, owner: Uuid) -> Self {
            self.banned.insert(owner);
            self
        }
    }

    impl BotPersistenceWorld for TestWorld {
        fn presence_pose(&self, bot: Uuid) -> Option<PersistentBotPose> {
            self.poses.get(&bot).cloned()
        }
        fn creator_object_exists(&self, creator: Uuid) -> bool {
            self.parts.contains(&creator)
        }
        fn parcel_at(&self, x: f32, _y: f32) -> Option<BotParcel> {
            if (0.0..1000.0).contains(&x) {
                Some(self.parcel.unwrap_or(BotParcel {
                    owner_id: Uuid::nil(),
                    group_id: Uuid::nil(),
                    flags: PARCEL_FLAG_CREATE_OBJECTS,
                }))
            } else {
                None
            }
        }
        fn agent_group_id(&self, _owner: Uuid) -> Uuid {
            Uuid::nil()
        }
        fn owner_banned(&self, owner: Uuid) -> bool {
            self.banned.contains(&owner)
        }
        fn bot_owner(&self, bot: Uuid) -> Uuid {
            self.owners.get(&bot).copied().unwrap_or_else(Uuid::nil)
        }
    }

    /// One write the oracle's `AddBot` would produce: the bot under its owner on
    /// its parcel, at the first parcel band's X, with a creator object of its own.
    fn oracle_write(bot: u32, owner: u32, parcel: u32) -> PersistentBotWrite {
        PersistentBotWrite {
            bot_id: obot(bot),
            owner_id: oowner(owner),
            creator_script: oscrypt(bot),
            creator_object: oobject(bot),
            parcel_id: oparcel(parcel),
            first_name: "Bot".to_owned(),
            last_name: "Resident".to_owned(),
            position: Vec3::new(0.5, 0.0, 0.0),
            rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
            appearance: Some(b"<osd/>".to_vec()),
            ttl_seconds: 600,
        }
    }

    /// Insert one active row directly, bypassing `set_persistent`'s capacity
    /// test, so a test can seed a file holding more active rows than the region
    /// cap allows — the invariant break at 606–613 the region reads are bounded
    /// against. `created_at` is `now - seconds_ago`, so the rows have a defined
    /// `created_at ASC` order.
    #[allow(clippy::too_many_arguments)]
    async fn seed_active(
        store: &BotPersistenceStore,
        region: Uuid,
        bot: Uuid,
        owner: Uuid,
        creator: Uuid,
        parcel: Uuid,
        seconds_ago: i64,
    ) {
        let created = round_trip(&(Utc::now() - TimeDelta::seconds(seconds_ago)));
        sqlx::query(
            "INSERT OR REPLACE INTO persistent_bots
    (bot_id, owner_id, creator_script, creator_object, region_id, parcel_id,
     bot_first_name, bot_last_name,
     position_x, position_y, position_z,
     appearance_data, tags, custom_data,
     active, created_at, updated_at, expires_at)
VALUES
    (?, ?, ?, ?, ?, ?,
     ?, ?,
     ?, ?, ?,
     NULL, NULL, NULL,
     1, ?, ?, NULL)",
        )
        .bind(bot.to_string())
        .bind(owner.to_string())
        .bind(creator.to_string())
        .bind(creator.to_string())
        .bind(region.to_string())
        .bind(parcel.to_string())
        .bind("Bot")
        .bind("Resident")
        .bind(0.5f64)
        .bind(0.0f64)
        .bind(0.0f64)
        .bind(&created)
        .bind(&created)
        .execute(&pool(store).await)
        .await
        .expect("a valid seed row");
    }

    async fn pool(store: &BotPersistenceStore) -> sqlx::SqlitePool {
        store.pool.as_ref().expect("an open store").clone()
    }

    /// Overwrite one column of one row through the store's own pool.
    async fn set_column(store: &BotPersistenceStore, bot: Uuid, column: &str, value: Option<&str>) {
        sqlx::query(&format!(
            "UPDATE persistent_bots SET {column} = ? WHERE bot_id = ?"
        ))
        .bind(value)
        .bind(bot.to_string())
        .execute(&pool(store).await)
        .await
        .expect("a valid column");
    }

    async fn set_real_column(store: &BotPersistenceStore, bot: Uuid, column: &str, value: f64) {
        sqlx::query(&format!(
            "UPDATE persistent_bots SET {column} = ? WHERE bot_id = ?"
        ))
        .bind(value)
        .bind(bot.to_string())
        .execute(&pool(store).await)
        .await
        .expect("a valid column");
    }

    async fn active_flag(store: &BotPersistenceStore, bot: Uuid) -> i64 {
        sqlx::query_scalar("SELECT active FROM persistent_bots WHERE bot_id = ?")
            .bind(bot.to_string())
            .fetch_one(&pool(store).await)
            .await
            .expect("a row")
    }

    async fn reason_of(store: &BotPersistenceStore, bot: Uuid) -> String {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT deactivation_reason FROM persistent_bots WHERE bot_id = ?",
        )
        .bind(bot.to_string())
        .fetch_one(&pool(store).await)
        .await
        .expect("a row")
        .unwrap_or_else(|| "<null>".to_owned())
    }

    async fn count_reason(store: &BotPersistenceStore, reason: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM persistent_bots WHERE deactivation_reason = ?")
            .bind(reason)
            .fetch_one(&pool(store).await)
            .await
            .expect("a count")
    }

    async fn position_of(store: &BotPersistenceStore, bot: Uuid) -> (f64, f64, f64) {
        let row = sqlx::query(
            "SELECT position_x, position_y, position_z FROM persistent_bots WHERE bot_id = ?",
        )
        .bind(bot.to_string())
        .fetch_one(&pool(store).await)
        .await
        .expect("a row");
        (
            row.try_get::<f64, _>("position_x").expect("x"),
            row.try_get::<f64, _>("position_y").expect("y"),
            row.try_get::<f64, _>("position_z").expect("z"),
        )
    }

    /// The four rotation columns the pin's save writes (743–752), read back as
    /// the f64 the REAL columns store, the way [`position_of`] reads the
    /// position. A save that bound a rotation to the wrong column would not read
    /// back as the pose's rotation.
    async fn rotation_of(store: &BotPersistenceStore, bot: Uuid) -> (f64, f64, f64, f64) {
        let row = sqlx::query(
            "SELECT rotation_x, rotation_y, rotation_z, rotation_w \
             FROM persistent_bots WHERE bot_id = ?",
        )
        .bind(bot.to_string())
        .fetch_one(&pool(store).await)
        .await
        .expect("a row");
        (
            row.try_get::<f64, _>("rotation_x").expect("x"),
            row.try_get::<f64, _>("rotation_y").expect("y"),
            row.try_get::<f64, _>("rotation_z").expect("z"),
            row.try_get::<f64, _>("rotation_w").expect("w"),
        )
    }

    /// The pinned `RunCleanup`'s verdicts: one expiry, one orphan, the standing
    /// row and the unparseable-creator row left alone.
    #[tokio::test]
    async fn the_cleanup_verdicts_match_the_persistence_oracle() {
        let table = oracle();
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-cleanup-oracle");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        for bot in 1..=4 {
            assert_eq!(
                store.set_persistent(&oracle_write(bot, 1, 1)).await,
                BotPersistError::Ok
            );
        }
        // Bot 1 expired yesterday, bot 2 tomorrow, bot 3 never, bot 4's creator
        // is not a UUID. Only bot 2's creator object exists.
        let yesterday = Utc::now() - TimeDelta::days(1);
        let tomorrow = Utc::now() + TimeDelta::days(1);
        set_column(&store, obot(1), "expires_at", Some(&round_trip(&yesterday))).await;
        set_column(&store, obot(2), "expires_at", Some(&round_trip(&tomorrow))).await;
        set_column(&store, obot(3), "expires_at", None).await;
        set_column(&store, obot(4), "creator_object", Some("not-a-uuid")).await;

        let world = TestWorld::default().with_part(oobject(2));
        let report = store.run_cleanup(&world).await;

        assert_eq!(
            report.expired as i64,
            recorded_number(&table, "cleanup-pass", "expired_rows")
        );
        assert_eq!(
            report.orphaned as i64,
            recorded_number(&table, "cleanup-pass", "orphaned_rows")
        );
        // The same two counts read off the rows, independent of the report.
        assert_eq!(count_reason(&store, "expired").await, 1);
        assert_eq!(count_reason(&store, "orphaned").await, 1);
        assert_eq!(active_flag(&store, obot(1)).await, 0);
        assert_eq!(
            reason_of(&store, obot(1)).await,
            recorded(&table, "cleanup-pass", "bot1_reason")
        );
        assert_eq!(active_flag(&store, obot(2)).await, 1);
        assert_eq!(
            reason_of(&store, obot(2)).await,
            recorded(&table, "cleanup-pass", "bot2_reason")
        );
        assert_eq!(active_flag(&store, obot(3)).await, 0);
        assert_eq!(
            reason_of(&store, obot(3)).await,
            recorded(&table, "cleanup-pass", "bot3_reason")
        );
        assert_eq!(active_flag(&store, obot(4)).await, 1);
        assert_eq!(
            reason_of(&store, obot(4)).await,
            recorded(&table, "cleanup-pass", "bot4_reason")
        );
        // The orphan sweep drops each orphaned row from the in-memory persistent
        // set (825–841, the removal at 1356–1360) and leaves a standing row in it.
        // The rows and report counts above observe the deactivation; these observe
        // the set half, so deleting the removal reddens the first and a sweep that
        // dropped every row reddens the second.
        assert!(
            !store.is_persistent(obot(3)),
            "the orphaned row left the persistent set"
        );
        assert!(
            store.is_persistent(obot(2)),
            "the standing row stayed in the persistent set"
        );
        store.close().await;
        dir.assert_removed();
    }

    /// The pinned `SaveAllPositions`: both positions written, only the dirty bot's
    /// appearance rewritten, the dirty set cleared.
    #[tokio::test]
    async fn the_position_save_matches_the_persistence_oracle() {
        let table = oracle();
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-save-oracle");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&oracle_write(1, 1, 1)).await,
            BotPersistError::Ok
        );
        assert_eq!(
            store.set_persistent(&oracle_write(2, 1, 1)).await,
            BotPersistError::Ok
        );

        let world = TestWorld::default()
            .with_pose(
                obot(1),
                PersistentBotPose {
                    position: Vec3::new(111.5, 222.25, 33.75),
                    rotation: Quat::from_xyzw(0.5, 0.25, 0.125, 0.0625),
                    appearance: Some(b"q633-first-new".to_vec()),
                },
            )
            .with_pose(
                obot(2),
                PersistentBotPose {
                    position: Vec3::new(44.5, 55.25, 66.5),
                    rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
                    appearance: Some(b"q633-second-new".to_vec()),
                },
            );
        store.mark_appearance_dirty(obot(1));
        store.save_all_positions(&world).await;

        // Both positions match what the pin wrote, read off the fixture.
        assert_position_matches(
            &table,
            "save-positions",
            "bot1_position",
            position_of(&store, obot(1)).await,
        );
        assert_position_matches(
            &table,
            "save-positions",
            "bot2_position",
            position_of(&store, obot(2)).await,
        );
        // The pin wrote bot 1's four rotation components and the fixture records
        // that verdict (`bot1_rotation_written`); the store wrote the pose's
        // rotation to the same four columns, read back here so a wrong bind or
        // column cannot stay green.
        let rotation1 = rotation_of(&store, obot(1)).await;
        let pose_rotation = Quat::from_xyzw(0.5, 0.25, 0.125, 0.0625);
        assert!(
            (rotation1.0 - f64::from(pose_rotation.x)).abs() < 1e-6
                && (rotation1.1 - f64::from(pose_rotation.y)).abs() < 1e-6
                && (rotation1.2 - f64::from(pose_rotation.z)).abs() < 1e-6
                && (rotation1.3 - f64::from(pose_rotation.w)).abs() < 1e-6,
            "the store did not write the pose's rotation to rotation_x..w: {rotation1:?}"
        );
        assert!(recorded_bool(
            &table,
            "save-positions",
            "bot1_rotation_written"
        ));
        // The dirty bot's appearance was rewritten to the pose's bytes; the clean
        // bot's still carries what its create wrote. The fixture records the same
        // two verdicts as flags, against the pin's packed form.
        let appearance1 = appearance_of(&store, obot(1)).await;
        let appearance2 = appearance_of(&store, obot(2)).await;
        assert_eq!(
            appearance1.as_deref(),
            Some(&b"q633-first-new"[..]),
            "the dirty bot's appearance was not rewritten"
        );
        assert_eq!(
            appearance2.as_deref(),
            Some(&b"<osd/>"[..]),
            "the clean bot's appearance was rewritten"
        );
        assert!(recorded_bool(
            &table,
            "save-positions",
            "bot1_carries_new_look"
        ));
        assert!(recorded_bool(
            &table,
            "save-positions",
            "bot2_did_not_write_new_look"
        ));
        // A second save leaves the cleared dirty set alone: the clean bot's
        // appearance is still the one its create wrote, and the dirty bot's is
        // still the one the first save wrote.
        store.save_all_positions(&world).await;
        assert_eq!(
            appearance_of(&store, obot(2)).await.as_deref(),
            Some(&b"<osd/>"[..]),
            "the second save rewrote the clean bot's appearance"
        );
        assert_eq!(
            appearance_of(&store, obot(1)).await.as_deref(),
            Some(&b"q633-first-new"[..]),
            "the second save did not keep the dirty bot's appearance"
        );
        store.close().await;
        dir.assert_removed();
    }

    /// `SaveAllPositions` 699–763: the single catch wraps the whole transaction,
    /// so a row whose `ExecuteNonQuery` (753) throws unwinds the foreach and the
    /// `using` (701) disposes the transaction uncommitted — nothing is saved and
    /// one error is logged. The trigger blocks the second bot's UPDATE only, and
    /// the bot ids come off the set in an arbitrary order, so whichever row the
    /// throw lands on, a save that kept iterating and committed would answer 1
    /// and leave the other bot's pose in the file; the pin's shape answers 0 and
    /// leaves both rows at their create.
    #[tokio::test]
    async fn the_position_save_rolls_back_the_whole_transaction_when_a_row_throws() {
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-save-rollback");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        for bot in 1..=2 {
            assert_eq!(
                store.set_persistent(&oracle_write(bot, 1, 1)).await,
                BotPersistError::Ok
            );
        }
        break_the_file(
            &store,
            &format!(
                "CREATE TRIGGER q633_block_one_position BEFORE UPDATE ON persistent_bots \
                 WHEN OLD.bot_id = '{}' BEGIN SELECT RAISE(ABORT, 'q633 blocked'); END",
                obot(2)
            ),
        )
        .await;
        let world = TestWorld::default()
            .with_pose(
                obot(1),
                PersistentBotPose {
                    position: Vec3::new(111.5, 222.25, 33.75),
                    rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
                    appearance: Some(b"q633-rollback-new".to_vec()),
                },
            )
            .with_pose(
                obot(2),
                PersistentBotPose {
                    position: Vec3::new(44.5, 55.25, 66.5),
                    rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
                    appearance: Some(b"q633-rollback-new2".to_vec()),
                },
            );
        store.mark_appearance_dirty(obot(1));
        let before = route_errors(POSITION_SAVE_ROUTE);
        let written = store.save_all_positions(&world).await;
        assert_eq!(written, 0, "the rolled-back save persists no row");
        assert_eq!(
            route_errors(POSITION_SAVE_ROUTE),
            before + 1,
            "the pin's single catch (760–763) leaves one readout"
        );
        // Neither row moved: the other bot's live write rolled back with the
        // transaction, and the dirty bot's appearance stayed cleared (692–697
        // runs before the try, as the pin's does), so the create's bytes remain.
        assert_eq!(
            position_of(&store, obot(1)).await,
            (0.5, 0.0, 0.0),
            "the first bot's row rolled back to its create"
        );
        assert_eq!(
            position_of(&store, obot(2)).await,
            (0.5, 0.0, 0.0),
            "the second bot's row never wrote"
        );
        assert_eq!(
            appearance_of(&store, obot(1)).await.as_deref(),
            Some(&b"<osd/>"[..]),
            "the dirty bot's appearance was not rewritten"
        );
        store.close().await;
        dir.assert_removed();
    }

    /// `RunCleanup` 825–852: the per-orphan UPDATEs (833) run inside the single
    /// try (787), so a throw unwinds the loop — the failed orphan's removal from
    /// the set (836–840) is skipped, later orphans are never attempted, and the
    /// catch (849–852) logs once. The rows the autocommit already wrote stay
    /// written: the pin runs without a transaction. The trigger blocks the first
    /// orphan in the sweep's scan order only, so the loop aborts before the
    /// second is reached.
    #[tokio::test]
    async fn the_orphan_sweep_stops_at_the_row_that_throws() {
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-cleanup-abort");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        for bot in 1..=2 {
            assert_eq!(
                store.set_persistent(&oracle_write(bot, 1, 1)).await,
                BotPersistError::Ok
            );
        }
        // The sweep's SELECT (804–806) carries no ORDER BY, as the pin's does
        // not; on a fresh file the scan answers the insertion order. The test
        // pins that assumption with the sweep's own query instead of relying on
        // it silently.
        let scan: Vec<String> = sqlx::query_scalar(
            "SELECT bot_id FROM persistent_bots WHERE region_id = ? AND active = 1 LIMIT 51",
        )
        .bind(region().to_string())
        .fetch_all(&pool(&store).await)
        .await
        .expect("a scan");
        assert_eq!(
            scan,
            vec![obot(1).to_string(), obot(2).to_string()],
            "the sweep scans the insertion order on a fresh file"
        );
        break_the_file(
            &store,
            &format!(
                "CREATE TRIGGER q633_block_one_orphan BEFORE UPDATE ON persistent_bots \
                 WHEN OLD.bot_id = '{}' BEGIN SELECT RAISE(ABORT, 'q633 blocked'); END",
                obot(1)
            ),
        )
        .await;
        // Neither creator object exists, so both rows are orphans; neither
        // expires (the write's 600 s TTL is still ahead), so the expiry step
        // matches nothing and the sweep is the only writer.
        let world = TestWorld::default();
        let before = route_errors(CLEANUP_ROUTE);
        let report = store.run_cleanup(&world).await;
        assert_eq!(report.orphaned, 0, "the sweep stopped at the first orphan");
        assert_eq!(report.expired, 0, "no row expired");
        assert_eq!(
            route_errors(CLEANUP_ROUTE),
            before + 1,
            "the pin's single catch (849–852) leaves one readout"
        );
        assert_eq!(
            active_flag(&store, obot(1)).await,
            1,
            "the throwing orphan was not deactivated"
        );
        assert_eq!(
            active_flag(&store, obot(2)).await,
            1,
            "the later orphan was never attempted"
        );
        assert!(
            store.is_persistent(obot(1)),
            "836–840 sits after 833, which the throw skipped"
        );
        assert!(
            store.is_persistent(obot(2)),
            "the sweep stopped before the second orphan"
        );
        store.close().await;
        dir.assert_removed();
    }

    /// The position the pin recorded, three comma-separated components, against
    /// the three the store wrote.
    fn assert_position_matches(table: &Fixture, scenario: &str, key: &str, got: (f64, f64, f64)) {
        let recorded = recorded(table, scenario, key);
        let parts: Vec<&str> = recorded.split(',').collect();
        assert_eq!(parts.len(), 3, "{scenario} {key} is {recorded:?}");
        for (index, name) in ["x", "y", "z"].iter().enumerate() {
            let want: f64 = parts[index]
                .parse()
                .unwrap_or_else(|error| panic!("{scenario} {key} {name}: {error}"));
            let got_component = match index {
                0 => got.0,
                1 => got.1,
                _ => got.2,
            };
            assert!(
                (got_component - want).abs() < 1e-3,
                "{scenario} {key} {name}: store wrote {got_component}, pin recorded {want}"
            );
        }
    }

    async fn appearance_of(store: &BotPersistenceStore, bot: Uuid) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT appearance_data FROM persistent_bots WHERE bot_id = ?")
            .bind(bot.to_string())
            .fetch_one(&pool(store).await)
            .await
            .expect("a row")
    }

    /// The pinned admin controls: the list order, the owner clear and the clear
    /// all, each with the reason its UPDATE writes.
    #[tokio::test]
    async fn the_admin_controls_match_the_persistence_oracle() {
        let table = oracle();
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-admin-oracle");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&oracle_write(1, 1, 1)).await,
            BotPersistError::Ok
        );
        assert_eq!(
            store.set_persistent(&oracle_write(2, 2, 1)).await,
            BotPersistError::Ok
        );
        // Bot 2 carries the earlier created_at, matching the oracle's list-clear
        // seeding, so the port's `created_at ASC` order answers bot 2 first and is
        // distinguishable from a bot_id order.
        set_column(
            &store,
            obot(1),
            "created_at",
            Some("2026-01-02T00:00:00.0000000Z"),
        )
        .await;
        set_column(
            &store,
            obot(2),
            "created_at",
            Some("2026-01-01T00:00:00.0000000Z"),
        )
        .await;

        let listed = store.list_active_bots().await;
        assert_eq!(
            listed.len(),
            recorded_number(&table, "list-clear", "listed") as usize
        );
        // The order is the pin's recorded `created_at ASC` order, read from the
        // fixture and not assumed from this test's own seeding: bot 2 carries the
        // earlier created_at, so a port that ordered by bot_id answers obot(1)
        // first and fails the first of these three.
        assert_eq!(
            listed[0].bot_id,
            Uuid::parse_str(&recorded(&table, "list-clear", "first_listed"))
                .expect("the pin recorded a uuid")
        );
        assert_eq!(
            listed[1].bot_id,
            Uuid::parse_str(&recorded(&table, "list-clear", "second_listed"))
                .expect("the pin recorded a uuid")
        );
        assert_eq!(
            listed[0].owner_id,
            Uuid::parse_str(&recorded(&table, "list-clear", "first_listed_owner"))
                .expect("the pin recorded a uuid")
        );

        let world = TestWorld::default()
            .with_owner(obot(1), oowner(1))
            .with_owner(obot(2), oowner(2));
        let owner_cleared = store.clear_owner_persistent_bots(oowner(1), &world).await;
        assert_eq!(
            owner_cleared as i64,
            recorded_number(&table, "list-clear", "owner_cleared")
        );
        assert_eq!(active_flag(&store, obot(1)).await, 0);
        assert_eq!(
            reason_of(&store, obot(1)).await,
            recorded(&table, "list-clear", "bot1_reason_after_owner_clear")
        );
        assert_eq!(active_flag(&store, obot(2)).await, 1);
        // The set rebuild (1262–1273) drops the cleared owner's bot and keeps the
        // other owner's. The rows above observe the deactivation; these observe the
        // set half the count does not, so a rebuild that dropped nothing or the
        // wrong ids reddens the first and one that dropped every id reddens the
        // second.
        assert!(
            !store.is_persistent(obot(1)),
            "the owner-clear dropped its bot from the persistent set"
        );
        assert!(
            store.is_persistent(obot(2)),
            "the owner-clear kept the other owner's bot in the set"
        );

        let all_cleared = store.clear_all_persistent_bots().await;
        assert_eq!(
            all_cleared as i64,
            recorded_number(&table, "list-clear", "all_cleared")
        );
        assert_eq!(active_flag(&store, obot(2)).await, 0);
        assert_eq!(
            reason_of(&store, obot(2)).await,
            recorded(&table, "list-clear", "bot2_reason_after_all_clear")
        );
        // The clear-all empties the persistent set (1228–1229), the half the
        // cleared count does not observe.
        assert_eq!(
            store.persistent_count(),
            0,
            "the clear-all emptied the persistent set"
        );
        store.close().await;
        dir.assert_removed();
    }

    /// The pinned `LoadPersistentBots`: the queue in `created_at ASC` order and
    /// the stagger interval, and the parcel-less refusal.
    #[tokio::test]
    async fn the_respawn_plan_matches_the_persistence_oracle() {
        let table = oracle();
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-respawn-oracle");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        for bot in 1..=3 {
            assert_eq!(
                store.set_persistent(&oracle_write(bot, 1, 1)).await,
                BotPersistError::Ok
            );
        }
        set_column(
            &store,
            obot(1),
            "created_at",
            Some("2026-02-01T00:00:00.0000000Z"),
        )
        .await;
        set_column(
            &store,
            obot(2),
            "created_at",
            Some("2026-02-02T00:00:00.0000000Z"),
        )
        .await;
        set_column(
            &store,
            obot(3),
            "created_at",
            Some("2026-02-03T00:00:00.0000000Z"),
        )
        .await;

        // Every creator object exists, so the cleanup the load runs first (914)
        // orphans nothing and the validation is what decides the queue.
        let world = TestWorld::default()
            .with_part(oobject(1))
            .with_part(oobject(2))
            .with_part(oobject(3));
        let plan = store.load_persistent_bots(&world).await;
        assert_eq!(
            plan.queue.len(),
            recorded_number(&table, "respawn-pass", "queued") as usize
        );
        let order: Vec<String> = plan
            .queue
            .iter()
            .map(|record| record.bot_id.to_string())
            .collect();
        assert_eq!(
            order.join(","),
            recorded(&table, "respawn-pass", "queue_order")
        );
        // The stagger and the loaded bot's active flag are read off the fixture,
        // not hardcoded from the port's own `1000 / max(1, RespawnRate)` formula,
        // so a divergent interval or a different pinned `RespawnRate` fails here.
        let interval = plan.interval_ms.expect("a timer was started");
        let recorded_interval = recorded_number(&table, "respawn-pass", "interval_ms") as f64;
        assert!(
            (interval - recorded_interval).abs() < 1e-6,
            "the interval is {interval}, the pin recorded {recorded_interval}"
        );
        assert_eq!(
            active_flag(&store, obot(1)).await,
            recorded_number(&table, "respawn-pass", "bot1_active_after_load"),
            "the loaded bot's active flag"
        );
        // The dequeue answers the same order and drains. `respawn_pending` is the
        // `m_respawnQueue.Count == 0` test (1050) the frame loop reads to know the
        // stagger is done: true while the queue holds records, false once empty.
        assert!(
            store.respawn_pending(),
            "the queue holds the three loaded bots"
        );
        assert_eq!(store.respawn_next().expect("first").bot_id, obot(1));
        assert!(store.respawn_pending(), "two records remain");
        assert_eq!(store.respawn_next().expect("second").bot_id, obot(2));
        assert_eq!(store.respawn_next().expect("third").bot_id, obot(3));
        assert!(!store.respawn_pending(), "the last record left the queue");
        assert!(store.respawn_next().is_none());
        store.close().await;
        dir.assert_removed();
    }

    /// The parcel-less refusal: a bot under no parcel is deactivated
    /// `parcel_not_found` and the queue stays empty, so no timer starts.
    #[tokio::test]
    async fn the_parcel_less_refusal_matches_the_persistence_oracle() {
        let table = oracle();
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-respawn-bad-oracle");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&oracle_write(4, 1, 1)).await,
            BotPersistError::Ok
        );
        set_real_column(&store, obot(4), "position_x", -5000.0).await;

        let world = TestWorld::default().with_part(oobject(4));
        let plan = store.load_persistent_bots(&world).await;
        // The three empty-queue answers are read off the fixture, not the port's
        // own state: the pin recorded the empty `bad_queue_order`, `<none>` for
        // `bad_interval_ms` (1000–1005 starts no timer) and `0` for
        // `bad_bot4_active`, so a queued record, a numeric interval or an active
        // flag in the recording reddens the comparison here.
        let order: Vec<String> = plan
            .queue
            .iter()
            .map(|record| record.bot_id.to_string())
            .collect();
        assert_eq!(
            order.join(","),
            recorded(&table, "respawn-pass", "bad_queue_order"),
            "the pin recorded the empty queue"
        );
        let interval = plan
            .interval_ms
            .map(|ms| ms.to_string())
            .unwrap_or_else(|| "<none>".to_owned());
        assert_eq!(
            interval,
            recorded(&table, "respawn-pass", "bad_interval_ms"),
            "the pin recorded no timer for the empty queue"
        );
        assert_eq!(
            active_flag(&store, obot(4)).await,
            recorded_number(&table, "respawn-pass", "bad_bot4_active"),
            "the refused bot's active flag"
        );
        assert_eq!(
            reason_of(&store, obot(4)).await,
            recorded(&table, "respawn-pass", "bad_bot4_reason")
        );
        store.close().await;
        dir.assert_removed();
    }

    /// `check_rez_rights` (571–592) directly: the three clauses in the pin's
    /// order, the two parcel-flag constants and the refusal. The oracle records
    /// no `CheckRezRights` verdict — it is a private method the doubles reach
    /// only through `ValidateForRespawn` — so the clauses are checked against the
    /// cited C# lines the port transcribes, and `permission_denied` is exercised
    /// end to end by the refusal test below.
    #[test]
    fn the_rez_rights_clauses_match_the_pin() {
        let owner = obot(1);
        let stranger = obot(2);
        let group = oparcel(9);
        // 576–577: the parcel's owner may always rez, whatever the flags.
        assert!(check_rez_rights(
            owner,
            &BotParcel {
                owner_id: owner,
                group_id: Uuid::nil(),
                flags: 0
            },
            Uuid::nil()
        ));
        // 587–588: anyone on a parcel carrying the create bit.
        assert!(check_rez_rights(
            owner,
            &BotParcel {
                owner_id: Uuid::nil(),
                group_id: Uuid::nil(),
                flags: PARCEL_FLAG_CREATE_OBJECTS
            },
            Uuid::nil()
        ));
        // 580–585: a group member whose group carries the group rez bit.
        assert!(check_rez_rights(
            owner,
            &BotParcel {
                owner_id: Uuid::nil(),
                group_id: group,
                flags: PARCEL_FLAG_CREATE_GROUP_OBJECTS
            },
            group
        ));
        // The group bit alone does not rez a non-member: the group clause needs
        // the agent's own group to match, and with no create bit there is no
        // third clause to fall through to.
        assert!(!check_rez_rights(
            owner,
            &BotParcel {
                owner_id: Uuid::nil(),
                group_id: group,
                flags: PARCEL_FLAG_CREATE_GROUP_OBJECTS
            },
            Uuid::nil()
        ));
        // The refusal: not the owner, in no group, no create bit.
        assert!(!check_rez_rights(
            owner,
            &BotParcel {
                owner_id: stranger,
                group_id: Uuid::nil(),
                flags: 0
            },
            Uuid::nil()
        ));
    }

    /// The `permission_denied` refusal end to end (1031–1032): a record under a
    /// parcel that grants no rez rights is deactivated `permission_denied` and
    /// never queued. The default `TestWorld` parcel always grants the create bit,
    /// so this is the world that denies it.
    #[tokio::test]
    async fn the_rez_refusal_deactivates_the_record() {
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-rez-denied");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&oracle_write(5, 1, 1)).await,
            BotPersistError::Ok
        );
        // A parcel owned by no one, in no group, with neither rez bit.
        let world = TestWorld::default()
            .with_part(oobject(5))
            .with_parcel(BotParcel {
                owner_id: Uuid::nil(),
                group_id: Uuid::nil(),
                flags: 0,
            });
        let plan = store.load_persistent_bots(&world).await;
        assert!(plan.queue.is_empty());
        assert_eq!(active_flag(&store, obot(5)).await, 0);
        assert_eq!(reason_of(&store, obot(5)).await, "permission_denied");
        store.close().await;
        dir.assert_removed();
    }

    /// The region-cap refusal in `ValidateForRespawn` (1038–1043), at the load:
    /// the clause reads the in-memory persistent set `SetPersistent` filled, so a
    /// reload of a store already at its cap refuses the record `cap_exceeded`
    /// rather than queueing it. `the_region_cap_refuses_at_the_cap_and_admits_below_it`
    /// tests the same clause at the write; this is its load-side half.
    #[tokio::test]
    async fn the_region_cap_refuses_a_reload_when_the_set_is_full() {
        let mut config = enabled();
        config.max_per_region = 1;
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-respawn-cap");
        let store = BotPersistenceStore::initialize(&config, dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&oracle_write(1, 1, 1)).await,
            BotPersistError::Ok
        );
        // The set now holds the one record the cap allows, so the reload's
        // validation sees `count >= cap` and refuses it.
        let world = TestWorld::default().with_part(oobject(1));
        let plan = store.load_persistent_bots(&world).await;
        assert!(plan.queue.is_empty());
        assert_eq!(active_flag(&store, obot(1)).await, 0);
        assert_eq!(reason_of(&store, obot(1)).await, "cap_exceeded");
        store.close().await;
        dir.assert_removed();
    }

    /// The `owner_banned` refusal end to end (1034–1036): a record whose owner is
    /// on the region's ban list is deactivated `owner_banned` and never queued.
    /// This is the fourth `ValidateForRespawn` refusal and the only one no test
    /// reached — `TestWorld` carries a `banned` set but had no builder to fill it.
    /// The default world's parcel grants the create bit, so the parcel and rez
    /// clauses pass and the ban is what refuses the record; the reason literal is
    /// the pin's, read back through the store the way `permission_denied` and
    /// `cap_exceeded` are.
    #[tokio::test]
    async fn the_ban_refusal_deactivates_the_record() {
        let dir = ferroan_testkit::TempDir::new("ferroan-bot-owner-banned");
        let store = BotPersistenceStore::initialize(&enabled(), dir.path(), region())
            .await
            .expect("open");
        assert_eq!(
            store.set_persistent(&oracle_write(5, 1, 1)).await,
            BotPersistError::Ok
        );
        // The owner is banned; the parcel exists and grants the create bit, so the
        // ban clause (1034–1036) is the refusal that fires.
        let world = TestWorld::default()
            .with_part(oobject(5))
            .with_banned(oowner(1));
        let plan = store.load_persistent_bots(&world).await;
        assert!(plan.queue.is_empty());
        assert_eq!(active_flag(&store, obot(5)).await, 0);
        assert_eq!(reason_of(&store, obot(5)).await, "owner_banned");
        store.close().await;
        dir.assert_removed();
    }

    /// The stagger interval honours the configured `RespawnRate` and the pin's
    /// `max(1, …)` clamp (1011). `the_respawn_plan_matches_the_persistence_oracle`
    /// anchors the default rate of 2 against the fixture's recorded 500 ms, but a
    /// port that ignored the config key or hardcoded 500 would still answer 500
    /// there, and the clamp for a 0 or negative rate — which docs/found/Q633.md
    /// records as giving 1000 ms, as the pin's `Math.Max(1, …)` does — is driven by
    /// no test. Each case sets the rate the store is initialised with and asserts
    /// the interval the load answers; the expected value is the pin's
    /// `1000.0 / Math.Max(1, m_respawnRate)` (1011) evaluated by hand — 1000/4 is
    /// 250, and a rate of 1, 0 or -5 clamps to 1 and so 1000 — not the port's own
    /// formula, so a hardcoded, ignored or unclamped rate fails here.
    #[tokio::test]
    async fn the_stagger_interval_honours_the_configured_rate_and_clamp() {
        // (respawn_rate, expected interval_ms): the pin's 1011 formula by hand.
        let cases = [(4, 250.0_f64), (1, 1000.0), (0, 1000.0), (-5, 1000.0)];
        for (index, (rate, expected)) in cases.iter().copied().enumerate() {
            let mut config = enabled();
            config.respawn_rate = rate;
            let dir = ferroan_testkit::TempDir::new(&format!("ferroan-bot-respawn-rate-{index}"));
            let store = BotPersistenceStore::initialize(&config, dir.path(), region())
                .await
                .expect("open");
            // One valid record, so the load queues it (to_spawn == 1) and starts
            // the timer at the configured rate rather than answering `None`.
            assert_eq!(
                store.set_persistent(&oracle_write(1, 1, 1)).await,
                BotPersistError::Ok
            );
            let world = TestWorld::default().with_part(oobject(1));
            let plan = store.load_persistent_bots(&world).await;
            assert_eq!(plan.queue.len(), 1, "rate {rate} queued one record");
            let interval = plan.interval_ms.expect("a timer was started");
            assert!(
                (interval - expected).abs() < 1e-6,
                "rate {rate}: the interval is {interval}, the pin's 1011 formula gives {expected}"
            );
            store.close().await;
            dir.assert_removed();
        }
    }
}

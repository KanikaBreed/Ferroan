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
//   Source/OpenSim.Data/IProfilesData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLUserProfilesData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs
//   Source/OpenSim.Data.PGSQL/Resources/UserProfiles.migrations
//   Source/OpenSim.Data/DBGuids.cs
//   Source/OpenSim.Framework/UserProfiles.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IProfilesData` on the PostgreSQL plugin: the eighteen operations of
//! `IProfilesData.cs` 37-54 against `PGSQLUserProfilesData.cs` (1-1059) at the
//! pin, dispatched from [`super::store::ProfilesStore`] when the pool is a
//! PostgreSQL one. [`super::store`] carries the SQLite half and the parts every
//! backend shares — the bounds, the fill-ending rule and the clock.
//!
//! The five behaviours the row names are here, each measured at the pin through
//! `tools/profiles-oracle` and recorded in
//! [docs/found/Q34c.md](../../../../docs/found/Q34c.md):
//!
//! * **The preference insert never runs** (903-910). `GetUserPreferences`' miss
//!   branch builds its `put` command from `query` while `query` still holds the
//!   SELECT, then reassigns the local `query` to the INSERT and executes `put`.
//!   `CommandText` was captured at construction, so the statement that runs is
//!   the SELECT again — and it runs while the outer reader is still open on the
//!   same connection, which is what [`PREFERENCE_MISS_FAILURE`] records. The
//!   method answers true either way and no `usersettings` row is ever created by
//!   a read.
//! * **The app-data insert is appended to the select** (993-999), and on this
//!   backend it is unreachable: `GetUserAppData` binds `:Id` from
//!   `props.UserId`, a `string`, and `PGSQLManager.DbtypeFromType` types a
//!   string parameter as `NpgsqlDbType.Varchar`, so the SELECT's
//!   `"UserId" = :Id` compares a `uuid` column with a `varchar` parameter and
//!   PostgreSQL refuses it at analysis time. Both app-data operations answer
//!   false with [`APP_DATA_UUID_PARAMETER_FAILURE`] and write nothing.
//! * **`GetPickInfo` drops the description fallback** (372-385): the local
//!   `description` takes `"No description given."` when the column is empty and
//!   is never read, and 385 assigns `pick.Desc` from the cell. **It also never
//!   reads `gatekeeper`** (347-402), so the model's field keeps its initializer
//!   on this backend where the MySQL plugin's 384 reads it.
//! * **The stored email is lower-cased** (944) in [`update_user_preferences`]
//!   only; the read at 899 answers the stored text as it stands and nothing else
//!   on this backend writes the column.
//! * **`pickuuid` is an OSD UUID** (330): `userpicks.pickuuid` is a `uuid`
//!   column, so `GetAvatarPicks` parses it through `DBGuid.FromDB` and adds
//!   `OSD.FromUUID`, where the MySQL plugin's `varchar(36)` column lists the
//!   stored text raw.
//!
//! What else differs from the SQLite plugin, all of it measured:
//!
//! * **The three upserts carry no `WHERE` on their UPDATE** (135-150, 409-422
//!   and 546-552). PostgreSQL runs a data-modifying CTE to completion, so
//!   `UpdateClassifiedRecord`, `UpdatePicksRecord` and `UpdateAvatarNotes`
//!   update **every** row of their table before the `WHERE NOT EXISTS` decides
//!   whether the INSERT runs: over an empty table that is an insert, over one
//!   row it re-keys that row, and over two or more the shared key trips the
//!   table's own constraint and the method answers false with nothing written.
//!   Both shapes are measured in
//!   [docs/found/Q34c.md](../../../../docs/found/Q34c.md), and the defect has a
//!   row of its own: [TB340](../../../../docs/TRANQUILLITY_BUGS.md) names the
//!   three writes and their three `WHERE`-less upsert UPDATEs, as the crate
//!   README does.
//! * **`toppick` and `enabled` are real booleans.** The migration declares them
//!   `boolean` (36 and 46) and the plugin binds C# `bool`s (433, 443), so this
//!   backend has none of SQLite's TB311: a stored pick answers the flag it was
//!   written with, and `GetPickInfo`'s `Convert.ToBoolean` at 382-383 reads a
//!   `bool` rather than parsing text.
//! * **`gatekeeper` exists and is never written** (409-422): the UPDATE names
//!   thirteen columns and the INSERT's list omits the fourteenth, so a pick the
//!   plugin writes has a NULL `gatekeeper` and `GetPickInfo` never reads it.
//! * **`classifiedflags` goes through `Convert.ToInt16`** (270), not the
//!   `Convert.ToUInt32` the SQLite plugin's 269 uses, so a value past 32767
//!   overflows and stops the fill; `priceforlisting` is the same conversion at
//!   272. A negative is **not** a refusal, which an earlier version of this note
//!   claimed: it is a valid `short`, 270's `(byte)` cast takes its low byte, and
//!   the fill runs on with 255 in `Flags`. `profiles_pgsql_cross_read`'s
//!   conversion phase measures both halves at the pin.
//! * **`category` is a `varchar(20)` read through `Convert.ToInt32`** (271), so
//!   the pin's own default ad — whose `Category` is the integer 0 bound as the
//!   text `"0"` — reads back, and a word does not.
//! * **`userpicks.snapshotuuid` is a `varchar(36)`** (40) while
//!   `UserProfilePick.SnapshotId` is a `UUID`, so the plugin binds a `uuid`
//!   parameter into a text column and PostgreSQL's assignment cast stores the
//!   canonical spelling; [`update_picks_record`] binds the same text.
//! * **`GetAvatarNotes`' miss leaves the caller's value** (513-517), as on
//!   SQLite and unlike the MySQL plugin's 521-524, and its read is
//!   `CommandBehavior.SingleRow` (511).
//! * **The app-data and preference reads are `SingleRow` or plain** (892, 983),
//!   and `GetUserImageAssets`' three queries each are (809, 828, 849), so a
//!   creator with two ads still answers one snapshot.
//! * **`GetAvatarProperties`' whole body sits inside one `try`** (592-704) whose
//!   catch writes `result` and answers false, where the SQLite plugin's 551-659
//!   leaves its field reads uncaught; its miss branch closes and reopens the
//!   connection (669-670) before the INSERT, so that INSERT writes.
//!
//! The failure answers follow the store's one rule, which
//! [`super::store::ends_the_fill`] carries: a value the pin's cast or
//! conversion would have refused ends the fill or the loop and the caller's
//! value stands, a write the pin answers `false` over answers `false` here, and
//! a database failure this store reports rather than hides — the pin's `result`
//! messages are the driver's and the server's own text where they are not one of
//! the two constants above. Reporting the failure instead of the pin's swallowed
//! `false` is the shape [D172](../../../../docs/DECISIONS.md) records, and the
//! chain it names is the one this store joins: TB20 for the asset stores, D164
//! for the PostgreSQL inventory store and D172 for the MySQL inventory store. The
//! two constants are not a divergence from the pin but a reproduction of it, and
//! what their doc comments carry is their scope — one string at Npgsql 10.0.4
//! over PostgreSQL 16, and a different text under either.
//!
//! The bounds are the store's. The row bound and the running byte bound stay on
//! the two list reads and the image-asset collection; the per-row oversize flag
//! is dropped there, because every column those three read is `uuid` or
//! `varchar` and no single row approaches `profiles.row-bytes`. The single-row
//! byte bound stays on the four reads that decode a `text` column —
//! `usernotes.notes`, `userpicks.description`, `classifieds.description` and the
//! five `userprofile` text columns — because PostgreSQL's `text` is unbounded
//! where its `varchar(n)` is not, so the flag is live here where the MySQL
//! plugin's declared widths made it dead.
//!
//! On those four the bound reaches the statement and not only the answer. Each
//! names its charged column under a `CASE WHEN` that answers NULL while the
//! row's own measured total is past the limit, beside the `__oversize` flag
//! [`single_row_bound`] reads: the flag is computed server-side, but the driver
//! has buffered the whole `DataRow` by the time it is checked, so without the
//! projection a row carrying a gigabyte in `classifieds.description` puts that
//! gigabyte on the wire before `profiles.row-bytes` fires. With it an over-bound
//! row transfers no charged text at all. [`row_projection`] carries the reason,
//! the `NOT NULL` evidence that makes the NULL unambiguous, and the five other
//! stores in this crate that wrap their measured cells the same way.
//! `docs/LIMITS.md` carries the split.

use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::postgres::{PgPool, PgRow};
use uuid::Uuid;

use super::convert::{Cast, Cell, dotnet_bool_try_parse, dotnet_uuid_try_parse};
use super::model::{
    ClassifiedRecord, PickRecord, UserAppData, UserClassifiedAdd, UserPreferences,
    UserProfileNotes, UserProfilePick, UserProfileProperties,
};
use super::store::{
    CLASSIFIEDS, ListGuard, MAX_LIST_ROWS, MAX_ROW_TEXT_BYTES, StoreError, USERNOTES, USERPICKS,
    USERPROFILE, USERSETTINGS, ends_the_fill, epoch_seconds,
};

/// `GetUserPreferences` answers this on a miss, and writes it into `result`.
///
/// The miss branch at 903-910 builds its `put` command from `query` while
/// `query` still holds the SELECT at 877-879, then reassigns the local `query`
/// to the INSERT at 906-907 and calls `put.ExecuteNonQuery()`. `CommandText` was
/// captured at construction, so the statement that runs is the SELECT again, on
/// a connection whose reader from 892 is still open; Npgsql refuses it, the
/// catch at 916-920 copies its message into `result`, and the method answers
/// true at 922. No `usersettings` row is ever created by a read, which is what
/// makes `UpdateUserPreferences`' UPDATE the only way the table is ever filled.
///
/// The text is measured, not recalled. The pinned plugin through the oracle
/// records `result` as exactly this string, and the empty `usersettings` table
/// beside it says the row was never written. It carries the pin's own SELECT
/// text — the concatenation of 877-879, which Npgsql's `CommandText` holds
/// verbatim — so the string is the driver's and the statement's together: it is
/// one string at Npgsql 10.0.4 over this statement, and a different message text
/// or a different command would give a different one. `docs/found/Q34c.md`
/// records the whole measured text and the divergence.
pub(super) const PREFERENCE_MISS_FAILURE: &str = "A command is already in progress: \
     SELECT imviaemail::VARCHAR,visible::VARCHAR,email FROM usersettings WHERE \
     useruuid = :Id";

/// `GetUserAppData` and `SetUserAppData` answer this on PostgreSQL, and the read
/// writes it into `result`.
///
/// `UserAppData.UserId` is a `string` (`UserProfiles.cs` 116-122) and
/// `PGSQLManager.DbtypeFromType` types a string parameter as
/// `NpgsqlDbType.Varchar` (251-284), so the read's `"UserId" = :Id` at 970 and
/// the write's `WHERE "UserId" = :UserId` at 1031 both compare the `uuid`
/// column the migration creates (version 2, converted at version 4's 134-135)
/// with a `varchar` parameter. PostgreSQL has no `uuid = varchar` and no
/// `uuid = text` operator and no implicit cast between them, so it refuses both
/// statements at analysis time; the catch at 1013-1018 copies the server's
/// message into `result` and answers false, and the catch at 1050-1054 answers
/// false for the write.
///
/// Two consequences the row's other app-data clauses ride on. The miss branch's
/// INSERT is appended to the SELECT text at 993-999 and never reaches the
/// server, and `SetUserAppData`'s `DataVal` bound from `DataKey` at 1044 — the
/// SQLite plugin's TB316 and the MySQL plugin's TB325 — is unreachable here too.
///
/// The pin's own `result` is `e.Message` at 1016, and what Npgsql 10.0.4 hands
/// back for a `PostgresException` is the SQLSTATE, the server's message and the
/// server's `POSITION` field joined by blank lines. `POSITION: 39` is the `=` of
/// `WHERE "UserId" =` in the SELECT text at 969-971, counted from one, so the
/// string moves with the statement text and with the server's wording. It is
/// measured, not recalled: the pinned plugin through the oracle records exactly
/// this string and an empty `userdata` table beside it. `docs/found/Q34c.md`
/// records the whole measured text and the divergence.
pub(super) const APP_DATA_UUID_PARAMETER_FAILURE: &str = "42883: operator does not exist: \
     uuid = character varying\n\nPOSITION: 39";

// ---------------------------------------------------------------- reads

/// `GetClassifiedRecords` (89-129): `classifieduuid` and `name` in scan order,
/// every row added. The per-row `try` at 110-118 wraps both reads and cannot
/// reach its catch on a schema-shaped row — `classifieduuid` is a `uuid` column,
/// so `DBGuid.FromDB` takes the `Guid` arm of `DBGuids.cs` 44-56, and `name` is
/// a `NOT NULL varchar` that `Convert.ToString` renders as itself — so the row
/// is always added whole. A database failure propagates, as
/// [`super::store::get_classified_records`] reports it.
pub(super) async fn get_classified_records(
    pool: &PgPool,
    creator_id: Uuid,
) -> Result<Vec<ClassifiedRecord>, StoreError> {
    let sql = format!(
        "SELECT classifieduuid, name FROM {CLASSIFIEDS} WHERE creatoruuid = $1 LIMIT {}",
        MAX_LIST_ROWS + 1
    );
    let mut guard = ListGuard::<ClassifiedRecord>::new();
    let mut stream = sqlx::query(&sql).bind(creator_id).fetch(pool);
    while let Some(row) = stream.try_next().await? {
        guard.row()?;
        let classified_uuid = uuid_column(&row, "classifieduuid")?;
        let name = text(&row, "name")?.unwrap_or_default();
        let bytes = classified_uuid.to_string().len() + name.len();
        guard.keep(
            bytes,
            ClassifiedRecord {
                classified_uuid,
                name,
            },
        )?;
    }
    Ok(guard.into_items())
}

/// `GetAvatarPicks` (305-345): `pickuuid` and `name`. The row's fifth named
/// behaviour: `pickuuid` is a `uuid` column, so 330 parses it through
/// `DBGuid.FromDB` and adds `OSD.FromUUID`, and the text listed here is the
/// canonical spelling the Guid renders — where the MySQL plugin's `varchar(36)`
/// column lists the stored text raw (336). The outer `catch` at 339-342 answers
/// the rows already read, and both columns are `NOT NULL`, so on a
/// schema-shaped row the branch is fidelity to the pin's.
pub(super) async fn get_avatar_picks(
    pool: &PgPool,
    avatar_id: Uuid,
) -> Result<Vec<PickRecord>, StoreError> {
    let sql = format!(
        "SELECT pickuuid, name FROM {USERPICKS} WHERE creatoruuid = $1 LIMIT {}",
        MAX_LIST_ROWS + 1
    );
    let mut guard = ListGuard::<PickRecord>::new();
    let mut stream = sqlx::query(&sql).bind(avatar_id).fetch(pool);
    while let Some(row) = stream.try_next().await? {
        guard.row()?;
        let (pick_uuid, name) = match pick_strings(&row) {
            Ok(values) => values,
            Err(error) if ends_the_fill(&error) => break,
            Err(error) => return Err(error),
        };
        let bytes = pick_uuid.len() + name.len();
        guard.keep(bytes, PickRecord { pick_uuid, name })?;
    }
    Ok(guard.into_items())
}

/// `GetPickInfo` (347-402): one row, filled field by field in the pin's order
/// 372-389. The row's third named behaviour is here twice: the description
/// fallback at 374-375 is computed into a local the method never reads, and 385
/// assigns `Desc` from the cell, so an empty description stays empty; and
/// `gatekeeper` is never read, so the model's field keeps its initializer.
/// `snapshotuuid` is the one `varchar(36)` column in the fill, so 380's
/// `DBGuid.FromDB` takes the string arm and `UUID.TryParse` leaves the zero
/// UUID on text that is not one. With no row the pin returns the instance it
/// built, carrying the field initialisers and nothing read.
pub(super) async fn get_pick_info(
    pool: &PgPool,
    avatar_id: Uuid,
    pick_id: Uuid,
) -> Result<UserProfilePick, StoreError> {
    let sql = pick_info_sql();
    let Some(row) = sqlx::query(&sql)
        .bind(avatar_id)
        .bind(pick_id)
        .fetch_optional(pool)
        .await?
    else {
        return Ok(UserProfilePick::new());
    };
    single_row_bound(&row)?;

    let mut pick = UserProfilePick::new();
    // 356-399: the whole read sits inside one `try`, and the catch only logs,
    // so the first value the pin cannot cast ends the fill and the partially
    // filled pick is the answer.
    match fill_pick(&row, &mut pick) {
        Ok(()) => {}
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(pick)
}

/// `GetAvatarNotes` (492-528): always answers true, and a miss leaves the
/// caller's value where it is — 513-517 has no else branch, which is where this
/// plugin and the MySQL plugin's 521-524 disagree. `CommandBehavior.SingleRow`
/// at 511 truncates, and `usernoteuk` makes the row unique anyway. `notes` is
/// `NOT NULL text`, so the hard cast at 516 has nothing to refuse on a
/// schema-shaped row and the fill-ending branch is fidelity to the pin's catch.
pub(super) async fn get_avatar_notes(
    pool: &PgPool,
    notes: &mut UserProfileNotes,
) -> Result<bool, StoreError> {
    let sql = avatar_notes_sql();
    let Some(row) = sqlx::query(&sql)
        .bind(notes.user_id)
        .bind(notes.target_id)
        .fetch_optional(pool)
        .await?
    else {
        return Ok(true);
    };
    single_row_bound(&row)?;
    match cast_text(&row, "notes") {
        Ok(value) => notes.notes = Some(value),
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(true)
}

/// `GetAvatarProperties` (585-707). On a hit it fills the ten fields 608-618 in
/// the pin's order and leaves `PublishProfile` and `PublishMature` alone — the
/// read never touches the two `boolean` columns. The three `uuid` columns go
/// through `DBGuid.FromDB`'s Guid arm. On a miss it resets all thirteen and
/// inserts the row (639-693): the Close and Open at 669-670 run before the
/// command, so unlike the app-data miss this one writes.
///
/// The whole body sits inside one `try` whose catch at 699-704 writes `result`
/// and answers false, where the SQLite plugin leaves its field reads uncaught.
/// Every column it reads is `NOT NULL` and every cast is total on the column's
/// own type, so the only failure it can meet is a database one, and this store
/// reports that as [`StoreError`] rather than hiding it behind a message it
/// cannot reproduce.
pub(super) async fn get_avatar_properties(
    pool: &PgPool,
    props: &mut UserProfileProperties,
) -> Result<bool, StoreError> {
    let sql = avatar_properties_sql();
    let Some(row) = sqlx::query(&sql)
        .bind(props.user_id)
        .fetch_optional(pool)
        .await?
    else {
        return insert_default_profile(pool, props).await;
    };
    single_row_bound(&row)?;

    // 608: `(string)reader["profileURL"].ToString()`, the cast of the text, so
    // it never throws; the five bare casts below do.
    props.web_url = text(&row, "profileURL")?.unwrap_or_default();
    props.image_id = uuid_column(&row, "profileImage")?;
    props.about_text = cast_text(&row, "profileAboutText")?;
    props.first_life_image_id = uuid_column(&row, "profileFirstImage")?;
    props.first_life_text = cast_text(&row, "profileFirstText")?;
    props.partner_id = uuid_column(&row, "profilePartner")?;
    props.want_to_mask = int_cell(&row, "profileWantToMask")?.cast_int()?;
    props.want_to_text = cast_text(&row, "profileWantToText")?;
    props.skills_mask = int_cell(&row, "profileSkillsMask")?.cast_int()?;
    props.skills_text = cast_text(&row, "profileSkillsText")?;
    props.language = cast_text(&row, "profileLanguages")?;
    Ok(true)
}

/// `GetClassifiedInfo` (244-290): always answers true, never writes `result`
/// and does not reassign `ClassifiedId`, which stays the caller's. The fill at
/// 264-277 stops at the first value the pin would have refused: the three `uuid`
/// columns through `DBGuid.FromDB`, `classifiedflags` through `Convert.ToInt16`
/// at 270 — a value past 32767 overflows, where the SQLite plugin's 269 uses
/// `Convert.ToUInt32`; a negative does not, and 270's `(byte)` cast takes its low
/// byte — `category` through `Convert.ToInt32`
/// of its `varchar(20)` text at 271, and `priceforlisting` through
/// `Convert.ToInt16` at 272.
pub(super) async fn get_classified_info(
    pool: &PgPool,
    ad: &mut UserClassifiedAdd,
) -> Result<bool, StoreError> {
    let sql = classified_info_sql();
    let Some(row) = sqlx::query(&sql)
        .bind(ad.classified_id)
        .fetch_optional(pool)
        .await?
    else {
        return Ok(true);
    };
    single_row_bound(&row)?;

    // 251-287: the whole fill sits inside one `try`, and the catch at 284-287
    // only logs, so the first value the pin cannot convert ends the fill and
    // the model keeps the caller's value for everything after it. The method
    // still answers true at 289.
    match fill_classified(&row, ad) {
        Ok(()) => {}
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(true)
}

/// `GetUserAppData` (965-1021) answers false with [`APP_DATA_UUID_PARAMETER_FAILURE`]
/// and runs nothing. Its SELECT at 969-971 binds `:Id` from `props.UserId`, a
/// `string` typed as `NpgsqlDbType.Varchar`, against the `uuid` `"UserId"`
/// column, and PostgreSQL refuses that comparison at analysis time; the catch at
/// 1013-1018 copies the server's message into `result`. The miss branch's
/// appended INSERT (993-999) is therefore unreachable, and so are the two hard
/// casts at 988-989 that a SQL NULL in `DataKey` or `DataVal` would throw on —
/// the row can never be read. Ferroan answers the same false and writes nothing,
/// because the statement the pin builds is not one the server will plan; this is
/// the call [`super::store::delete_classified_record`] makes for the SQLite
/// plugin's TB312.
pub(super) async fn get_user_app_data(
    _pool: &PgPool,
    _props: &mut UserAppData,
    result: &mut String,
) -> Result<bool, StoreError> {
    *result = APP_DATA_UUID_PARAMETER_FAILURE.to_string();
    Ok(false)
}

/// `GetUserImageAssets` (794-869): one snapshot from `classifieds`, one from
/// `userpicks` and the two profile images, each an OSD string. All three
/// queries sit inside the pin's single `try`, so a failure in the first skips
/// the other two and the answer is what was collected. Each is
/// `CommandBehavior.SingleRow` (809, 828, 849), so each answers at most one row
/// and a creator with two ads still answers one snapshot.
///
/// The classifieds cell is a `uuid` column and renders through `.ToString()` at
/// 815 in the lower-case canonical form; the `userpicks` cell is a `varchar(36)`
/// and reads raw at 834; the two profile images are `uuid` columns and read raw
/// at 855-856.
pub(super) async fn get_user_image_assets(
    pool: &PgPool,
    avatar_id: Uuid,
) -> Result<Vec<String>, StoreError> {
    let mut guard = ListGuard::<String>::new();
    match collect_image_assets(pool, avatar_id, &mut guard).await {
        Ok(()) => {}
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(guard.into_items())
}

/// `GetUserPreferences` (873-923). A hit reads the two booleans through the
/// `::VARCHAR` casts at 877 and `bool.TryParse` at 897-898, and the email as
/// stored at 899. **A miss never inserts**: 903-910 builds its command from the
/// SELECT text and executes it while the reader from 892 is still open, so the
/// INSERT at 906-907 never reaches the server and the catch at 916-920 answers
/// with [`PREFERENCE_MISS_FAILURE`] in `result` and true at 922. The model keeps
/// the caller's values either way, and no `usersettings` row is created by a
/// read on this backend.
///
/// The three columns the hit casts are all `NOT NULL` (86-91 at version 1,
/// 142-143 at version 4 and 153 at version 5 of the migration) and every cast
/// is total on the column's own type, so the only failure the hit can meet is
/// a database one, and this store reports that as [`StoreError`] rather than
/// reproducing the catch at 916-920, which would write the driver's own message
/// into `result` and answer true.
pub(super) async fn get_user_preferences(
    pool: &PgPool,
    pref: &mut UserPreferences,
    result: &mut String,
) -> Result<bool, StoreError> {
    let sql = format!(
        "SELECT imviaemail::VARCHAR AS imviaemail, visible::VARCHAR AS visible, email \
         FROM {USERSETTINGS} WHERE useruuid = $1"
    );
    let Some(row) = sqlx::query(&sql)
        .bind(pref.user_id)
        .fetch_optional(pool)
        .await?
    else {
        *result = PREFERENCE_MISS_FAILURE.to_string();
        return Ok(true);
    };

    // 897-898: `bool.TryParse((string)...)`. The cast is of the `::VARCHAR`
    // text, which PostgreSQL spells `true` or `false`, so the parse decides.
    pref.im_via_email = dotnet_bool_try_parse(&cast_text(&row, "imviaemail")?).unwrap_or(false);
    pref.visible = dotnet_bool_try_parse(&cast_text(&row, "visible")?).unwrap_or(false);
    // 899: the stored text as it stands. The lower-casing at 944 belongs to the
    // write alone, so a row written by anything other than this plugin's own
    // UPDATE keeps its case.
    pref.email = cast_text(&row, "email")?;
    Ok(true)
}

// --------------------------------------------------------------- writes

/// `UpdateClassifiedRecord` (131-214). The two text defaults (152-155), the
/// seven-day and 365-day expiries (164-175) and the clock overwrite (176-177)
/// are the SQLite plugin's, measured line for line. The upsert's UPDATE clause
/// (136-141) names all fifteen columns and carries **no `WHERE`**, so it updates
/// every row of `classifieds` before the `WHERE NOT EXISTS` at 149-150 decides
/// whether the INSERT runs: over an empty table that is an insert, over one row
/// it re-keys that row to this ad, and over two or more the shared
/// `classifieduuid` trips `classifiedspk` and the method answers false with the
/// server's message in `result`.
///
/// Every parameter is bound as the C# type `PGSQLManager.CreateParameter` types
/// it: the four UUIDs as `uuid`, the five numbers as `integer` — `Category` is
/// the integer 0's text at 190, `Flags` and `ListingPrice` are the `(int)`
/// conversions of 199-200 — and the six strings as `varchar`.
pub(super) async fn update_classified_record(
    pool: &PgPool,
    ad: &mut UserClassifiedAdd,
    // The wall clock the store's pin (or the local clock) gives, read once per
    // write as the pin's `DateTime.Now` at 164 is read once.
    now: chrono::NaiveDateTime,
) -> Result<bool, StoreError> {
    if ad.parcel_name.is_empty() {
        ad.parcel_name = "Unknown".to_string();
    }
    if ad.description.is_empty() {
        ad.description = "No Description".to_string();
    }

    let Some(epoch) =
        chrono::NaiveDate::from_ymd_opt(1970, 1, 1).and_then(|date| date.and_hms_opt(0, 0, 0))
    else {
        // 1970-01-01 midnight always exists; this keeps the subtraction
        // total rather than panicking on a broken calendar.
        return Err(StoreError::Backend);
    };
    // 164-175: seven days when the flags are exactly 2, otherwise 365.
    let days = if ad.flags == 2 { 7 } else { 365 };
    let expiration = now + chrono::Duration::days(i64::from(days));
    ad.creation_date = epoch_seconds(now, epoch);
    ad.expiration_date = epoch_seconds(expiration, epoch);

    // 135-150: the CTE's UPDATE and the INSERT's SELECT name the same fifteen
    // parameters, so each `$n` is bound once and referenced twice, as the
    // pin's one named parameter set is.
    let sql = format!(
        "WITH upsert AS (UPDATE {CLASSIFIEDS} SET classifieduuid = $1, creatoruuid = $2, \
         creationdate = $3, expirationdate = $4, category = $5, name = $6, description = $7, \
         parceluuid = $8, parentestate = $9, snapshotuuid = $10, simname = $11, \
         posglobal = $12, parcelname = $13, classifiedflags = $14, priceforlisting = $15 \
         RETURNING *) INSERT INTO {CLASSIFIEDS} (classifieduuid, creatoruuid, creationdate, \
         expirationdate, category, name, description, parceluuid, parentestate, snapshotuuid, \
         simname, posglobal, parcelname, classifiedflags, priceforlisting) \
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15 \
         WHERE NOT EXISTS (SELECT * FROM upsert)"
    );
    // 206-211: the pin logs, copies the server's message into `result` and
    // answers false. Ferroan reports the failure instead; the message is the
    // server's own text and is not reproducible.
    sqlx::query(&sql)
        .bind(ad.classified_id)
        .bind(ad.creator_id)
        .bind(ad.creation_date)
        .bind(ad.expiration_date)
        .bind(ad.category.to_string())
        .bind(ad.name.clone())
        .bind(ad.description.clone())
        .bind(ad.parcel_id)
        .bind(ad.parent_estate)
        .bind(ad.snapshot_id)
        .bind(ad.sim_name.clone())
        .bind(ad.global_pos.clone())
        .bind(ad.parcel_name.clone())
        .bind(i32::from(ad.flags))
        .bind(ad.price)
        .execute(pool)
        .await?;
    Ok(true)
}

/// `DeleteClassifiedRecord` (216-242): the statement and its bind agree, so the
/// row goes — unlike the SQLite plugin's TB312, whose 222-223 and 230 spell the
/// placeholder differently. The catch at 235-239 answers false and writes no
/// `result`.
pub(super) async fn delete_classified_record(
    pool: &PgPool,
    record_id: Uuid,
) -> Result<bool, StoreError> {
    let sql = format!("DELETE FROM {CLASSIFIEDS} WHERE classifieduuid = $1");
    match sqlx::query(&sql).bind(record_id).execute(pool).await {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdatePicksRecord` (404-456). The upsert's UPDATE clause (410-414) names
/// thirteen columns and carries **no `WHERE`**, and its INSERT list (416-417)
/// omits `gatekeeper`, so a re-store keeps whatever `gatekeeper` held and a new
/// row leaves it NULL — the row's fourth named behaviour's write half. Over two
/// or more existing picks the shared `pickuuid` trips the primary key and the
/// method answers false with nothing written.
///
/// `toppick` and `enabled` bind the C# `bool`s at 433 and 443 into `boolean`
/// columns, so this backend has none of SQLite's TB311. `SnapshotId` is a
/// `UUID` in the model (76) against a `varchar(36)` column (40), and the
/// assignment cast stores the canonical spelling this binds. The `user` column
/// carries `ParcelName`, as 438 maps it. The catch at 449-453 answers false and
/// writes no `result`.
pub(super) async fn update_picks_record(
    pool: &PgPool,
    pick: &UserProfilePick,
) -> Result<bool, StoreError> {
    let sql = format!(
        "WITH upsert AS (UPDATE {USERPICKS} SET pickuuid = $1, creatoruuid = $2, \
         toppick = $3, parceluuid = $4, name = $5, description = $6, snapshotuuid = $7, \
         \"user\" = $8, originalname = $9, simname = $10, posglobal = $11, sortorder = $12, \
         enabled = $13 RETURNING *) INSERT INTO {USERPICKS} (pickuuid, creatoruuid, toppick, \
         parceluuid, name, description, snapshotuuid, \"user\", originalname, simname, \
         posglobal, sortorder, enabled) SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, \
         $12, $13 WHERE NOT EXISTS (SELECT * FROM upsert)"
    );
    match sqlx::query(&sql)
        .bind(pick.pick_id)
        .bind(pick.creator_id)
        .bind(pick.top_pick)
        .bind(pick.parcel_id)
        .bind(pick.name.clone())
        .bind(pick.desc.clone())
        .bind(pick.snapshot_id)
        .bind(pick.parcel_name.clone())
        .bind(pick.original_name.clone())
        .bind(pick.sim_name.clone())
        .bind(pick.global_pos.clone())
        .bind(pick.sort_order)
        .bind(pick.enabled)
        .execute(pool)
        .await
    {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `DeletePicksRecord` (458-486): the statement and its bind agree, so the
/// delete runs; the catch at 479-483 answers false.
pub(super) async fn delete_picks_record(pool: &PgPool, pick_id: Uuid) -> Result<bool, StoreError> {
    let sql = format!("DELETE FROM {USERPICKS} WHERE pickuuid = $1");
    match sqlx::query(&sql).bind(pick_id).execute(pool).await {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdateAvatarNotes` (530-579): `string.IsNullOrEmpty` at 535 sends a null or
/// empty note down the DELETE, and anything else down the upsert at 546-552,
/// whose UPDATE clause carries **no `WHERE`** and re-keys every row of
/// `usernotes` to this note — over one row that moves it, over two or more the
/// shared `usernoteuk` trips and the method answers false with nothing written.
/// The insert's column list (548) is `notes`, `useruuid`, `targetuuid`,
/// in that order. The catch at 572-576 answers false and writes no `result`.
pub(super) async fn update_avatar_notes(
    pool: &PgPool,
    note: &UserProfileNotes,
) -> Result<bool, StoreError> {
    let empty = note.notes.as_deref().unwrap_or("").is_empty();
    let outcome = if empty {
        let sql = format!("DELETE FROM {USERNOTES} WHERE useruuid = $1 AND targetuuid = $2");
        sqlx::query(&sql)
            .bind(note.user_id)
            .bind(note.target_id)
            .execute(pool)
            .await
    } else {
        let value = note.notes.clone().unwrap_or_default();
        let sql = format!(
            "WITH upsert AS (UPDATE {USERNOTES} SET notes = $1, useruuid = $2, \
             targetuuid = $3 RETURNING *) INSERT INTO {USERNOTES} (notes, useruuid, targetuuid) \
             SELECT $1, $2, $3 WHERE NOT EXISTS (SELECT * FROM upsert)"
        );
        sqlx::query(&sql)
            .bind(value)
            .bind(note.user_id)
            .bind(note.target_id)
            .execute(pool)
            .await
    };
    match outcome {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdateAvatarProperties` (709-746): an UPDATE of the five profile fields,
/// each column quoted as PostgreSQL's own identifiers are because the migration
/// created them in mixed case (56-65). It matches no row when the profile does
/// not exist yet, and the pin answers true over a write that never landed;
/// `GetAvatarProperties` creates the row only on a later miss. The catch at
/// 739-743 answers false and writes no `result`.
pub(super) async fn update_avatar_properties(
    pool: &PgPool,
    props: &UserProfileProperties,
) -> Result<bool, StoreError> {
    let sql = format!(
        "UPDATE {USERPROFILE} SET \"profileURL\" = $1, \"profileImage\" = $2, \
         \"profileAboutText\" = $3, \"profileFirstImage\" = $4, \"profileFirstText\" = $5 \
         WHERE \"useruuid\" = $6"
    );
    match sqlx::query(&sql)
        .bind(props.web_url.clone())
        .bind(props.image_id)
        .bind(props.about_text.clone())
        .bind(props.first_life_image_id)
        .bind(props.first_life_text.clone())
        .bind(props.user_id)
        .execute(pool)
        .await
    {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdateAvatarInterests` (752-790): an UPDATE of the five interest fields.
/// Unlike `UpdateAvatarProperties` this one writes its failure message into
/// `result` at 785, and that message is the server's own text; this store
/// reports the failure instead, as [`super::store`] does for the SQLite plugin.
pub(super) async fn update_avatar_interests(
    pool: &PgPool,
    up: &UserProfileProperties,
) -> Result<bool, StoreError> {
    let sql = format!(
        "UPDATE {USERPROFILE} SET \"profileWantToMask\" = $1, \"profileWantToText\" = $2, \
         \"profileSkillsMask\" = $3, \"profileSkillsText\" = $4, \"profileLanguages\" = $5 \
         WHERE \"useruuid\" = $6"
    );
    sqlx::query(&sql)
        .bind(up.want_to_mask)
        .bind(up.want_to_text.clone())
        .bind(up.skills_mask)
        .bind(up.skills_text.clone())
        .bind(up.language.clone())
        .bind(up.user_id)
        .execute(pool)
        .await?;
    Ok(true)
}

/// `UpdateUserPreferences` (925-959): an UPDATE, so it stores nothing when no
/// `usersettings` row exists — and nothing on this backend's read path would
/// create one, so the table stays empty unless something else fills it. The two
/// flags bind as the C# `bool`s 942-943 are and the `boolean` columns store.
/// **944 lower-cases the stored email**, the row's fourth named behaviour: the
/// model keeps the caller's casing and the read at 899 answers the stored text
/// as it stands. The pin's catch writes its message into `result` at 954; this
/// store reports the failure instead.
pub(super) async fn update_user_preferences(
    pool: &PgPool,
    pref: &UserPreferences,
) -> Result<bool, StoreError> {
    let sql = format!(
        "UPDATE {USERSETTINGS} SET imviaemail = $1, visible = $2, email = $3 \
         WHERE useruuid = $4"
    );
    sqlx::query(&sql)
        .bind(pref.im_via_email)
        .bind(pref.visible)
        // 944's `ToLower()`. The pin's production run lower-cases under en-US —
        // `ProcessSetupService` sets both cultures at startup — and .NET's
        // `ToLower()` and Rust's `to_lowercase` disagree on exactly two measured
        // inputs, U+0130 and a word-final sigma; Q34b's D216 settles keeping
        // Unicode's lowercase mapping and `docs/found/Q34b.md` carries the
        // measurement this backend shares.
        .bind(pref.email.to_lowercase())
        .bind(pref.user_id)
        .execute(pool)
        .await?;
    Ok(true)
}

/// `SetUserAppData` (1023-1057) answers false and runs nothing, for the reason
/// [`get_user_app_data`] gives: 1041 binds `UserId` from a `string` typed as
/// `varchar` against the `uuid` column and the server refuses the statement at
/// analysis time. `UserProfilesService.cs` 251-254 stubs the method, so it is
/// unreachable today on every backend; on this one it is unreachable twice over,
/// and 1044's `DataVal` bound from `DataKey` — TB316's twin on the SQLite
/// plugin and TB325's on the MySQL plugin — never runs here.
pub(super) async fn set_user_app_data(
    _pool: &PgPool,
    _props: &UserAppData,
) -> Result<bool, StoreError> {
    Ok(false)
}

// -------------------------------------------------------------- private

/// The miss path of `GetAvatarProperties` (620-693): reset every field, then
/// insert the row with the two publish flags as the pin binds them at 679-680.
/// The Close and Open at 669-670 run before the command, so this INSERT writes
/// where the app-data miss's cannot.
async fn insert_default_profile(
    pool: &PgPool,
    props: &mut UserProfileProperties,
) -> Result<bool, StoreError> {
    *props = UserProfileProperties {
        user_id: props.user_id,
        ..UserProfileProperties::new()
    };

    let sql = format!(
        "INSERT INTO {USERPROFILE} (useruuid, \"profilePartner\", \"profileAllowPublish\", \
         \"profileMaturePublish\", \"profileURL\", \"profileWantToMask\", \"profileWantToText\", \
         \"profileSkillsMask\", \"profileSkillsText\", \"profileLanguages\", \"profileImage\", \
         \"profileAboutText\", \"profileFirstImage\", \"profileFirstText\") \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)"
    );
    sqlx::query(&sql)
        .bind(props.user_id)
        .bind(props.partner_id)
        .bind(props.publish_profile)
        .bind(props.publish_mature)
        .bind(props.web_url.clone())
        .bind(props.want_to_mask)
        .bind(props.want_to_text.clone())
        .bind(props.skills_mask)
        .bind(props.skills_text.clone())
        .bind(props.language.clone())
        .bind(props.image_id)
        .bind(props.about_text.clone())
        .bind(props.first_life_image_id)
        .bind(props.first_life_text.clone())
        .execute(pool)
        .await?;
    Ok(true)
}

/// The three queries of `GetUserImageAssets` 805-860, in the pin's order, with
/// the row bound and the running byte total charged across all of them. Each is
/// `SingleRow`, so each answers at most one row; the per-row oversize flag is
/// dropped because the three columns are `uuid` and `varchar(36)` and no row
/// these queries answer approaches `profiles.row-bytes`.
async fn collect_image_assets(
    pool: &PgPool,
    id: Uuid,
    guard: &mut ListGuard<String>,
) -> Result<(), StoreError> {
    // 805-819: classifieds. The `uuid` cell renders through `.ToString()` at
    // 815 in the lower-case canonical form.
    let classifieds = format!("SELECT snapshotuuid FROM {CLASSIFIEDS} WHERE creatoruuid = $1");
    if let Some(row) = sqlx::query(&classifieds)
        .bind(id)
        .fetch_optional(pool)
        .await?
    {
        guard.row()?;
        let snapshot = uuid_column(&row, "snapshotuuid")?.to_string();
        guard.keep(snapshot.len(), snapshot)?;
    }

    // 824-838: userpicks. The `varchar(36)` cell reads raw at 834 — no parse,
    // so any stored text passes through as itself.
    let picks = format!("SELECT snapshotuuid FROM {USERPICKS} WHERE creatoruuid = $1");
    if let Some(row) = sqlx::query(&picks).bind(id).fetch_optional(pool).await? {
        guard.row()?;
        let snapshot = text(&row, "snapshotuuid")?.unwrap_or_default();
        guard.keep(snapshot.len(), snapshot)?;
    }

    // 843-860: userprofile, both images raw at 855-856.
    let profile = format!(
        "SELECT \"profileImage\", \"profileFirstImage\" FROM {USERPROFILE} WHERE useruuid = $1"
    );
    if let Some(row) = sqlx::query(&profile).bind(id).fetch_optional(pool).await? {
        guard.row()?;
        let image = uuid_column(&row, "profileImage")?.to_string();
        let first = uuid_column(&row, "profileFirstImage")?.to_string();
        let bytes = image.len() + first.len();
        guard.keep(bytes, image)?;
        guard.keep(0, first)?;
    }

    Ok(())
}

/// `GetPickInfo` 372-389, in the pin's order. The four `uuid` columns go through
/// `DBGuid.FromDB`'s Guid arm except `snapshotuuid`, which is the `varchar(36)`
/// column and takes the string arm's `UUID.TryParse`. The two flags are
/// `Convert.ToBoolean` of a `bool` cell, so 382-383 read the value the column
/// holds. 385 assigns the description the cell gives, not the local 372-375
/// computed — the row's dropped fallback — and `gatekeeper` is never read.
fn fill_pick(row: &PgRow, pick: &mut UserProfilePick) -> Result<(), StoreError> {
    // 372: the hard cast, whose value 374-375 would replace when it is empty.
    // 385 assigns the cell, so the fallback is dropped.
    let _description = cast_text(row, "description")?;
    pick.pick_id = uuid_column(row, "pickuuid")?;
    pick.creator_id = uuid_column(row, "creatoruuid")?;
    pick.parcel_id = uuid_column(row, "parceluuid")?;
    // 380: the `varchar(36)` column, so `UUID.TryParse` and the zero UUID on
    // text that is not one.
    pick.snapshot_id = uuid_text(row, "snapshotuuid")?;
    // 381: `(string)reader["posglobal"].ToString()` — member access binds
    // tighter than the cast, so the cast is of the text and never throws; a SQL
    // NULL would render as the empty string.
    pick.global_pos = text(row, "posglobal")?.unwrap_or_default();
    // 382-383: `Convert.ToBoolean` of the `boolean` cells.
    pick.top_pick = bool_cell(row, "toppick")?;
    pick.enabled = bool_cell(row, "enabled")?;
    pick.name = text(row, "name")?.unwrap_or_default();
    pick.desc = text(row, "description")?.unwrap_or_default();
    // 386: the `user` column carries the parcel name, as 438 wrote it.
    pick.parcel_name = text(row, "user")?.unwrap_or_default();
    pick.original_name = text(row, "originalname")?.unwrap_or_default();
    pick.sim_name = text(row, "simname")?.unwrap_or_default();
    // 389: the `(int)` unbox of the `integer` cell.
    pick.sort_order = int_cell(row, "sortorder")?.cast_int()?;
    Ok(())
}

/// `GetClassifiedInfo` 264-277, in the pin's order. The three `uuid` columns go
/// through `DBGuid.FromDB`'s Guid arm. 270 is `Convert.ToInt16` of
/// `classifiedflags` and then the `(byte)` truncation, 271 `Convert.ToInt32` of
/// the `varchar(20)` category text, 272 `Convert.ToInt16` of `priceforlisting` —
/// each throw ending the fill where the pin's catch at 284-287 stops it. 273-277
/// are `.ToString()`, so a SQL NULL is the empty string.
fn fill_classified(row: &PgRow, ad: &mut UserClassifiedAdd) -> Result<(), StoreError> {
    ad.creator_id = uuid_column(row, "creatoruuid")?;
    ad.parcel_id = uuid_column(row, "parceluuid")?;
    ad.snapshot_id = uuid_column(row, "snapshotuuid")?;
    ad.creation_date = int_cell(row, "creationdate")?.convert_to_int32()?;
    ad.expiration_date = int_cell(row, "expirationdate")?.convert_to_int32()?;
    ad.parent_estate = int_cell(row, "parentestate")?.convert_to_int32()?;
    // 270: `Convert.ToInt16`, not the SQLite plugin's `Convert.ToUInt32`.
    let flags = int_cell(row, "classifiedflags")?.convert_to_int16()?;
    ad.flags = (flags as u32 & 0xff) as u8;
    // 271: `category` is a `varchar(20)`, so `Convert.ToInt32` parses its text.
    ad.category = text_cell(row, "category")?.convert_to_int32()?;
    ad.price = i32::from(int_cell(row, "priceforlisting")?.convert_to_int16()?);
    ad.name = text(row, "name")?.unwrap_or_default();
    ad.description = text(row, "description")?.unwrap_or_default();
    ad.sim_name = text(row, "simname")?.unwrap_or_default();
    ad.global_pos = text(row, "posglobal")?.unwrap_or_default();
    ad.parcel_name = text(row, "parcelname")?.unwrap_or_default();
    Ok(())
}

/// `GetAvatarPicks` 330-331, in the pin's order: `pickuuid` through
/// `DBGuid.FromDB` and `OSD.FromUUID`, then `name` through the hard `(string)`
/// cast. The listed text is the canonical spelling of the Guid, not the stored
/// text, which is the row's fifth named behaviour.
fn pick_strings(row: &PgRow) -> Result<(String, String), StoreError> {
    let pick_uuid = uuid_column(row, "pickuuid")?.to_string();
    let name = cast_text(row, "name")?;
    Ok((pick_uuid, name))
}

/// A `varchar`, `char` or `text` column's value. Npgsql materialises every one
/// of them as `System.String`, and a SQL NULL is its `DBNull` and stays one
/// here.
fn text(row: &PgRow, column: &str) -> Result<Option<String>, StoreError> {
    Ok(row.try_get::<Option<String>, _>(column)?)
}

/// The pin's hard `(string)` cast: only text survives it, and a SQL NULL throws
/// `InvalidCastException`, which [`ends_the_fill`] carries into the read's own
/// answer.
fn cast_text(row: &PgRow, column: &str) -> Result<String, StoreError> {
    match text(row, column)? {
        Some(value) => Ok(value),
        None => Err(StoreError::Cast(Cast::InvalidCast)),
    }
}

/// `DBGuid.FromDB` on a `uuid` column (`DBGuids.cs` 44-56): Npgsql materialises
/// one as a `System.Guid`, which takes the `new UUID((Guid)id)` arm, and a SQL
/// NULL is `UUID.Zero` before any parse. The columns are `NOT NULL` in the
/// migration, so the NULL arm is fidelity and not a row these tables hold.
fn uuid_column(row: &PgRow, column: &str) -> Result<Uuid, StoreError> {
    Ok(row.try_get::<Option<Uuid>, _>(column)?.unwrap_or_default())
}

/// `DBGuid.FromDB` on a `varchar(36)` column: the driver gives a `String`, so
/// the read takes the `UUID.TryParse` arm and text that is not a UUID leaves the
/// zero UUID with the fill carrying on. A SQL NULL is `UUID.Zero` before the
/// parse. `userpicks.snapshotuuid` is the one such column this store reads.
fn uuid_text(row: &PgRow, column: &str) -> Result<Uuid, StoreError> {
    Ok(match text(row, column)? {
        Some(value) => dotnet_uuid_try_parse(&value).unwrap_or_default(),
        None => Uuid::nil(),
    })
}

/// `Convert.ToBoolean(reader[column])` on a `boolean` column: Npgsql
/// materialises one as a `System.Boolean`, so the conversion is the identity and
/// a SQL NULL throws `InvalidCastException` the way `DBNull.ToBoolean` does.
fn bool_cell(row: &PgRow, column: &str) -> Result<bool, StoreError> {
    match row.try_get::<Option<bool>, _>(column)? {
        Some(value) => Ok(value),
        None => Err(StoreError::Cast(Cast::InvalidCast)),
    }
}

/// An `integer` column, which Npgsql materialises as an `Int32` and [`Cell`]
/// carries so the pin's `Convert.ToInt32` and `Convert.ToInt16` arms in
/// [`super::convert`] are the ones that decide. A SQL NULL is `DBNull` and stays
/// one, which `Convert.ToInt32` reads as zero and `Convert.ToInt16` too.
fn int_cell(row: &PgRow, column: &str) -> Result<Cell, StoreError> {
    Ok(match row.try_get::<Option<i32>, _>(column)? {
        Some(value) => Cell::Int(i64::from(value)),
        None => Cell::Null,
    })
}

/// A `varchar` column through [`Cell`], for the `Convert.ToInt32` at 271: the
/// driver gives text, and the conversion parses it with the grammar `int.TryParse`
/// has.
fn text_cell(row: &PgRow, column: &str) -> Result<Cell, StoreError> {
    Ok(match text(row, column)? {
        Some(value) => Cell::Text(value),
        None => Cell::Null,
    })
}

/// The measured byte total one single-row read's charged columns carry: the
/// stored bytes of every column the read decodes into owned text, summed.
/// PostgreSQL's `text` is unbounded, so the four reads that decode one are live
/// here; `octet_length` counts bytes, which is what the bound is on, and
/// `coalesce` covers a nullable column, where `octet_length(NULL)` is NULL
/// rather than zero.
///
/// Every term is cast to `bigint` before the sum. `octet_length` answers
/// PostgreSQL `integer`, so summing its terms without the cast is int4
/// arithmetic, which raises `integer out of range` once the charged columns pass
/// 2^31-1 bytes instead of answering; a row whose `text` columns reach that far —
/// PostgreSQL caps a field at 1 GB and these reads charge six or seven of them —
/// would then fail as an opaque `StoreError::Db` rather than the
/// `profiles.row-bytes` refusal this bound documents and reports. The cast makes
/// the sum and the comparison 64-bit, so every row either decodes or is refused
/// with a limit id, and a row under the bound answers exactly what it answered
/// before: the flag's result is the same `'1'` or `'0'` text either way, and the
/// projection's guard answers the same true.
fn row_text_total(columns: &[&str]) -> String {
    columns
        .iter()
        .map(|column| format!("coalesce(octet_length({column}), 0)::bigint"))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The `__oversize` flag one single-row read's SELECT carries: `1` when the
/// stored bytes of the columns it decodes into owned text are past
/// `profiles.row-bytes`. [`single_row_bound`] reads it before any column is
/// decoded into an owned string.
///
/// The same [`row_text_total`] guards the projection the statement carries, so
/// the flag that refuses a row and the columns that projection nulls are one
/// measurement and cannot drift apart: a row is refused exactly when its charged
/// columns are nulled, and an in-bound row is nulled nowhere.
fn row_oversize_sql(columns: &[&str]) -> String {
    format!(
        "CASE WHEN {} > {MAX_ROW_TEXT_BYTES} THEN '1' ELSE '0' END AS __oversize",
        row_text_total(columns)
    )
}

/// One single-row read's SELECT list, in the order the read names its columns:
/// every charged column wrapped in a `CASE WHEN` that answers NULL while the
/// row's own measured total is past `profiles.row-bytes`, and the rest verbatim.
///
/// The flag alone bounds what a read *keeps*; this bounds what the statement
/// *transfers*. `__oversize` is computed server-side, but the driver has already
/// buffered the whole `DataRow` by the time [`single_row_bound`] reads it, and
/// PostgreSQL's `text` is unbounded — so a row carrying a gigabyte in
/// `classifieds.description` would put that gigabyte on the wire and in the
/// driver's row buffer before the bound fired. A `CASE WHEN` that answers NULL
/// for an over-bound cell stops the server sending it: an over-bound row then
/// costs the driver no charged text at all, and an in-bound row costs exactly
/// the bytes the bound allows. Guarding on the row's total and not on each
/// column's own length is what makes the first half of that true — a row of six
/// columns under the limit each and past it together would still transfer all
/// six — and it is the shape the crate's other stores use for the same bound:
/// `avatar/store.rs` 139, `friends/store.rs` 128, `mutelist/store.rs`,
/// `inventory/store.rs` 979 and `groups/postgres.rs` 1414 each wrap their
/// measured cells the same way.
///
/// A NULL the projection answers is unambiguous, because every charged column is
/// `NOT NULL` in the pin's migration (`UserProfiles.migrations` 5-66: the six
/// `classifieds`, `usernotes.notes`, the seven `userpicks` and the six
/// `userprofile` columns these four reads charge), so an in-bound row answers
/// the values the pin reads and an over-bound one is refused before any of them
/// is decoded.
fn row_projection(columns: &[&str], charged: &[&str]) -> String {
    let total = row_text_total(charged);
    columns
        .iter()
        .map(|column| {
            if charged.contains(column) {
                format!("CASE WHEN ({total}) <= {MAX_ROW_TEXT_BYTES} THEN {column} END AS {column}")
            } else {
                (*column).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// One single-row read's whole statement: its projected SELECT list, the
/// `__oversize` flag beside it, and the read's own `WHERE`.
fn single_row_sql(table: &str, predicate: &str, columns: &[&str], charged: &[&str]) -> String {
    format!(
        "SELECT {}, {} FROM {table} WHERE {predicate}",
        row_projection(columns, charged),
        row_oversize_sql(charged)
    )
}

// The four single-row reads that decode a `text` column, each one's statement
// built here so the read and the bounds test that runs it name one string. The
// charged set of each is exactly the columns its fill decodes into an owned
// `String`; the `uuid`, `integer` and `boolean` columns arrive bounded by their
// declared types and are charged on no backend.

/// `GetClassifiedInfo`'s statement: the pin's `SELECT * FROM classifieds WHERE
/// classifieduuid = :AdId` at 248-249, narrowed to the fourteen columns the fill
/// at 264-277 reads, in the pin's order.
///
/// 264-277 materialise six columns as owned text: the `text` description and
/// the five `varchar` columns. The three `uuid` columns arrive as Guids and the
/// four `integer` columns as `int`s, so none of those seven is charged.
pub(super) fn classified_info_sql() -> String {
    single_row_sql(
        CLASSIFIEDS,
        "classifieduuid = $1",
        &[
            "creatoruuid",
            "parceluuid",
            "snapshotuuid",
            "creationdate",
            "expirationdate",
            "parentestate",
            "classifiedflags",
            "category",
            "priceforlisting",
            "name",
            "description",
            "simname",
            "posglobal",
            "parcelname",
        ],
        &[
            "category",
            "name",
            "description",
            "simname",
            "posglobal",
            "parcelname",
        ],
    )
}

/// `GetPickInfo`'s statement: the pin's `SELECT * FROM userpicks WHERE
/// creatoruuid = :CreatorId AND pickuuid = :PickId` at 352-354, narrowed to the
/// thirteen columns the fill reads, in the pin's order.
///
/// 372-389 materialise seven columns as owned text: the `text` description, the
/// five `varchar(255)` columns and the `varchar(36)` snapshotuuid. The three
/// `uuid` columns arrive as Guids, the two flags as `bool`s and `sortorder` as
/// an `int`, so none of those six is charged.
pub(super) fn pick_info_sql() -> String {
    single_row_sql(
        USERPICKS,
        "creatoruuid = $1 AND pickuuid = $2",
        &[
            "description",
            "pickuuid",
            "creatoruuid",
            "parceluuid",
            "snapshotuuid",
            "posglobal",
            "toppick",
            "enabled",
            "name",
            "\"user\"",
            "originalname",
            "simname",
            "sortorder",
        ],
        &[
            "description",
            "posglobal",
            "name",
            "\"user\"",
            "originalname",
            "simname",
            "snapshotuuid",
        ],
    )
}

/// `GetAvatarNotes`' statement: the pin's `SELECT notes FROM usernotes WHERE
/// useruuid = :Id AND targetuuid = :TargetId` at 496-498, which already names
/// its one column. `notes` is `NOT NULL text`, the one column the fill decodes.
pub(super) fn avatar_notes_sql() -> String {
    single_row_sql(
        USERNOTES,
        "useruuid = $1 AND targetuuid = $2",
        &["notes"],
        &["notes"],
    )
}

/// `GetAvatarProperties`' statement: the pin's `SELECT * FROM userprofile WHERE
/// useruuid = :Id` at 589-590, narrowed to the eleven columns the fill at
/// 608-618 reads, in the pin's order.
///
/// 608-618 materialise six columns as owned text — the five `text` columns and
/// the `varchar(255)` URL. The three `uuid` columns arrive as Guids and the two
/// masks as `int`s, so none of those five is charged.
pub(super) fn avatar_properties_sql() -> String {
    single_row_sql(
        USERPROFILE,
        "useruuid = $1",
        &[
            "\"profileURL\"",
            "\"profileImage\"",
            "\"profileAboutText\"",
            "\"profileFirstImage\"",
            "\"profileFirstText\"",
            "\"profilePartner\"",
            "\"profileWantToMask\"",
            "\"profileWantToText\"",
            "\"profileSkillsMask\"",
            "\"profileSkillsText\"",
            "\"profileLanguages\"",
        ],
        &[
            "\"profileURL\"",
            "\"profileAboutText\"",
            "\"profileFirstText\"",
            "\"profileWantToText\"",
            "\"profileSkillsText\"",
            "\"profileLanguages\"",
        ],
    )
}

/// Refuse a single-row read whose stored text is past `profiles.row-bytes`,
/// before any of its columns is decoded into an owned string, and report the
/// limit id through `ferroan-diag` like every other bound.
fn single_row_bound(row: &PgRow) -> Result<(), StoreError> {
    let oversize: String = row.try_get("__oversize")?;
    if oversize == "1" {
        ferroan_diag::refuse(
            ferroan_diag::PROFILES_ROW_BYTES,
            ferroan_diag::Kind::Hard,
            MAX_ROW_TEXT_BYTES as u64,
            (MAX_ROW_TEXT_BYTES + 1) as u64,
            "profiles",
        );
        return Err(StoreError::RowBytes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        avatar_notes_sql, avatar_properties_sql, classified_info_sql, pick_info_sql,
        row_oversize_sql,
    };

    /// The oversize expression sums `bigint`, not `int4`. No server can drive the
    /// case: reaching the overflow needs a row whose charged columns pass 2 GiB,
    /// and PostgreSQL caps a field at 1 GB, so the assertion is on the SQL the
    /// store builds. Removing one `::bigint` turns this red, and so does moving
    /// `MAX_ROW_TEXT_BYTES`, which the literal in the expected string carries.
    #[test]
    fn the_oversize_expression_sums_bigint_not_int4() {
        let sql = row_oversize_sql(&["description", "name", "simname"]);
        assert_eq!(sql.matches("octet_length(").count(), 3);
        assert_eq!(sql.matches("::bigint").count(), 3);
        assert_eq!(
            sql,
            "CASE WHEN coalesce(octet_length(description), 0)::bigint + \
             coalesce(octet_length(name), 0)::bigint + \
             coalesce(octet_length(simname), 0)::bigint > 1048576 THEN '1' ELSE '0' END \
             AS __oversize"
        );
    }

    /// Every charged column of all four single-row statements is projected under
    /// the row's own measured total, and the flag rides beside it.
    ///
    /// The projection bounds the bytes the statement *transfers*, and no refusal
    /// can show the difference: an over-bound row is refused whether or not its
    /// charged cells arrived, so the statement text is the only place the two
    /// differ. This needs no server.
    /// `profiles_pgsql_single_row_bounds_refuse` runs these same four statements
    /// against PostgreSQL and asserts that an over-bound row's charged cells
    /// answer NULL and its control's answer their stored text.
    ///
    /// The charged sets are written out here and not read back from the four
    /// builders, so that dropping a column from one of them turns this red: a
    /// column listed outside its `CASE WHEN` transfers its bytes and is still
    /// refused, which is the defect the projection exists to remove.
    #[test]
    fn the_four_single_row_statements_project_every_charged_column() {
        let statements: [(&str, String, &[&str]); 4] = [
            (
                "classifieds",
                classified_info_sql(),
                &[
                    "category",
                    "name",
                    "description",
                    "simname",
                    "posglobal",
                    "parcelname",
                ],
            ),
            (
                "userpicks",
                pick_info_sql(),
                &[
                    "description",
                    "posglobal",
                    "name",
                    "\"user\"",
                    "originalname",
                    "simname",
                    "snapshotuuid",
                ],
            ),
            ("usernotes", avatar_notes_sql(), &["notes"]),
            (
                "userprofile",
                avatar_properties_sql(),
                &[
                    "\"profileURL\"",
                    "\"profileAboutText\"",
                    "\"profileFirstText\"",
                    "\"profileWantToText\"",
                    "\"profileSkillsText\"",
                    "\"profileLanguages\"",
                ],
            ),
        ];

        for (table, sql, charged) in statements {
            // One guard per charged column — the flag's `CASE WHEN` carries no
            // parenthesis, so the two cannot be counted together — and one flag.
            assert_eq!(
                sql.matches("CASE WHEN (").count(),
                charged.len(),
                "{table}: every charged column carries its own projection"
            );
            assert_eq!(
                sql.matches("AS __oversize").count(),
                1,
                "{table}: the flag the refusal reads rides beside the projection"
            );
            for column in charged {
                assert!(
                    sql.contains(&format!("THEN {column} END AS {column}")),
                    "{table}: {column} is projected under the bound and not listed bare"
                );
            }
            // The guard sums the same charged columns the flag sums — one
            // `octet_length` term per column, in one flag and in one guard per
            // charged column — so a row is nulled exactly when it is refused,
            // and the guard is over the row's total and not over one column's
            // own length, which is what lets a row of several under-limit
            // columns past the limit together transfer none of them.
            let terms = (charged.len() + 1) * charged.len();
            assert_eq!(
                sql.matches("octet_length(").count(),
                terms,
                "{table}: the projection guards on the row's measured total"
            );
            assert_eq!(
                sql.matches("::bigint").count(),
                terms,
                "{table}: every term of every sum is cast, so the sum answers past \
                 2^31-1 charged bytes instead of raising"
            );
        }
    }
}

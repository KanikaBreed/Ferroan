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
//   Source/OpenSim.Data.MySQL/MySQLUserProfilesData.cs
//   Source/OpenSim.Data.MySQL/Resources/UserProfiles.migrations
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IProfilesData` on the MySQL plugin: the eighteen operations of
//! `IProfilesData.cs` 37-54 against `MySQLUserProfilesData.cs` (1-1024) at the
//! pin, dispatched from [`super::store::ProfilesStore`] when the pool is a
//! MySQL one. [`super::store`] carries the SQLite half and the parts both
//! backends share — the bounds, the fill-ending rule and the clock.
//!
//! The four behaviours the row names are here, each measured at the pin
//! through `tools/profiles-oracle` and recorded in
//! [docs/found/Q34b.md](../../../../docs/found/Q34b.md): the stored email is
//! lower-cased in [`update_user_preferences`] only (929, probe P10 — the read
//! answers the stored text as it stands and the miss insert at 888 stores the
//! caller's email unchanged); a [`get_avatar_notes`] miss clears the note to
//! the empty string (521-524) where the SQLite plugin leaves the caller's;
//! [`update_picks_record`]'s upsert omits five columns on an existing row
//! (424-433 — a re-store keeps `creatoruuid`, `toppick`, `originalname`,
//! `sortorder` and `enabled`, probe P11); and [`get_avatar_picks`] lists
//! `pickuuid` as the OSD string of the stored text, unparsed (336, probe P9).
//!
//! What else differs from the SQLite plugin, all of it measured:
//!
//! * **`char(36)` is a Guid column.** MySqlConnector 2.6.2 maps a `CHAR(36)`
//!   cell to `System.Guid` under its default GuidFormat: dashed hex in either
//!   case reads as the Guid it spells and renders in the lower-case canonical
//!   form (probe: an upper-case `classifieduuid` answers lower-case), while
//!   any other text throws `FormatException: Could not parse CHAR(36) value as
//!   Guid: ...` from the reader itself, before `DBGuid.FromDB` runs. Q28b's
//!   probes on the inventory tables establish the same rule for the connector
//!   and the compact 32-hex spelling's refusal; the fill probe here records
//!   both arms on this plugin's own columns. The three classifieds uuid reads
//!   and the one records-list read carry the failure where the pin carries it:
//!   [`get_classified_info`] stops its fill at the offending column (285-287,
//!   probes P7/f2/f4/P9), [`get_classified_records`] answers the row with the
//!   zero UUID and the name it never read (106-112, whose wire form is the
//!   empty OSD map, probe P9), and [`get_user_image_assets`] returns what it
//!   collected and skips the other two queries (788-856, probe P9). The four
//!   columns are `NOT NULL` in the fixture schema, so `DBGuid.FromDB`'s NULL
//!   branch is fidelity here, not a row these tables hold.
//! * **`varchar(36)` is text.** Every other uuid column in the six tables is
//!   `varchar(36)`, which the connector hands the reader as a `String` under
//!   either Guid mode, and the plugin reads it through `UUID.TryParse`
//!   (379-382, 609-615) or a hard cast (336-337): a spelling that is not a
//!   UUID leaves the zero UUID and the read carries on, and the OpenMetaverse
//!   grammar [`super::convert::dotnet_uuid_try_parse`] carries — the one Q34a
//!   measured against the pin's conv cases — decides what parses.
//! * **The typed getters throw out of range.** `GetUInt32` at 290 refuses a
//!   negative `classifiedflags` and `GetInt16` at 292 refuses a
//!   `priceforlisting` past 32767 (both measured, probe P2), and either stop
//!   the fill the way the pin's catch does. The `(byte)` cast at 290 truncates
//!   what `GetUInt32` answers.
//! * **`UpdateClassifiedRecord`'s upsert omits four columns** (163-173): a
//!   re-store keeps `creatoruuid`, `creationdate`, `parceluuid` and `simname`
//!   (probe P11).
//! * **The preference read works.** Unlike the SQLite plugin's TB313, 873 and
//!   877 spell `?Id` on both sides: a hit reads the enum text through
//!   `bool.TryParse` and the email as stored (876-882), and a miss closes and
//!   reopens the connection and inserts the row with the two enum literals and
//!   the caller's email (883-898, measured P1), leaving the model at the
//!   caller's values.
//! * **The app-data miss cannot write.** 971-980 runs its INSERT inside the
//!   reader's `using` block without closing the connection, so the connector
//!   throws its conn-reuse refusal, the catch copies the message into `result`
//!   and the method answers false with nothing written (measured, P1; TB324).
//!   The NULL `DataKey`/`DataVal` casts at 966-967 throw on `DBNull` with the
//!   message [`super::convert::APP_DATA_NULL_CAST_FAILURE`] carries, measured
//!   identical on this connector (P4).
//! * **`SetUserAppData` carries TB316's twin** (1010, TB325): `?DataVal` binds
//!   from `props.DataKey.ToString()`.
//! * **The two deletes that agree with their binds delete** (242/253,
//!   474/484) — the SQLite classified delete's TB312 is this plugin's alone.
//! * **The enums and the publish flags store what C# binds.** `toppick` and
//!   `enabled` bind `"True"`/`"False"` (445, 456) and the `enum('true','false')`
//!   columns answer the lower-case member (P5); the miss insert's C# `bool`
//!   binds land in `binary(1)` as the bytes `0x30`/`0x31` (P1), which the
//!   text `"0"`/`"1"` [`super::store::flag`] binds store identically.
//! * **`SingleRow` truncates** (514, 601, 799, 818, 839, 961): the note,
//!   properties, preference, app-data and image-asset reads answer one row,
//!   and a creator with two ads still answers one snapshot (P3).
//!
//! The failure answers follow the store's one rule, which
//! [`super::store::ends_the_fill`] carries: a value the pin's cast or
//! conversion would have refused ends the fill or the loop and the caller's
//! value stands, a write the pin answers `false` over answers `false` here,
//! and a database failure this store reports rather than hides — the pin's
//! `result` messages are the driver's own text where they are not one of the
//! two constants above.
//!
//! The bounds are the store's, minus what the schema makes unreachable: the
//! row bound and the running byte bound stay on the two list reads and the
//! image-asset collection, but the per-row oversize flag and the single-row
//! byte bound are dropped, because every column the six tables hold is
//! declared — `varchar(255)`, `text`, `char(36)`, `int`, `enum` — and the
//! widest row any read answers is far under `profiles.row-bytes`, so a flag
//! that could never fire is dead code here where SQLite's unbounded `varchar`
//! made it live. `docs/LIMITS.md` carries the divergence.

use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::mysql::{MySqlPool, MySqlRow};
use uuid::Uuid;

use super::convert::{
    APP_DATA_CONNECTION_REUSE_FAILURE, APP_DATA_NULL_CAST_FAILURE, Cast, Cell, Convert,
    dotnet_bool_try_parse, dotnet_uuid_try_parse,
};
use super::model::{
    ClassifiedRecord, PickRecord, UserAppData, UserClassifiedAdd, UserPreferences,
    UserProfileNotes, UserProfilePick, UserProfileProperties,
};
use super::store::{
    CLASSIFIEDS, ListGuard, MAX_LIST_ROWS, StoreError, USERDATA, USERNOTES, USERPICKS, USERPROFILE,
    USERSETTINGS, ends_the_fill, epoch_seconds, flag,
};

// ---------------------------------------------------------------- reads

/// `GetClassifiedRecords` (86-126): `classifieduuid` and `name` in scan order,
/// every row added. The per-row `try` at 106-112 wraps the `classifieduuid`
/// read alone: a malformed `char(36)` throws in the connector before
/// `Convert.ToString` runs, the catch logs, and the row is still added with the
/// zero UUID and the name it never read — whose wire form is the empty OSD map
/// (probe P9), and whose record here carries the zero UUID and the empty
/// string, because the model's `String` cannot be the pin's null. A valid cell
/// reads through the connector's Guid as the lower-case canonical spelling
/// `Convert.ToString` and `UUID.TryParse` agree on. There is no outer `catch`:
/// a database failure propagates, as [`super::store::get_classified_records`]
/// reports it.
pub(super) async fn get_classified_records(
    pool: &MySqlPool,
    creator_id: Uuid,
) -> Result<Vec<ClassifiedRecord>, StoreError> {
    let sql = format!(
        "SELECT classifieduuid, name FROM {CLASSIFIEDS} WHERE creatoruuid = ? LIMIT {}",
        MAX_LIST_ROWS + 1
    );
    let mut guard = ListGuard::<ClassifiedRecord>::new();
    let mut stream = sqlx::query(&sql).bind(creator_id.to_string()).fetch(pool);
    while let Some(row) = stream.try_next().await? {
        guard.row()?;
        let (classified_uuid, name) = match char36_guid(&row, "classifieduuid") {
            Ok(uuid) => (uuid, text(&row, "name")?.unwrap_or_default()),
            // 108-112: the per-row catch leaves `Id` at the zero UUID it was
            // initialised to and `Name` at the null it was never assigned.
            Err(error) if ends_the_fill(&error) => (Uuid::nil(), String::new()),
            Err(error) => return Err(error),
        };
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

/// `GetAvatarPicks` (313-351): `pickuuid` and `name`, both through the hard
/// `(string)` cast at 336-337 and onto the OSD string **raw** — this is the
/// row's fourth named behaviour: a `pickuuid` that is not a UUID is listed as
/// the text it is, unparsed (probe P9 lists `not-a-pick` as itself). The
/// outer `catch` at 346-350 answers the rows already read, so a value the cast
/// would have refused ends the loop where it stands. Both columns are
/// `NOT NULL varchar`, so on a schema-shaped row the cast has nothing to
/// refuse and the branch is fidelity to the pin's.
pub(super) async fn get_avatar_picks(
    pool: &MySqlPool,
    avatar_id: Uuid,
) -> Result<Vec<PickRecord>, StoreError> {
    let sql = format!(
        "SELECT pickuuid, name FROM {USERPICKS} WHERE creatoruuid = ? LIMIT {}",
        MAX_LIST_ROWS + 1
    );
    let mut guard = ListGuard::<PickRecord>::new();
    let mut stream = sqlx::query(&sql).bind(avatar_id.to_string()).fetch(pool);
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

/// `GetPickInfo` (353-404): one row, filled field by field in the pin's order
/// 374-392. The four uuid columns are `varchar(36)` and read through
/// `UUID.TryParse`, so a spelling that is not a UUID leaves the zero UUID and
/// the fill carries on. `gatekeeper` at 384 is the hard cast the plugin's own
/// writes never leave NULL — the model's initialiser is the empty string — so
/// a NULL there is a row an outside writer seeded, the cast throws and the
/// fill stops with everything up to `GlobalPos` kept. `toppick` and `enabled`
/// are the enum text through `bool.TryParse`, which answers the stored
/// lower-case member. With no row the pin returns the instance it built,
/// carrying the field initialisers and nothing read.
pub(super) async fn get_pick_info(
    pool: &MySqlPool,
    avatar_id: Uuid,
    pick_id: Uuid,
) -> Result<UserProfilePick, StoreError> {
    let sql = format!("SELECT * FROM {USERPICKS} WHERE creatoruuid = ? AND pickuuid = ?");
    let Some(row) = sqlx::query(&sql)
        .bind(avatar_id.to_string())
        .bind(pick_id.to_string())
        .fetch_optional(pool)
        .await?
    else {
        return Ok(UserProfilePick::new());
    };

    let mut pick = UserProfilePick::new();
    // 370-374: the whole read sits inside one `try`, and the catch only logs,
    // so the first value the pin cannot cast ends the fill and the partially
    // filled pick is the answer.
    match fill_pick_mysql(&row, &mut pick) {
        Ok(()) => {}
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(pick)
}

/// `GetAvatarNotes` (500-535): always answers true. A hit assigns the stored
/// note through the hard cast at 519; **a miss clears the note to the empty
/// string** (521-524) — the row's second named behaviour, and the one place
/// this plugin and the SQLite plugin disagree about what a miss leaves behind:
/// SQLite's read at 481-504 leaves the caller's value standing, this one
/// overwrites it. `notes` is `NOT NULL text`, so the cast has nothing to
/// refuse on a schema-shaped row and the fill-ending branch is fidelity to
/// the pin's catch.
pub(super) async fn get_avatar_notes(
    pool: &MySqlPool,
    notes: &mut UserProfileNotes,
) -> Result<bool, StoreError> {
    let sql = format!("SELECT notes FROM {USERNOTES} WHERE useruuid = ? AND targetuuid = ?");
    let Some(row) = sqlx::query(&sql)
        .bind(notes.user_id.to_string())
        .bind(notes.target_id.to_string())
        .fetch_optional(pool)
        .await?
    else {
        // 521-524: the miss branch assigns the empty string.
        notes.notes = Some(String::new());
        return Ok(true);
    };
    match cast_text(&row, "notes") {
        Ok(value) => notes.notes = Some(value),
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(true)
}

/// `GetAvatarProperties` (588-705). On a hit it fills the eleven fields 608-618
/// in the pin's order and leaves `PublishProfile` and `PublishMature` alone —
/// the read never touches the two `binary(1)` columns. The three uuid columns
/// are `varchar(36)` and read through `UUID.TryParse`, so a spelling that is
/// not a UUID leaves the zero UUID. On a miss it resets all thirteen fields and
/// inserts the row (620-692): the Close/Open at 670-671 runs before the INSERT,
/// so unlike the app-data miss this one writes (P1 measured the row and the
/// `0x30` publish bytes). The whole method sits inside one `try` whose catch
/// answers false with the driver's message, but every column it reads is
/// `NOT NULL` and every cast total, so the only failure it can meet is a
/// database one, and this store reports that as [`StoreError`] rather than
/// hiding it behind a message it cannot reproduce.
pub(super) async fn get_avatar_properties(
    pool: &MySqlPool,
    props: &mut UserProfileProperties,
) -> Result<bool, StoreError> {
    let sql = format!("SELECT * FROM {USERPROFILE} WHERE useruuid = ?");
    let Some(row) = sqlx::query(&sql)
        .bind(props.user_id.to_string())
        .fetch_optional(pool)
        .await?
    else {
        return insert_default_profile_mysql(pool, props).await;
    };

    props.web_url = cast_text(&row, "profileURL")?;
    props.image_id = uuid_text(&row, "profileImage")?;
    props.about_text = cast_text(&row, "profileAboutText")?;
    props.first_life_image_id = uuid_text(&row, "profileFirstImage")?;
    props.first_life_text = cast_text(&row, "profileFirstText")?;
    props.partner_id = uuid_text(&row, "profilePartner")?;
    props.want_to_mask = int_cell(&row, "profileWantToMask")?.cast_int()?;
    props.want_to_text = cast_text(&row, "profileWantToText")?;
    props.skills_mask = int_cell(&row, "profileSkillsMask")?.cast_int()?;
    props.skills_text = cast_text(&row, "profileSkillsText")?;
    props.language = cast_text(&row, "profileLanguages")?;
    Ok(true)
}

/// `GetClassifiedInfo` (266-309): always answers true, never writes `result`
/// and does not reassign `ClassifiedId`, which stays the caller's. The fill at
/// 284-297 stops at the first value the pin would have refused: the three
/// `char(36)` uuid columns through the connector's Guid rule, `classifiedflags`
/// through `GetUInt32` (290, a negative throws, probe P2), `category` through
/// `Convert.ToInt32` of its text and `priceforlisting` through `GetInt16` (292,
/// past 32767 throws, probe P2). Probes P7, f2, f4 and P9 each stopped the
/// fill at exactly one column and kept everything before it, which is what
/// [`ends_the_fill`] answers here.
pub(super) async fn get_classified_info(
    pool: &MySqlPool,
    ad: &mut UserClassifiedAdd,
) -> Result<bool, StoreError> {
    let sql = format!("SELECT * FROM {CLASSIFIEDS} WHERE classifieduuid = ?");
    let Some(row) = sqlx::query(&sql)
        .bind(ad.classified_id.to_string())
        .fetch_optional(pool)
        .await?
    else {
        return Ok(true);
    };

    match fill_classified_mysql(&row, ad) {
        Ok(()) => {}
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(true)
}

/// `GetUserAppData` (947-994). A key the table holds reads back through the two
/// hard casts at 966-967, and `DataKey` and `DataVal` are the two nullable
/// columns in the six tables, so a SQL NULL there is the one cast failure this
/// read can meet: the throw, the catch at 987-992, the message into `result`
/// and false — the message [`super::convert::APP_DATA_NULL_CAST_FAILURE`]
/// carries, measured identical on this connector (P4). A key it does not answer
/// false with the conn-reuse refusal, because the miss branch at 969-981 runs
/// its INSERT inside the reader's `using` block without closing the
/// connection, the connector throws, and nothing is written (P1 measured the
/// message and the empty table; TB324).
pub(super) async fn get_user_app_data(
    pool: &MySqlPool,
    props: &mut UserAppData,
    result: &mut String,
) -> Result<bool, StoreError> {
    let sql = format!("SELECT DataKey, DataVal FROM {USERDATA} WHERE UserId = ? AND TagId = ?");
    let Some(row) = sqlx::query(&sql)
        .bind(&props.user_id)
        .bind(&props.tag_id)
        .fetch_optional(pool)
        .await?
    else {
        *result = APP_DATA_CONNECTION_REUSE_FAILURE.to_string();
        return Ok(false);
    };
    // 966 then 967, both inside the `try` whose catch at 987-992 answers
    // false with the exception's own message, so a NULL in either column is
    // the pin's refusal and not a database failure. `DataKey` keeps what 966
    // gave it when 967 is the one that throws.
    // Only the cast is reproducible as the pin's answer: `cast_text` answers
    // a `Cast` for the SQL NULL. Anything else `try_get` surfaces is a
    // database failure, and this store reports it rather than hides it — the
    // rule the preferences read documents for its own decode failures; the
    // pin's catch would answer those with the driver's message, which nothing
    // here reproduces.
    match cast_text(&row, "DataKey") {
        Ok(value) => props.data_key = value,
        Err(StoreError::Cast(_)) => {
            *result = APP_DATA_NULL_CAST_FAILURE.to_string();
            return Ok(false);
        }
        Err(error) => return Err(error),
    }
    match cast_text(&row, "DataVal") {
        Ok(value) => props.data_val = value,
        Err(StoreError::Cast(_)) => {
            *result = APP_DATA_NULL_CAST_FAILURE.to_string();
            return Ok(false);
        }
        Err(error) => return Err(error),
    }
    Ok(true)
}

/// `GetUserImageAssets` (782-859): one snapshot from `classifieds`, one from
/// `userpicks` and the two profile images, each an OSD string. All three
/// queries sit inside the pin's single `try`, so a failure in the first skips
/// the other two and the answer is what was collected — probe P9 seeded a
/// malformed `char(36)` snapshotuuid on the first classifieds row and the
/// answer was empty even though the same creator had a pick with a valid one.
/// The classifieds cell reads through the connector's Guid and renders in the
/// lower-case canonical form; the `varchar(36)` cells of the other two queries
/// read raw through `.ToString()`, unparsed (805, 824, 845-846).
pub(super) async fn get_user_image_assets(
    pool: &MySqlPool,
    avatar_id: Uuid,
) -> Result<Vec<String>, StoreError> {
    let id = avatar_id.to_string();
    let mut guard = ListGuard::<String>::new();
    match collect_image_assets_mysql(pool, &id, &mut guard).await {
        Ok(()) => {}
        Err(error) if ends_the_fill(&error) => {}
        Err(error) => return Err(error),
    }
    Ok(guard.into_items())
}

/// `GetUserPreferences` (862-911) — the read that works, unlike the SQLite
/// plugin's TB313: 873 and 877 spell `?Id` on both sides. A hit reads the two
/// enum columns through `bool.TryParse` and the email as stored (876-882);
/// every column is `NOT NULL`, so the pin's catch has nothing deterministic to
/// swallow and a decode failure is reported. A miss closes and reopens the
/// connection and inserts the row with the two enum literals and **the
/// caller's email unchanged** (883-898 — the lower-casing at 929 belongs to the
/// write alone, probe P10), leaving the model at the caller's values.
pub(super) async fn get_user_preferences(
    pool: &MySqlPool,
    pref: &mut UserPreferences,
    _result: &mut String,
) -> Result<bool, StoreError> {
    let sql = format!("SELECT imviaemail, visible, email FROM {USERSETTINGS} WHERE useruuid = ?");
    let Some(row) = sqlx::query(&sql)
        .bind(pref.user_id.to_string())
        .fetch_optional(pool)
        .await?
    else {
        let insert = format!(
            "INSERT INTO {USERSETTINGS} (useruuid, imviaemail, visible, email) \
             VALUES (?, 'false', 'false', ?)"
        );
        run_bound(
            pool,
            &insert,
            &[pref.user_id.to_string(), pref.email.clone()],
        )
        .await?;
        return Ok(true);
    };

    pref.im_via_email = dotnet_bool_try_parse(&cast_text(&row, "imviaemail")?).unwrap_or(false);
    pref.visible = dotnet_bool_try_parse(&cast_text(&row, "visible")?).unwrap_or(false);
    pref.email = cast_text(&row, "email")?;
    Ok(true)
}

// --------------------------------------------------------------- writes

/// `UpdateClassifiedRecord` (128-238). The two text defaults (176-179), the
/// seven-day and 365-day expiries and the clock overwrite (181-201) are the
/// SQLite plugin's, measured line for line. The upsert's UPDATE clause (163-173)
/// names ten columns and **omits `creatoruuid`, `creationdate`, `parceluuid`
/// and `simname`**, so a re-store keeps those four (probe P11), and it re-binds
/// the same values — in positional sqlx that is binding them a second time in
/// the clause's order. Every value binds as text, as the pin's fifteen
/// `.ToString()` calls do, and the schema's declared types convert. The pin's
/// catch copies the driver's message into `result` and answers false; Ferroan
/// reports the failure instead, the same call [`super::store`] makes.
pub(super) async fn update_classified_record(
    pool: &MySqlPool,
    ad: &mut UserClassifiedAdd,
    // The wall clock the store's pin (or the local clock) gives, read once per
    // write as the pin's `DateTime.Now` at 188 is read once.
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
    // 188-199: seven days when the flags are exactly 2, otherwise 365.
    let days = if ad.flags == 2 { 7 } else { 365 };
    let expiration = now + chrono::Duration::days(i64::from(days));
    ad.creation_date = epoch_seconds(now, epoch);
    ad.expiration_date = epoch_seconds(expiration, epoch);

    let sql = format!(
        "INSERT INTO {CLASSIFIEDS} (`classifieduuid`, `creatoruuid`, `creationdate`, \
         `expirationdate`, `category`, `name`, `description`, `parceluuid`, `parentestate`, \
         `snapshotuuid`, `simname`, `posglobal`, `parcelname`, `classifiedflags`, \
         `priceforlisting`) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE category = ?, expirationdate = ?, name = ?, \
         description = ?, parentestate = ?, posglobal = ?, parcelname = ?, \
         classifiedflags = ?, priceforlisting = ?, snapshotuuid = ?"
    );
    let values = [
        ad.classified_id.to_string(),
        ad.creator_id.to_string(),
        ad.creation_date.to_string(),
        ad.expiration_date.to_string(),
        ad.category.to_string(),
        ad.name.clone(),
        ad.description.clone(),
        ad.parcel_id.to_string(),
        ad.parent_estate.to_string(),
        ad.snapshot_id.to_string(),
        ad.sim_name.clone(),
        ad.global_pos.clone(),
        ad.parcel_name.clone(),
        ad.flags.to_string(),
        ad.price.to_string(),
        // 163-173: the UPDATE clause's ten columns, in its order.
        ad.category.to_string(),
        ad.expiration_date.to_string(),
        ad.name.clone(),
        ad.description.clone(),
        ad.parent_estate.to_string(),
        ad.global_pos.clone(),
        ad.parcel_name.clone(),
        ad.flags.to_string(),
        ad.price.to_string(),
        ad.snapshot_id.to_string(),
    ];
    run_bound(pool, &sql, &values).await?;
    Ok(true)
}

/// `DeleteClassifiedRecord` (240-264): the delete that works on this plugin —
/// 242 spells `?recordId` and 253 binds `?recordId`, so unlike SQLite's
/// TB312 the row goes. The catch answers false and writes no `result`.
pub(super) async fn delete_classified_record(
    pool: &MySqlPool,
    record_id: Uuid,
) -> Result<bool, StoreError> {
    let sql = format!("DELETE FROM {CLASSIFIEDS} WHERE classifieduuid = ?");
    match run_bound(pool, &sql, &[record_id.to_string()]).await {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdatePicksRecord` (406-469). The positional INSERT (409) names no
/// columns, so the fourteen values go in the table's order, and the UPDATE
/// clause (424-433) names nine and **omits `creatoruuid`, `toppick`,
/// `originalname`, `sortorder` and `enabled`** — the row's third named
/// behaviour: a re-store keeps those five (probe P11 measured all five and the
/// nine that move). `toppick` and `enabled` bind the C# `bool`'s `"True"` /
/// `"False"` spelling (445, 456) and the enum columns answer the lower-case
/// member (P5) — this plugin has none of SQLite's TB311, because the column is
/// an enum and not an integer the failed `int.TryParse` would zero. The `user`
/// column carries the parcel name (450), and the gatekeeper binds as the
/// string it is, the model's initialiser keeping the plugin's own writes off
/// NULL. The catch answers false and writes no `result`.
pub(super) async fn update_picks_record(
    pool: &MySqlPool,
    pick: &UserProfilePick,
) -> Result<bool, StoreError> {
    let sql = format!(
        "INSERT INTO {USERPICKS} VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE parceluuid = ?, name = ?, description = ?, user = ?, \
         simname = ?, snapshotuuid = ?, pickuuid = ?, posglobal = ?, gatekeeper = ?"
    );
    let values = [
        pick.pick_id.to_string(),
        pick.creator_id.to_string(),
        // 445: the C# `bool`'s `ToString()` spelling, which the enum column
        // answers in its lower-case member (P5 measured the stored 'true').
        bool_text(pick.top_pick),
        pick.parcel_id.to_string(),
        pick.name.clone(),
        pick.desc.clone(),
        pick.snapshot_id.to_string(),
        // 450: the `user` column is the parcel name.
        pick.parcel_name.clone(),
        pick.original_name.clone(),
        pick.sim_name.clone(),
        pick.global_pos.clone(),
        pick.sort_order.to_string(),
        // 456: the same spelling for `enabled`.
        bool_text(pick.enabled),
        pick.gatekeeper.clone(),
        // 424-433: the UPDATE clause's nine columns, in its order.
        pick.parcel_id.to_string(),
        pick.name.clone(),
        pick.desc.clone(),
        pick.parcel_name.clone(),
        pick.sim_name.clone(),
        pick.snapshot_id.to_string(),
        pick.pick_id.to_string(),
        pick.global_pos.clone(),
        pick.gatekeeper.clone(),
    ];
    match run_bound(pool, &sql, &values).await {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `DeletePicksRecord` (471-496): the statement and its bind agree, so the
/// delete runs; the catch answers false.
pub(super) async fn delete_picks_record(
    pool: &MySqlPool,
    pick_id: Uuid,
) -> Result<bool, StoreError> {
    let sql = format!("DELETE FROM {USERPICKS} WHERE pickuuid = ?");
    match run_bound(pool, &sql, &[pick_id.to_string()]).await {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdateAvatarNotes` (537-584): `string.IsNullOrEmpty` at 542 sends a null
/// or empty note down the DELETE, and anything else down the positional INSERT
/// (550) whose UPDATE clause re-binds the note — four positional binds in the
/// statement's order. The catch answers false and writes no `result`.
pub(super) async fn update_avatar_notes(
    pool: &MySqlPool,
    note: &UserProfileNotes,
) -> Result<bool, StoreError> {
    let empty = note.notes.as_deref().unwrap_or("").is_empty();
    let outcome = if empty {
        let sql = format!("DELETE FROM {USERNOTES} WHERE useruuid = ? AND targetuuid = ?");
        run_bound(
            pool,
            &sql,
            &[note.user_id.to_string(), note.target_id.to_string()],
        )
        .await
    } else {
        let value = note.notes.clone().unwrap_or_default();
        let sql =
            format!("INSERT INTO {USERNOTES} VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE notes = ?");
        run_bound(
            pool,
            &sql,
            &[
                note.user_id.to_string(),
                note.target_id.to_string(),
                value.clone(),
                value,
            ],
        )
        .await
    };
    match outcome {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdateAvatarProperties` (707-740): an UPDATE of the five profile fields.
/// It matches no row when the profile does not exist yet, and the pin answers
/// true over a write that never landed; the catch answers false and writes no
/// `result`.
pub(super) async fn update_avatar_properties(
    pool: &MySqlPool,
    props: &UserProfileProperties,
) -> Result<bool, StoreError> {
    let sql = format!(
        "UPDATE {USERPROFILE} SET profileURL = ?, profileImage = ?, profileAboutText = ?, \
         profileFirstImage = ?, profileFirstText = ? WHERE useruuid = ?"
    );
    let values = [
        props.web_url.clone(),
        props.image_id.to_string(),
        props.about_text.clone(),
        props.first_life_image_id.to_string(),
        props.first_life_text.clone(),
        props.user_id.to_string(),
    ];
    match run_bound(pool, &sql, &values).await {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    }
}

/// `UpdateAvatarInterests` (744-779): an UPDATE of the five interest fields,
/// the two masks bound as the ints they are (762, 764) — the decimal text lands
/// in the `int` columns the same. The pin's catch writes its message into
/// `result`; that message is the driver's own text, and this store reports the
/// failure instead, as [`super::store`] does for the SQLite plugin.
pub(super) async fn update_avatar_interests(
    pool: &MySqlPool,
    up: &UserProfileProperties,
) -> Result<bool, StoreError> {
    let sql = format!(
        "UPDATE {USERPROFILE} SET profileWantToMask = ?, profileWantToText = ?, \
         profileSkillsMask = ?, profileSkillsText = ?, profileLanguages = ? \
         WHERE useruuid = ?"
    );
    let values = [
        up.want_to_mask.to_string(),
        up.want_to_text.clone(),
        up.skills_mask.to_string(),
        up.skills_text.clone(),
        up.language.clone(),
        up.user_id.to_string(),
    ];
    run_bound(pool, &sql, &values).await?;
    Ok(true)
}

/// `UpdateUserPreferences` (913-943): an UPDATE, so it stores nothing when no
/// `usersettings` row exists (P5 measured the update answering true over zero
/// rows), and the only insert on this backend that would create one is the
/// preference read's miss. The three binds carry the row's first named
/// behaviour: 926-927 bind the C# `bool`'s lower-cased `"true"` / `"false"`
/// into the enum columns, and **929 lower-cases the stored email** (probe P10:
/// the write stores the lower-cased address while the model keeps the
/// caller's casing and the read answers the stored text as it stands; the L
/// phase measures it on a non-ASCII address the two lower-casings agree on).
/// The pin's production run lower-cases under en-US — `ProcessSetupService`
/// sets both cultures at startup — and .NET's `ToLower()` and Rust's
/// `to_lowercase` disagree on exactly two measured inputs, U+0130 and a
/// word-final sigma; `docs/found/Q34b.md`'s review round records the
/// measurement, and D216 in `docs/DECISIONS.md` settles keeping Unicode's
/// lowercase mapping. The pin's catch writes its message into `result`; this
/// store reports the failure instead.
pub(super) async fn update_user_preferences(
    pool: &MySqlPool,
    pref: &UserPreferences,
) -> Result<bool, StoreError> {
    let sql = format!(
        "UPDATE {USERSETTINGS} SET imviaemail = ?, visible = ?, email = ? \
         WHERE useruuid = ?"
    );
    let values = [
        enum_text(pref.im_via_email).to_string(),
        enum_text(pref.visible).to_string(),
        // 929's `ToLower()` under the pin's en-US; the two measured
        // divergences from Unicode's lowercase are D216, recorded in
        // docs/found/Q34b.md.
        pref.email.to_lowercase(),
        pref.user_id.to_string(),
    ];
    run_bound(pool, &sql, &values).await?;
    Ok(true)
}

/// `SetUserAppData` (996-1023): an UPDATE that can only ever match a row
/// nothing on this backend writes — the app-data miss cannot insert (TB324) —
/// and **1010 binds `?DataVal` from `props.DataKey.ToString()`**, TB316's twin
/// on this plugin (TB325). `UserProfilesService.cs` 251-254 stubs the method,
/// so the defect is dead today; the store reproduces it anyway, because the
/// cross-read covers all eighteen operations and a seeded row makes the loss
/// observable. The catch answers false and writes no `result`.
pub(super) async fn set_user_app_data(
    pool: &MySqlPool,
    props: &UserAppData,
) -> Result<bool, StoreError> {
    let sql = format!(
        "UPDATE {USERDATA} SET TagId = ?, DataKey = ?, DataVal = ? \
         WHERE UserId = ? AND TagId = ?"
    );
    let values = [
        props.tag_id.clone(),
        props.data_key.clone(),
        // 1010: `props.DataKey`, not `props.DataVal`.
        props.data_key.clone(),
        props.user_id.clone(),
        props.tag_id.clone(),
    ];
    match run_bound(pool, &sql, &values).await {
        Ok(()) => Ok(true),
        Err(_) => Ok(false),
    }
}

// -------------------------------------------------------------- private

/// The miss path of `GetAvatarProperties` (620-692): reset every field, then
/// insert the row. The pin binds the two publish flags as C# `bool`s and the
/// two masks as `int`s; the driver stores a `bool` in a `binary(1)` column as
/// the byte `0x30` or `0x31` (P1 measured `HEX(profileAllowPublish)` = 30),
/// which the text `"0"`/`"1"` [`flag`] binds store identically, and the
/// decimal text lands in the `int` columns the same. The Close/Open at 670-671
/// runs before the command, so this INSERT writes where the app-data miss's
/// cannot (TB324).
async fn insert_default_profile_mysql(
    pool: &MySqlPool,
    props: &mut UserProfileProperties,
) -> Result<bool, StoreError> {
    *props = UserProfileProperties {
        user_id: props.user_id,
        ..UserProfileProperties::new()
    };

    let sql = format!(
        "INSERT INTO {USERPROFILE} (useruuid, profilePartner, profileAllowPublish, \
         profileMaturePublish, profileURL, profileWantToMask, profileWantToText, \
         profileSkillsMask, profileSkillsText, profileLanguages, profileImage, \
         profileAboutText, profileFirstImage, profileFirstText) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    );
    let values = [
        props.user_id.to_string(),
        props.partner_id.to_string(),
        flag(props.publish_profile),
        flag(props.publish_mature),
        props.web_url.clone(),
        props.want_to_mask.to_string(),
        props.want_to_text.clone(),
        props.skills_mask.to_string(),
        props.skills_text.clone(),
        props.language.clone(),
        props.image_id.to_string(),
        props.about_text.clone(),
        props.first_life_image_id.to_string(),
        props.first_life_text.clone(),
    ];
    run_bound(pool, &sql, &values).await?;
    Ok(true)
}

/// The three queries of `GetUserImageAssets` 792-852, in the pin's order, with
/// the row bound and the running byte total charged across all of them. Each
/// query is `SingleRow`, so each answers at most one row (P3: a creator with
/// two ads still answers one snapshot), and the per-row oversize flag and the
/// single-row byte bound are dropped — the three columns are `char(36)` and
/// `varchar(36)`, so no row these queries answer approaches
/// `profiles.row-bytes`.
async fn collect_image_assets_mysql(
    pool: &MySqlPool,
    id: &str,
    guard: &mut ListGuard<String>,
) -> Result<(), StoreError> {
    // 795-812: classifieds. The Guid cell renders through `.ToString()` at
    // 805 in the lower-case canonical form; malformed text throws in the
    // connector and the outer catch answers what was collected, which at the
    // first query is nothing (P9).
    let classifieds =
        format!("SELECT snapshotuuid FROM {CLASSIFIEDS} WHERE creatoruuid = ? LIMIT 1");
    if let Some(row) = sqlx::query(&classifieds)
        .bind(id)
        .fetch_optional(pool)
        .await?
    {
        guard.row()?;
        let snapshot = char36_guid(&row, "snapshotuuid")?.to_string();
        guard.keep(snapshot.len(), snapshot)?;
    }

    // 814-831: userpicks. The `varchar(36)` cell reads raw at 824 — no parse,
    // so any stored text passes through as itself.
    let picks = format!("SELECT snapshotuuid FROM {USERPICKS} WHERE creatoruuid = ? LIMIT 1");
    if let Some(row) = sqlx::query(&picks).bind(id).fetch_optional(pool).await? {
        guard.row()?;
        let snapshot = text(&row, "snapshotuuid")?.unwrap_or_default();
        guard.keep(snapshot.len(), snapshot)?;
    }

    // 833-852: userprofile, both images raw at 845-846.
    let profile = format!(
        "SELECT profileImage, profileFirstImage FROM {USERPROFILE} WHERE useruuid = ? LIMIT 1"
    );
    if let Some(row) = sqlx::query(&profile).bind(id).fetch_optional(pool).await? {
        guard.row()?;
        let image = text(&row, "profileImage")?.unwrap_or_default();
        let first = text(&row, "profileFirstImage")?.unwrap_or_default();
        let bytes = image.len() + first.len();
        guard.keep(bytes, image)?;
        guard.keep(0, first)?;
    }

    Ok(())
}

/// `GetPickInfo` 374-392, in the pin's order. Every uuid column is
/// `varchar(36)`, so the reads are `UUID.TryParse` on text — a spelling that
/// is not a UUID leaves the zero UUID — and every cast is of a `NOT NULL`
/// column except `gatekeeper`, whose NULL is the one throw this fill can meet
/// from a row an outside writer seeded.
fn fill_pick_mysql(row: &MySqlRow, pick: &mut UserProfilePick) -> Result<(), StoreError> {
    // 374-377: the description fallback.
    let description = cast_text(row, "description")?;
    let description = if description.is_empty() {
        "No description given.".to_string()
    } else {
        description
    };
    // 379-382: `UUID.TryParse` leaves the zero UUID on text that is not one.
    pick.pick_id = uuid_text(row, "pickuuid")?;
    pick.creator_id = uuid_text(row, "creatoruuid")?;
    pick.parcel_id = uuid_text(row, "parceluuid")?;
    pick.snapshot_id = uuid_text(row, "snapshotuuid")?;
    // 383-384: posglobal, then the gatekeeper the plugin never leaves NULL.
    pick.global_pos = cast_text(row, "posglobal")?;
    pick.gatekeeper = cast_text(row, "gatekeeper")?;
    // 385-386: `bool.TryParse` on the enum text.
    pick.top_pick = dotnet_bool_try_parse(&cast_text(row, "toppick")?).unwrap_or(false);
    pick.enabled = dotnet_bool_try_parse(&cast_text(row, "enabled")?).unwrap_or(false);
    pick.name = cast_text(row, "name")?;
    pick.desc = description;
    // 389: the `user` column carries the parcel name, as 450 wrote it.
    pick.parcel_name = cast_text(row, "user")?;
    pick.original_name = cast_text(row, "originalname")?;
    pick.sim_name = cast_text(row, "simname")?;
    // 392: the `(int)` unbox of the `Int32` cell.
    pick.sort_order = int_cell(row, "sortorder")?.cast_int()?;
    Ok(())
}

/// `GetClassifiedInfo` 284-297, in the pin's order. The three uuid columns are
/// `char(36)`: the connector reads them as Guids and throws on text that is
/// not dashed hex, which is the [`StoreError::Cast`] that ends the fill where
/// the pin's `FormatException` stopped it (probes P7, f2, f4, P9). 290 is
/// `GetUInt32` and then the `(byte)` truncation, 291 `Convert.ToInt32` of the
/// `varchar` category text, 292 `GetInt16` — each throw measured (P2) and each
/// ending the fill here.
fn fill_classified_mysql(row: &MySqlRow, ad: &mut UserClassifiedAdd) -> Result<(), StoreError> {
    ad.creator_id = char36_guid(row, "creatoruuid")?;
    ad.parcel_id = char36_guid(row, "parceluuid")?;
    ad.snapshot_id = char36_guid(row, "snapshotuuid")?;
    ad.creation_date = int_cell(row, "creationdate")?.convert_to_int32()?;
    ad.expiration_date = int_cell(row, "expirationdate")?.convert_to_int32()?;
    ad.parent_estate = int_cell(row, "parentestate")?.convert_to_int32()?;
    let flags = get_uint32(row, "classifiedflags")?;
    ad.flags = (flags & 0xff) as u8;
    ad.category = text_cell(row, "category")?.convert_to_int32()?;
    ad.price = i32::from(get_int16(row, "priceforlisting")?);
    ad.name = cast_text(row, "name")?;
    ad.description = cast_text(row, "description")?;
    ad.sim_name = cast_text(row, "simname")?;
    ad.global_pos = cast_text(row, "posglobal")?;
    ad.parcel_name = cast_text(row, "parcelname")?;
    Ok(())
}

/// `GetAvatarPicks` 336-337, in the pin's order: both cells through the hard
/// `(string)` cast, raw onto the OSD string.
fn pick_strings(row: &MySqlRow) -> Result<(String, String), StoreError> {
    let pick_uuid = cast_text(row, "pickuuid")?;
    let name = cast_text(row, "name")?;
    Ok((pick_uuid, name))
}

/// A `varchar`, `char`, `text` or `enum` column's value. MySqlConnector 2.6.2
/// materialises every one of them as `System.String` — the fill probe's cell
/// types and `dump-mysql`'s CLR record both say so — except a `char(36)`,
/// whose Guid arm [`char36_guid`] carries; a SQL NULL is the driver's
/// `DBNull` and stays one here.
fn text(row: &MySqlRow, column: &str) -> Result<Option<String>, StoreError> {
    Ok(row.try_get::<Option<String>, _>(column)?)
}

/// The pin's hard `(string)` cast: only text survives it, and a SQL NULL
/// throws `InvalidCastException` with the message
/// [`super::convert::APP_DATA_NULL_CAST_FAILURE`] carries.
fn cast_text(row: &MySqlRow, column: &str) -> Result<String, StoreError> {
    match text(row, column)? {
        Some(value) => Ok(value),
        None => Err(StoreError::Cast(Cast::InvalidCast)),
    }
}

/// `DBGuid.FromDB` on a `char(36)` column — the connector's Guid arm. Dashed
/// hex in either case reads as the Guid it spells (probe: an upper-case cell
/// answers the lower-case canonical form); any other text, the compact 32-hex
/// spelling included (Q28b probed the refusal on the inventory's own
/// `char(36)` columns), throws in the connector before `FromDB` runs, and the
/// [`StoreError::Cast`] here is what [`ends_the_fill`] carries into each
/// operation's own answer. A SQL NULL never reaches the Guid reader and reads
/// as the zero UUID (`DBGuids.cs` 44-45); the fixture schema makes every
/// `char(36)` column this store reads `NOT NULL`, so that branch is fidelity
/// and not a row these tables hold.
fn char36_guid(row: &MySqlRow, column: &str) -> Result<Uuid, StoreError> {
    let Some(value) = text(row, column)? else {
        return Ok(Uuid::nil());
    };
    if !is_dashed_hex36(&value) {
        return Err(StoreError::Cast(Cast::InvalidCast));
    }
    match Uuid::parse_str(&value) {
        Ok(uuid) => Ok(uuid),
        Err(_) => Err(StoreError::Cast(Cast::InvalidCast)),
    }
}

/// The dashed-36 shape the connector's `CHAR(36)` Guid reader takes: 36
/// characters, hyphens at 8, 13, 18 and 23, hex digits elsewhere in either
/// case. The compact spelling is refused here and by the reader alike, while
/// the `varchar(36)` columns answer it through
/// [`dotnet_uuid_try_parse`] — the two grammars are not the same and each
/// column class gets its own.
fn is_dashed_hex36(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
}

/// `UUID.TryParse((string)reader[column], out id)` on a `varchar(36)` column:
/// the connector hands the reader a string under either Guid mode, and text
/// that is not a UUID leaves the zero UUID with the fill carrying on (379-382,
/// 609-615). The grammar is the OpenMetaverse one
/// [`dotnet_uuid_try_parse`] carries, measured against the pin's conv cases in
/// Q34a — the compact 32-hex spelling parses here, unlike at a `char(36)`.
fn uuid_text(row: &MySqlRow, column: &str) -> Result<Uuid, StoreError> {
    let value = cast_text(row, column)?;
    Ok(dotnet_uuid_try_parse(&value).unwrap_or_default())
}

/// An `int` column, which the driver materialises as `Int32` (the fill probe's
/// cell types) and which `Cell` carries so the pin's `Convert.ToInt32` arms in
/// [`super::convert`] are the ones that decide.
fn int_cell(row: &MySqlRow, column: &str) -> Result<Cell, StoreError> {
    Ok(match row.try_get::<Option<i64>, _>(column)? {
        Some(value) => Cell::Int(value),
        None => Cell::Null,
    })
}

/// A `varchar` column through [`Cell`], for the `Convert.ToInt32` at 291: the
/// driver gives text, and the conversion parses it with the grammar
/// `int.TryParse` has.
fn text_cell(row: &MySqlRow, column: &str) -> Result<Cell, StoreError> {
    Ok(match text(row, column)? {
        Some(value) => Cell::Text(value),
        None => Cell::Null,
    })
}

/// `reader.GetUInt32(column)` (290): the typed getter refuses a value outside
/// `u32`, and a negative `classifiedflags` stops the fill there (P2's second
/// row, measured). A SQL NULL throws the same way the getter throws on
/// `DBNull`; the column is `NOT NULL`, so the branch is fidelity.
fn get_uint32(row: &MySqlRow, column: &str) -> Result<u32, StoreError> {
    match row.try_get::<Option<i64>, _>(column)? {
        Some(value) => u32::try_from(value).map_err(|_| StoreError::Number(Convert::Overflow)),
        None => Err(StoreError::Cast(Cast::InvalidCast)),
    }
}

/// `reader.GetInt16(column)` (292): a `priceforlisting` past 32767 throws and
/// stops the fill (P2's first row, measured — the capture's 40000-price ad is
/// this throw on the SQLite plugin's `Convert.ToInt16`).
fn get_int16(row: &MySqlRow, column: &str) -> Result<i16, StoreError> {
    match row.try_get::<Option<i64>, _>(column)? {
        Some(value) => i16::try_from(value).map_err(|_| StoreError::Number(Convert::Overflow)),
        None => Err(StoreError::Cast(Cast::InvalidCast)),
    }
}

/// The C# `bool`'s lower-cased `ToString()` (926-927): the enum member the
/// column stores.
fn enum_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

/// The C# `bool`'s `ToString()` (445, 456): `"True"` or `"False"`, the
/// capitalised spelling the enum columns also answer in their lower-case
/// member. Rust's own `bool::to_string` gives the lower-case text, which lands
/// in the same member, but the pin binds the capital one and the bind text is
/// what the dump comparison sees on the wire before the server coerces it.
fn bool_text(value: bool) -> String {
    if value {
        "True".to_string()
    } else {
        "False".to_string()
    }
}

/// Run one statement with every value bound as text, which is what the pin's
/// `AddWithValue(name, value.ToString())` calls do; the schema's declared
/// types convert the numeric and boolean text the way they convert the
/// driver's own.
async fn run_bound(pool: &MySqlPool, sql: &str, values: &[String]) -> Result<(), sqlx::Error> {
    let mut query = sqlx::query(sql);
    for value in values {
        query = query.bind(value);
    }
    query.execute(pool).await.map(|_| ())
}

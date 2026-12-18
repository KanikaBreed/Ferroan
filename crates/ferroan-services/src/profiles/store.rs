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
//   Source/OpenSim.Data.SQLite/SQLiteUserProfilesData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IProfilesData`, dispatched on the pool's backend.
//!
//! The eighteen operations of `IProfilesData.cs` 37-54, in the order the
//! interface declares them. A MySQL pool runs [`super::store_mysql`], which
//! follows `MySQLUserProfilesData.cs`; a PostgreSQL pool runs
//! [`super::store_pgsql`], which follows `PGSQLUserProfilesData.cs`; a SQLite
//! pool runs the bodies below, which follow `SQLiteUserProfilesData.cs` at the
//! line each comment names.
//! The five defects the row names are reproduced rather
//! than corrected, and each has a row in
//! [TRANQUILLITY_BUGS.md](../../../../docs/TRANQUILLITY_BUGS.md): the pick flags
//! written as 0 (415-418, TB311), the classified delete that never binds (223
//! against 230, TB312), the preference read that always throws (774-776 against
//! 785, TB313), and the two insert fallbacks that never assign `CommandText`
//! (797-806 and 847-861, TB314 and TB315). A sixth was found in the same file
//! and gets its own row: `SetUserAppData` 894 binds `DataVal` from `DataKey`
//! (TB316), which nothing on this backend can reach today; its MySQL twin at
//! 1010 gets TB325, and the MySQL app-data miss's conn-reuse refusal gets
//! TB324. Each SQLite-only defect below is exactly that on the MySQL plugin,
//! whose lines [`super::store_mysql`] names.
//!
//! The store has **no realm**. `UserProfilesServiceBase.cs` 77 reads `Realm`
//! from the section and 80 passes only the connection string to
//! `LoadPlugin<IProfilesData>`, and all three plugins take a one-argument
//! constructor with the six table names fixed. A configured `Realm` is read and
//! dropped, which differs from `GridUser` and `AgentPrefs`, where the realm
//! names the table.
//!
//! Four things about the pinned driver and runtime decide how a column is read,
//! and [`super::convert`] carries each of them, measured by running .NET at the
//! pin rather than read out of a source that is not in it:
//!
//! * `System.Data.SQLite` picks the CLR type from the *declared* column type,
//!   not from the stored value: `char`, `varchar` and `text` give a `String`,
//!   `int` and its variants give an `Int32`, and `binary(1)` gives a `Byte[]`.
//!   [`text_cell`] and [`int_cell`] ask for the declared type. A BLOB in one of
//!   those text columns is measured to be a `String` there, and sqlx asks for
//!   the stored type, so [`text_cell`] and [`any_cell`] read the bytes for
//!   either class and decode them the way the driver does; the read carries on.
//! * `(string)x.ToString()` at 358-359, 927, 941, 957-958 is a cast of the
//!   *text*, because member access binds tighter than the cast, and so never
//!   throws on an integer column. The bare `(string)x` casts at 348-357 and
//!   360-365 do throw on a value that is not text.
//! * `CommandBehavior.SingleRow` really does truncate: `GetUserImageAssets` 923
//!   reads its `classifieds` query with `while`, and a creator with two ads
//!   still answers one snapshot.
//! * A SQL NULL is `DBNull`, so `(string)` on it throws and `Convert.ToString`
//!   on it gives the empty string.
//!
//! Ferroan bounds what a read keeps. A list read is charged against
//! `profiles.rows` and `profiles.row-bytes`; a single-row read is charged
//! against `profiles.row-bytes` over the text columns it decodes, before any of
//! them is copied into an owned string. The pin reads every row and every column
//! at whatever size the tables hold, so each of these is a Ferroan refusal the
//! pin does not have.
//!
//! Four of the pin's reads put their whole body inside a `try` whose catch only
//! logs: `GetPickInfo` 370-374, `GetClassifiedInfo` 281-285, `GetAvatarNotes`
//! 499-503 and `GetUserImageAssets` 963-967. This store does the same for a
//! value it cannot cast or convert — the fill stops, the caller's value stands,
//! and the method answers what the pin answers, which is what [`ends_the_fill`]
//! decides. `GetAvatarProperties` 551-659 is the one read whose only `try` wraps
//! `ExecuteReader` at 567, so its field reads and its insert propagate there and
//! propagate here.
//!
//! A query that never ran is not a value the plugin could not read, and is
//! reported as a [`StoreError`] rather than logged: a pool that timed out or a
//! table that is missing is a failure the caller has to see, and the pin's log
//! line is not something this store can reproduce. The two messages the pin
//! produces deterministically are reproduced exactly: the preference read and
//! the app-data miss, which are the only two `result` out-parameters below.

use ferroan_db::{Backend, Pool};
use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::mysql::MySqlPool;
use sqlx::sqlite::{SqlitePool, SqliteRow};
use uuid::Uuid;

use super::convert::{
    APP_DATA_INSERT_FAILURE, APP_DATA_NULL_CAST_FAILURE, Cell, Convert, PREFERENCE_READ_FAILURE,
    dotnet_bool_try_parse, dotnet_int_try_parse, dotnet_new_uuid, dotnet_uuid_try_parse,
};
use super::model::{
    ClassifiedRecord, PickRecord, UserAppData, UserClassifiedAdd, UserPreferences,
    UserProfileNotes, UserProfilePick, UserProfileProperties,
};

/// Rows one list read keeps. `docs/LIMITS.md` id `profiles.rows`.
pub const MAX_LIST_ROWS: usize = 4096;

/// Text bytes one list read keeps. `docs/LIMITS.md` id `profiles.row-bytes`.
pub const MAX_LIST_BYTES: usize = 1024 * 1024;

/// Text bytes one single-row read keeps, over the columns it decodes into owned
/// text. `docs/LIMITS.md` id `profiles.row-bytes`, the same bound and value a
/// list read is charged against: SQLite gives a column's declared length no
/// effect, so a `varchar` or `text` column can hold any size and the row's text
/// is bounded here before a byte of it is decoded.
pub const MAX_ROW_TEXT_BYTES: usize = MAX_LIST_BYTES;

/// The six tables the pin's SQLite, MySQL and PostgreSQL migrations create,
/// under the same names on all three. The store names them directly; there is
/// no realm to interpolate.
pub(super) const CLASSIFIEDS: &str = "classifieds";
pub(super) const USERDATA: &str = "userdata";
pub(super) const USERNOTES: &str = "usernotes";
pub(super) const USERPICKS: &str = "userpicks";
pub(super) const USERPROFILE: &str = "userprofile";
pub(super) const USERSETTINGS: &str = "usersettings";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("profiles database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("the profiles store is SQLite, MySQL or PostgreSQL")]
    Backend,
    #[error("a profiles list read passed its row bound")]
    Rows,
    #[error("a profiles read passed its text bound")]
    RowBytes,
    #[error("a profiles column is not the type the pinned cast names")]
    Cast(#[from] super::convert::Cast),
    #[error("a profiles column is not a number the pinned conversion accepts")]
    Number(#[from] Convert),
}

/// The `IProfilesData`, on the SQLite or the MySQL plugin.
///
/// Each method dispatches on the pool's backend: a MySQL pool runs the
/// [`super::store_mysql`] half, which follows `MySQLUserProfilesData.cs`, and
/// a SQLite pool runs the bodies below, which follow
/// `SQLiteUserProfilesData.cs`. The pin's PostgreSQL plugin is P1.11c, so
/// [`ProfilesStore::new`] refuses a PostgreSQL pool rather than guessing at
/// its dialect.
pub struct ProfilesStore {
    pool: Pool,
    /// The wall clock the classifieds write stamps — `DateTime.Now` at
    /// `SQLiteUserProfilesData.cs` 165 and its two twins. Production reads the
    /// local clock; the service replay pins it to the stamp the capture
    /// recorded (`fixtures/profiles/service.json`'s `clock` field, which the
    /// oracle records "lets the Rust side pin its own clock to it and compare
    /// the rest of the bytes exactly"), so a pinned clock makes the reply
    /// bytes compare exactly instead of differing by the seconds the two runs
    /// took. A pinned value is epoch seconds read as if UTC — what
    /// [`epoch_seconds`] gives the `NaiveDateTime` `DateTime::from_timestamp`
    /// reconstructs from it — so the pin round-trips through the store's own
    /// conversion.
    clock: std::sync::Mutex<Option<i64>>,
}

impl ProfilesStore {
    /// Build the store over a pool opened for the `UserProfiles` migration
    /// store. A MySQL pool runs [`super::store_mysql`], a PostgreSQL pool runs
    /// [`super::store_pgsql`], which follows `PGSQLUserProfilesData.cs` at the
    /// line each of its comments names, and a SQLite pool runs the bodies below,
    /// which follow `SQLiteUserProfilesData.cs`.
    pub fn new(pool: Pool) -> Result<Self, StoreError> {
        match pool.backend() {
            Backend::Sqlite | Backend::Mysql | Backend::Postgres => Ok(Self {
                pool,
                clock: std::sync::Mutex::new(None),
            }),
        }
    }

    /// Pin the classifieds write's clock to `epoch_seconds`, or release the pin
    /// with `None` and read the local clock again. The service replay sets it
    /// to each step's recorded stamp before the step runs; no production path
    /// calls it. The lock is held only for the assignment and the read, never
    /// across an await, and holds no user code, so a poisoned lock still carries
    /// the value the last pin left.
    pub fn pin_clock(&self, epoch_seconds: Option<i64>) {
        *self.clock.lock().unwrap_or_else(|error| error.into_inner()) = epoch_seconds;
    }

    /// The `NaiveDateTime` the classifieds write stamps: the pin, or the local
    /// clock as [`chrono::Local::now`] reads it.
    fn now(&self) -> Result<chrono::NaiveDateTime, StoreError> {
        let pinned = *self.clock.lock().unwrap_or_else(|error| error.into_inner());
        match pinned {
            Some(epoch) => chrono::DateTime::from_timestamp(epoch, 0)
                .map(|moment| moment.naive_utc())
                .ok_or(StoreError::Backend),
            None => Ok(chrono::Local::now().naive_local()),
        }
    }

    /// Which backend the pool holds.
    pub const fn backend(&self) -> Backend {
        self.pool.backend()
    }

    /// Close the pool. The store holds no other resource.
    pub async fn close(self) {
        self.pool.close().await;
    }

    /// A handle that closes this pool later, after the pool has moved into a
    /// service that does not hand it back, so a test that removes the folder
    /// can close it first (docs/TESTING.md).
    pub fn closer(&self) -> ferroan_db::PoolCloser {
        self.pool.closer()
    }

    fn sqlite(&self) -> Result<&SqlitePool, StoreError> {
        self.pool.sqlite().ok_or_else(|| StoreError::Backend)
    }

    fn mysql(&self) -> Result<&MySqlPool, StoreError> {
        self.pool.mysql().ok_or_else(|| StoreError::Backend)
    }

    fn pgsql(&self) -> Result<&sqlx::postgres::PgPool, StoreError> {
        self.pool.postgres().ok_or_else(|| StoreError::Backend)
    }

    // ---------------------------------------------------------------- reads

    /// `GetClassifiedRecords` (85-121): `classifieduuid` and `name` in scan
    /// order. A stored text that is not a UUID reads as the zero UUID and a SQL
    /// NULL reads as the empty string, because the pin uses `UUID.TryParse` and
    /// `Convert.ToString` rather than a cast.
    pub async fn get_classified_records(
        &self,
        creator_id: Uuid,
    ) -> Result<Vec<ClassifiedRecord>, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_classified_records(self.mysql()?, creator_id).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_classified_records(self.pgsql()?, creator_id).await;
        }
        let pool = self.sqlite()?;
        let sql = list_sql(CLASSIFIEDS, "classifieduuid", "name", "creatoruuid");
        let mut guard = ListGuard::<ClassifiedRecord>::new();
        let mut stream = sqlx::query(&sql).bind(creator_id.to_string()).fetch(pool);
        while let Some(row) = stream.try_next().await? {
            guard.row()?;
            guard.oversize(&row)?;
            // 106-107: `Convert.ToString`, which renders any storage class and
            // never throws, so the pin's inner catch at 108-112 is unreachable
            // and every row is added.
            let uuid = any_cell(&row, "classifieduuid")?.convert_to_string();
            let name = any_cell(&row, "name")?.convert_to_string();
            let classified_uuid = dotnet_uuid_try_parse(&uuid).unwrap_or_default();
            let bytes = uuid.len() + name.len();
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

    /// `GetAvatarPicks` (289-324): `pickuuid` and `name`, both through a hard
    /// `(string)` cast, inside the `try` whose `catch` at 318 is outside the
    /// loop. A row whose value this store will not render ends the read where it
    /// stands and the rows already read are the answer.
    ///
    /// Measured, that is not what the pin does for the one storage class that
    /// reaches the branch: `System.Data.SQLite` materialises a BLOB in a
    /// declared-text column as `System.String`, so the cast cannot throw there,
    /// the catch is never reached and the pin answers every row. [`text_cell`]
    /// reads the bytes for either class and decodes them the same way, so this
    /// store answers every row too; what is left of the branch is the SQL NULL
    /// the pin's hard cast does throw on.
    pub async fn get_avatar_picks(&self, avatar_id: Uuid) -> Result<Vec<PickRecord>, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_avatar_picks(self.mysql()?, avatar_id).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_avatar_picks(self.pgsql()?, avatar_id).await;
        }
        let pool = self.sqlite()?;
        let sql = list_sql(USERPICKS, "pickuuid", "name", "creatoruuid");
        let mut guard = ListGuard::<PickRecord>::new();
        let mut stream = sqlx::query(&sql).bind(avatar_id.to_string()).fetch(pool);
        while let Some(row) = stream.try_next().await? {
            guard.row()?;
            guard.oversize(&row)?;
            let (pick_uuid, name) = match pick_strings(&row) {
                Ok(values) => values,
                // What the doc above promises: a value the pin's hard cast
                // would have refused, or one the driver will not materialise as
                // text, ends the loop the way the pin's catch at 318 does and
                // the rows already read are the answer. A query that never ran
                // is not that and still reports.
                Err(error) if ends_the_fill(&error) => break,
                Err(error) => return Err(error),
            };
            let bytes = pick_uuid.len() + name.len();
            guard.keep(bytes, PickRecord { pick_uuid, name })?;
        }
        Ok(guard.into_items())
    }

    /// `GetPickInfo` (325-376): one row, filled field by field in the pin's
    /// order. The first cast or conversion the pin would have refused ends the
    /// fill and the partially filled pick is the answer, which is what the
    /// capture shows for a price past `i16::MAX`. With no row the pin returns
    /// the instance it built, carrying the field initializers and nothing read.
    pub async fn get_pick_info(
        &self,
        avatar_id: Uuid,
        pick_id: Uuid,
    ) -> Result<UserProfilePick, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_pick_info(self.mysql()?, avatar_id, pick_id).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_pick_info(self.pgsql()?, avatar_id, pick_id).await;
        }
        let pool = self.sqlite()?;
        // 348-365 materialise ten columns as owned text and the bound is charged
        // over those ten before any of them is decoded. `toppick`, `enabled` and
        // `sortorder` are declared `int` and are no longer charged: the read
        // casts each one, so what reaches `bool_cell` or `int_cell` is an integer
        // whatever class the column stores and no text is copied.
        let oversize = row_oversize_sql(&[
            "description",
            "pickuuid",
            "creatoruuid",
            "parceluuid",
            "snapshotuuid",
            "posglobal",
            "name",
            "user",
            "originalname",
            "simname",
        ]);
        let sql = format!(
            "SELECT pickuuid, creatoruuid, parceluuid, snapshotuuid, posglobal, \
             CAST(toppick AS INTEGER) AS toppick, CAST(enabled AS INTEGER) AS enabled, \
             name, description, user, originalname, simname, \
             CAST(sortorder AS INTEGER) AS sortorder, {oversize} \
             FROM {USERPICKS} WHERE creatoruuid = ? AND pickuuid = ?"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(avatar_id.to_string())
            .bind(pick_id.to_string())
            .fetch_optional(pool)
            .await?
        else {
            return Ok(UserProfilePick::new());
        };
        single_row_bound(&row)?;

        let mut pick = UserProfilePick::new();
        // 336-375: the whole read sits inside one `try`, and the catch at
        // 371-375 only logs, so the first value the pin cannot cast or convert
        // ends the fill and the partially filled pick is the answer.
        match fill_pick(&row, &mut pick) {
            Ok(()) => {}
            Err(error) if ends_the_fill(&error) => {}
            Err(error) => return Err(error),
        }
        Ok(pick)
    }

    /// `GetAvatarNotes` (472-505) on the SQLite plugin: always answers true,
    /// and on a miss leaves the caller's value where it is. 494 assigns
    /// `OSD.FromString((string)...)` to the model's string field, and the
    /// oracle's member form shows the text. The MySQL plugin's miss clears the
    /// note to the empty string (521-524); [`super::store_mysql`] carries it.
    pub async fn get_avatar_notes(&self, notes: &mut UserProfileNotes) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_avatar_notes(self.mysql()?, notes).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_avatar_notes(self.pgsql()?, notes).await;
        }
        let pool = self.sqlite()?;
        // 494 materialises `notes` as owned text; the bound is charged over it
        // before it is decoded.
        let oversize = row_oversize_sql(&["notes"]);
        let sql = format!(
            "SELECT notes, {oversize} FROM {USERNOTES} WHERE useruuid = ? AND targetuuid = ?"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(notes.user_id.to_string())
            .bind(notes.target_id.to_string())
            .fetch_optional(pool)
            .await?
        else {
            return Ok(true);
        };
        single_row_bound(&row)?;
        // 481-504: the read sits inside one `try` whose catch only logs and
        // answers true, so a notes value that is not text leaves the caller's —
        // null on a miss — standing.
        let read = text_cell(&row, "notes").and_then(|cell| {
            cell.cast_string()
                .map_err(StoreError::from)
                .map(str::to_string)
        });
        match read {
            Ok(text) => notes.notes = Some(text),
            Err(error) if ends_the_fill(&error) => {}
            Err(error) => return Err(error),
        }
        Ok(true)
    }

    /// `GetAvatarProperties` (551-659). On a hit it fills ten fields and leaves
    /// `publish_profile` and `publish_mature` alone, which is why neither is
    /// ever read back on any backend. On a miss it resets all thirteen, answers
    /// true and inserts the row (590-656).
    ///
    /// The pin has no `try` around the field reads or the insert, so a value it
    /// cannot cast propagates out of the method; Ferroan reports that as
    /// [`StoreError::Cast`] and [`StoreError::Db`] instead. The pin's `result`
    /// is written only on the `ExecuteReader` failure at 569-575, which is that
    /// same case here.
    pub async fn get_avatar_properties(
        &self,
        props: &mut UserProfileProperties,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_avatar_properties(self.mysql()?, props).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_avatar_properties(self.pgsql()?, props).await;
        }
        let pool = self.sqlite()?;
        // 577-587 materialise nine columns as owned text — the six `text_cell`
        // fields and the three `uuid_cell` fields, each of which casts to text
        // first; the two `int_cell` masks are numbers and are not charged. The
        // bound is charged over the nine before any of them is decoded.
        let oversize = row_oversize_sql(&[
            "profileURL",
            "profileAboutText",
            "profileFirstText",
            "profileWantToText",
            "profileSkillsText",
            "profileLanguages",
            "profileImage",
            "profileFirstImage",
            "profilePartner",
        ]);
        let sql = format!(
            "SELECT profileURL, profileImage, profileAboutText, profileFirstImage, \
             profileFirstText, profilePartner, \
             CAST(profileWantToMask AS INTEGER) AS profileWantToMask, profileWantToText, \
             CAST(profileSkillsMask AS INTEGER) AS profileSkillsMask, profileSkillsText, \
             profileLanguages, {oversize} \
             FROM {USERPROFILE} WHERE useruuid = ?"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(props.user_id.to_string())
            .fetch_optional(pool)
            .await?
        else {
            return self.insert_default_profile(props).await;
        };
        single_row_bound(&row)?;

        props.web_url = text_cell(&row, "profileURL")?.cast_string()?.to_string();
        props.image_id = uuid_cell(&row, "profileImage")?;
        props.about_text = text_cell(&row, "profileAboutText")?
            .cast_string()?
            .to_string();
        props.first_life_image_id = uuid_cell(&row, "profileFirstImage")?;
        props.first_life_text = text_cell(&row, "profileFirstText")?
            .cast_string()?
            .to_string();
        props.partner_id = uuid_cell(&row, "profilePartner")?;
        props.want_to_mask = int_cell(&row, "profileWantToMask")?.cast_int()?;
        props.want_to_text = text_cell(&row, "profileWantToText")?
            .cast_string()?
            .to_string();
        props.skills_mask = int_cell(&row, "profileSkillsMask")?.cast_int()?;
        props.skills_text = text_cell(&row, "profileSkillsText")?
            .cast_string()?
            .to_string();
        props.language = text_cell(&row, "profileLanguages")?
            .cast_string()?
            .to_string();
        Ok(true)
    }

    /// `GetClassifiedInfo` (244-287): always answers true, never writes `result`
    /// and does not reassign `ClassifiedId`, which stays the caller's. The fill
    /// stops at the first conversion the pin would have refused; the capture's
    /// classified with a price of 40000 stops at 271 and keeps its default
    /// `GlobalPos`, its empty `Name` and everything after it.
    pub async fn get_classified_info(
        &self,
        ad: &mut UserClassifiedAdd,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_classified_info(self.mysql()?, ad).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_classified_info(self.pgsql()?, ad).await;
        }
        let pool = self.sqlite()?;
        // 263-276 materialise nine columns as owned text: the three UUID
        // columns through `new UUID(text)`, `category` through `Convert.ToInt32`
        // (a `varchar` the driver gives as text), and the five free-text columns
        // through `.ToString()`. The bound is charged over those nine before any
        // of them is decoded. The five `int`-declared columns are not charged
        // and cannot be: the read casts each one, so `any_cell` is handed an
        // integer whatever class the column stores and copies no text, which is
        // what the driver does with `sqlite3_column_int`.
        let oversize = row_oversize_sql(&[
            "creatoruuid",
            "parceluuid",
            "snapshotuuid",
            "category",
            "name",
            "description",
            "simname",
            "posglobal",
            "parcelname",
        ]);
        let sql = format!(
            "SELECT creatoruuid, parceluuid, snapshotuuid, \
             CAST(creationdate AS INTEGER) AS creationdate, \
             CAST(expirationdate AS INTEGER) AS expirationdate, \
             CAST(parentestate AS INTEGER) AS parentestate, \
             CAST(classifiedflags AS INTEGER) AS classifiedflags, category, \
             CAST(priceforlisting AS INTEGER) AS priceforlisting, name, description, \
             simname, posglobal, parcelname, {oversize} \
             FROM {CLASSIFIEDS} WHERE classifieduuid = ?"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(ad.classified_id.to_string())
            .fetch_optional(pool)
            .await?
        else {
            return Ok(true);
        };
        single_row_bound(&row)?;

        // 251-286: the whole fill sits inside one `try`, and the catch at
        // 281-285 only logs, so the first value the pin cannot convert ends the
        // fill and the model keeps the caller's value for everything after it.
        // The method still answers true, which is what the capture shows for the
        // ad whose price is past `i16::MAX`.
        match fill_classified(&row, ad) {
            Ok(()) => {}
            Err(error) if ends_the_fill(&error) => {}
            Err(error) => return Err(error),
        }
        Ok(true)
    }

    /// `GetUserAppData` (821-874) on the SQLite plugin. A key the table holds reads back through two
    /// hard casts, and `DataKey` and `DataVal` are the only nullable columns in
    /// the six tables, so a SQL NULL there is the one cast failure this read can
    /// meet: the cast at 842 or 843 throws on `DBNull`, the catch at 866-871
    /// copies its message into `result` and answers false, and a field whose cast
    /// already ran keeps the value it was given. A key it does not answer false
    /// with the pinned message, because the fallback at 847-861 appends its INSERT
    /// to the SELECT text and never assigns `CommandText`, so `ExecuteNonQuery`
    /// throws and nothing is written. The MySQL plugin's miss fails differently —
    /// its INSERT runs inside the reader's `using` block and the connector throws
    /// its conn-reuse refusal (TB324) — and [`super::store_mysql`] carries that
    /// message; its NULL-cast message measures identical on both drivers (P4).
    pub async fn get_user_app_data(
        &self,
        props: &mut UserAppData,
        result: &mut String,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_user_app_data(self.mysql()?, props, result).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_user_app_data(self.pgsql()?, props, result).await;
        }
        let pool = self.sqlite()?;
        // 894-895 materialise `DataKey` and `DataVal`, the two nullable columns,
        // as owned text; the bound is charged over both before either is decoded.
        let oversize = row_oversize_sql(&["DataKey", "DataVal"]);
        let sql = format!(
            "SELECT DataKey, DataVal, {oversize} FROM {USERDATA} WHERE UserId = ? AND TagId = ?"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(&props.user_id)
            .bind(&props.tag_id)
            .fetch_optional(pool)
            .await?
        else {
            *result = APP_DATA_INSERT_FAILURE.to_string();
            return Ok(false);
        };
        single_row_bound(&row)?;
        // 842 then 843, both inside the `try` whose catch answers false with the
        // exception's own message, so a NULL in either column is the pin's
        // refusal and not a database failure this store reports. `DataKey` keeps
        // what 842 gave it when 843 is the one that throws.
        match text_cell(&row, "DataKey")?.cast_string() {
            Ok(text) => props.data_key = text.to_string(),
            Err(_) => {
                *result = APP_DATA_NULL_CAST_FAILURE.to_string();
                return Ok(false);
            }
        }
        match text_cell(&row, "DataVal")?.cast_string() {
            Ok(text) => props.data_val = text.to_string(),
            Err(_) => {
                *result = APP_DATA_NULL_CAST_FAILURE.to_string();
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `GetUserImageAssets` (907-969): one snapshot from `classifieds`, one from
    /// `userpicks` and the two profile images, each an OSD string. All three
    /// queries run inside the pin's single `try`, so a failure in the first
    /// skips the other two; the row and byte bounds are charged across all of
    /// them together.
    pub async fn get_user_image_assets(&self, avatar_id: Uuid) -> Result<Vec<String>, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_user_image_assets(self.mysql()?, avatar_id).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_user_image_assets(self.pgsql()?, avatar_id).await;
        }
        let pool = self.sqlite()?;
        let id = avatar_id.to_string();
        let mut guard = ListGuard::<String>::new();
        // 916-968: all three queries sit inside one `try` whose catch only logs
        // and returns what was collected, so a failure in the first skips the
        // other two and a failure in the second keeps the first's snapshot.
        match collect_image_assets(pool, &id, &mut guard).await {
            Ok(()) => {}
            Err(error) if ends_the_fill(&error) => {}
            Err(error) => return Err(error),
        }
        Ok(guard.into_items())
    }

    /// `GetUserPreferences` (769-819) on the SQLite plugin answers this and
    /// nothing else. The
    /// statement at 774-776 names `:Id` and 785 binds `"?Id"`, so the driver
    /// reports the parameter it cannot supply before it reads a row, the catch
    /// at 811-817 copies the message into `result`, and the insert fallback at
    /// 797-806 never runs. No `usersettings` row is ever created by a read, and
    /// `UpdateUserPreferences` is an UPDATE, so on SQLite the table stays empty
    /// and its three columns are never stored (TB313 and TB314). The MySQL
    /// plugin spells `?Id` on both sides (873, 877), its read works and its
    /// miss inserts the row; [`super::store_mysql`] carries it, TB313 naming
    /// the SQLite plugin alone.
    pub async fn get_user_preferences(
        &self,
        pref: &mut UserPreferences,
        result: &mut String,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::get_user_preferences(self.mysql()?, pref, result).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::get_user_preferences(self.pgsql()?, pref, result).await;
        }
        // The SQLite plugin's TB313 and TB314: the read always answers false
        // with the driver's own message, and no path on this backend ever
        // creates a `usersettings` row. The MySQL plugin's 873 and 877 spell
        // `?Id` on both sides and its read works; `store_mysql` carries it.
        let _ = &pref;
        *result = PREFERENCE_READ_FAILURE.to_string();
        Ok(false)
    }

    // --------------------------------------------------------------- writes

    /// `UpdateClassifiedRecord` (122-217). The two text defaults, the seven-day
    /// and 365-day expiries and the clock are the pin's: `CreationDate` and
    /// `ExpirationDate` are overwritten before they are bound, so what the
    /// caller passed is not what is stored.
    ///
    /// Every value is bound as text, as the pin's fifteen `.ToString()` calls
    /// do, and SQLite's column affinity decides the storage class: `varchar`
    /// keeps text and `int` converts a numeric string to an integer.
    pub async fn update_classified_record(
        &self,
        ad: &mut UserClassifiedAdd,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::update_classified_record(self.mysql()?, ad, self.now()?)
                .await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::update_classified_record(self.pgsql()?, ad, self.now()?)
                .await;
        }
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
        let now = self.now()?;
        // 171-182: seven days when the flags are exactly 2, otherwise 365.
        let days = if ad.flags == 2 { 7 } else { 365 };
        let expiration = now + chrono::Duration::days(i64::from(days));
        ad.creation_date = epoch_seconds(now, epoch);
        ad.expiration_date = epoch_seconds(expiration, epoch);

        let sql = format!(
            "INSERT OR REPLACE INTO {CLASSIFIEDS} (`classifieduuid`, `creatoruuid`, \
             `creationdate`, `expirationdate`, `category`, `name`, `description`, `parceluuid`, \
             `parentestate`, `snapshotuuid`, `simname`, `posglobal`, `parcelname`, \
             `classifiedflags`, `priceforlisting`) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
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
        ];
        // 209-215: the pin logs, copies the driver's message into `result` and
        // answers false. Ferroan reports the failure instead; the message is the
        // driver's own text and is not reproducible.
        run_bound(self.sqlite()?, &sql, &values).await?;
        Ok(true)
    }

    /// `DeleteClassifiedRecord` (218-242) on the SQLite plugin never deletes.
    /// The statement at
    /// 222-223 spells the placeholder `:ClasifiedId` and 230 binds
    /// `:ClassifiedId`, so the driver refuses the command, the catch at
    /// 235-240 logs, and the method answers false with `result` untouched and
    /// the row still there. Ferroan answers the same false and runs no
    /// statement, because the statement the pin builds is not one it can
    /// execute; the cross-read compares the row that survives (TB312). The MySQL
    /// plugin's 242 and 253 agree on `?recordId` and the delete runs;
    /// [`super::store_mysql`] carries it. The PostgreSQL plugin's statement and
    /// bind agree at 216-242, and [`super::store_pgsql`] carries that too.
    pub async fn delete_classified_record(&self, record_id: Uuid) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::delete_classified_record(self.mysql()?, record_id).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::delete_classified_record(self.pgsql()?, record_id).await;
        }
        let _ = &record_id;
        Ok(false)
    }

    /// `UpdatePicksRecord` (378-445). `toppick` and `enabled` are written 0
    /// whatever the caller asked for: 415-418 parse `bool.ToString()`, which is
    /// `"True"` or `"False"`, with `int.TryParse`, and that always fails (TB311).
    /// The `user` column carries `ParcelName`, as 428 maps it. There is no
    /// description fallback here, and `gatekeeper` has no column on SQLite.
    pub async fn update_picks_record(&self, pick: &UserProfilePick) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::update_picks_record(self.mysql()?, pick).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::update_picks_record(self.pgsql()?, pick).await;
        }
        let sql = format!(
            "INSERT OR REPLACE INTO {USERPICKS} (pickuuid, creatoruuid, toppick, parceluuid, \
             name, description, snapshotuuid, user, originalname, simname, posglobal, \
             sortorder, enabled) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        );
        let values = [
            pick.pick_id.to_string(),
            pick.creator_id.to_string(),
            // 415-416: `int.TryParse("True")` fails, so this is always 0.
            dotnet_int_try_parse(&pick.top_pick.to_string())
                .unwrap_or(0)
                .to_string(),
            pick.parcel_id.to_string(),
            pick.name.clone(),
            pick.desc.clone(),
            pick.snapshot_id.to_string(),
            // 428: the `user` column is the parcel name.
            pick.parcel_name.clone(),
            pick.original_name.clone(),
            pick.sim_name.clone(),
            pick.global_pos.clone(),
            pick.sort_order.to_string(),
            // 417-418: always 0.
            dotnet_int_try_parse(&pick.enabled.to_string())
                .unwrap_or(0)
                .to_string(),
        ];
        // 438-443: the pin logs, answers false and writes no `result`.
        match run_bound(self.sqlite()?, &sql, &values).await {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    /// `DeletePicksRecord` (447-470): the one delete that works, because its
    /// placeholder and its bind agree.
    pub async fn delete_picks_record(&self, pick_id: Uuid) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::delete_picks_record(self.mysql()?, pick_id).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::delete_picks_record(self.pgsql()?, pick_id).await;
        }
        let sql = format!("DELETE FROM {USERPICKS} WHERE pickuuid = ?");
        match run_bound(self.sqlite()?, &sql, &[pick_id.to_string()]).await {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    /// `UpdateAvatarNotes` (507-549): an empty or absent note deletes the row,
    /// and a note replaces it. The insert names no columns, so the three values
    /// go in the table's own order: `useruuid`, `targetuuid`, `notes`. The pin
    /// writes no `result` on either path.
    pub async fn update_avatar_notes(&self, note: &UserProfileNotes) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::update_avatar_notes(self.mysql()?, note).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::update_avatar_notes(self.pgsql()?, note).await;
        }
        let empty = note.notes.as_deref().unwrap_or("").is_empty();
        let outcome = if empty {
            let sql = format!("DELETE FROM {USERNOTES} WHERE useruuid = ? AND targetuuid = ?");
            run_bound(
                self.sqlite()?,
                &sql,
                &[note.user_id.to_string(), note.target_id.to_string()],
            )
            .await
        } else {
            let sql = format!("INSERT OR REPLACE INTO {USERNOTES} VALUES (?, ?, ?)");
            run_bound(
                self.sqlite()?,
                &sql,
                &[
                    note.user_id.to_string(),
                    note.target_id.to_string(),
                    note.notes.clone().unwrap_or_default(),
                ],
            )
            .await
        };
        match outcome {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    /// `UpdateAvatarProperties` (661-696): an UPDATE of the five profile fields.
    /// It matches no row when the profile does not exist yet, and the pin
    /// answers true over a write that never landed; `GetAvatarProperties`
    /// creates the row only on a later miss. The pin writes no `result`.
    pub async fn update_avatar_properties(
        &self,
        props: &UserProfileProperties,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::update_avatar_properties(self.mysql()?, props).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::update_avatar_properties(self.pgsql()?, props).await;
        }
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
        match run_bound(self.sqlite()?, &sql, &values).await {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    /// `UpdateAvatarInterests` (698-733): an UPDATE of the five interest fields.
    /// Unlike `UpdateAvatarProperties` this one writes its failure message into
    /// `result` at 729, and that message is the driver's own text.
    pub async fn update_avatar_interests(
        &self,
        up: &UserProfileProperties,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::update_avatar_interests(self.mysql()?, up).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::update_avatar_interests(self.pgsql()?, up).await;
        }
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
        run_bound(self.sqlite()?, &sql, &values).await?;
        Ok(true)
    }

    /// `UpdateUserPreferences` (736-767): an UPDATE, so it stores nothing when
    /// no `usersettings` row exists, and there is no insert anywhere on this
    /// backend that would create one. The stored email keeps its case, which is
    /// what separates SQLite from the MySQL and PostgreSQL plugins. The pin
    /// writes its failure message into `result` at 763.
    pub async fn update_user_preferences(
        &self,
        pref: &UserPreferences,
    ) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::update_user_preferences(self.mysql()?, pref).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::update_user_preferences(self.pgsql()?, pref).await;
        }
        let sql = format!(
            "UPDATE {USERSETTINGS} SET imviaemail = ?, visible = ?, email = ? WHERE useruuid = ?"
        );
        let values = [
            flag(pref.im_via_email),
            flag(pref.visible),
            pref.email.clone(),
            pref.user_id.to_string(),
        ];
        run_bound(self.sqlite()?, &sql, &values).await?;
        Ok(true)
    }

    /// `SetUserAppData` (875-906) on the SQLite plugin: an UPDATE that can only
    /// ever match a row nothing on this backend writes, and 894 binds `DataVal`
    /// from `DataKey` (TB316). `UserProfilesService.cs` 251-254 stubs the method,
    /// so the defect is dead today; the store reproduces it anyway, because the
    /// cross-read covers all eighteen operations. The MySQL plugin's twin binds
    /// `?DataVal` from `DataKey` at 1010 (TB325), and its own app-data miss
    /// cannot write a row either (TB324), so the same reachability holds;
    /// [`super::store_mysql`] carries it.
    pub async fn set_user_app_data(&self, props: &UserAppData) -> Result<bool, StoreError> {
        if self.backend() == Backend::Mysql {
            return super::store_mysql::set_user_app_data(self.mysql()?, props).await;
        }
        if self.backend() == Backend::Postgres {
            return super::store_pgsql::set_user_app_data(self.pgsql()?, props).await;
        }
        let sql = format!(
            "UPDATE {USERDATA} SET TagId = ?, DataKey = ?, DataVal = ? \
             WHERE UserId = ? AND TagId = ?"
        );
        let values = [
            props.tag_id.clone(),
            props.data_key.clone(),
            // 894: `props.DataKey`, not `props.DataVal`.
            props.data_key.clone(),
            props.user_id.clone(),
            props.tag_id.clone(),
        ];
        match run_bound(self.sqlite()?, &sql, &values).await {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    // -------------------------------------------------------------- private

    /// The miss path of `GetAvatarProperties` (590-656): reset every field, then
    /// insert the row with the two publish flags as the pin binds them. The
    /// driver stores a C# `bool` in a `binary(1)` column as the integer 0 or 1,
    /// measured on the capture's database.
    async fn insert_default_profile(
        &self,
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
        run_bound(self.sqlite()?, &sql, &values).await?;
        Ok(true)
    }
}

/// One list read's SQL: the two columns, an oversize flag charged before the
/// values are decoded, and a row limit one past the bound so the bound is
/// detected rather than assumed.
fn list_sql(table: &str, first: &str, second: &str, key: &str) -> String {
    format!(
        "SELECT {first}, {second}, \
         CASE WHEN length(CAST({first} AS BLOB)) + length(CAST({second} AS BLOB)) \
                   > {MAX_LIST_BYTES} THEN '1' ELSE '0' END AS __oversize \
         FROM {table} WHERE {key} = ? LIMIT {}",
        MAX_LIST_ROWS + 1
    )
}

/// The `__oversize` flag one single-row read's SELECT carries: `1` when the
/// stored bytes of the columns it decodes into owned text are past
/// `profiles.row-bytes`. SQLite gives a column's declared length no effect, so a
/// `varchar` or `text` column can hold any size; the flag is computed from the
/// stored length and checked before a single byte is decoded, the way [`list_sql`]
/// charges a list row. The columns listed are exactly those a read can decode
/// into an owned [`String`], which is every `char`, `varchar` and `text` column
/// the read materialises: [`any_cell`] and [`text_cell`] both copy the stored
/// bytes, a BLOB included. No `int`-declared column is listed, because each read
/// casts one in its own SELECT and [`int_cell`] is then handed an integer, so
/// there is no text anywhere to copy.
/// Each length is wrapped in `coalesce` because a nullable column (`userdata`'s
/// two) reads as SQL NULL, and `length(NULL)` is NULL rather than zero.
fn row_oversize_sql(columns: &[&str]) -> String {
    let lengths = columns
        .iter()
        .map(|column| format!("coalesce(length(CAST({column} AS BLOB)), 0)"))
        .collect::<Vec<_>>()
        .join(" + ");
    format!("CASE WHEN {lengths} > {MAX_ROW_TEXT_BYTES} THEN '1' ELSE '0' END AS __oversize")
}

/// Refuse a single-row read whose stored text is past `profiles.row-bytes`,
/// before any of its columns is decoded into an owned string, and report the
/// limit id through `ferroan-diag` like every other bound. The pin reads every
/// column at whatever size the table holds, so this is a Ferroan refusal the pin
/// does not have, the same divergence the two list bounds are.
fn single_row_bound(row: &SqliteRow) -> Result<(), StoreError> {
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

/// Run one statement with every value bound as text, which is what the pin's
/// `AddWithValue(name, value.ToString())` calls do.
async fn run_bound(pool: &SqlitePool, sql: &str, values: &[String]) -> Result<(), sqlx::Error> {
    let mut query = sqlx::query(sql);
    for value in values {
        query = query.bind(value);
    }
    query.execute(pool).await.map(|_| ())
}

/// A C# `bool` bound into a column, as the driver stores it: the integers
/// zero and one. On SQLite that is the column's integer form; on MySQL the
/// two `binary(1)` publish columns hold the byte `0x30`/`0x31` for the text
/// (P1 measured `HEX(profileAllowPublish)` = 30), which this same text binds.
pub(super) fn flag(value: bool) -> String {
    i64::from(value).to_string()
}

/// `(int)(DateTime.Now - new DateTime(1970, 1, 1)).TotalSeconds`: the local
/// clock read as if it were UTC, truncated toward zero. All three plugins
/// compute it the same way (181-201 on MySQL, 157-179 on PostgreSQL, the
/// SQLite plugin's own clock lines), so [`super::store_mysql`] and
/// [`super::store_pgsql`] share this one.
pub(super) fn epoch_seconds(moment: chrono::NaiveDateTime, epoch: chrono::NaiveDateTime) -> i32 {
    let seconds = (moment - epoch).num_seconds();
    i32::try_from(seconds).unwrap_or(i32::MIN)
}

/// A column the pin reads as text: `char`, `varchar` and `text` all give the
/// driver a `String`, and a SQL NULL is `DBNull`. The driver decodes the bytes
/// the column stores as UTF-8 and replaces an invalid byte with U+FFFD, so a
/// BLOB in one of these columns reads as text here rather than ending the read:
/// sqlx hands the stored bytes to `Vec<u8>` for either class, and
/// [`String::from_utf8_lossy`] is the replacement the pin's own decode makes.
fn text_cell(row: &SqliteRow, name: &str) -> Result<Cell, StoreError> {
    Ok(match row.try_get::<Option<Vec<u8>>, _>(name)? {
        Some(bytes) => Cell::Text(String::from_utf8_lossy(&bytes).into_owned()),
        None => Cell::Null,
    })
}

/// A column the pin reads as a number: `int` and its variants.
/// `System.Data.SQLite` materialises one as an `Int32` through
/// `sqlite3_column_int`, whatever class the column stores, so every read that
/// reaches this selects `CAST(column AS INTEGER)` — SQLite's own conversion,
/// and the one `sqlite3_column_int` applies — and the result is cut to 32 bits
/// here the way the driver's `Int32` does. A SQL NULL is `DBNull` and stays one.
/// Reading such a column uncast refuses a class the driver converts instead:
/// `'True'` reads as 0 there and as a decode error here, and 4294967301 keeps
/// its low 32 bits there and overflows here.
fn int_cell(row: &SqliteRow, name: &str) -> Result<Cell, StoreError> {
    Ok(match row.try_get::<Option<i64>, _>(name)? {
        Some(value) => Cell::Int(i64::from(value as i32)),
        None => Cell::Null,
    })
}

/// `UUID.TryParse((string)reader[column], out id)` (579, 581, 583): a hard cast,
/// so a SQL NULL throws, and a text that is not a UUID leaves the zero UUID.
fn uuid_cell(row: &SqliteRow, name: &str) -> Result<Uuid, StoreError> {
    let text = text_cell(row, name)?.cast_string()?.to_string();
    Ok(dotnet_uuid_try_parse(&text).unwrap_or_default())
}

/// `new UUID(reader[column].ToString())` (263-265): the constructor, which
/// throws on text the grammar does not accept.
fn new_uuid_cell(row: &SqliteRow, name: &str) -> Result<Uuid, StoreError> {
    let text = any_cell(row, name)?.to_string();
    Ok(dotnet_new_uuid(&text)?)
}

/// `bool.TryParse((string)reader[column].ToString(), out value)` (358-359,
/// 791-792): the cast is of the text, so an integer column reads fine and the
/// parse decides.
fn bool_cell(row: &SqliteRow, name: &str) -> Result<bool, StoreError> {
    let text = any_cell(row, name)?.to_string();
    Ok(dotnet_bool_try_parse(&text).unwrap_or(false))
}

/// `reader[column]` rendered the way .NET renders any object: the storage class
/// decides what the driver materialises and `Cell::to_string` is that
/// rendering. Only the reads that call `.ToString()` before a parse or a
/// constructor need it. Every other read hard-casts, and [`text_cell`] and
/// [`int_cell`] reproduce the cast by reading the class the driver materialises
/// for the column's *declared* type rather than for the class the column stores.
///
/// No `int`-declared column reaches this: each read that does selects
/// `CAST(column AS INTEGER)` and goes through [`int_cell`], so `any_cell` only
/// ever sees a `char`, `varchar` or `text` column.
///
/// `userpicks.toppick` and `userpicks.enabled` are declared `int`, and
/// `UpdatePicksRecord` 415-418 and 434 bind an `int`, so the read casts them and
/// `.ToString()` gives `"0"`, which `bool.TryParse` refuses. A text column
/// arrives as TEXT and gives its text.
///
/// A BLOB is the third class, and the driver decodes it as it decodes text.
/// SQLite's text affinity converts numeric data to text but never a blob, so a
/// database written by anything other than the pin's own
/// `AddWithValue(name, value.ToString())` calls can hold one: a declared length
/// and `NOT NULL` do not stop it. The driver materialises such a column as a
/// `String`, decoding the bytes as UTF-8 with U+FFFD for an invalid byte. sqlx
/// asks for the *stored* type and reports `ColumnDecode` for a `String`, so the
/// bytes are read here and converted the same way, and the read carries on as
/// the pin's does.
fn any_cell(row: &SqliteRow, name: &str) -> Result<Cell, StoreError> {
    match row.try_get::<Option<i64>, _>(name) {
        Ok(Some(value)) => Ok(Cell::Int(value)),
        Ok(None) => Ok(Cell::Null),
        Err(_) => Ok(match row.try_get::<Option<Vec<u8>>, _>(name)? {
            Some(bytes) => Cell::Text(String::from_utf8_lossy(&bytes).into_owned()),
            None => Cell::Null,
        }),
    }
}

/// Whether an error means "the value the pin read threw" rather than "the
/// database failed".
///
/// `GetPickInfo` 371-375, `GetClassifiedInfo` 281-285, `GetAvatarPicks` 318 and
/// `GetAvatarNotes` 499-504 each put their whole read inside one `try` whose
/// catch only logs, and `GetUserImageAssets` 963-968 does the same for its three
/// queries. So a row whose value the plugin cannot cast or convert ends that read
/// and the caller's value stands, and Ferroan answers what the pin answers.
///
/// One class of input used to reach this and the pin does not throw on it, and
/// both sides were measured at Pin10 `7dbaf74dd6` through
/// `tools/profiles-oracle`. `System.Data.SQLite` picks the CLR type from the
/// *declared* column type, so a BLOB in a `varchar`, `char` or `text` column is
/// materialised as `System.String` — `x'c3a9'` as `é`, `x'41c3a9'` as `Aé`,
/// `x'ff'` as U+FFFD — the hard cast cannot throw, the catch is never reached
/// and the pin reads on. This store reads the bytes for either storage class
/// and decodes them the same way, so a BLOB no longer ends a read. That is
/// divergence 5 of `docs/found/Q34a.md`, and it is closed:
/// `a_blob_in_a_text_column_reads_as_the_pins_lossy_text` pins the decode and
/// the cross-read's declared-type phase compares it with the plugin's own
/// answer on the same file.
///
/// What still reaches it is a refusal the pin makes and this store reports
/// rather than hides: a SQL NULL through a hard `(string)`, which
/// `Cell::cast_string` answers with `StoreError::Cast`, and a stored class
/// neither that nor `int_cell` renders, which sqlx reports as a decode error.
///
/// A query that never ran is not that. Ferroan reports it as [`StoreError::Db`]
/// rather than logging it and answering as though the row had simply not been
/// there, because a pool that timed out or a table that is missing is a failure
/// the caller has to see. `GetAvatarProperties` 645-659 is the one read the pin
/// leaves uncaught around its field reads, and this store reports that one too.
///
/// So is a column the SELECT names and the row does not carry. `sqlx` answers
/// that as `ColumnNotFound`, and this match carried it until the self-review of
/// 11 December 2026 pointed out that it cannot be a refusal about a value: the
/// query ran and the row is there, so the only way the two disagree is a
/// mismatch between a SELECT in this crate and the schema, which is a defect
/// here and not in the database, and no database an outside writer can produce
/// makes one. Answering a default model over that is the shape the paragraph
/// above refuses for a missing table. The pin's own catch would log it and read
/// on, and this is the divergence `GetAvatarProperties`' already is, recorded
/// rather than hidden. A stored class the driver will not render is `Decode` or
/// `ColumnDecode`, and those still end the fill;
/// `a_value_refusal_ends_the_fill_and_a_schema_mismatch_does_not` asserts the
/// split from both sides.
pub(super) fn ends_the_fill(error: &StoreError) -> bool {
    match error {
        StoreError::Cast(_) | StoreError::Number(_) => true,
        StoreError::Db(error) => {
            matches!(
                error,
                sqlx::Error::Decode(_) | sqlx::Error::ColumnDecode { .. }
            )
        }
        _ => false,
    }
}

/// `GetAvatarPicks` 311-312, in the pin's order: `pickuuid` then `name`, each
/// through [`Cell::cast_string`], the pin's hard `(string)` cast. Both a value
/// the driver will not materialise as text and one the cast would refuse are
/// errors the pin throws inside its loop and its catch at 318 answers, so the
/// caller ends the read on either and keeps the rows it has.
fn pick_strings(row: &SqliteRow) -> Result<(String, String), StoreError> {
    let pick_uuid = text_cell(row, "pickuuid")?.cast_string()?.to_string();
    let name = text_cell(row, "name")?.cast_string()?.to_string();
    Ok((pick_uuid, name))
}

/// `GetPickInfo` 348-365, in the pin's order. Every read is a hard `(string)` or
/// `(int)` cast except the two flags, which the pin takes through `.ToString()`
/// and `bool.TryParse`, so 358-359 read an integer column fine and the parse
/// decides; both are written 0 whatever the caller set (415-418, TB311), so both
/// read false. 361 assigns the description after the name, so a row whose name
/// is not text leaves `Desc` at its default rather than at the description.
fn fill_pick(row: &SqliteRow, pick: &mut UserProfilePick) -> Result<(), StoreError> {
    // 348-351: the description fallback the PostgreSQL plugin drops.
    let cell = text_cell(row, "description")?;
    let description = cell.cast_string()?;
    let description = if description.is_empty() {
        "No description given."
    } else {
        description
    };
    // 353-357: `UUID.TryParse` leaves the zero UUID on text that is not one.
    pick.pick_id =
        dotnet_uuid_try_parse(text_cell(row, "pickuuid")?.cast_string()?).unwrap_or_default();
    pick.creator_id =
        dotnet_uuid_try_parse(text_cell(row, "creatoruuid")?.cast_string()?).unwrap_or_default();
    pick.parcel_id =
        dotnet_uuid_try_parse(text_cell(row, "parceluuid")?.cast_string()?).unwrap_or_default();
    pick.snapshot_id =
        dotnet_uuid_try_parse(text_cell(row, "snapshotuuid")?.cast_string()?).unwrap_or_default();
    pick.global_pos = text_cell(row, "posglobal")?.cast_string()?.to_string();
    pick.top_pick = bool_cell(row, "toppick")?;
    pick.enabled = bool_cell(row, "enabled")?;
    pick.name = text_cell(row, "name")?.cast_string()?.to_string();
    pick.desc = description.to_string();
    // 362: the `user` column carries the parcel name, as 428 wrote it.
    pick.parcel_name = text_cell(row, "user")?.cast_string()?.to_string();
    pick.original_name = text_cell(row, "originalname")?.cast_string()?.to_string();
    pick.sim_name = text_cell(row, "simname")?.cast_string()?.to_string();
    pick.sort_order = int_cell(row, "sortorder")?.cast_int()?;
    Ok(())
}

/// `GetClassifiedInfo` 263-276, in the pin's order. 263-265 are `new UUID(text)`,
/// which throws on text the grammar does not accept. 269 is `Convert.ToUInt32`
/// and then a `(byte)` cast, which truncates. 270 reads `category`, a `varchar`
/// column the driver gives as text, so `Convert.ToInt32` parses it. 271 is
/// `Convert.ToInt16`, which overflows past 32767 — the line the capture's
/// 40000-price ad stops at, leaving `GlobalPos` at its `"<0,0,0>"` default and
/// `Name`, `Description`, `SimName` and `ParcelName` empty. 272-276 are
/// `.ToString()`, so any storage class reads and a SQL NULL is the empty string.
fn fill_classified(row: &SqliteRow, ad: &mut UserClassifiedAdd) -> Result<(), StoreError> {
    ad.creator_id = new_uuid_cell(row, "creatoruuid")?;
    ad.parcel_id = new_uuid_cell(row, "parceluuid")?;
    ad.snapshot_id = new_uuid_cell(row, "snapshotuuid")?;
    ad.creation_date = int_cell(row, "creationdate")?.convert_to_int32()?;
    ad.expiration_date = int_cell(row, "expirationdate")?.convert_to_int32()?;
    ad.parent_estate = int_cell(row, "parentestate")?.convert_to_int32()?;
    let flags = int_cell(row, "classifiedflags")?.convert_to_uint32()?;
    ad.flags = (flags & 0xff) as u8;
    ad.category = any_cell(row, "category")?.convert_to_int32()?;
    ad.price = i32::from(int_cell(row, "priceforlisting")?.convert_to_int16()?);
    ad.name = any_cell(row, "name")?.to_string();
    ad.description = any_cell(row, "description")?.to_string();
    ad.sim_name = any_cell(row, "simname")?.to_string();
    ad.global_pos = any_cell(row, "posglobal")?.to_string();
    ad.parcel_name = any_cell(row, "parcelname")?.to_string();
    Ok(())
}

/// The three queries of `GetUserImageAssets` 918-961, in the pin's order, with
/// the row and byte bounds charged across all of them together. Every value is
/// read through `.ToString()`, as 925, 940, 957 and 958 do, so any storage class
/// reads and a SQL NULL is the empty string.
async fn collect_image_assets(
    pool: &SqlitePool,
    id: &str,
    guard: &mut ListGuard<String>,
) -> Result<(), StoreError> {
    // 918-930: `CommandBehavior.SingleRow` truncates, so the pin's `while`
    // reads one row. Measured: a creator with two ads answers one snapshot.
    let classifieds = format!(
        "SELECT snapshotuuid, \
         CASE WHEN length(CAST(snapshotuuid AS BLOB)) > {MAX_LIST_BYTES} \
              THEN '1' ELSE '0' END AS __oversize \
         FROM {CLASSIFIEDS} WHERE creatoruuid = ? LIMIT 1"
    );
    if let Some(row) = sqlx::query(&classifieds)
        .bind(id)
        .fetch_optional(pool)
        .await?
    {
        guard.row()?;
        guard.oversize(&row)?;
        let snapshot = any_cell(&row, "snapshotuuid")?.to_string();
        let bytes = snapshot.len();
        guard.keep(bytes, snapshot)?;
    }

    // 932-944: `if`, so the first pick only.
    let picks = format!(
        "SELECT snapshotuuid, \
         CASE WHEN length(CAST(snapshotuuid AS BLOB)) > {MAX_LIST_BYTES} \
              THEN '1' ELSE '0' END AS __oversize \
         FROM {USERPICKS} WHERE creatoruuid = ? LIMIT 1"
    );
    if let Some(row) = sqlx::query(&picks).bind(id).fetch_optional(pool).await? {
        guard.row()?;
        guard.oversize(&row)?;
        let snapshot = any_cell(&row, "snapshotuuid")?.to_string();
        let bytes = snapshot.len();
        guard.keep(bytes, snapshot)?;
    }

    // 946-961: both profile images, when the row exists.
    let profile = format!(
        "SELECT profileImage, profileFirstImage, \
         CASE WHEN length(CAST(profileImage AS BLOB)) \
                   + length(CAST(profileFirstImage AS BLOB)) > {MAX_LIST_BYTES} \
              THEN '1' ELSE '0' END AS __oversize \
         FROM {USERPROFILE} WHERE useruuid = ? LIMIT 1"
    );
    if let Some(row) = sqlx::query(&profile).bind(id).fetch_optional(pool).await? {
        guard.row()?;
        guard.oversize(&row)?;
        let image = any_cell(&row, "profileImage")?.to_string();
        let first = any_cell(&row, "profileFirstImage")?.to_string();
        let bytes = image.len() + first.len();
        guard.keep(bytes, image)?;
        guard.keep(0, first)?;
    }

    Ok(())
}

/// The bounds one list read keeps, charged across every query it runs. All
/// three backends' list reads carry it; the MySQL half never calls
/// [`ListGuard::oversize`], because the six tables' declared column lengths
/// put every row far under the byte bound and a flag that could never fire is
/// dead code there.
pub(super) struct ListGuard<T> {
    rows: usize,
    bytes: usize,
    items: Vec<T>,
}

impl<T> ListGuard<T> {
    pub(super) fn new() -> Self {
        Self {
            rows: 0,
            bytes: 0,
            items: Vec::new(),
        }
    }

    /// Count a fetched row and refuse one past the bound.
    pub(super) fn row(&mut self) -> Result<(), StoreError> {
        self.rows += 1;
        if self.rows > MAX_LIST_ROWS {
            ferroan_diag::refuse(
                ferroan_diag::PROFILES_ROWS,
                ferroan_diag::Kind::Hard,
                MAX_LIST_ROWS as u64,
                self.rows as u64,
                "profiles",
            );
            return Err(StoreError::Rows);
        }
        Ok(())
    }

    /// Refuse a row whose declared text is already past the byte bound, before
    /// its values are decoded.
    fn oversize(&self, row: &SqliteRow) -> Result<(), StoreError> {
        let oversize: String = row.try_get("__oversize")?;
        if oversize == "1" {
            ferroan_diag::refuse(
                ferroan_diag::PROFILES_ROW_BYTES,
                ferroan_diag::Kind::Hard,
                MAX_LIST_BYTES as u64,
                (MAX_LIST_BYTES + 1) as u64,
                "profiles",
            );
            return Err(StoreError::RowBytes);
        }
        Ok(())
    }

    /// Charge bytes and keep an item, refusing the one that would pass the bound.
    pub(super) fn keep(&mut self, bytes: usize, item: T) -> Result<(), StoreError> {
        let total = self.bytes.saturating_add(bytes);
        if total > MAX_LIST_BYTES {
            ferroan_diag::refuse(
                ferroan_diag::PROFILES_ROW_BYTES,
                ferroan_diag::Kind::Hard,
                MAX_LIST_BYTES as u64,
                total as u64,
                "profiles",
            );
            return Err(StoreError::RowBytes);
        }
        self.bytes = total;
        self.items.push(item);
        Ok(())
    }

    pub(super) fn into_items(self) -> Vec<T> {
        self.items
    }
}

#[cfg(test)]
mod tests {
    use super::super::convert::Cast;
    use super::*;

    /// The classification the five single-row reads turn on, asserted directly
    /// rather than through a database. A refusal about a value ends the fill and
    /// leaves the model at the caller's values, which is what the pin's own catch
    /// answers; a query that never ran, a column the SELECT names and the row does
    /// not carry, and a bound the read passed are all reported instead, because
    /// answering an empty or default model over them would read a failure as an
    /// absence.
    #[test]
    fn a_value_refusal_ends_the_fill_and_a_schema_mismatch_does_not() {
        assert!(ends_the_fill(&StoreError::Cast(Cast::InvalidCast)));
        assert!(ends_the_fill(&StoreError::Number(Convert::Format)));
        assert!(ends_the_fill(&StoreError::Db(sqlx::Error::Decode(
            "the column holds a class the driver will not render".into(),
        ))));
        assert!(ends_the_fill(&StoreError::Db(sqlx::Error::ColumnDecode {
            index: "creationdate".to_string(),
            source: "the text is not a number".into(),
        })));

        assert!(!ends_the_fill(&StoreError::Db(
            sqlx::Error::ColumnNotFound("no such column: priceforlisting".to_string(),)
        )));
        assert!(!ends_the_fill(&StoreError::Db(sqlx::Error::Io(
            std::io::Error::other("a pool that timed out",)
        ))));
        assert!(!ends_the_fill(&StoreError::Rows));
        assert!(!ends_the_fill(&StoreError::RowBytes));
        assert!(!ends_the_fill(&StoreError::Backend));
    }
}

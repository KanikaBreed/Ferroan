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
//   Source/OpenSim.Data/IXInventoryData.cs
//   Source/OpenSim.Data.SQLite/SQLiteXInventoryData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.SQLite/SQLiteFramework.cs
//   Source/OpenSim.Data.MySQL/MySQLXInventoryData.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLFramework.cs (`ExecuteNonQuery`)
//   Source/OpenSim.Data/DBGuids.cs (`FromDB`)
//   Source/OpenSim.Framework/Util.cs (`TruncateUtf16`)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IXInventoryData` for the `inventoryfolders` and `inventoryitems` tables,
//! on SQLite (`XInventoryStore`) and on MySQL (`InventoryStore` version 8,
//! whose migrations start at 7). PostgreSQL is P1.5c and [`InventoryStore::open`]
//! refuses it.
//!
//! The store does not run the migrations either backend's plugin runs;
//! [`ferroan_db::Pool::open`] requires the version this build expects. A write
//! is a `REPLACE` of every column of the row, so storing a folder or an item
//! that is already there replaces the whole row and then adds one to the parent
//! folder's version. A read projects the table's columns in the table's order,
//! the measured ones under a `CASE WHEN` that answers NULL once the row's own
//! text passes the bound so a refused row's cells are never copied, with one
//! term per field-list entry, in the order the caller named them, and has no
//! `ORDER BY`: the rows come back in whatever order the engine returns.
//!
//! `SQLiteXInventoryData` and `MySQLXInventoryData` each ignore the realm they
//! are given and name `inventoryfolders` and `inventoryitems` themselves, so
//! there is nothing here to configure. The two tables are fixed. The pin's
//! MySQL folder handler runs the `InventoryStore` migrations when it is
//! constructed (`MySQLGenericTableHandler.cs` 70-81); this store never does,
//! and the pool gate has already required the version.
//!
//! Two length cuts happen before a write, as they do in the pin. A folder name
//! is cut to 64 UTF-16 code units with `Substring`, which can end inside a
//! surrogate pair; the pin stores that lone high surrogate as UTF-8, where it
//! becomes U+FFFD (TB82), and [`substring_units`] returns the same replacement.
//! An item name and description are cut to 64 and 128 with `Util.TruncateUtf16`,
//! which leaves out a character that would not fit. `creatorID` is not cut at
//! the pin, so this does not cut it either; the caller bounds it.
//!
//! Every value is bound as text, as the pin's `fi.GetValue(row).ToString()`
//! does. The integer columns have INTEGER affinity on SQLite and convert the
//! text on the way in, so the stored row holds an integer; on MySQL the column
//! types convert it, and `STRICT_TRANS_TABLES` refuses text that is not a
//! number where an integer column is, as the pin's own write meets it.
//!
//! The two backends differ in three answers, each branch below naming its pin
//! lines. Active gestures test `flags & 1` on MySQL
//! (`MySQLXInventoryData.cs` 197) and `flags = 1` on SQLite
//! (`SQLiteXInventoryData.cs` 210), so an item whose `flags` is 3 or more and
//! odd is active on MySQL and not on SQLite. Asset permissions are the SQL
//! `bit_or` of the pin's MySQL statement (218) and a row-by-row OR on SQLite
//! (225-237). An empty field list answers an empty result on
//! MySQL, whose `Get` and `Delete` return before building a statement
//! (`MySQLGenericTableHandler.cs` 162, 353), and is a refused statement on
//! SQLite. Both backends' `DeleteItems(string, string)` reach the field-list
//! override and add one to each affected folder's version once; the commented
//! out call in the one-field override would have counted the first folder
//! twice (`MySQLXInventoryData.cs` 142-143).
//!
//! A uuid cell that is not uuid text reads as the zero UUID here on both
//! backends, and the pin answers the same whenever its connection reads the
//! columns as text: SQLite's converter seeds the zero UUID and parses into
//! it, and MySQL's `DBGuid.FromDB` returns the `out` parameter of the same
//! `UUID.TryParse`, which the pin's package assigns the zero UUID on failure
//! (probed: the cached `UtopiaSkye.OpenMetaverse.Types` 1.2.9 assigns it).
//! On MySQL the pin's answer for the seven `char(36)` uuid columns — the
//! item's `inventoryID`, `avatarID`, `parentFolderID` and `experienceID`, the
//! folder's `folderID`, `agentID` and `parentFolderID` — also depends on the
//! connection's Guid mode. Under the connector's default (`Old Guids` unset,
//! GuidFormat Char36) MySqlConnector maps those columns to `Guid` and throws
//! `FormatException: Could not parse CHAR(36) value as Guid` on text that is
//! not dashed hex — `not-a-uuid`, `''` and the compact spelling this store
//! parses included — so the pin's whole read fails (probed through the pin's
//! own plugin; the pin states the rule itself at `MySQLSimulationData.cs` 470
//! and `MySQLRegionLoadBadRowsTests.cs` 157). Under `Old Guids=true` the
//! column comes back as text, `FromDB`'s `UUID.TryParse` branch runs, and the
//! pin answers what this store answers. The two `varchar(36)` columns
//! (`assetID`, `groupID`) read as text under either mode (probed: the
//! cross-read's spelling phase passes on the default connection). This store
//! reads every uuid column as text in either mode, so it keeps the pin's
//! text-mode answer — the mode the shipped example configs carry
//! (`GridServer.ini.example` 830, `GridCommon.ini.example` 19: `Old
//! Guids=true`) — and diverges from the connector's default mode on a
//! `char(36)` cell; whether the store should follow the key instead
//! (`ferroan_db` accepts and ignores it, `crates/ferroan-db/src/connect.rs`
//! 172) is the manager's: D176 records the rule kept here, the divergence and
//! both probed answers (`docs/found/Q28b.md`). TB263's mute-list Failure is
//! this connector rule and not a null `out` parameter:
//! `MuteList.MuteID` is `char(36)` (`fixtures/db/mysql/schema.sql` 85). A
//! NULL uuid cell reads as the zero UUID on both as well: SQLite's converter
//! parses a NULL into its seed, MySQL's converter skips the cell before the
//! field keeps its struct default, and the connector's Guid reader is not
//! reached for a NULL (probed in both modes).
//!
//! One answer differs on a database error rather than on a row. The pin's
//! MySQL writes run through `ExecuteNonQuery`, which catches every statement
//! error and answers 0 (`MySQLFramework.cs` 89-107, the same swallow as
//! `IncrementFolderVersion`), so a `REPLACE`, a `DELETE` or a move whose
//! statement the server refuses answers false there. This store propagates
//! the database error, because a write that cannot be recorded is a failure
//! the caller must see (D172). Every statement the server accepts the two
//! answer alike; the split is confined to the refused ones — the oversized
//! `new_parent` the cross-read pins in both shapes, and an uncut write cell
//! past its declared width, `creatorID`'s `varchar(255)` included.

use std::collections::HashSet;

use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::mysql::{MySqlPool, MySqlRow};
use sqlx::sqlite::{SqlitePool, SqliteRow};
use uuid::Uuid;

use ferroan_db::{Backend, Pool};

use super::model::{FOLDER_COLUMNS, Folder, ITEM_COLUMNS, Item};
use crate::groups::omv_uuid;

/// Field-list entries per read or delete (`inventory.fields`).
pub const MAX_FIELDS: usize = 256;

/// Rows kept per read (`inventory.rows`).
pub const MAX_ROWS: usize = 100_000;

/// Text bytes a read measures and keeps (`inventory.row-bytes`): the bytes of
/// every text cell of the rows it reads, counted per row before the row is
/// decoded and across the rows of the read. The uuid columns count too, as
/// SQLite does not bound a cell by its declared type.
pub const MAX_ROW_BYTES: usize = 64 * 1024 * 1024;

/// The column every read carries for the row bound: the bytes of the row's own
/// text, measured by the engine, which the row reader checks before it decodes
/// any of it. The measured columns are projected under a `CASE WHEN` that
/// answers NULL once the row's own total passes `MAX_ROW_BYTES`, so a refused
/// row's cells reach the driver as NULL and none of them is copied.
/// `crates/ferroan-services/src/avatar/store.rs` bounds its read the same way,
/// with a `CASE WHEN` around each column.
const TEXT_BYTES: &str = "ferroan_text_bytes";

/// The item columns the row bound measures: the name, the description and
/// `creatorID`, plus the six uuid columns. The schema declares those
/// `varchar(36)` and `char(36)`, which SQLite does not enforce, and the pin's
/// own `MoveItem` binds the caller's text into `parentFolderID` without a cut
/// (`SQLiteXInventoryData.cs` 182-203), so a uuid cell is text of unbounded
/// length like any other. The list is the one enumeration the measurement and
/// the projection share, so the two cannot drift.
const ITEM_MEASURED: &[&str] = &[
    "inventoryName",
    "inventoryDescription",
    "creatorID",
    "assetID",
    "groupID",
    "inventoryID",
    "parentFolderID",
    "avatarID",
    "experienceID",
];

/// The folder columns the row bound measures: the name plus the three uuid
/// columns, for the reason the item's six are in `ITEM_MEASURED`.
const FOLDER_MEASURED: &[&str] = &["folderName", "folderID", "agentID", "parentFolderID"];

/// The bytes of one row's measured text, as the backend measures them: the sum
/// of the byte lengths of the measured cells. `select` carries it as the bound's
/// column and wraps every measured cell in a `CASE WHEN` on it.
///
/// SQLite's `length(CAST(... AS BLOB))` is the cell's bytes. MySQL's
/// `octet_length` is the same measurement, cast to a signed bigint so the sum
/// is one width the bound's read always decodes. The declared types bound a
/// cell on MySQL's fixture schema (`varchar(64)`, `char(36)` and the rest in
/// `fixtures/db/mysql/schema.sql`) and bound none on SQLite's; the measurement
/// runs on both, because a restored backup or an altered table is outside the
/// schema this build was checked against.
fn measured_bytes(backend: Backend, measured: &[&str]) -> String {
    measured
        .iter()
        .map(|column| match backend {
            Backend::Sqlite => format!("coalesce(length(CAST(`{column}` AS BLOB)), 0)"),
            Backend::Mysql => {
                format!("coalesce(CAST(octet_length(`{column}`) AS SIGNED), 0)")
            }
            // Unreachable while `open` refuses a PostgreSQL pool; P1.5c
            // replaces this arm with the dialect its cross-read verifies.
            Backend::Postgres => format!("coalesce(length(CAST(`{column}` AS BLOB)), 0)"),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// `AssetType.Gesture`, the asset type `GetActiveGestures` binds.
pub const GESTURE_ASSET_TYPE: i32 = 21;

/// The `flags` value `GetActiveGestures` requires of a gesture.
pub const ACTIVE_GESTURE_FLAGS: i32 = 1;

/// The folder-name cut, in UTF-16 code units.
pub const FOLDER_NAME_UNITS: usize = 64;

/// The item-name cut, in UTF-16 code units.
pub const ITEM_NAME_UNITS: usize = 64;

/// The item-description cut, in UTF-16 code units.
pub const ITEM_DESCRIPTION_UNITS: usize = 128;

const FOLDERS: &str = "inventoryfolders";
const ITEMS: &str = "inventoryitems";
pub(crate) const ROUTE: &str = "inventory";

/// Read every matching row one at a time, under both read bounds. The bound
/// walk is one body over two pools, so it is a macro: [`read_rows`] and
/// [`read_rows_mysql`] are its concrete wrappers, and `$decode` is the row
/// decoder of the pool the walk runs over.
macro_rules! read_table_rows {
    ($pool:expr, $sql:expr, $binds:expr, $decode:expr) => {{
        let mut stream = bind_all(sqlx::query($sql), $binds).fetch($pool);
        let mut result = Vec::new();
        let mut total = 0u64;
        while let Some(row) = stream.try_next().await? {
            if result.len() == MAX_ROWS {
                ferroan_diag::refuse(
                    ferroan_diag::INVENTORY_ROWS,
                    ferroan_diag::Kind::Hard,
                    MAX_ROWS as u64,
                    (MAX_ROWS + 1) as u64,
                    ROUTE,
                );
                return Err(StoreError::Limit);
            }
            // The row's own text, measured by the engine: the projection has
            // already answered NULL for every measured cell of a row past the
            // bound, so the driver copied none of it and refusing here loses
            // nothing the read keeps. The running total counts the same
            // measurement across the rows of the read, so both bounds cover the
            // same columns, the uuid cells of both tables included.
            let declared = row.try_get::<i64, _>(TEXT_BYTES).map_err(StoreError::Db)?;
            if declared > MAX_ROW_BYTES as i64 {
                ferroan_diag::refuse(
                    ferroan_diag::INVENTORY_ROW_BYTES,
                    ferroan_diag::Kind::Hard,
                    MAX_ROW_BYTES as u64,
                    u64::try_from(declared).unwrap_or(u64::MAX),
                    ROUTE,
                );
                return Err(StoreError::Limit);
            }
            total += u64::try_from(declared).unwrap_or(0);
            if total > MAX_ROW_BYTES as u64 {
                ferroan_diag::refuse(
                    ferroan_diag::INVENTORY_ROW_BYTES,
                    ferroan_diag::Kind::Hard,
                    MAX_ROW_BYTES as u64,
                    total,
                    ROUTE,
                );
                return Err(StoreError::Limit);
            }
            result.push(($decode)(&row)?);
        }
        Ok(result)
    }};
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("inventory field list is empty, where the pin's statement is a syntax error")]
    NoFields,
    #[error("inventory field list is longer than the store read limit")]
    FieldList,
    #[error("inventory field is not a column of the inventory tables")]
    Field,
    #[error("inventory read exceeds the store read limit")]
    Limit,
    #[error("this inventory store is not {0}")]
    Backend(&'static str),
    #[error("inventory database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("inventory row is not readable: {0}")]
    Row(String),
}

/// The `inventoryfolders` and `inventoryitems` tables, on SQLite or MySQL.
pub struct InventoryStore {
    pool: Pool,
}

impl InventoryStore {
    /// Open the store over a pool that already holds the inventory tables:
    /// `XInventoryStore` on SQLite, `InventoryStore` on MySQL. This does not
    /// migrate the database.
    ///
    /// The pin's PostgreSQL plugin is P1.5c, so this refuses a PostgreSQL pool
    /// rather than guessing at its dialect.
    pub fn open(pool: Pool) -> Result<Self, StoreError> {
        match pool.backend() {
            Backend::Sqlite | Backend::Mysql => Ok(Self { pool }),
            Backend::Postgres => Err(StoreError::Backend("sqlite or mysql")),
        }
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

    fn sqlite(&self) -> Result<&SqlitePool, StoreError> {
        self.pool
            .sqlite()
            .ok_or(StoreError::Db(sqlx::Error::PoolClosed))
    }

    fn mysql(&self) -> Result<&MySqlPool, StoreError> {
        self.pool
            .mysql()
            .ok_or(StoreError::Db(sqlx::Error::PoolClosed))
    }

    /// Run one statement on this store's backend and report whether it changed
    /// a row.
    async fn execute(&self, sql: &str, values: &[&str]) -> Result<bool, StoreError> {
        match self.backend() {
            Backend::Sqlite => write(self.sqlite()?, sql, values).await,
            Backend::Mysql => write_mysql(self.mysql()?, sql, values).await,
            Backend::Postgres => Err(StoreError::Backend("sqlite or mysql")),
        }
    }

    /// `GetFolder(field, val)`: the folders whose `field` is `val`.
    pub async fn get_folder(&self, field: &str, val: &str) -> Result<Vec<Folder>, StoreError> {
        self.get_folders(&[field], &[val]).await
    }

    /// `GetFolders(fields, vals)`: the folders matching every term.
    ///
    /// A field name is matched against the table's own columns without case,
    /// as both engines match them, and resolved to the column's own spelling,
    /// so no caller text reaches the statement. Unequal lengths match nothing,
    /// as the pin's `Get` returns an empty array there. An empty field list is
    /// an empty result on MySQL, whose `Get` returns before building a
    /// statement, and the refused `NoFields` on SQLite, whose statement is a
    /// syntax error there.
    pub async fn get_folders(
        &self,
        fields: &[&str],
        vals: &[&str],
    ) -> Result<Vec<Folder>, StoreError> {
        let Some(columns) = plan(self.backend(), FOLDER_COLUMNS, fields, vals)? else {
            return Ok(Vec::new());
        };
        let terms = where_sql(&columns);
        match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let sql = select(
                    Backend::Sqlite,
                    FOLDERS,
                    FOLDER_COLUMNS,
                    FOLDER_MEASURED,
                    &terms,
                );
                read_rows(pool, &sql, vals, decode_folder).await
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                let sql = select(
                    Backend::Mysql,
                    FOLDERS,
                    FOLDER_COLUMNS,
                    FOLDER_MEASURED,
                    &terms,
                );
                read_rows_mysql(pool, &sql, vals, decode_folder_mysql).await
            }
            Backend::Postgres => Err(StoreError::Backend("sqlite or mysql")),
        }
    }

    /// `GetItems(fields, vals)`: the items matching every term.
    pub async fn get_items(&self, fields: &[&str], vals: &[&str]) -> Result<Vec<Item>, StoreError> {
        let Some(columns) = plan(self.backend(), ITEM_COLUMNS, fields, vals)? else {
            return Ok(Vec::new());
        };
        let terms = where_sql(&columns);
        match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let sql = select(Backend::Sqlite, ITEMS, ITEM_COLUMNS, ITEM_MEASURED, &terms);
                read_rows(pool, &sql, vals, decode_item).await
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                let sql = select(Backend::Mysql, ITEMS, ITEM_COLUMNS, ITEM_MEASURED, &terms);
                read_rows_mysql(pool, &sql, vals, decode_item_mysql).await
            }
            Backend::Postgres => Err(StoreError::Backend("sqlite or mysql")),
        }
    }

    /// `StoreFolder(folder)`: replace the row, then add one to the parent
    /// folder's version.
    ///
    /// The name is cut to 64 UTF-16 code units first. The pin mutates the
    /// caller's object with the cut name; this leaves the argument alone. The
    /// version increment is a separate statement whose result the pin ignores,
    /// so a missing parent leaves the write successful and unrecorded.
    pub async fn store_folder(&self, folder: &Folder) -> Result<bool, StoreError> {
        // In column order; the last is the parent the version belongs to.
        let parent = folder.parent_folder_id.to_string();
        let owned = [
            substring_units(&folder.folder_name, FOLDER_NAME_UNITS),
            folder.kind.to_string(),
            folder.version.to_string(),
            folder.folder_id.to_string(),
            folder.agent_id.to_string(),
            parent.clone(),
        ];
        let values: Vec<&str> = owned.iter().map(String::as_str).collect();
        let sql = replace_sql(FOLDERS, FOLDER_COLUMNS);
        self.replace_and_increment(&sql, &values, &parent).await
    }

    /// `StoreItem(item)`: replace the row, then add one to the parent folder's
    /// version.
    ///
    /// The name and the description are cut to 64 and 128 UTF-16 code units
    /// with `Util.TruncateUtf16`. `creatorID` is not cut, as the pin does not
    /// cut it.
    pub async fn store_item(&self, item: &Item) -> Result<bool, StoreError> {
        // In column order; the parent is the eighteenth, where the version
        // increment reads it again.
        let parent = item.parent_folder_id.to_string();
        let owned = [
            item.asset_id.to_string(),
            item.asset_type.to_string(),
            truncate_utf16(&item.inventory_name, ITEM_NAME_UNITS),
            truncate_utf16(&item.inventory_description, ITEM_DESCRIPTION_UNITS),
            item.inventory_next_permissions.to_string(),
            item.inventory_current_permissions.to_string(),
            item.inv_type.to_string(),
            item.creator_id.clone(),
            item.inventory_base_permissions.to_string(),
            item.inventory_everyone_permissions.to_string(),
            item.sale_price.to_string(),
            item.sale_type.to_string(),
            item.creation_date.to_string(),
            item.group_id.to_string(),
            item.group_owned.to_string(),
            item.flags.to_string(),
            item.inventory_id.to_string(),
            parent.clone(),
            item.avatar_id.to_string(),
            item.inventory_group_permissions.to_string(),
            item.experience_id.to_string(),
        ];
        let values: Vec<&str> = owned.iter().map(String::as_str).collect();
        let sql = replace_sql(ITEMS, ITEM_COLUMNS);
        self.replace_and_increment(&sql, &values, &parent).await
    }

    /// `DeleteFolders(field, val)`: delete the folders whose `field` is `val`.
    ///
    /// The folder handler does not override `Delete`, so no version is added
    /// here, as the pin adds none.
    pub async fn delete_folder(&self, field: &str, val: &str) -> Result<bool, StoreError> {
        self.delete_folders(&[field], &[val]).await
    }

    /// `DeleteFolders(fields, vals)`: delete every folder matching the terms.
    pub async fn delete_folders(&self, fields: &[&str], vals: &[&str]) -> Result<bool, StoreError> {
        let Some(columns) = plan(self.backend(), FOLDER_COLUMNS, fields, vals)? else {
            return Ok(false);
        };
        let sql = format!("DELETE FROM {FOLDERS} WHERE {}", where_sql(&columns));
        match self.backend() {
            Backend::Sqlite => write(self.sqlite()?, &sql, vals).await,
            Backend::Mysql => write_mysql(self.mysql()?, &sql, vals).await,
            Backend::Postgres => Err(StoreError::Backend("sqlite or mysql")),
        }
    }

    /// `DeleteItems(field, val)`: delete every item whose `field` is `val`.
    ///
    /// This adds one to each affected folder's version, like the field-list
    /// form, on both backends. The pin's own comment says the one-field call
    /// goes on to `Delete(string[], string[])`, and that call is the override
    /// below, so the increment it comments out would have counted the same
    /// folders twice (`MySQLXInventoryData.cs` 142-143,
    /// `SQLiteXInventoryData.cs` 157-158; the delegation is
    /// `MySQLGenericTableHandler.cs` 341-344 and
    /// `SQLiteGenericTableHandler.cs` 287-290). The pin reads the matching
    /// items twice on this path and once here; the second read is the same
    /// statement, and only a row deleted between the two could tell them
    /// apart.
    pub async fn delete_item(&self, field: &str, val: &str) -> Result<bool, StoreError> {
        self.delete_items(&[field], &[val]).await
    }

    /// `DeleteItems(fields, vals)`: delete every item matching the terms, then
    /// add one to the version of each folder the items were in.
    ///
    /// A folder that held more than one of the deleted items is incremented
    /// once. Nothing matching leaves the rows and the versions alone and
    /// answers false.
    pub async fn delete_items(&self, fields: &[&str], vals: &[&str]) -> Result<bool, StoreError> {
        let Some(columns) = plan(self.backend(), ITEM_COLUMNS, fields, vals)? else {
            return Ok(false);
        };
        let terms = where_sql(&columns);
        let found = match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let statement = select(Backend::Sqlite, ITEMS, ITEM_COLUMNS, ITEM_MEASURED, &terms);
                read_rows(pool, &statement, vals, decode_item).await?
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                let statement = select(Backend::Mysql, ITEMS, ITEM_COLUMNS, ITEM_MEASURED, &terms);
                read_rows_mysql(pool, &statement, vals, decode_item_mysql).await?
            }
            Backend::Postgres => return Err(StoreError::Backend("sqlite or mysql")),
        };
        if found.is_empty() {
            return Ok(false);
        }
        let sql = format!("DELETE FROM {ITEMS} WHERE {terms}");
        match self.backend() {
            Backend::Sqlite => {
                if !write(self.sqlite()?, &sql, vals).await? {
                    return Ok(false);
                }
            }
            Backend::Mysql => {
                if !write_mysql(self.mysql()?, &sql, vals).await? {
                    return Ok(false);
                }
            }
            Backend::Postgres => return Err(StoreError::Backend("sqlite or mysql")),
        }
        self.increment_deleted_parents(&found).await?;
        Ok(true)
    }

    /// Add one to the version of each folder the deleted items were in. A set,
    /// as the pin's `HashSet<UUID>` is: a linear scan over the parents found so
    /// far is quadratic in the rows one delete matches, and the row bound
    /// allows 100,000 of them.
    async fn increment_deleted_parents(&self, found: &[Item]) -> Result<(), StoreError> {
        let mut seen: HashSet<Uuid> = HashSet::new();
        for item in found {
            if !seen.insert(item.parent_folder_id) {
                continue;
            }
            let parent = item.parent_folder_id.to_string();
            self.increment_folder_version(&parent).await?;
        }
        Ok(())
    }

    /// `MoveItem(id, newParentFolderID)`: put one item in another folder.
    ///
    /// Both ids are text, as the pin binds them. Adds one to the old and to
    /// the new parent. An item that is not there answers false and writes
    /// nothing. On SQLite the lookup is case-sensitive and a `new_parent` that
    /// names no folder is stored as text and its version increment matches
    /// nothing; on MySQL the table's collation matches the lookup without
    /// case, and `STRICT_TRANS_TABLES` refuses a `new_parent` the `char(36)`
    /// column cannot hold: this answers the database error, and the pin's own
    /// write meets the same refusal and answers false, its `ExecuteNonQuery`
    /// swallowing the statement (`MySQLFramework.cs` 89-107; probed).
    pub async fn move_item(&self, id: &str, new_parent: &str) -> Result<bool, StoreError> {
        let old = match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let statement = select(
                    Backend::Sqlite,
                    ITEMS,
                    ITEM_COLUMNS,
                    ITEM_MEASURED,
                    "`inventoryID` = ?",
                );
                let found = read_rows(pool, &statement, &[id], decode_item).await?;
                match found.first() {
                    Some(item) => item.parent_folder_id.to_string(),
                    None => return Ok(false),
                }
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                let statement = select(
                    Backend::Mysql,
                    ITEMS,
                    ITEM_COLUMNS,
                    ITEM_MEASURED,
                    "`inventoryID` = ?",
                );
                let found = read_rows_mysql(pool, &statement, &[id], decode_item_mysql).await?;
                match found.first() {
                    Some(item) => item.parent_folder_id.to_string(),
                    None => return Ok(false),
                }
            }
            Backend::Postgres => return Err(StoreError::Backend("sqlite or mysql")),
        };
        self.apply_move(ITEMS, "inventoryID", id, new_parent, &old)
            .await
    }

    /// `MoveFolder(id, newParentFolderID)`: put one folder in another folder.
    ///
    /// Adds one to the old and to the new parent, as `MoveItem` does, with the
    /// same per-backend lookup and write.
    pub async fn move_folder(&self, id: &str, new_parent: &str) -> Result<bool, StoreError> {
        let old = match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let statement = select(
                    Backend::Sqlite,
                    FOLDERS,
                    FOLDER_COLUMNS,
                    FOLDER_MEASURED,
                    "`folderID` = ?",
                );
                let found = read_rows(pool, &statement, &[id], decode_folder).await?;
                match found.first() {
                    Some(folder) => folder.parent_folder_id.to_string(),
                    None => return Ok(false),
                }
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                let statement = select(
                    Backend::Mysql,
                    FOLDERS,
                    FOLDER_COLUMNS,
                    FOLDER_MEASURED,
                    "`folderID` = ?",
                );
                let found = read_rows_mysql(pool, &statement, &[id], decode_folder_mysql).await?;
                match found.first() {
                    Some(folder) => folder.parent_folder_id.to_string(),
                    None => return Ok(false),
                }
            }
            Backend::Postgres => return Err(StoreError::Backend("sqlite or mysql")),
        };
        self.apply_move(FOLDERS, "folderID", id, new_parent, &old)
            .await
    }

    /// `GetActiveGestures(principalID)`: the principal's gesture items that are
    /// flagged active.
    ///
    /// Asset type 21 for the principal asked for, and the backend's own test
    /// of the active flag: MySQL's plugin tests `flags & 1`
    /// (`MySQLXInventoryData.cs` 197), so a gesture whose `flags` is 3, 5 or
    /// any other odd value is active there, while SQLite's plugin compares
    /// `flags = 1` exactly (`SQLiteXInventoryData.cs` 210) and an odd value
    /// above 1 is not active. An item of another type, or a gesture the test
    /// refuses, is not returned, and neither is one held by another principal.
    pub async fn get_active_gestures(&self, principal_id: Uuid) -> Result<Vec<Item>, StoreError> {
        let principal = principal_id.to_string();
        let asset_type = GESTURE_ASSET_TYPE.to_string();
        match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let sql = select(
                    Backend::Sqlite,
                    ITEMS,
                    ITEM_COLUMNS,
                    ITEM_MEASURED,
                    "`avatarID` = ? AND `assetType` = ? AND `flags` = ?",
                );
                let flags = ACTIVE_GESTURE_FLAGS.to_string();
                read_rows(
                    pool,
                    &sql,
                    &[principal.as_str(), asset_type.as_str(), flags.as_str()],
                    decode_item,
                )
                .await
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                let sql = select(
                    Backend::Mysql,
                    ITEMS,
                    ITEM_COLUMNS,
                    ITEM_MEASURED,
                    &format!(
                        "`avatarID` = ? AND `assetType` = ? AND `flags` & {ACTIVE_GESTURE_FLAGS}"
                    ),
                );
                read_rows_mysql(
                    pool,
                    &sql,
                    &[principal.as_str(), asset_type.as_str()],
                    decode_item_mysql,
                )
                .await
            }
            Backend::Postgres => Err(StoreError::Backend("sqlite or mysql")),
        }
    }

    /// `GetAssetPermissions(principalID, assetID)`: the OR of
    /// `inventoryCurrentPermissions` over the principal's items with that
    /// asset.
    ///
    /// No matching row answers 0, and one row answers its own permissions.
    /// The two plugins compute the OR differently and observably: MySQL's runs
    /// the SQL `bit_or` of the column, grouped by `assetID`, and reads the one
    /// group's value (`MySQLXInventoryData.cs` 218-234), so a value past int32
    /// is the pin's `OverflowException` and this refuses it as a row error; a
    /// group whose every cell is NULL is not a throw — MySQL 8.4's `bit_or`
    /// answers 0 for such a group rather than NULL (probed over the pin's own
    /// statement) — and this answers 0 with it. SQLite's selects the column
    /// row by row and ORs in the plugin (`SQLiteXInventoryData.cs` 225-237),
    /// where a NULL cell is the same throw.
    pub async fn get_asset_permissions(
        &self,
        principal_id: Uuid,
        asset_id: Uuid,
    ) -> Result<i32, StoreError> {
        let principal = principal_id.to_string();
        let asset = asset_id.to_string();
        match self.backend() {
            Backend::Sqlite => {
                let pool = self.sqlite()?;
                let sql = format!(
                    "SELECT `inventoryCurrentPermissions` FROM {ITEMS} \
                     WHERE `avatarID` = ? AND `assetID` = ?"
                );
                let mut stream = sqlx::query(&sql)
                    .bind(principal.as_str())
                    .bind(asset.as_str())
                    .fetch(pool);
                let mut permissions = 0i32;
                let mut kept = 0usize;
                while let Some(row) = stream.try_next().await? {
                    kept += 1;
                    if kept > MAX_ROWS {
                        ferroan_diag::refuse(
                            ferroan_diag::INVENTORY_ROWS,
                            ferroan_diag::Kind::Hard,
                            MAX_ROWS as u64,
                            (MAX_ROWS + 1) as u64,
                            ROUTE,
                        );
                        return Err(StoreError::Limit);
                    }
                    permissions |= cell_int(&row, "inventoryCurrentPermissions")?;
                }
                Ok(permissions)
            }
            Backend::Mysql => {
                let pool = self.mysql()?;
                // The pin's own aggregate, statement for statement. One group
                // comes back at most: every matching row has the same
                // `assetID` under the table's own collation, which also
                // governs the `GROUP BY`, and the pin reads the first row and
                // ignores any rest. The bound needs no row cap here because
                // the statement keeps no row's text: one aggregate cell,
                // bounded by the column's `int unsigned`.
                let sql = format!(
                    "SELECT bit_or(`inventoryCurrentPermissions`) AS `inventoryCurrentPermissions` \
                     FROM {ITEMS} WHERE `avatarID` = ? AND `assetID` = ? GROUP BY `assetID`"
                );
                let row = sqlx::query(&sql)
                    .bind(principal.as_str())
                    .bind(asset.as_str())
                    .fetch_optional(pool)
                    .await?;
                let Some(row) = row else {
                    return Ok(0);
                };
                cell_bit_or(&row, "inventoryCurrentPermissions")
            }
            Backend::Postgres => Err(StoreError::Backend("sqlite or mysql")),
        }
    }

    /// `Replace` the row, then add one to the parent folder's version, the
    /// tail both stores share (`MySQLXInventoryData.cs` 239-247 and 283-291,
    /// `SQLiteXInventoryData.cs` 138-146 and 251-261).
    async fn replace_and_increment(
        &self,
        sql: &str,
        values: &[&str],
        parent: &str,
    ) -> Result<bool, StoreError> {
        if !self.execute(sql, values).await? {
            return Ok(false);
        }
        self.increment_folder_version(parent).await?;
        Ok(true)
    }

    /// The write both moves share: change the parent, then add one to the old
    /// and to the new. The new parent is the text the caller passed, as the
    /// pin binds it, so a value that names no folder increments nothing.
    ///
    /// The pin reads `ExecuteNonQuery(cmd) == 0` as false
    /// (`MySQLXInventoryData.cs` 181-182, `SQLiteXInventoryData.cs` 196-197),
    /// and this answers the rows the driver reports the same way. A move that
    /// changes nothing reports the matched row on every engine here: SQLite's
    /// `UPDATE` counts the row it wrote, and on MySQL both drivers report
    /// matched rows rather than changed ones — sqlx asks for `CLIENT_FOUND_ROWS`
    /// and the pin's `MySqlConnector` answers the same, probed: a no-op move
    /// says true through the pin's own plugin. So a move to the folder the row
    /// is already in answers true and adds one to that folder's version twice,
    /// on both sides. A statement the server refuses — a `new_parent` the
    /// `char(36)` column cannot hold under `STRICT_TRANS_TABLES`, probed —
    /// answers false through the pin, whose `ExecuteNonQuery` swallows the
    /// error (`MySQLFramework.cs` 89-107), and a database error here.
    /// `inventory_mysql_plugins_cross_read` compares the two answers on one
    /// move each way.
    async fn apply_move(
        &self,
        table: &'static str,
        key: &'static str,
        id: &str,
        new_parent: &str,
        old_parent: &str,
    ) -> Result<bool, StoreError> {
        let update = format!("UPDATE {table} SET `parentFolderID` = ? WHERE `{key}` = ?");
        if !self.execute(&update, &[new_parent, id]).await? {
            return Ok(false);
        }
        self.increment_folder_version(old_parent).await?;
        self.increment_folder_version(new_parent).await?;
        Ok(true)
    }

    /// `IncrementFolderVersion`: one statement whose result the pin ignores, so
    /// a folder that is not there leaves the write successful and unrecorded
    /// (`MySQLXInventoryData.cs` 303-333, `SQLiteXInventoryData.cs` 296-313).
    /// The pin swallows the statement's exceptions there; this propagates a
    /// database error, because a write that cannot be recorded is a failure
    /// the caller must see (D172); the two answer alike on every statement the
    /// server accepts.
    async fn increment_folder_version(&self, folder_id: &str) -> Result<(), StoreError> {
        let sql = format!("UPDATE {FOLDERS} SET version = version + 1 WHERE `folderID` = ?");
        self.execute(&sql, &[folder_id]).await?;
        Ok(())
    }
}

/// Run one statement on the SQLite pool and report whether it changed a row,
/// which is what the pin's `ExecuteNonQuery(cmd, connection) > 0` answers.
async fn write(pool: &SqlitePool, sql: &str, values: &[&str]) -> Result<bool, StoreError> {
    Ok(bind_all(sqlx::query(sql), values)
        .execute(pool)
        .await?
        .rows_affected()
        > 0)
}

/// The same write on the MySQL pool. What `rows_affected` counts for an
/// `UPDATE` that changes nothing is engine-specific; [`InventoryStore::apply_move`]
/// records the difference and its cross-read compares it.
async fn write_mysql(pool: &MySqlPool, sql: &str, values: &[&str]) -> Result<bool, StoreError> {
    Ok(bind_all(sqlx::query(sql), values)
        .execute(pool)
        .await?
        .rows_affected()
        > 0)
}

/// The terms of a field list, resolved to the table's own column spellings.
///
/// `None` means the lengths do not match, where the pin reads no name at all:
/// `Get` returns an empty array and `Delete` returns false. An empty list is
/// `None` on MySQL, whose `Get` and `Delete` answer an empty result before
/// building a statement (`MySQLGenericTableHandler.cs` 162, 353), and the
/// refused `NoFields` on SQLite and PostgreSQL, whose statements are syntax
/// errors there. A name that is not a column is refused on every backend,
/// because the pin's statement fails on it.
pub(crate) fn plan(
    backend: Backend,
    columns: &'static [&'static str],
    fields: &[&str],
    vals: &[&str],
) -> Result<Option<Vec<&'static str>>, StoreError> {
    if fields.is_empty() {
        if backend == Backend::Mysql {
            return Ok(None);
        }
        return Err(StoreError::NoFields);
    }
    if fields.len() > MAX_FIELDS {
        ferroan_diag::refuse(
            ferroan_diag::INVENTORY_FIELDS,
            ferroan_diag::Kind::Hard,
            MAX_FIELDS as u64,
            fields.len() as u64,
            ROUTE,
        );
        return Err(StoreError::FieldList);
    }
    if fields.len() != vals.len() {
        return Ok(None);
    }
    let mut resolved = Vec::with_capacity(fields.len());
    for field in fields {
        let Some(column) = columns
            .iter()
            .copied()
            .find(|column| column.eq_ignore_ascii_case(field))
        else {
            return Err(StoreError::Field);
        };
        resolved.push(column);
    }
    Ok(Some(resolved))
}

/// The read's projection: every column of the table in the table's order, the
/// measured ones wrapped in a `CASE WHEN` that answers NULL once the row's own
/// measured total passes `MAX_ROW_BYTES`, and the total itself as the one
/// column `read_rows` checks before it decodes any of the row. A `select *`
/// would make the driver duplicate every column value before that check runs,
/// copying the oversized cell the bound exists to keep out; the wrapped
/// projection answers NULL for it instead, as
/// `crates/ferroan-services/src/avatar/store.rs` does. The total column is
/// read by name and ignored by the decoders, and the rows and the values of a
/// kept row are the ones the pin reads.
fn select(
    backend: Backend,
    table: &'static str,
    columns: &'static [&'static str],
    measured: &[&str],
    terms: &str,
) -> String {
    let total = measured_bytes(backend, measured);
    let projection = columns
        .iter()
        .map(|column| {
            if measured.contains(column) {
                format!("CASE WHEN ({total}) <= {MAX_ROW_BYTES} THEN `{column}` END AS `{column}`")
            } else {
                format!("`{column}`")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("SELECT {projection}, ({total}) AS {TEXT_BYTES} FROM {table} WHERE {terms}")
}

fn where_sql(columns: &[&str]) -> String {
    columns
        .iter()
        .map(|column| format!("`{column}` = ?"))
        .collect::<Vec<_>>()
        .join(" and ")
}

fn replace_sql(table: &str, columns: &[&str]) -> String {
    let names = columns
        .iter()
        .map(|column| format!("`{column}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let markers = vec!["?"; columns.len()].join(", ");
    format!("REPLACE INTO {table} ({names}) VALUES ({markers})")
}

/// Read every matching row one at a time, under both read bounds, from the
/// SQLite pool, decoding with [`decode_folder`] and [`decode_item`]. The bound
/// walk is the [`read_table_rows!`] macro [`read_rows_mysql`] shares.
async fn read_rows<T>(
    pool: &SqlitePool,
    sql: &str,
    binds: &[&str],
    decode: fn(&SqliteRow) -> Result<T, StoreError>,
) -> Result<Vec<T>, StoreError> {
    read_table_rows!(pool, sql, binds, decode)
}

/// The same read from the MySQL pool, decoding with [`decode_folder_mysql`]
/// and [`decode_item_mysql`], whose cell readers take the widths the fixture
/// schema declares.
async fn read_rows_mysql<T>(
    pool: &MySqlPool,
    sql: &str,
    binds: &[&str],
    decode: fn(&MySqlRow) -> Result<T, StoreError>,
) -> Result<Vec<T>, StoreError> {
    read_table_rows!(pool, sql, binds, decode)
}

fn bind_all<'a, DB>(
    mut query: sqlx::query::Query<'a, DB, <DB as sqlx::Database>::Arguments<'a>>,
    values: &[&'a str],
) -> sqlx::query::Query<'a, DB, <DB as sqlx::Database>::Arguments<'a>>
where
    DB: sqlx::Database,
    &'a str: sqlx::Encode<'a, DB> + sqlx::Type<DB>,
{
    for value in values {
        query = query.bind(*value);
    }
    query
}

/// A text column. A NULL cell is a row error on both backends: SQLite's pin
/// throws there (`SetValue` of a `DBNull`), and MySQL's converter leaves the
/// field null (`MySQLGenericTableHandler.cs` 231-234), which this model's
/// `String` cannot carry. No store operation can write one: the pin's `Store`
/// refuses a null field before it binds (`MySQLGenericTableHandler.cs`
/// 307-314), and this store's model holds no null. A raw seed can, and the
/// read refuses it loudly rather than answering a name the pin would not.
/// A macro, because `try_get` needs the concrete row type of the pool.
macro_rules! cell_text {
    ($row:expr, $column:expr) => {{
        match $row.try_get::<Option<String>, _>($column) {
            Ok(Some(text)) => Ok(text),
            Ok(None) => Err(StoreError::Row(format!("{} is null", $column))),
            Err(error) => Err(StoreError::Row(format!("{}: {error}", $column))),
        }
    }};
}

fn cell_int(row: &SqliteRow, column: &str) -> Result<i32, StoreError> {
    let value: i64 = row
        .try_get(column)
        .map_err(|error| StoreError::Row(format!("{column}: {error}")))?;
    i32::try_from(value).map_err(|_| StoreError::Row(format!("{column} is outside an int32")))
}

/// A UUID column, read the way the pin reads it: whatever the cell holds is
/// turned into text and parsed with the pin's `UUID.TryParse`, which starts
/// from the zero UUID (`SQLiteGenericTableHandler.cs` 194-200), so a cell that
/// is not UUID text and a null both leave the zero UUID rather than failing
/// the read. [`omv_uuid`] is that parse's probed port: dashed or compact hex
/// with ASCII space padding only. A braced, parenthesised, `urn:uuid:` or
/// tab-padded cell is not UUID text to the pin and reads as the zero UUID,
/// where `Uuid::parse_str` of a `trim()`-ed cell would read all of them as
/// real ids; `delete_items` increments the parent the parse answers, so a
/// looser parse would move the wrong folder's version. The cell's bytes are
/// counted by the row bound before this runs, so the text turned into a
/// `String` here is within `MAX_ROW_BYTES`.
fn cell_uuid(row: &SqliteRow, column: &str) -> Uuid {
    match row.try_get::<Option<String>, _>(column) {
        Ok(Some(text)) => omv_uuid(&text),
        _ => Uuid::nil(),
    }
}

fn decode_folder(row: &SqliteRow) -> Result<Folder, StoreError> {
    Ok(Folder {
        folder_name: cell_text!(row, "folderName")?,
        kind: cell_int(row, "type")?,
        version: cell_int(row, "version")?,
        folder_id: cell_uuid(row, "folderID"),
        agent_id: cell_uuid(row, "agentID"),
        parent_folder_id: cell_uuid(row, "parentFolderID"),
    })
}

fn decode_item(row: &SqliteRow) -> Result<Item, StoreError> {
    Ok(Item {
        asset_id: cell_uuid(row, "assetID"),
        asset_type: cell_int(row, "assetType")?,
        inventory_name: cell_text!(row, "inventoryName")?,
        inventory_description: cell_text!(row, "inventoryDescription")?,
        inventory_next_permissions: cell_int(row, "inventoryNextPermissions")?,
        inventory_current_permissions: cell_int(row, "inventoryCurrentPermissions")?,
        inv_type: cell_int(row, "invType")?,
        creator_id: cell_text!(row, "creatorID")?,
        inventory_base_permissions: cell_int(row, "inventoryBasePermissions")?,
        inventory_everyone_permissions: cell_int(row, "inventoryEveryOnePermissions")?,
        sale_price: cell_int(row, "salePrice")?,
        sale_type: cell_int(row, "saleType")?,
        creation_date: cell_int(row, "creationDate")?,
        group_id: cell_uuid(row, "groupID"),
        group_owned: cell_int(row, "groupOwned")?,
        flags: cell_int(row, "flags")?,
        inventory_id: cell_uuid(row, "inventoryID"),
        parent_folder_id: cell_uuid(row, "parentFolderID"),
        avatar_id: cell_uuid(row, "avatarID"),
        inventory_group_permissions: cell_int(row, "inventoryGroupPermissions")?,
        experience_id: cell_uuid(row, "experienceID"),
    })
}

/// An integer column of the MySQL tables, read at the width the schema
/// declares and converted as the pin's converter converts it
/// (`MySQLGenericTableHandler.cs` 235-253): `Convert.ToInt32` of the typed
/// value, so a NULL cell — which the converter skips before it converts — is
/// the field's default, 0, and a value past int32 is its
/// `OverflowException`. The width is a compile-time fact of each call site's
/// column; a cell the driver will not give at that width is a row error.
fn cell_int_mysql<T>(row: &MySqlRow, column: &str) -> Result<i32, StoreError>
where
    T: for<'r> sqlx::Decode<'r, sqlx::mysql::MySql> + sqlx::Type<sqlx::mysql::MySql> + Send,
    i32: TryFrom<T>,
{
    match row.try_get::<Option<T>, _>(column) {
        Ok(Some(value)) => i32::try_from(value)
            .map_err(|_| StoreError::Row(format!("{column} is outside an int32"))),
        Ok(None) => Ok(0),
        Err(error) => Err(StoreError::Row(format!("{column}: {error}"))),
    }
}

/// A UUID column of the MySQL tables, read as text: [`omv_uuid`] of the cell,
/// the zero UUID for one that is not uuid text. The pin's converter reads the
/// same cell as `DBGuid.FromDB(reader[name])`
/// (`MySQLGenericTableHandler.cs` 240-242), and for the seven `char(36)`
/// columns its answer depends on the connection's Guid mode. Under
/// MySqlConnector's default (GuidFormat Char36, `Old Guids` unset) those
/// columns are mapped to `Guid` and the read throws
/// `FormatException: Could not parse CHAR(36) value as Guid` on text that is
/// not dashed hex — `not-a-uuid`, `''` and the compact spelling this function
/// parses included — failing the whole read (probed through the pin's own
/// plugin; the pin states the rule itself at `MySQLSimulationData.cs` 470 and
/// `MySQLRegionLoadBadRowsTests.cs` 157). Under `Old Guids=true` the column
/// comes back as text and `FromDB` returns the `out` parameter of
/// `UUID.TryParse`, which the pin's package assigns the zero UUID on failure
/// (probed: the cached `UtopiaSkye.OpenMetaverse.Types` 1.2.9 assigns it) —
/// the answer this function gives in either mode, and the answer the two
/// `varchar(36)` columns give in either mode, whose text the connector reads
/// regardless (probed). The shipped example configs carry `Old Guids=true`
/// (`GridServer.ini.example` 830, `GridCommon.ini.example` 19); whether this
/// store should follow the key instead — `ferroan_db` accepts and ignores it
/// (`crates/ferroan-db/src/connect.rs` 172) — is the manager's; D176 records
/// the rule and the divergence, and `docs/found/Q28b.md` carries both probed
/// answers. A NULL cell never reaches `FromDB` — the converter skips it, and
/// the connector's Guid reader is not reached for a NULL either (probed in
/// both modes) — and the field keeps the struct default, which is the zero
/// UUID. [`omv_uuid`] is the recorded rule of that `UUID.TryParse`: dashed
/// or compact hex with ASCII space padding only. The braced, `urn:uuid:` and
/// tab-padded spellings the SQLite cross-read seeds cannot be seeded here at
/// all: they are 37 to 47 characters and the fixture schema's `varchar(36)`
/// and `char(36)` columns refuse them under `STRICT_TRANS_TABLES`. The cell's
/// bytes are counted by the row bound before this runs.
fn cell_uuid_mysql(row: &MySqlRow, column: &str) -> Result<Uuid, StoreError> {
    match row.try_get::<Option<String>, _>(column) {
        Ok(Some(text)) => Ok(omv_uuid(&text)),
        Ok(None) => Ok(Uuid::nil()),
        Err(error) => Err(StoreError::Row(format!("{column}: {error}"))),
    }
}

/// The `bit_or` aggregate of `GetAssetPermissions` on MySQL, read as the
/// pin's `Convert.ToInt32(reader[...])` reads it
/// (`MySQLXInventoryData.cs` 226-233): no group answers 0 before this runs,
/// a group of NULL cells is not a throw — MySQL 8.4's `bit_or` answers 0 for
/// it rather than NULL (probed over the pin's own statement), so the aggregate
/// never comes back NULL — and a value past int32 is the pin's
/// `OverflowException`, which this refuses as a row error. The server answers
/// the aggregate at one of the two integer widths; both decode to the same
/// answer.
fn cell_bit_or(row: &MySqlRow, column: &str) -> Result<i32, StoreError> {
    let outside = || StoreError::Row(format!("{column} is outside an int32"));
    match row.try_get::<Option<i64>, _>(column) {
        Ok(Some(value)) => i32::try_from(value).map_err(|_| outside()),
        Ok(None) => Ok(0),
        Err(first) => match row.try_get::<Option<u64>, _>(column) {
            Ok(Some(value)) => i32::try_from(value).map_err(|_| outside()),
            Ok(None) => Ok(0),
            Err(_) => Err(StoreError::Row(format!("{column}: {first}"))),
        },
    }
}

fn decode_folder_mysql(row: &MySqlRow) -> Result<Folder, StoreError> {
    Ok(Folder {
        folder_name: cell_text!(row, "folderName")?,
        // `smallint` and `int` in the fixture schema.
        kind: cell_int_mysql::<i16>(row, "type")?,
        version: cell_int_mysql::<i32>(row, "version")?,
        folder_id: cell_uuid_mysql(row, "folderID")?,
        agent_id: cell_uuid_mysql(row, "agentID")?,
        parent_folder_id: cell_uuid_mysql(row, "parentFolderID")?,
    })
}

fn decode_item_mysql(row: &MySqlRow) -> Result<Item, StoreError> {
    Ok(Item {
        asset_id: cell_uuid_mysql(row, "assetID")?,
        asset_type: cell_int_mysql::<i32>(row, "assetType")?,
        inventory_name: cell_text!(row, "inventoryName")?,
        inventory_description: cell_text!(row, "inventoryDescription")?,
        inventory_next_permissions: cell_int_mysql::<u32>(row, "inventoryNextPermissions")?,
        inventory_current_permissions: cell_int_mysql::<u32>(row, "inventoryCurrentPermissions")?,
        inv_type: cell_int_mysql::<i32>(row, "invType")?,
        creator_id: cell_text!(row, "creatorID")?,
        inventory_base_permissions: cell_int_mysql::<u32>(row, "inventoryBasePermissions")?,
        inventory_everyone_permissions: cell_int_mysql::<u32>(row, "inventoryEveryOnePermissions")?,
        sale_price: cell_int_mysql::<i32>(row, "salePrice")?,
        sale_type: cell_int_mysql::<i8>(row, "saleType")?,
        creation_date: cell_int_mysql::<i32>(row, "creationDate")?,
        group_id: cell_uuid_mysql(row, "groupID")?,
        group_owned: cell_int_mysql::<i8>(row, "groupOwned")?,
        flags: cell_int_mysql::<u32>(row, "flags")?,
        inventory_id: cell_uuid_mysql(row, "inventoryID")?,
        parent_folder_id: cell_uuid_mysql(row, "parentFolderID")?,
        avatar_id: cell_uuid_mysql(row, "avatarID")?,
        inventory_group_permissions: cell_int_mysql::<u32>(row, "inventoryGroupPermissions")?,
        experience_id: cell_uuid_mysql(row, "experienceID")?,
    })
}

/// `String.Substring(0, units)`, the cut `StoreFolder` makes on both backends
/// (`SQLiteXInventoryData.cs` 74-75, `MySQLXInventoryData.cs` 68-69): the
/// first `units` UTF-16 code units, which can end inside a surrogate pair.
/// The pin stores that lone high surrogate as UTF-8, where it becomes
/// U+FFFD (TB82), so the cut returns the same replacement and the two reach
/// the database with the same bytes.
pub(crate) fn substring_units(text: &str, units: usize) -> String {
    if text.encode_utf16().count() <= units {
        return text.to_owned();
    }
    let mut kept = 0usize;
    let mut cut = 0usize;
    let mut split = false;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if kept + width > units {
            // A character whose high half is the last unit that fits is the
            // pair the cut falls inside.
            split = width == 2 && kept + 1 == units;
            break;
        }
        kept += width;
        cut += ch.len_utf8();
    }
    let mut result = String::with_capacity(cut + 3);
    result.push_str(&text[..cut]);
    if split {
        result.push('\u{FFFD}');
    }
    result
}

/// `Util.TruncateUtf16` (`Source/OpenSim.Framework/Util.cs` 2338): at most
/// `units` UTF-16 code units, leaving out a character that would not fit whole
/// instead of storing half of it.
pub(crate) fn truncate_utf16(text: &str, units: usize) -> String {
    if text.encode_utf16().count() <= units {
        return text.to_owned();
    }
    let mut kept = 0usize;
    let mut cut = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if kept + width > units {
            break;
        }
        kept += width;
        cut += ch.len_utf8();
    }
    text[..cut].to_owned()
}

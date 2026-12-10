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
//   Source/OpenSim.Framework/Util.cs (`TruncateUtf16`)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IXInventoryData` for the SQLite `XInventoryStore` tables.
//!
//! The store does not run `XInventoryStore` migrations; [`ferroan_db::Pool::open`]
//! requires the version this build expects. A write is a `REPLACE` of every
//! column of the row, so storing a folder or an item that is already there
//! replaces the whole row and then adds one to the parent folder's version. A
//! read projects the table's columns in the table's order, the measured ones
//! under a `CASE WHEN` that answers NULL once the row's own text passes the
//! bound so a refused row's cells are never copied, with one term per
//! field-list entry, in the order the caller named them, and has no
//! `ORDER BY`: the rows come back in whatever order the engine returns.
//!
//! `SQLiteXInventoryData` ignores the realm it is given and names
//! `inventoryfolders` and `inventoryitems` itself, so there is nothing here to
//! configure. The two tables are fixed.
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
//! does. The integer columns have INTEGER affinity, so SQLite converts the
//! text on the way in and the stored row holds an integer.

use std::collections::HashSet;

use futures_util::TryStreamExt;
use sqlx::Row;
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
/// text, measured by SQLite, which `read_rows` checks before it decodes any of
/// it. The measured columns are projected under a `CASE WHEN` that answers
/// NULL once the row's own total passes `MAX_ROW_BYTES`, so a refused row's
/// cells reach the driver as NULL and none of them is copied.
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

/// The bytes of one row's measured text, as SQLite measures them: the sum of
/// the byte lengths of the measured cells. `select` carries it as the bound's
/// column and wraps every measured cell in a `CASE WHEN` on it.
fn measured_bytes(measured: &[&str]) -> String {
    measured
        .iter()
        .map(|column| format!("coalesce(length(CAST(`{column}` AS BLOB)), 0)"))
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

/// The SQLite `XInventoryStore` inventory tables.
pub struct InventoryStore {
    pool: Pool,
}

impl InventoryStore {
    /// Open the store over a pool that already holds `XInventoryStore`. This
    /// does not migrate the database.
    ///
    /// The pin's SQLite plugin speaks only SQLite, so this refuses the other
    /// two backends rather than guessing at their dialects.
    pub fn open(pool: Pool) -> Result<Self, StoreError> {
        if pool.backend() != Backend::Sqlite {
            return Err(StoreError::Backend("sqlite"));
        }
        Ok(Self { pool })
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

    /// `GetFolder(field, val)`: the folders whose `field` is `val`.
    pub async fn get_folder(&self, field: &str, val: &str) -> Result<Vec<Folder>, StoreError> {
        self.get_folders(&[field], &[val]).await
    }

    /// `GetFolders(fields, vals)`: the folders matching every term.
    ///
    /// A field name is matched against the table's own columns without case,
    /// as SQLite matches them, and resolved to the column's own spelling, so no
    /// caller text reaches the statement. Unequal lengths match nothing, as the
    /// pin's `Get` returns an empty array there.
    pub async fn get_folders(
        &self,
        fields: &[&str],
        vals: &[&str],
    ) -> Result<Vec<Folder>, StoreError> {
        let Some(columns) = plan(FOLDER_COLUMNS, fields, vals)? else {
            return Ok(Vec::new());
        };
        let pool = self.sqlite()?;
        let sql = select(
            FOLDERS,
            FOLDER_COLUMNS,
            FOLDER_MEASURED,
            &where_sql(&columns),
        );
        read_rows(pool, &sql, vals, decode_folder).await
    }

    /// `GetItems(fields, vals)`: the items matching every term.
    pub async fn get_items(&self, fields: &[&str], vals: &[&str]) -> Result<Vec<Item>, StoreError> {
        let Some(columns) = plan(ITEM_COLUMNS, fields, vals)? else {
            return Ok(Vec::new());
        };
        let pool = self.sqlite()?;
        let sql = select(ITEMS, ITEM_COLUMNS, ITEM_MEASURED, &where_sql(&columns));
        read_rows(pool, &sql, vals, decode_item).await
    }

    /// `StoreFolder(folder)`: replace the row, then add one to the parent
    /// folder's version.
    ///
    /// The name is cut to 64 UTF-16 code units first. The pin mutates the
    /// caller's object with the cut name; this leaves the argument alone. The
    /// version increment is a separate statement whose result the pin ignores,
    /// so a missing parent leaves the write successful and unrecorded.
    pub async fn store_folder(&self, folder: &Folder) -> Result<bool, StoreError> {
        let pool = self.sqlite()?;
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
        if !write(pool, &replace_sql(FOLDERS, FOLDER_COLUMNS), &values).await? {
            return Ok(false);
        }
        self.increment_folder_version(pool, &parent).await?;
        Ok(true)
    }

    /// `StoreItem(item)`: replace the row, then add one to the parent folder's
    /// version.
    ///
    /// The name and the description are cut to 64 and 128 UTF-16 code units
    /// with `Util.TruncateUtf16`. `creatorID` is not cut, as the pin does not
    /// cut it.
    pub async fn store_item(&self, item: &Item) -> Result<bool, StoreError> {
        let pool = self.sqlite()?;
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
        if !write(pool, &replace_sql(ITEMS, ITEM_COLUMNS), &values).await? {
            return Ok(false);
        }
        self.increment_folder_version(pool, &parent).await?;
        Ok(true)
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
        let Some(columns) = plan(FOLDER_COLUMNS, fields, vals)? else {
            return Ok(false);
        };
        let pool = self.sqlite()?;
        let sql = format!("DELETE FROM {FOLDERS} WHERE {}", where_sql(&columns));
        Ok(bind_all(sqlx::query(&sql), vals)
            .execute(pool)
            .await?
            .rows_affected()
            > 0)
    }

    /// `DeleteItems(field, val)`: delete every item whose `field` is `val`.
    ///
    /// This adds one to each affected folder's version, like the field-list
    /// form. The pin's own comment says the one-field call goes on to
    /// `Delete(string[], string[])`, and that call is the override below, so
    /// the increment it comments out would have counted the same folders twice.
    /// The pin reads the matching items twice on this path and once here; the
    /// second read is the same statement, and only a row deleted between the
    /// two could tell them apart.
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
        let Some(columns) = plan(ITEM_COLUMNS, fields, vals)? else {
            return Ok(false);
        };
        let pool = self.sqlite()?;
        let statement = select(ITEMS, ITEM_COLUMNS, ITEM_MEASURED, &where_sql(&columns));
        let found = read_rows(pool, &statement, vals, decode_item).await?;
        if found.is_empty() {
            return Ok(false);
        }
        let sql = format!("DELETE FROM {ITEMS} WHERE {}", where_sql(&columns));
        if !write(pool, &sql, vals).await? {
            return Ok(false);
        }
        // A set, as the pin's `HashSet<UUID>` is: a linear scan over the
        // parents found so far is quadratic in the rows one delete matches,
        // and the row bound allows 100,000 of them.
        let mut seen: HashSet<Uuid> = HashSet::new();
        for item in &found {
            if !seen.insert(item.parent_folder_id) {
                continue;
            }
            let parent = item.parent_folder_id.to_string();
            self.increment_folder_version(pool, &parent).await?;
        }
        Ok(true)
    }

    /// `MoveItem(id, newParentFolderID)`: put one item in another folder.
    ///
    /// Both ids are text, as the pin binds them, so the lookup is
    /// case-sensitive and a `new_parent` that names no folder is stored as text
    /// and its version increment matches nothing. Adds one to the old and to
    /// the new parent. An item that is not there answers false and writes
    /// nothing.
    pub async fn move_item(&self, id: &str, new_parent: &str) -> Result<bool, StoreError> {
        let pool = self.sqlite()?;
        let statement = select(ITEMS, ITEM_COLUMNS, ITEM_MEASURED, "`inventoryID` = ?");
        let found = read_rows(pool, &statement, &[id], decode_item).await?;
        let Some(old) = found.first().map(|item| item.parent_folder_id.to_string()) else {
            return Ok(false);
        };
        self.apply_move(ITEMS, "inventoryID", id, new_parent, &old)
            .await
    }

    /// `MoveFolder(id, newParentFolderID)`: put one folder in another folder.
    ///
    /// Adds one to the old and to the new parent, as `MoveItem` does.
    pub async fn move_folder(&self, id: &str, new_parent: &str) -> Result<bool, StoreError> {
        let pool = self.sqlite()?;
        let statement = select(FOLDERS, FOLDER_COLUMNS, FOLDER_MEASURED, "`folderID` = ?");
        let found = read_rows(pool, &statement, &[id], decode_folder).await?;
        let Some(old) = found
            .first()
            .map(|folder| folder.parent_folder_id.to_string())
        else {
            return Ok(false);
        };
        self.apply_move(FOLDERS, "folderID", id, new_parent, &old)
            .await
    }

    /// `GetActiveGestures(principalID)`: the principal's gesture items that are
    /// flagged active.
    ///
    /// Asset type 21 with `flags = 1`, exactly. An item of another type, or a
    /// gesture that is not flagged, is not returned, and neither is one held by
    /// another principal.
    pub async fn get_active_gestures(&self, principal_id: Uuid) -> Result<Vec<Item>, StoreError> {
        let pool = self.sqlite()?;
        let sql = select(
            ITEMS,
            ITEM_COLUMNS,
            ITEM_MEASURED,
            "`avatarID` = ? AND `assetType` = ? AND `flags` = ?",
        );
        let principal = principal_id.to_string();
        let asset_type = GESTURE_ASSET_TYPE.to_string();
        let flags = ACTIVE_GESTURE_FLAGS.to_string();
        read_rows(
            pool,
            &sql,
            &[principal.as_str(), asset_type.as_str(), flags.as_str()],
            decode_item,
        )
        .await
    }

    /// `GetAssetPermissions(principalID, assetID)`: the OR of
    /// `inventoryCurrentPermissions` over the principal's items with that
    /// asset.
    ///
    /// No matching row answers 0, and one row answers its own permissions.
    pub async fn get_asset_permissions(
        &self,
        principal_id: Uuid,
        asset_id: Uuid,
    ) -> Result<i32, StoreError> {
        let pool = self.sqlite()?;
        let sql = format!(
            "SELECT `inventoryCurrentPermissions` FROM {ITEMS} \
             WHERE `avatarID` = ? AND `assetID` = ?"
        );
        let principal = principal_id.to_string();
        let asset = asset_id.to_string();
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

    /// The write both moves share: change the parent, then add one to the old
    /// and to the new. The new parent is the text the caller passed, as the
    /// pin binds it, so a value that names no folder increments nothing.
    async fn apply_move(
        &self,
        table: &'static str,
        key: &'static str,
        id: &str,
        new_parent: &str,
        old_parent: &str,
    ) -> Result<bool, StoreError> {
        let pool = self.sqlite()?;
        let update = format!("UPDATE {table} SET `parentFolderID` = ? WHERE `{key}` = ?");
        if !write(pool, &update, &[new_parent, id]).await? {
            return Ok(false);
        }
        self.increment_folder_version(pool, old_parent).await?;
        self.increment_folder_version(pool, new_parent).await?;
        Ok(true)
    }

    /// `IncrementFolderVersion`: one statement whose result the pin ignores, so
    /// a folder that is not there leaves the write successful and unrecorded
    /// (SQLiteXInventoryData.cs 309-310).
    async fn increment_folder_version(
        &self,
        pool: &SqlitePool,
        folder_id: &str,
    ) -> Result<(), StoreError> {
        let sql = format!("UPDATE {FOLDERS} SET version = version + 1 WHERE `folderID` = ?");
        write(pool, &sql, &[folder_id]).await?;
        Ok(())
    }
}

/// Run one statement and report whether it changed a row, which is what the
/// pin's `ExecuteNonQuery(cmd, connection) > 0` answers.
async fn write(pool: &SqlitePool, sql: &str, values: &[&str]) -> Result<bool, StoreError> {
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
/// refused, because the pin's statement is a syntax error there, and a name
/// that is not a column is refused, because the pin's statement fails on it.
pub(crate) fn plan(
    columns: &'static [&'static str],
    fields: &[&str],
    vals: &[&str],
) -> Result<Option<Vec<&'static str>>, StoreError> {
    if fields.is_empty() {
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
    table: &'static str,
    columns: &'static [&'static str],
    measured: &[&str],
    terms: &str,
) -> String {
    let total = measured_bytes(measured);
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

/// Read every matching row one at a time, under both read bounds.
async fn read_rows<T>(
    pool: &SqlitePool,
    sql: &str,
    binds: &[&str],
    decode: fn(&SqliteRow) -> Result<T, StoreError>,
) -> Result<Vec<T>, StoreError> {
    let mut stream = bind_all(sqlx::query(sql), binds).fetch(pool);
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
        // The row's own text, measured by SQLite: the projection has already
        // answered NULL for every measured cell of a row past the bound, so
        // the driver copied none of it and refusing here loses nothing the
        // read keeps. The running total counts the same measurement across
        // the rows of the read, so both bounds cover the same columns, the
        // uuid cells of both tables included.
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
        result.push(decode(&row)?);
    }
    Ok(result)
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

fn cell_text(row: &SqliteRow, column: &str) -> Result<String, StoreError> {
    match row.try_get::<Option<String>, _>(column) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(StoreError::Row(format!("{column} is null"))),
        Err(error) => Err(StoreError::Row(format!("{column}: {error}"))),
    }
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
        folder_name: cell_text(row, "folderName")?,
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
        inventory_name: cell_text(row, "inventoryName")?,
        inventory_description: cell_text(row, "inventoryDescription")?,
        inventory_next_permissions: cell_int(row, "inventoryNextPermissions")?,
        inventory_current_permissions: cell_int(row, "inventoryCurrentPermissions")?,
        inv_type: cell_int(row, "invType")?,
        creator_id: cell_text(row, "creatorID")?,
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

/// `String.Substring(0, units)`, the cut `SQLiteXInventoryData.StoreFolder`
/// makes: the first `units` UTF-16 code units, which can end inside a
/// surrogate pair. The pin stores that lone high surrogate as UTF-8, where it
/// becomes U+FFFD (TB82), so the cut returns the same replacement and the two
/// reach the database with the same bytes.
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

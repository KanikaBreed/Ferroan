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
//   Source/OpenSim.Data.PGSQL/PGSQLXInventoryData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs (`CreateParameterValue`)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IXInventoryData` for the PostgreSQL `InventoryStore` tables.
//!
//! The store does not run `InventoryStore` migrations; [`ferroan_db::Pool::open`]
//! requires the version this build expects, 11.
//!
//! Four of the pin's statements name a mixed-case column without quotes, which
//! PostgreSQL folds to lower case and refuses (TB274, D164): `GetActiveGestures`
//! (`PGSQLXInventoryData.cs` 176) and `GetAssetPermissions` (200-204), the two
//! reads a login makes, and `MoveFolder` (265) and `IncrementFolderVersion`
//! (310), the two writes every store and move depends on. This port quotes all
//! four and so answers what the fixed statements answer; the probe of the
//! compiled pin records each refusal and
//! `inventory_plugins_cross_read_postgres` compares the two.
//!
//! Three differences from the pin are matched rather than fixed, because the
//! maintainer's ruling of 9 December 2026 covers the quoted-column defect only:
//! a write is `UPDATE` then `INSERT` rather than SQLite's `REPLACE INTO`
//! (`PGSQLGenericTableHandler.cs` 365-472); `groupOwned` is stored false for
//! every value, because `CreateParameterValue` compares an `int`'s text with
//! `"true"` (TB275); and no delete touches a folder version, because
//! `PGSQLItemHandler` does not override `Delete` the way the SQLite item handler
//! does. `IncrementFolderVersion`'s `catch (Exception)` is not matched either:
//! once its statement is correct the only failure left is a database failure the
//! caller should hear, and swallowing it is what hid this instance of TB274.
//!
//! Every value is bound as the schema declares its column, as the pin's
//! `CreateParameter` does with the `data_type` it reads from
//! `INFORMATION_SCHEMA.COLUMNS`: a uuid column gets the parsed identifier and
//! the zero identifier when the text is not one, `smallint` and `integer` get a
//! parsed number and 0 when the text is not one or is outside the width,
//! `boolean` gets `value.ToString() == "true"`, and a text column gets the text.
//! A read projects every column of the table, quoted, in the `FOLDER_COLUMNS`
//! and `ITEM_COLUMNS` order — the order the C# DTO declares its fields, which is
//! also the order `XInventoryStore.migrations` declares the SQLite columns and
//! **not** the order `fixtures/db/postgres/schema.sql` declares them, the two
//! backends having been created in a different order — with one term per
//! field-list entry, in the order the caller named them, and no `ORDER BY`: the
//! rows come back in whatever order the engine returns. Nothing depends on the
//! order, because the pin's own read is `select *` and both sides compare a row
//! by column name.
//!
//! The two length cuts happen before a write, as they do in the pin. A folder
//! name is cut to 64 UTF-16 code units with `Substring`, which can end inside a
//! surrogate pair, and what the two backends then do with the lone high
//! surrogate the cut leaves differs, as does this store's answer: on SQLite the
//! pin stores it as U+FFFD and `substring_units` returns the same bytes (TB82,
//! TB272); on PostgreSQL the pin's own store throws `EncoderFallbackException`
//! because Npgsql cannot encode the unit, and nothing is stored, while this
//! store stores U+FFFD and answers true — the recorded departure of D165, and
//! the cross-read's guarded store asserts the pin's throw beside the row Rust
//! stored. An item name and description are cut to 64 and 128 with
//! `Util.TruncateUtf16`, which leaves out a character that would not fit.
//! `creatorID` is not cut at the pin, so this does not cut it either; the
//! caller bounds it, and `character varying(255)` bounds it here.

use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::postgres::{PgPool, PgRow};
use uuid::Uuid;

use ferroan_db::{Backend, Pool};

use super::model::{FOLDER_COLUMNS, Folder, ITEM_COLUMNS, Item};
use super::store::{
    ACTIVE_GESTURE_FLAGS, FOLDER_NAME_UNITS, GESTURE_ASSET_TYPE, ITEM_DESCRIPTION_UNITS,
    ITEM_NAME_UNITS, MAX_ROW_BYTES, MAX_ROWS, ROUTE, StoreError, plan, substring_units,
    truncate_utf16,
};
use crate::groups::omv_uuid_parsed;

/// The folder columns whose text a read measures: `folderName`. The three uuid
/// columns are not in it, because this schema declares them `uuid` and
/// PostgreSQL enforces that, so a cell is 16 bytes and cannot be oversized the
/// way SQLite's unenforced `varchar(36)` allows (`store.rs`'s `ITEM_MEASURED`).
const FOLDER_MEASURED: &[&str] = &["folderName"];

/// The item columns whose text a read measures: the name, the description and
/// `creatorID`, all three `character varying` and all three bounded here by
/// their declared width.
const ITEM_MEASURED: &[&str] = &["inventoryName", "inventoryDescription", "creatorID"];

/// The column every read carries for the row bound: the bytes of the row's own
/// text, measured by PostgreSQL, which [`drain`] checks before it decodes any of
/// it.
const TEXT_BYTES: &str = "ferroan_text_bytes";

const FOLDERS: &str = "inventoryfolders";
const ITEMS: &str = "inventoryitems";

/// How the schema declares one column: the `data_type` `LoadFieldTypes` reads
/// out of `INFORMATION_SCHEMA.COLUMNS` (`PGSQLGenericTableHandler.cs` 99-121)
/// and the branch `CreateParameterValue` takes on it
/// (`PGSQLManager.cs` 200-243).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// `uuid`: bound as the parsed identifier.
    Id,
    /// `character varying`: bound as text.
    Text,
    /// `integer`: bound as `int.TryParse` answers.
    Int,
    /// `smallint`: bound as `short.TryParse` answers.
    Small,
    /// `boolean`: bound as `value.ToString() == "true"`.
    Flag,
}

/// The kind of one column of the two tables, or `None` for a name that is not
/// one of theirs. PostgreSQL refuses such a statement with
/// `42703: column "<name>" does not exist`, which the probe of the pin
/// confirmed, and [`plan`] has already refused the name before a statement is
/// built, so `None` cannot reach a bind.
fn kind_of(column: &str) -> Option<Kind> {
    Some(match column {
        "folderID" | "agentID" | "parentFolderID" | "inventoryID" | "assetID" | "avatarID"
        | "groupID" | "experienceID" => Kind::Id,
        "folderName" | "inventoryName" | "inventoryDescription" | "creatorID" => Kind::Text,
        "type" | "saleType" => Kind::Small,
        "groupOwned" => Kind::Flag,
        "version"
        | "assetType"
        | "inventoryNextPermissions"
        | "inventoryCurrentPermissions"
        | "invType"
        | "inventoryBasePermissions"
        | "inventoryEveryOnePermissions"
        | "salePrice"
        | "creationDate"
        | "flags"
        | "inventoryGroupPermissions" => Kind::Int,
        _ => return None,
    })
}

/// One bound value. The five variants are the five widths of
/// `CreateParameterValue`, and PostgreSQL has no implicit `int4` to `int2`
/// assignment, so a bind has to carry the column's own width.
#[derive(Clone)]
enum Cell {
    Text(String),
    Int(i32),
    Small(i16),
    Id(Uuid),
    Flag(bool),
}

/// The cell the pin binds for one field-list value on one column.
///
/// The uuid branch is [`omv_uuid_parsed`], the probed port of `UUID.TryParse`,
/// and text that is not an identifier binds the zero identifier: the pin's
/// `CreateParameterValue` runs the same parse on a `uuid` column and keeps
/// `UUID.Zero` when it fails. The probe confirmed it by reading the zero row
/// back for `not-a-uuid` and for the empty text, and a space-padded identifier
/// by the identifier it parses to.
fn lookup_cell(column: &str, text: &str) -> Option<Cell> {
    Some(match kind_of(column)? {
        Kind::Id => Cell::Id(omv_uuid_parsed(text).unwrap_or_else(Uuid::nil)),
        Kind::Text => Cell::Text(text.to_owned()),
        Kind::Int => Cell::Int(parsed(text)),
        Kind::Small => Cell::Small(narrow(parsed(text))),
        Kind::Flag => Cell::Flag(text == "true"),
    })
}

/// The white `int.TryParse` and `short.TryParse` skip at the front and the back
/// of a field-list value: the six ASCII controls and space, and nothing else.
///
/// This is not `char::is_whitespace`. The probe recorded in `docs/found/Q28c.md`
/// ran both parses over U+0085, U+00A0, U+1680, U+2000 to U+200A, U+2028,
/// U+2029, U+202F, U+205F and U+3000: the pin refused every one of them,
/// although `Char.IsWhiteSpace` is true for each and a Rust `trim` skips each.
const PIN_WHITE: &[char] = &['\t', '\n', '\x0B', '\x0C', '\r', ' '];

/// `int.TryParse` and `short.TryParse` as `CreateParameterValue` applies them
/// (`PGSQLManager.cs` 215 and 210, both with the default `NumberStyles.Integer`):
/// the number, or 0 when the text is not one or is outside the width.
///
/// A leading sign is allowed and no separator, exponent or radix prefix is, so a
/// numeric prefix with a tail, `21x`, is not a number to either and answers 0.
/// The tail is the runtime's rule and not a trim set: after the digits it skips
/// trailing white first and requires everything left to be NUL, so the accepted
/// tails are white then NUL in any count — `"21 \0"`, `"21 \0\0"`, `"21\0"` and
/// `"21\0\0"` parse to 21 — while a NUL before white refuses the whole parse and
/// binds 0: `"21\0 "`, `"21\0\t"` and `"21 \0 "`. A leading or interior NUL is
/// never skipped. The two `trim_end_matches` below run NUL-first for that
/// reason: the NUL trim takes a trailing NUL block only when the text ends in
/// one, so a white-then-NUL tail leaves its white for the second trim to take,
/// and a NUL-then-white tail leaves the NUL for the parse to refuse. The white
/// is [`PIN_WHITE`] rather than [`str::trim`], because the pin's set is narrower
/// than Rust's; the probe also settled the digit question, and the pin refuses
/// every Unicode decimal digit — fullwidth, Arabic-Indic and Devanagari alike —
/// which a Rust `parse` refuses too, so the two agree on those and there is no
/// divergence to record. The oracle's `parse` operation compares every entry of
/// the two tables against the runtime, so an expectation the runtime does not
/// give is red in `inventory_plugins_cross_read_postgres`.
pub(crate) fn parsed(text: &str) -> i32 {
    text.trim_start_matches(PIN_WHITE)
        .trim_end_matches('\0')
        .trim_end_matches(PIN_WHITE)
        .parse::<i32>()
        .unwrap_or(0)
}

/// One column of a statement, quoted as PostgreSQL's own identifiers are.
fn quoted(column: &str) -> String {
    format!("\"{column}\"")
}

/// Bind one cell.
fn push<'a>(query: &mut sqlx::QueryBuilder<'a, sqlx::Postgres>, cell: &'a Cell) {
    match cell {
        Cell::Text(value) => {
            query.push_bind(value.as_str());
        }
        Cell::Int(value) => {
            query.push_bind(*value);
        }
        Cell::Small(value) => {
            query.push_bind(*value);
        }
        Cell::Id(value) => {
            query.push_bind(*value);
        }
        Cell::Flag(value) => {
            query.push_bind(*value);
        }
    }
}

/// [`plan`] under the case rule this backend's statements impose: a field name
/// resolves only on an exact-case match, and anything else is refused as
/// [`StoreError::Field`], the answer an unknown name already gets.
///
/// PostgreSQL compares a quoted identifier case-sensitively, and the pin puts
/// the caller's own spelling inside the quotes in all three `Get` overloads
/// (`PGSQLGenericTableHandler.cs` 191, 221 and 245) and in `Delete` (496), so
/// `folderid` is `42703: column "folderid" does not exist` on the pin and a
/// refusal here too. The pin's own dictionary lookup *is* case-insensitive
/// (`LoadFieldTypes` 101 replaces it with an `OrdinalIgnoreCase` one), but the
/// statement is what reaches PostgreSQL, and the review of 9 December 2026
/// asked that the case folding match the C# path. The shared [`plan`] resolves
/// without case because SQLite matches identifiers without case, and its other
/// checks — the empty list, the field bound and the unequal lengths — are the
/// pin's on both backends and are not repeated here.
fn plan_exact(
    columns: &'static [&'static str],
    fields: &[&str],
    vals: &[&str],
) -> Result<Option<Vec<&'static str>>, StoreError> {
    let Some(resolved) = plan(Backend::Postgres, columns, fields, vals)? else {
        return Ok(None);
    };
    for (field, column) in fields.iter().zip(resolved.iter()) {
        if *field != *column {
            return Err(StoreError::Field);
        }
    }
    Ok(Some(resolved))
}

/// The resolved column of each term with the cell the pin binds for its value,
/// in the order [`plan`] resolved them, which is the caller's order.
///
/// The cells are owned and collected here, before the statement is built, so
/// every bind borrows from one slice that outlives the builder: a cell dropped
/// at the end of a loop iteration cannot be the builder's bind lifetime.
fn bound_terms(
    columns: &[&'static str],
    vals: &[&str],
) -> Result<Vec<(&'static str, Cell)>, StoreError> {
    let mut terms = Vec::with_capacity(columns.len());
    for (column, value) in columns.iter().copied().zip(vals.iter().copied()) {
        terms.push((column, lookup_cell(column, value).ok_or(StoreError::Field)?));
    }
    Ok(terms)
}

/// One `column = value` term: the column's own quoting, then its placeholder.
/// The statement the term belongs to stops at `WHERE ` or `SET `, so a term is
/// never built by interpolation next to a bind.
fn push_term<'a>(
    query: &mut sqlx::QueryBuilder<'a, sqlx::Postgres>,
    column: &'static str,
    cell: &'a Cell,
) {
    query.push(quoted(column)).push(" = ");
    push(query, cell);
}

/// The terms of a field list, one per entry, in the order the caller named
/// them, joined with `AND` as `Get(string[], string[])` and
/// `Delete(string[], string[])` join theirs.
fn push_terms<'a>(
    query: &mut sqlx::QueryBuilder<'a, sqlx::Postgres>,
    terms: &'a [(&'static str, Cell)],
) {
    for (index, (column, cell)) in terms.iter().enumerate() {
        if index > 0 {
            query.push(" AND ");
        }
        push_term(query, column, cell);
    }
}

/// The PostgreSQL `InventoryStore` inventory tables.
pub struct PostgresInventoryStore {
    pool: Pool,
}

impl PostgresInventoryStore {
    /// Open the store over a pool that already holds `InventoryStore` version
    /// 11. This does not migrate the database.
    ///
    /// The pin's PostgreSQL plugin speaks only PostgreSQL, so this refuses the
    /// other two backends rather than guessing at their dialects.
    pub fn open(pool: Pool) -> Result<Self, StoreError> {
        if pool.backend() != Backend::Postgres {
            return Err(StoreError::Backend("postgres"));
        }
        Ok(Self { pool })
    }

    pub const fn backend(&self) -> Backend {
        self.pool.backend()
    }

    pub async fn close(self) {
        self.pool.close().await;
    }

    fn pg(&self) -> Result<&PgPool, StoreError> {
        self.pool
            .postgres()
            .ok_or(StoreError::Db(sqlx::Error::PoolClosed))
    }

    /// `GetFolder(field, val)`: the folders whose `field` is `val`.
    pub async fn get_folder(&self, field: &str, val: &str) -> Result<Vec<Folder>, StoreError> {
        self.get_folders(&[field], &[val]).await
    }

    /// `GetFolders(fields, vals)`: the folders matching every term.
    ///
    /// A field name resolves on an exact-case match and anything else is
    /// refused as [`StoreError::Field`] ([`plan_exact`]): PostgreSQL compares a
    /// quoted identifier case-sensitively and the pin puts the caller's own
    /// spelling inside the quotes, so `folderid` is `42703` on the pin and a
    /// refusal here too. The resolved column is the table's own spelling, so no
    /// caller text reaches the statement. Unequal lengths match nothing, as the
    /// pin's `Get` returns an empty array there.
    pub async fn get_folders(
        &self,
        fields: &[&str],
        vals: &[&str],
    ) -> Result<Vec<Folder>, StoreError> {
        let Some(terms) = plan_exact(FOLDER_COLUMNS, fields, vals)? else {
            return Ok(Vec::new());
        };
        let pool = self.pg()?;
        let terms = bound_terms(&terms, vals)?;
        let mut query = sqlx::QueryBuilder::<sqlx::Postgres>::new(read_head(
            FOLDERS,
            FOLDER_COLUMNS,
            FOLDER_MEASURED,
        ));
        push_terms(&mut query, &terms);
        drain(&mut query, pool, decode_folder).await
    }

    /// `GetItems(fields, vals)`: the items matching every term.
    pub async fn get_items(&self, fields: &[&str], vals: &[&str]) -> Result<Vec<Item>, StoreError> {
        let Some(terms) = plan_exact(ITEM_COLUMNS, fields, vals)? else {
            return Ok(Vec::new());
        };
        let pool = self.pg()?;
        let terms = bound_terms(&terms, vals)?;
        let mut query = sqlx::QueryBuilder::<sqlx::Postgres>::new(read_head(
            ITEMS,
            ITEM_COLUMNS,
            ITEM_MEASURED,
        ));
        push_terms(&mut query, &terms);
        drain(&mut query, pool, decode_item).await
    }

    /// `StoreFolder(folder)`: update the row, insert it when it is not there,
    /// then add one to the parent folder's version.
    ///
    /// The name is cut to 64 UTF-16 code units first. The pin mutates the
    /// caller's object with the cut name; this leaves the argument alone. The
    /// version increment is a separate statement whose result the pin ignores,
    /// so a missing parent leaves the write successful and unrecorded.
    pub async fn store_folder(&self, folder: &Folder) -> Result<bool, StoreError> {
        let pool = self.pg()?;
        let cells = folder_cells(folder);
        if !store(pool, FOLDERS, &cells, "folderID").await? {
            return Ok(false);
        }
        increment_folder_version(pool, folder.parent_folder_id).await?;
        Ok(true)
    }

    /// `StoreItem(item)`: update the row, insert it when it is not there, then
    /// add one to the parent folder's version.
    ///
    /// The name and the description are cut to 64 and 128 UTF-16 code units with
    /// `Util.TruncateUtf16`. `creatorID` is not cut, as the pin does not cut it.
    pub async fn store_item(&self, item: &Item) -> Result<bool, StoreError> {
        let pool = self.pg()?;
        let cells = item_cells(item);
        if !store(pool, ITEMS, &cells, "inventoryID").await? {
            return Ok(false);
        }
        increment_folder_version(pool, item.parent_folder_id).await?;
        Ok(true)
    }

    /// `DeleteFolders(field, val)`: delete the folders whose `field` is `val`.
    ///
    /// No version is added here. `PGSQLFolderHandler` does not override
    /// `Delete`, so the single-field call is the field-list call, and neither
    /// adds one.
    pub async fn delete_folder(&self, field: &str, val: &str) -> Result<bool, StoreError> {
        self.delete_folders(&[field], &[val]).await
    }

    /// `DeleteFolders(fields, vals)`: delete every folder matching the terms.
    pub async fn delete_folders(&self, fields: &[&str], vals: &[&str]) -> Result<bool, StoreError> {
        let Some(terms) = plan_exact(FOLDER_COLUMNS, fields, vals)? else {
            return Ok(false);
        };
        let pool = self.pg()?;
        let terms = bound_terms(&terms, vals)?;
        let mut query =
            sqlx::QueryBuilder::<sqlx::Postgres>::new(format!("DELETE FROM {FOLDERS} WHERE "));
        push_terms(&mut query, &terms);
        Ok(query.build().execute(pool).await?.rows_affected() > 0)
    }

    /// `DeleteItems(field, val)`: delete every item whose `field` is `val`.
    ///
    /// This adds no version, on this backend: `PGSQLItemHandler` has no `Delete`
    /// override, so the call is the base `Delete` and the field-list override
    /// the SQLite item handler runs, which collects the parents and adds one to
    /// each, never runs (`PGSQLXInventoryData.cs` 123-236). The SQLite store's
    /// `delete_item` adds one because its handler does override.
    pub async fn delete_item(&self, field: &str, val: &str) -> Result<bool, StoreError> {
        self.delete_items(&[field], &[val]).await
    }

    /// `DeleteItems(fields, vals)`: delete every item matching the terms.
    ///
    /// Nothing matching leaves the rows and the versions alone and answers
    /// false. No folder version is added, for the reason `delete_item` gives.
    pub async fn delete_items(&self, fields: &[&str], vals: &[&str]) -> Result<bool, StoreError> {
        let Some(terms) = plan_exact(ITEM_COLUMNS, fields, vals)? else {
            return Ok(false);
        };
        let pool = self.pg()?;
        let terms = bound_terms(&terms, vals)?;
        let mut query =
            sqlx::QueryBuilder::<sqlx::Postgres>::new(format!("DELETE FROM {ITEMS} WHERE "));
        push_terms(&mut query, &terms);
        Ok(query.build().execute(pool).await?.rows_affected() > 0)
    }

    /// `MoveItem(id, newParentFolderID)`: put one item in another folder.
    ///
    /// Both ids are parsed first, and an id that is not UUID text answers false
    /// and writes nothing (`PGSQLXInventoryData.cs` 132-135), so a braced,
    /// `urn:uuid:` or tab-padded spelling moves nothing, as it does on the other
    /// backends. Adds one to the old and to the new parent.
    pub async fn move_item(&self, id: &str, new_parent: &str) -> Result<bool, StoreError> {
        let Some((item_id, new_parent_id)) = parse_pair(id, new_parent) else {
            return Ok(false);
        };
        let pool = self.pg()?;
        let spelled = item_id.to_string();
        let found = self
            .get_items(&["inventoryID"], &[spelled.as_str()])
            .await?;
        let Some(old) = found.first().map(|item| item.parent_folder_id) else {
            return Ok(false);
        };
        move_row(pool, ITEMS, "inventoryID", item_id, new_parent_id, old).await
    }

    /// `MoveFolder(id, newParentFolderID)`: put one folder in another folder.
    ///
    /// Adds one to the old and to the new parent, as `MoveItem` does. The pin's
    /// own statement for this is one of the four TB274 refuses, so this quotes
    /// the two column names and the move works where the pin's throws.
    pub async fn move_folder(&self, id: &str, new_parent: &str) -> Result<bool, StoreError> {
        let Some((folder_id, new_parent_id)) = parse_pair(id, new_parent) else {
            return Ok(false);
        };
        let pool = self.pg()?;
        let spelled = folder_id.to_string();
        let found = self.get_folders(&["folderID"], &[spelled.as_str()]).await?;
        let Some(old) = found.first().map(|folder| folder.parent_folder_id) else {
            return Ok(false);
        };
        move_row(pool, FOLDERS, "folderID", folder_id, new_parent_id, old).await
    }

    /// `GetActiveGestures(principalID)`: the principal's gesture items that are
    /// flagged active.
    ///
    /// Asset type 21 with `flags = 1`, exactly. An item of another type, or a
    /// gesture that is not flagged, is not returned, and neither is one held by
    /// another principal.
    ///
    /// The pin's statement names `avatarID` and `assetType` without quotes and
    /// PostgreSQL refuses it (TB274, `PGSQLXInventoryData.cs` 176), so a login
    /// on the pin's store throws and `LLLoginService.cs` 691-696 logs the agent
    /// out and answers `InternalError`. This quotes both and returns the real
    /// rows, as the maintainer ruled on 9 December 2026 (D164).
    pub async fn get_active_gestures(&self, principal_id: Uuid) -> Result<Vec<Item>, StoreError> {
        let pool = self.pg()?;
        let total = measured_bytes(ITEM_MEASURED);
        let projection = projection(ITEM_COLUMNS);
        let mut query = sqlx::QueryBuilder::<sqlx::Postgres>::new(format!(
            "SELECT {projection}, ({total})::bigint AS {TEXT_BYTES} FROM {ITEMS} WHERE "
        ));
        let principal = Cell::Id(principal_id);
        let asset_type = Cell::Int(GESTURE_ASSET_TYPE);
        let flags = Cell::Int(ACTIVE_GESTURE_FLAGS);
        push_term(&mut query, "avatarID", &principal);
        query.push(" AND ");
        push_term(&mut query, "assetType", &asset_type);
        query.push(" AND ");
        push_term(&mut query, "flags", &flags);
        drain(&mut query, pool, decode_item).await
    }

    /// `GetAssetPermissions(principalID, assetID)`: the OR of
    /// `inventoryCurrentPermissions` over the principal's items with that asset.
    ///
    /// No matching row answers 0, and one row answers its own permissions. The
    /// `GROUP BY` is what makes "no row" answer 0 rather than a NULL: without it
    /// `bit_or` over no rows is one NULL row, and the pin's `Convert.ToInt32` of
    /// a `DBNull` throws.
    ///
    /// The pin's statement names `inventoryCurrentPermissions`, `avatarID` and
    /// `assetID` without quotes and PostgreSQL refuses it (TB274,
    /// `PGSQLXInventoryData.cs` 200-204). This quotes all three, drops the
    /// `::uuid` casts, which are no-ops on columns the schema already declares
    /// `uuid`, and answers the permissions, as the maintainer ruled on
    /// 9 December 2026 (D164).
    pub async fn get_asset_permissions(
        &self,
        principal_id: Uuid,
        asset_id: Uuid,
    ) -> Result<i32, StoreError> {
        let pool = self.pg()?;
        let mut query = sqlx::QueryBuilder::<sqlx::Postgres>::new(format!(
            "SELECT bit_or({}) AS {} FROM {ITEMS} WHERE ",
            quoted("inventoryCurrentPermissions"),
            quoted("inventoryCurrentPermissions"),
        ));
        let principal = Cell::Id(principal_id);
        let asset = Cell::Id(asset_id);
        push_term(&mut query, "avatarID", &principal);
        query.push(" AND ");
        push_term(&mut query, "assetID", &asset);
        query.push(format!(" GROUP BY {}", quoted("assetID")));
        let row = query.build().fetch_optional(pool).await?;
        let Some(row) = row else {
            return Ok(0);
        };
        // `bit_or` of no values, and a NULL in every matching row, are both NULL
        // here, and the pin's `Convert.ToInt32` of a `DBNull` throws.
        match row.try_get::<Option<i32>, _>("inventoryCurrentPermissions") {
            Ok(Some(permissions)) => Ok(permissions),
            Ok(None) => Err(StoreError::Row(
                "inventoryCurrentPermissions is null".to_owned(),
            )),
            Err(error) => Err(StoreError::Row(format!(
                "inventoryCurrentPermissions: {error}"
            ))),
        }
    }
}

/// `UUID.TryParse` of both ids, as `MoveItem` (132-135) and `MoveFolder`
/// (247-251) run before they write: `None` for either answers false and writes
/// nothing.
fn parse_pair(id: &str, new_parent: &str) -> Option<(Uuid, Uuid)> {
    Some((omv_uuid_parsed(id)?, omv_uuid_parsed(new_parent)?))
}

/// The write both moves share: change the parent, then add one to the old and to
/// the new. `MoveItem` (147) and `MoveFolder` (265) differ only in the table, in
/// the key column and in the quoting of the two names, which is the defect TB274
/// records.
async fn move_row(
    pool: &PgPool,
    table: &'static str,
    key: &'static str,
    id: Uuid,
    new_parent: Uuid,
    old_parent: Uuid,
) -> Result<bool, StoreError> {
    let mut update = sqlx::QueryBuilder::<sqlx::Postgres>::new(format!("UPDATE {table} SET "));
    let parent = Cell::Id(new_parent);
    let row = Cell::Id(id);
    push_term(&mut update, "parentFolderID", &parent);
    update.push(format!(" WHERE {} = ", quoted(key)));
    push(&mut update, &row);
    if update.build().execute(pool).await?.rows_affected() == 0 {
        return Ok(false);
    }
    increment_folder_version(pool, old_parent).await?;
    increment_folder_version(pool, new_parent).await?;
    Ok(true)
}

/// `PGSQLGenericTableHandler.Store` (365-472): update every column where the
/// table's unique key matches, and insert the row when that changed nothing.
///
/// The key is the column `GetConstraints` (145-179) reads from the table's
/// unique index: `folderID` for folders and `inventoryID` for items. Both
/// statements bind the same value for it, as the pin reuses one Npgsql
/// parameter.
async fn store(
    pool: &PgPool,
    table: &'static str,
    cells: &[(&'static str, Cell)],
    key: &'static str,
) -> Result<bool, StoreError> {
    let Some((_, key_cell)) = cells.iter().find(|(name, _)| *name == key) else {
        return Err(StoreError::Row(format!("{table} stores no {key} column")));
    };
    let mut update = sqlx::QueryBuilder::<sqlx::Postgres>::new(format!("UPDATE {table} SET "));
    for (index, (column, cell)) in cells.iter().enumerate() {
        if index > 0 {
            update.push(", ");
        }
        update.push(quoted(column)).push(" = ");
        push(&mut update, cell);
    }
    update.push(format!(" WHERE {} = ", quoted(key)));
    push(&mut update, key_cell);
    if update.build().execute(pool).await?.rows_affected() > 0 {
        return Ok(true);
    }
    let mut insert = sqlx::QueryBuilder::<sqlx::Postgres>::new(format!("INSERT INTO {table} ("));
    for (index, (column, _)) in cells.iter().enumerate() {
        if index > 0 {
            insert.push(", ");
        }
        insert.push(quoted(column));
    }
    insert.push(") VALUES (");
    for (index, (_, cell)) in cells.iter().enumerate() {
        if index > 0 {
            insert.push(", ");
        }
        push(&mut insert, cell);
    }
    insert.push(")");
    Ok(insert.build().execute(pool).await?.rows_affected() > 0)
}

/// `IncrementFolderVersion` (`PGSQLXInventoryData.cs` 302-331): one statement
/// whose result the callers ignore, so a folder that is not there leaves the
/// write successful and unrecorded.
///
/// The pin's statement names `folderID` without quotes and PostgreSQL refuses
/// it, and its `catch (Exception)` turns that refusal into a false the two
/// callers ignore, so no store or move on the pin's PostgreSQL store ever adds
/// one to a version (TB274). This quotes the column and adds one.
async fn increment_folder_version(pool: &PgPool, folder_id: Uuid) -> Result<(), StoreError> {
    let mut query = sqlx::QueryBuilder::<sqlx::Postgres>::new(format!(
        "UPDATE {FOLDERS} SET version = version + 1 WHERE {} = ",
        quoted("folderID")
    ));
    let folder = Cell::Id(folder_id);
    push(&mut query, &folder);
    query.build().execute(pool).await?;
    Ok(())
}

/// The six cells of one `inventoryfolders` row, in the `FOLDER_COLUMNS` order:
/// the C# DTO's field order, which is this schema's for neither table. See the
/// module documentation.
fn folder_cells(folder: &Folder) -> [(&'static str, Cell); 6] {
    [
        (
            "folderName",
            Cell::Text(substring_units(&folder.folder_name, FOLDER_NAME_UNITS)),
        ),
        ("type", Cell::Small(narrow(folder.kind))),
        ("version", Cell::Int(folder.version)),
        ("folderID", Cell::Id(folder.folder_id)),
        ("agentID", Cell::Id(folder.agent_id)),
        ("parentFolderID", Cell::Id(folder.parent_folder_id)),
    ]
}

/// The 21 cells of one `inventoryitems` row, in the `ITEM_COLUMNS` order: the
/// C# DTO's field order, which is not the order this schema declares the table
/// in. See the module documentation.
fn item_cells(item: &Item) -> [(&'static str, Cell); 21] {
    [
        ("assetID", Cell::Id(item.asset_id)),
        ("assetType", Cell::Int(item.asset_type)),
        (
            "inventoryName",
            Cell::Text(truncate_utf16(&item.inventory_name, ITEM_NAME_UNITS)),
        ),
        (
            "inventoryDescription",
            Cell::Text(truncate_utf16(
                &item.inventory_description,
                ITEM_DESCRIPTION_UNITS,
            )),
        ),
        (
            "inventoryNextPermissions",
            Cell::Int(item.inventory_next_permissions),
        ),
        (
            "inventoryCurrentPermissions",
            Cell::Int(item.inventory_current_permissions),
        ),
        ("invType", Cell::Int(item.inv_type)),
        ("creatorID", Cell::Text(item.creator_id.clone())),
        (
            "inventoryBasePermissions",
            Cell::Int(item.inventory_base_permissions),
        ),
        (
            "inventoryEveryOnePermissions",
            Cell::Int(item.inventory_everyone_permissions),
        ),
        ("salePrice", Cell::Int(item.sale_price)),
        ("saleType", Cell::Small(narrow(item.sale_type))),
        ("creationDate", Cell::Int(item.creation_date)),
        ("groupID", Cell::Id(item.group_id)),
        // `groupOwned` is `boolean` and `XInventoryItem.groupOwned` is an `int`,
        // so `CreateParameterValue` compares its text with `"true"` and stores
        // false for every value the pin can hold (TB275,
        // `PGSQLManager.cs` 223-226). The probe confirmed it: an item stored
        // with 1 reads back 0. This matches the pin.
        ("groupOwned", Cell::Flag(false)),
        ("flags", Cell::Int(item.flags)),
        ("inventoryID", Cell::Id(item.inventory_id)),
        ("parentFolderID", Cell::Id(item.parent_folder_id)),
        ("avatarID", Cell::Id(item.avatar_id)),
        (
            "inventoryGroupPermissions",
            Cell::Int(item.inventory_group_permissions),
        ),
        ("experienceID", Cell::Id(item.experience_id)),
    ]
}

/// `short.TryParse` of an `int`: the number when it fits a `smallint`, and 0
/// when it does not, which is what the pin stores rather than failing the write.
/// The probe confirmed the two agree at both ends of the width: `short.TryParse`
/// refuses `32768` and `-32769` and answers 0, which is what narrowing the
/// [`parsed`] answer of the same text gives.
pub(crate) fn narrow(value: i32) -> i16 {
    i16::try_from(value).unwrap_or(0)
}

/// The read's projection and its measured total, over the `WHERE` the caller
/// adds.
fn read_head(table: &'static str, columns: &[&'static str], measured: &[&str]) -> String {
    let total = measured_bytes(measured);
    let projection = projection(columns);
    format!("SELECT {projection}, ({total})::bigint AS {TEXT_BYTES} FROM {table} WHERE ")
}

/// Every column of the table, quoted, in the order the caller's column list
/// names them: `FOLDER_COLUMNS` and `ITEM_COLUMNS`, which is the C# DTO's field
/// order and the SQLite migration's, and not the order
/// `fixtures/db/postgres/schema.sql` declares the two tables in.
fn projection(columns: &[&'static str]) -> String {
    columns
        .iter()
        .map(|column| quoted(column))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The bytes of one row's measured text, as PostgreSQL measures them: the sum of
/// the byte lengths of the measured cells. Every term is cast to `bigint`
/// before the addition: `octet_length` answers `int4`, so at the altered column
/// widths the `inventory.row-bytes` row of `docs/LIMITS.md` contemplates, three
/// cells near 1 GB would overflow the `int4` addition and the read would fail
/// with a database error instead of the bound's refusal.
fn measured_bytes(measured: &[&str]) -> String {
    measured
        .iter()
        .map(|column| format!("coalesce(octet_length({}), 0)::bigint", quoted(column)))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Run one built statement and stream its rows, checking both read bounds
/// before a row is decoded.
///
/// This backend needs no `CASE WHEN` around the measured cells the way
/// `store.rs` does: the schema declares every text column `character varying`
/// and PostgreSQL enforces that width on the way in, so on the committed schema
/// no oversized cell can reach the driver. The bound is the same id and the same
/// 64 MiB, and what it refuses here is a read whose rows together carry more text
/// than that, or which keeps more rows than [`MAX_ROWS`].
///
/// The measure is a column of the row itself, `ferroan_text_bytes`, an
/// `octet_length` sum [`measured_bytes`] builds and PostgreSQL answers as
/// `bigint`, and it is read before `decode` touches any of the row's text, so a
/// refused row is never copied into a Rust `String`. A deployment that widened a
/// column is the one case this does not cover: the cell's bytes arrive in the
/// driver's row buffer with the rest of the row, and the per-row check stops the
/// read at that row instead of preventing the arrival. `docs/LIMITS.md` records
/// the same gap for this backend's row.
async fn drain<T>(
    query: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>,
    pool: &PgPool,
    decode: fn(&PgRow) -> Result<T, StoreError>,
) -> Result<Vec<T>, StoreError> {
    let mut stream = query.build().fetch(pool);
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

fn cell_text(row: &PgRow, column: &str) -> Result<String, StoreError> {
    match row.try_get::<Option<String>, _>(column) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(StoreError::Row(format!("{column} is null"))),
        Err(error) => Err(StoreError::Row(format!("{column}: {error}"))),
    }
}

/// An integer column, read as `Convert.ToInt32` reads it. A NULL is not an
/// integer and the pin's `Convert.ToInt32` of a `DBNull` throws, so this
/// refuses the row rather than answering 0.
fn cell_int(row: &PgRow, column: &str) -> Result<i32, StoreError> {
    row.try_get::<i32, _>(column)
        .map_err(|error| StoreError::Row(format!("{column}: {error}")))
}

/// A `smallint` column, read as `Convert.ToInt32` reads it. sqlx checks the
/// column's own type against the Rust one, so `inventoryfolders.type` and
/// `inventoryitems.saleType` are decoded as an `i16` and widened here rather
/// than cast in the statement, which the pin's `select *` does not do.
fn cell_small(row: &PgRow, column: &str) -> Result<i32, StoreError> {
    row.try_get::<i16, _>(column)
        .map(i32::from)
        .map_err(|error| StoreError::Row(format!("{column}: {error}")))
}

/// A uuid column, read the way the pin reads it. This schema declares the
/// columns `uuid` and PostgreSQL enforces it, so the driver hands over an
/// identifier and there is no text to parse: `DoQuery`
/// (`PGSQLGenericTableHandler.cs` 289-295) takes `reader[name].ToString()` and
/// runs `UUID.TryParse` on it, which reads a `Guid`'s text as the identifier and
/// a `DBNull` as the zero identifier. A NULL column is therefore the zero
/// identifier, as it is on the SQLite store.
///
/// A decode *failure* is not that case and is not folded into it. The pin's
/// leniency is over a value the reader hands it, and an `Err` from `try_get`
/// means the column is not the `uuid` this schema declares; answering the zero
/// identifier for that would report every row as belonging to the nil principal,
/// asset and folder instead of refusing the row. The other four decoders refuse,
/// and so does this one.
fn cell_uuid(row: &PgRow, column: &str) -> Result<Uuid, StoreError> {
    match row.try_get::<Option<Uuid>, _>(column) {
        Ok(Some(id)) => Ok(id),
        Ok(None) => Ok(Uuid::nil()),
        Err(error) => Err(StoreError::Row(format!("{column}: {error}"))),
    }
}

/// The `groupOwned` column, read as `Convert.ToInt32` reads a `boolean`: true is
/// 1 and false is 0. A NULL is not a boolean and the pin throws on it, so this
/// refuses the row.
fn cell_flag(row: &PgRow, column: &str) -> Result<i32, StoreError> {
    match row.try_get::<Option<bool>, _>(column) {
        Ok(Some(value)) => Ok(i32::from(value)),
        Ok(None) => Err(StoreError::Row(format!("{column} is null"))),
        Err(error) => Err(StoreError::Row(format!("{column}: {error}"))),
    }
}

fn decode_folder(row: &PgRow) -> Result<Folder, StoreError> {
    Ok(Folder {
        folder_name: cell_text(row, "folderName")?,
        kind: cell_small(row, "type")?,
        version: cell_int(row, "version")?,
        folder_id: cell_uuid(row, "folderID")?,
        agent_id: cell_uuid(row, "agentID")?,
        parent_folder_id: cell_uuid(row, "parentFolderID")?,
    })
}

fn decode_item(row: &PgRow) -> Result<Item, StoreError> {
    Ok(Item {
        asset_id: cell_uuid(row, "assetID")?,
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
        sale_type: cell_small(row, "saleType")?,
        creation_date: cell_int(row, "creationDate")?,
        group_id: cell_uuid(row, "groupID")?,
        group_owned: cell_flag(row, "groupOwned")?,
        flags: cell_int(row, "flags")?,
        inventory_id: cell_uuid(row, "inventoryID")?,
        parent_folder_id: cell_uuid(row, "parentFolderID")?,
        avatar_id: cell_uuid(row, "avatarID")?,
        inventory_group_permissions: cell_int(row, "inventoryGroupPermissions")?,
        experience_id: cell_uuid(row, "experienceID")?,
    })
}

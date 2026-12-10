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

// Ported to Rust for Ferroan from
//   Source/OpenSim.Data.PGSQL/PGSQLRegionData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs (CreateParameter, CreateParameterValue, DbtypeFromType, DbtypeFromString)
//   Source/OpenSim.Data.PGSQL/Resources/GridStore.migrations (GridStore version 10)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IRegionData` on the PostgreSQL `GridStore` version 10 `regions` table.
//!
//! The shapes this provider keeps from the pin, and that the MySQL provider
//! does not share:
//!
//! - **Integer and uuid binds.** The position and id parameters are bound as
//!   `int` and `uuid` (`CreateParameter` types them from the CLR value), not
//!   as the strings MySQL binds.
//! - **Typed parameters from `INFORMATION_SCHEMA`.** The constructor reads the
//!   realm's `column_name, data_type` pairs once (`LoadFieldTypes`, 72–94),
//!   and `Store` binds each field as the column's type: an `integer` cell is
//!   `int.TryParse` of its text and zero when it does not parse, a `bigint`
//!   cell is `long.TryParse` and zero when it does not, a `uuid` cell is
//!   `UUID.TryParse` and the nil UUID when it does not, and a text cell is
//!   the value itself (TB281, D175).
//! - **`lower()` on both sides of a name comparison, and no `ESCAPE` clause**
//!   (98, 116): PostgreSQL folds with the server's `lower()` and applies its
//!   own default escape, which the cross-read measures to be the backslash, so
//!   `Util.EscapeForLike` output behaves as it does under MySQL's
//!   `escape x'5C'`. The statement text carries no `ESCAPE` clause, as the
//!   pin's does not.
//! - **A NULL cell reads as `""`** (285): `result[s].ToString()` on `DBNull`
//!   is the empty string, so the field map never holds a null value, and
//!   `regionName` reads the same way (255).
//! - **A `Store` that swallows the exception and returns true** (340–369): an
//!   update or insert that fails is logged and `Store` still answers `true`;
//!   only an insert that reports no rows answers `false`, which a successful
//!   insert never does. A name past the column's 128 characters, an empty
//!   field list, and a primary-key collision therefore all answer `true` with
//!   nothing written (TB282).
//! - **No truncation.** The pin cuts no name; the MySQL provider's 128-unit
//!   cut has no counterpart here.
//!
//! The column list is the version 10 schema in order. The pin fills its list
//! from the first reader's schema table and then publishes it whole
//! (`PGSQLRegionData.cs` 261–270, `bc1f2d6eb3` on `develop`, TB8), so a
//! concurrent first read never sees a partial list; Ferroan reads a fixed list
//! and has no publication step to get wrong. The two id cells read the way
//! `UUID.TryParse(result[cell].ToString(), out id)` reads them (250, 253): the
//! `uuid` column arrives as a `Guid` whose text always parses, a NULL cell is
//! `DBNull`, whose text is empty and parses to nothing, and the nil UUID is
//! the answer both ways — no lookup is ever refused over an id cell. A NULL
//! among the four numeric cells still throws (`Convert.ToInt32` of `DBNull`,
//! TB271), and this provider refuses it the same way.
//!
//! ## The `bigint` bind (TB281, D175)
//!
//! `DbtypeFromString` has no `bigint` branch, so a `bigint` column's parameter
//! takes its type from the value's CLR type, while `CreateParameterValue`
//! always answers `Int64` for `bigint`. A string or `long` value therefore
//! builds a `Varchar`-typed parameter carrying `Int64`, which Npgsql 10.0.4
//! refuses inside `ExecuteNonQuery` ("Writing values of 'System.Int64' is not
//! supported for parameters having NpgsqlDbType 'Varchar'", measured); the
//! outer catch swallows it and the pin's `Store` answers `true` without
//! writing — neither the update nor the insert runs. Only a boxed `ulong`
//! value, which `DbtypeFromType` maps to `Bigint`, gets through, and that is
//! the shape `GridService.RegionInfo2RegionData` (755) produces; every value
//! a read hands back is text, so the read-modify-write paths
//! (`DeregisterRegion`, 414–440) meet the refusal on the pin.
//!
//! Ferroan's field map holds text only and cannot carry the type, so it takes
//! the value `CreateParameterValue` computes — `long.TryParse` of the cell's
//! text, zero when it does not parse — and binds it as the `Int64` the column
//! holds (D175). Registration then writes what the pin's registration writes:
//! the cross-read has the plugin store a row through the boxed-`ulong` shape
//! and Rust store one holding the same handle as text, and the pinned plugin
//! reads both cells back equal. The departure is the read-modify-write path:
//! where the pin swallows the refusal and writes nothing, Ferroan binds the
//! parsed value and writes, so a `DeregisterRegion`-shaped store clears the
//! online flag here, and an empty cell binds as the zero the parse answers.
//! The departure is a behaviour fix recorded in D175: nobody depends on
//! `DeregisterRegion` silently failing to clear the online flag.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::postgres::{PgPool, PgRow};
use uuid::Uuid;

use super::{
    MAX_RESULTS, MAX_ROW_BYTES, MAXIMUM_REGION_SIZE, RegionData, RegionFlag, RegionFuture,
    RegionStore, RegionStoreError, check, contains, overlaps,
};
use crate::agentprefs::model::parse_uuid;
use ferroan_diag::{REGIONS_FIELD_TYPES, REGIONS_RESULTS, REGIONS_ROW_BYTES};

/// The `regions` table of the `GridStore` version 10 schema, in table order.
/// The first five are read into the row; the rest fill its field map. The
/// names and their order are the MySQL version 11 list; the types differ
/// (`uuid` for the ids and the texture columns, `bigint` for the handles,
/// `integer` for the ports and the counters).
pub(super) const COLUMNS: [&str; 38] = [
    "uuid",
    "regionHandle",
    "regionName",
    "regionRecvKey",
    "regionSendKey",
    "regionSecret",
    "regionDataURI",
    "serverIP",
    "serverPort",
    "serverURI",
    "locX",
    "locY",
    "locZ",
    "eastOverrideHandle",
    "westOverrideHandle",
    "southOverrideHandle",
    "northOverrideHandle",
    "regionAssetURI",
    "regionAssetRecvKey",
    "regionAssetSendKey",
    "regionUserURI",
    "regionUserRecvKey",
    "regionUserSendKey",
    "regionMapTexture",
    "serverHttpPort",
    "serverRemotingPort",
    "owner_uuid",
    "originUUID",
    "access",
    "ScopeID",
    "sizeX",
    "sizeY",
    "flags",
    "last_seen",
    "PrincipalID",
    "Token",
    "parcelMapTexture",
    "viewerLocalAddress",
];

/// The five columns `PGSQLRegionData.RunCommand` leaves out of the field map
/// (274–283). The comparison is ordinal and exact, as the C# is.
pub(super) const STRUCTURAL: [&str; 5] = ["uuid", "ScopeID", "regionName", "locX", "locY"];

/// The column [`SELECT`] carries after the 38 cells: the measured byte total
/// of the row. [`decode`] reads it before it touches a cell, so a row past
/// [`MAX_ROW_BYTES`] is refused without one of its cells being copied into a
/// Rust `String`. The name is not a column of the table.
const MEASURED_COLUMN: &str = "ferroan_regions_bytes";

/// The two position columns `RunCommand` leaves out of the field map, so
/// `RegionData::validate` does not count them and the measure must not either.
const POSITION_COLUMNS: [&str; 2] = ["locX", "locY"];

/// The two id columns. A NULL or unparseable cell reads as the nil UUID, which
/// `validate` charges as its spelled length, so the measure floors them there.
const ID_COLUMNS: [&str; 2] = ["uuid", "ScopeID"];

/// The nil UUID spelled out: the length `RegionData::validate` charges for an
/// id cell.
const ID_BYTES: usize = 36;

/// `select "uuid"::text as "uuid", ...` over all 38 columns, then the measured
/// total. The cast is what `result[s].ToString()` produces for a `uuid`,
/// `bigint`, `integer` or text cell read through Npgsql 10.0.4 — a `Guid`
/// spells hyphenated and lower case, the integers spell canonically — and it
/// leaves NULL as NULL, which [`decode`] then reads as the empty string.
///
/// The measure is the budget [`RegionData::validate`] sums, term for term: the
/// region name, the two id columns floored at the nil UUID's length, the 33
/// field keys' names and their values, and the constant 72. The two position
/// columns are left out, because `validate` does not count them. Every term is
/// a `bigint`, so the addition cannot overflow `int4` at the altered column
/// widths [`MAX_ROW_BYTES`] contemplates.
static SELECT: LazyLock<String> = LazyLock::new(|| {
    let key_bytes: usize = 72
        + COLUMNS
            .iter()
            .filter(|name| !STRUCTURAL.contains(name))
            .map(|name| name.len())
            .sum::<usize>();
    let measured = COLUMNS
        .iter()
        .filter(|name| !POSITION_COLUMNS.contains(name))
        .map(|name| {
            let floor = if ID_COLUMNS.contains(name) {
                ID_BYTES
            } else {
                0
            };
            format!("coalesce(octet_length(\"{name}\"::text), {floor})::bigint")
        })
        .collect::<Vec<_>>()
        .join(" + ");
    let mut text = String::from("select ");
    for (index, name) in COLUMNS.iter().enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        text.push('"');
        text.push_str(name);
        text.push_str("\"::text as \"");
        text.push_str(name);
        text.push('"');
    }
    text.push_str(", ");
    text.push_str(&measured);
    text.push_str(" + ");
    text.push_str(&key_bytes.to_string());
    text.push_str(" as \"");
    text.push_str(MEASURED_COLUMN);
    text.push('"');
    text
});

/// The realm `[GridService] Realm` names; `GridServiceBase.cs` 43 defaults it.
pub const DEFAULT_REALM: &str = "regions";

/// One bound value, typed the way `PGSQLManager.CreateParameter` types it from
/// the value it carries. A `bigint` cell binds as the `Int64`
/// `CreateParameterValue` answers for it — `long.TryParse` of its text, zero
/// when it does not parse (TB281's fix, D175).
#[derive(Clone)]
pub(super) enum Bind {
    Text(String),
    Int(i32),
    Big(i64),
    Id(Uuid),
}

fn apply<'q>(
    mut query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    binds: &'q [Bind],
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    for bind in binds {
        query = match bind {
            Bind::Text(value) => query.bind(value.as_str()),
            Bind::Int(value) => query.bind(*value),
            Bind::Big(value) => query.bind(*value),
            Bind::Id(value) => query.bind(*value),
        };
    }
    query
}

/// The `regions` store on PostgreSQL. This does not run the `GridStore`
/// migration; the pinned plugin's constructor does.
#[derive(Clone)]
pub struct PgsqlRegionData {
    pool: PgPool,
    realm: String,
    /// The realm table's `column_name, data_type` pairs, as `LoadFieldTypes`
    /// reads them once at construction. Empty for a realm whose table does
    /// not exist, which is what the pin's dictionary holds too (72–94).
    field_types: BTreeMap<String, String>,
}

impl PgsqlRegionData {
    /// Open realm `regions`.
    pub async fn open(pool: PgPool) -> Result<Self, RegionStoreError> {
        Self::new(pool, DEFAULT_REALM).await
    }

    /// Open the table `[GridService] Realm` names. Anything that is not one
    /// identifier is refused, because the name is interpolated. The field
    /// types are read here, as the pinned constructor reads them.
    pub async fn new(pool: PgPool, realm: &str) -> Result<Self, RegionStoreError> {
        if !crate::sql_ident(realm) {
            return Err(RegionStoreError::Realm);
        }
        let field_types = load_field_types(&pool, realm).await?;
        Ok(Self {
            pool,
            realm: realm.to_owned(),
            field_types,
        })
    }

    /// `select CAST/::text(...) AS ..., ... from <realm>`, the statement shape
    /// every read uses. The realm is not quoted, as the pin's is not: an
    /// identifier PostgreSQL folds to lower case.
    fn from(&self) -> String {
        format!("{} from {}", *SELECT, self.realm)
    }

    /// One `select` with the result bound the way this port bounds it: the
    /// query carries `limit 1025`, every row carries the measured byte total
    /// [`decode`] reads before any of its cells, and the lookup is refused
    /// past [`MAX_RESULTS`]. The pin's `RunCommand` reads every matching row
    /// with no cap (238–291); both bounds are Ferroan's.
    async fn read(
        &self,
        sql: &str,
        binds: Vec<Bind>,
    ) -> Result<Vec<Arc<RegionData>>, RegionStoreError> {
        let bounded = format!("{sql} limit ${}", binds.len() + 1);
        let mut query = apply(sqlx::query(&bounded), &binds);
        query = query.bind((MAX_RESULTS + 1) as i32);
        let mut stream = query.fetch(&self.pool);
        let mut found = Vec::new();
        while let Some(row) = stream.try_next().await? {
            check(REGIONS_RESULTS, MAX_RESULTS, found.len() + 1)?;
            found.push(decode(&row)?);
        }
        Ok(found)
    }
}

/// `PGSQLRegionData.LoadFieldTypes` (72–94): the catalog query, with the realm
/// bound instead of interpolated after the identifier check. PostgreSQL holds
/// at most 1,600 columns in one table, so the read stops past that and reports
/// `regions.field-types`; the pin's dictionary has no cap. A column name the
/// catalog reports twice — a same-named table in two schemas, which the pin's
/// query does not filter out — is kept once here, where the pin's
/// `Dictionary.Add` throws.
async fn load_field_types(
    pool: &PgPool,
    realm: &str,
) -> Result<BTreeMap<String, String>, RegionStoreError> {
    const MAX_FIELD_TYPES: usize = 1600;
    let sql = "select column_name, data_type from INFORMATION_SCHEMA.COLUMNS \
               where table_name = lower($1) limit 1601";
    let mut types = BTreeMap::new();
    let mut stream = sqlx::query(sql).bind(realm).fetch(pool);
    while let Some(row) = stream.try_next().await? {
        let name: String = row
            .try_get("column_name")
            .map_err(|_| RegionStoreError::Row)?;
        let data_type: String = row
            .try_get("data_type")
            .map_err(|_| RegionStoreError::Row)?;
        check(REGIONS_FIELD_TYPES, MAX_FIELD_TYPES, types.len() + 1)?;
        types.insert(name, data_type);
    }
    Ok(types)
}

fn text(row: &PgRow, column: &str) -> Result<Option<String>, RegionStoreError> {
    row.try_get::<Option<String>, _>(column)
        .map_err(|_| RegionStoreError::Row)
}

/// `UUID.TryParse(result[cell].ToString(), out id)` (250, 253). The cell is a
/// `uuid` column, which Npgsql reads as a `Guid` and `ToString` spells
/// hyphenated and lower case, so a present cell always parses. A NULL cell is
/// `DBNull`, whose `ToString` is the empty string, and `UUID.TryParse`
/// refuses it and answers the nil UUID — measured on OpenMetaverse 1.2.9.
/// [`parse_uuid`] is that parser, so a NULL or unparseable cell is the nil
/// UUID and never refuses the lookup, on either id column.
fn id_cell(row: &PgRow, column: &str) -> Result<Uuid, RegionStoreError> {
    Ok(text(row, column)?
        .as_deref()
        .and_then(parse_uuid)
        .unwrap_or_default())
}

/// `Convert.ToInt32(result[cell])` (256–259). An `integer` cell reads as
/// `Int32` and converts; `DBNull` throws `InvalidCastException`, so a NULL
/// among the four refuses the whole lookup as it does on MySQL (TB271). The
/// `::text` cast spells an integer canonically, so a present cell parses.
fn number(row: &PgRow, column: &str) -> Result<i32, RegionStoreError> {
    text(row, column)?
        .and_then(|value| value.parse::<i32>().ok())
        .ok_or(RegionStoreError::Row)
}

/// `PGSQLRegionData.RunCommand` (238–291). A NULL cell reads as the empty
/// string everywhere (255, 285): `DBNull.ToString()` is `""`, so the field map
/// holds no null value on this provider, and `regionName` reads the same way.
/// A NULL among the four numeric cells throws (256–259, TB271) and is refused
/// here the same way.
fn decode(row: &PgRow) -> Result<Arc<RegionData>, RegionStoreError> {
    // The measured total is its own column, so the read stops on a row past
    // the bound before any of its cells is copied into a Rust `String`. The
    // measure is PostgreSQL's own octet lengths plus the constant the budget
    // also counts, which is the total `validate` sums below: the same terms,
    // the region name, the constant 72, both id strings and every field key
    // and value.
    let measured: i64 = row
        .try_get(MEASURED_COLUMN)
        .map_err(|_| RegionStoreError::Row)?;
    check(
        REGIONS_ROW_BYTES,
        MAX_ROW_BYTES,
        usize::try_from(measured).unwrap_or(usize::MAX),
    )?;

    let region_name = text(row, "regionName")?.unwrap_or_default();
    let region_id = id_cell(row, "uuid")?;
    let scope_id = id_cell(row, "ScopeID")?;
    let loc_x = number(row, "locX")?;
    let loc_y = number(row, "locY")?;
    let size_x = number(row, "sizeX")?;
    let size_y = number(row, "sizeY")?;

    let mut data = BTreeMap::new();
    for name in COLUMNS {
        if STRUCTURAL.contains(&name) {
            continue;
        }
        let value = Some(text(row, name)?.unwrap_or_default());
        data.insert(name.to_owned(), value);
    }
    let region = Arc::new(RegionData::new(
        region_id,
        scope_id,
        region_name,
        loc_x,
        loc_y,
        size_x,
        size_y,
        data,
    ));
    // A row from the server is outside input like any other, so the field and
    // byte bounds a store enforces are enforced on the way back too; the
    // measure above is the early refusal, this stays the aggregate check.
    region.validate()?;
    Ok(region)
}

/// .NET's `int.TryParse` under `NumberStyles.Integer`, which
/// `CreateParameterValue` uses for an `integer` column: leading and trailing
/// U+0009 to U+000D and U+0020, a trailing NUL only after that whitespace, a
/// leading sign, and any failure answers zero. The pin's own answers for the
/// twenty recorded spellings are in
/// [fixtures/friends/dotnet-parse.json](../../../../fixtures/friends/dotnet-parse.json)
/// under `integer_cases`, written by `cargo xtask friends parse-generate` from
/// the pin's ladder and read by the bind fold's test, so neither holds a
/// number measured by hand. The edges come from the probed helper the friends
/// and groups stores already use rather than from `str::trim`, which is wider
/// than the pin's — it also trims U+0085, U+00A0, U+1680, U+2000 through
/// U+200A, U+2028, U+2029, U+202F, U+205F and U+3000, each of which the pin
/// refuses — and which does not strip the trailing NUL the pin accepts.
pub(super) fn dotnet_parse_i32(value: &str) -> i32 {
    crate::dotnet::parse_i32(value).unwrap_or(0)
}

/// .NET's `long.TryParse` under `NumberStyles.Integer`, which
/// `CreateParameterValue` uses for a `bigint` column: the same edges as
/// [`dotnet_parse_i32`] and any failure answers zero. The pin's own answers for
/// the recorded spellings — `"4398046513152"` and `"-9223372036854775808"`
/// parse, `"9223372036854775808"` (2^63), `"1,000"` and a leading NUL do not,
/// under both the invariant and the en-US culture — are in
/// [fixtures/friends/dotnet-parse.json](../../../../fixtures/friends/dotnet-parse.json).
/// `cargo xtask friends parse-generate` writes that file by calling the pin's
/// `PGSQLManager.CreateParameterValue`, and the bind fold's test reads it, so
/// neither holds a number copied out of a document.
pub(super) fn dotnet_parse_i64(value: &str) -> i64 {
    crate::dotnet::parse_i64(value).unwrap_or(0)
}

/// `CreateParameterValue(value, PGFieldType)` (PGSQLManager.cs) for the four
/// types the version 10 schema holds: an `integer` cell is
/// [`dotnet_parse_i32`] of its text, a `bigint` cell is [`dotnet_parse_i64`]
/// of it — the `Int64` the pin answers for the type registration reaches, and
/// the fold TB281's fix binds (D175) — a `uuid` cell is `UUID.TryParse`, the
/// nil UUID when it does not parse and [`parse_uuid`] being that parser, and
/// a text cell is the value itself. A cell the map holds nothing for is the
/// empty string, as `CreateParameter`'s null hack turns it. `"character"`,
/// `"character varying"` and `"text"` all bind as text, and so does any type
/// the catalog reports that `DbtypeFromString` does not name, because both of
/// its ladders fall back to `Varchar` and the value unchanged.
pub(super) fn field_bind(data_type: Option<&str>, value: Option<&str>) -> Bind {
    let value = value.unwrap_or("");
    match data_type {
        Some("integer") => Bind::Int(dotnet_parse_i32(value)),
        Some("bigint") => Bind::Big(dotnet_parse_i64(value)),
        Some("uuid") => Bind::Id(parse_uuid(value).unwrap_or_default()),
        _ => Bind::Text(value.to_owned()),
    }
}

impl RegionStore for PgsqlRegionData {
    /// `PGSQLRegionData.Store` (293–370). The caller's row loses its reserved
    /// keys; nothing is truncated and `regionName` is never updated. Both
    /// statements bind the position as `int`, the ids as `uuid` and a `bigint`
    /// cell as the `Int64` `CreateParameterValue` answers for it (D175). An
    /// update that matches a row ends the store; one that matches nothing
    /// falls through to the insert. Every failure is swallowed and answered
    /// `true` (340–369), so this answers `false` only for an insert reporting
    /// no rows, which a successful insert never does.
    fn store(&self, data: Arc<RegionData>) -> RegionFuture<'_, bool> {
        Box::pin(async move {
            data.validate()?;
            data.remove_reserved_fields();

            let fields = data.data();

            let mut names: Vec<&str> = Vec::with_capacity(fields.len());
            let mut field_binds: Vec<Bind> = Vec::with_capacity(fields.len());
            for (name, value) in &fields {
                if !crate::sql_ident(name) {
                    // The pin interpolates the name into the statement and
                    // the parameter text, so a name that is not one
                    // identifier makes the statement fail, the catch swallows
                    // it, and Store answers true (measured shape: `evil
                    // name`). Ferroan refuses to build the statement and
                    // answers the same, rather than send what it cannot
                    // vouch for.
                    tracing::warn!(
                        field = %name,
                        "PG regions store refused a field name that is not one SQL identifier; \
                         the pin's statement fails and Store answers true"
                    );
                    return Ok(true);
                }
                check(
                    REGIONS_ROW_BYTES,
                    MAX_ROW_BYTES,
                    name.len().max(value.as_ref().map_or(0, String::len)),
                )?;
                names.push(name);
                field_binds.push(field_bind(
                    self.field_types.get(name).map(String::as_str),
                    value.as_deref(),
                ));
            }

            let mut update = format!(
                "update {realm} set \"locX\" = $1, \"locY\" = $2, \"sizeX\" = $3, \"sizeY\" = $4",
                realm = self.realm
            );
            let mut update_binds: Vec<Bind> = vec![
                Bind::Int(data.pos_x()),
                Bind::Int(data.pos_y()),
                Bind::Int(data.size_x()),
                Bind::Int(data.size_y()),
            ];
            for (index, name) in names.iter().enumerate() {
                update.push_str(", \"");
                update.push_str(name);
                update.push_str("\" = $");
                update.push_str(&(index + 5).to_string());
            }
            update_binds.extend(field_binds.iter().cloned());
            let id_slot = 5 + names.len();
            update.push_str(&format!(" where uuid = ${id_slot}"));
            update_binds.push(Bind::Id(data.region_id()));
            if !data.scope_id().is_nil() {
                update.push_str(&format!(" and \"ScopeID\" = ${}", id_slot + 1));
                update_binds.push(Bind::Id(data.scope_id()));
            }

            // The pool checkout stands in for `conn.Open()`, which is outside
            // the pin's try: a connection that cannot open reaches the caller
            // as an error on both sides.
            let mut conn = self.pool.acquire().await?;
            match apply(sqlx::query(&update), &update_binds)
                .execute(&mut *conn)
                .await
            {
                Ok(result) if result.rows_affected() >= 1 => return Ok(true),
                // `< 1` falls through to the insert (342).
                Ok(_) => {}
                Err(error) => {
                    // The outer catch (363–366) logs and falls through to
                    // `return true`.
                    tracing::warn!(
                        error = %error,
                        "PG regions update failed; Store answers true as the pin's catch does"
                    );
                    return Ok(true);
                }
            }

            // The pin joins the field names into the column list and the
            // value list with the separators inside each fragment (344–346),
            // so an empty list leaves an empty identifier in the column list
            // and a trailing comma and colon in the value list: the statement
            // fails — PostgreSQL reports a zero-length delimited identifier,
            // measured — the inner catch swallows it, and Store answers true.
            // PostgreSQL's counterpart of MySQL's false (TB269); the join
            // below reproduces the shape. The update never names `regionName`
            // (311), so a stored row keeps the name it was inserted with
            // (TB270's shape here).
            let column_list = names.join("\", \"");
            let value_list = (0..names.len())
                .map(|index| format!("${}", index + 8))
                .collect::<Vec<_>>()
                .join(", ");
            let insert = format!(
                "insert into {realm} (uuid, \"ScopeID\", \"locX\", \"locY\", \"sizeX\", \
                 \"sizeY\", \"regionName\", \"{column_list}\") \
                 values ($1, $2, $3, $4, $5, $6, $7, {value_list})",
                realm = self.realm
            );
            let mut insert_binds: Vec<Bind> = vec![
                Bind::Id(data.region_id()),
                Bind::Id(data.scope_id()),
                Bind::Int(data.pos_x()),
                Bind::Int(data.pos_y()),
                Bind::Int(data.size_x()),
                Bind::Int(data.size_y()),
                Bind::Text(data.region_name()),
            ];
            insert_binds.extend(field_binds);

            match apply(sqlx::query(&insert), &insert_binds)
                .execute(&mut *conn)
                .await
            {
                // `< 1` answers false (352–355); an insert that succeeds
                // always reports its one row.
                Ok(result) => Ok(result.rows_affected() >= 1),
                Err(error) => {
                    // The inner catch (357–360) logs and falls through to
                    // `return true`.
                    tracing::warn!(
                        error = %error,
                        "PG regions insert failed; Store answers true as the pin's catch does"
                    );
                    Ok(true)
                }
            }
        })
    }

    fn get_by_id(&self, region_id: Uuid, scope: Uuid) -> RegionFuture<'_, Option<Arc<RegionData>>> {
        Box::pin(async move {
            // `where uuid = :regionID` (181): the uuid column compares as a
            // uuid, so no cell shape can be malformed here.
            let mut sql = format!("{} where uuid = $1", self.from());
            let mut binds = vec![Bind::Id(region_id)];
            if !scope.is_nil() {
                sql.push_str(" and \"ScopeID\" = $2");
                binds.push(Bind::Id(scope));
            }
            let found = self.read(&sql, binds).await?;
            Ok(found.into_iter().next())
        })
    }

    fn get_by_name<'a>(
        &'a self,
        pattern: &'a str,
        scope: Uuid,
    ) -> RegionFuture<'a, Option<Vec<Arc<RegionData>>>> {
        Box::pin(async move {
            check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, pattern.len())?;
            // `lower()` on both sides and no `ESCAPE` clause (98): the server
            // folds and applies its own default escape, the backslash, so the
            // pattern reaches the server exactly as `Util.EscapeForLike`
            // left it.
            let mut sql = format!("{} where lower(\"regionName\") like lower($1)", self.from());
            let mut binds = vec![Bind::Text(pattern.to_owned())];
            if !scope.is_nil() {
                sql.push_str(" and \"ScopeID\" = $2");
                binds.push(Bind::Id(scope));
            }
            sql.push_str(" order by lower(\"regionName\")");
            // PostgreSQL answers an empty list where nothing matched, as the
            // MySQL provider does and the Null provider does not.
            Ok(Some(self.read(&sql, binds).await?))
        })
    }

    fn get_specific<'a>(
        &'a self,
        name: &'a str,
        scope: Uuid,
    ) -> RegionFuture<'a, Option<Arc<RegionData>>> {
        Box::pin(async move {
            check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, name.len())?;
            // `lower()` on both sides (116), and no `order by`: where two rows
            // fold to one name, which row answers is the server's, as it is
            // on the pin.
            let mut sql = format!("{} where lower(\"regionName\") = lower($1)", self.from());
            let mut binds = vec![Bind::Text(name.to_owned())];
            if !scope.is_nil() {
                sql.push_str(" and \"ScopeID\" = $2");
                binds.push(Bind::Id(scope));
            }
            let found = self.read(&sql, binds).await?;
            Ok(found.into_iter().next())
        })
    }

    fn get_at(
        &self,
        pos_x: i32,
        pos_y: i32,
        scope: Uuid,
    ) -> RegionFuture<'_, Option<Arc<RegionData>>> {
        Box::pin(async move {
            // C# searches from the point down by MaximumRegionSize and takes
            // the first row that contains it (164–174). The subtraction
            // wraps, as an unchecked C# int does.
            let (sql, binds) = box_query(
                &self.from(),
                pos_x.wrapping_sub(MAXIMUM_REGION_SIZE),
                pos_x,
                pos_y.wrapping_sub(MAXIMUM_REGION_SIZE),
                pos_y,
                scope,
            );
            let found = self.read(&sql, binds).await?;
            Ok(found.into_iter().find(|row| contains(row, pos_x, pos_y)))
        })
    }

    fn get_range(
        &self,
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        scope: Uuid,
    ) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        Box::pin(async move {
            let (sql, binds) = box_query(
                &self.from(),
                start_x.wrapping_sub(MAXIMUM_REGION_SIZE),
                end_x,
                start_y.wrapping_sub(MAXIMUM_REGION_SIZE),
                end_y,
                scope,
            );
            let found = self.read(&sql, binds).await?;
            Ok(found
                .into_iter()
                .filter(|row| overlaps(row, start_x, start_y, end_x, end_y))
                .collect())
        })
    }

    fn delete(&self, region_id: Uuid) -> RegionFuture<'_, bool> {
        Box::pin(async move {
            // `delete from <realm> where uuid = :UUID` (389–402), and no
            // catch: a database error reaches the caller, as it does on the
            // pin, where the MySQL provider's framework swallows one.
            let result = sqlx::query(&format!("delete from {} where uuid = $1", self.realm))
                .bind(region_id)
                .execute(&self.pool)
                .await?;
            Ok(result.rows_affected() > 0)
        })
    }

    fn get_flagged(&self, flag: RegionFlag, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        Box::pin(async move {
            // `WHERE ("flags" & <int>) <> 0` (429–441), the flag interpolated
            // as the pin interpolates it. The pin adds the scopeID parameter
            // even when the SQL does not name it; Npgsql ignores a parameter
            // the text does not reference, and a positional bind is only
            // added when the clause is.
            let mut sql = format!(
                "{} where (\"flags\" & {}) <> 0",
                self.from(),
                flag.as_bits()
            );
            let mut binds = Vec::new();
            if !scope.is_nil() {
                sql.push_str(" and \"ScopeID\" = $1");
                binds.push(Bind::Id(scope));
            }
            self.read(&sql, binds).await
        })
    }
}

/// The `locX between ? and ? and locY between ? and ?` shape both position
/// reads use, with the scope clause and its bind when the scope is not zero.
/// The positions bind as `int`, as `CreateParameter` types the C# ints.
fn box_query(
    from: &str,
    start_x: i32,
    end_x: i32,
    start_y: i32,
    end_y: i32,
    scope: Uuid,
) -> (String, Vec<Bind>) {
    let mut sql = format!("{from} where \"locX\" between $1 and $2 and \"locY\" between $3 and $4");
    let mut binds = vec![
        Bind::Int(start_x),
        Bind::Int(end_x),
        Bind::Int(start_y),
        Bind::Int(end_y),
    ];
    if !scope.is_nil() {
        sql.push_str(" and \"ScopeID\" = $5");
        binds.push(Bind::Id(scope));
    }
    (sql, binds)
}

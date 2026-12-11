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
//   Source/OpenSim.Data/IGroupsData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGroupsData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs
//   Source/OpenSim.Data.PGSQL/PGSQLFramework.cs
//   Source/OpenSim.Data.PGSQL/Resources/os_groups_Store.migrations
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IGroupsData` on PostgreSQL: the port of `PGSQLGroupsData`
//! (`PGSQLGroupsData.cs` 34-381) and the `PGSql*Handler` classes over
//! `PGSQLGenericTableHandler`, against the `os_groups_Store` version 6
//! schema at the pin. The SQLite store (`store.rs`, Q33a) keeps its own
//! `REPLACE` and loose typing; this module reproduces the PostgreSQL
//! plugin's own behavior, which differs in the ways the method docs name.
//!
//! The store does not run the `os_groups_Store` migration; the caller that
//! requires the store checks the version (`ferroan_db::Pool::require_stores`,
//! version 6 for PostgreSQL in `expected.rs`). The C# handler runs the
//! migration when its groups table is constructed
//! (`PGSQLGenericTableHandler.cs` 64-71), and the oracle's
//! `PGSQLGroupsData` constructor does the same, so a cross-read database is
//! migrated by the pinned plugin.
//!
//! Every value is bound, typed the way `PGSQLManager.CreateParameter`
//! types it from the column's declared type (`PGSQLManager.cs` 200-243,
//! 305-319): a `uuid` column takes the `UUID.TryParse` answer (nil when the
//! text does not parse), an `integer` column the `int.TryParse` answer (0
//! when the text does not parse, out-of-range text included), and a text
//! column the string itself. The declared types are fixed by the version 6
//! migration, so `pg_column` carries the map the plugin reads at runtime
//! from `INFORMATION_SCHEMA.COLUMNS` (`PGSQLGenericTableHandler.cs`
//! 99-121). Reads cast every column to text: the plugin's reader converts
//! each cell through its declared type before `ToString()`
//! (`PGSQLGenericTableHandler.cs` 279-325), and PostgreSQL's own text
//! rendering of a `uuid`, an `integer` or a `varchar` is exactly the
//! `Guid.ToString()`, `Int32.ToString()` and string the reader answers.
//!
//! `Store` is an `UPDATE` of the declared fields and the `Data` keys,
//! `WHERE` the table's primary key, then an `INSERT` of the same names when
//! no row matched (`PGSQLGenericTableHandler.cs` 366-470) — not the SQLite
//! store's `REPLACE`: a column the `Data` omits keeps its stored value on
//! an update, and a first insert must carry every `NOT NULL` column the
//! migration gives no default (`Charter`, `InsigniaID`, `FounderID`,
//! `OwnerRoleID` on the groups table, `SelectedRoleID` and `AccessToken` on
//! membership, `Message` on notices), or PostgreSQL refuses the row on both
//! sides. A `Data` key outside the table's `data_columns` — a declared
//! column such as `GroupID` included — is refused with `StoreError::Column`
//! before the statement, as the SQLite store refuses it; the plugin's
//! statement fails on those keys here too (an unknown column, or a second
//! assignment to a declared one, `PGSQLGenericTableHandler.cs` 415-424), so
//! both sides refuse and the row stays untouched. The invites' `TMStamp` is
//! the one `timestamp` column: the plugin casts its text to a `DateTime`
//! and throws (`PGSQLManager.cs` 227-234; probed through the oracle:
//! `InvalidCastException`), so this store refuses the key with
//! `StoreError::Stamp`.
//!
//! `RetrieveGroups` (81-96) binds its escaped pattern with `ESCAPE '\'`,
//! the same escaping as the SQLite store (`search_pattern`); an empty
//! pattern answers every listed group. `Get(fields, keys)`
//! (`PGSQLGenericTableHandler.cs` 227-260) tests only that the field and
//! key counts are equal, so an empty pair builds `WHERE ` with nothing
//! after it and PostgreSQL rejects the statement; no groups caller passes
//! one, and this store refuses the empty pair with `StoreError::EmptyPair`
//! before the statement. A mismatched pair answers no rows, as the handler
//! does; `GetCount` answers 0 and `Delete` answers false on a mismatch
//! (481-482, 522-523).
//!
//! Two statements of the pin fail on PostgreSQL 16 and this store issues
//! them unchanged, because the plugin's observable behavior is the failure:
//! `GroupsCount` compares `"Location"` with `""`, which PostgreSQL reads as
//! a zero-length delimited identifier (TB row in
//! `docs/TRANQUILLITY_BUGS.md`), and the two `DeleteOld` statements cast
//! `TMStamp` through `::abstime`, a type PostgreSQL 16 removed; there
//! `PGSQLFramework.ExecuteNonQuery` (55-75) swallows the statement's error
//! and answers success having removed nothing, so `delete_old_invites` and
//! `delete_old_notices` swallow a statement error the same way and a
//! connection error still propagates, as the framework's own split does
//! (`dbcon.Open()` sits outside its `try`).
//!
//! Every read runs under the two bounds the pin does not have (Q577), shared
//! with the SQLite store: `MAX_STORE_ROWS` rows per read
//! (`groups.store-rows`) and `MAX_STORE_ROW_BYTES` of text bytes per read,
//! counted per row before the row is decoded and across the rows it keeps
//! (`groups.store-row-bytes`). A batch read's chunks share both counts: the
//! kept-row count and the text total go into every chunk's read, and the row
//! that would pass either across all of them is refused inside that chunk's
//! read, before any chunk buffers past what the batch has kept. The plugin's `Get` keeps every row a `select`
//! matches (`PGSQLGenericTableHandler.cs` 227-258, whose `DoQuery` 260-327
//! keeps them); the version 6
//! schema bounds its `uuid`, `integer` and `varchar` cells by type, but
//! `Charter` and `Message` are unbounded `text`, and the database file is
//! outside input. [`PgGroupsStore::fetch_rows`] streams the statement,
//! measures the row's own text bytes in SQL and refuses past either bound
//! with `StoreError::Limit`, reporting through its limit id. The writes bind
//! what the caller gives them, uncapped, as the plugin's `Store` does.

use std::collections::BTreeMap;

use ferroan_db::{Backend, Pool};
use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::postgres::PgRow;
use uuid::Uuid;

#[cfg(test)]
use super::model::TABLES;
use super::model::{
    BANS, BATCH_SIZE, BanData, DEFAULT_REALM, GROUPS, GroupData, INVITES, InvitationData,
    MEMBERSHIP, MembershipData, NOTICES, NoticeData, PRINCIPALS, PrincipalData, ROLEMEMBERSHIP,
    ROLES, RoleData, RoleMembershipData, Table, omv_uuid, search_pattern,
};
use super::store::{MAX_STORE_ROW_BYTES, MAX_STORE_ROWS, StoreError, TEXT_BYTES};

/// The PostgreSQL type of one column at `os_groups_Store` version 6, the
/// set `PGSQLManager.CreateParameterValue` (200-243) converts a bound value
/// through and `pg_column` answers for the migration's fixed schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PgColumn {
    /// `uuid`: the `UUID.TryParse` answer, nil when the text does not parse.
    Uuid,
    /// `integer`: the `int.TryParse` answer, 0 when the text does not parse.
    Integer,
    /// `character varying`, `text` and the version 6 `varchar(36)` `Powers`:
    /// the string itself.
    Text,
    /// `timestamp without time zone`: the plugin casts the text to a
    /// `DateTime` and throws, so the store refuses the key.
    Stamp,
}

/// The type the version 6 migration gives one column of one table. The
/// plugin reads the same types at runtime from `INFORMATION_SCHEMA`
/// (`PGSQLGenericTableHandler.LoadFieldTypes` 99-121); the migration is
/// fixed at the pin, so the map is fixed here. `Powers` is the one column
/// whose type the SQLite and PostgreSQL stores disagree on: `bigint(20)`
/// in the SQLite migration, `varchar(36)` from version 3 here
/// (`os_groups_Store.migrations` version 3), so it stays text and never
/// answers the SQLite store's saturating `Int64`.
fn pg_column(spec: &Table, column: &str) -> PgColumn {
    if matches!(
        column,
        "GroupID"
            | "RoleID"
            | "InviteID"
            | "NoticeID"
            | "InsigniaID"
            | "FounderID"
            | "OwnerRoleID"
            | "SelectedRoleID"
            | "AccessToken"
            | "ActiveGroupID"
            | "AttachmentItemID"
    ) {
        return PgColumn::Uuid;
    }
    if spec.suffix == "_invites" && column == "TMStamp" {
        return PgColumn::Stamp;
    }
    if spec.int_columns.contains(&column) {
        return PgColumn::Integer;
    }
    PgColumn::Text
}

/// The table's primary-key columns, the `WHERE` of the handler's `UPDATE`
/// (`GetConstraints` 137-172 reads them from the table's unique indexes;
/// the version 6 migration gives each of the eight tables exactly one, the
/// primary key, and the version 5 indexes are not unique).
fn pk_columns(spec: &Table) -> &'static [&'static str] {
    match spec.suffix {
        "_groups" => &["GroupID"],
        "_membership" => &["GroupID", "PrincipalID"],
        "_roles" => &["GroupID", "RoleID"],
        "_rolemembership" => &["GroupID", "RoleID", "PrincipalID"],
        "_invites" => &["InviteID"],
        "_notices" => &["NoticeID"],
        "_principals" => &["PrincipalID"],
        "_bans" => &["GroupID", "PrincipalID"],
        _ => &[],
    }
}

/// One bound value, typed the way `PGSQLManager.CreateParameter`
/// (`PGSQLManager.cs` 305-319) types it from the column's declared type.
#[derive(Debug, Clone, Copy)]
enum Bind<'a> {
    Uuid(Uuid),
    Int(i32),
    Text(&'a str),
}

/// What the handler's count test answers for one field/key pair
/// (`PGSQLGenericTableHandler.cs` 229-230, 481-482, 522-523), with the
/// empty pair the row names: the handler tests only that the counts are
/// equal, so an empty pair builds `WHERE ` with nothing after it and
/// PostgreSQL rejects the statement. No groups caller passes one; this
/// store refuses it before the statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pair {
    /// The counts differ: the handler answers no rows (`Get`), false
    /// (`Delete`) or 0 (`GetCount`) without a statement.
    Mismatch,
    /// The counts agree and the pair is not empty: build the statement.
    Matched,
    /// Both lists are empty: refuse before the statement.
    Empty,
}

fn pair(fields: &[&str], keys_len: usize) -> Pair {
    if fields.is_empty() && keys_len == 0 {
        Pair::Empty
    } else if fields.len() != keys_len {
        Pair::Mismatch
    } else {
        Pair::Matched
    }
}

/// The groups store on PostgreSQL: the port of `PGSQLGroupsData` and its
/// eight handlers over `PGSQLGenericTableHandler`
/// (`PGSQLGroupsData.cs` 34-517), the sibling of the SQLite
/// [`GroupsStore`](super::GroupsStore) the row's MySQL store will join
/// (P1.10b).
pub struct PgGroupsStore {
    pool: Pool,
    realm: String,
}

impl PgGroupsStore {
    /// Open realm `os_groups`, the `[Groups] Realm` default. This does not
    /// migrate the database.
    pub fn open(pool: Pool) -> Result<Self, StoreError> {
        Self::new(pool, DEFAULT_REALM)
    }

    /// `[Groups] Realm` from the configuration. Anything that is not one
    /// identifier is refused, because the name is interpolated. A pool that
    /// is not PostgreSQL is refused: `PGSQLGroupsData` speaks PostgreSQL
    /// only, and the SQLite store is `store.rs`.
    pub fn new(pool: Pool, realm: &str) -> Result<Self, StoreError> {
        crate::sql_ident(realm)
            .then_some(())
            .ok_or(StoreError::Realm)?;
        if pool.backend() != Backend::Postgres {
            return Err(StoreError::Backend("postgres"));
        }
        Ok(Self {
            pool,
            realm: realm.to_string(),
        })
    }

    pub const fn backend(&self) -> Backend {
        self.pool.backend()
    }

    pub async fn close(self) {
        self.pool.close().await;
    }

    /// The pool, for the tests' raw seeds: the version 6 schema gives the
    /// four uuid columns of the groups table and `Charter` no default, and
    /// the invites' `TMStamp` is not writable from text at all, so a few
    /// rows the cross-read needs are inserted directly.
    #[cfg(test)]
    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }

    /// The realm plus a table suffix, spelled as the plugin spells it and
    /// therefore left unquoted: `os_groups_groups` by default. See
    /// [`table_name`] for why the quotes are absent.
    fn table(&self, spec: &Table) -> String {
        table_name(&self.realm, spec)
    }

    // ---------------------------------------------------------------- groups

    /// `StoreGroup`: the `UPDATE`-then-`INSERT` of `Store`
    /// (`PGSQLGenericTableHandler.cs` 366-470), `GroupID` declared and the
    /// `Data` keys converted per column.
    pub async fn store_group(&self, data: &GroupData) -> Result<bool, StoreError> {
        let declared = [("GroupID", Bind::Uuid(data.group_id))];
        self.store_rows(&GROUPS, &declared, &data.data).await
    }

    /// `RetrieveGroup(UUID)` (`PGSQLGroupsData.cs` 63-70): the row for this
    /// id, or none. The id binds as a `uuid` parameter, the plugin's typed
    /// binding for the column (`PGSQLGenericTableHandler.cs` 181-198).
    pub async fn retrieve_group(&self, group_id: Uuid) -> Result<Option<GroupData>, StoreError> {
        let rows = self
            .get_rows(&GROUPS, &["GroupID"], &[Bind::Uuid(group_id)])
            .await?;
        first(rows, group_from_row)
    }

    /// `RetrieveGroup(string name)` (72-79): the row whose `Name` is exactly
    /// this text, or none. PostgreSQL `=` on `varchar` compares as stored,
    /// so the name is case-sensitive, as on the SQLite store.
    pub async fn retrieve_group_by_name(
        &self,
        name: &str,
    ) -> Result<Option<GroupData>, StoreError> {
        let rows = self
            .get_rows(&GROUPS, &["Name"], &[Bind::Text(name)])
            .await?;
        first(rows, group_from_row)
    }

    /// `RetrieveGroups(pattern)` (81-96). An empty pattern answers every
    /// listed group (`"ShowInList" = 1` alone, the comment at 86 saying why
    /// the MySQL store's `WHERE 1` is not used here). Any other text is the
    /// bound parameter wrapped in `%`, escaped with `\` for `LIKE`, matched
    /// case-insensitively through `lower()` on both sides with the pattern's
    /// own `ESCAPE '\'` (93-94); `%`, `_` and `\` in the text match only
    /// themselves. PostgreSQL's `lower()` folds beyond ASCII, so `CAFÉ`
    /// matches `café` here where the SQLite store's ASCII-only `lower()`
    /// does not — the engine answers, on both sides alike.
    pub async fn retrieve_groups(&self, pattern: &str) -> Result<Vec<GroupData>, StoreError> {
        if pattern.is_empty() {
            return self
                .fetch_mapped(&GROUPS, r#""ShowInList" = 1"#, &[], group_from_row)
                .await;
        }
        let like = search_pattern(pattern);
        self.fetch_mapped(
            &GROUPS,
            r#""ShowInList" = 1 AND lower("Name") LIKE lower($1) ESCAPE '\'"#,
            &[Bind::Text(&like)],
            group_from_row,
        )
        .await
    }

    /// `DeleteGroup` (98-101): whether the statement removed the row.
    pub async fn delete_group(&self, group_id: Uuid) -> Result<bool, StoreError> {
        self.delete_rows(&GROUPS, &["GroupID"], &[Bind::Uuid(group_id)])
            .await
    }

    /// `GroupsCount` (103-106) through the handler's `GetCount(string
    /// where)` (`PGSQLGenericTableHandler.cs` 545-558). The statement is
    /// the plugin's, `"Location" = ""` included: PostgreSQL reads `""` as a
    /// zero-length delimited identifier and rejects it, so on PostgreSQL 16
    /// the call fails here exactly as it fails through the oracle (TB row
    /// in `docs/TRANQUILLITY_BUGS.md`). The error is the engine's, rendered
    /// as `StoreError::Db`, not a Ferroan refusal.
    pub async fn groups_count(&self) -> Result<i64, StoreError> {
        let sql = format!(
            "SELECT count(*) FROM {} WHERE \"Location\" = \"\"",
            self.table(&GROUPS)
        );
        let rows = self.fetch_single(&sql, &[]).await?;
        let row = rows
            .first()
            .ok_or_else(|| StoreError::Row("count(*) answered no row".to_string()))?;
        row.try_get::<i64, _>(0)
            .map_err(|error| StoreError::Row(error.to_string()))
    }

    // ----------------------------------------------------------- membership

    /// `RetrieveMember` (`PGSQLGroupsData.cs` 116-124): the row for this
    /// group and principal, or none.
    pub async fn retrieve_member(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<MembershipData>, StoreError> {
        let rows = self
            .get_rows(
                &MEMBERSHIP,
                &["GroupID", "PrincipalID"],
                &[Bind::Uuid(group_id), Bind::Text(principal_id)],
            )
            .await?;
        first(rows, membership_from_row)
    }

    /// `RetrieveMembers` (111-114): every member row of this group (113).
    pub async fn retrieve_members(
        &self,
        group_id: Uuid,
    ) -> Result<Vec<MembershipData>, StoreError> {
        self.fetch_mapped(
            &MEMBERSHIP,
            r#""GroupID" = $1"#,
            &[Bind::Uuid(group_id)],
            membership_from_row,
        )
        .await
    }

    /// `RetrieveMemberships` (126-129): every group this principal belongs
    /// to.
    pub async fn retrieve_memberships(
        &self,
        principal_id: &str,
    ) -> Result<Vec<MembershipData>, StoreError> {
        self.fetch_mapped(
            &MEMBERSHIP,
            r#""PrincipalID" = $1"#,
            &[Bind::Text(principal_id)],
            membership_from_row,
        )
        .await
    }

    /// `StoreMember` (131-134).
    pub async fn store_member(&self, data: &MembershipData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", Bind::Uuid(data.group_id)),
            ("PrincipalID", Bind::Text(data.principal_id.as_str())),
        ];
        self.store_rows(&MEMBERSHIP, &declared, &data.data).await
    }

    /// `DeleteMember` (136-140).
    pub async fn delete_member(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<bool, StoreError> {
        self.delete_rows(
            &MEMBERSHIP,
            &["GroupID", "PrincipalID"],
            &[Bind::Uuid(group_id), Bind::Text(principal_id)],
        )
        .await
    }

    /// `MemberCount` (142-145): how many members this group has. The
    /// handler's `GetCount` binds a `Guid` per key (520-543); the id is
    /// already one here.
    pub async fn member_count(&self, group_id: Uuid) -> Result<i64, StoreError> {
        self.count_rows(&MEMBERSHIP, &["GroupID"], &[Bind::Uuid(group_id)])
            .await
    }

    // ----------------------------------------------------------------- roles

    /// `StoreRole` (149-152). `Powers` is the `varchar(36)` column of the
    /// version 6 schema: text through, never the SQLite store's saturating
    /// `Int64` read, and longer than 36 characters PostgreSQL refuses on
    /// both sides.
    pub async fn store_role(&self, data: &RoleData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", Bind::Uuid(data.group_id)),
            ("RoleID", Bind::Uuid(data.role_id)),
        ];
        self.store_rows(&ROLES, &declared, &data.data).await
    }

    /// `RetrieveRole` (154-163): this group's role, or none.
    pub async fn retrieve_role(
        &self,
        group_id: Uuid,
        role_id: Uuid,
    ) -> Result<Option<RoleData>, StoreError> {
        let rows = self
            .get_rows(
                &ROLES,
                &["GroupID", "RoleID"],
                &[Bind::Uuid(group_id), Bind::Uuid(role_id)],
            )
            .await?;
        first(rows, role_from_row)
    }

    /// `RetrieveRoles` (165-169): every role of this group.
    pub async fn retrieve_roles(&self, group_id: Uuid) -> Result<Vec<RoleData>, StoreError> {
        self.fetch_mapped(
            &ROLES,
            r#""GroupID" = $1"#,
            &[Bind::Uuid(group_id)],
            role_from_row,
        )
        .await
    }

    /// `DeleteRole` (171-175).
    pub async fn delete_role(&self, group_id: Uuid, role_id: Uuid) -> Result<bool, StoreError> {
        self.delete_rows(
            &ROLES,
            &["GroupID", "RoleID"],
            &[Bind::Uuid(group_id), Bind::Uuid(role_id)],
        )
        .await
    }

    /// `RoleCount` (177-180).
    pub async fn role_count(&self, group_id: Uuid) -> Result<i64, StoreError> {
        self.count_rows(&ROLES, &["GroupID"], &[Bind::Uuid(group_id)])
            .await
    }

    // -------------------------------------------------------- rolemembership

    /// `RetrieveRolesMembers` (186-191): every role membership of this
    /// group.
    pub async fn retrieve_roles_members(
        &self,
        group_id: Uuid,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        self.fetch_mapped(
            &ROLEMEMBERSHIP,
            r#""GroupID" = $1"#,
            &[Bind::Uuid(group_id)],
            role_membership_from_row,
        )
        .await
    }

    /// `RetrieveRoleMembers` (193-199): the members of this role.
    pub async fn retrieve_role_members(
        &self,
        group_id: Uuid,
        role_id: Uuid,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        self.fetch_mapped(
            &ROLEMEMBERSHIP,
            r#""GroupID" = $1 AND "RoleID" = $2"#,
            &[Bind::Uuid(group_id), Bind::Uuid(role_id)],
            role_membership_from_row,
        )
        .await
    }

    /// `RetrieveMemberRoles` (201-207): every role this principal holds in
    /// this group.
    pub async fn retrieve_member_roles(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        self.fetch_mapped(
            &ROLEMEMBERSHIP,
            r#""GroupID" = $1 AND "PrincipalID" = $2"#,
            &[Bind::Uuid(group_id), Bind::Text(principal_id)],
            role_membership_from_row,
        )
        .await
    }

    /// `RetrieveRoleMember` (209-218): this principal in this role, or none.
    pub async fn retrieve_role_member(
        &self,
        group_id: Uuid,
        role_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<RoleMembershipData>, StoreError> {
        let rows = self
            .get_rows(
                &ROLEMEMBERSHIP,
                &["GroupID", "RoleID", "PrincipalID"],
                &[
                    Bind::Uuid(group_id),
                    Bind::Uuid(role_id),
                    Bind::Text(principal_id),
                ],
            )
            .await?;
        first(rows, role_membership_from_row)
    }

    /// `RoleMemberCount` (220-224).
    pub async fn role_member_count(
        &self,
        group_id: Uuid,
        role_id: Uuid,
    ) -> Result<i64, StoreError> {
        self.count_rows(
            &ROLEMEMBERSHIP,
            &["GroupID", "RoleID"],
            &[Bind::Uuid(group_id), Bind::Uuid(role_id)],
        )
        .await
    }

    /// `StoreRoleMember` (226-229): the three declared columns, with no
    /// `Data`.
    pub async fn store_role_member(&self, data: &RoleMembershipData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", Bind::Uuid(data.group_id)),
            ("RoleID", Bind::Uuid(data.role_id)),
            ("PrincipalID", Bind::Text(data.principal_id.as_str())),
        ];
        let empty = BTreeMap::new();
        self.store_rows(&ROLEMEMBERSHIP, &declared, &empty).await
    }

    /// `DeleteRoleMember` (231-235).
    pub async fn delete_role_member(&self, data: &RoleMembershipData) -> Result<bool, StoreError> {
        self.delete_rows(
            &ROLEMEMBERSHIP,
            &["GroupID", "RoleID", "PrincipalID"],
            &[
                Bind::Uuid(data.group_id),
                Bind::Uuid(data.role_id),
                Bind::Text(data.principal_id.as_str()),
            ],
        )
        .await
    }

    /// `DeleteMemberAllRoles` (237-241).
    pub async fn delete_member_all_roles(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<bool, StoreError> {
        self.delete_rows(
            &ROLEMEMBERSHIP,
            &["GroupID", "PrincipalID"],
            &[Bind::Uuid(group_id), Bind::Text(principal_id)],
        )
        .await
    }

    // ------------------------------------------------------------- principals

    /// `StorePrincipal` (246-249): the two declared columns, with no `Data`.
    pub async fn store_principal(&self, data: &PrincipalData) -> Result<bool, StoreError> {
        let declared = [
            ("PrincipalID", Bind::Text(data.principal_id.as_str())),
            ("ActiveGroupID", Bind::Uuid(data.active_group_id)),
        ];
        let empty = BTreeMap::new();
        self.store_rows(&PRINCIPALS, &declared, &empty).await
    }

    /// `RetrievePrincipal` (251-258): this principal's active group, or
    /// none.
    pub async fn retrieve_principal(
        &self,
        principal_id: &str,
    ) -> Result<Option<PrincipalData>, StoreError> {
        let rows = self
            .get_rows(&PRINCIPALS, &["PrincipalID"], &[Bind::Text(principal_id)])
            .await?;
        first(rows, principal_from_row)
    }

    /// `DeletePrincipal` (260-263).
    pub async fn delete_principal(&self, principal_id: &str) -> Result<bool, StoreError> {
        self.delete_rows(&PRINCIPALS, &["PrincipalID"], &[Bind::Text(principal_id)])
            .await
    }

    // ---------------------------------------------------------------- invites

    /// `StoreInvitation` (268-271). `Data` without `TMStamp` leaves the
    /// column's `now()` default in place; `Data` with it is refused with
    /// `StoreError::Stamp`, the key the plugin's `DateTime` cast throws on
    /// (`PGSQLManager.cs` 227-234).
    pub async fn store_invitation(&self, data: &InvitationData) -> Result<bool, StoreError> {
        let declared = [
            ("InviteID", Bind::Uuid(data.invite_id)),
            ("GroupID", Bind::Uuid(data.group_id)),
            ("RoleID", Bind::Uuid(data.role_id)),
            ("PrincipalID", Bind::Text(data.principal_id.as_str())),
        ];
        self.store_rows(&INVITES, &declared, &data.data).await
    }

    /// `RetrieveInvitation(inviteID)` (273-281). The invite's `TMStamp` —
    /// the one `timestamp` column — comes back from the plugin as a
    /// current-culture `DateTime` rendering; this store answers PostgreSQL's
    /// own text of the stored value, the recorded Q33a decision carried
    /// over (`docs/found/Q33a.md`, `docs/found/Q33c.md`), and nothing in
    /// the service reads the text.
    pub async fn retrieve_invitation(
        &self,
        invite_id: Uuid,
    ) -> Result<Option<InvitationData>, StoreError> {
        let rows = self
            .get_rows(&INVITES, &["InviteID"], &[Bind::Uuid(invite_id)])
            .await?;
        first(rows, invitation_from_row)
    }

    /// `RetrieveInvitation(groupID, principalID)` (283-292).
    pub async fn retrieve_invitation_of(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<InvitationData>, StoreError> {
        let rows = self
            .get_rows(
                &INVITES,
                &["GroupID", "PrincipalID"],
                &[Bind::Uuid(group_id), Bind::Text(principal_id)],
            )
            .await?;
        first(rows, invitation_from_row)
    }

    /// `DeleteInvite` (294-297).
    pub async fn delete_invite(&self, invite_id: Uuid) -> Result<bool, StoreError> {
        self.delete_rows(&INVITES, &["InviteID"], &[Bind::Uuid(invite_id)])
            .await
    }

    /// `DeleteOldInvites` (`PGSqlGroupsInvitesHandler.DeleteOld`
    /// 456-466): the plugin's own statement, `"TMStamp"::abstime::timestamp`
    /// included. PostgreSQL 16 removed `abstime`, the statement fails, and
    /// `PGSQLFramework.ExecuteNonQuery` (55-75) swallows the failure and
    /// answers 0, so the call answers success having removed nothing (TB row
    /// in `docs/TRANQUILLITY_BUGS.md`). The port reproduces that split: a
    /// statement error is swallowed and answered as success, a connection
    /// error propagates, because the framework opens its connection outside
    /// its `try`.
    pub async fn delete_old_invites(&self) -> Result<(), StoreError> {
        let sql = format!(
            "delete from {} where \"TMStamp\"::abstime::timestamp < now() - INTERVAL '2 week'",
            self.table(&INVITES)
        );
        self.run_ignoring_statement_error(&sql, &[]).await
    }

    // ---------------------------------------------------------------- notices

    /// `StoreNotice` (308-311). The notices' `TMStamp` is the `integer`
    /// column of the version 6 schema, not a timestamp: `Data["TMStamp"]`
    /// is Unix seconds, converted by the `int.TryParse` rule like every
    /// other integer column.
    pub async fn store_notice(&self, data: &NoticeData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", Bind::Uuid(data.group_id)),
            ("NoticeID", Bind::Uuid(data.notice_id)),
        ];
        self.store_rows(&NOTICES, &declared, &data.data).await
    }

    /// `RetrieveNotice(noticeID)` (313-321).
    pub async fn retrieve_notice(&self, notice_id: Uuid) -> Result<Option<NoticeData>, StoreError> {
        let rows = self
            .get_rows(&NOTICES, &["NoticeID"], &[Bind::Uuid(notice_id)])
            .await?;
        first(rows, notice_from_row)
    }

    /// `RetrieveNotices` (323-328): every notice of this group.
    pub async fn retrieve_notices(&self, group_id: Uuid) -> Result<Vec<NoticeData>, StoreError> {
        self.fetch_mapped(
            &NOTICES,
            r#""GroupID" = $1"#,
            &[Bind::Uuid(group_id)],
            notice_from_row,
        )
        .await
    }

    /// `DeleteNotice` (330-333).
    pub async fn delete_notice(&self, notice_id: Uuid) -> Result<bool, StoreError> {
        self.delete_rows(&NOTICES, &["NoticeID"], &[Bind::Uuid(notice_id)])
            .await
    }

    /// `DeleteOldNotices` (`PGSqlGroupsNoticesHandler.DeleteOld`
    /// 482-492): the same swallowed statement as `delete_old_invites`, over
    /// the `integer` `TMStamp` column.
    pub async fn delete_old_notices(&self) -> Result<(), StoreError> {
        let sql = format!(
            "delete from {} where \"TMStamp\"::abstime::timestamp < now() - INTERVAL '2 week'",
            self.table(&NOTICES)
        );
        self.run_ignoring_statement_error(&sql, &[]).await
    }

    // ----------------------------------------------------------- combinations

    /// `RetrievePrincipalGroupMembership`: the PostgreSQL plugin answers
    /// null — the `TODO` at `PGSQLGroupsData.cs` 343-347, which the service
    /// does not use.
    pub async fn retrieve_principal_group_membership(
        &self,
        _principal_id: &str,
        _group_id: Uuid,
    ) -> Result<Option<MembershipData>, StoreError> {
        Ok(None)
    }

    /// `RetrievePrincipalGroupMemberships`: likewise null (348-352).
    pub async fn retrieve_principal_group_memberships(
        &self,
        _principal_id: &str,
    ) -> Result<Option<Vec<MembershipData>>, StoreError> {
        Ok(None)
    }

    // ------------------------------------------------------------------- bans

    /// `RetrieveBans` (355): the avatars banned from the group.
    pub async fn retrieve_bans(&self, group_id: Uuid) -> Result<Vec<BanData>, StoreError> {
        self.fetch_mapped(
            &BANS,
            r#""GroupID" = $1"#,
            &[Bind::Uuid(group_id)],
            ban_from_row,
        )
        .await
    }

    /// `RetrieveBan` (357-361): this avatar's ban, or none.
    pub async fn retrieve_ban(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<BanData>, StoreError> {
        let rows = self
            .get_rows(
                &BANS,
                &["GroupID", "PrincipalID"],
                &[Bind::Uuid(group_id), Bind::Text(principal_id)],
            )
            .await?;
        first(rows, ban_from_row)
    }

    /// `StoreBan` (363). `Data["BanTime"]` is when, in Unix seconds, through
    /// the `integer` column.
    pub async fn store_ban(&self, data: &BanData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", Bind::Uuid(data.group_id)),
            ("PrincipalID", Bind::Text(data.principal_id.as_str())),
        ];
        self.store_rows(&BANS, &declared, &data.data).await
    }

    /// `DeleteBan` (365-366).
    pub async fn delete_ban(&self, group_id: Uuid, principal_id: &str) -> Result<bool, StoreError> {
        self.delete_rows(
            &BANS,
            &["GroupID", "PrincipalID"],
            &[Bind::Uuid(group_id), Bind::Text(principal_id)],
        )
        .await
    }

    // --------------------------------------------------------- batch lookups

    /// `RetrieveGroupsByID` (370-371): the groups with these ids that exist,
    /// in any order. `GroupsBatch.Get` (`IGroupsData.cs` 178-190) renders
    /// each id, `Distinct()` in first-occurrence order, `Chunk()` at
    /// `BATCH_SIZE` keys per statement, and answers one `IN` lookup per
    /// chunk concatenated; an empty id list answers nothing without a
    /// statement (the chunk sequence is empty), as the plugin's does.
    pub async fn retrieve_groups_by_id(
        &self,
        group_ids: &[Uuid],
    ) -> Result<Vec<GroupData>, StoreError> {
        let ids = batch_ids(group_ids);
        let mut found = Vec::new();
        let mut bytes = 0u64;
        for chunk in ids.chunks(BATCH_SIZE) {
            let binds: Vec<Bind> = chunk.iter().map(|id| Bind::Uuid(*id)).collect();
            // The batch is one logical read, so both bounds cover what it keeps
            // across its chunks, not only what one statement answers (Q577,
            // `groups.store-rows` and `groups.store-row-bytes`): the kept-row
            // count and the text total go into the chunk's read and come back
            // out of it, and the chunk's read refuses the row that would pass
            // either across the two, so no chunk buffers past the counts the
            // batch has kept.
            let (rows, carried) = self
                .get_in(&GROUPS, "GroupID", &binds, found.len(), bytes)
                .await?;
            bytes = carried;
            for row in &rows {
                found.push(group_from_row(row)?);
            }
        }
        Ok(found)
    }

    /// `RetrieveRolesOfGroups` (373-374): every role of these groups, with
    /// the same batching.
    pub async fn retrieve_roles_of_groups(
        &self,
        group_ids: &[Uuid],
    ) -> Result<Vec<RoleData>, StoreError> {
        let ids = batch_ids(group_ids);
        let mut found = Vec::new();
        let mut bytes = 0u64;
        for chunk in ids.chunks(BATCH_SIZE) {
            let binds: Vec<Bind> = chunk.iter().map(|id| Bind::Uuid(*id)).collect();
            // As `retrieve_groups_by_id`: both bounds cover the batch's kept
            // rows and text across its chunks, carried into every chunk's read
            // (Q577, `groups.store-rows` and `groups.store-row-bytes`).
            let (rows, carried) = self
                .get_in(&ROLES, "GroupID", &binds, found.len(), bytes)
                .await?;
            bytes = carried;
            for row in &rows {
                found.push(role_from_row(row)?);
            }
        }
        Ok(found)
    }

    /// `RetrievePrincipalRoles` (376-377): every role this principal holds,
    /// in every group. The store answers it from one `rolemembership`
    /// lookup, not through the memberships the interface default walks, as
    /// on the SQLite store.
    pub async fn retrieve_principal_roles(
        &self,
        principal_id: &str,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        self.fetch_mapped(
            &ROLEMEMBERSHIP,
            r#""PrincipalID" = $1"#,
            &[Bind::Text(principal_id)],
            role_membership_from_row,
        )
        .await
    }

    // -------------------------------------------------------------- internals

    /// `Get(fields, keys)` (`PGSQLGenericTableHandler.cs` 227-260): the rows
    /// whose every named column equals its bound key. The handler tests only
    /// that the counts are equal, so an empty pair builds `WHERE ` with
    /// nothing after it and PostgreSQL rejects the statement; this store
    /// refuses the empty pair with `StoreError::EmptyPair` before the
    /// statement, and a mismatched pair answers no rows without one, as the
    /// handler's count test does (229-230).
    async fn get_rows(
        &self,
        spec: &Table,
        fields: &[&str],
        keys: &[Bind<'_>],
    ) -> Result<Vec<PgRow>, StoreError> {
        match pair(fields, keys.len()) {
            Pair::Empty => return Err(StoreError::EmptyPair),
            Pair::Mismatch => return Ok(Vec::new()),
            Pair::Matched => {}
        }
        let terms = fields
            .iter()
            .enumerate()
            .map(|(index, field)| format!("{} = ${}", quote(field), index + 1))
            .collect::<Vec<_>>()
            .join(" AND ");
        let sql = format!(
            "SELECT {} FROM {} WHERE {}",
            projection(spec),
            self.table(spec),
            terms
        );
        self.fetch_rows(&sql, keys).await
    }

    /// `Get(field, keys)` (201-225): the rows whose column is any of these
    /// keys, one parameter each. The handler's first test answers an empty
    /// key list with no rows and no statement (203-204); the port does the
    /// same. The kept row count and the text byte total of the read so far go
    /// in, so a batch read's chunks share one row bound and one byte bound and
    /// the read refuses inside the chunk the row that would pass either across
    /// both.
    async fn get_in(
        &self,
        spec: &Table,
        field: &str,
        keys: &[Bind<'_>],
        kept: usize,
        total: u64,
    ) -> Result<(Vec<PgRow>, u64), StoreError> {
        if keys.is_empty() {
            return Ok((Vec::new(), total));
        }
        let marks = (1..=keys.len())
            .map(|index| format!("${index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {} FROM {} WHERE {} IN ({marks})",
            projection(spec),
            self.table(spec),
            quote(field)
        );
        self.fetch_rows_from(&sql, keys, kept, total).await
    }

    /// `Store` (366-470): the `UPDATE` of the declared fields and the `Data`
    /// keys `WHERE` the table's primary key, then the `INSERT` of the same
    /// names when no row matched, answering whether either statement
    /// affected a row. PostgreSQL counts the rows an `UPDATE` matched, so a
    /// re-store of identical values still answers true, and the columns a
    /// `Data` omits keep their stored values on the update path.
    ///
    /// A `Data` key outside the table's `data_columns` — which includes keys
    /// naming a declared column, such as `GroupID` — is refused here with
    /// `StoreError::Column`, before the statement, as the SQLite store
    /// refuses it; the plugin's statement fails on those keys on PostgreSQL
    /// too (an unknown column at 415-424, or a second assignment to the
    /// declared one), so both sides refuse and the row stays untouched. The
    /// invites' `TMStamp` is refused with `StoreError::Stamp`: the plugin
    /// casts its text to a `DateTime` and throws.
    async fn store_rows(
        &self,
        spec: &Table,
        declared: &[(&str, Bind<'_>)],
        data: &BTreeMap<String, String>,
    ) -> Result<bool, StoreError> {
        let mut names: Vec<&str> = Vec::with_capacity(declared.len() + data.len());
        let mut binds: Vec<Bind> = Vec::with_capacity(declared.len() + data.len());
        for (name, bind) in declared {
            names.push(name);
            binds.push(*bind);
        }
        for (key, value) in data {
            if !spec.data_columns.contains(&key.as_str()) {
                return Err(StoreError::Column(key.clone()));
            }
            let bind = match pg_column(spec, key) {
                PgColumn::Uuid => Bind::Uuid(omv_uuid(value)),
                PgColumn::Integer => Bind::Int(pg_int(value)),
                PgColumn::Text => Bind::Text(value.as_str()),
                PgColumn::Stamp => return Err(StoreError::Stamp(key.clone())),
            };
            names.push(key.as_str());
            binds.push(bind);
        }
        let pks = pk_columns(spec);
        if pks.is_empty() {
            // The version 6 migration gives every one of the eight tables a
            // primary key; a spec without one would answer an UPDATE with no
            // WHERE, so the store refuses rather than guess.
            return Err(StoreError::Row(format!(
                "{} has no key columns to update by",
                self.table(spec)
            )));
        }
        let positions: BTreeMap<&str, usize> = names
            .iter()
            .enumerate()
            .map(|(index, name)| (*name, index + 1))
            .collect();
        let mut pk_terms = Vec::with_capacity(pks.len());
        for pk in pks {
            match positions.get(pk) {
                Some(position) => pk_terms.push(format!("{} = ${position}", quote(pk))),
                None => {
                    return Err(StoreError::Row(format!(
                        "the key column {pk} is not among the stored names of {}",
                        self.table(spec)
                    )));
                }
            }
        }
        let table = self.table(spec);
        let assignments = names
            .iter()
            .enumerate()
            .map(|(index, name)| format!("{} = ${}", quote(name), index + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let marks = (1..=binds.len())
            .map(|index| format!("${index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let columns = names
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(", ");
        let update = format!(
            "UPDATE {table} SET {assignments} WHERE {}",
            pk_terms.join(" AND ")
        );
        if self.run(&update, &binds).await? > 0 {
            return Ok(true);
        }
        let insert = format!("INSERT INTO {table} ({columns}) VALUES ({marks})");
        Ok(self.run(&insert, &binds).await? > 0)
    }

    /// `Delete(fields, keys)` (475-511): whether the statement removed a
    /// row. A mismatched pair answers false without a statement, as the
    /// handler's count test does (481-482); an empty pair is refused as in
    /// `get_rows`, where the handler builds `WHERE ` with nothing after it.
    async fn delete_rows(
        &self,
        spec: &Table,
        fields: &[&str],
        keys: &[Bind<'_>],
    ) -> Result<bool, StoreError> {
        match pair(fields, keys.len()) {
            Pair::Empty => return Err(StoreError::EmptyPair),
            Pair::Mismatch => return Ok(false),
            Pair::Matched => {}
        }
        let terms = fields
            .iter()
            .enumerate()
            .map(|(index, field)| format!("{} = ${}", quote(field), index + 1))
            .collect::<Vec<_>>()
            .join(" AND ");
        let sql = format!("DELETE FROM {} WHERE {terms}", self.table(spec));
        Ok(self.run(&sql, keys).await? > 0)
    }

    /// `GetCount(fields, keys)` (520-543): how many rows match. A
    /// mismatched pair answers 0 without a statement, as the handler's count
    /// test does (522-523); an empty pair is refused as in `get_rows`. The
    /// handler binds a `Guid` per key here; every caller of the interface
    /// passes id columns, which the typed binds carry.
    async fn count_rows(
        &self,
        spec: &Table,
        fields: &[&str],
        keys: &[Bind<'_>],
    ) -> Result<i64, StoreError> {
        match pair(fields, keys.len()) {
            Pair::Empty => return Err(StoreError::EmptyPair),
            Pair::Mismatch => return Ok(0),
            Pair::Matched => {}
        }
        let terms = fields
            .iter()
            .enumerate()
            .map(|(index, field)| format!("{} = ${}", quote(field), index + 1))
            .collect::<Vec<_>>()
            .join(" AND ");
        let sql = format!("SELECT count(*) FROM {} WHERE {terms}", self.table(spec));
        let rows = self.fetch_single(&sql, keys).await?;
        let row = rows
            .first()
            .ok_or_else(|| StoreError::Row("count(*) answered no row".to_string()))?;
        row.try_get::<i64, _>(0)
            .map_err(|error| StoreError::Row(error.to_string()))
    }

    /// `SELECT` with every column cast to the text its declared type answers
    /// through `ToString()`, `WHERE` and the binds, for one row shape.
    async fn fetch_mapped<T>(
        &self,
        spec: &Table,
        where_sql: &str,
        binds: &[Bind<'_>],
        map: impl Fn(&PgRow) -> Result<T, StoreError>,
    ) -> Result<Vec<T>, StoreError> {
        let sql = format!(
            "SELECT {} FROM {} WHERE {where_sql}",
            projection(spec),
            self.table(spec)
        );
        let rows = self.fetch_rows(&sql, binds).await?;
        rows.iter().map(map).collect()
    }

    /// One projection statement, read one row at a time under both store
    /// bounds (Q577): a row count past `MAX_STORE_ROWS` and a row's own, or
    /// the read's running total of, text bytes past `MAX_STORE_ROW_BYTES`
    /// refuse with `StoreError::Limit`, each reporting through its limit id
    /// (`groups.store-rows`, `groups.store-row-bytes`). The statement comes
    /// from [`projection`], which answers NULL for every measured cell of a
    /// row past the byte bound, so a refused row's cells are never copied,
    /// and the check runs before the row is decoded. The pin has no matching
    /// bound: `PGSQLGenericTableHandler.Get` (227-258) hands the statement to
    /// `DoQuery` (260-327), which keeps every row a `select` matches through
    /// its `while (reader.Read())` loop (278) and `result.Add` (323), and the
    /// database is outside input. The two `count(*)` statements answer one
    /// row and go through [`Self::fetch_single`].
    async fn fetch_rows(&self, sql: &str, binds: &[Bind<'_>]) -> Result<Vec<PgRow>, StoreError> {
        let (rows, _) = self.fetch_rows_from(sql, binds, 0, 0).await?;
        Ok(rows)
    }

    /// [`Self::fetch_rows`] carrying one read's kept-row count and text-byte
    /// total in and out. A batch read is one logical read cut into chunks, so
    /// the row bound covers every chunk it keeps and not only the rows of one
    /// statement (Q577, `groups.store-rows`) and the byte bound covers every
    /// chunk's text (Q577, `groups.store-row-bytes`): the caller threads the
    /// counts it has kept, and the read refuses the row that would pass either
    /// across both, ahead of reading that row's bytes — the order a single read
    /// answers them in, which is what `docs/LIMITS.md`'s `groups.store-rows`
    /// documents.
    async fn fetch_rows_from(
        &self,
        sql: &str,
        binds: &[Bind<'_>],
        kept: usize,
        mut total: u64,
    ) -> Result<(Vec<PgRow>, u64), StoreError> {
        let pool = self
            .pool
            .postgres()
            .ok_or(StoreError::Backend("postgres"))?;
        let query = bind_all(sqlx::query(sql), binds);
        let mut stream = query.fetch(pool);
        let mut rows = Vec::new();
        while let Some(row) = stream.try_next().await? {
            // The count is what this read keeps across all of a batch's chunks,
            // so the row that would pass `MAX_STORE_ROWS` with the rows already
            // kept is refused here, before its cells are measured or decoded,
            // reporting one more than the cap as the limit row documents. The
            // caller only ever passes a count at or below the cap, so the sum
            // cannot overflow.
            if kept + rows.len() >= MAX_STORE_ROWS {
                ferroan_diag::refuse(
                    ferroan_diag::GROUPS_STORE_ROWS,
                    ferroan_diag::Kind::Hard,
                    MAX_STORE_ROWS as u64,
                    (MAX_STORE_ROWS + 1) as u64,
                    "groups",
                );
                return Err(StoreError::Limit);
            }
            // The row's own text, measured by PostgreSQL. The projection has
            // already answered NULL for every measured cell of a row past the
            // bound, so refusing here loses nothing the read keeps.
            let declared = row
                .try_get::<i64, _>(TEXT_BYTES)
                .map_err(|error| StoreError::Row(error.to_string()))?;
            if declared > MAX_STORE_ROW_BYTES as i64 {
                ferroan_diag::refuse(
                    ferroan_diag::GROUPS_STORE_ROW_BYTES,
                    ferroan_diag::Kind::Hard,
                    MAX_STORE_ROW_BYTES as u64,
                    u64::try_from(declared).unwrap_or(u64::MAX),
                    "groups",
                );
                return Err(StoreError::Limit);
            }
            total += u64::try_from(declared).unwrap_or(0);
            if total > MAX_STORE_ROW_BYTES as u64 {
                ferroan_diag::refuse(
                    ferroan_diag::GROUPS_STORE_ROW_BYTES,
                    ferroan_diag::Kind::Hard,
                    MAX_STORE_ROW_BYTES as u64,
                    total,
                    "groups",
                );
                return Err(StoreError::Limit);
            }
            rows.push(row);
        }
        Ok((rows, total))
    }

    /// One statement that answers a single `count(*)` row: the engine answers
    /// one row whatever the table holds, so the read bounds do not apply and
    /// the row is read as it is. The count statements never carry a
    /// projection, so they cannot go through [`Self::fetch_rows`].
    async fn fetch_single(&self, sql: &str, binds: &[Bind<'_>]) -> Result<Vec<PgRow>, StoreError> {
        let pool = self
            .pool
            .postgres()
            .ok_or(StoreError::Backend("postgres"))?;
        let query = bind_all(sqlx::query(sql), binds);
        Ok(query.fetch_all(pool).await?)
    }

    async fn run(&self, sql: &str, binds: &[Bind<'_>]) -> Result<u64, StoreError> {
        let pool = self
            .pool
            .postgres()
            .ok_or(StoreError::Backend("postgres"))?;
        let query = bind_all(sqlx::query(sql), binds);
        Ok(query.execute(pool).await?.rows_affected())
    }

    /// The statement of `PGSQLFramework.ExecuteNonQuery`'s `try` (55-75):
    /// the statement's own error is logged there and answered as 0 rows,
    /// while a connection the framework cannot open propagates out of the
    /// helper. The port answers a `sqlx::Error::Database` — the statement
    /// PostgreSQL rejected — as success having removed nothing, and lets
    /// every other error, the pool's included, propagate.
    async fn run_ignoring_statement_error(
        &self,
        sql: &str,
        binds: &[Bind<'_>],
    ) -> Result<(), StoreError> {
        match self.run(sql, binds).await {
            Err(StoreError::Db(sqlx::Error::Database(_))) => Ok(()),
            other => other.map(|_| ()),
        }
    }

    /// Delete every row of all eight tables. Tests use this so a shared
    /// database starts empty.
    #[cfg(test)]
    pub(crate) async fn wipe(&self) -> Result<(), StoreError> {
        for spec in TABLES {
            let sql = format!("DELETE FROM {}", self.table(&spec));
            self.run(&sql, &[]).await?;
        }
        Ok(())
    }
}

/// Bind every value of one statement, in order.
fn bind_all<'a>(
    mut query: sqlx::query::Query<'a, sqlx::Postgres, sqlx::postgres::PgArguments>,
    binds: &[Bind<'a>],
) -> sqlx::query::Query<'a, sqlx::Postgres, sqlx::postgres::PgArguments> {
    for bind in binds {
        query = match bind {
            Bind::Uuid(value) => query.bind(*value),
            Bind::Int(value) => query.bind(*value),
            Bind::Text(value) => query.bind(*value),
        };
    }
    query
}

/// `First<T>` as the plugin's callers read it (`PGSQLGroupsData.cs` 66-69):
/// the first row, mapped, or none.
fn first<T>(
    rows: Vec<PgRow>,
    map: impl Fn(&PgRow) -> Result<T, StoreError>,
) -> Result<Option<T>, StoreError> {
    match rows.into_iter().next() {
        Some(row) => Ok(Some(map(&row)?)),
        None => Ok(None),
    }
}

/// The realm plus a table suffix, the name every statement spells its table
/// with, and left **unquoted** to match the plugin.
///
/// `PGSQLGenericTableHandler` interpolates `m_Realm` into all nine of its
/// statements without quotes (191, 221, 250, 335, 424, 456, 501, 537, 552)
/// and `PGSQLGroupsData` does the same in the two `DeleteOld` statements
/// (461, 487), so PostgreSQL case-folds the name to lowercase. The two
/// catalog reads agree with that folding rather than fighting it:
/// `LoadFieldTypes` asks for `table_name = lower('{0}')` (105) and
/// `GetConstraints` for `t.relname = lower('{0}')` (162), so the whole plugin
/// addresses one lowercase relation whatever case the realm is written in.
/// The tables are created lowercase by name too
/// (`Resources/os_groups_Store.migrations`, version 1's
/// `CREATE TABLE os_groups_groups`, and the same for the other seven), so a
/// `[Groups] Realm` written in capitals reaches the tables a grid that
/// migrated under the default realm made. That migration is keyed on
/// `realm + "_Store"` (`PGSQLGroupsData.cs` 47) and matched against the
/// embedded resource names by a case-sensitive regex
/// (`Source/OpenSim.Data/Migration.cs` 112), so a capitals realm finds no
/// resource and `Update` returns having done nothing (190, 197) — it neither
/// creates the tables nor fails, and the statements still fold to the
/// lowercase names.
///
/// Quoting the name here would break that: `"OS_Groups_groups"` is a
/// different relation from `os_groups_groups`, so a configuration file that
/// works on a C# grid would fail on Ferroan with "relation does not exist",
/// which AGENTS.md section 1 forbids. The sibling PostgreSQL store already
/// emits its realm unquoted for the same reason
/// (`crate::agentprefs::store`'s `qtable`).
///
/// This is injection-safe only because `crate::sql_ident` has already
/// refused a realm that is not one `[A-Za-z_][A-Za-z0-9_]{0,63}` identifier
/// (`PgGroupsStore::new`), which is also exactly the set of characters an
/// unquoted PostgreSQL identifier may contain. A realm that is a reserved
/// word fails here as it fails on the pin.
fn table_name(realm: &str, spec: &Table) -> String {
    format!("{realm}{}", spec.suffix)
}

fn quote(name: &str) -> String {
    format!("\"{name}\"")
}

/// Every column cast to text: PostgreSQL's own rendering of a `uuid` is the
/// lowercase dashed `Guid.ToString()` the plugin's reader answers, of an
/// `integer` the `Int32.ToString()` digits, of a `varchar` or `text` the
/// string itself, and of the invites' `timestamp` the stored value's text
/// (the recorded Q33a rendering decision). A SQL NULL stays the empty
/// string, as `reader[col].ToString()` of a `DBNull` answers
/// (`PGSQLGenericTableHandler.cs` 315-320).
///
/// The text columns the engine does not bound by type carry the row bound
/// (Q577): each is wrapped in a `CASE WHEN` that answers NULL once the row's
/// own measured total passes `MAX_STORE_ROW_BYTES`, and the total rides along
/// as [`TEXT_BYTES`], the column [`PgGroupsStore::fetch_rows`] checks before
/// it decodes the row. The `uuid`, `integer` and `timestamp` renderings are
/// bounded by their types and are not measured; a kept row's values are the
/// ones the pin reads.
fn projection(spec: &Table) -> String {
    let total = measured_bytes(spec);
    let columns = spec
        .columns
        .iter()
        .map(|column| {
            if pg_column(spec, column) == PgColumn::Text {
                format!(
                    "CASE WHEN ({total}) <= {MAX_STORE_ROW_BYTES} THEN CAST({} AS TEXT) END AS {}",
                    quote(column),
                    quote(column)
                )
            } else {
                format!("CAST({} AS TEXT) AS {}", quote(column), quote(column))
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{columns}, ({total}) AS {TEXT_BYTES}")
}

/// The bytes of one row's text cells, as PostgreSQL measures them: the sum of
/// the octet lengths of every cell the projection answers from a text column.
/// The `::bigint` casts keep the sum out of `integer` overflow, and every
/// table has at least one text column, so the sum is never empty.
fn measured_bytes(spec: &Table) -> String {
    spec.columns
        .iter()
        .filter(|column| pg_column(spec, column) == PgColumn::Text)
        .map(|column| {
            format!(
                "coalesce(octet_length(CAST({} AS TEXT)), 0)::bigint",
                quote(column)
            )
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// `PGSQLManager.CreateParameterValue` (213-217) on an `integer` column:
/// `int.TryParse` of the text, and 0 when it does not parse — out-of-range
/// text included, where the SQLite store's integer read wraps. Trimming
/// matches `NumberStyles`' leading and trailing white; the parse then takes
/// the same set as .NET's: an optional sign and ASCII digits, and nothing
/// else (probed through the oracle at Pin10: `" 42 "` answers 42,
/// `"abc"`, `"1.5"`, `"12abc"`, `"3000000000"` and the Arabic-Indic
/// `"١٢٣"` all answer 0).
fn pg_int(text: &str) -> i32 {
    text.trim().parse::<i32>().unwrap_or(0)
}

/// `GroupsBatch.Get` (`IGroupsData.cs` 182-188): the ids deduplicated in
/// first-occurrence order. `Distinct()` runs over the `UUID.ToString()`
/// text, which is injective on `Uuid`, so the dedup is on the ids.
fn batch_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if seen.insert(*id) {
            out.push(*id);
        }
    }
    out
}

fn text(row: &PgRow, column: &str) -> Result<String, StoreError> {
    let value: Option<String> = row
        .try_get(column)
        .map_err(|error| StoreError::Row(error.to_string()))?;
    Ok(value.unwrap_or_default())
}

fn data_map(row: &PgRow, spec: &Table) -> Result<BTreeMap<String, String>, StoreError> {
    let mut map = BTreeMap::new();
    for column in spec.data_columns {
        map.insert((*column).to_string(), text(row, column)?);
    }
    Ok(map)
}

fn group_from_row(row: &PgRow) -> Result<GroupData, StoreError> {
    Ok(GroupData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        data: data_map(row, &GROUPS)?,
    })
}

fn membership_from_row(row: &PgRow) -> Result<MembershipData, StoreError> {
    Ok(MembershipData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        principal_id: text(row, "PrincipalID")?,
        data: data_map(row, &MEMBERSHIP)?,
    })
}

fn ban_from_row(row: &PgRow) -> Result<BanData, StoreError> {
    Ok(BanData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        principal_id: text(row, "PrincipalID")?,
        data: data_map(row, &BANS)?,
    })
}

fn role_from_row(row: &PgRow) -> Result<RoleData, StoreError> {
    Ok(RoleData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        role_id: omv_uuid(&text(row, "RoleID")?),
        data: data_map(row, &ROLES)?,
    })
}

fn role_membership_from_row(row: &PgRow) -> Result<RoleMembershipData, StoreError> {
    Ok(RoleMembershipData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        role_id: omv_uuid(&text(row, "RoleID")?),
        principal_id: text(row, "PrincipalID")?,
    })
}

fn principal_from_row(row: &PgRow) -> Result<PrincipalData, StoreError> {
    Ok(PrincipalData {
        principal_id: text(row, "PrincipalID")?,
        active_group_id: omv_uuid(&text(row, "ActiveGroupID")?),
    })
}

fn invitation_from_row(row: &PgRow) -> Result<InvitationData, StoreError> {
    Ok(InvitationData {
        invite_id: omv_uuid(&text(row, "InviteID")?),
        group_id: omv_uuid(&text(row, "GroupID")?),
        role_id: omv_uuid(&text(row, "RoleID")?),
        principal_id: text(row, "PrincipalID")?,
        data: data_map(row, &INVITES)?,
    })
}

fn notice_from_row(row: &PgRow) -> Result<NoticeData, StoreError> {
    Ok(NoticeData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        notice_id: omv_uuid(&text(row, "NoticeID")?),
        data: data_map(row, &NOTICES)?,
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    /// `PGSQLManager.CreateParameterValue` (213-217) on an `integer`
    /// column: `int.TryParse`, and 0 when the text does not parse. The
    /// probes through the pinned oracle at Pin10 answered as below on the
    /// same rows (`pg_write_conversions` compares both sides on them).
    #[test]
    fn pg_int_answers_the_try_parse_rule() {
        assert_eq!(pg_int("42"), 42);
        assert_eq!(pg_int(" 42 "), 42);
        assert_eq!(pg_int("\t42\n"), 42);
        assert_eq!(pg_int("+7"), 7);
        assert_eq!(pg_int("-7"), -7);
        assert_eq!(pg_int("2147483647"), 2147483647);
        assert_eq!(pg_int("-2147483648"), -2147483648);
        // Out of range, decimal point, trailing text, empty and non-ASCII
        // digits all fail the parse and answer 0, not the SQLite store's
        // integer-read wrap or numeric prefix.
        assert_eq!(pg_int("2147483648"), 0);
        assert_eq!(pg_int("3000000000"), 0);
        assert_eq!(pg_int("-3000000000"), 0);
        assert_eq!(pg_int("99999999999999"), 0);
        assert_eq!(pg_int("1.5"), 0);
        assert_eq!(pg_int("2.9"), 0);
        assert_eq!(pg_int("abc"), 0);
        assert_eq!(pg_int("12abc"), 0);
        assert_eq!(pg_int(""), 0);
        assert_eq!(pg_int("١٢٣"), 0);
        assert_eq!(pg_int("0x10"), 0);
        assert_eq!(pg_int("1_0"), 0);
    }

    /// The version 6 migration's column types, the map the plugin reads at
    /// runtime from `INFORMATION_SCHEMA`. `Powers` is the column the two
    /// stores disagree on: `bigint(20)` in the SQLite migration,
    /// `varchar(36)` from version 3 here, so text and never a saturated
    /// `Int64`. The invites' `TMStamp` is the one `timestamp`; the notices'
    /// `TMStamp` is an `integer` like every other integer column.
    #[test]
    fn pg_column_follows_the_version_6_migration() {
        let cases: [(&Table, &str, PgColumn); 14] = [
            (&GROUPS, "GroupID", PgColumn::Uuid),
            (&GROUPS, "Charter", PgColumn::Text),
            (&GROUPS, "InsigniaID", PgColumn::Uuid),
            (&GROUPS, "OwnerRoleID", PgColumn::Uuid),
            (&GROUPS, "MembershipFee", PgColumn::Integer),
            (&GROUPS, "ShowInList", PgColumn::Integer),
            (&MEMBERSHIP, "SelectedRoleID", PgColumn::Uuid),
            (&MEMBERSHIP, "AccessToken", PgColumn::Uuid),
            (&MEMBERSHIP, "PrincipalID", PgColumn::Text),
            (&ROLES, "Powers", PgColumn::Text),
            (&INVITES, "TMStamp", PgColumn::Stamp),
            (&NOTICES, "TMStamp", PgColumn::Integer),
            (&NOTICES, "AttachmentItemID", PgColumn::Uuid),
            (&BANS, "BanTime", PgColumn::Integer),
        ];
        for (spec, column, expected) in cases {
            assert_eq!(
                pg_column(spec, column),
                expected,
                "{:?}.{column}",
                spec.suffix
            );
        }
        // Every column of the eight tables has a type, and the principal's
        // active group is a uuid like every other id column.
        for spec in TABLES {
            for column in spec.columns {
                let _ = pg_column(&spec, column);
            }
        }
        assert_eq!(pg_column(&PRINCIPALS, "ActiveGroupID"), PgColumn::Uuid);
    }

    /// The primary keys the `UPDATE` runs `WHERE`, read by the plugin from
    /// the unique indexes (`GetConstraints` 137-172); the version 6
    /// migration gives each table exactly one.
    #[test]
    fn pk_columns_are_the_version_6_primary_keys() {
        let cases: [(&Table, &[&str]); 8] = [
            (&GROUPS, &["GroupID"]),
            (&MEMBERSHIP, &["GroupID", "PrincipalID"]),
            (&ROLES, &["GroupID", "RoleID"]),
            (&ROLEMEMBERSHIP, &["GroupID", "RoleID", "PrincipalID"]),
            (&INVITES, &["InviteID"]),
            (&NOTICES, &["NoticeID"]),
            (&PRINCIPALS, &["PrincipalID"]),
            (&BANS, &["GroupID", "PrincipalID"]),
        ];
        for (spec, expected) in cases {
            assert_eq!(pk_columns(spec), expected, "{}", spec.suffix);
        }
    }

    /// The table name goes into every statement unquoted, as the plugin
    /// spells it, so a mixed-case realm case-folds to the lowercase table
    /// `Resources/os_groups_Store.migrations` creates. Quoting it would ask
    /// PostgreSQL for a relation of the realm's own case that nothing made.
    #[test]
    fn table_name_is_unquoted_and_folds_to_the_migrated_table() {
        // The default realm is already lowercase, so this is the name every
        // existing statement carries.
        assert_eq!(table_name(DEFAULT_REALM, &GROUPS), "os_groups_groups");

        // A realm written in capitals is emitted as written and carries no
        // delimiter, which is the whole difference: PostgreSQL folds it.
        let mixed = table_name("OS_Groups", &GROUPS);
        assert_eq!(mixed, "OS_Groups_groups");
        assert!(!mixed.contains('"'), "the table name was quoted: {mixed}");
        assert_eq!(mixed.to_lowercase(), "os_groups_groups");

        // Every one of the eight tables folds to the name the migration's
        // `CREATE TABLE` hardcodes, so the realm's case cannot part the two
        // sides.
        for spec in &TABLES {
            let name = table_name("OS_Groups", spec);
            assert!(!name.contains('"'), "{} was quoted: {name}", spec.suffix);
            assert_eq!(
                name.to_lowercase(),
                format!("os_groups{}", spec.suffix),
                "{}",
                spec.suffix
            );
        }

        // The fold is only safe because the realm cannot carry a statement:
        // `PgGroupsStore::new` refuses anything `sql_ident` rejects, and an
        // identifier is exactly what an unquoted PostgreSQL name may be.
        assert!(crate::sql_ident("OS_Groups"));
        assert!(!crate::sql_ident("OS_Groups\"; drop table x; --"));
    }

    /// The handler's count test with the empty pair the row names: the
    /// empty pair is refused before the statement, a mismatched pair
    /// answers what the handler answers without one.
    #[test]
    fn pair_refuses_the_empty_pair_and_answers_the_count_test() {
        assert_eq!(pair(&[], 0), Pair::Empty);
        assert_eq!(pair(&["GroupID"], 1), Pair::Matched);
        assert_eq!(pair(&["GroupID", "RoleID"], 2), Pair::Matched);
        assert_eq!(pair(&["GroupID"], 0), Pair::Mismatch);
        assert_eq!(pair(&[], 1), Pair::Mismatch);
        assert_eq!(pair(&["GroupID", "RoleID"], 1), Pair::Mismatch);
    }

    /// `GroupsBatch.Get` (`IGroupsData.cs` 182-188): `Distinct()` runs over
    /// the `UUID.ToString()` text, which is injective on `Uuid`, so the
    /// dedup keeps first-occurrence order.
    #[test]
    fn batch_ids_deduplicate_in_first_occurrence_order() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        assert_eq!(batch_ids(&[a, b, a, a, b]), vec![a, b]);
        assert!(batch_ids(&[]).is_empty());
    }

    /// Every column casts to text, quoted, so the read renders what the
    /// plugin's declared-type conversion answers through `ToString()`. The
    /// row bound (Q577) wraps each unbounded text cell in a `CASE WHEN` that
    /// answers NULL once the row's measured total passes
    /// `MAX_STORE_ROW_BYTES`, and carries the total as `ferroan_text_bytes`.
    #[test]
    fn projection_casts_every_column_to_text() {
        let projection = projection(&GROUPS);
        assert!(projection.starts_with("CAST(\"GroupID\" AS TEXT) AS \"GroupID\""));
        assert!(projection.contains("CAST(\"OwnerRoleID\" AS TEXT) AS \"OwnerRoleID\", ("));
        assert!(projection.ends_with(&format!(") AS {TEXT_BYTES}")));
        for column in GROUPS.columns {
            let quoted = format!("\"{column}\"");
            assert_eq!(
                projection.matches(&format!(" AS {quoted}")).count(),
                1,
                "column {column} aliases exactly once"
            );
        }
        for column in GROUPS
            .columns
            .iter()
            .filter(|column| pg_column(&GROUPS, column) == PgColumn::Text)
        {
            let wrapped = format!("THEN CAST(\"{column}\" AS TEXT) END AS \"{column}\"");
            assert!(
                projection.contains(&wrapped),
                "text column {column} rides the row bound"
            );
            assert!(projection.contains(&format!(
                "coalesce(octet_length(CAST(\"{column}\" AS TEXT)), 0)::bigint"
            )));
        }
        assert!(!projection.contains("INTEGER"));
    }
}

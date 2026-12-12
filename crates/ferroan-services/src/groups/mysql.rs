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
//   Source/OpenSim.Data.MySQL/MySQLGroupsData.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLFramework.cs
//   Source/OpenSim.Data.MySQL/Resources/os_groups_Store.migrations
//   Source/OpenSim.Data/IGroupsData.cs
//   Source/OpenSim.Data/SqlLike.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IGroupsData` on MySQL: the port of `MySQLGroupsData` and its eight
//! `MySqlGroups*Handler` classes over `MySQLGenericTableHandler`, on
//! `os_groups_Store` version 5.
//!
//! The statements are the plugin's, one for one, and every value is bound.
//! Three places differ from the SQLite store of `store.rs`, and each follows
//! from a different reader:
//!
//! * The group search escapes `LIKE` with `!`, `SqlLike.Escape`
//!   (`SqlLike.cs` 41), not the `\` of SQLite and PostgreSQL, and it does not
//!   call `lower()`. `SearchListed` (`MySQLGroupsData.cs` 392-400) binds
//!   `"%" + SqlLike.PrefixPattern(text)` and says `ESCAPE '!'`; the
//!   case- and accent-insensitivity comes from the `Name` column's
//!   `utf8mb3_general_ci` collation, so `CAFÉ` answers `cafe` and `OFF`
//!   answers `off` where the SQLite store's ASCII-only `lower()` does not.
//! * The plugin's reader answers by the column's MySQL type, not by a SQL cast
//!   of the declared type. A `char(36)` column arrives as a `Guid`, which
//!   `DBGuid.FromDB` (`DBGuids.cs` 42-65) takes and `ToString()` writes as
//!   lowercase dashed text, so an uppercase stored id answers lowercase; a
//!   value that is not exactly 36 characters of dashed hex makes the
//!   plugin's read throw `System.FormatException` and lose the whole row set.
//!   An `int`, `int unsigned` and `bigint unsigned` column answer their own
//!   decimal, so `Powers` keeps `18446744073709551615` where the SQLite
//!   store's saturating `Int64` read answers `9223372036854775807`. This port
//!   reads every column through `CAST(col AS CHAR)`, which reproduces that
//!   rendering for `Text`, `Int32`, `UInt32` and `UInt64`, and branches only on
//!   `Kind::Char36`, because a `Guid` is not text. The fifth non-`Char36` kind
//!   is the invite's `TMStamp`, where the cast does not reproduce the plugin:
//!   it answers a current-culture `DateTime` and this store answers the stored
//!   `YYYY-MM-DD HH:MM:SS`. `docs/found/Q33b.md` records all three.
//! * `MySQLFramework.ExecuteNonQueryWithConnection` (`MySQLFramework.cs`
//!   89-114) catches every exception, logs it and answers 0, so a write the
//!   server refuses answers `false` instead of failing. This store reports
//!   the refusal as `StoreError::Db`, because a caller cannot otherwise tell
//!   a stored row from a rejected one; the cross-read asserts both answers.
//!
//! The store does not run the `os_groups_Store` migration; opening a pool
//! that requires the store checks the version instead (`expected.rs` expects
//! version 5 for MySQL). A `Data` key outside the table's `data_columns` is
//! refused with `StoreError::Column` before the statement. The plugin has no
//! such refusal: a key naming a declared column collides with the parameter
//! `Store` already added and throws `System.ArgumentException`
//! (`MySQLGenericTableHandler.cs` 326), and a key that is not a column at all
//! reaches MySQL as an unknown column, which `ExecuteNonQuery` swallows into
//! `false`.
//!
//! The reads carry the two bounds the SQLite and PostgreSQL stores carry
//! (Q577, `groups.store-rows` and `groups.store-row-bytes`): every read
//! streams one row at a time, counts the rows it keeps and the text bytes the
//! engine measures for it, and refuses past either with `StoreError::Limit`
//! reported through its limit id. A batch read carries both counts across the
//! chunks `GroupsBatch.Size` cuts it into, so a bound covers what the read
//! keeps and not only what one statement answers. The measured cells are the
//! `varchar` and `text` columns, the `char(36)`, `int`, `int unsigned`,
//! `bigint unsigned` and `timestamp` columns being bounded by their types;
//! each measured cell is projected under a `CASE WHEN` that answers NULL once
//! the row's own measured total passes the bound, so a refused row's cells
//! reach neither the driver nor a Rust `String`. The pin has no matching cap:
//! `MySQLGenericTableHandler.DoQueryWithConnection` (212-280 at Pin10) builds
//! a `List<T>` at 214, loops `while (reader.Read())` at 225 and
//! `result.Add(row)` at 275, keeping every row a `select` matches with every
//! cell decoded.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_db::{Backend, Pool};
use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::mysql::MySqlRow;
use uuid::Uuid;

#[cfg(test)]
use super::model::TABLES;
use super::model::{
    BANS, BATCH_SIZE, BanData, DEFAULT_REALM, GROUPS, GroupData, INVITES, InvitationData,
    MEMBERSHIP, MembershipData, NOTICES, NoticeData, OLD_ROWS_SECONDS, PRINCIPALS, PrincipalData,
    ROLEMEMBERSHIP, ROLES, RoleData, RoleMembershipData, Table, omv_uuid,
};
use super::store::{MAX_STORE_ROW_BYTES, MAX_STORE_ROWS, StoreError, TEXT_BYTES};

/// The `LIKE` escape character: `SqlLike.Escape` (`SqlLike.cs` 41). A query
/// using the patterns below must say `ESCAPE '!'`; it is not the backslash,
/// which MySQL in `NO_BACKSLASH_ESCAPES` mode and PostgreSQL treat
/// differently in literals.
pub const LIKE_ESCAPE: char = '!';

/// `SqlLike.PrefixPattern` (`SqlLike.cs` 48-60): the `%`, `_` and `!` of the
/// prefix take an `!` so they match only themselves, then a `%` is added. An
/// empty prefix matches every value. `RetrieveGroups` (`MySQLGroupsData.cs`
/// 82-88) binds `"%"` plus this, so the answer is the listed groups whose
/// name *contains* the text.
pub fn prefix_pattern(prefix: &str) -> String {
    let mut out = String::with_capacity(prefix.len().saturating_add(8));
    for ch in prefix.chars() {
        if ch == '%' || ch == '_' || ch == LIKE_ESCAPE {
            out.push(LIKE_ESCAPE);
        }
        out.push(ch);
    }
    out.push('%');
    out
}

/// The bound search pattern of `SearchListed` (`MySQLGroupsData.cs` 397):
/// `"%" + SqlLike.PrefixPattern(text)`. The text is a parameter, never part
/// of the statement.
pub fn search_pattern(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(8));
    out.push('%');
    out.push_str(&prefix_pattern(text));
    out
}

/// How the MySQL reader answers one column, from the `os_groups_Store`
/// version 5 migration (`Resources/os_groups_Store.migrations`) and the dump
/// `fixtures/db/mysql/schema.sql` carries. `MySqlConnector` maps each to a
/// CLR type, and `DoQueryWithConnection` renders `Data` through
/// `reader[col].ToString()` (`MySQLGenericTableHandler.cs` 267).
///
/// `cell` consults only `Kind::Char36`. The port reads every column through
/// `CAST(col AS CHAR)`, which reproduces the plugin's rendering for `Text`,
/// `Int32`, `UInt32` and `UInt64`. `Timestamp` is the exception: the plugin
/// answers a current-culture `DateTime` and this store answers the stored
/// `YYYY-MM-DD HH:MM:SS`. The variants record the migration's type and the
/// reason each one differs from the SQLite store's read rather than selecting a
/// decoder. The arms of [`kind`] are exhaustive over the eight tables' columns,
/// which is also what makes `cell` refuse a column those tables do not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `char(36)`: a `Guid`, written as lowercase dashed text.
    Char36,
    /// `varchar`, `text`: the stored text.
    Text,
    /// `int`: an `Int32`, so the column's own range bounds the value.
    Int32,
    /// `int unsigned`: a `UInt32`.
    UInt32,
    /// `bigint unsigned`: a `UInt64`, with no `Int64` saturation.
    UInt64,
    /// `timestamp`: a `DateTime`, written through the current culture.
    Timestamp,
}

/// The kind of one column of one table, or `None` for a column the eight
/// version 5 tables do not have. The arms follow the migration's
/// `CREATE TABLE` for each table, in its column order;
/// `every_column_of_every_table_has_the_kind_the_migration_declares` pins the
/// whole map against that migration.
fn kind(spec: &Table, column: &str) -> Option<Kind> {
    match spec.suffix {
        "_groups" => match column {
            "GroupID" | "InsigniaID" | "FounderID" | "OwnerRoleID" => Some(Kind::Char36),
            "MembershipFee" | "ShowInList" | "AllowPublish" | "MaturePublish" => Some(Kind::Int32),
            "Location" | "Name" | "Charter" | "OpenEnrollment" => Some(Kind::Text),
            _ => None,
        },
        "_membership" => match column {
            "GroupID" | "SelectedRoleID" | "AccessToken" => Some(Kind::Char36),
            "Contribution" | "ListInProfile" | "AcceptNotices" => Some(Kind::Int32),
            "PrincipalID" => Some(Kind::Text),
            _ => None,
        },
        "_roles" => match column {
            "GroupID" | "RoleID" => Some(Kind::Char36),
            "Powers" => Some(Kind::UInt64),
            "Name" | "Description" | "Title" => Some(Kind::Text),
            _ => None,
        },
        "_rolemembership" => match column {
            "GroupID" | "RoleID" => Some(Kind::Char36),
            "PrincipalID" => Some(Kind::Text),
            _ => None,
        },
        "_invites" => match column {
            "InviteID" | "GroupID" | "RoleID" => Some(Kind::Char36),
            "TMStamp" => Some(Kind::Timestamp),
            "PrincipalID" => Some(Kind::Text),
            _ => None,
        },
        "_notices" => match column {
            "GroupID" | "NoticeID" | "AttachmentItemID" => Some(Kind::Char36),
            "TMStamp" => Some(Kind::UInt32),
            "HasAttachment" | "AttachmentType" => Some(Kind::Int32),
            "FromName" | "Subject" | "Message" | "AttachmentName" | "AttachmentOwnerID" => {
                Some(Kind::Text)
            }
            _ => None,
        },
        "_principals" => match column {
            "ActiveGroupID" => Some(Kind::Char36),
            "PrincipalID" => Some(Kind::Text),
            _ => None,
        },
        "_bans" => match column {
            "GroupID" => Some(Kind::Char36),
            "BanTime" => Some(Kind::Int32),
            "PrincipalID" => Some(Kind::Text),
            _ => None,
        },
        _ => None,
    }
}

/// A `char(36)` value rendered the way the plugin renders it: MySqlConnector
/// parses it as a `Guid` and `ToString()` writes the lowercase dashed form,
/// so `AAAAAAAA-BBBB-4CCC-8DDD-EEEEFFFF0011` answers
/// `aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0011`. A `char(36)` column never holds
/// padding, because MySQL strips trailing spaces from a `CHAR` on retrieval.
///
/// A value that is not exactly 36 characters of dashed hex is not a `Guid`:
/// the plugin's reader throws `System.FormatException` and the whole read
/// fails. This store answers the stored text instead, which
/// `docs/found/Q33b.md` records as a decision, as it records the SQLite
/// store's answer for the invite's `timestamp` column.
fn char36(text: &str) -> String {
    if dashed_hex(text) {
        return text.to_ascii_lowercase();
    }
    text.to_string()
}

/// Whether `text` is 36 characters of lowercase, uppercase or mixed-case hex
/// in the dashed `8-4-4-4-12` form. `Uuid::parse_str` also accepts the
/// `urn:uuid:` prefix and brace forms, which a `char(36)` column cannot hold
/// and MySqlConnector's reader rejects, so the shape is checked here.
fn dashed_hex(text: &str) -> bool {
    const DASHES: [usize; 4] = [8, 13, 18, 23];
    if text.len() != 36 || !text.is_ascii() {
        return false;
    }
    text.bytes().enumerate().all(|(index, byte)| {
        if DASHES.contains(&index) {
            byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

/// The groups store on MySQL: the eight `os_groups_*` tables under one
/// realm, the port of `MySQLGroupsData` (`MySQLGroupsData.cs` 35-373).
pub struct MysqlGroupsStore {
    pool: Pool,
    realm: String,
}

impl MysqlGroupsStore {
    /// Open realm `os_groups`, the `[Groups] Realm` default. This does not
    /// migrate the database.
    pub fn open(pool: Pool) -> Result<Self, StoreError> {
        Self::new(pool, DEFAULT_REALM)
    }

    /// `[Groups] Realm` from the configuration. Anything that is not one
    /// identifier is refused, because the name is interpolated. A pool that
    /// is not MySQL is refused: the SQLite and PostgreSQL stores are their
    /// own rows (P1.10a, P1.10c).
    pub fn new(pool: Pool, realm: &str) -> Result<Self, StoreError> {
        crate::sql_ident(realm)
            .then_some(())
            .ok_or(StoreError::Realm)?;
        if pool.backend() != Backend::Mysql {
            return Err(StoreError::Backend("mysql"));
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

    /// The realm plus a table suffix: `os_groups_groups` by default.
    fn table(&self, spec: &Table) -> String {
        format!("{}{}", self.realm, spec.suffix)
    }

    // ---------------------------------------------------------------- groups

    /// `StoreGroup`: `REPLACE` of `GroupID` and the `Data` keys
    /// (`MySQLGenericTableHandler.Store`, 292-339).
    pub async fn store_group(&self, data: &GroupData) -> Result<bool, StoreError> {
        let declared = [("GroupID", data.group_id.to_string())];
        self.replace(&GROUPS, &declared, &data.data).await
    }

    /// `RetrieveGroup(UUID)`: the row for this id, or none
    /// (`MySQLGroupsData.cs` 64-71). The id is bound as its lowercase text,
    /// as `UUID.ToString()` writes it.
    pub async fn retrieve_group(&self, group_id: Uuid) -> Result<Option<GroupData>, StoreError> {
        let id = group_id.to_string();
        let rows = self.get(&GROUPS, &["GroupID"], &[id.as_str()]).await?;
        first(rows, group_from_row)
    }

    /// `RetrieveGroup(string name)`: the row whose `Name` is this text, or
    /// none (73-80). `Name` is `varchar(255)` in `utf8mb3`, so the
    /// `utf8mb3_general_ci` collation compares it case- and
    /// accent-insensitively: `mixedcase name` answers the row stored as
    /// `MixedCase Name`, and `cafe` the row stored as `CAFÉ`. The SQLite
    /// store compares as BINARY and answers neither.
    pub async fn retrieve_group_by_name(
        &self,
        name: &str,
    ) -> Result<Option<GroupData>, StoreError> {
        let rows = self.get(&GROUPS, &["Name"], &[name]).await?;
        first(rows, group_from_row)
    }

    /// `RetrieveGroups(pattern)` (82-88). An empty pattern answers every
    /// listed group through `Get("ShowInList=1")`. Any other text goes to
    /// `SearchListed` (392-400), which binds `"%" + SqlLike.PrefixPattern`
    /// and escapes `LIKE` with `!`.
    pub async fn retrieve_groups(&self, pattern: &str) -> Result<Vec<GroupData>, StoreError> {
        if pattern.is_empty() {
            return self
                .fetch_rows(&GROUPS, "`ShowInList` = 1", &[], group_from_row)
                .await;
        }
        let like = search_pattern(pattern);
        self.fetch_rows(
            &GROUPS,
            &format!("`ShowInList` = 1 AND `Name` LIKE ? ESCAPE '{LIKE_ESCAPE}'"),
            &[like.as_str()],
            group_from_row,
        )
        .await
    }

    /// `DeleteGroup`: whether the statement removed the row (90-93).
    pub async fn delete_group(&self, group_id: Uuid) -> Result<bool, StoreError> {
        let id = group_id.to_string();
        self.delete(&GROUPS, &["GroupID"], &[id.as_str()]).await
    }

    /// `GroupsCount`: how many rows have an empty `Location` (95-98). The
    /// plugin's statement says `Location=""`; under the pin's default
    /// `sql_mode` that is a string literal, as `Location = ''` is, and both
    /// answer the same rows. The plugin casts the count to an `int`, which
    /// wraps past 2^31-1 rows; the count here is an `i64`.
    pub async fn groups_count(&self) -> Result<i64, StoreError> {
        self.count(&GROUPS, "`Location` = ''", &[]).await
    }

    // ----------------------------------------------------------- membership

    /// `RetrieveMember`: the row for this group and principal, or none
    /// (108-116).
    pub async fn retrieve_member(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<MembershipData>, StoreError> {
        let group = group_id.to_string();
        let rows = self
            .get(
                &MEMBERSHIP,
                &["GroupID", "PrincipalID"],
                &[group.as_str(), principal_id],
            )
            .await?;
        first(rows, membership_from_row)
    }

    /// `RetrieveMembers`: every member row of this group (103-106).
    pub async fn retrieve_members(
        &self,
        group_id: Uuid,
    ) -> Result<Vec<MembershipData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(
            &MEMBERSHIP,
            "`GroupID` = ?",
            &[group.as_str()],
            membership_from_row,
        )
        .await
    }

    /// `RetrieveMemberships`: every group this principal belongs to
    /// (118-121).
    pub async fn retrieve_memberships(
        &self,
        principal_id: &str,
    ) -> Result<Vec<MembershipData>, StoreError> {
        self.fetch_rows(
            &MEMBERSHIP,
            "`PrincipalID` = ?",
            &[principal_id],
            membership_from_row,
        )
        .await
    }

    /// `StoreMember` (123-126).
    pub async fn store_member(&self, data: &MembershipData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        self.replace(&MEMBERSHIP, &declared, &data.data).await
    }

    /// `DeleteMember` (128-132).
    pub async fn delete_member(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<bool, StoreError> {
        let group = group_id.to_string();
        self.delete(
            &MEMBERSHIP,
            &["GroupID", "PrincipalID"],
            &[group.as_str(), principal_id],
        )
        .await
    }

    /// `MemberCount` (134-137).
    pub async fn member_count(&self, group_id: Uuid) -> Result<i64, StoreError> {
        let group = group_id.to_string();
        self.count(&MEMBERSHIP, "`GroupID` = ?", &[group.as_str()])
            .await
    }

    // ----------------------------------------------------------------- roles

    /// `StoreRole` (141-144).
    pub async fn store_role(&self, data: &RoleData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("RoleID", data.role_id.to_string()),
        ];
        self.replace(&ROLES, &declared, &data.data).await
    }

    /// `RetrieveRole` (146-155).
    pub async fn retrieve_role(
        &self,
        group_id: Uuid,
        role_id: Uuid,
    ) -> Result<Option<RoleData>, StoreError> {
        let group = group_id.to_string();
        let role = role_id.to_string();
        let rows = self
            .get(
                &ROLES,
                &["GroupID", "RoleID"],
                &[group.as_str(), role.as_str()],
            )
            .await?;
        first(rows, role_from_row)
    }

    /// `RetrieveRoles`: every role of this group (157-161).
    pub async fn retrieve_roles(&self, group_id: Uuid) -> Result<Vec<RoleData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(&ROLES, "`GroupID` = ?", &[group.as_str()], role_from_row)
            .await
    }

    /// `DeleteRole` (163-167).
    pub async fn delete_role(&self, group_id: Uuid, role_id: Uuid) -> Result<bool, StoreError> {
        let group = group_id.to_string();
        let role = role_id.to_string();
        self.delete(
            &ROLES,
            &["GroupID", "RoleID"],
            &[group.as_str(), role.as_str()],
        )
        .await
    }

    /// `RoleCount` (169-172).
    pub async fn role_count(&self, group_id: Uuid) -> Result<i64, StoreError> {
        let group = group_id.to_string();
        self.count(&ROLES, "`GroupID` = ?", &[group.as_str()]).await
    }

    // -------------------------------------------------------- rolemembership

    /// `RetrieveRolesMembers`: every role membership of this group
    /// (178-183).
    pub async fn retrieve_roles_members(
        &self,
        group_id: Uuid,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(
            &ROLEMEMBERSHIP,
            "`GroupID` = ?",
            &[group.as_str()],
            role_membership_from_row,
        )
        .await
    }

    /// `RetrieveRoleMembers`: the members of this role (185-191).
    pub async fn retrieve_role_members(
        &self,
        group_id: Uuid,
        role_id: Uuid,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        let group = group_id.to_string();
        let role = role_id.to_string();
        self.fetch_rows(
            &ROLEMEMBERSHIP,
            "`GroupID` = ? AND `RoleID` = ?",
            &[group.as_str(), role.as_str()],
            role_membership_from_row,
        )
        .await
    }

    /// `RetrieveMemberRoles`: every role this principal holds in this group
    /// (193-199).
    pub async fn retrieve_member_roles(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(
            &ROLEMEMBERSHIP,
            "`GroupID` = ? AND `PrincipalID` = ?",
            &[group.as_str(), principal_id],
            role_membership_from_row,
        )
        .await
    }

    /// `RetrieveRoleMember`: this principal in this role, or none
    /// (201-210).
    pub async fn retrieve_role_member(
        &self,
        group_id: Uuid,
        role_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<RoleMembershipData>, StoreError> {
        let group = group_id.to_string();
        let role = role_id.to_string();
        let rows = self
            .get(
                &ROLEMEMBERSHIP,
                &["GroupID", "RoleID", "PrincipalID"],
                &[group.as_str(), role.as_str(), principal_id],
            )
            .await?;
        first(rows, role_membership_from_row)
    }

    /// `RoleMemberCount` (212-216).
    pub async fn role_member_count(
        &self,
        group_id: Uuid,
        role_id: Uuid,
    ) -> Result<i64, StoreError> {
        let group = group_id.to_string();
        let role = role_id.to_string();
        self.count(
            &ROLEMEMBERSHIP,
            "`GroupID` = ? AND `RoleID` = ?",
            &[group.as_str(), role.as_str()],
        )
        .await
    }

    /// `StoreRoleMember` (218-221): the three declared columns, with no
    /// `Data`.
    pub async fn store_role_member(&self, data: &RoleMembershipData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("RoleID", data.role_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        let empty = BTreeMap::new();
        self.replace(&ROLEMEMBERSHIP, &declared, &empty).await
    }

    /// `DeleteRoleMember` (223-227).
    pub async fn delete_role_member(&self, data: &RoleMembershipData) -> Result<bool, StoreError> {
        let group = data.group_id.to_string();
        let role = data.role_id.to_string();
        self.delete(
            &ROLEMEMBERSHIP,
            &["GroupID", "RoleID", "PrincipalID"],
            &[group.as_str(), role.as_str(), data.principal_id.as_str()],
        )
        .await
    }

    /// `DeleteMemberAllRoles` (229-233).
    pub async fn delete_member_all_roles(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<bool, StoreError> {
        let group = group_id.to_string();
        self.delete(
            &ROLEMEMBERSHIP,
            &["GroupID", "PrincipalID"],
            &[group.as_str(), principal_id],
        )
        .await
    }

    // ------------------------------------------------------------- principals

    /// `StorePrincipal` (238-241): the two declared columns, with no `Data`.
    pub async fn store_principal(&self, data: &PrincipalData) -> Result<bool, StoreError> {
        let declared = [
            ("PrincipalID", data.principal_id.clone()),
            ("ActiveGroupID", data.active_group_id.to_string()),
        ];
        let empty = BTreeMap::new();
        self.replace(&PRINCIPALS, &declared, &empty).await
    }

    /// `RetrievePrincipal`: this principal's active group, or none
    /// (243-250).
    pub async fn retrieve_principal(
        &self,
        principal_id: &str,
    ) -> Result<Option<PrincipalData>, StoreError> {
        let rows = self
            .get(&PRINCIPALS, &["PrincipalID"], &[principal_id])
            .await?;
        first(rows, principal_from_row)
    }

    /// `DeletePrincipal` (252-255).
    pub async fn delete_principal(&self, principal_id: &str) -> Result<bool, StoreError> {
        self.delete(&PRINCIPALS, &["PrincipalID"], &[principal_id])
            .await
    }

    // ---------------------------------------------------------------- invites

    /// `StoreInvitation` (260-263). `Data` without `TMStamp` leaves the
    /// column's `CURRENT_TIMESTAMP` default in place (migration version 3).
    pub async fn store_invitation(&self, data: &InvitationData) -> Result<bool, StoreError> {
        let declared = [
            ("InviteID", data.invite_id.to_string()),
            ("GroupID", data.group_id.to_string()),
            ("RoleID", data.role_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        self.replace(&INVITES, &declared, &data.data).await
    }

    /// `RetrieveInvitation(inviteID)` (265-273). The plugin's reader answers
    /// the invite's `TMStamp`, the one `timestamp`-declared column, as a
    /// `DateTime` and renders it through the current culture, so the stored
    /// `2020-01-01 00:00:00` answers `01/01/2020 00:00:00` on the invariant
    /// culture. This store answers the stored `YYYY-MM-DD HH:MM:SS`, and the
    /// cross-read compares the two instants, as it does for the SQLite
    /// store (`docs/found/Q33a.md`).
    pub async fn retrieve_invitation(
        &self,
        invite_id: Uuid,
    ) -> Result<Option<InvitationData>, StoreError> {
        let invite = invite_id.to_string();
        let rows = self
            .get(&INVITES, &["InviteID"], &[invite.as_str()])
            .await?;
        first(rows, invitation_from_row)
    }

    /// `RetrieveInvitation(groupID, principalID)` (275-284). The table's
    /// `UNIQUE (GroupID, PrincipalID)` keeps this to at most one row.
    pub async fn retrieve_invitation_of(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<InvitationData>, StoreError> {
        let group = group_id.to_string();
        let rows = self
            .get(
                &INVITES,
                &["GroupID", "PrincipalID"],
                &[group.as_str(), principal_id],
            )
            .await?;
        first(rows, invitation_from_row)
    }

    /// `DeleteInvite` (286-289).
    pub async fn delete_invite(&self, invite_id: Uuid) -> Result<bool, StoreError> {
        let invite = invite_id.to_string();
        self.delete(&INVITES, &["InviteID"], &[invite.as_str()])
            .await
    }

    /// `DeleteOldInvites` (291-294, `MySqlGroupsInvitesHandler.DeleteOld`
    /// 461-472): removes the rows whose `TMStamp` is older than two weeks,
    /// in the server's own clock and time zone, through the same statement.
    /// The plugin computes `uint now` there and never reads it.
    pub async fn delete_old_invites(&self) -> Result<(), StoreError> {
        let sql = format!(
            "DELETE FROM `{}` WHERE `TMStamp` < NOW() - INTERVAL 2 WEEK",
            self.table(&INVITES)
        );
        self.execute(&sql, &[]).await?;
        Ok(())
    }

    // ---------------------------------------------------------------- notices

    /// `StoreNotice` (300-303).
    pub async fn store_notice(&self, data: &NoticeData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("NoticeID", data.notice_id.to_string()),
        ];
        self.replace(&NOTICES, &declared, &data.data).await
    }

    /// `RetrieveNotice(noticeID)` (305-313).
    pub async fn retrieve_notice(&self, notice_id: Uuid) -> Result<Option<NoticeData>, StoreError> {
        let notice = notice_id.to_string();
        let rows = self
            .get(&NOTICES, &["NoticeID"], &[notice.as_str()])
            .await?;
        first(rows, notice_from_row)
    }

    /// `RetrieveNotices`: every notice of this group (315-320).
    pub async fn retrieve_notices(&self, group_id: Uuid) -> Result<Vec<NoticeData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(
            &NOTICES,
            "`GroupID` = ?",
            &[group.as_str()],
            notice_from_row,
        )
        .await
    }

    /// `DeleteNotice` (322-325).
    pub async fn delete_notice(&self, notice_id: Uuid) -> Result<bool, StoreError> {
        let notice = notice_id.to_string();
        self.delete(&NOTICES, &["NoticeID"], &[notice.as_str()])
            .await
    }

    /// `DeleteOldNotices` (327-330, `MySqlGroupsNoticesHandler.DeleteOld`
    /// 488-500): removes the rows whose `TMStamp` Unix time is older than
    /// now minus 14 days. The plugin binds `now - 14 * 24 * 60 * 60`, where
    /// `now` is `(uint)Util.UnixTimeSinceEpoch()` and `Util` casts whole
    /// seconds to an `int`, which wraps in 2038; the subtraction is `long`
    /// arithmetic. This binds the same subtraction as an `i64` and refuses a
    /// clock before the epoch with `StoreError::Row` instead of wrapping, as
    /// the SQLite store does.
    pub async fn delete_old_notices(&self) -> Result<(), StoreError> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| {
            StoreError::Row("the system clock is before the Unix epoch".to_string())
        })?;
        let cutoff = now.as_secs() as i64 - OLD_ROWS_SECONDS;
        let sql = format!("DELETE FROM `{}` WHERE `TMStamp` < ?", self.table(&NOTICES));
        let pool = self.mysql()?;
        sqlx::query(&sql).bind(cutoff).execute(pool).await?;
        Ok(())
    }

    // ----------------------------------------------------------- combinations

    /// `RetrievePrincipalGroupMembership`: the MySQL plugin answers null —
    /// its body is an unimplemented stub at `MySQLGroupsData.cs` 335-339, and
    /// the service does not use it. `docs/found/Q33b.md` keeps the pin's own
    /// wording for that body.
    pub async fn retrieve_principal_group_membership(
        &self,
        _principal_id: &str,
        _group_id: Uuid,
    ) -> Result<Option<MembershipData>, StoreError> {
        Ok(None)
    }

    /// `RetrievePrincipalGroupMemberships`: likewise null (340-344).
    pub async fn retrieve_principal_group_memberships(
        &self,
        _principal_id: &str,
    ) -> Result<Option<Vec<MembershipData>>, StoreError> {
        Ok(None)
    }

    // ------------------------------------------------------------------- bans

    /// `RetrieveBans`: the avatars banned from the group (347).
    pub async fn retrieve_bans(&self, group_id: Uuid) -> Result<Vec<BanData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(&BANS, "`GroupID` = ?", &[group.as_str()], ban_from_row)
            .await
    }

    /// `RetrieveBan`: this avatar's ban, or none (349-353).
    pub async fn retrieve_ban(
        &self,
        group_id: Uuid,
        principal_id: &str,
    ) -> Result<Option<BanData>, StoreError> {
        let group = group_id.to_string();
        let rows = self
            .get(
                &BANS,
                &["GroupID", "PrincipalID"],
                &[group.as_str(), principal_id],
            )
            .await?;
        first(rows, ban_from_row)
    }

    /// `StoreBan` (355). `Data["BanTime"]` is when, in Unix seconds.
    pub async fn store_ban(&self, data: &BanData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        self.replace(&BANS, &declared, &data.data).await
    }

    /// `DeleteBan` (357-358).
    pub async fn delete_ban(&self, group_id: Uuid, principal_id: &str) -> Result<bool, StoreError> {
        let group = group_id.to_string();
        self.delete(
            &BANS,
            &["GroupID", "PrincipalID"],
            &[group.as_str(), principal_id],
        )
        .await
    }

    // --------------------------------------------------------- batch lookups

    /// `RetrieveGroupsByID` (362-363): the groups with these ids that exist,
    /// in any order. `GroupsBatch.Get` deduplicates the ids and chunks them
    /// at `BATCH_SIZE` keys per statement, and `Get(field, keys[])` answers
    /// an empty array for no keys, so an empty input answers nothing without
    /// a statement.
    pub async fn retrieve_groups_by_id(
        &self,
        group_ids: &[Uuid],
    ) -> Result<Vec<GroupData>, StoreError> {
        let ids = batch_ids(group_ids);
        let mut found = Vec::new();
        let mut bytes = 0u64;
        for chunk in ids.chunks(BATCH_SIZE) {
            // The batch is one logical read, so both bounds cover what it keeps
            // across its chunks, not only what one statement answers (Q577,
            // `groups.store-rows` and `groups.store-row-bytes`): the kept-row
            // count and the text total go into the chunk's read and come back
            // out of it, and the chunk's read refuses the row that would pass
            // either across the two, so no chunk buffers past the counts the
            // batch has kept.
            let (rows, carried) = self
                .get_in(&GROUPS, "GroupID", chunk, found.len(), bytes)
                .await?;
            bytes = carried;
            for row in &rows {
                found.push(group_from_row(row)?);
            }
        }
        Ok(found)
    }

    /// `RetrieveRolesOfGroups` (365-366): every role of these groups, with
    /// the same batching.
    pub async fn retrieve_roles_of_groups(
        &self,
        group_ids: &[Uuid],
    ) -> Result<Vec<RoleData>, StoreError> {
        let ids = batch_ids(group_ids);
        let mut found = Vec::new();
        let mut bytes = 0u64;
        for chunk in ids.chunks(BATCH_SIZE) {
            // As `retrieve_groups_by_id`: both bounds cover the batch's kept
            // rows and text across its chunks, carried into every chunk's read
            // (Q577, `groups.store-rows` and `groups.store-row-bytes`).
            let (rows, carried) = self
                .get_in(&ROLES, "GroupID", chunk, found.len(), bytes)
                .await?;
            bytes = carried;
            for row in &rows {
                found.push(role_from_row(row)?);
            }
        }
        Ok(found)
    }

    /// `RetrievePrincipalRoles` (368-369): every role this principal holds,
    /// in every group, from one `rolemembership` lookup rather than through
    /// the memberships the interface default walks.
    pub async fn retrieve_principal_roles(
        &self,
        principal_id: &str,
    ) -> Result<Vec<RoleMembershipData>, StoreError> {
        self.fetch_rows(
            &ROLEMEMBERSHIP,
            "`PrincipalID` = ?",
            &[principal_id],
            role_membership_from_row,
        )
        .await
    }

    // -------------------------------------------------------------- internals

    fn mysql(&self) -> Result<&sqlx::MySqlPool, StoreError> {
        self.pool.mysql().ok_or(StoreError::Backend("mysql"))
    }

    /// `SELECT` with every column cast to the text its MySQL type answers,
    /// `WHERE` and the binds, for one row shape.
    async fn fetch_rows<T>(
        &self,
        spec: &Table,
        where_sql: &str,
        binds: &[&str],
        map: impl Fn(&MySqlRow) -> Result<T, StoreError>,
    ) -> Result<Vec<T>, StoreError> {
        let sql = format!(
            "SELECT {} FROM `{}` WHERE {}",
            projection(spec),
            self.table(spec),
            where_sql
        );
        let rows = self.read_bounded(&sql, binds).await?;
        rows.iter().map(map).collect()
    }

    /// `Get(fields, keys)` (`MySQLGenericTableHandler.cs` 159-185): the rows
    /// whose every named column equals its bound key. The plugin answers an
    /// empty array when there are no fields or the counts differ, which no
    /// `IGroupsData` method can ask for; the guard is here so the port keeps
    /// it, and `the_field_and_key_count_guard_matches_the_plugin` pins it.
    async fn get(
        &self,
        spec: &Table,
        fields: &[&str],
        keys: &[&str],
    ) -> Result<Vec<MySqlRow>, StoreError> {
        if !counts_agree(fields, keys) {
            return Ok(Vec::new());
        }
        let terms = equality_terms(fields);
        let sql = format!(
            "SELECT {} FROM `{}` WHERE {}",
            projection(spec),
            self.table(spec),
            terms
        );
        self.read_bounded(&sql, keys).await
    }

    /// `Get(field, keys)` (`MySQLGenericTableHandler.cs` 127-152): the rows
    /// whose column is any of these keys, one statement per chunk. The plugin
    /// answers an empty array for no keys without touching the database, and
    /// `in_marks` keeps that: an empty mark list would build `IN ()`, which
    /// MySQL refuses. The kept row count and the text byte total of the read so
    /// far go in, so a batch read's chunks share one row bound and one byte
    /// bound and the read refuses inside the chunk the row that would pass
    /// either across both.
    async fn get_in(
        &self,
        spec: &Table,
        field: &str,
        keys: &[String],
        kept: usize,
        total: u64,
    ) -> Result<(Vec<MySqlRow>, u64), StoreError> {
        let Some(marks) = in_marks(keys) else {
            return Ok((Vec::new(), total));
        };
        let sql = format!(
            "SELECT {} FROM `{}` WHERE `{field}` IN ({marks})",
            projection(spec),
            self.table(spec)
        );
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        self.read_bounded_from(&sql, &refs, kept, total).await
    }

    /// `Store`: `REPLACE` of the declared fields and the `Data` keys that
    /// are present (`MySQLGenericTableHandler.cs` 292-339). A `Data` key
    /// outside `data_columns` is refused here with `StoreError::Column`; the
    /// plugin has no refusal and either throws a parameter collision or
    /// answers `false` (`docs/found/Q33b.md`).
    async fn replace(
        &self,
        spec: &Table,
        declared: &[(&str, String)],
        data: &BTreeMap<String, String>,
    ) -> Result<bool, StoreError> {
        for key in data.keys() {
            if !spec.data_columns.contains(&key.as_str()) {
                return Err(StoreError::Column(key.clone()));
            }
        }
        let mut columns: Vec<&str> = Vec::with_capacity(declared.len() + data.len());
        let mut values: Vec<String> = Vec::with_capacity(declared.len() + data.len());
        for (name, value) in declared {
            columns.push(name);
            values.push(value.clone());
        }
        for (name, value) in data {
            columns.push(name.as_str());
            values.push(value.clone());
        }
        let cols: Vec<String> = columns.iter().map(|name| format!("`{name}`")).collect();
        let marks = vec!["?"; columns.len()].join(",");
        let sql = format!(
            "REPLACE INTO `{}` ({}) VALUES ({marks})",
            self.table(spec),
            cols.join(",")
        );
        let pool = self.mysql()?;
        let mut query = sqlx::query(&sql);
        for value in &values {
            query = query.bind(value.as_str());
        }
        let done = query.execute(pool).await?;
        Ok(done.rows_affected() > 0)
    }

    /// `Delete(fields, keys)` (`MySQLGenericTableHandler.cs` 346-374):
    /// whether the statement removed a row. The plugin answers `false` when
    /// there are no fields or the counts differ, and when the server refuses
    /// the statement.
    async fn delete(
        &self,
        spec: &Table,
        fields: &[&str],
        keys: &[&str],
    ) -> Result<bool, StoreError> {
        if !counts_agree(fields, keys) {
            return Ok(false);
        }
        let terms = equality_terms(fields);
        let sql = format!("DELETE FROM `{}` WHERE {}", self.table(spec), terms);
        let pool = self.mysql()?;
        let mut query = sqlx::query(&sql);
        for key in keys {
            query = query.bind(*key);
        }
        let done = query.execute(pool).await?;
        Ok(done.rows_affected() > 0)
    }

    /// `GetCount` (`MySQLGenericTableHandler.cs` 381-422): how many rows
    /// match.
    async fn count(
        &self,
        spec: &Table,
        where_sql: &str,
        binds: &[&str],
    ) -> Result<i64, StoreError> {
        let sql = format!(
            "SELECT count(*) FROM `{}` WHERE {}",
            self.table(spec),
            where_sql
        );
        let rows = self.query_single(&sql, binds).await?;
        let row = rows
            .first()
            .ok_or_else(|| StoreError::Row("count(*) answered no row".to_string()))?;
        row.try_get::<i64, _>(0)
            .map_err(|error| StoreError::Row(error.to_string()))
    }

    /// One projection statement, read one row at a time under both store
    /// bounds (Q577): a row count past `MAX_STORE_ROWS` and a row's own, or
    /// the read's running total of, text bytes past `MAX_STORE_ROW_BYTES`
    /// refuse with `StoreError::Limit`, each reporting through its limit id
    /// (`groups.store-rows`, `groups.store-row-bytes`). The statement comes
    /// from [`projection`], which answers NULL for every measured cell of a
    /// row past the byte bound, so a refused row's cells are never copied,
    /// and the check runs before the row is decoded. The pin has no matching
    /// bound: `MySQLGenericTableHandler.DoQueryWithConnection` (212-280) keeps
    /// every row a `select` matches with every cell decoded, and a corrupt,
    /// foreign or restored `os_groups_Store` database decides how much one
    /// read materialises. The `count(*)` statement of [`Self::count`], whose
    /// four callers are `groups_count`, `member_count`, `role_count` and
    /// `role_member_count`, answers one row and goes through
    /// [`Self::query_single`].
    async fn read_bounded(&self, sql: &str, binds: &[&str]) -> Result<Vec<MySqlRow>, StoreError> {
        let (rows, _) = self.read_bounded_from(sql, binds, 0, 0).await?;
        Ok(rows)
    }

    /// [`Self::read_bounded`] carrying one read's kept-row count and text-byte
    /// total in and out. A batch read is one logical read cut into chunks, so
    /// the row bound covers every chunk it keeps and not only the rows of one
    /// statement (Q577, `groups.store-rows`) and the byte bound covers every
    /// chunk's text (Q577, `groups.store-row-bytes`): the caller threads the
    /// counts it has kept, and the read refuses the row that would pass either
    /// across both, ahead of reading that row's bytes — the order a single read
    /// answers them in, which is what `docs/LIMITS.md`'s `groups.store-rows`
    /// documents.
    async fn read_bounded_from(
        &self,
        sql: &str,
        binds: &[&str],
        kept: usize,
        mut total: u64,
    ) -> Result<(Vec<MySqlRow>, u64), StoreError> {
        let pool = self.mysql()?;
        let mut query = sqlx::query(sql);
        for value in binds {
            query = query.bind(*value);
        }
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
            // The row's own text, measured by MySQL. The projection has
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

    /// One statement that answers a single `count(*)` row: MySQL answers one
    /// row whatever the table holds, so the read bounds do not apply and the
    /// row is read as it is. The count statements never carry a projection, so
    /// they cannot go through [`Self::read_bounded`].
    async fn query_single(&self, sql: &str, binds: &[&str]) -> Result<Vec<MySqlRow>, StoreError> {
        let pool = self.mysql()?;
        let mut query = sqlx::query(sql);
        for value in binds {
            query = query.bind(*value);
        }
        Ok(query.fetch_all(pool).await?)
    }

    async fn execute(&self, sql: &str, binds: &[&str]) -> Result<u64, StoreError> {
        let pool = self.mysql()?;
        let mut query = sqlx::query(sql);
        for value in binds {
            query = query.bind(*value);
        }
        Ok(query.execute(pool).await?.rows_affected())
    }

    /// Delete every row of all eight tables. Tests use this so a shared
    /// database starts empty.
    #[cfg(test)]
    pub(crate) async fn wipe(&self) -> Result<(), StoreError> {
        for spec in TABLES {
            let sql = format!("DELETE FROM `{}`", self.table(&spec));
            self.execute(&sql, &[]).await?;
        }
        Ok(())
    }
}

/// Whether a `Get(fields, keys)` or `Delete(fields, keys)` pair may run: the
/// plugin answers an empty array, or `false` for a delete, when there are no
/// fields or the field and key counts differ
/// (`MySQLGenericTableHandler.cs` 162 and 353). No `IGroupsData` method can
/// ask for such a pair — of the 22 `Get` call sites in `MySQLGroupsData.cs`,
/// one (85) is the `Get(string where)` overload of handler 282 and takes a raw
/// WHERE clause, and the other 21 pass one key per field — so this is the port
/// keeping the plugin's contract, and
/// `the_field_and_key_count_guard_matches_the_plugin` pins it.
fn counts_agree(fields: &[&str], keys: &[&str]) -> bool {
    !fields.is_empty() && fields.len() == keys.len()
}

/// The `IN (?,…)` marks of `Get(field, keys)` (`MySQLGenericTableHandler.cs`
/// 127-152), or `None` for no keys: the plugin answers an empty array without
/// touching the database (130), and an empty mark list would build `IN ()`,
/// which MySQL refuses with error 1064. No `IGroupsData` path reaches it with
/// no keys — `GroupsBatch.Get` chunks, and an empty id list yields no chunk —
/// so `the_in_marks_carry_one_placeholder_per_key` pins the shape directly.
fn in_marks(keys: &[String]) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    Some(vec!["?"; keys.len()].join(","))
}

/// `RetrieveGroup` (`MySQLGroupsData.cs` 64-71): the first row, mapped, or none.
fn first<T>(
    rows: Vec<MySqlRow>,
    map: impl Fn(&MySqlRow) -> Result<T, StoreError>,
) -> Result<Option<T>, StoreError> {
    match rows.into_iter().next() {
        Some(row) => Ok(Some(map(&row)?)),
        None => Ok(None),
    }
}

/// Every column, cast to the text its MySQL type answers. The cast keeps one
/// decode path and gives each column the decimal or text the plugin's reader
/// writes for `Text`, `Int32`, `UInt32` and `UInt64`; the `char(36)` columns
/// are then rendered through `char36`, because a `Guid` is not text, and the
/// invite's `timestamp` is the one column the cast does not reproduce, where
/// `retrieve_invitation` answers the stored text and the plugin answers a
/// current-culture `DateTime`.
fn projection(spec: &Table) -> String {
    let total = measured_bytes(spec);
    let columns = spec
        .columns
        .iter()
        .map(|column| {
            // The column's own MySQL type bounds every rendering except a
            // `varchar` and a `text` one, so only those are measured and
            // guarded (Q577): the `CASE WHEN` answers NULL once the row's own
            // total passes `MAX_STORE_ROW_BYTES`, so a refused row's oversized
            // cells reach neither the driver nor a Rust `String`, and the total
            // column is the one `read_bounded_from` checks before it decodes
            // the row. A kept row's values are the ones the plugin's reader
            // answers.
            if kind(spec, column) == Some(Kind::Text) {
                format!(
                    "CASE WHEN ({total}) <= {MAX_STORE_ROW_BYTES} THEN CAST(`{column}` AS CHAR) END AS `{column}`"
                )
            } else {
                format!("CAST(`{column}` AS CHAR) AS `{column}`")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{columns}, ({total}) AS `{TEXT_BYTES}`")
}

/// The bytes of one row's text cells, as MySQL measures them: the sum of the
/// octet lengths of every cell the projection answers from a `varchar` or
/// `text` column. `LENGTH()` answers octets, not characters, which is the
/// measurement the bound is in; the `char(36)`, `int`, `int unsigned`,
/// `bigint unsigned` and `timestamp` renderings are bounded by their column
/// types and are not measured. Every table has at least one text column, so
/// the sum is never empty.
fn measured_bytes(spec: &Table) -> String {
    spec.columns
        .iter()
        .filter(|column| kind(spec, column) == Some(Kind::Text))
        .map(|column| format!("coalesce(length(CAST(`{column}` AS CHAR)), 0)"))
        .collect::<Vec<_>>()
        .join(" + ")
}

fn equality_terms(fields: &[&str]) -> String {
    fields
        .iter()
        .map(|field| format!("`{field}` = ?"))
        .collect::<Vec<_>>()
        .join(" and ")
}

/// `GroupsBatch.Get` (`IGroupsData.cs` 182-188): the ids as `UUID.ToString()`
/// text, deduplicated in first-occurrence order.
fn batch_ids(ids: &[Uuid]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let text = id.to_string();
        if seen.insert(text.clone()) {
            out.push(text);
        }
    }
    out
}

/// One column as the plugin's reader answers it: the cast text, or for a
/// `char(36)` column the lowercase dashed form of the `Guid` it holds. A SQL
/// NULL answers the empty string, as `MySQLGenericTableHandler.cs` 268-269
/// does; no column of the eight tables is nullable, so this is a guard.
fn cell(row: &MySqlRow, spec: &Table, column: &str) -> Result<String, StoreError> {
    let column_kind = kind(spec, column)
        .ok_or_else(|| StoreError::Row(format!("the groups table has no column {column}")))?;
    let value: Option<String> = row
        .try_get(column)
        .map_err(|error| StoreError::Row(error.to_string()))?;
    let text = value.unwrap_or_default();
    Ok(match column_kind {
        Kind::Char36 => char36(&text),
        _ => text,
    })
}

fn data_map(row: &MySqlRow, spec: &Table) -> Result<BTreeMap<String, String>, StoreError> {
    let mut map = BTreeMap::new();
    for column in spec.data_columns {
        map.insert((*column).to_string(), cell(row, spec, column)?);
    }
    Ok(map)
}

/// A declared id field. Every one of them is a `char(36)` column, so
/// MySqlConnector answers a `Guid`: `DBGuid.FromDB` (`DBGuids.cs` 42-65) takes
/// it and `UUID.ToString()` writes the lowercase dashed form. A value that is
/// not a `Guid` makes the plugin's reader throw `System.FormatException` and
/// lose the whole row set. This store answers the zero id instead, through the
/// same `omv_uuid` the SQLite store answers its id columns with (`model.rs`
/// 325-341, probed against the pin's `UtopiaSkye.OpenMetaverse` 1.2.9 over
/// fifteen spellings), so the two stores read the same row the same way. The
/// throw is the divergence, recorded in `docs/found/Q33b.md` and not
/// reproduced here, as `ExecuteNonQuery`'s swallowed write failures are not.
/// `cross_refusals` pins the choice with a row only a raw statement can write,
/// because every id this store binds goes through `Uuid::to_string()`.
fn declared_uuid(row: &MySqlRow, spec: &Table, column: &str) -> Result<Uuid, StoreError> {
    let text = cell(row, spec, column)?;
    Ok(omv_uuid(&text))
}

fn group_from_row(row: &MySqlRow) -> Result<GroupData, StoreError> {
    Ok(GroupData {
        group_id: declared_uuid(row, &GROUPS, "GroupID")?,
        data: data_map(row, &GROUPS)?,
    })
}

fn membership_from_row(row: &MySqlRow) -> Result<MembershipData, StoreError> {
    Ok(MembershipData {
        group_id: declared_uuid(row, &MEMBERSHIP, "GroupID")?,
        principal_id: cell(row, &MEMBERSHIP, "PrincipalID")?,
        data: data_map(row, &MEMBERSHIP)?,
    })
}

fn ban_from_row(row: &MySqlRow) -> Result<BanData, StoreError> {
    Ok(BanData {
        group_id: declared_uuid(row, &BANS, "GroupID")?,
        principal_id: cell(row, &BANS, "PrincipalID")?,
        data: data_map(row, &BANS)?,
    })
}

fn role_from_row(row: &MySqlRow) -> Result<RoleData, StoreError> {
    Ok(RoleData {
        group_id: declared_uuid(row, &ROLES, "GroupID")?,
        role_id: declared_uuid(row, &ROLES, "RoleID")?,
        data: data_map(row, &ROLES)?,
    })
}

fn role_membership_from_row(row: &MySqlRow) -> Result<RoleMembershipData, StoreError> {
    Ok(RoleMembershipData {
        group_id: declared_uuid(row, &ROLEMEMBERSHIP, "GroupID")?,
        role_id: declared_uuid(row, &ROLEMEMBERSHIP, "RoleID")?,
        principal_id: cell(row, &ROLEMEMBERSHIP, "PrincipalID")?,
    })
}

fn principal_from_row(row: &MySqlRow) -> Result<PrincipalData, StoreError> {
    Ok(PrincipalData {
        principal_id: cell(row, &PRINCIPALS, "PrincipalID")?,
        active_group_id: declared_uuid(row, &PRINCIPALS, "ActiveGroupID")?,
    })
}

fn invitation_from_row(row: &MySqlRow) -> Result<InvitationData, StoreError> {
    Ok(InvitationData {
        invite_id: declared_uuid(row, &INVITES, "InviteID")?,
        group_id: declared_uuid(row, &INVITES, "GroupID")?,
        role_id: declared_uuid(row, &INVITES, "RoleID")?,
        principal_id: cell(row, &INVITES, "PrincipalID")?,
        data: data_map(row, &INVITES)?,
    })
}

fn notice_from_row(row: &MySqlRow) -> Result<NoticeData, StoreError> {
    Ok(NoticeData {
        group_id: declared_uuid(row, &NOTICES, "GroupID")?,
        notice_id: declared_uuid(row, &NOTICES, "NoticeID")?,
        data: data_map(row, &NOTICES)?,
    })
}
#[cfg(test)]
mod unit {
    use super::*;

    /// `SqlLike.PrefixPattern` (`SqlLike.cs` 48-60) over the three characters
    /// it escapes and the ones it leaves alone, and `RetrieveGroups`'s
    /// `"%" + PrefixPattern` (`MySQLGroupsData.cs` 397). The literals are the
    /// patterns the cross-read binds and the pin answers.
    #[test]
    fn the_like_escape_and_pattern_builders_match_sql_like() {
        assert_eq!(prefix_pattern(""), "%");
        assert_eq!(prefix_pattern("abc"), "abc%");
        assert_eq!(prefix_pattern("%"), "!%%");
        assert_eq!(prefix_pattern("_"), "!_%");
        assert_eq!(prefix_pattern("!"), "!!%");
        assert_eq!(prefix_pattern("%%"), "!%!%%");
        assert_eq!(prefix_pattern(r"back\slash"), r"back\slash%");
        assert_eq!(prefix_pattern("50%_off"), "50!%!_off%");
        assert_eq!(prefix_pattern("'\""), "'\"%");
        assert_eq!(search_pattern(""), "%%");
        assert_eq!(search_pattern("x"), "%x%");
        assert_eq!(search_pattern("50%_off"), "%50!%!_off%");
        assert_eq!(search_pattern("!"), "%!!%");
        assert_eq!(search_pattern("cent%on"), "%cent!%on%");
        assert_eq!(search_pattern(r"back\slash"), r"%back\slash%");
        // The escape is `!`, not the `\` of the SQLite and PostgreSQL stores.
        assert_eq!(LIKE_ESCAPE, '!');
    }

    /// A `char(36)` column's rendering, probed through `tools/groups-oracle`
    /// against `MySQLGroupsData` at Pin10: an uppercase stored value answers
    /// lowercase, because MySqlConnector reads the column as a `Guid` and
    /// `ToString()` writes the dashed form. The last five are the values that
    /// make the plugin's read throw `System.FormatException`; the store
    /// answers their text, which `docs/found/Q33b.md` records.
    #[test]
    fn char36_renders_the_probed_guid_spellings() {
        assert_eq!(
            char36("aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0011"),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0011"
        );
        assert_eq!(
            char36("AAAAAAAA-BBBB-4CCC-8DDD-EEEEFFFF0011"),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0011"
        );
        assert_eq!(
            char36("AaAaAaAa-BBbB-4CcC-8DdD-EeEfFfFf0011"),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeefffff0011"
        );
        assert_eq!(char36(""), "");
        assert_eq!(
            char36("11111111111141118111111111111111"),
            "11111111111141118111111111111111"
        );
        assert_eq!(
            char36("aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff000"),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff000"
        );
        assert_eq!(
            char36("aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff000z"),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff000z"
        );
        assert_eq!(
            char36("aaaaaaaa bbbb 4ccc 8ddd eeeeffff0011"),
            "aaaaaaaa bbbb 4ccc 8ddd eeeeffff0011"
        );
        assert_eq!(
            char36("aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0011 "),
            "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0011 "
        );
    }

    /// `MySQLGenericTableHandler.cs` 162 and 353: a lookup or a delete with no
    /// fields, or with field and key counts that differ, answers nothing.
    #[test]
    fn the_field_and_key_count_guard_matches_the_plugin() {
        assert!(counts_agree(&["GroupID"], &["id"]));
        assert!(counts_agree(
            &["GroupID", "PrincipalID"],
            &["id", "agent@grid.test"]
        ));
        assert!(counts_agree(
            &["GroupID", "RoleID", "PrincipalID"],
            &["id", "role", "agent@grid.test"]
        ));
        assert!(!counts_agree(&[], &[]));
        assert!(!counts_agree(&["GroupID"], &[]));
        assert!(!counts_agree(&[], &["id"]));
        assert!(!counts_agree(&["GroupID", "RoleID"], &["id"]));
        assert!(!counts_agree(&["GroupID"], &["id", "agent@grid.test"]));
    }

    /// `MySQLGenericTableHandler.cs` 127-152: `Get(field, keys)` carries one
    /// placeholder per key and answers nothing for no keys, where an empty
    /// mark list would build `IN ()` and MySQL refuses it with error 1064.
    #[test]
    fn the_in_marks_carry_one_placeholder_per_key() {
        assert_eq!(in_marks(&[]), None);
        assert_eq!(in_marks(&["id".to_string()]), Some("?".to_string()));
        assert_eq!(
            in_marks(&["a".to_string(), "b".to_string(), "c".to_string()]),
            Some("?,?,?".to_string())
        );
    }

    /// The kind of every column of the eight version 5 tables, read off
    /// `Source/OpenSim.Data.MySQL/Resources/os_groups_Store.migrations` and
    /// the dump `fixtures/db/mysql/schema.sql` carries. A column the migration
    /// does not declare, and a table it does not have, answer `None` rather
    /// than a kind, so a renamed column fails here instead of rendering as
    /// text.
    #[test]
    fn every_column_of_every_table_has_the_kind_the_migration_declares() {
        const EXPECTED: &[(&str, &[(&str, Kind)])] = &[
            (
                "_groups",
                &[
                    ("GroupID", Kind::Char36),
                    ("Location", Kind::Text),
                    ("Name", Kind::Text),
                    ("Charter", Kind::Text),
                    ("InsigniaID", Kind::Char36),
                    ("FounderID", Kind::Char36),
                    ("MembershipFee", Kind::Int32),
                    ("OpenEnrollment", Kind::Text),
                    ("ShowInList", Kind::Int32),
                    ("AllowPublish", Kind::Int32),
                    ("MaturePublish", Kind::Int32),
                    ("OwnerRoleID", Kind::Char36),
                ],
            ),
            (
                "_membership",
                &[
                    ("GroupID", Kind::Char36),
                    ("PrincipalID", Kind::Text),
                    ("SelectedRoleID", Kind::Char36),
                    ("Contribution", Kind::Int32),
                    ("ListInProfile", Kind::Int32),
                    ("AcceptNotices", Kind::Int32),
                    ("AccessToken", Kind::Char36),
                ],
            ),
            (
                "_roles",
                &[
                    ("GroupID", Kind::Char36),
                    ("RoleID", Kind::Char36),
                    ("Name", Kind::Text),
                    ("Description", Kind::Text),
                    ("Title", Kind::Text),
                    ("Powers", Kind::UInt64),
                ],
            ),
            (
                "_rolemembership",
                &[
                    ("GroupID", Kind::Char36),
                    ("RoleID", Kind::Char36),
                    ("PrincipalID", Kind::Text),
                ],
            ),
            (
                "_invites",
                &[
                    ("InviteID", Kind::Char36),
                    ("GroupID", Kind::Char36),
                    ("RoleID", Kind::Char36),
                    ("PrincipalID", Kind::Text),
                    ("TMStamp", Kind::Timestamp),
                ],
            ),
            (
                "_notices",
                &[
                    ("GroupID", Kind::Char36),
                    ("NoticeID", Kind::Char36),
                    ("TMStamp", Kind::UInt32),
                    ("FromName", Kind::Text),
                    ("Subject", Kind::Text),
                    ("Message", Kind::Text),
                    ("HasAttachment", Kind::Int32),
                    ("AttachmentType", Kind::Int32),
                    ("AttachmentName", Kind::Text),
                    ("AttachmentItemID", Kind::Char36),
                    ("AttachmentOwnerID", Kind::Text),
                ],
            ),
            (
                "_principals",
                &[("PrincipalID", Kind::Text), ("ActiveGroupID", Kind::Char36)],
            ),
            (
                "_bans",
                &[
                    ("GroupID", Kind::Char36),
                    ("PrincipalID", Kind::Text),
                    ("BanTime", Kind::Int32),
                ],
            ),
        ];
        assert_eq!(EXPECTED.len(), TABLES.len(), "one arm per table");
        for (suffix, columns) in EXPECTED {
            let spec = TABLES
                .iter()
                .find(|table| table.suffix == *suffix)
                .unwrap_or_else(|| panic!("{suffix} is not one of the eight tables"));
            assert_eq!(
                spec.columns.len(),
                columns.len(),
                "{suffix} has columns the migration does not declare"
            );
            for (column, expected) in *columns {
                assert!(
                    spec.columns.contains(column),
                    "{suffix}.{column} is not a column of the table"
                );
                assert_eq!(
                    kind(spec, column),
                    Some(*expected),
                    "{suffix}.{column} renders differently"
                );
            }
        }
        assert_eq!(kind(&GROUPS, "Nope"), None);
        let stranger = Table {
            suffix: "_stranger",
            ..GROUPS
        };
        assert_eq!(kind(&stranger, "GroupID"), None);
    }

    /// The projection names every column of the table, so a column the kind
    /// map answers still reaches `cell` instead of failing the read. A text
    /// column is named inside its `CASE WHEN` guard and the rest by a plain
    /// cast, and both end in the same alias.
    #[test]
    fn the_projection_names_every_column() {
        for spec in TABLES {
            let sql = projection(&spec);
            for column in spec.columns {
                assert!(
                    sql.contains(&format!("AS `{column}`"))
                        && (sql.contains(&format!("CAST(`{column}` AS CHAR) AS `{column}`"))
                            || sql.contains(&format!(
                                "THEN CAST(`{column}` AS CHAR) END AS `{column}`"
                            ))),
                    "{}.{column} is not projected",
                    spec.suffix
                );
            }
        }
    }

    /// Which columns the two bounds measure and guard, pinned as literals.
    /// `docs/LIMITS.md`'s `groups.store-row-bytes` row names the measured
    /// columns of all three stores, and this is the MySQL half of that claim:
    /// the `varchar` and `text` columns the kind map answers `Text`, which are
    /// the ones the version 5 migration's own declarations do not bound to a
    /// length the engine enforces, carry the `CASE WHEN` and the measured
    /// total; the `char(36)`, `int`, `int unsigned`, `bigint unsigned` and
    /// `timestamp` renderings are bounded by their types, are a plain cast and
    /// are not measured. A column moved between the two halves changes what a
    /// read copies before it is refused, so the statement text is the assertion
    /// and not a count.
    #[test]
    fn the_projection_measures_and_guards_only_the_text_columns() {
        // `_bans` is the smallest of the eight: a `char(36)`, a `varchar(255)`
        // and an `int`, in the model's column order.
        assert_eq!(
            projection(&BANS),
            "CAST(`GroupID` AS CHAR) AS `GroupID`, CASE WHEN (coalesce(length(CAST(`PrincipalID` \
             AS CHAR)), 0)) <= 67108864 THEN CAST(`PrincipalID` AS CHAR) END AS `PrincipalID`, \
             CAST(`BanTime` AS CHAR) AS `BanTime`, \
             (coalesce(length(CAST(`PrincipalID` AS CHAR)), 0)) AS `ferroan_text_bytes`"
        );
        for spec in TABLES {
            let sql = projection(&spec);
            // The guard compares against the documented bound, and the measured
            // total is the last column, which is the one `read_bounded_from`
            // reads before it decodes the row.
            assert!(
                sql.contains(&format!("<= {MAX_STORE_ROW_BYTES} THEN")),
                "{} does not guard its text cells at the bound",
                spec.suffix
            );
            assert!(
                sql.ends_with(&format!("AS `{TEXT_BYTES}`")),
                "{} does not carry the measured total last",
                spec.suffix
            );
            // The measured sum is one expression the projection names once per
            // guarded column and once as the trailing total, and every text
            // column of the table is inside it while no other column is.
            let measured = measured_bytes(&spec);
            let mut count = 0usize;
            for column in spec.columns {
                let cell = format!("coalesce(length(CAST(`{column}` AS CHAR)), 0)");
                if kind(&spec, column) == Some(Kind::Text) {
                    count += 1;
                    assert!(
                        sql.contains(&cell),
                        "{}.{column} is a text column and must be measured",
                        spec.suffix
                    );
                } else {
                    assert!(
                        !sql.contains(&cell),
                        "{}.{column} is bounded by its type and must not be measured",
                        spec.suffix
                    );
                }
            }
            assert!(count >= 1, "{} measures no column at all", spec.suffix);
            assert_eq!(
                sql.matches(&measured).count(),
                count + 1,
                "{} names its measured sum once per guarded column and once as the total",
                spec.suffix
            );
        }
    }
}

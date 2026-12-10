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
//   Source/OpenSim.Data.SQLite/SQLiteGroupsData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.SQLite/SQLiteFramework.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `IGroupsData` on SQLite: the port of `SQLiteGroupsData` and its
//! `SqliteGroupsHandler` over the generic table handler.
//!
//! The store does not run the `os_groups_Store` migration; opening a pool
//! that requires the store checks the version instead. Every statement
//! binds its values, so no row text, id or search pattern reaches the
//! statement as text. Reads cast the declared integer columns to integer
//! and the rest to text, and render a SQL NULL as the empty string: the
//! plugin's reader converts each cell through the column's declared type
//! before `ToString()` (`SQLiteGenericTableHandler.cs` 219), so an `int(N)`
//! column answers the `Int32` value it wraps to and `Powers`, the
//! `bigint(20)` column, the saturating `Int64`. Writes are `REPLACE` of the
//! declared fields and the `Data` keys that are present, so an omitted
//! column returns to its default. A `Data` key outside the table's
//! `data_columns` — the schema columns minus the declared fields, so keys
//! naming a declared column such as `GroupID` included — is refused with
//! `StoreError::Column` before the statement. The plugin refuses only the
//! keys that are not columns of the table at all, where its statement
//! fails in SQLite; for a declared-column key it has no refusal — its
//! `Store` lists the column twice, the `Data` value wins the binding and a
//! row keyed by the `Data` value is stored (`docs/found/Q33a.md`).
//!
//! Row and result order is whatever the engine answers: no method carries
//! an `ORDER BY`, as in the plugin. The batch lookups deduplicate their ids
//! and chunk them at `BATCH_SIZE` keys per statement, as `GroupsBatch.Get`
//! does.
//!
//! Every read runs under two bounds the pin does not have (Q577):
//! `MAX_STORE_ROWS` rows per read (`groups.store-rows`) and
//! `MAX_STORE_ROW_BYTES` of text bytes per read, counted per row before the
//! row is decoded and across the rows it keeps (`groups.store-row-bytes`).
//! A batch read's chunks share both counts: the kept-row count and the text
//! total go into every chunk's read, and the row that would pass either
//! across all of them is refused inside that chunk's read, before any chunk
//! buffers past what the batch has kept.
//! The plugin's `DoQuery` (`SQLiteGenericTableHandler.cs` 173-233) keeps
//! every row a `select` matches with every cell decoded, and the database
//! file is outside input: a corrupt, foreign or restored `os_groups_Store`
//! decides the row count and the cell sizes. [`GroupsStore::read_bounded`]
//! streams the statement, measures the row's own text bytes in SQL and
//! refuses past either bound with `StoreError::Limit`, reporting through its
//! limit id, as the inventory store's reads do. The writes bind what the
//! caller gives them, uncapped, as the plugin's `Store` does; the service
//! layer that arrives with Q33d and Q33e bounds the caller's values.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_db::{Backend, Pool};
use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::sqlite::SqliteRow;
use uuid::Uuid;

#[cfg(test)]
use super::model::TABLES;
use super::model::{
    BANS, BATCH_SIZE, BanData, DEFAULT_REALM, GROUPS, GroupData, INVITES, InvitationData,
    MEMBERSHIP, MembershipData, NOTICES, NoticeData, OLD_ROWS_SECONDS, PRINCIPALS, PrincipalData,
    ROLEMEMBERSHIP, ROLES, RoleData, RoleMembershipData, Table, omv_uuid, search_pattern,
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("groups table name is not an identifier")]
    Realm,
    #[error("groups data column is not in the schema: {0}")]
    Column(String),
    #[error("this groups store is not {0}")]
    Backend(&'static str),
    #[error("groups database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("groups row is not readable: {0}")]
    Row(String),
    /// The PostgreSQL store refuses a `Get`/`Delete`/`GetCount` whose field
    /// and key lists are both empty (Q33c): `PGSQLGenericTableHandler.Get`
    /// tests only that the counts are equal, so an empty pair builds
    /// `WHERE ` with nothing after it and PostgreSQL rejects the statement.
    /// No groups caller passes one.
    #[error("groups lookup carries no field and key pair")]
    EmptyPair,
    /// The PostgreSQL store refuses a `Data` key naming the invites'
    /// `TMStamp`, the one `timestamp` column (Q33c): the plugin casts its
    /// text to a `DateTime` and throws (`PGSQLManager.cs` 227-234), so the
    /// column's `now()` default is the only value the plugin can store.
    #[error("groups data column {0} is a timestamp the PostgreSQL plugin cannot write from text")]
    Stamp(String),
    /// A read passed one of the store's bounds: more than `MAX_STORE_ROWS`
    /// rows, or more than `MAX_STORE_ROW_BYTES` of text bytes across the rows
    /// it keeps (Q577). Both report through their limit id before the error,
    /// as `crates/ferroan-services/src/inventory/store.rs` reports
    /// `inventory.rows` and `inventory.row-bytes`. The pin has no matching
    /// cap: `SQLiteGenericTableHandler.DoQuery` (173-233) keeps every row a
    /// `select` matches, with every cell of every row decoded.
    #[error("groups store read exceeds the store read limit")]
    Limit,
}

/// Rows kept per read (`groups.store-rows`). The pin keeps every matching row
/// (`SQLiteGenericTableHandler.cs` 173-233); the inventory store, the closest
/// lineage sibling, keeps 100,000 per read as its engine-level net
/// (`inventory.rows`). A groups read that legitimately passes this is a grid
/// whose `os_groups_Store` file holds more rows under one key than any service
/// call answers.
pub const MAX_STORE_ROWS: usize = 100_000;

/// Text bytes a read measures and keeps (`groups.store-row-bytes`): the bytes
/// of every text cell of the rows it reads, counted per row before the row is
/// decoded and across the rows of the read, as `inventory.row-bytes` counts
/// them. SQLite does not bound a cell by its declared type, so a `char(36)`
/// column holds text of unbounded length like any other, and the pin decodes
/// every text cell of every row.
pub const MAX_STORE_ROW_BYTES: usize = 64 * 1024 * 1024;

/// The column every projection read carries for the row bound: the bytes of
/// the row's own text, measured by SQLite, which [`GroupsStore::read_bounded`]
/// checks before it decodes any of it. The measured cells are projected under
/// a `CASE WHEN` that answers NULL once the row's own total passes
/// `MAX_STORE_ROW_BYTES`, so a refused row's cells reach neither the driver
/// nor a Rust `String`.
pub(crate) const TEXT_BYTES: &str = "ferroan_text_bytes";

/// The groups store: the eight `os_groups_*` tables under one realm, the
/// port of `SQLiteGroupsData` (`SQLiteGroupsData.cs` 39-216).
pub struct GroupsStore {
    pool: Pool,
    realm: String,
}

impl GroupsStore {
    /// Open realm `os_groups`, the `[Groups] Realm` default. This does not
    /// migrate the database.
    pub fn open(pool: Pool) -> Result<Self, StoreError> {
        Self::new(pool, DEFAULT_REALM)
    }

    /// `[Groups] Realm` from the configuration. Anything that is not one
    /// identifier is refused, because the name is interpolated. A pool that
    /// is not SQLite is refused: `SQLiteGroupsData` speaks SQLite only, and
    /// the MySQL and PostgreSQL stores are their own rows (P1.10b, P1.10c).
    pub fn new(pool: Pool, realm: &str) -> Result<Self, StoreError> {
        crate::sql_ident(realm)
            .then_some(())
            .ok_or(StoreError::Realm)?;
        if pool.backend() != Backend::Sqlite {
            return Err(StoreError::Backend("sqlite"));
        }
        Ok(Self {
            pool,
            realm: realm.to_string(),
        })
    }

    pub const fn backend(&self) -> Backend {
        self.pool.backend()
    }

    /// The pool's occupancy, for the Robust status readout (Q33d).
    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.pool.occupancy()
    }

    /// A handle that closes this pool after the store has moved into a router
    /// (Q33d).
    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.pool.closer()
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
    /// (`SQLiteGenericTableHandler.Store`, 248-285).
    pub async fn store_group(&self, data: &GroupData) -> Result<bool, StoreError> {
        let declared = [("GroupID", data.group_id.to_string())];
        self.replace(&GROUPS, &declared, &data.data).await
    }

    /// `RetrieveGroup(UUID)`: the row for this id, or none
    /// (`SQLiteGroupsData.cs` 70). The id is bound as its lowercase text,
    /// as `UUID.ToString()` writes it, and SQLite compares it as stored.
    pub async fn retrieve_group(&self, group_id: Uuid) -> Result<Option<GroupData>, StoreError> {
        let id = group_id.to_string();
        let rows = self.get(&GROUPS, &["GroupID"], &[id.as_str()]).await?;
        first(rows, group_from_row)
    }

    /// `RetrieveGroup(string name)`: the row whose `Name` is exactly this
    /// text, or none (72). SQLite `=` compares as BINARY, so the name is
    /// case-sensitive, as the migration's comment says.
    pub async fn retrieve_group_by_name(
        &self,
        name: &str,
    ) -> Result<Option<GroupData>, StoreError> {
        let rows = self.get(&GROUPS, &["Name"], &[name]).await?;
        first(rows, group_from_row)
    }

    /// `RetrieveGroups(pattern)` (74-82). An empty pattern answers every
    /// listed group. Any other text is a bound parameter wrapped in `%`,
    /// escaped with `\` for `LIKE`, and matched case-insensitively for ASCII
    /// through `lower()` on both sides; `%`, `_` and `\` in the text match
    /// only themselves.
    pub async fn retrieve_groups(&self, pattern: &str) -> Result<Vec<GroupData>, StoreError> {
        if pattern.is_empty() {
            return self
                .fetch_rows(&GROUPS, "ShowInList = 1", &[], group_from_row)
                .await;
        }
        let like = search_pattern(pattern);
        self.fetch_rows(
            &GROUPS,
            r"ShowInList = 1 AND lower(`Name`) LIKE lower(?) ESCAPE '\'",
            &[like.as_str()],
            group_from_row,
        )
        .await
    }

    /// `DeleteGroup`: whether the statement removed the row (84).
    pub async fn delete_group(&self, group_id: Uuid) -> Result<bool, StoreError> {
        let id = group_id.to_string();
        self.delete(&GROUPS, &["GroupID"], &[id.as_str()]).await
    }

    /// `GroupsCount`: how many rows have an empty `Location` (86). The
    /// plugin's `Convert.ToInt32` would throw past 2^31-1 rows; the count
    /// here is an `i64` and cannot overflow before then.
    pub async fn groups_count(&self) -> Result<i64, StoreError> {
        self.count(&GROUPS, "Location = ''", &[]).await
    }

    // ----------------------------------------------------------- membership

    /// `RetrieveMember`: the row for this group and principal, or none
    /// (92-93).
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

    /// `RetrieveMembers`: every member row of this group (90).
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

    /// `RetrieveMemberships`: every group this principal belongs to (95).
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

    /// `StoreMember` (97).
    pub async fn store_member(&self, data: &MembershipData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        self.replace(&MEMBERSHIP, &declared, &data.data).await
    }

    /// `DeleteMember` (99-100).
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

    /// `MemberCount` (102).
    pub async fn member_count(&self, group_id: Uuid) -> Result<i64, StoreError> {
        let group = group_id.to_string();
        self.count(&MEMBERSHIP, "`GroupID` = ?", &[group.as_str()])
            .await
    }

    // ----------------------------------------------------------------- roles

    /// `StoreRole` (106).
    pub async fn store_role(&self, data: &RoleData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("RoleID", data.role_id.to_string()),
        ];
        self.replace(&ROLES, &declared, &data.data).await
    }

    /// `RetrieveRole` (108-109).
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

    /// `RetrieveRoles`: every role of this group (111).
    pub async fn retrieve_roles(&self, group_id: Uuid) -> Result<Vec<RoleData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(&ROLES, "`GroupID` = ?", &[group.as_str()], role_from_row)
            .await
    }

    /// `DeleteRole` (113-114).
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

    /// `RoleCount` (116).
    pub async fn role_count(&self, group_id: Uuid) -> Result<i64, StoreError> {
        let group = group_id.to_string();
        self.count(&ROLES, "`GroupID` = ?", &[group.as_str()]).await
    }

    // -------------------------------------------------------- rolemembership

    /// `RetrieveRolesMembers`: every role membership of this group (120).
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

    /// `RetrieveRoleMembers`: the members of this role (122-123).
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
    /// (125-126).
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
    /// (128-130).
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

    /// `RoleMemberCount` (132-133).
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

    /// `StoreRoleMember` (135): the three declared columns, with no `Data`.
    pub async fn store_role_member(&self, data: &RoleMembershipData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("RoleID", data.role_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        let empty = BTreeMap::new();
        self.replace(&ROLEMEMBERSHIP, &declared, &empty).await
    }

    /// `DeleteRoleMember` (137-139).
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

    /// `DeleteMemberAllRoles` (141-142).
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

    /// `StorePrincipal` (146): the two declared columns, with no `Data`.
    pub async fn store_principal(&self, data: &PrincipalData) -> Result<bool, StoreError> {
        let declared = [
            ("PrincipalID", data.principal_id.clone()),
            ("ActiveGroupID", data.active_group_id.to_string()),
        ];
        let empty = BTreeMap::new();
        self.replace(&PRINCIPALS, &declared, &empty).await
    }

    /// `RetrievePrincipal`: this principal's active group, or none (148).
    pub async fn retrieve_principal(
        &self,
        principal_id: &str,
    ) -> Result<Option<PrincipalData>, StoreError> {
        let rows = self
            .get(&PRINCIPALS, &["PrincipalID"], &[principal_id])
            .await?;
        first(rows, principal_from_row)
    }

    /// `DeletePrincipal` (150).
    pub async fn delete_principal(&self, principal_id: &str) -> Result<bool, StoreError> {
        self.delete(&PRINCIPALS, &["PrincipalID"], &[principal_id])
            .await
    }

    // ---------------------------------------------------------------- invites

    /// `StoreInvitation` (154). `Data` without `TMStamp` leaves the column's
    /// `CURRENT_TIMESTAMP` default in place.
    pub async fn store_invitation(&self, data: &InvitationData) -> Result<bool, StoreError> {
        let declared = [
            ("InviteID", data.invite_id.to_string()),
            ("GroupID", data.group_id.to_string()),
            ("RoleID", data.role_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        self.replace(&INVITES, &declared, &data.data).await
    }

    /// `RetrieveInvitation(inviteID)` (156). The plugin's reader converts
    /// the invite's `TMStamp` — the one `timestamp`-declared column — to a
    /// `DateTime` and renders the current culture, and throws on text that
    /// is not a date. This store answers the stored text: the service never
    /// reads the invite's `TMStamp` (only the SQL-side `DeleteOldInvites`
    /// touches the column), so the rendering is recorded in
    /// `docs/found/Q33a.md`, not ported.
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

    /// `RetrieveInvitation(groupID, principalID)` (158-159). The table's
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

    /// `DeleteInvite` (161).
    pub async fn delete_invite(&self, invite_id: Uuid) -> Result<bool, StoreError> {
        let invite = invite_id.to_string();
        self.delete(&INVITES, &["InviteID"], &[invite.as_str()])
            .await
    }

    /// `DeleteOldInvites` (164): removes the rows whose `TMStamp` text is
    /// older than `datetime('now', '-14 days')`, the same statement, so the
    /// UTC text comparison is the engine's.
    pub async fn delete_old_invites(&self) -> Result<(), StoreError> {
        let sql = format!(
            "DELETE FROM `{}` WHERE TMStamp < datetime('now', '-14 days')",
            self.table(&INVITES)
        );
        self.execute(&sql, &[]).await?;
        Ok(())
    }

    // ---------------------------------------------------------------- notices

    /// `StoreNotice` (168).
    pub async fn store_notice(&self, data: &NoticeData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("NoticeID", data.notice_id.to_string()),
        ];
        self.replace(&NOTICES, &declared, &data.data).await
    }

    /// `RetrieveNotice(noticeID)` (170).
    pub async fn retrieve_notice(&self, notice_id: Uuid) -> Result<Option<NoticeData>, StoreError> {
        let notice = notice_id.to_string();
        let rows = self
            .get(&NOTICES, &["NoticeID"], &[notice.as_str()])
            .await?;
        first(rows, notice_from_row)
    }

    /// `RetrieveNotices`: every notice of this group (172).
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

    /// `DeleteNotice` (174).
    pub async fn delete_notice(&self, notice_id: Uuid) -> Result<bool, StoreError> {
        let notice = notice_id.to_string();
        self.delete(&NOTICES, &["NoticeID"], &[notice.as_str()])
            .await
    }

    /// `DeleteOldNotices` (177-179): removes the rows whose `TMStamp` Unix
    /// time is older than now minus 14 days. The plugin binds
    /// `(long)Util.UnixTimeSinceEpoch() - 14 * 24 * 60 * 60`; `Util` casts
    /// whole seconds to an `int`, which wraps in 2038, and this binds the
    /// same subtraction as an `i64` until then.
    pub async fn delete_old_notices(&self) -> Result<(), StoreError> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| {
            StoreError::Row("the system clock is before the Unix epoch".to_string())
        })?;
        let cutoff = now.as_secs() as i64 - OLD_ROWS_SECONDS;
        let sql = format!("DELETE FROM `{}` WHERE TMStamp < ?", self.table(&NOTICES));
        let pool = self.pool.sqlite().ok_or(StoreError::Backend("sqlite"))?;
        sqlx::query(&sql).bind(cutoff).execute(pool).await?;
        Ok(())
    }

    // ----------------------------------------------------------- combinations

    /// `RetrievePrincipalGroupMembership`: the SQLite plugin answers null —
    /// the service does not use it (`SQLiteGroupsData.cs` 183-184).
    pub async fn retrieve_principal_group_membership(
        &self,
        _principal_id: &str,
        _group_id: Uuid,
    ) -> Result<Option<MembershipData>, StoreError> {
        Ok(None)
    }

    /// `RetrievePrincipalGroupMemberships`: likewise null (186).
    pub async fn retrieve_principal_group_memberships(
        &self,
        _principal_id: &str,
    ) -> Result<Option<Vec<MembershipData>>, StoreError> {
        Ok(None)
    }

    // ------------------------------------------------------------------- bans

    /// `RetrieveBans`: the avatars banned from the group (190).
    pub async fn retrieve_bans(&self, group_id: Uuid) -> Result<Vec<BanData>, StoreError> {
        let group = group_id.to_string();
        self.fetch_rows(&BANS, "`GroupID` = ?", &[group.as_str()], ban_from_row)
            .await
    }

    /// `RetrieveBan`: this avatar's ban, or none (192-196).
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

    /// `StoreBan` (198). `Data["BanTime"]` is when, in Unix seconds.
    pub async fn store_ban(&self, data: &BanData) -> Result<bool, StoreError> {
        let declared = [
            ("GroupID", data.group_id.to_string()),
            ("PrincipalID", data.principal_id.clone()),
        ];
        self.replace(&BANS, &declared, &data.data).await
    }

    /// `DeleteBan` (200-201).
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

    /// `RetrieveGroupsByID` (205-206): the groups with these ids that exist,
    /// in any order. `GroupsBatch.Get` deduplicates the ids and chunks them
    /// at `BATCH_SIZE` keys per statement (`IGroupsData.cs` 182-188).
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

    /// `RetrieveRolesOfGroups` (208-209): every role of these groups, with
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

    /// `RetrievePrincipalRoles` (211-212): every role this principal holds,
    /// in every group. The SQLite store answers it from one
    /// `rolemembership` lookup, not through the memberships the interface
    /// default walks.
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

    /// `SELECT` with every column cast to the reading its declared type
    /// answers, `WHERE` and the binds, for one row shape.
    async fn fetch_rows<T>(
        &self,
        spec: &Table,
        where_sql: &str,
        binds: &[&str],
        map: impl Fn(&SqliteRow) -> Result<T, StoreError>,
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

    /// `Get(fields, keys)`: the rows whose every named column equals its
    /// bound key (`SQLiteGenericTableHandler.cs` 147-171).
    async fn get(
        &self,
        spec: &Table,
        fields: &[&str],
        keys: &[&str],
    ) -> Result<Vec<SqliteRow>, StoreError> {
        let terms = equality_terms(fields);
        let sql = format!(
            "SELECT {} FROM `{}` WHERE {}",
            projection(spec),
            self.table(spec),
            terms
        );
        self.read_bounded(&sql, keys).await
    }

    /// `Get(field, keys)`: the rows whose column is any of these keys, one
    /// statement per chunk (`SQLiteGenericTableHandler.cs` 128-145). The kept
    /// row count and the text byte total of the read so far go in and the text
    /// total including this chunk comes back, so a batch read's chunks share
    /// one row bound and one byte bound, and the read refuses inside the chunk
    /// the row that would pass either across both.
    async fn get_in(
        &self,
        spec: &Table,
        field: &str,
        keys: &[String],
        kept: usize,
        total: u64,
    ) -> Result<(Vec<SqliteRow>, u64), StoreError> {
        let marks = vec!["?"; keys.len()].join(", ");
        let sql = format!(
            "SELECT {} FROM `{}` WHERE `{field}` IN ({marks})",
            projection(spec),
            self.table(spec)
        );
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        self.read_bounded_from(&sql, &refs, kept, total).await
    }

    /// One projection statement, read one row at a time under both store
    /// bounds (Q577): a row count past `MAX_STORE_ROWS` and a row's own, or
    /// the read's running total of, text bytes past `MAX_STORE_ROW_BYTES`
    /// refuse with `StoreError::Limit`, each reporting through its limit id
    /// (`groups.store-rows`, `groups.store-row-bytes`). The statement comes
    /// from [`projection`], which answers NULL for every measured cell of a
    /// row past the byte bound, so a refused row's cells are never copied,
    /// and the check runs before the row is decoded. The pin has no matching
    /// bound: `SQLiteGenericTableHandler.DoQuery` (173-233) keeps every row a
    /// `select` matches with every cell decoded, and a corrupt, foreign or
    /// restored `os_groups_Store` file decides how many rows and how large
    /// the cells are.
    async fn read_bounded(&self, sql: &str, binds: &[&str]) -> Result<Vec<SqliteRow>, StoreError> {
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
    ) -> Result<(Vec<SqliteRow>, u64), StoreError> {
        let pool = self.pool.sqlite().ok_or(StoreError::Backend("sqlite"))?;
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
            // The row's own text, measured by SQLite. The projection has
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

    /// `Store`: `REPLACE` of the declared fields and the `Data` keys that
    /// are present, returning whether the statement changed a row
    /// (`SQLiteGenericTableHandler.cs` 248-285). A `Data` key outside
    /// `data_columns` is refused here with `StoreError::Column` — that
    /// includes keys naming a declared column, where the plugin has no
    /// refusal and stores a row keyed by the `Data` value
    /// (`docs/found/Q33a.md`); a key that is not a column of the table at
    /// all also fails in SQLite for the plugin's statement.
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
        let marks = vec!["?"; columns.len()].join(", ");
        let sql = format!(
            "REPLACE INTO `{}` ({}) VALUES ({marks})",
            self.table(spec),
            cols.join(", ")
        );
        let pool = self.pool.sqlite().ok_or(StoreError::Backend("sqlite"))?;
        let mut query = sqlx::query(&sql);
        for value in &values {
            query = query.bind(value.as_str());
        }
        let done = query.execute(pool).await?;
        Ok(done.rows_affected() > 0)
    }

    /// `Delete(fields, keys)`: whether the statement removed a row
    /// (`SQLiteGenericTableHandler.cs` 292-315).
    async fn delete(
        &self,
        spec: &Table,
        fields: &[&str],
        keys: &[&str],
    ) -> Result<bool, StoreError> {
        let terms = equality_terms(fields);
        let sql = format!("DELETE FROM `{}` WHERE {}", self.table(spec), terms);
        let pool = self.pool.sqlite().ok_or(StoreError::Backend("sqlite"))?;
        let mut query = sqlx::query(&sql);
        for key in keys {
            query = query.bind(*key);
        }
        let done = query.execute(pool).await?;
        Ok(done.rows_affected() > 0)
    }

    /// `Count`: how many rows match (`SqliteGroupsHandler.Count`, 236-264).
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
        let rows = self.query(&sql, binds).await?;
        let row = rows
            .first()
            .ok_or_else(|| StoreError::Row("count(*) answered no row".to_string()))?;
        row.try_get::<i64, _>(0)
            .map_err(|error| StoreError::Row(error.to_string()))
    }

    async fn query(&self, sql: &str, binds: &[&str]) -> Result<Vec<SqliteRow>, StoreError> {
        let pool = self.pool.sqlite().ok_or(StoreError::Backend("sqlite"))?;
        let mut query = sqlx::query(sql);
        for value in binds {
            query = query.bind(*value);
        }
        Ok(query.fetch_all(pool).await?)
    }

    async fn execute(&self, sql: &str, binds: &[&str]) -> Result<u64, StoreError> {
        let pool = self.pool.sqlite().ok_or(StoreError::Backend("sqlite"))?;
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

/// `First<T>` (`SQLiteGroupsData.cs` 65): the first row, mapped, or none.
fn first<T>(
    rows: Vec<SqliteRow>,
    map: impl Fn(&SqliteRow) -> Result<T, StoreError>,
) -> Result<Option<T>, StoreError> {
    match rows.into_iter().next() {
        Some(row) => Ok(Some(map(&row)?)),
        None => Ok(None),
    }
}

fn projection(spec: &Table) -> String {
    let total = measured_bytes(spec);
    let columns = spec
        .columns
        .iter()
        .map(|column| {
            // The plugin's reader answers a declared integer column through
            // `sqlite3_column_int`/`sqlite3_column_int64` (`SQLiteGenericTableHandler.cs`
            // 219 over System.Data.SQLite's declared-type conversion); the
            // cast gives the same numeric-prefix, truncation and saturation
            // answers as that integer read, so the rendering happens here.
            // The integer casts are bounded by their type, so only the text
            // cells are measured and wrapped (Q577): the `CASE WHEN` answers
            // NULL once the row's own total passes `MAX_STORE_ROW_BYTES`, so
            // a refused row's oversized cells reach neither the driver nor a
            // Rust `String`, and the total column is the one
            // `read_bounded` checks before it decodes the row. A kept row's
            // values are the ones the pin reads.
            if spec.int_columns.contains(column) || spec.bigint_columns.contains(column) {
                format!("CAST(`{column}` AS INTEGER) AS `{column}`")
            } else {
                format!(
                    "CASE WHEN ({total}) <= {MAX_STORE_ROW_BYTES} THEN CAST(`{column}` AS TEXT) END AS `{column}`"
                )
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{columns}, ({total}) AS {TEXT_BYTES}")
}

/// The bytes of one row's text cells, as SQLite measures them: the sum of the
/// byte lengths of every cell the projection answers as text. The integer
/// casts are not measured; their reads are bounded `i64`s. Every table has at
/// least one text column, so the sum is never empty.
fn measured_bytes(spec: &Table) -> String {
    spec.columns
        .iter()
        .filter(|column| {
            !spec.int_columns.contains(column) && !spec.bigint_columns.contains(column)
        })
        .map(|column| format!("coalesce(length(CAST(`{column}` AS BLOB)), 0)"))
        .collect::<Vec<_>>()
        .join(" + ")
}

fn equality_terms(fields: &[&str]) -> String {
    fields
        .iter()
        .map(|field| format!("`{field}` = ?"))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// `GroupsBatch.Get` (182-188): the ids as `UUID.ToString()` text,
/// deduplicated in first-occurrence order.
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

fn text(row: &SqliteRow, column: &str) -> Result<String, StoreError> {
    let value: Option<String> = row
        .try_get(column)
        .map_err(|error| StoreError::Row(error.to_string()))?;
    Ok(value.unwrap_or_default())
}

/// A declared integer column, read through the `CAST(col AS INTEGER)` the
/// projection gives it: `wrap` renders the `int(N)` answer the plugin's
/// `Int32` read wraps to, and without it the `bigint(20)` `Int64` that
/// saturated. SQL NULL stays the empty string.
fn integer_text(row: &SqliteRow, column: &str, wrap: bool) -> Result<String, StoreError> {
    let value: Option<i64> = row
        .try_get(column)
        .map_err(|error| StoreError::Row(error.to_string()))?;
    Ok(match value {
        Some(value) if wrap => (value as i32).to_string(),
        Some(value) => value.to_string(),
        None => String::new(),
    })
}

fn data_map(row: &SqliteRow, spec: &Table) -> Result<BTreeMap<String, String>, StoreError> {
    let mut map = BTreeMap::new();
    for column in spec.data_columns {
        let value = if spec.int_columns.contains(column) {
            integer_text(row, column, true)?
        } else if spec.bigint_columns.contains(column) {
            integer_text(row, column, false)?
        } else {
            text(row, column)?
        };
        map.insert((*column).to_string(), value);
    }
    Ok(map)
}

fn group_from_row(row: &SqliteRow) -> Result<GroupData, StoreError> {
    Ok(GroupData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        data: data_map(row, &GROUPS)?,
    })
}

fn membership_from_row(row: &SqliteRow) -> Result<MembershipData, StoreError> {
    Ok(MembershipData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        principal_id: text(row, "PrincipalID")?,
        data: data_map(row, &MEMBERSHIP)?,
    })
}

fn ban_from_row(row: &SqliteRow) -> Result<BanData, StoreError> {
    Ok(BanData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        principal_id: text(row, "PrincipalID")?,
        data: data_map(row, &BANS)?,
    })
}

fn role_from_row(row: &SqliteRow) -> Result<RoleData, StoreError> {
    Ok(RoleData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        role_id: omv_uuid(&text(row, "RoleID")?),
        data: data_map(row, &ROLES)?,
    })
}

fn role_membership_from_row(row: &SqliteRow) -> Result<RoleMembershipData, StoreError> {
    Ok(RoleMembershipData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        role_id: omv_uuid(&text(row, "RoleID")?),
        principal_id: text(row, "PrincipalID")?,
    })
}

fn principal_from_row(row: &SqliteRow) -> Result<PrincipalData, StoreError> {
    Ok(PrincipalData {
        principal_id: text(row, "PrincipalID")?,
        active_group_id: omv_uuid(&text(row, "ActiveGroupID")?),
    })
}

fn invitation_from_row(row: &SqliteRow) -> Result<InvitationData, StoreError> {
    Ok(InvitationData {
        invite_id: omv_uuid(&text(row, "InviteID")?),
        group_id: omv_uuid(&text(row, "GroupID")?),
        role_id: omv_uuid(&text(row, "RoleID")?),
        principal_id: text(row, "PrincipalID")?,
        data: data_map(row, &INVITES)?,
    })
}

fn notice_from_row(row: &SqliteRow) -> Result<NoticeData, StoreError> {
    Ok(NoticeData {
        group_id: omv_uuid(&text(row, "GroupID")?),
        notice_id: omv_uuid(&text(row, "NoticeID")?),
        data: data_map(row, &NOTICES)?,
    })
}

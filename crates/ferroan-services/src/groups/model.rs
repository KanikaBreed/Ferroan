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
// Copyright (c) 2025 Utopia Skye LLC
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Data/IGroupsData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGroupsData.cs
//   Source/OpenSim.Data.Model/Core/OsGroupsGroup.cs, OsGroupsMembership.cs,
//   OsGroupsRole.cs, OsGroupsRolemembership.cs, OsGroupsPrincipal.cs,
//   OsGroupsInvite.cs and OsGroupsNotice.cs, for the DTO shapes and the
//   column sets of the eight os_groups_Store tables
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The MPL-2.0 parts remain available under MPL-2.0 as part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT AND MPL-2.0

//! The groups store's rows and constants: the eight `IGroupsData` DTOs, the
//! column sets of the eight `os_groups_Store` version 2 tables, the `LIKE`
//! escape of `SQLiteGroupsData.EscapeLike` and `GroupsBatch.Size`.
//!
//! The column lists follow the `os_groups_Store` SQLite migration at the pin
//! (`fixtures/db/sqlite/os_groups_Store.db` materialises it) and the seven
//! `OsGroups*.cs` records, which carry the same columns. `data_columns` are
//! the columns a DTO's `Data` dictionary carries: every column except the
//! declared fields, in table order, because that is the order
//! `SQLiteGenericTableHandler.CheckColumnNames` fills `Data` in.

use std::collections::BTreeMap;

use uuid::Uuid;

/// The `[Groups] Realm` default (`GroupsServiceBase.cs` 43, the `[Groups]`
/// override at 68). Each table is the realm plus the suffix its
/// `SqliteGroupsHandler` was built with (`SQLiteGroupsData.cs` 55-62).
pub const DEFAULT_REALM: &str = "os_groups";

/// `GroupsBatch.Size` (`IGroupsData.cs` 180): how many keys one lookup
/// statement carries, after `Distinct()` and before `Chunk()` (185).
pub const BATCH_SIZE: usize = 500;

/// The 14 days `DeleteOldInvites` and `DeleteOldNotices` keep rows
/// (`SQLiteGroupsData.cs` 164 and 177-179).
pub const OLD_ROWS_SECONDS: i64 = 14 * 24 * 60 * 60;

/// One of the eight tables. `columns` is every column in the migration's
/// order; `data_columns` is the `Data` dictionary's share of it; the two
/// integer lists name the columns the plugin's reader converts through the
/// declared type before `ToString()` (`SQLiteGenericTableHandler.cs` 219):
/// an `int(N)` column answers the `Int32` it wraps to, and a `bigint(20)`
/// column the saturating `Int64`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    /// The realm suffix: `os_groups` plus this is the table name.
    pub suffix: &'static str,
    /// Every column, in the migration's order.
    pub columns: &'static [&'static str],
    /// The columns the DTO's `Data` carries, in the same order.
    pub data_columns: &'static [&'static str],
    /// The `int(N)` columns, in the migration's order. The invites'
    /// `TMStamp` is not one: it is `timestamp`-declared, which the plugin
    /// converts to a `DateTime` and throws on, a divergence
    /// `docs/found/Q33a.md` records.
    pub int_columns: &'static [&'static str],
    /// The `bigint(20)` columns, rendered as `Int64` without wrapping.
    pub bigint_columns: &'static [&'static str],
}

/// `m_Groups`: `os_groups_groups`, the table whose handler also runs the
/// migration (`SQLiteGroupsData.cs` 54-55).
pub const GROUPS: Table = Table {
    suffix: "_groups",
    columns: &[
        "GroupID",
        "Location",
        "Name",
        "Charter",
        "InsigniaID",
        "FounderID",
        "MembershipFee",
        "OpenEnrollment",
        "ShowInList",
        "AllowPublish",
        "MaturePublish",
        "OwnerRoleID",
    ],
    data_columns: &[
        "Location",
        "Name",
        "Charter",
        "InsigniaID",
        "FounderID",
        "MembershipFee",
        "OpenEnrollment",
        "ShowInList",
        "AllowPublish",
        "MaturePublish",
        "OwnerRoleID",
    ],
    int_columns: &[
        "MembershipFee",
        "ShowInList",
        "AllowPublish",
        "MaturePublish",
    ],
    bigint_columns: &[],
};

/// `m_Membership`: `os_groups_membership`.
pub const MEMBERSHIP: Table = Table {
    suffix: "_membership",
    columns: &[
        "GroupID",
        "PrincipalID",
        "SelectedRoleID",
        "Contribution",
        "ListInProfile",
        "AcceptNotices",
        "AccessToken",
    ],
    data_columns: &[
        "SelectedRoleID",
        "Contribution",
        "ListInProfile",
        "AcceptNotices",
        "AccessToken",
    ],
    int_columns: &["Contribution", "ListInProfile", "AcceptNotices"],
    bigint_columns: &[],
};

/// `m_Roles`: `os_groups_roles`.
pub const ROLES: Table = Table {
    suffix: "_roles",
    columns: &[
        "GroupID",
        "RoleID",
        "Name",
        "Description",
        "Title",
        "Powers",
    ],
    data_columns: &["Name", "Description", "Title", "Powers"],
    int_columns: &[],
    bigint_columns: &["Powers"],
};

/// `m_RoleMembership`: `os_groups_rolemembership`. `RoleMembershipData` has
/// no `Data` field, so every column is declared.
pub const ROLEMEMBERSHIP: Table = Table {
    suffix: "_rolemembership",
    columns: &["GroupID", "RoleID", "PrincipalID"],
    data_columns: &[],
    int_columns: &[],
    bigint_columns: &[],
};

/// `m_Invites`: `os_groups_invites`. `TMStamp` keeps the column's
/// `CURRENT_TIMESTAMP` (UTC text) when `Data` does not carry it
/// (`SQLiteGroupsData.cs` 163).
pub const INVITES: Table = Table {
    suffix: "_invites",
    columns: &["InviteID", "GroupID", "RoleID", "PrincipalID", "TMStamp"],
    data_columns: &["TMStamp"],
    int_columns: &[],
    bigint_columns: &[],
};

/// `m_Notices`: `os_groups_notices`. `TMStamp` is a Unix time the service
/// writes (`SQLiteGroupsData.cs` 176).
pub const NOTICES: Table = Table {
    suffix: "_notices",
    columns: &[
        "GroupID",
        "NoticeID",
        "TMStamp",
        "FromName",
        "Subject",
        "Message",
        "HasAttachment",
        "AttachmentType",
        "AttachmentName",
        "AttachmentItemID",
        "AttachmentOwnerID",
    ],
    data_columns: &[
        "TMStamp",
        "FromName",
        "Subject",
        "Message",
        "HasAttachment",
        "AttachmentType",
        "AttachmentName",
        "AttachmentItemID",
        "AttachmentOwnerID",
    ],
    int_columns: &["TMStamp", "HasAttachment", "AttachmentType"],
    bigint_columns: &[],
};

/// `m_Principals`: `os_groups_principals`. `PrincipalData` has no `Data`
/// field.
pub const PRINCIPALS: Table = Table {
    suffix: "_principals",
    columns: &["PrincipalID", "ActiveGroupID"],
    data_columns: &[],
    int_columns: &[],
    bigint_columns: &[],
};

/// `m_Bans`: `os_groups_bans` (GroupAPIv1). `Data["BanTime"]` is when, in
/// Unix seconds (`IGroupsData.cs` 45).
pub const BANS: Table = Table {
    suffix: "_bans",
    columns: &["GroupID", "PrincipalID", "BanTime"],
    data_columns: &["BanTime"],
    int_columns: &["BanTime"],
    bigint_columns: &[],
};

/// The eight tables in `SQLiteGroupsData`'s constructor order.
pub const TABLES: [Table; 8] = [
    GROUPS,
    MEMBERSHIP,
    ROLES,
    ROLEMEMBERSHIP,
    INVITES,
    NOTICES,
    PRINCIPALS,
    BANS,
];

/// `GroupData` (`IGroupsData.cs` 32-36): `GroupID` plus the `Data`
/// dictionary of the other group columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupData {
    pub group_id: Uuid,
    pub data: BTreeMap<String, String>,
}

/// `MembershipData` (`IGroupsData.cs` 38-43).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipData {
    pub group_id: Uuid,
    pub principal_id: String,
    pub data: BTreeMap<String, String>,
}

/// `BanData` (`IGroupsData.cs` 45-51).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BanData {
    pub group_id: Uuid,
    pub principal_id: String,
    pub data: BTreeMap<String, String>,
}

/// `RoleData` (`IGroupsData.cs` 53-58).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleData {
    pub group_id: Uuid,
    pub role_id: Uuid,
    pub data: BTreeMap<String, String>,
}

/// `RoleMembershipData` (`IGroupsData.cs` 60-65): no `Data` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleMembershipData {
    pub group_id: Uuid,
    pub role_id: Uuid,
    pub principal_id: String,
}

/// `PrincipalData` (`IGroupsData.cs` 67-71): no `Data` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrincipalData {
    pub principal_id: String,
    pub active_group_id: Uuid,
}

/// `InvitationData` (`IGroupsData.cs` 73-80).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitationData {
    pub invite_id: Uuid,
    pub group_id: Uuid,
    pub role_id: Uuid,
    pub principal_id: String,
    pub data: BTreeMap<String, String>,
}

/// `NoticeData` (`IGroupsData.cs` 82-87).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeData {
    pub group_id: Uuid,
    pub notice_id: Uuid,
    pub data: BTreeMap<String, String>,
}

/// OpenMetaverse `UUID.TryParse`, as `SQLiteGenericTableHandler.DoQuery`
/// applies it to a read `GroupID`, `RoleID`, `InviteID`, `NoticeID` or
/// `ActiveGroupID`: dashed or compact hex, with ASCII space padding; a tab,
/// braces, parentheses and `urn:uuid:` fail, and the result is nil
/// (`SQLiteGenericTableHandler.cs` 194-200 starts from `UUID.Zero`). The
/// same semantics as `ferroan_scene::omv_uuid`, which this crate cannot
/// reach; probed against the pin's `UtopiaSkye.OpenMetaverse` 1.2.9 on
/// .NET 10 over fifteen spellings, all answering alike.
///
/// This is **not** the acceptance of OpenMetaverse's `UUID(string)`
/// constructor, the other of the two ways OpenMetaverse turns a text into an
/// id: see [`omv_uuid_ctor`]. The constructor reads a leading id out of a
/// longer text and ignores the rest, so the two disagree on every text that
/// carries a valid id followed by something else.
pub fn omv_uuid(text: &str) -> Uuid {
    omv_uuid_parsed(text).unwrap_or_else(Uuid::nil)
}

/// The same parse, answering whether it succeeded.
///
/// `PGSQLXInventoryData.MoveItem` (132-135) and `MoveFolder` (247-251) test
/// `UUID.TryParse` and answer false without writing when it fails, so the
/// caller has to tell a failure apart from an id that parsed to the zero UUID,
/// which is one the pin accepts and stores. [`omv_uuid`] cannot: both come back
/// nil. The PostgreSQL inventory store is the first caller that needs the
/// difference, and the rule stays in [`parse_uuid_strict`] so the two cannot
/// drift.
pub fn omv_uuid_parsed(text: &str) -> Option<Uuid> {
    parse_uuid_strict(text).ok()
}

/// `UUID.TryParse`'s acceptance as a `Result`, and the one place that acceptance
/// is written: [`omv_uuid`] and [`omv_uuid_parsed`] both answer with it, and a
/// text one answers as nil this refuses. The store reads its id columns with
/// [`omv_uuid`], and so does [`super::rules::owner_role_of`], which mirrors
/// `GroupRules.OwnerRoleOf` (`GroupRules.cs` 153-158) and its `UUID.TryParse`
/// call at 155; neither names this function, so the `Result` form is what a
/// caller that must tell a refusal apart from a nil id takes.
pub fn parse_uuid_strict(text: &str) -> Result<Uuid, ()> {
    let text = text.trim_matches(' ');
    if matches!(text.len(), 32 | 36)
        && let Ok(id) = Uuid::parse_str(text)
    {
        return Ok(id);
    }
    Err(())
}

/// OpenMetaverse's `UUID(string)` constructor, the acceptance every id in a
/// request and every id a record conversion reads out of a stored column gets:
/// `GroupsServiceRobustConnector.cs` 309, 400, 454, 541, 588, 621, 684, 870
/// and 880 build the nine reads' ids with it, and `GroupsService.cs` 346, 789,
/// 800, 803, 1172, 1175, 1179 and 1209 build `SelectedRoleID`, `FounderID`,
/// `InsigniaID`, `OwnerRoleID` and `AttachmentItemID` with it. A text it
/// refuses throws, and the connector's `Dispatch` catches that and answers the
/// failure document.
///
/// The constructor skips any number of leading U+0020 spaces, then reads the
/// first 36 characters as a dashed id or the first 32 as compact hex and
/// **ignores whatever follows**; [`omv_uuid`] requires the whole text to be
/// exactly one of those two lengths. So the constructor's acceptance is the
/// `TryParse` one widened on the right, and the two are probed apart because
/// they are not the same rule.
///
/// Probed on the pin's `UtopiaSkye.OpenMetaverse.Types` 1.2.9 (`lib/net10.0`)
/// under .NET 10.0.114 over 78 spellings, both entry points side by side, and
/// this function answers as the constructor does on every one. The cases below
/// are all in that probe:
///
/// - Constructed, where `TryParse` answers nil: a dashed or a compact id with
///   any tail at all — `…00000000000ax`, `…00000000000a\n`, `…\r\n`, `…\t`,
///   `…\0`, `…zzzz`, `…00000000000a;http://grid/;Name` (the Hypergrid UUI
///   form), `…00000000000a00000000-0000-4000-8000-00000000000a`, and the
///   compact `0000000000004000800000000000000a` likewise.
/// - Refused by both, because neither branch can start: a leading tab,
///   newline, CR, VT, FF, NBSP, EM SPACE or IDEOGRAPHIC SPACE; braces;
///   parentheses; `urn:uuid:`; a leading `+`; a text of fewer than 32
///   characters; a dashed text of 33 to 35 characters; a non-hex digit inside
///   the first 32; and a dash inside the first 32 at any position other than
///   8, 13, 18 and 23.
/// - Accepted by both: the dashed and the compact spelling, either case, and
///   ASCII space padding on either side.
pub fn omv_uuid_ctor(text: &str) -> Result<Uuid, ()> {
    // Only U+0020 is skipped: a leading tab, newline or any other space throws
    // in the probe, so this is not `trim_start` and not `char::is_whitespace`.
    let text = text.trim_start_matches(' ');
    let bytes = text.as_bytes();
    if dashed_prefix(bytes) {
        // `dashed_prefix` proved bytes 0..36 are ASCII, so the slice is one.
        let head = std::str::from_utf8(&bytes[..36]).map_err(|_| ())?;
        return Uuid::parse_str(head).map_err(|_| ());
    }
    if bytes.len() >= 32 && bytes[..32].iter().all(u8::is_ascii_hexdigit) {
        let head = std::str::from_utf8(&bytes[..32]).map_err(|_| ())?;
        return Uuid::parse_str(head).map_err(|_| ());
    }
    Err(())
}

/// Whether the first 36 bytes are the dashed spelling: a dash at 8, 13, 18 and
/// 23 and a hex digit everywhere else among them. A dash anywhere else, or a
/// non-hex digit anywhere among the 36, fails, which is what makes the
/// constructor's dashed branch and its compact branch disjoint: the dashed id
/// has dashes in its first 32 bytes, so no text can take both.
fn dashed_prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 36
        && bytes
            .iter()
            .take(36)
            .enumerate()
            .all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => *byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            })
}

/// `UInt64.TryParse` and `UInt64.Parse` of a stored `Powers` text, which is
/// what `GroupRules.PowersOf` (`GroupRules.cs` 171) and `GroupsService` (716
/// and 1089) call. Both service paths read the same column through this one
/// function, so they cannot answer a spelling differently.
///
/// Probed on .NET 10.0.15 under the invariant and the en-US culture over
/// twenty-eight spellings, and every one agrees: a leading `+` is accepted, a
/// zero with any number of leading `-` zeros is accepted as 0, a negative
/// non-zero magnitude overflows, spaces and tabs trim on either side, and an
/// empty or blank text, `8.0`, `0x8`, `1_000`, `1,000`, `1e3`, `+ 8`, `- 0`
/// and a fullwidth digit all fail. Rust's `u64` parse agrees on all but the
/// signed zeros, which it rejects, so those are the branch below.
pub fn parse_u64(text: &str) -> Result<u64, ()> {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix('-')
        && !rest.is_empty()
        && rest.bytes().all(|byte| byte == b'0')
    {
        return Ok(0);
    }
    if trimmed.starts_with('-') || trimmed.is_empty() {
        return Err(());
    }
    trimmed.parse::<u64>().map_err(|_| ())
}

/// `SQLiteGroupsData.EscapeLike` (215): `\` doubles, and `%` and `_` take a
/// backslash, because `RetrieveGroups` escapes `LIKE` with `\` (80).
pub fn escape_like(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '\\' || ch == '%' || ch == '_' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The bound search pattern of `RetrieveGroups` (81): `"%" + EscapeLike(text)
/// + "%"`. The text is a parameter, never part of the statement.
pub fn search_pattern(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(2));
    out.push('%');
    out.push_str(&escape_like(text));
    out.push('%');
    out
}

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
// Copyright (c) 2026 Ferroan contributors
//
// Ported to Rust for Ferroan from
//   Addons/OpenSim.Addons.Groups/GroupsExtendedData.cs 101-535 (the seven
//   record-to-dictionary forms; the seven dictionary-to-record forms are the
//   writes, P1.10e, Q33e)
//   Addons/OpenSim.Addons.Groups/Remote/GroupsServiceRobustConnector.cs
//     549-553 (the two ban fields, which have no `GroupsDataUtils` form)
//   Source/OpenSim.Framework/GroupData.cs (the record classes and
//     structs the forms read and build: `GroupRecord`,
//     `GroupMembershipData`, `GroupMembersData`, `GroupRolesData`,
//     `GroupRoleMembersData`, `GroupBanData` and `GroupNoticeData`)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `GroupsDataUtils`' record forms: the `Dictionary<string, object>` each one
//! builds, as `BuildXmlResponse` renders it.

use ferroan_http::{Field, FieldMap};

use super::service::{
    BanRecord, FindHit, GroupRecord, MemberRecord, MembershipRecord, NoticeInfo, NoticeRecord,
    RoleMemberRecord, RoleRecord,
};

/// `GroupsDataUtils.Sanitize` (103-106): a null renders as the empty text. The
/// service records already hold `""` for one, so this is the identity here and
/// is named so the ported line stays visible.
fn sanitize(text: &str) -> String {
    text.to_string()
}

/// `GroupsDataUtils.GroupRecord(ExtendedGroupRecord)` (108-131).
pub fn group_record(record: &GroupRecord) -> FieldMap {
    FieldMap::from_iter([
        (
            "AllowPublish".to_string(),
            Field::Bool(record.allow_publish),
        ),
        ("Charter".to_string(), Field::Str(sanitize(&record.charter))),
        (
            "FounderID".to_string(),
            Field::Uuid(record.founder_id.to_string()),
        ),
        (
            "FounderUUI".to_string(),
            Field::Str(sanitize(&record.founder_uui)),
        ),
        (
            "GroupID".to_string(),
            Field::Uuid(record.group_id.to_string()),
        ),
        (
            "GroupName".to_string(),
            Field::Str(sanitize(&record.group_name)),
        ),
        // The record's picture is answered under the name the wire uses.
        (
            "InsigniaID".to_string(),
            Field::Uuid(record.group_picture.to_string()),
        ),
        (
            "MaturePublish".to_string(),
            Field::Bool(record.mature_publish),
        ),
        (
            "MembershipFee".to_string(),
            Field::Int(record.membership_fee),
        ),
        (
            "OpenEnrollment".to_string(),
            Field::Bool(record.open_enrollment),
        ),
        (
            "OwnerRoleID".to_string(),
            Field::Uuid(record.owner_role_id.to_string()),
        ),
        (
            "ServiceLocation".to_string(),
            Field::Str(sanitize(&record.service_location)),
        ),
        // The record's `ShowInList` is answered as `ShownInList`.
        ("ShownInList".to_string(), Field::Bool(record.show_in_list)),
        ("MemberCount".to_string(), Field::Int(record.member_count)),
        ("RoleCount".to_string(), Field::Int(record.role_count)),
    ])
}

/// `GroupsDataUtils.GroupMembershipData(ExtendedGroupMembershipData)` (195-221).
pub fn membership_record(record: &MembershipRecord) -> FieldMap {
    FieldMap::from_iter([
        (
            "AcceptNotices".to_string(),
            Field::Bool(record.accept_notices),
        ),
        (
            "AccessToken".to_string(),
            Field::Str(sanitize(&record.access_token)),
        ),
        ("Active".to_string(), Field::Bool(record.active)),
        (
            "ActiveRole".to_string(),
            Field::Uuid(record.active_role.to_string()),
        ),
        (
            "AllowPublish".to_string(),
            Field::Bool(record.allow_publish),
        ),
        ("Charter".to_string(), Field::Str(sanitize(&record.charter))),
        ("Contribution".to_string(), Field::Int(record.contribution)),
        (
            "FounderID".to_string(),
            Field::Uuid(record.founder_id.to_string()),
        ),
        (
            "GroupID".to_string(),
            Field::Uuid(record.group_id.to_string()),
        ),
        (
            "GroupName".to_string(),
            Field::Str(sanitize(&record.group_name)),
        ),
        (
            "GroupPicture".to_string(),
            Field::Uuid(record.group_picture.to_string()),
        ),
        // A `ulong`, so it is text and not an `Int`.
        (
            "GroupPowers".to_string(),
            Field::Str(record.group_powers.to_string()),
        ),
        (
            "GroupTitle".to_string(),
            Field::Str(sanitize(&record.group_title)),
        ),
        (
            "ListInProfile".to_string(),
            Field::Bool(record.list_in_profile),
        ),
        (
            "MaturePublish".to_string(),
            Field::Bool(record.mature_publish),
        ),
        (
            "MembershipFee".to_string(),
            Field::Int(record.membership_fee),
        ),
        (
            "OpenEnrollment".to_string(),
            Field::Bool(record.open_enrollment),
        ),
        ("ShowInList".to_string(), Field::Bool(record.show_in_list)),
    ])
}

/// `GroupsDataUtils.GroupMembersData(ExtendedGroupMembersData)` (295-310).
pub fn members_record(record: &MemberRecord) -> FieldMap {
    FieldMap::from_iter([
        (
            "AcceptNotices".to_string(),
            Field::Bool(record.accept_notices),
        ),
        (
            "AccessToken".to_string(),
            Field::Str(sanitize(&record.access_token)),
        ),
        // The extended member's `AgentID` is a string, not a `UUID`.
        (
            "AgentID".to_string(),
            Field::Str(sanitize(&record.agent_id)),
        ),
        (
            "AgentPowers".to_string(),
            Field::Str(record.agent_powers.to_string()),
        ),
        ("Contribution".to_string(), Field::Int(record.contribution)),
        ("IsOwner".to_string(), Field::Bool(record.is_owner)),
        (
            "ListInProfile".to_string(),
            Field::Bool(record.list_in_profile),
        ),
        (
            "OnlineStatus".to_string(),
            Field::Str(sanitize(&record.online_status)),
        ),
        ("Title".to_string(), Field::Str(sanitize(&record.title))),
    ])
}

/// `GroupsDataUtils.GroupRolesData(GroupRolesData)` (357-369).
pub fn roles_record(record: &RoleRecord) -> FieldMap {
    FieldMap::from_iter([
        (
            "Description".to_string(),
            Field::Str(sanitize(&record.description)),
        ),
        ("Members".to_string(), Field::Int(record.members)),
        ("Name".to_string(), Field::Str(sanitize(&record.name))),
        ("Powers".to_string(), Field::Str(record.powers.to_string())),
        (
            "RoleID".to_string(),
            Field::Uuid(record.role_id.to_string()),
        ),
        ("Title".to_string(), Field::Str(sanitize(&record.title))),
    ])
}

/// `GroupsDataUtils.GroupRoleMembersData(ExtendedGroupRoleMembersData)`
/// (405-412). `MemberID` is assigned without a `ToString`, as it already is a
/// string.
pub fn role_members_record(record: &RoleMemberRecord) -> FieldMap {
    FieldMap::from_iter([
        (
            "RoleID".to_string(),
            Field::Uuid(record.role_id.to_string()),
        ),
        ("MemberID".to_string(), Field::Str(record.member_id.clone())),
    ])
}

/// `GroupsDataUtils.GroupNoticeData(ExtendedGroupNoticeData)` (454-469).
pub fn notice_record(record: &NoticeRecord) -> FieldMap {
    FieldMap::from_iter([
        (
            "NoticeID".to_string(),
            Field::Uuid(record.notice_id.to_string()),
        ),
        // A `uint`, so it is text and not an `Int`.
        (
            "Timestamp".to_string(),
            Field::Str(record.timestamp.to_string()),
        ),
        (
            "FromName".to_string(),
            Field::Str(sanitize(&record.from_name)),
        ),
        ("Subject".to_string(), Field::Str(sanitize(&record.subject))),
        (
            "HasAttachment".to_string(),
            Field::Bool(record.has_attachment),
        ),
        (
            "AttachmentItemID".to_string(),
            Field::Uuid(record.attachment_item_id.to_string()),
        ),
        (
            "AttachmentName".to_string(),
            Field::Str(sanitize(&record.attachment_name)),
        ),
        (
            "AttachmentType".to_string(),
            Field::Int(i32::from(record.attachment_type)),
        ),
        (
            "AttachmentOwnerID".to_string(),
            Field::Str(sanitize(&record.attachment_owner_id)),
        ),
    ])
}

/// `GroupsDataUtils.GroupNoticeInfo(GroupNoticeInfo)` (491-499): the notice
/// record, then the two fields it adds.
pub fn notice_info(info: &NoticeInfo) -> FieldMap {
    let mut fields = notice_record(&info.record);
    fields.insert(
        "GroupID".to_string(),
        Field::Uuid(info.group_id.to_string()),
    );
    fields.insert("Message".to_string(), Field::Str(sanitize(&info.message)));
    fields
}

/// `GroupsDataUtils.DirGroupsReplyData(DirGroupsReplyData)` (512-522).
/// `SearchOrder` is the C# `float` default `0f`, which renders as `0`;
/// `FindGroups` never assigns it.
pub fn find_hit(hit: &FindHit) -> FieldMap {
    FieldMap::from_iter([
        ("GroupID".to_string(), Field::Uuid(hit.group_id.to_string())),
        ("Name".to_string(), Field::Str(hit.group_name.clone())),
        ("NMembers".to_string(), Field::Int(hit.members)),
        ("SearchOrder".to_string(), Field::Str("0".to_string())),
    ])
}

/// The two ban fields of `HandleGetBans`
/// (`GroupsServiceRobustConnector.cs` 549-553), which have no
/// `GroupsDataUtils` form of their own.
pub fn ban_record(record: &BanRecord) -> FieldMap {
    FieldMap::from_iter([
        ("AgentID".to_string(), Field::Str(record.agent_id.clone())),
        ("BanTime".to_string(), Field::Str(record.ban_time.clone())),
    ])
}

/// `dict["m-" + i++]`, the numbering of `HandleGetMembership` 433 and
/// `HandleGetGroupMembers` 468. The prefix carries the dash, as the C# literal
/// does: `"m-"`, `"b-"`, `"r-"`, `"rm-"` and `"n-"`.
pub fn numbered(prefix: &str, index: usize) -> String {
    format!("{prefix}{index}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key order is the order the C# inserts them in, which is also
    /// alphabetical for every record form except `GroupNoticeInfo` and
    /// `GroupRecord`'s two renamed fields. `IndexMap` keeps insertion order,
    /// and `BuildXmlData` walks the dictionary in it.
    #[test]
    fn the_record_forms_keep_the_pins_key_order() {
        let record = GroupRecord {
            allow_publish: true,
            charter: "c".into(),
            founder_id: uuid::Uuid::nil(),
            founder_uui: String::new(),
            group_id: uuid::Uuid::nil(),
            group_name: "n".into(),
            group_picture: uuid::Uuid::nil(),
            mature_publish: false,
            membership_fee: 0,
            open_enrollment: true,
            owner_role_id: uuid::Uuid::nil(),
            service_location: String::new(),
            show_in_list: false,
            member_count: 1,
            role_count: 3,
        };
        let fields = group_record(&record);
        let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "AllowPublish",
                "Charter",
                "FounderID",
                "FounderUUI",
                "GroupID",
                "GroupName",
                "InsigniaID",
                "MaturePublish",
                "MembershipFee",
                "OpenEnrollment",
                "OwnerRoleID",
                "ServiceLocation",
                "ShownInList",
                "MemberCount",
                "RoleCount",
            ]
        );
        let rendered = ferroan_http::build_xml_response(&fields).expect("xml");
        assert!(rendered.starts_with("<?xml version=\"1.0\"?><ServerResponse>"));
        assert!(rendered.contains("<AllowPublish>True</AllowPublish>"));
        assert!(rendered.contains("<ShownInList>False</ShownInList>"));
        assert!(rendered.contains("<MembershipFee>0</MembershipFee>"));
    }

    /// `GroupNoticeInfo` appends after the notice record, so `GroupID` and
    /// `Message` come last and are not alphabetical.
    #[test]
    fn the_notice_info_appends_its_two_fields() {
        let info = NoticeInfo {
            record: NoticeRecord {
                notice_id: uuid::Uuid::nil(),
                timestamp: 7,
                from_name: "f".into(),
                subject: "s".into(),
                has_attachment: false,
                attachment_item_id: uuid::Uuid::nil(),
                attachment_name: String::new(),
                attachment_type: 0,
                attachment_owner_id: String::new(),
            },
            group_id: uuid::Uuid::nil(),
            message: "m".into(),
        };
        let fields = notice_info(&info);
        let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
        assert_eq!(
            &keys[keys.len() - 2..],
            ["GroupID", "Message"],
            "the two added fields come after the nine of the notice record"
        );
        assert_eq!(keys.len(), 11);
    }

    #[test]
    fn the_numbering_matches_the_handler() {
        assert_eq!(numbered("m-", 0), "m-0");
        assert_eq!(numbered("rm-", 12), "rm-12");
        assert_eq!(numbered("b-", 3), "b-3");
    }
}

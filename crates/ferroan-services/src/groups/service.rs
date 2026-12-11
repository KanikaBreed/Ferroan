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
//   Addons/OpenSim.Addons.Groups/Service/GroupsService.cs
//     250-300, 302-383, 466-482, 699-724, 748-843, 897-922,
//     1074-1097, 1099-1136, 1164-1186, 1188-1216, 1269-1277
//   Addons/OpenSim.Addons.Groups/Service/GroupRules.cs
//   Source/OpenSim.Framework/GroupData.cs (the record structs the seven
//     read types mirror: `GroupRecord`, `GroupMembershipData`,
//     `GroupMembersData`, `GroupRolesData`, `GroupRoleMembersData`,
//     `GroupBanData` and `GroupNoticeData`)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The Groups V2 service reads: `GroupsService`'s read half over the store.
//!
//! Every method here follows one named C# method and answers what it answers.
//! Where the C# throws — a `new UUID(string)` on text that is not an id, an
//! `Int32.Parse` on text that is not a number, a `Data["Key"]` the row does not
//! carry — this answers [`GroupsError::Row`], because
//! `GroupsServiceRobustConnector.Dispatch` catches the exception and answers
//! the failure document (`GroupsServiceRobustConnector.cs` 245-250). The
//! handler turns either kind of error into that document.
//!
//! The writes (`CreateGroup`, `AddAgentToGroup`, `PutRole`, `Ban`, …) are
//! P1.10e, Q33e, and are not here.

use std::collections::BTreeMap;

use uuid::Uuid;

use super::model::{
    BanData, GroupData, MembershipData, NoticeData, RoleData, RoleMembershipData, omv_uuid_ctor,
    parse_u64,
};
use super::rules::{self, MEMBER_VISIBLE, owner_role_of, powers_of};
use super::store::{GroupsStore, StoreError};
use crate::dotnet;
use crate::griduser::{GridUser, GridUserStore};

/// `groups.reply-rows`: rows in one groups reply. The pin has no cap.
pub const REPLY_ROWS: usize = 4096;

/// `UUID.Zero.ToString()`, which `GetGroupMembers` 328 compares the requester
/// with to decide whether to check visibility.
const ZERO_AGENT: &str = "00000000-0000-0000-0000-000000000000";

/// What a Groups V2 read can fail on: a store error, a grid-user store error,
/// or a row the pin's own code would have thrown on.
#[derive(Debug, thiserror::Error)]
pub enum GroupsError {
    #[error("groups store: {0}")]
    Store(#[from] StoreError),
    #[error("grid user store: {0}")]
    GridUser(#[from] crate::griduser::StoreError),
    #[error("groups reply: {0}")]
    Row(String),
}

/// `ExtendedGroupRecord` as `_GroupDataToRecord` (1164-1186) builds it.
/// `founder_uui` is always empty: nothing in the read path assigns it, and
/// `GroupsDataUtils.GroupRecord` renders the null as `""`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRecord {
    pub allow_publish: bool,
    pub charter: String,
    pub founder_id: Uuid,
    pub founder_uui: String,
    pub group_id: Uuid,
    pub group_name: String,
    pub group_picture: Uuid,
    pub mature_publish: bool,
    pub membership_fee: i32,
    pub open_enrollment: bool,
    pub owner_role_id: Uuid,
    pub service_location: String,
    pub show_in_list: bool,
    pub member_count: i32,
    pub role_count: i32,
}

/// `ExtendedGroupMembershipData` as `MembershipOf` (783-815) builds it.
/// `group_title` is empty when the selected role is not among the group's
/// roles, because the C# assigns it only inside that branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipRecord {
    pub accept_notices: bool,
    pub access_token: String,
    pub active: bool,
    pub active_role: Uuid,
    pub allow_publish: bool,
    pub charter: String,
    pub contribution: i32,
    pub founder_id: Uuid,
    pub group_id: Uuid,
    pub group_name: String,
    pub group_picture: Uuid,
    pub group_powers: u64,
    pub group_title: String,
    pub list_in_profile: bool,
    pub mature_publish: bool,
    pub membership_fee: i32,
    pub open_enrollment: bool,
    pub show_in_list: bool,
}

/// `ExtendedGroupMembersData` as `GetGroupMembers` (339-377) builds it.
/// `access_token` is always empty: that method never assigns it.
/// `online_status` and `title` are empty when the grid-user store has no row
/// for the member, or the role the member selected is not a visible one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRecord {
    pub accept_notices: bool,
    pub access_token: String,
    pub agent_id: String,
    pub agent_powers: u64,
    pub contribution: i32,
    pub is_owner: bool,
    pub list_in_profile: bool,
    pub online_status: String,
    pub title: String,
}

/// `GroupRolesData`. `_GetGroupRoles` (1074-1097) fills all six fields;
/// `GetAgentGroupRoles` (699-724) fills four and leaves `description` empty
/// and `members` zero, as the C# struct's defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleRecord {
    pub description: String,
    pub members: i32,
    pub name: String,
    pub powers: u64,
    pub role_id: Uuid,
    pub title: String,
}

/// `ExtendedGroupRoleMembersData` as `_GetGroupRoleMembers` (1099-1136) builds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleMemberRecord {
    pub role_id: Uuid,
    pub member_id: String,
}

/// `ExtendedGroupNoticeData` as `_NoticeDataToData` (1198-1216) builds it. The
/// four attachment fields keep their defaults unless the notice has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeRecord {
    pub notice_id: Uuid,
    pub timestamp: u32,
    pub from_name: String,
    pub subject: String,
    pub has_attachment: bool,
    pub attachment_item_id: Uuid,
    pub attachment_name: String,
    pub attachment_type: u8,
    pub attachment_owner_id: String,
}

/// `GroupNoticeInfo`: the notice record plus the two fields
/// `_NoticeDataToInfo` (1188-1196) adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeInfo {
    pub record: NoticeRecord,
    pub group_id: Uuid,
    pub message: String,
}

/// `DirGroupsReplyData` as `FindGroups` (264-300) builds it. `search_order` is
/// never assigned, so it is always the C# default `0f`, which renders as `0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindHit {
    pub group_id: Uuid,
    pub group_name: String,
    pub members: i32,
}

/// The two ban fields `HandleGetBans` (`GroupsServiceRobustConnector.cs`
/// 549-553) reads out of a `BanData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BanRecord {
    pub agent_id: String,
    pub ban_time: String,
}

impl BanData {
    /// `b.Data.TryGetValue("BanTime", out t) ? t : "0"` (552).
    pub fn record(&self) -> BanRecord {
        BanRecord {
            agent_id: self.principal_id.clone(),
            ban_time: self
                .data
                .get("BanTime")
                .cloned()
                .unwrap_or_else(|| "0".to_string()),
        }
    }
}

/// The Groups V2 service: the groups store and the grid-user store
/// `GetGroupMembers` reads online status from (`GroupsServiceBase.cs` 36-37,
/// 84-90). The connector loads its own `IGridUserData` plugin instance, so
/// this is a second pool over the same database, as in Robust.
pub struct GroupsService {
    store: GroupsStore,
    griduser: GridUserStore,
    groups_closer: ferroan_db::PoolCloser,
    user_closer: ferroan_db::PoolCloser,
}

impl GroupsService {
    pub fn new(store: GroupsStore, griduser: GridUserStore) -> Self {
        let groups_closer = store.closer();
        let user_closer = griduser.closer();
        Self {
            store,
            griduser,
            groups_closer,
            user_closer,
        }
    }

    /// Close both pools this service opened. A test that opens a temporary
    /// database leaves no handle behind, which Windows removal needs
    /// (docs/TESTING.md). Closing a pool twice is harmless: the second close
    /// waits for a pool that already holds no connection.
    pub async fn close(&self) {
        self.groups_closer.clone().close().await;
        self.user_closer.clone().close().await;
    }

    pub fn store(&self) -> &GroupsStore {
        &self.store
    }

    /// The groups pool's occupancy, for the Robust status readout. The
    /// grid-user pool this service opens is reported by the `GridUserService`
    /// entry when that service is mounted, and is not counted here.
    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.store.pool_occupancy()
    }

    /// `GetGroupRecord(RequestingAgentID, GroupID)` (250-255).
    pub async fn group_by_id(&self, group_id: Uuid) -> Result<Option<GroupRecord>, GroupsError> {
        let data = self.store.retrieve_group(group_id).await?;
        self.group_record(data).await
    }

    /// `GetGroupRecord(RequestingAgentID, GroupName)` (257-262).
    pub async fn group_by_name(&self, name: &str) -> Result<Option<GroupRecord>, GroupsError> {
        let data = self.store.retrieve_group_by_name(name).await?;
        self.group_record(data).await
    }

    /// `_GroupDataToRecord` (1164-1186), including its `MemberCount` and
    /// `RoleCount` reads.
    async fn group_record(
        &self,
        data: Option<GroupData>,
    ) -> Result<Option<GroupRecord>, GroupsError> {
        let Some(data) = data else { return Ok(None) };
        let group_id = data.group_id;
        Ok(Some(GroupRecord {
            allow_publish: flag(&data.data, "AllowPublish")?,
            charter: text(&data.data, "Charter")?.to_string(),
            founder_id: uuid(&data.data, "FounderID")?,
            founder_uui: String::new(),
            group_id,
            group_name: text(&data.data, "Name")?.to_string(),
            group_picture: uuid(&data.data, "InsigniaID")?,
            mature_publish: flag(&data.data, "MaturePublish")?,
            membership_fee: int32(&data.data, "MembershipFee")?,
            open_enrollment: flag(&data.data, "OpenEnrollment")?,
            owner_role_id: uuid(&data.data, "OwnerRoleID")?,
            service_location: text(&data.data, "Location")?.to_string(),
            show_in_list: flag(&data.data, "ShowInList")?,
            member_count: count(self.store.member_count(group_id).await?)?,
            role_count: count(self.store.role_count(group_id).await?)?,
        }))
    }

    /// `FindGroups` (264-300): the listed groups whose text matches, minus the
    /// proxies and the groups with no member, and minus a row with no `Name`.
    pub async fn find_groups(&self, search: &str) -> Result<Vec<FindHit>, GroupsError> {
        let rows = bound(self.store.retrieve_groups(search).await?, "find-groups")?;
        let mut hits = Vec::new();
        for data in rows {
            // Don't list group proxies.
            if data
                .data
                .get("Location")
                .is_some_and(|text| !text.is_empty())
            {
                continue;
            }
            let members = count(self.store.member_count(data.group_id).await?)?;
            if members == 0 {
                continue;
            }
            let Some(name) = data.data.get("Name") else {
                tracing::debug!("[Groups]: Key Name not found");
                continue;
            };
            hits.push(FindHit {
                group_id: data.group_id,
                group_name: name.clone(),
                members,
            });
        }
        bound_rows(hits.len(), "find-groups")?;
        Ok(hits)
    }

    /// `GetGroupMembers` (302-380): a fixed number of statements whatever the
    /// group's size, with the visibility filter an outsider's request gets.
    pub async fn group_members(
        &self,
        requesting_agent_id: &str,
        group_id: Uuid,
    ) -> Result<Vec<MemberRecord>, GroupsError> {
        let Some(group) = self.store.retrieve_group(group_id).await? else {
            return Ok(Vec::new());
        };
        let roles = self.store.retrieve_roles(group_id).await?;
        // `RetrieveRoles` answering null means something is wrong with this
        // group; the Ferroan store answers an empty set instead, which the
        // membership read below refuses the same way.
        let members = bound(
            self.store.retrieve_members(group_id).await?,
            "group-members",
        )?;
        if members.is_empty() {
            return Ok(Vec::new());
        }

        // The owners role is the one the group names, whatever its stored powers.
        let owner_role_id = owner_role_of(Some(&group));
        let all_roles: Vec<RoleData> = roles.clone();

        // Check visibility? When we don't want to check visibility, we pass it
        // "all" as the requestingAgentID. A requester outside the group sees
        // only the titles of roles whose members are visible.
        let check_visibility = requesting_agent_id != ZERO_AGENT;
        let mut visible = roles;
        if check_visibility
            && !members
                .iter()
                .any(|row| same_principal(&row.principal_id, requesting_agent_id))
        {
            visible = retain_visible(visible)?;
        }

        // `ToLookup(r => r.PrincipalID, StringComparer.OrdinalIgnoreCase)`, whose
        // key is `id_key` below and not Rust's Unicode `to_lowercase`: the two
        // disagree on a principal id outside ASCII, and the pin's comparer does
        // not fold the pairs Unicode folding would merge.
        let mut held_by: BTreeMap<String, Vec<RoleMembershipData>> = BTreeMap::new();
        for entry in self.store.retrieve_roles_members(group_id).await? {
            held_by
                .entry(id_key(&entry.principal_id))
                .or_default()
                .push(entry);
        }

        let ids: Vec<String> = members.iter().map(|row| row.principal_id.clone()).collect();
        let mut grid_users: BTreeMap<String, GridUser> = BTreeMap::new();
        for user in self.griduser.get_many(&ids).await? {
            grid_users.entry(id_key(&user.user_id)).or_insert(user);
        }

        let mut out = Vec::with_capacity(members.len());
        for row in &members {
            let held: Vec<RoleMembershipData> = held_by
                .get(&id_key(&row.principal_id))
                .cloned()
                .unwrap_or_default();

            let mut record = MemberRecord {
                accept_notices: false,
                access_token: String::new(),
                agent_id: row.principal_id.clone(),
                agent_powers: 0,
                contribution: 0,
                is_owner: false,
                list_in_profile: false,
                online_status: String::new(),
                title: String::new(),
            };

            // What's this person's current role in the group?
            let selected_role = uuid(&row.data, "SelectedRoleID")?;
            if let Some(selected) = visible.iter().find(|role| role.role_id == selected_role) {
                record.title = text(&selected.data, "Title")?.to_string();
            }
            // A member's powers are those of every role they hold, not only the
            // one whose title they show.
            record.agent_powers = powers_of(&held, &all_roles, owner_role_id);

            record.accept_notices = row
                .data
                .get("AcceptNotices")
                .is_some_and(|value| value == "1");
            record.contribution = int32(&row.data, "Contribution")?;
            record.list_in_profile = row
                .data
                .get("ListInProfile")
                .is_some_and(|value| value == "1");

            if let Some(user) = grid_users.get(&id_key(&row.principal_id)) {
                record.online_status = online_status(user)?;
            }

            // Is this person an owner of the group?
            record.is_owner =
                !owner_role_id.is_nil() && held.iter().any(|entry| entry.role_id == owner_role_id);

            out.push(record);
        }
        bound_rows(out.len(), "group-members")?;
        Ok(out)
    }

    /// `GetGroupRoles` (466-470) through `_GetGroupRoles` (1074-1097).
    pub async fn group_roles(&self, group_id: Uuid) -> Result<Vec<RoleRecord>, GroupsError> {
        let rows = bound(self.store.retrieve_roles(group_id).await?, "group-roles")?;
        let mut out = Vec::with_capacity(rows.len());
        for role in rows {
            out.push(RoleRecord {
                description: text(&role.data, "Description")?.to_string(),
                members: count(self.store.role_member_count(group_id, role.role_id).await?)?,
                name: text(&role.data, "Name")?.to_string(),
                powers: u64_value(&role.data, "Powers")?,
                role_id: role.role_id,
                title: text(&role.data, "Title")?.to_string(),
            });
        }
        bound_rows(out.len(), "group-roles")?;
        Ok(out)
    }

    /// `GetGroupRoleMembers` (472-482) through `_GetGroupRoleMembers`
    /// (1099-1136): an outsider sees only the members of a visible role.
    pub async fn group_role_members(
        &self,
        requesting_agent_id: &str,
        group_id: Uuid,
    ) -> Result<Vec<RoleMemberRecord>, GroupsError> {
        let in_group = self
            .store
            .retrieve_member(group_id, requesting_agent_id)
            .await?
            .is_some();

        // Is the requester a member of the group? An outsider reads only the
        // visible roles, and an empty role list answers no rows at all.
        let mut visible: Vec<Uuid> = Vec::new();
        if !in_group {
            let roles = bound(self.store.retrieve_roles(group_id).await?, "role-members")?;
            if roles.is_empty() {
                return Ok(Vec::new());
            }
            visible = retain_visible(roles)?
                .into_iter()
                .map(|role| role.role_id)
                .collect();
        }

        let rows = bound(
            self.store.retrieve_roles_members(group_id).await?,
            "role-members",
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for entry in rows {
            if !in_group && !visible.contains(&entry.role_id) {
                continue;
            }
            out.push(RoleMemberRecord {
                role_id: entry.role_id,
                member_id: entry.principal_id,
            });
        }
        bound_rows(out.len(), "role-members")?;
        Ok(out)
    }

    /// `GetAgentGroupRoles` (699-724): the roles one avatar holds, without the
    /// description and the member count `_GetGroupRoles` reads.
    pub async fn agent_roles(
        &self,
        agent_id: &str,
        group_id: Uuid,
    ) -> Result<Vec<RoleRecord>, GroupsError> {
        let held = bound(
            self.store.retrieve_member_roles(group_id, agent_id).await?,
            "agent-roles",
        )?;
        let mut out = Vec::with_capacity(held.len());
        for entry in held {
            let Some(role) = self.store.retrieve_role(group_id, entry.role_id).await? else {
                // hippos
                continue;
            };
            out.push(RoleRecord {
                description: String::new(),
                members: 0,
                name: text(&role.data, "Name")?.to_string(),
                powers: u64_value(&role.data, "Powers")?,
                role_id: role.role_id,
                title: text(&role.data, "Title")?.to_string(),
            });
        }
        bound_rows(out.len(), "agent-roles")?;
        Ok(out)
    }

    /// `GetAgentActiveMembership` (748-756): the principal's active group, then
    /// that group's membership of the agent.
    pub async fn active_membership(
        &self,
        agent_id: &str,
    ) -> Result<Option<MembershipRecord>, GroupsError> {
        let Some(principal) = self.store.retrieve_principal(agent_id).await? else {
            return Ok(None);
        };
        self.membership(agent_id, principal.active_group_id).await
    }

    /// `GetAgentGroupMembership` (758-780).
    pub async fn membership(
        &self,
        agent_id: &str,
        group_id: Uuid,
    ) -> Result<Option<MembershipRecord>, GroupsError> {
        let Some(group) = self.store.retrieve_group(group_id).await? else {
            return Ok(None);
        };
        let Some(member) = self.store.retrieve_member(group.group_id, agent_id).await? else {
            return Ok(None);
        };
        let roles = self.store.retrieve_roles(group.group_id).await?;
        let held = self
            .store
            .retrieve_member_roles(group.group_id, agent_id)
            .await?;
        Ok(Some(self.membership_of(&group, &member, &roles, &held)?))
    }

    /// `GetAgentGroupMemberships` (817-843): four statements whatever the
    /// number of groups.
    pub async fn memberships(&self, agent_id: &str) -> Result<Vec<MembershipRecord>, GroupsError> {
        let rows = bound(
            self.store.retrieve_memberships(agent_id).await?,
            "memberships",
        )?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut ids: Vec<Uuid> = Vec::new();
        for row in &rows {
            if !ids.contains(&row.group_id) {
                ids.push(row.group_id);
            }
        }
        let mut groups: BTreeMap<Uuid, GroupData> = BTreeMap::new();
        for group in self.store.retrieve_groups_by_id(&ids).await? {
            groups.entry(group.group_id).or_insert(group);
        }
        let mut roles: BTreeMap<Uuid, Vec<RoleData>> = BTreeMap::new();
        for role in self.store.retrieve_roles_of_groups(&ids).await? {
            roles.entry(role.group_id).or_default().push(role);
        }
        let mut held: BTreeMap<Uuid, Vec<RoleMembershipData>> = BTreeMap::new();
        for entry in self.store.retrieve_principal_roles(agent_id).await? {
            if !same_principal(&entry.principal_id, agent_id) {
                continue;
            }
            held.entry(entry.group_id).or_default().push(entry);
        }

        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let Some(group) = groups.get(&row.group_id) else {
                continue;
            };
            let empty: Vec<RoleData> = Vec::new();
            let no_roles: Vec<RoleMembershipData> = Vec::new();
            out.push(self.membership_of(
                group,
                row,
                roles.get(&row.group_id).unwrap_or(&empty),
                held.get(&row.group_id).unwrap_or(&no_roles),
            )?);
        }
        bound_rows(out.len(), "memberships")?;
        Ok(out)
    }

    /// `MembershipOf` (783-815).
    fn membership_of(
        &self,
        group: &GroupData,
        member: &MembershipData,
        group_roles: &[RoleData],
        held: &[RoleMembershipData],
    ) -> Result<MembershipRecord, GroupsError> {
        let active_role_id = uuid(&member.data, "SelectedRoleID")?;
        let role = group_roles
            .iter()
            .find(|role| role.role_id == active_role_id);
        Ok(MembershipRecord {
            accept_notices: member
                .data
                .get("AcceptNotices")
                .is_some_and(|value| value == "1"),
            access_token: text(&member.data, "AccessToken")?.to_string(),
            active: true,
            active_role: active_role_id,
            allow_publish: flag(&group.data, "AllowPublish")?,
            charter: text(&group.data, "Charter")?.to_string(),
            contribution: int32(&member.data, "Contribution")?,
            founder_id: uuid(&group.data, "FounderID")?,
            // `new UUID(group.GroupID)` is the copy constructor, not a parse.
            group_id: group.group_id,
            group_name: text(&group.data, "Name")?.to_string(),
            group_picture: uuid(&group.data, "InsigniaID")?,
            // A member's powers are those of every role they hold, not only the
            // one whose title they show; owners have all.
            group_powers: if held.is_empty() {
                0
            } else {
                powers_of(held, group_roles, owner_role_of(Some(group)))
            },
            group_title: role
                .map(|role| role.data.get("Title").cloned().unwrap_or_default())
                .unwrap_or_default(),
            list_in_profile: member
                .data
                .get("ListInProfile")
                .is_some_and(|value| value == "1"),
            mature_publish: flag(&group.data, "MaturePublish")?,
            membership_fee: int32(&group.data, "MembershipFee")?,
            open_enrollment: flag(&group.data, "OpenEnrollment")?,
            show_in_list: flag(&group.data, "ShowInList")?,
        })
    }

    /// `GetGroupBans` (1269-1277): null unless the requester may manage them.
    pub async fn group_bans(
        &self,
        requesting_agent_id: &str,
        group_id: Uuid,
    ) -> Result<Option<Vec<BanRecord>>, GroupsError> {
        let rules = rules::Rules::for_agent(&self.store, group_id, requesting_agent_id).await?;
        if !rules.can_manage_bans() {
            tracing::debug!(
                "[Groups]: ({requesting_agent_id}) Attempt at reading the bans of group {group_id} \
                 denied because of lack of permission"
            );
            return Ok(None);
        }
        let rows = bound(self.store.retrieve_bans(group_id).await?, "group-bans")?;
        let out: Vec<BanRecord> = rows.iter().map(BanData::record).collect();
        bound_rows(out.len(), "group-bans")?;
        Ok(Some(out))
    }

    /// `GetGroupNotice` (897-905).
    pub async fn notice(&self, notice_id: Uuid) -> Result<Option<NoticeInfo>, GroupsError> {
        let Some(data) = self.store.retrieve_notice(notice_id).await? else {
            return Ok(None);
        };
        Ok(Some(NoticeInfo {
            group_id: data.group_id,
            message: text(&data.data, "Message")?.to_string(),
            record: notice_record(&data)?,
        }))
    }

    /// `GetGroupNotices` (907-922).
    pub async fn notices(&self, group_id: Uuid) -> Result<Vec<NoticeRecord>, GroupsError> {
        let rows = bound(
            self.store.retrieve_notices(group_id).await?,
            "group-notices",
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for data in rows {
            out.push(notice_record(&data)?);
        }
        bound_rows(out.len(), "group-notices")?;
        Ok(out)
    }
}

/// `_NoticeDataToData` (1198-1216).
fn notice_record(data: &NoticeData) -> Result<NoticeRecord, GroupsError> {
    let has_attachment = data
        .data
        .get("HasAttachment")
        .is_some_and(|value| value == "1");
    let mut record = NoticeRecord {
        notice_id: data.notice_id,
        timestamp: u32_value(&data.data, "TMStamp")?,
        from_name: text(&data.data, "FromName")?.to_string(),
        subject: text(&data.data, "Subject")?.to_string(),
        has_attachment,
        attachment_item_id: Uuid::nil(),
        attachment_name: String::new(),
        attachment_type: 0,
        attachment_owner_id: String::new(),
    };
    if has_attachment {
        record.attachment_name = text(&data.data, "AttachmentName")?.to_string();
        record.attachment_item_id = uuid(&data.data, "AttachmentItemID")?;
        record.attachment_type = u8_value(&data.data, "AttachmentType")?;
        record.attachment_owner_id = text(&data.data, "AttachmentOwnerID")?.to_string();
    }
    Ok(record)
}

/// The `(UInt64.Parse(r.Data["Powers"]) & MemberVisible) != 0` test of
/// `GetGroupMembers` 330 and `_GetGroupRoleMembers` 1112. A mask that is not an
/// unsigned integer throws in the C# and is refused here.
fn member_visible(role: &RoleData) -> Result<bool, GroupsError> {
    Ok(u64_value(&role.data, "Powers")? & MEMBER_VISIBLE != 0)
}

/// `List<RoleData>.FindAll` with that predicate, keeping the throw.
fn retain_visible(roles: Vec<RoleData>) -> Result<Vec<RoleData>, GroupsError> {
    let mut out = Vec::with_capacity(roles.len());
    for role in roles {
        if member_visible(&role)? {
            out.push(role);
        }
    }
    Ok(out)
}

/// `OnlineStatus` (`GroupsService.cs` 359-371): `Online`, `unknown`, or the
/// last login as `MM/dd/yyyy`. `Util.ToDateTime` adds seconds to the Unix
/// epoch (`Util.cs` 1164-1172), so the date is in UTC and does not depend on
/// the host's zone.
fn online_status(user: &GridUser) -> Result<String, GroupsError> {
    let online = parse_bool(text(&user.data, "Online")?)?;
    if online {
        return Ok("Online".to_string());
    }
    // The viewer is very picky about how these strings are formed. Eg. it will
    // crash on malformed dates! `int.Parse` of the stored `Login`
    // (`GroupsService.cs` 367), through the pinned runtime's integer edges
    // and not Rust's `trim`.
    let seconds = user
        .data
        .get("Login")
        .and_then(|value| dotnet::parse_i32(value))
        .ok_or_else(|| GroupsError::Row("Login is not an integer".to_string()))?;
    if seconds == 0 {
        return Ok("unknown".to_string());
    }
    let (year, month, day) = civil_from_days(i64::from(seconds).div_euclid(86_400));
    Ok(format!("{month:02}/{day:02}/{year:04}"))
}

/// .NET `bool.Parse` (`GroupsService.cs` 361): the two words in any case,
/// after NUL and every Unicode whitespace character are stripped from both
/// ends — the boolean rule, which is wider than the integer edges, and
/// [`dotnet::parse_bool`] carries its probed answers.
fn parse_bool(value: &str) -> Result<bool, GroupsError> {
    dotnet::parse_bool(value).ok_or_else(|| GroupsError::Row("Online is not a boolean".to_string()))
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm, the one
/// .NET's `DateTime` uses), so `MM/dd/yyyy` needs no calendar table.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let of_era = (shifted - era * 146_097) as u64;
    let of_year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let year = of_year as i64 + era * 400;
    let of_leap = of_era - (365 * of_year + of_year / 4 - of_year / 100);
    let month_prime = (5 * of_leap + 2) / 153;
    let day = (of_leap - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// `GroupsService.SamePrincipal` (383): `string.Equals(a, b,
/// StringComparison.OrdinalIgnoreCase)`, ids comparing as the stores' text
/// columns do without regard to case.
///
/// ASCII folding is the nearest rule that needs no case table, and the one the
/// rest of this crate uses (`connector.rs` 137, `library.rs` 784 and
/// `asset/fsfiles.rs` 465 among them). It is not the comparer, and neither is
/// Unicode folding: measured under .NET 10.0.114, `OrdinalIgnoreCase` answers
/// **false** for `("K", U+212A)` and for (`U+00DF`, `U+1E9E`) — the pairs
/// `to_lowercase` merges — **false** for `("I", U+0131)` and for (`U+212A`,
/// `U+004B`), so the dotless i and the Kelvin sign fold to nothing, and **true**
/// only for (`U+00E5`, `U+00C5`), whose invariant uppercases coincide. Every id
/// the service writes is a 36-character dashed UUID, where the two rules and
/// the comparer agree; `PrincipalID` is a `varchar(255)` and SQLite enforces no
/// length, so a row written by the C# service, an import or a direct write can
/// hold other text and land there. `docs/found/Q33d.md` records the measurement.
fn same_principal(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The key `group_members`' two lookups group by, and the same rule
/// `same_principal` answers with, so that one column is folded by one rule. The
/// pin groups `RetrieveRolesMembers` with `StringComparer.OrdinalIgnoreCase`
/// (332-333) and looks each membership's own `PrincipalID` up in that grouping
/// (341), and keys its grid users the same way (335-337). Unicode `to_lowercase`
/// was the other rule and merged `("K", U+212A)` into one key, which the
/// comparer answers false for; `id_key` is the ASCII fold `same_principal`
/// already used, so the visibility test at 329 and the two lookups cannot
/// disagree about one id.
fn id_key(text: &str) -> String {
    text.to_ascii_lowercase()
}

/// A store count into the C# `int` its record field is. `Convert.ToInt32`
/// throws past 2^31-1; so does this.
fn count(value: i64) -> Result<i32, GroupsError> {
    i32::try_from(value).map_err(|_| GroupsError::Row(format!("{value} does not fit an int")))
}

/// `groups.reply-rows`: refuse a reply that would carry more than the cap,
/// before its rows are built.
pub(crate) fn bound_rows(len: usize, context: &'static str) -> Result<(), GroupsError> {
    if len > REPLY_ROWS {
        ferroan_diag::refuse(
            ferroan_diag::GROUPS_REPLY_ROWS,
            ferroan_diag::Kind::Hard,
            REPLY_ROWS as u64,
            len as u64,
            context,
        );
        return Err(GroupsError::Row(format!(
            "{context}: more than {REPLY_ROWS} rows"
        )));
    }
    Ok(())
}

/// The rows one store read answered, bounded before the reply is built from
/// them. The store's own bounds count rows and text per read (Q577), not
/// reply rows, so the count is checked here, where the reply rows are named.
fn bound<T>(rows: Vec<T>, context: &'static str) -> Result<Vec<T>, GroupsError> {
    bound_rows(rows.len(), context)?;
    Ok(rows)
}

// ---------------------------------------------------------------- the readers
//
// Every reader below stands in for a C# expression that throws when the row
// does not carry the key or the text is not the type named. `Data["Key"]` is
// `KeyNotFoundException`, `Int32.Parse` and `UInt64.Parse` are
// `FormatException`, `new UUID(string)` is the constructor's own throw. The
// handler answers the failure document for all of them alike.

/// `data.Data[key]`, which throws when the row does not carry the column.
fn text<'a>(data: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, GroupsError> {
    data.get(key)
        .map(String::as_str)
        .ok_or_else(|| GroupsError::Row(format!("the row has no {key}")))
}

/// `data.Data[key] == "1"`, as every stored flag is compared.
fn flag(data: &BTreeMap<String, String>, key: &str) -> Result<bool, GroupsError> {
    Ok(text(data, key)? == "1")
}

/// One typed read: the key must be carried and the text must convert, or the
/// C# expression this stands in for threw.
fn convert<T>(
    data: &BTreeMap<String, String>,
    key: &str,
    what: &str,
    parse: impl FnOnce(&str) -> Result<T, ()>,
) -> Result<T, GroupsError> {
    let value = text(data, key)?;
    parse(value).map_err(|_| GroupsError::Row(format!("{key} is not {what}")))
}

/// `Int32.Parse` of a stored cell (`GroupsService.cs` 356, 799, 810 and
/// 1177): [`dotnet::parse_i32`]'s edges, not `str::trim`.
fn int32(data: &BTreeMap<String, String>, key: &str) -> Result<i32, GroupsError> {
    convert(data, key, "an integer", |value| {
        dotnet::parse_i32(value).ok_or(())
    })
}

/// `UInt64.Parse` of a stored powers mask. The same function `rules::powers_of`
/// uses for `UInt64.TryParse` of the same column, so one spelling cannot be an
/// ability here and nothing there.
fn u64_value(data: &BTreeMap<String, String>, key: &str) -> Result<u64, GroupsError> {
    convert(data, key, "an unsigned integer", parse_u64)
}

/// `uint.Parse` of a stored cell (`GroupsService.cs` 1204, the notice's
/// `TMStamp`): [`dotnet::parse_u32`]'s edges and sign rule, not `str::trim`.
fn u32_value(data: &BTreeMap<String, String>, key: &str) -> Result<u32, GroupsError> {
    convert(data, key, "an unsigned integer", |value| {
        dotnet::parse_u32(value).ok_or(())
    })
}

/// `byte.Parse` of a stored cell (`GroupsService.cs` 1210, the notice's
/// `AttachmentType`, read only when `HasAttachment` is `1`):
/// [`dotnet::parse_u8`]'s edges and sign rule, not `str::trim`.
fn u8_value(data: &BTreeMap<String, String>, key: &str) -> Result<u8, GroupsError> {
    convert(data, key, "a byte", |value| {
        dotnet::parse_u8(value).ok_or(())
    })
}

/// A stored id column read with OpenMetaverse's `UUID(string)` constructor, as
/// `GroupsService.cs` 346, 789, 800, 803, 1172, 1175, 1179 and 1209 read
/// `SelectedRoleID`, `FounderID`, `InsigniaID`, `OwnerRoleID` and
/// `AttachmentItemID`. The acceptance is [`omv_uuid_ctor`]'s and not
/// [`super::model::omv_uuid`]'s, so a column whose text carries a valid id
/// followed by more still answers the record, as the pin does; the one column
/// read with `UUID.TryParse` is `OwnerRoleID` inside the rules, which
/// `GroupRules.OwnerRoleOf` (155) reads and `rules::owner_role_of` mirrors.
fn uuid(data: &BTreeMap<String, String>, key: &str) -> Result<Uuid, GroupsError> {
    convert(data, key, "a UUID", omv_uuid_ctor)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Util.ToDateTime(0)` is the epoch, and `unixtime == 0` answers
    /// `unknown` before any formatting (`GroupsService.cs` 369).
    #[test]
    fn the_login_date_is_utc_and_the_epoch_is_unknown() {
        let user = |online: &str, login: &str| GridUser {
            user_id: "a".to_string(),
            data: BTreeMap::from([
                ("Online".to_string(), online.to_string()),
                ("Login".to_string(), login.to_string()),
            ]),
        };
        // `Online` answers `Online` whatever `Login` holds; the other two come
        // from it (GroupsService.cs 361-370).
        assert_eq!(online_status(&user("True", "0")).unwrap(), "Online");
        assert_eq!(online_status(&user("False", "0")).unwrap(), "unknown");
        assert_eq!(
            online_status(&user("False", "1700000000")).unwrap(),
            "11/14/2023"
        );
        assert_eq!(
            online_status(&user("False", "2147483647")).unwrap(),
            "01/19/2038"
        );
        // A negative Login is a date before the epoch.
        assert_eq!(
            online_status(&user("False", "-86400")).unwrap(),
            "12/31/1969"
        );
        assert_eq!(online_status(&user("False", "0")).unwrap(), "unknown");
        assert!(online_status(&user("maybe", "0")).is_err());
        assert!(online_status(&user("False", "x")).is_err());
        // A row that carries neither column is the C# KeyNotFoundException.
        assert!(
            online_status(&GridUser {
                user_id: "a".to_string(),
                data: BTreeMap::new(),
            })
            .is_err()
        );
    }

    /// The review's round-8 six sites over the spellings the .NET 10.0.15
    /// probe answers under both cultures alike (`docs/found/Q33d.md` records
    /// the run): the pinned runtime's integer edges — the six whitespace
    /// characters and a trailing NUL after them — and `bool.Parse`'s wider
    /// rule. `str::trim` answers neither: it strips every Unicode space and
    /// keeps every NUL. On SQLite the store's integer-column reads normalize
    /// these cells before the service sees them, as the pin's plugin integer
    /// reads do, so the four integer sites are pinned here and over the
    /// raw-text reads the PostgreSQL store answers; `Online` and `Login` are
    /// text columns on every backend, and `tests/groups_service.rs` drives
    /// them end to end.
    #[test]
    fn the_six_cell_reads_take_the_probed_runtime_text() {
        let cell = |key: &str, value: &str| BTreeMap::from([(key.to_string(), value.to_string())]);
        // int32 — Int32.Parse (GroupsService.cs 356, 799, 810, 1177).
        assert_eq!(
            int32(&cell("Contribution", "5"), "Contribution").unwrap(),
            5
        );
        assert_eq!(
            int32(&cell("Contribution", " 5 "), "Contribution").unwrap(),
            5
        );
        assert_eq!(
            int32(&cell("Contribution", "\t5\n"), "Contribution").unwrap(),
            5
        );
        assert_eq!(
            int32(&cell("Contribution", "+5"), "Contribution").unwrap(),
            5
        );
        assert_eq!(
            int32(&cell("Contribution", "-5"), "Contribution").unwrap(),
            -5
        );
        assert_eq!(
            int32(&cell("Contribution", "5\0"), "Contribution").unwrap(),
            5
        );
        assert_eq!(
            int32(&cell("Contribution", "5 \0"), "Contribution").unwrap(),
            5
        );
        assert_eq!(
            int32(&cell("Contribution", "5\u{b}\0"), "Contribution").unwrap(),
            5
        );
        assert!(int32(&cell("Contribution", "5\0 "), "Contribution").is_err());
        assert!(int32(&cell("Contribution", "5\0\t"), "Contribution").is_err());
        assert!(int32(&cell("Contribution", "\0\x35"), "Contribution").is_err());
        assert!(int32(&cell("Contribution", "\u{a0}5"), "Contribution").is_err());
        assert!(int32(&cell("Contribution", "5\u{a0}"), "Contribution").is_err());
        assert!(int32(&cell("Contribution", "5\u{85}"), "Contribution").is_err());
        assert!(int32(&cell("Contribution", "5.0"), "Contribution").is_err());
        assert!(int32(&cell("Contribution", "2147483648"), "Contribution").is_err());

        // u32_value — uint.Parse (GroupsService.cs 1204).
        assert_eq!(
            u32_value(&cell("TMStamp", "4294967295"), "TMStamp").unwrap(),
            4_294_967_295
        );
        assert_eq!(u32_value(&cell("TMStamp", "-0"), "TMStamp").unwrap(), 0);
        assert_eq!(u32_value(&cell("TMStamp", "8\0"), "TMStamp").unwrap(), 8);
        assert!(u32_value(&cell("TMStamp", "4294967296"), "TMStamp").is_err());
        assert!(u32_value(&cell("TMStamp", "-1"), "TMStamp").is_err());
        assert!(u32_value(&cell("TMStamp", "8\0 "), "TMStamp").is_err());
        assert!(u32_value(&cell("TMStamp", "\u{a0}5"), "TMStamp").is_err());

        // u8_value — byte.Parse (GroupsService.cs 1210).
        assert_eq!(
            u8_value(&cell("AttachmentType", "255"), "AttachmentType").unwrap(),
            255
        );
        assert_eq!(
            u8_value(&cell("AttachmentType", "-0"), "AttachmentType").unwrap(),
            0
        );
        assert_eq!(
            u8_value(&cell("AttachmentType", "5\0"), "AttachmentType").unwrap(),
            5
        );
        assert!(u8_value(&cell("AttachmentType", "256"), "AttachmentType").is_err());
        assert!(u8_value(&cell("AttachmentType", "-1"), "AttachmentType").is_err());
        assert!(u8_value(&cell("AttachmentType", "5\0 "), "AttachmentType").is_err());
        assert!(u8_value(&cell("AttachmentType", "\u{a0}5"), "AttachmentType").is_err());

        // u64_value — UInt64.Parse (GroupsService.cs 330 and 1112 through
        // member_visible), and powers_of's UInt64.TryParse (GroupRules.cs
        // 171), which skips a role whose mask does not parse instead of
        // throwing.
        assert_eq!(
            u64_value(&cell("Powers", "140737488355328\0"), "Powers").unwrap(),
            140_737_488_355_328
        );
        assert!(u64_value(&cell("Powers", "\u{a0}140737488355328"), "Powers").is_err());
        assert!(u64_value(&cell("Powers", "140737488355328\0 "), "Powers").is_err());
        let role = |powers: &str| RoleData {
            group_id: Uuid::nil(),
            role_id: Uuid::nil(),
            data: cell("Powers", powers),
        };
        assert!(member_visible(&role("140737488355328\0")).unwrap());
        assert!(!member_visible(&role("8\0")).unwrap());
        assert!(member_visible(&role("\u{a0}140737488355328")).is_err());
        let held = [RoleMembershipData {
            group_id: Uuid::nil(),
            role_id: Uuid::nil(),
            principal_id: "p".to_string(),
        }];
        assert_eq!(powers_of(&held, &[role("8\0")], Uuid::nil()), 8);
        assert_eq!(powers_of(&held, &[role("\u{a0}5")], Uuid::nil()), 0);

        // parse_bool — bool.Parse (GroupsService.cs 361): the boolean rule,
        // wider than the integer edges.
        assert!(parse_bool("True").unwrap());
        assert!(parse_bool("TRUE\0").unwrap());
        assert!(parse_bool("\0True").unwrap());
        assert!(parse_bool("True\0 ").unwrap());
        assert!(parse_bool("True \0").unwrap());
        assert!(parse_bool("\u{a0}True\u{a0}").unwrap());
        assert!(!parse_bool("\u{85}False").unwrap());
        assert!(!parse_bool("False\u{3000}").unwrap());
        assert!(parse_bool("\u{1c}True").is_err());
        assert!(parse_bool("True\u{1c}").is_err());
        assert!(parse_bool("Tr\0ue").is_err());
        assert!(parse_bool("True 5").is_err());
        assert!(parse_bool("yes").is_err());
        assert!(parse_bool("1").is_err());
        assert!(parse_bool("").is_err());

        // online_status — bool.Parse (361) and int.Parse (367).
        let user = |online: &str, login: &str| GridUser {
            user_id: "a".to_string(),
            data: BTreeMap::from([
                ("Online".to_string(), online.to_string()),
                ("Login".to_string(), login.to_string()),
            ]),
        };
        assert_eq!(online_status(&user("True\0", "x")).unwrap(), "Online");
        assert_eq!(online_status(&user("\0True", "0")).unwrap(), "Online");
        assert_eq!(online_status(&user("True\u{a0}", "0")).unwrap(), "Online");
        assert_eq!(
            online_status(&user("False\u{a0}", "\t1700000000\0")).unwrap(),
            "11/14/2023"
        );
        assert_eq!(
            online_status(&user("False", " 1700000000 ")).unwrap(),
            "11/14/2023"
        );
        assert!(online_status(&user("\u{1c}True", "0")).is_err());
        assert!(online_status(&user("False", "\u{a0}1700000000")).is_err());
        assert!(online_status(&user("False", "1700000000\0 ")).is_err());
    }

    /// The C# compares the requester with `UUID.Zero.ToString()` ordinally, so
    /// an upper-case zero id is not the zero id and still checks visibility.
    #[test]
    fn the_zero_requester_is_an_exact_string() {
        assert_eq!(ZERO_AGENT, Uuid::nil().to_string());
        assert_ne!("00000000-0000-0000-0000-00000000000A", ZERO_AGENT);
    }

    #[test]
    fn a_count_past_an_int_is_refused() {
        assert_eq!(count(2_147_483_647).ok(), Some(i32::MAX));
        assert!(count(2_147_483_648).is_err());
    }

    /// One case rule over one column. `group_members` compares the requester
    /// with each member through `same_principal` (`GroupsService.cs` 329) and
    /// groups the role memberships and the grid users through `id_key`
    /// (332-341), so the two must fold the same way or a visibility test and a
    /// lookup can disagree about one id.
    ///
    /// The `pin` column is what a scratch probe measured under .NET 10.0.114
    /// with `StringComparison.OrdinalIgnoreCase` and
    /// `StringComparer.OrdinalIgnoreCase`: thirteen of the nineteen pairs it ran,
    /// plus two ASCII pairs it did not need. Both rules agree with each other on
    /// every one of them, and they answer as the comparer does on fourteen of
    /// the fifteen. The exception is (`U+00E5`, `U+00C5`), which ASCII folding
    /// does not fold; the loop skips the comparer for that pair alone, and
    /// `docs/found/Q33d.md` records the measurement and why the divergence is
    /// not reproduced. Restoring `to_lowercase` in `id_key` turns this red on
    /// the first pair, `the two rules disagree on "K" vs "U+212A"`.
    ///
    /// This test pins `id_key`'s rule as a rule. The four call sites that use it
    /// are pinned by `group_members_folds_one_column_by_one_rule_at_every_lookup`
    /// in `tests/groups_service.rs`, which writes two principals one character
    /// apart and turns each site on from both sides; a site restored to Unicode
    /// `to_lowercase` turns that red, where this test and the recorded replay
    /// stay green, the replay because all 102,580 bytes of
    /// `fixtures/groups/service.json` are ASCII.
    #[test]
    fn one_case_rule_folds_the_comparison_and_both_lookup_keys() {
        for (a, b, pin) in [
            ("K", "\u{212a}", false),
            ("\u{00df}", "\u{1e9e}", false),
            ("ss", "\u{1e9e}", false),
            ("I", "\u{0131}", false),
            ("i", "\u{0131}", false),
            ("k", "\u{212a}", false),
            ("s", "\u{017f}", false),
            ("fi", "\u{fb01}", false),
            ("\u{0130}", "i", false),
            ("i", "\u{0130}", false),
            ("A", "\u{00c5}", false),
            ("\u{00e5}", "\u{00c5}", true),
            ("x", "X", true),
            ("ABC-def", "abc-DEF", true),
            (
                "00000000-0000-0000-0000-00000000000A",
                "00000000-0000-0000-0000-00000000000a",
                true,
            ),
        ] {
            assert_eq!(
                same_principal(a, b),
                id_key(a) == id_key(b),
                "the two rules disagree on {a:?} vs {b:?}"
            );
            if (a, b) != ("\u{00e5}", "\u{00c5}") {
                assert_eq!(
                    same_principal(a, b),
                    pin,
                    "{a:?} vs {b:?} does not answer as the comparer does"
                );
            }
        }
    }
}

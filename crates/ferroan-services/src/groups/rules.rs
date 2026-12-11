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
//   Addons/OpenSim.Addons.Groups/Service/GroupRules.cs
//   Addons/OpenSim.Addons.Groups/Service/GroupsService.cs (OwnerRoleOf, PowersOf)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The `GroupPowers` bit values are OpenMetaverse's, not the pin's source: they
// are read out of the `UtopiaSkye.OpenMetaverse` 1.2.9 assembly that
// Tranquillity ships (REFERENCES.md), and `MEMBER_VISIBLE` and
// `GROUP_BAN_ACCESS` are the two the read paths name.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `GroupRules`: who a Groups V2 avatar believes, decided from three reads.
//!
//! `GroupRules.cs` 40-176 is the one place every permission the service checks
//! comes from, so this port keeps it one place too. `GroupRules.For` reads the
//! group, its roles and the roles the avatar holds; the read paths of this row
//! need three of its answers — whether the group exists, whether the avatar may
//! read the ban list, and the visible-role filter of `_GetGroupRoleMembers` and
//! `GetGroupMembers`.

use uuid::Uuid;

use super::model::{GroupData, RoleData, RoleMembershipData, omv_uuid, parse_u64};
use super::store::{GroupsStore, StoreError};

/// `GroupRules.AllPowers` (`GroupRules.cs` 42), the viewer's `GP_ALL_POWERS`.
pub const ALL_POWERS: u64 = u64::MAX;

/// OpenMetaverse `GroupPowers.MemberVisible`, bit 47: the role shows in a
/// member list an outsider may read.
pub const MEMBER_VISIBLE: u64 = 1 << 47;

/// OpenMetaverse `GroupPowers.GroupBanAccess`, bit 51: "Manage ban list". The
/// seed's `Bans` role carries exactly this bit, so the replay's
/// `bans holder allowed` step is answered only by a build whose value is the
/// pin's; `docs/found/Q33d.md` measures the `1 << 50` mutation red on it.
pub const GROUP_BAN_ACCESS: u64 = 1 << 51;

/// `GroupRules.OwnerRoleOf` (`GroupRules.cs` 153-158): the group's own owners
/// role, or nil when the row has none or its text is not an id. The pin parses
/// the text with `UUID.TryParse`, so the acceptance is [`omv_uuid`]'s — ASCII
/// space padding and compact hex included — and not `Uuid::parse_str`'s, which
/// refuses both.
///
/// `service.rs` renders the same column into a group record through
/// [`super::model::omv_uuid_ctor`], the constructor's mirror, so the two paths
/// over one column answer a text differently on purpose: a padded or compact
/// owner id is the owners role here and nil there, and an owner id with a tail
/// is the owners role there and nil here. That is the pin's own pair of calls
/// and not a defect in either: `GroupRules.OwnerRoleOf` 155 reads with
/// `UUID.TryParse` and feeds `PowersOf`, while
/// `GroupsService._GroupDataToRecord` 1179 reads with `new UUID(...)` and
/// feeds the record's `OwnerRoleID` field. A padded owner id is the owners role
/// here and `AllPowers` follows in [`powers_of`].
pub fn owner_role_of(group: Option<&GroupData>) -> Uuid {
    group
        .and_then(|data| data.data.get("OwnerRoleID"))
        .map_or(Uuid::nil(), |text| omv_uuid(text))
}

/// `GroupRules.PowersOf` (`GroupRules.cs` 161-175): the abilities of the roles
/// held. The owners role answers every bit whatever its stored mask, and a role
/// whose id is not among `roles` contributes nothing.
///
/// The owners-role test is `if (!ownerRoleID.IsZero() && r.RoleID == ownerRoleID)`
/// at 168, and the guard is half of it: `OwnerRoleOf` (153-158) answers
/// `UUID.Zero` for a row with no `OwnerRoleID` or one whose text is not an id,
/// and a zero owner id must match no held role, or every member of such a group
/// would answer `AllPowers`. `Uuid::is_nil` is the same byte comparison
/// OpenMetaverse's `IsZero` makes, so the two agree on what zero is.
pub fn powers_of(held: &[RoleMembershipData], roles: &[RoleData], owner_role_id: Uuid) -> u64 {
    let mut powers = 0u64;
    for entry in held {
        if !owner_role_id.is_nil() && entry.role_id == owner_role_id {
            return ALL_POWERS;
        }
        if let Some(role) = roles.iter().find(|role| role.role_id == entry.role_id)
            && let Some(text) = role.data.get("Powers")
            && let Ok(value) = parse_u64(text)
        {
            powers |= value;
        }
    }
    powers
}

/// The rules for one avatar in one group (`GroupRules.cs` 50-94), from the
/// three reads `GroupRules.For` makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    exists: bool,
    powers: u64,
}

impl Rules {
    /// `GroupRules.For` (`GroupRules.cs` 60-68). A missing group gives an
    /// avatar with no abilities; an empty agent id reads no roles.
    pub async fn for_agent(
        store: &GroupsStore,
        group_id: Uuid,
        agent_id: &str,
    ) -> Result<Self, StoreError> {
        let group = store.retrieve_group(group_id).await?;
        let exists = group.is_some();
        let owner_role_id = owner_role_of(group.as_ref());
        let roles = store.retrieve_roles(group_id).await?;
        let held = if agent_id.is_empty() {
            Vec::new()
        } else {
            store.retrieve_member_roles(group_id, agent_id).await?
        };
        // `GroupRules.For` 67 keeps only the rows the store answered; the
        // Ferroan store never answers a null row, so the two sets are equal.
        let powers = if held.is_empty() {
            0
        } else {
            powers_of(&held, &roles, owner_role_id)
        };
        Ok(Self { exists, powers })
    }

    /// `GroupRules.GroupExists` (`GroupRules.cs` 79).
    pub fn group_exists(&self) -> bool {
        self.exists
    }

    /// `GroupRules.Has` (`GroupRules.cs` 89): every bit of `power` is held.
    pub fn has(&self, power: u64) -> bool {
        self.powers & power == power
    }

    /// `GroupRules.CanManageBans` (`GroupRules.cs` 94), "Manage ban list".
    pub fn can_manage_bans(&self) -> bool {
        self.has(GROUP_BAN_ACCESS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pin's own `GroupPowers` values, read out of the shipped assembly and
    /// recorded in `docs/found/Q33d.md`, which carries the 52 names the dump
    /// printed. These literals are the constants' own bits written out, so what
    /// they pin is that the constants keep their values and not that the values
    /// are the pin's; that half is the dump and the recorded replay, and both
    /// bits now have their replay half: the seed's `Public` role carries
    /// exactly `1 << 47` and `retain_visible` filters roles on it, so
    /// `role members outsider` pins `MEMBER_VISIBLE`, and the seed's `Bans`
    /// role carries exactly `1 << 51` and nothing of its holder's past
    /// Everyone, so `bans holder allowed` is answered only by a build whose
    /// `GROUP_BAN_ACCESS` is that bit. Both mutations are measured in the found
    /// record: `1 << 46` turns `role members outsider` red and `1 << 50` turns
    /// `bans holder allowed` red. `ALL_POWERS` has no literal here because
    /// `u64::MAX` is its own definition and an equality against it can never
    /// fail; the pin's `AllPowers` (`GroupRules.cs` 42) is what
    /// `the_owners_role_answers_every_bit_from_a_zero_mask` and the replay's
    /// owners-role steps pin.
    #[test]
    fn the_two_powers_the_reads_name_are_the_pins_bits() {
        assert_eq!(MEMBER_VISIBLE, 140_737_488_355_328);
        assert_eq!(GROUP_BAN_ACCESS, 2_251_799_813_685_248);
    }

    /// `GroupRules.OwnerRoleOf` 155 parses with `UUID.TryParse`, so the column
    /// answers every spelling that one accepts and nil for the rest — compact
    /// hex and space padding included, which `Uuid::parse_str` refuses. The
    /// column is a `Data` key and never a declared field, so the store does not
    /// normalise it on the way here.
    #[test]
    fn owner_role_reads_the_groups_own_column() {
        let owner = Uuid::from_u128(7);
        for text in [
            owner.to_string(),
            owner.simple().to_string(),
            format!("  {}  ", owner),
        ] {
            let mut data = std::collections::BTreeMap::new();
            data.insert("OwnerRoleID".to_string(), text.clone());
            let group = GroupData {
                group_id: Uuid::from_u128(1),
                data,
            };
            assert_eq!(owner_role_of(Some(&group)), owner, "{text}");
        }
        for text in [
            "",
            "not-a-uuid",
            "{00000000-0000-0000-0000-000000000007}",
            "\t00000000-0000-0000-0000-000000000007",
            "urn:uuid:00000000-0000-0000-0000-000000000007",
        ] {
            let mut data = std::collections::BTreeMap::new();
            data.insert("OwnerRoleID".to_string(), text.to_string());
            let group = GroupData {
                group_id: Uuid::from_u128(1),
                data,
            };
            assert_eq!(owner_role_of(Some(&group)), Uuid::nil(), "{text}");
        }
        assert_eq!(owner_role_of(None), Uuid::nil());
    }

    /// `GroupRules.PowersOf` 168-169: the owners role answers every bit even
    /// when its stored mask is zero, which is how `fixtures/group-memberships`
    /// describes East's Owners role.
    #[test]
    fn the_owners_role_answers_every_bit_from_a_zero_mask() {
        let owner = Uuid::from_u128(0x20);
        let mut mask = std::collections::BTreeMap::new();
        mask.insert("Powers".to_string(), "0".to_string());
        let roles = vec![RoleData {
            group_id: Uuid::nil(),
            role_id: owner,
            data: mask,
        }];
        let held = vec![RoleMembershipData {
            group_id: Uuid::nil(),
            role_id: owner,
            principal_id: "a".to_string(),
        }];
        assert_eq!(powers_of(&held, &roles, owner), ALL_POWERS);
    }

    /// The other half of `GroupRules.cs` 168: a group whose row names no
    /// `OwnerRoleID`, or names one that is not an id, has a zero owners role,
    /// and a zero owners role must match no held role. Without the guard such a
    /// group's members holding its zero-valued Everyone role would answer
    /// `AllPowers`, and `CanManageBans` would follow from that.
    ///
    /// No other test in this module holds a role whose id is nil, so dropping
    /// the guard leaves all of them green; this one is the only thing that pins
    /// the conjunct. The fixture cannot carry the case, because a group with no
    /// `OwnerRoleID` would change every reply that lists groups and the
    /// recorded bytes are the row's evidence.
    #[test]
    fn a_nil_owner_role_id_matches_no_held_role() {
        let mut mask = std::collections::BTreeMap::new();
        mask.insert("Powers".to_string(), "8".to_string());
        let roles = vec![RoleData {
            group_id: Uuid::nil(),
            role_id: Uuid::nil(),
            data: mask,
        }];
        let held = vec![RoleMembershipData {
            group_id: Uuid::nil(),
            role_id: Uuid::nil(),
            principal_id: "a".to_string(),
        }];
        // A nil owner id matches the nil held role's mask and nothing else.
        assert_eq!(powers_of(&held, &roles, Uuid::nil()), 8);
        // The same held role against a real owner is still not the owners role.
        assert_eq!(powers_of(&held, &roles, Uuid::from_u128(0x20)), 8);
        // And the nil owner id does not turn a non-nil held role into an owner.
        let other = RoleMembershipData {
            group_id: Uuid::nil(),
            role_id: Uuid::from_u128(0x20),
            principal_id: "a".to_string(),
        };
        assert_eq!(powers_of(&[other], &roles, Uuid::nil()), 0);
    }

    /// A role the group does not have contributes nothing, and a mask that is
    /// not an unsigned integer contributes nothing rather than refusing.
    #[test]
    fn an_unknown_or_unparsable_mask_contributes_nothing() {
        let mut bad = std::collections::BTreeMap::new();
        bad.insert("Powers".to_string(), " 8 ".to_string());
        let mut worse = std::collections::BTreeMap::new();
        worse.insert("Powers".to_string(), "-1".to_string());
        let roles = vec![
            RoleData {
                group_id: Uuid::nil(),
                role_id: Uuid::from_u128(1),
                data: bad,
            },
            RoleData {
                group_id: Uuid::nil(),
                role_id: Uuid::from_u128(2),
                data: worse,
            },
        ];
        let held = vec![
            RoleMembershipData {
                group_id: Uuid::nil(),
                role_id: Uuid::from_u128(1),
                principal_id: "a".to_string(),
            },
            RoleMembershipData {
                group_id: Uuid::nil(),
                role_id: Uuid::from_u128(2),
                principal_id: "a".to_string(),
            },
            RoleMembershipData {
                group_id: Uuid::nil(),
                role_id: Uuid::from_u128(3),
                principal_id: "a".to_string(),
            },
        ];
        assert_eq!(powers_of(&held, &roles, Uuid::nil()), 8);
        // `UInt64.TryParse` on .NET 10 accepts the leading `+` and a signed
        // zero, and overflows on a negative non-zero magnitude. The twenty-eight
        // spellings and the two cultures are in `model::parse_u64`'s doc.
        assert_eq!(parse_u64("+8"), Ok(8));
        assert_eq!(parse_u64("+0"), Ok(0));
        assert_eq!(parse_u64("-0"), Ok(0));
        assert_eq!(parse_u64("-00"), Ok(0));
        assert_eq!(parse_u64(" 8 "), Ok(8));
        assert_eq!(parse_u64("8\t"), Ok(8));
        assert_eq!(parse_u64("-8"), Err(()));
        assert_eq!(parse_u64("-9223372036854775808"), Err(()));
        assert_eq!(parse_u64("- 0"), Err(()));
        assert_eq!(parse_u64("+ 8"), Err(()));
        assert_eq!(parse_u64("8.0"), Err(()));
        assert_eq!(parse_u64(""), Err(()));
    }
}

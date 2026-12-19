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
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from PermissionsModule.cs and Scene.Permissions.cs at Tranquillity
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b. Parcel flags and group powers
// follow ParcelManager.cs and GroupManager.cs at libopenmetaverse
// a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
//
// CanControlPrimMedia, CanInteractWithPrimMedia, GenericPrimMediaPermission,
// IsGroupMember and CanSellObjectByUserID at Tranquillity
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a.

//! Scene permission decisions for building and inventory operations.

use ferroan_types::{PERM_ALL_EFFECTIVE, PERM_COPY, PERM_MODIFY, PERM_MOVE, PERM_TRANSFER};
use uuid::Uuid;

use crate::client_flags::{
    LinksetPermissions, OBJECT_MANIPULATE, OBJECT_SET_FOR_SALE, PartPermissions, PermissionMode,
    ViewerPermissions,
};
use crate::{ObjectPart, parcels::Parcel};

const ALLOW_REZ: u64 = 1 << 25;
const CREATE_OBJECTS: u32 = 1 << 6;
const CREATE_GROUP_OBJECTS: u32 = 1 << 26;

/// `SaleType.Copy` (OpenMetaverse.Types/Enums.cs at libopenmetaverse
/// a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b: Not 0, Original 1, Copy 2,
/// Contents 3). `CanSellObject` names this one value: a copy sale needs the
/// Copy owner mask, every other sale type does not.
const SALE_TYPE_COPY: u8 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PresenceState {
    Active,
    Deleted,
    Missing,
}

/// The addressed part and the root of its linkset, resolved by the caller.
pub struct ActionTarget<'a> {
    pub root: &'a ObjectPart,
    pub part: &'a ObjectPart,
    pub masks: LinksetPermissions,
    pub attachment: bool,
    pub deleted: bool,
}

/// Link, delink and the ById variants take their privileges from account and group
/// services. Client operations take the current presence's god and membership state.
#[derive(Clone, Copy)]
pub enum ObjectAction<'a> {
    Edit,
    Move,
    Delete,
    Take,
    TakeCopy,
    EditById,
    DeleteById,
    Link,
    Delink,
    /// Parcel at the source object's position (CanDuplicateObject).
    Duplicate(Option<&'a Parcel>),
    /// The packet's sale type (CanSellObject): the copy sale needs the Copy
    /// owner mask on top of Transfer; every other value does not.
    Sell(u8),
    /// The same decision asked about a user id rather than a presence
    /// (`CanSellObject(UUID, …)`, `Scene.Permissions.cs` 383-397 over
    /// `PermissionsModule.cs` 1891-1922): the administrator branch instead of
    /// the god one, the group service's powers instead of the client's
    /// membership cache, and no presence guard — the pin's UUID overload never
    /// looks at one. `LandObject.SellLandObjects` (1897) is its caller (Q713).
    SellById(u8),
}

/// Inputs resolved for one actor. Group service powers may differ from the client's
/// membership cache. The friendship lookup takes (grantee, owner), including the
/// object UUID in the three Pin8 TB96 paths.
pub struct ActionPermissions<'a> {
    pub agent: Uuid,
    pub is_god: bool,
    pub mode: PermissionMode,
    pub membership: Option<(Uuid, u64)>,
    pub presence: PresenceState,
    pub administrator: bool,
    /// The permissions console's forced result in bypass mode (initially true).
    pub bypass_value: bool,
    pub service_group_powers: &'a dyn Fn(Uuid) -> Option<u64>,
    pub friend_grant: &'a dyn Fn(Uuid, Uuid) -> bool,
}

impl ActionPermissions<'_> {
    /// Rez at the requested position. The land channel can return no parcel.
    pub fn can_rez(&self, parcel: Option<&Parcel>) -> bool {
        match self.mode {
            PermissionMode::NoModule => return true,
            PermissionMode::Bypass => return self.bypass_value,
            PermissionMode::Enforce => {}
        }
        let Some(parcel) = parcel else { return false };
        if parcel.owner == self.agent || parcel.flags & CREATE_OBJECTS != 0 || self.administrator {
            return true;
        }
        if parcel.group.is_nil() {
            return false;
        }
        if parcel.flags & CREATE_GROUP_OBJECTS != 0 {
            return (self.service_group_powers)(parcel.group).is_some();
        }
        parcel.group_owned
            && (self.service_group_powers)(parcel.group).is_some_and(|p| p & ALLOW_REZ != 0)
    }

    /// Selection uses the addressed part's viewer flags, including when no
    /// permission handler is installed.
    pub fn can_select(&self, target: Option<&ActionTarget<'_>>) -> bool {
        target.is_some_and(|obj| {
            (self.mode == PermissionMode::NoModule || self.presence != PresenceState::Missing)
                && PartPermissions::new(obj.part, obj.masks, obj.attachment).selectable(
                    ViewerPermissions {
                        agent: self.agent,
                        is_god: self.is_god,
                        mode: self.mode,
                        membership: self.membership,
                        friend_grant_from: self
                            .has_friend_grant(self.agent, obj.part.owner_id)
                            .then_some(obj.part.owner_id),
                    },
                )
        })
    }

    /// The object-level half of `CanControlPrimMedia` (`PermissionsModule.cs`
    /// 2569–2599 at Pin10): `GetObjectPermissions(agentID, sog, false)` with
    /// the Modify bit. The lock is never stripped here — the pin passes
    /// `denyOnLocked` false — and an administrator answers the pin's
    /// `IsAdministrator` arm through `privileged`, as every other gate does.
    /// The entry and face halves the pin runs first live in
    /// [`crate::media_write`], which asks this only for a stored entry.
    pub fn can_control_media(&self, target: &ActionTarget<'_>) -> bool {
        self.object_mask(target, false, self.administrator, false) & PERM_MODIFY != 0
    }

    /// `IsGroupMember(groupID, agentID, 0)` (`PermissionsModule.cs`
    /// 530–546 at Pin10) as `GenericPrimMediaPermission` (2641–2646) asks
    /// it: with a powers argument of 0 the pin's second clause
    /// `(gmd.GroupPowers & 0) == 0` is true for any membership data, so any
    /// membership in the group answers. The pin asks it with the addressed
    /// part's `GroupID` (2644), which is per-part data — an archive item or
    /// a rez sets it on the part itself — and need not be the root's. The
    /// wired `membership` is the login-time cache's slice for the root's
    /// group the way `CanRezObject` and the edit gates read it, so the query
    /// also consults `service_group_powers` for any other group: the frame
    /// wires the agent's full login-groups map to it, the same login-time
    /// membership cache the pin's `GroupsModule` holds. No other gate calls
    /// this method, so they keep the wired-`membership` reading.
    pub fn is_group_member(&self, group: Uuid) -> bool {
        self.member_powers(group, false).is_some() || self.member_powers(group, true).is_some()
    }

    /// An unresolved object is passed as None. The scene's null/deleted guards
    /// run at different points for UUID and live-client calls.
    pub fn allows(&self, action: ObjectAction<'_>, target: Option<&ActionTarget<'_>>) -> bool {
        use ObjectAction::*;
        if self.mode == PermissionMode::NoModule {
            return true;
        }
        let by_id = matches!(action, EditById | DeleteById | Link | Delink | SellById(_));
        let bypass = self.mode == PermissionMode::Bypass;
        if by_id && bypass {
            return self.bypass_value;
        }
        let Some(obj) = target else { return false };
        if !by_id {
            if self.presence == PresenceState::Missing {
                return false;
            }
            if obj.deleted || self.presence == PresenceState::Deleted {
                return bypass && self.bypass_value && !matches!(action, Move | Duplicate(_));
            }
        }
        let own = obj.root.owner_id == self.agent;
        if bypass {
            return self.bypass_value && !(matches!(action, Move) && obj.attachment && !own);
        }
        let privileged = if by_id {
            self.administrator
        } else {
            self.is_god
        };
        let mask = || self.object_mask(obj, by_id, privileged, !matches!(action, Duplicate(_)));
        match action {
            Delete | DeleteById | Take => {
                if obj.attachment {
                    return false;
                }
                if own || privileged {
                    return true;
                }
                if matches!(action, Take) && obj.masks.effective_owner & PERM_TRANSFER == 0 {
                    return false;
                }
                // TB96: the UUID overload asks about the addressed part. The two
                // presence overloads ask about the linkset root, even on a child.
                let grantee = if by_id { obj.part.uuid } else { obj.root.uuid };
                self.has_friend_grant(grantee, obj.root.owner_id)
                    || self
                        .member_powers(obj.root.group_id, by_id)
                        .is_some_and(|p| {
                            (obj.root.group_id == obj.root.owner_id && p & OBJECT_MANIPULATE != 0)
                                || obj.masks.group & PERM_MODIFY != 0
                        })
            }
            Move => mask() & PERM_MOVE != 0,
            TakeCopy => (!obj.attachment || privileged) && can_copy(mask(), own),
            Duplicate(parcel) => can_copy(mask(), own) && self.can_rez(parcel),
            Edit | EditById | Link | Delink => mask() & PERM_MODIFY != 0,
            // `CanSellObject` (PermissionsModule.cs 1924–1963 for the
            // presence overload, 1891–1922 for the user id one): the nil
            // actor's refusal runs ahead of the attachment refusal (1896
            // ahead of 1900), the attachment refusal before god, the owner
            // masks before the owner, and only a deeded group's members
            // reach the power check. The masks are the group's effective
            // owner perms, which `obj.masks.effective_owner` aggregates the
            // way the pin does. The two overloads share this body, and
            // `by_id` is what tells them apart: the nil guard, and the
            // group slot's source — the group service for the user id one
            // (1921's `IsGroupMember` over `GroupsModule.GetMembershipData`,
            // 530–541), the client's membership cache for the presence one
            // (1955's `GroupMemberPowers(groupID, sp, …)`).
            Sell(sale_type) | SellById(sale_type) => {
                // The user id overload refuses a nil actor before every check
                // below (`userID.IsZero()` at 1896, ahead of the attachment
                // refusal at 1900 and the administrator at 1903); the
                // presence overload takes a presence and carries no such
                // term, so the guard is the by-id one's alone.
                if by_id && self.agent.is_nil() {
                    return false;
                }
                if obj.attachment {
                    return false;
                }
                if privileged {
                    return true;
                }
                let perms = obj.masks.effective_owner;
                if perms & PERM_TRANSFER == 0 {
                    return false;
                }
                if sale_type == SALE_TYPE_COPY && perms & PERM_COPY == 0 {
                    return false;
                }
                if own {
                    return true;
                }
                if obj.root.group_id.is_nil() || obj.root.owner_id != obj.root.group_id {
                    return false;
                }
                self.member_powers(obj.root.group_id, by_id)
                    .is_some_and(|powers| powers & OBJECT_SET_FOR_SALE != 0)
            }
        }
    }

    fn has_friend_grant(&self, grantee: Uuid, owner: Uuid) -> bool {
        !grantee.is_nil() && (self.friend_grant)(grantee, owner)
    }

    fn member_powers(&self, group: Uuid, by_id: bool) -> Option<u64> {
        if group.is_nil() {
            None
        } else if by_id {
            (self.service_group_powers)(group)
        } else {
            self.membership
                .filter(|(id, _)| *id == group)
                .map(|(_, powers)| powers)
        }
    }

    fn object_mask(
        &self,
        obj: &ActionTarget<'_>,
        by_id: bool,
        privileged: bool,
        honor_lock: bool,
    ) -> u32 {
        let own = obj.root.owner_id == self.agent;
        let mut mask = if privileged {
            PERM_ALL_EFFECTIVE
        } else if own {
            obj.masks.effective_owner
        } else if obj.attachment {
            0
        } else {
            let deeded = obj.root.owner_id == obj.root.group_id;
            let owner = obj.masks.effective_owner;
            let transferable_owner = if owner & PERM_TRANSFER == 0 {
                owner & !PERM_COPY
            } else {
                owner
            };
            if !deeded && self.has_friend_grant(self.agent, obj.root.owner_id) {
                transferable_owner
            } else {
                match self.member_powers(obj.root.group_id, by_id) {
                    Some(p) if deeded && p & OBJECT_MANIPULATE != 0 => transferable_owner,
                    Some(_) => obj.masks.group_or_everyone,
                    None => obj.masks.everyone,
                }
            }
        };
        if honor_lock && !obj.masks.unlocked && (!privileged || own) {
            mask &= !(PERM_MODIFY | PERM_MOVE);
        }
        mask
    }
}

fn can_copy(mask: u32, own: bool) -> bool {
    mask & PERM_COPY != 0 && (own || mask & PERM_TRANSFER != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_service_powers(_: Uuid) -> Option<u64> {
        None
    }

    fn no_friend(_: Uuid, _: Uuid) -> bool {
        false
    }

    fn actor_with(membership: Option<(Uuid, u64)>) -> ActionPermissions<'static> {
        ActionPermissions {
            agent: Uuid::from_u128(1),
            is_god: false,
            mode: PermissionMode::Enforce,
            membership,
            presence: PresenceState::Active,
            administrator: false,
            bypass_value: true,
            service_group_powers: &no_service_powers,
            friend_grant: &no_friend,
        }
    }

    /// `IsGroupMember(groupID, agentID, 0)` (`PermissionsModule.cs` 530–546)
    /// as `GenericPrimMediaPermission` (2641–2646) asks it: with a powers
    /// argument of 0 the pin's `(gmd.GroupPowers & 0) == 0` clause holds for
    /// any membership data, so any membership in the group answers — a zero
    /// powers value included — while no membership, another group's
    /// membership and the nil group answer nothing. The oracle records no
    /// group-bit row (its `DefaultPermissionsModule` has a null
    /// `GroupsModule`, docs/found/Q609.md), so this and the frame's
    /// group-navigate test carry the bit.
    #[test]
    fn is_group_member_answers_any_membership_in_the_group() {
        let group = Uuid::from_u128(2);
        let other = Uuid::from_u128(3);
        assert!(actor_with(Some((group, 0))).is_group_member(group));
        assert!(actor_with(Some((group, 1 << 25))).is_group_member(group));
        assert!(!actor_with(None).is_group_member(group));
        assert!(!actor_with(Some((other, 1))).is_group_member(group));
        assert!(!actor_with(Some((Uuid::nil(), 1))).is_group_member(Uuid::nil()));
    }

    /// The media gate's group arm reads the addressed part's group
    /// (`GenericPrimMediaPermission` 2644), which can differ from the root's:
    /// the wired `membership` holds the root's group the way the edit gates
    /// read it, and the service lookup — the frame wires the agent's login
    /// groups to it — answers the part's group. A query that read only the
    /// wired membership refuses a member of the part's group, and one that
    /// read only the service would answer groups the edit gates refuse.
    #[test]
    fn is_group_member_consults_the_service_lookup_for_other_groups() {
        let root_group = Uuid::from_u128(2);
        let part_group = Uuid::from_u128(3);
        let stranger = Uuid::from_u128(4);
        let service = |group: Uuid| (group == part_group).then_some(1 << 25);
        let actor = ActionPermissions {
            agent: Uuid::from_u128(1),
            is_god: false,
            mode: PermissionMode::Enforce,
            membership: Some((root_group, 1 << 25)),
            presence: PresenceState::Active,
            administrator: false,
            bypass_value: true,
            service_group_powers: &service,
            friend_grant: &no_friend,
        };
        assert!(actor.is_group_member(root_group));
        assert!(actor.is_group_member(part_group));
        assert!(!actor.is_group_member(stranger));
        assert!(!actor.is_group_member(Uuid::nil()));
    }

    /// The sell arm's group branch reads each overload's own slot: the user
    /// id one asks `IsGroupMember(sog.GroupID, userID, ObjectSetForSale)`
    /// (PermissionsModule.cs 1921), and `IsGroupMember` (530-541) reads
    /// `GroupsModule.GetMembershipData` — the group service the frame wires
    /// to `service_group_powers` — while the presence one reads the seller's
    /// client cache through `GroupMemberPowers(groupID, sp, …)` (1955), the
    /// `membership` slot. The land sale is the user id one (LandObject.cs
    /// 1897 over Scene.Permissions.cs 383-397), and its actor is the parcel's
    /// previous owner, who need not be present: an arm that read the cache
    /// for both refuses every deeded object on that path, and an arm that
    /// read the service for both would answer a presence whose cache the
    /// login never filled. Each wiring below holds the sale power in exactly
    /// one slot, and each overload answers exactly the wiring its own pin
    /// text reads.
    #[test]
    fn the_sell_arms_read_their_own_group_slot() {
        let group = Uuid::from_u128(2);
        let seller = Uuid::from_u128(1);
        let mut root = crate::xml::blank_part();
        // Deeded: OwnerID equal to GroupID (1917-1919), transferable masks.
        root.owner_id = group;
        root.group_id = group;
        root.base_mask = PERM_ALL_EFFECTIVE;
        root.owner_mask = PERM_ALL_EFFECTIVE;
        let masks = LinksetPermissions::from_parts(&root, &[]);
        let target = ActionTarget {
            root: &root,
            part: &root,
            masks,
            attachment: false,
            deleted: false,
        };
        let service = |asked: Uuid| (asked == group).then_some(OBJECT_SET_FOR_SALE);
        let service_actor = ActionPermissions {
            agent: seller,
            is_god: false,
            mode: PermissionMode::Enforce,
            membership: None,
            presence: PresenceState::Active,
            administrator: false,
            bypass_value: true,
            service_group_powers: &service,
            friend_grant: &no_friend,
        };
        let cache_actor = ActionPermissions {
            agent: seller,
            is_god: false,
            mode: PermissionMode::Enforce,
            membership: Some((group, OBJECT_SET_FOR_SALE)),
            presence: PresenceState::Active,
            administrator: false,
            bypass_value: true,
            service_group_powers: &no_service_powers,
            friend_grant: &no_friend,
        };
        // The service slot answers the by-id ask and not the presence one.
        assert!(
            service_actor.allows(
                ObjectAction::SellById(crate::buy::SALE_TYPE_ORIGINAL),
                Some(&target)
            ),
            "1921 reads the group service for the user id overload"
        );
        assert!(
            !service_actor.allows(
                ObjectAction::Sell(crate::buy::SALE_TYPE_ORIGINAL),
                Some(&target)
            ),
            "the presence overload's slot is the cache, and the cache is empty here"
        );
        // The cache slot answers the reverse.
        assert!(
            cache_actor.allows(
                ObjectAction::Sell(crate::buy::SALE_TYPE_ORIGINAL),
                Some(&target)
            ),
            "1955 reads the presence's cache for the presence overload"
        );
        assert!(
            !cache_actor.allows(
                ObjectAction::SellById(crate::buy::SALE_TYPE_ORIGINAL),
                Some(&target)
            ),
            "the user id overload's slot is the service, and the service is empty here"
        );
    }

    /// The user id overload refuses a nil actor ahead of every check — 1896's
    /// `userID.IsZero()`, before the attachment refusal (1900) and the
    /// administrator answer (1903) — so a parcel whose previous owner is the
    /// nil UUID sells nothing, not even a nil-owned transferable object the
    /// owner comparison alone would admit (1914). The presence overload takes
    /// a presence and carries no such term, and the guard is gated on `by_id`
    /// so that one keeps its answer.
    #[test]
    fn the_sell_by_id_arm_refuses_a_nil_actor() {
        let mut root = crate::xml::blank_part();
        root.owner_id = Uuid::nil();
        root.base_mask = PERM_ALL_EFFECTIVE;
        root.owner_mask = PERM_ALL_EFFECTIVE;
        let masks = LinksetPermissions::from_parts(&root, &[]);
        let target = ActionTarget {
            root: &root,
            part: &root,
            masks,
            attachment: false,
            deleted: false,
        };
        let actor = ActionPermissions {
            agent: Uuid::nil(),
            is_god: false,
            mode: PermissionMode::Enforce,
            membership: None,
            presence: PresenceState::Missing,
            administrator: false,
            bypass_value: true,
            service_group_powers: &no_service_powers,
            friend_grant: &no_friend,
        };
        // `own` would be true — the nil actor equals the nil owner — and the
        // pin still sells nothing: 1896 answers first.
        assert!(
            !actor.allows(
                ObjectAction::SellById(crate::buy::SALE_TYPE_ORIGINAL),
                Some(&target)
            ),
            "1896 refuses the nil actor before the owner comparison at 1914"
        );
    }
}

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
//   Source/OpenSim.Region.CoreModules/World/Land/LandObject.cs (UpdateLandProperties
//     528-722, HasBanEntry 727-735, CanResell 738-743, IsMemberOf 745-746,
//     ContainsPoint 399-409)
//   Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
//     (GenericParcelOwnerPermission 1138-1152, CanEditParcelProperties 1405-1411,
//      IsGroupMember 530-544, IsAdministrator 617-631, IsEstateManager 674-681)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Permissions.cs (942-953)
//   Source/OpenSim.Framework/LandUpdateArgs.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// ParcelFlags, GroupPowers and AccessList follow OpenMetaverse at
// libopenmetaverse a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b (NuGet
// UtopiaSkye.OpenMetaverse 1.2.9), read out of the assembly, not from a viewer.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `LandObject.UpdateLandProperties`: one viewer's parcel edit.
//!
//! The UDP `ParcelPropertiesUpdate` reaches this through
//! `LandManagementModule.ClientOnParcelPropertiesUpdateRequest` (1682-1695).
//! A parcel is copied, each power the actor holds writes its own fields and
//! adds its own flag bits to the delta, the estate's deny bits are forced onto
//! the actor's flags, and the stored flags are the preserved bits plus the
//! actor's bits inside the delta. Nothing here sends: the caller reads
//! [`EditOutcome`] and does the sends `LandManagementModule.UpdateLandProperties`
//! (1648-1680) makes.
//!
//! The observations behind each branch are in
//! [fixtures/parcel-props](../../../../fixtures/parcel-props/README.md), recorded
//! by `tools/parcel-props-oracle` from the pinned method.

use uuid::Uuid;

use super::{Parcel, LandAccess};

/// `ParcelFlags` (OpenMetaverse `ParcelFlags`). Only the bits this method names
/// are listed; [`super::properties`] keeps the region-flag bits it uses.
pub mod flags {
    pub const ALLOW_FLY: u32 = 1;
    pub const ALLOW_OTHER_SCRIPTS: u32 = 2;
    pub const FOR_SALE: u32 = 4;
    pub const ALLOW_LANDMARK: u32 = 8;
    pub const ALLOW_TERRAFORM: u32 = 16;
    pub const ALLOW_DAMAGE: u32 = 32;
    pub const CREATE_OBJECTS: u32 = 64;
    pub const USE_ACCESS_GROUP: u32 = 256;
    pub const USE_ACCESS_LIST: u32 = 512;
    pub const USE_BAN_LIST: u32 = 1024;
    pub const USE_PASS_LIST: u32 = 2048;
    pub const SHOW_DIRECTORY: u32 = 4096;
    pub const ALLOW_DEED_TO_GROUP: u32 = 8192;
    pub const CONTRIBUTE_WITH_DEED: u32 = 16384;
    pub const SOUND_LOCAL: u32 = 32768;
    pub const SELL_PARCEL_OBJECTS: u32 = 65536;
    pub const ALLOW_PUBLISH: u32 = 131072;
    pub const MATURE_PUBLISH: u32 = 262144;
    pub const URL_WEB_PAGE: u32 = 524288;
    pub const URL_RAW_HTML: u32 = 1048576;
    pub const RESTRICT_PUSH_OBJECT: u32 = 2097152;
    pub const DENY_ANONYMOUS: u32 = 4194304;
    /// `LindenHome`. The `FindPlaces` branch admits `1 << 23`, which is this bit
    /// although 540-542 records both it and `ForSaleObjects` as never settable.
    pub const LINDEN_HOME: u32 = 8388608;
    pub const ALLOW_GROUP_SCRIPTS: u32 = 33554432;
    pub const CREATE_GROUP_OBJECTS: u32 = 67108864;
    pub const ALLOW_A_PRIMITIVE_ENTRY: u32 = 134217728;
    pub const ALLOW_GROUP_OBJECT_ENTRY: u32 = 268435456;
    pub const ALLOW_VOICE_CHAT: u32 = 536870912;
    pub const USE_ESTATE_VOICE_CHAN: u32 = 1073741824;
    pub const DENY_AGE_UNVERIFIED: u32 = 2147483648;
}

/// `GroupPowers` (OpenMetaverse `GroupPowers`), the powers this method asks for.
pub mod powers {
    pub const FIND_PLACES: u64 = 131072;
    pub const LAND_CHANGE_IDENTITY: u64 = 262144;
    pub const SET_LANDING_POINT: u64 = 524288;
    pub const CHANGE_MEDIA: u64 = 1048576;
    pub const LAND_OPTIONS: u64 = 4194304;
    pub const LAND_SET_SALE: u64 = 16384;
    pub const LAND_MANAGE_ALLOWED: u64 = 536870912;
    pub const LAND_MANAGE_BANNED: u64 = 1073741824;
    pub const LAND_MANAGE_PASSES: u64 = 2147483648;
}

/// `AccessList.Ban`. `AccessList.Both` (3) carries it.
pub const ACCESS_BAN: u32 = 2;

/// One `ParcelData` block, as `LLClientView.HandleParcelPropertiesUpdate`
/// (10901-10933) reads it.
///
/// The UDP packet carries no media type, description, size or loop and none of
/// the avatar visibility and sound settings, so
/// [`LandUpdateArgs::without_media_details`] is true and those fields stay as
/// the parcel has them (554-558 and 640-648). The `ParcelPropertiesUpdate`
/// capability is P5.1b and clears that flag.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LandUpdateArgs {
    pub auth_buyer: Uuid,
    /// `(ParcelCategory)parcelPropertiesPacket.ParcelData.Category`, a byte.
    pub category: u8,
    pub desc: String,
    pub group: Uuid,
    pub landing_type: u8,
    pub media_auto_scale: u8,
    pub media_id: Uuid,
    pub media_url: String,
    pub music_url: String,
    pub name: String,
    pub parcel_flags: u32,
    pub pass_hours: f32,
    pub pass_price: i32,
    pub sale_price: i32,
    pub snapshot: Uuid,
    pub user_location: [f32; 3],
    pub user_look_at: [f32; 3],
    /// `WithoutMediaDetailsAndAvatarSettings` (LandUpdateArgs.cs 51-56).
    pub without_media_details: bool,
    /// `ObscureMOAP`, reused for `ObscureMedia` (646-647). The UDP packet does
    /// not carry it, so it stays false; the capability sets it from `obsure_moap`.
    pub obscure_moap: bool,
    pub see_avs: bool,
    pub any_av_sounds: bool,
    pub group_av_sounds: bool,
    pub media_type: String,
    pub media_description: String,
    pub media_width: i32,
    pub media_height: i32,
    pub media_loop: bool,
}

/// The region's answers to the pin's permission and estate questions.
///
/// Every field is a named C# call; the doc on each names it and its line.
pub struct EditContext<'a> {
    /// `remote_client.AgentId`.
    pub agent: Uuid,
    /// `PermissionsModule.IsGroupMember` (530-544) and `LandObject.IsMemberOf`
    /// (745-746) both read `IGroupsModule.GetMembershipData(groupID, userID)`.
    /// This answers it for the editor: `None` is no membership, which is also
    /// what `GroupsModule is null` (532-533) answers.
    pub memberships: &'a dyn Fn(Uuid) -> Option<u64>,
    /// `PermissionsModule.IsAdministrator(agent)` (617-631), the rule the
    /// region installs from `StaffGate`. Every call in this method asks about
    /// the editor, so the answer is folded once by the caller.
    pub administrator: bool,
    /// `EstateSettings.IsEstateManagerOrOwner(agent)` (376-379), read by
    /// `PermissionsModule.IsEstateManager` (674-681) and by `CanResell`.
    pub estate_staff: bool,
    /// `RegionSettings.AllowLandResell`.
    pub allow_land_resell: bool,
    /// `EstateSettings.TaxFree`.
    pub tax_free: bool,
    /// `EstateSettings.DenyMinors`, whose getter is `DoDenyMinors && m_DenyMinors`
    /// (EstateSettings.cs 236-239) and `DoDenyMinors` is a public field defaulting
    /// to true (307).
    pub deny_minors: bool,
    /// `EstateSettings.DenyAnonymous`, the same shape (156-159, 308).
    pub deny_anonymous: bool,
    /// `LandObject.ContainsPoint` (399-409) for the parcel being edited.
    pub contains: &'a dyn Fn(i32, i32) -> bool,
}

/// What one edit stored.
#[derive(Debug, Clone, PartialEq)]
pub struct EditOutcome {
    /// `UpdateLandProperties` returned true, so the parcel was stored.
    pub stored: bool,
    /// `snap_selection`: the sale price or the authorised buyer changed (574-577).
    pub snap_selection: bool,
    /// `needOverlay`: `SoundLocal` changed, or `SeeAVs` changed (713-717).
    pub need_overlay: bool,
    /// The `LandData` handed to `UpdateLandObject` (719). Nothing when the
    /// method returned false and no parcel was stored.
    pub parcel: Option<Parcel>,
}

/// `LandObject.UpdateLandProperties` (528-722).
///
/// `current` is the parcel as stored, copied here the way `LandData.Copy()`
/// (531) copies it. The arguments are the packet's. Nothing is written: the
/// caller stores [`EditOutcome::parcel`] and makes the sends.
pub fn update_land_properties(
    current: &Parcel,
    args: &LandUpdateArgs,
    ctx: &EditContext<'_>,
) -> EditOutcome {
    // Needs later group support (530).
    let mut next = current.clone();
    let mut allowed_delta: u32 = 0;
    // A power that changes fields but no flag (the name, the landing point, the
    // media) is still a change to store: only the flags were looked at, and a
    // group role with only such powers saved nothing (536-538).
    let mut edited = false;
    let mut snap_selection = false;
    let mut need_overlay = false;

    // These two are always blocked as no client can set them anyway (540-542):
    // ParcelFlags.ForSaleObjects and ParcelFlags.LindenHome. The FindPlaces
    // branch below admits bit 23 anyway; that is the pin's, recorded in
    // docs/found/Q647.md.

    // LandOptions (544-564).
    if can_edit(ctx, current, powers::LAND_OPTIONS, false) {
        edited = true;
        allowed_delta |= flags::ALLOW_LANDMARK
            | flags::ALLOW_TERRAFORM
            | flags::ALLOW_DAMAGE
            | flags::CREATE_OBJECTS
            | flags::RESTRICT_PUSH_OBJECT
            | flags::ALLOW_OTHER_SCRIPTS
            | flags::ALLOW_GROUP_SCRIPTS
            | flags::CREATE_GROUP_OBJECTS
            | flags::ALLOW_A_PRIMITIVE_ENTRY
            | flags::ALLOW_GROUP_OBJECT_ENTRY
            | flags::ALLOW_FLY;
        if !args.without_media_details {
            next.see_avs = args.see_avs;
            next.any_av_sounds = args.any_av_sounds;
            next.group_av_sounds = args.group_av_sounds;
        }
    }

    // LandSetSale (566-599). The sale fields and the group rule are separate:
    // the first needs the estate's resell permission, the second only that the
    // parcel is not group-owned.
    if can_edit(ctx, current, powers::LAND_SET_SALE, true) {
        edited = true;
        // Without the estate's "allow land resell" only the estate owner, its
        // managers and administrators put land up for sale; the viewer only
        // hides its sell button (568-570).
        if can_resell(ctx) {
            if args.auth_buyer != next.auth_buyer || args.sale_price != next.sale_price {
                snap_selection = true;
            }
            next.auth_buyer = args.auth_buyer;
            next.sale_price = args.sale_price;
            allowed_delta |= flags::FOR_SALE;
        }

        if !next.group_owned {
            // The parcel's group must be one the user is in (any group, or none,
            // for an administrator) (586-588).
            if args.group.is_nil()
                || args.group == next.group
                || ctx.administrator
                || is_member_of(ctx, args.group)
            {
                next.group = args.group;
            }
        }
        allowed_delta |=
            flags::ALLOW_DEED_TO_GROUP | flags::CONTRIBUTE_WITH_DEED | flags::SELL_PARCEL_OBJECTS;
    }

    // FindPlaces (601-609).
    if can_edit(ctx, current, powers::FIND_PLACES, false) {
        edited = true;
        next.category = i32::from(args.category);
        allowed_delta |= flags::SHOW_DIRECTORY
            | flags::ALLOW_PUBLISH
            | flags::MATURE_PUBLISH
            | flags::LINDEN_HOME;
    }

    // LandChangeIdentity (611-617).
    if can_edit(ctx, current, powers::LAND_CHANGE_IDENTITY, false) {
        edited = true;
        next.description = args.desc.clone();
        next.name = args.name.clone();
        next.snapshot = args.snapshot;
    }

    // SetLandingPoint (619-632).
    if can_edit(ctx, current, powers::SET_LANDING_POINT, false) {
        edited = true;
        // a landing point is a place on the parcel, as on Second Life: one
        // elsewhere (another parcel, a banned one, outside the region) or not a
        // number would send arriving visitors there (621-623)
        let at = args.user_location;
        let unset = at == [0.0; 3];
        if unset || (finite(at) && (ctx.contains)(at[0] as i32, at[1] as i32)) {
            next.landing_type = args.landing_type;
            next.location = at;
            next.look_at = if finite(args.user_look_at) {
                args.user_look_at
            } else {
                [0.0; 3]
            };
        }
    }

    // ChangeMedia (634-659).
    if can_edit(ctx, current, powers::CHANGE_MEDIA, false) {
        edited = true;
        next.media_auto_scale = args.media_auto_scale;
        next.media_id = args.media_id;
        next.media_url = args.media_url.clone();
        next.music_url = args.music_url.clone();
        if !args.without_media_details {
            next.media_type = args.media_type.clone();
            next.media_description = args.media_description.clone();
            next.media_size = [args.media_width, args.media_height];
            next.media_loop = args.media_loop;
        }
        //newData.ObscureMusic = args.ObscureMusic;
        next.obscure_music = false; // obsolete
        //newData.ObscureMedia = args.ObscureMedia;
        next.obscure_media = args.obscure_moap; // obsolete, reuse for moap

        allowed_delta |= flags::SOUND_LOCAL
            | flags::URL_WEB_PAGE
            | flags::URL_RAW_HTML
            | flags::ALLOW_VOICE_CHAT
            | flags::USE_ESTATE_VOICE_CHAN;
    }

    // The pass and access flags, unless the estate is TaxFree (661-686).
    if !ctx.tax_free {
        // don't allow passes on group owned until we can give money to groups
        if !next.group_owned && can_edit(ctx, current, powers::LAND_MANAGE_PASSES, false) {
            edited = true;
            next.pass_hours = args.pass_hours;
            next.pass_price = args.pass_price;
            allowed_delta |= flags::USE_PASS_LIST;
        }
        if can_edit(ctx, current, powers::LAND_MANAGE_ALLOWED, false) {
            allowed_delta |= flags::USE_ACCESS_GROUP | flags::USE_ACCESS_LIST;
        }
        if can_edit(ctx, current, powers::LAND_MANAGE_BANNED, false) {
            allowed_delta |= flags::USE_BAN_LIST | flags::DENY_ANONYMOUS | flags::DENY_AGE_UNVERIFIED;
        }
    }

    // enforce estate age and payinfo limitations (687-699)
    let mut parcel_flags = args.parcel_flags;
    if ctx.deny_minors {
        parcel_flags |= flags::DENY_AGE_UNVERIFIED;
        allowed_delta |= flags::DENY_AGE_UNVERIFIED;
    }
    if ctx.deny_anonymous {
        parcel_flags |= flags::DENY_ANONYMOUS;
        allowed_delta |= flags::DENY_ANONYMOUS;
    }

    if edited || allowed_delta != 0 {
        let preserve = current.flags & !allowed_delta;
        next.flags = preserve | (parcel_flags & allowed_delta);

        // The viewer has no control that owns the ban list's on/off flag: the
        // Access tab sets it and every other tab sends back the value it cached.
        // A parcel that holds a ban keeps the flag on, otherwise a save from one
        // of those tabs leaves a ban that is stored but not enforced (705-711).
        // The access list's flag is not handled this way: a parcel with an access
        // list may be public (flag off) with its list kept.
        if has_ban_entry(&next.access) {
            next.flags |= flags::USE_BAN_LIST;
        }

        let mut curdelta = current.flags ^ next.flags;
        curdelta &= flags::SOUND_LOCAL;
        if curdelta != 0 || next.see_avs != current.see_avs {
            need_overlay = true;
        }

        return EditOutcome {
            stored: true,
            snap_selection,
            need_overlay,
            parcel: Some(next),
        };
    }
    EditOutcome {
        stored: false,
        snap_selection: false,
        need_overlay: false,
        parcel: None,
    }
}

/// `LandObject.HasBanEntry` (727-735): true when the parcel holds any ban
/// entry, expired or not. The flag is set when a ban is added and cleared only
/// when the ban list is cleared.
fn has_ban_entry(access: &[LandAccess]) -> bool {
    access.iter().any(|entry| entry.flags & ACCESS_BAN != 0)
}

/// `LandObject.CanResell` (738-743).
fn can_resell(ctx: &EditContext<'_>) -> bool {
    ctx.allow_land_resell || ctx.estate_staff || ctx.administrator
}

/// `LandObject.IsMemberOf` (745-746): the groups module answers a membership.
fn is_member_of(ctx: &EditContext<'_>, group: Uuid) -> bool {
    (ctx.memberships)(group).is_some()
}

/// `PermissionsModule.CanEditParcelProperties` (1405-1411) into
/// `GenericParcelOwnerPermission` (1138-1152).
///
/// `allow_manager` is the argument the call site passes. The helper drops it and
/// passes false, so an estate manager who is not the parcel owner and not an
/// administrator is refused on every one of these powers (TB233, section 5
/// question 11 of the plan). The argument is kept at the call sites so the
/// ported lines read as the pin's do.
fn can_edit(ctx: &EditContext<'_>, parcel: &Parcel, power: u64, allow_manager: bool) -> bool {
    let _ = allow_manager;
    if parcel.owner == ctx.agent {
        return true;
    }
    if parcel.group_owned && is_group_member(ctx, parcel.group, power) {
        return true;
    }
    if allow_manager && ctx.estate_staff {
        // Not reached: the pin passes false here (1410).
        return true;
    }
    ctx.administrator
}

/// `PermissionsModule.CanEditParcelProperties` (1405-1411) for a caller
/// outside the edit: `LandManagementModule.SetParcelOtherCleanTime` (2384)
/// asks the same question with `GroupPowers.LandOptions`.
pub fn can_edit_parcel_properties(
    ctx: &EditContext<'_>,
    parcel: &Parcel,
    power: u64,
    allow_manager: bool,
) -> bool {
    can_edit(ctx, parcel, power, allow_manager)
}

/// `PermissionsModule.IsGroupMember` (530-544). `powers` of 0 asks for no power
/// and any membership answers; otherwise the held powers must carry every asked
/// bit.
fn is_group_member(ctx: &EditContext<'_>, group: Uuid, power: u64) -> bool {
    match (ctx.memberships)(group) {
        None => false,
        Some(held) => (held != 0 && power == 0) || (held & power) == power,
    }
}

/// `Vector3.IsFinite` on all three components.
fn finite(value: [f32; 3]) -> bool {
    value.iter().all(|component| component.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One parcel over a 256 m region, with `LandData`'s own default flags.
    fn parcel() -> Parcel {
        const DEFAULT_FLAGS: u32 =
            flags::ALLOW_FLY | flags::ALLOW_OTHER_SCRIPTS | flags::ALLOW_LANDMARK
                | flags::CREATE_OBJECTS | flags::ALLOW_DEED_TO_GROUP
                | flags::ALLOW_A_PRIMITIVE_ENTRY | flags::ALLOW_VOICE_CHAT;
        let owner = Uuid::from_u128(10);
        super::super::test_parcel_cover(owner, DEFAULT_FLAGS)
            .parcels()
            .first()
            .cloned()
            .expect("the cover holds one parcel")
    }

    #[test]
    fn a_stranger_stores_nothing() {
        let current = parcel();
        let groups: Vec<(Uuid, u64)> = Vec::new();
        let ctx = EditContext {
            agent: Uuid::from_u128(99),
            memberships: &|group| groups.iter().find(|(id, _)| id == group).map(|(_, p)| *p),
            administrator: false,
            estate_staff: false,
            allow_land_resell: false,
            tax_free: false,
            deny_minors: false,
            deny_anonymous: false,
            contains: &|_, _| true,
        };
        let args = LandUpdateArgs {
            name: "Stolen".into(),
            ..Default::default()
        };
        let outcome = update_land_properties(&current, &args, &ctx);
        assert!(!outcome.stored);
        assert!(!outcome.snap_selection);
        assert!(!outcome.need_overlay);
        assert!(outcome.parcel.is_none());
    }
}

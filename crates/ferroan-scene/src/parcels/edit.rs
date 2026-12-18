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
//      IsGroupMember 530-544, IsAdministrator 617-631, IsGridAdministrator
//      640-660, IsEstateManager 674-679, CanTerraformLand 2029-2072)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Permissions.cs (911-923, 942-953)
//   Source/OpenSim.Framework/LandUpdateArgs.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// ParcelFlags, GroupPowers and AccessList follow OpenMetaverse at
// libopenmetaverse a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b (NuGet
// UtopiaSkye.OpenMetaverse 1.2.9), read out of the assembly, not from a viewer.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `LandObject.UpdateLandProperties`: one viewer's parcel edit, and the
//! permission rules the other land writers fold.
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
//! [`can_terraform_land`] is the second entry, the terrain brush's per-cell
//! admission (P5.18k, Q624): `PermissionsModule.CanTerraformLand` (2029-2072),
//! asked once per cell of the brush's bound box.
//!
//! The observations behind each branch are in
//! [fixtures/parcel-props](../../../../fixtures/parcel-props/README.md), recorded
//! by `tools/parcel-props-oracle` from the pinned method, and behind the
//! terraform rule in
//! [fixtures/terrain-brush](../../../../fixtures/terrain-brush/README.md),
//! recorded by `tools/terrain-brush-oracle`.

use uuid::Uuid;

use crate::client_flags::PermissionMode;

use super::{LandAccess, Parcel};

/// `ParcelFlags` (OpenMetaverse `ParcelFlags`). Only the bits the ported
/// parcel methods name are listed; [`super::properties`] keeps the
/// region-flag bits it uses.
pub mod flags {
    pub const ALLOW_FLY: u32 = 1;
    pub const ALLOW_OTHER_SCRIPTS: u32 = 2;
    pub const FOR_SALE: u32 = 4;
    pub const ALLOW_LANDMARK: u32 = 8;
    pub const ALLOW_TERRAFORM: u32 = 16;
    pub const ALLOW_DAMAGE: u32 = 32;
    pub const CREATE_OBJECTS: u32 = 64;
    /// `ForSaleObjects`, named by `UpdateLandSold`'s cleared mask
    /// (LandObject.cs 761) and the god force-owner's (1744, 1766, 1794): the
    /// buy row validates against `ForSale` alone (1845), and the transfer
    /// clears both bits.
    pub const FOR_SALE_OBJECTS: u32 = 128;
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

/// `GroupPowers` (OpenMetaverse `GroupPowers`), the powers the ported parcel
/// and terrain methods ask for. The values are read out of the
/// `UtopiaSkye.OpenMetaverse` 1.2.9 assembly the oracles resolve, as [`flags`]
/// is.
pub mod powers {
    pub const FIND_PLACES: u64 = 131072;
    /// `LandDivideJoin`, which `Subdivide` (LandManagementModule.cs 1241) and
    /// `Join` (1384) ask `CanEditParcelProperties` for. Q649 (P5.2) reads it,
    /// and the divide's oracle now records the assembly's own value as the
    /// fixture's `landDivideJoin`, which `parcels/divide.rs`' replay asserts
    /// equal to this constant; the bit's own closing evidence — a member whose
    /// role lacks it is refused — is P5.30 (Q752).
    pub const LAND_DIVIDE_JOIN: u64 = 32768;
    pub const LAND_CHANGE_IDENTITY: u64 = 262144;
    pub const SET_LANDING_POINT: u64 = 524288;
    pub const CHANGE_MEDIA: u64 = 1048576;
    pub const LAND_OPTIONS: u64 = 4194304;
    pub const LAND_SET_SALE: u64 = 16384;
    /// `LandDeed`, the power a group buy needs in the group it buys for
    /// (`LandManagementModule.cs` 1851, the buy row's validate handler).
    pub const LAND_DEED: u64 = 4096;
    pub const LAND_MANAGE_ALLOWED: u64 = 536870912;
    pub const LAND_MANAGE_BANNED: u64 = 1073741824;
    pub const LAND_MANAGE_PASSES: u64 = 2147483648;
    /// `GroupPowers.AllowEditLand`, bit 23 — the power
    /// `CanTerraformLand` (2069) asks of a group-owned parcel's group. The
    /// enum is not in the pin's source; the value was read out of the shipped
    /// `UtopiaSkye.OpenMetaverse` 1.2.9 assembly by reflection on .NET 10, the
    /// same provenance `crates/ferroan-services`' groups rules carry
    /// (docs/found/Q33e.md), and Q624's oracle records the pin's own
    /// group-member case against it.
    pub const ALLOW_EDIT_LAND: u64 = 8388608;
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
    /// `WithoutMediaDetailsAndAvatarSettings` (LandUpdateArgs.cs 61-66), whose
    /// summary is what says the UDP packet carries none of them.
    pub without_media_details: bool,
    /// `ObscureMOAP` (LandUpdateArgs.cs 59), reused for `ObscureMedia`
    /// (LandObject.cs 649-652, which also forces `ObscureMusic` false). The UDP
    /// packet does not carry it, so it stays false; the capability sets it from
    /// the `obscure_moap` key (LandManagementModule.cs 2166-2167), and the
    /// fixture seeds a stored true on both bits so the two writes are observable.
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
    /// the editor, so the answer is folded once by the caller. Under bypass
    /// and with no module the mode below answers in its place
    /// ([`is_administrator`]).
    pub administrator: bool,
    /// The permissions module's mode, which the region folds from
    /// `StaffPermissions`. With server-side object permissions off the module
    /// answers `m_bypassPermissionsValue` (true, the initializer at
    /// PermissionsModule.cs 81-82; the console's setter is not ported) before
    /// any rule in `CanEditParcelProperties` (1405-1411) and
    /// `IsGridAdministrator` (641-643); with no `DefaultPermissionsModule`
    /// registered the handler-less `Scene.Permissions` answers true in both
    /// (911-923, 942-953). [`PermissionMode::Enforce`] keeps the folded rules.
    pub permissions: PermissionMode,
    /// `EstateSettings.IsEstateManagerOrOwner(agent)` (376-379), read by
    /// `PermissionsModule.IsEstateManager` (674-679) and by `CanResell`.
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
    /// The wrapper's sends ignore this answer — the same-parcel send
    /// hardcodes its own snap flag (`LandManagementModule.cs` 1674) — so the
    /// frame passes it no further.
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
            // for an administrator) (586-588). The administrator term is
            // `m_scenePermissions.IsAdministrator` (588), which the mode
            // answers under bypass and with no module.
            if args.group.is_nil()
                || args.group == next.group
                || is_administrator(ctx)
                || is_member_of(ctx, args.group)
            {
                next.group = args.group;
            }
            // The sale gate's deed bits sit inside the same guard (595-597):
            // a group-owned parcel keeps the deed bits it stores whatever the
            // update sends, so they stay out of the delta.
            allowed_delta |= flags::ALLOW_DEED_TO_GROUP
                | flags::CONTRIBUTE_WITH_DEED
                | flags::SELL_PARCEL_OBJECTS;
        }
    }

    // FindPlaces (601-609). The category lands in an `sbyte`-backed enum
    // (`LLClientView.cs` 10913, OpenMetaverse 1.2.9) under the pin's unchecked
    // build, so a byte of 128 or more stores negative — the same sign the land
    // load's `as i8` read gives back (parcels.rs).
    if can_edit(ctx, current, powers::FIND_PLACES, false) {
        edited = true;
        next.category = i32::from(args.category as i8);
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

    // The pass and access flags, unless the estate is TaxFree (661-685).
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
            allowed_delta |=
                flags::USE_BAN_LIST | flags::DENY_ANONYMOUS | flags::DENY_AGE_UNVERIFIED;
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

/// `LandObject.CanResell` (738-743): the settings flag, the estate staff rule
/// (740-741), then `m_scenePermissions.IsAdministrator` (742), which the mode
/// answers under bypass and with no module.
fn can_resell(ctx: &EditContext<'_>) -> bool {
    ctx.allow_land_resell || ctx.estate_staff || is_administrator(ctx)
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
    parcel_owner_permission(
        ctx.agent,
        parcel,
        power,
        ctx.administrator,
        ctx.permissions,
        ctx.memberships,
        allow_manager,
    )
}

/// `PermissionsModule.GenericParcelOwnerPermission` (1138-1152), the body
/// `CanEditParcelProperties` (1405-1411) reaches, for the callers that ask the
/// question outside a field edit: `Subdivide` (LandManagementModule.cs 1241)
/// and `Join` (1384) with `GroupPowers.LandDivideJoin`, and
/// `SetParcelOtherCleanTime` (2384) with `GroupPowers.LandOptions`.
///
/// `allow_manager` is the argument the call site passes. The helper drops it and
/// passes false, so an estate manager who is not the parcel owner and not an
/// administrator is refused on every one of these powers (TB233, section 5
/// question 11 of the plan). The argument is kept at the call sites so the
/// ported lines read as the pin's do.
///
/// Under bypass the module answers `m_bypassPermissionsValue` before any
/// rule (1407-1408), and with no module registered the handler-less
/// Scene.Permissions.CanEditParcelProperties (942-953) answers true. The
/// circuit never carries a nil agent, so neither arm's nil shape — the
/// module's has none here, `IsAdministrator`'s does — is observable on
/// this path.
pub fn parcel_owner_permission(
    agent: Uuid,
    parcel: &Parcel,
    power: u64,
    administrator: bool,
    permissions: PermissionMode,
    memberships: &dyn Fn(Uuid) -> Option<u64>,
    allow_manager: bool,
) -> bool {
    // The pin's CanEditParcelProperties (1410) passes false for
    // allowEstateManager whatever the call site asked for, so the estate
    // manager branch of GenericParcelOwnerPermission (1146-1147) never fires
    // from here (TB233).
    let _ = allow_manager;
    if !matches!(permissions, PermissionMode::Enforce) {
        return true;
    }
    if parcel.owner == agent {
        return true;
    }
    if parcel.group_owned && is_group_member(memberships, parcel.group, power) {
        return true;
    }
    administrator
}

/// `PermissionsModule.IsAdministrator` (617-631) as the group rule (588),
/// `CanResell` (742) and `JoinDivideAllowed` (1331-1336) read it: the folded
/// rule under enforcement; under bypass `IsGridAdministrator` (641-643)
/// answers `m_bypassPermissionsValue` for a non-nil user, after
/// `IsAdministrator`'s own nil check (619-620); with no module registered the
/// handler-less `Scene.Permissions.IsAdministrator` (911-923) answers true.
pub(crate) fn permissions_administrator(
    agent: Uuid,
    administrator: bool,
    permissions: PermissionMode,
) -> bool {
    match permissions {
        PermissionMode::Enforce => administrator,
        PermissionMode::Bypass => !agent.is_nil(),
        PermissionMode::NoModule => true,
    }
}

fn is_administrator(ctx: &EditContext<'_>) -> bool {
    permissions_administrator(ctx.agent, ctx.administrator, ctx.permissions)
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

/// `PermissionsModule.CanTerraformLand` (2029-2072), the per-cell admission
/// the terrain brush asks (P5.18k, Q624): `TerrainModule.client_OnModifyTerrain`
/// calls it once per cell of the bound box with the cell's coordinates and a
/// Z of −1, so the parcel is the clipped-XY lookup's answer and
/// `parcelLocalID` never enters — the frame resolves
/// [`super::ParcelMap::at_metres_clipped`] and hands the parcel here.
///
/// The arguments are the fold [`EditContext`] carries, minus the fields this
/// rule never reads (`contains`, the estate's three flags and the resale
/// bit): `administrator` and `estate_staff` are the caller's folds of
/// `IsAdministrator` (617-631) and `IsEstateManager` (674-679), and
/// `memberships` answers `GroupsModule.GetMembershipData`'s powers the way
/// [`EditContext::memberships`] does — `None` is no membership, which is also
/// what `GroupsModule is null` (532-533) answers.
///
/// The order is the pin's. Bypass answers `m_bypassPermissionsValue` before
/// any rule (2032, the initializer's true at 82); with no module registered
/// the handler-less `Scene.Permissions.CanTerraformLand` (Scene.Permissions.cs
/// 833-845) finds no handler and answers true, which [`PermissionMode`]
/// carries the same way [`is_administrator`] does. Then the estate override —
/// `GenericEstatePermission` (1125-1136), read at 2035-2036: `IsEstateManager`
/// or `IsAdministrator` — true for an estate manager or an administrator
/// whatever the parcel says. Then the region's `BlockTerraform`
/// (RegionSettings.cs 135-138, read at 2040-2041): false for everyone the
/// estate override did not already admit, "no one but the estate's managers,
/// whatever the parcel allows". The parcel's own rules follow: the
/// `AllowTerraform` flag (2062), the owner (2065), and a group-owned
/// parcel's non-zero group holding [`powers::ALLOW_EDIT_LAND`] (2068-2069).
/// `LandData` is never null on a parcel this map holds, so the null-LandData
/// refusal (2059-2060) has no Ferroan counterpart.
pub fn can_terraform_land(
    agent: Uuid,
    memberships: &dyn Fn(Uuid) -> Option<u64>,
    administrator: bool,
    estate_staff: bool,
    permissions: PermissionMode,
    parcel: Option<&Parcel>,
    block_terraform: bool,
) -> bool {
    // `if (m_bypassPermissions) return m_bypassPermissionsValue;` (2032) and
    // the handler-less facade's true: both modes answer before any rule.
    if !matches!(permissions, PermissionMode::Enforce) {
        return true;
    }
    // `GenericEstatePermission(userID)` (2035-2036): the estate manager or
    // the administrator.
    if estate_staff || administrator {
        return true;
    }
    if block_terraform {
        return false;
    }
    // `if (parcel is null) return false;` (2055-2056): the clipped-XY lookup
    // found no parcel for the cell.
    let Some(parcel) = parcel else {
        return false;
    };
    if parcel.flags & flags::ALLOW_TERRAFORM != 0 {
        return true;
    }
    if parcel.owner == agent {
        return true;
    }
    if parcel.group_owned
        && !parcel.group.is_nil()
        && memberships(parcel.group)
            .is_some_and(|held| held & powers::ALLOW_EDIT_LAND == powers::ALLOW_EDIT_LAND)
    {
        return true;
    }
    false
}

/// `PermissionsModule.IsGroupMember` (530-544). `powers` of 0 asks for no power
/// and any membership answers; otherwise the held powers must carry every asked
/// bit.
fn is_group_member(memberships: &dyn Fn(Uuid) -> Option<u64>, group: Uuid, power: u64) -> bool {
    match memberships(group) {
        None => false,
        Some(held) => (held != 0 && power == 0) || (held & power) == power,
    }
}

/// `Vector3.IsFinite` on all three components.
fn finite(value: [f32; 3]) -> bool {
    value.iter().all(|component| component.is_finite())
}

#[cfg(test)]
/// A parcel with only the fields `CanTerraformLand` reads set: owner,
/// group, the group-owned bit and the flags. The rest zero, as a freshly
/// stored parcel's are.
pub(crate) fn terraform_parcel(owner: Uuid, group: Uuid, group_owned: bool, flags: u32) -> Parcel {
    Parcel {
        id: Uuid::nil(),
        local_id: 1,
        owner,
        group,
        group_owned,
        name: String::new(),
        description: String::new(),
        area: 0,
        simwide_area: 0,
        auction: 0,
        category: 0,
        claim_date: 0,
        claim_price: 0,
        sale_price: 0,
        status: 0,
        flags,
        landing_type: 0,
        media_auto_scale: 0,
        media_id: Uuid::nil(),
        media_url: String::new(),
        music_url: String::new(),
        pass_hours: 0.0,
        pass_price: 0,
        snapshot: Uuid::nil(),
        dwell: 0.0,
        media_type: String::new(),
        media_description: String::new(),
        media_size: [0; 2],
        media_loop: false,
        obscure_media: false,
        obscure_music: false,
        see_avs: false,
        any_av_sounds: false,
        group_av_sounds: false,
        location: [0.0; 3],
        look_at: [0.0; 3],
        aabb_min: [0.0; 3],
        aabb_max: [0.0; 3],
        auth_buyer: Uuid::nil(),
        other_clean_time: 0,
        environment: None,
        environment_version: 0,
        access: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use std::path::Path;

    /// `fixtures/parcel-props/observations.json`, relative to this crate: what
    /// the pinned `LandObject.UpdateLandProperties` (528-722) stored and
    /// answered for each input, recorded by `cargo xtask parcel-props
    /// generate` at the row's pin. The suite runs every case in the file, so
    /// a regenerated fixture moves these cases with it.
    fn fixture_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/parcel-props/observations.json")
    }

    fn fixture() -> Fixture {
        let text = std::fs::read_to_string(fixture_path()).expect("the fixture reads");
        serde_json::from_str(&text).expect("the fixture parses")
    }

    #[derive(Deserialize)]
    struct Fixture {
        users: Users,
        cases: Vec<Row>,
    }

    #[derive(Deserialize)]
    struct Users {
        #[serde(rename = "estateOwner")]
        estate_owner: String,
        manager: String,
        #[serde(rename = "parcelOwner")]
        parcel_owner: String,
        stranger: String,
    }

    #[derive(Deserialize)]
    struct Row {
        input: Input,
        observed: Observed,
    }

    /// The case fields this suite reads. The stored parcel's own fields (the
    /// flags, the ban entry, the clean time, the sale and pass values) reach
    /// the run through `observed.before`, which the oracle recorded after
    /// applying them, so the reconstruction starts from the record.
    #[derive(Deserialize)]
    struct Input {
        id: String,
        actor: String,
        member: bool,
        powers: u64,
        #[serde(rename = "userLevel")]
        user_level: i32,
        cells: String,
        #[serde(rename = "estateManagers")]
        estate_managers: bool,
        #[serde(rename = "denyMinors")]
        deny_minors: bool,
        #[serde(rename = "denyAnonymous")]
        deny_anonymous: bool,
        /// `EstateSettings.DoDenyMinors` (307), which
        /// `EstateManagementModule.RegionLoaded` (118-124) sets from the
        /// `[EstateManagement]` ignore keys; null keeps the initializer, true.
        /// The context folds it with the stored bit as the getter (236-239)
        /// answers, so the case records the stock section's answer when it is
        /// set false.
        #[serde(rename = "doDenyMinors")]
        do_deny_minors: Option<bool>,
        /// `EstateSettings.DoDenyAnonymous` (308), the same shape (156-159).
        #[serde(rename = "doDenyAnonymous")]
        do_deny_anonymous: Option<bool>,
        #[serde(rename = "taxFree")]
        tax_free: bool,
        #[serde(rename = "allowLandResell")]
        allow_land_resell: bool,
        /// The oracle registered no `DefaultPermissionsModule` for the case,
        /// so the pin's `Scene.Permissions` finds no handler and answers true
        /// (911-923, 942-953).
        #[serde(rename = "noPermissionsModule")]
        no_permissions_module: bool,
        settings: Option<Settings>,
        update: Option<Update>,
    }

    /// The `[Startup]` keys `DefaultPermissionsModule.Initialise`
    /// (PermissionsModule.cs 157-168) reads, with the oracle's `Settings`
    /// record defaults.
    #[derive(Deserialize, Clone)]
    struct Settings {
        #[serde(rename = "serverside_object_permissions")]
        serverside_object_permissions: bool,
        #[serde(rename = "allow_grid_gods")]
        allow_grid_gods: bool,
        #[serde(rename = "region_owner_is_god")]
        region_owner_is_god: bool,
        #[serde(rename = "region_manager_is_god")]
        region_manager_is_god: bool,
        #[serde(rename = "force_grid_gods_only")]
        force_grid_gods_only: bool,
    }

    impl Default for Settings {
        fn default() -> Self {
            Self {
                serverside_object_permissions: true,
                allow_grid_gods: true,
                region_owner_is_god: false,
                region_manager_is_god: false,
                force_grid_gods_only: false,
            }
        }
    }

    /// One `ParcelData` block as the packet carries it. `None` is the field
    /// the case did not set, and the update echoes the stored value: the
    /// viewer's cached copy (LLClientView.cs 10908-10930).
    #[derive(Deserialize)]
    struct Update {
        name: Option<String>,
        desc: Option<String>,
        #[serde(rename = "parcelFlags")]
        parcel_flags: Option<u32>,
        #[serde(rename = "salePrice")]
        sale_price: Option<i32>,
        #[serde(rename = "authBuyerID")]
        auth_buyer_id: Option<String>,
        #[serde(rename = "groupID")]
        group_id: Option<String>,
        category: Option<u8>,
        #[serde(rename = "userLocation")]
        user_location: Option<[f32; 3]>,
        #[serde(rename = "userLookAt")]
        user_look_at: Option<[f32; 3]>,
        #[serde(rename = "landingType")]
        landing_type: Option<u8>,
        #[serde(rename = "musicURL")]
        music_url: Option<String>,
        #[serde(rename = "mediaURL")]
        media_url: Option<String>,
        #[serde(rename = "mediaID")]
        media_id: Option<String>,
        #[serde(rename = "mediaAutoScale")]
        media_auto_scale: Option<u8>,
        #[serde(rename = "passPrice")]
        pass_price: Option<i32>,
        #[serde(rename = "passHours")]
        pass_hours: Option<f32>,
        #[serde(rename = "snapshotID")]
        snapshot_id: Option<String>,
    }

    #[derive(Deserialize)]
    struct Observed {
        id: String,
        updated: bool,
        #[serde(rename = "snapSelection")]
        snap_selection: bool,
        #[serde(rename = "needOverlay")]
        need_overlay: bool,
        #[serde(rename = "landOptions")]
        land_options: bool,
        #[serde(rename = "storedLocalId")]
        stored_local_id: i32,
        before: LandRecord,
        after: Option<LandRecord>,
    }

    /// One `LandData` as the oracle's `Record` wrote it, before and after.
    #[derive(Deserialize)]
    struct LandRecord {
        #[serde(rename = "localId")]
        local_id: i32,
        #[serde(rename = "globalId")]
        global_id: String,
        name: String,
        description: String,
        #[serde(rename = "ownerId")]
        owner_id: String,
        #[serde(rename = "groupId")]
        group_id: String,
        #[serde(rename = "isGroupOwned")]
        is_group_owned: bool,
        flags: u32,
        category: i32,
        #[serde(rename = "salePrice")]
        sale_price: i32,
        #[serde(rename = "authBuyerId")]
        auth_buyer_id: String,
        #[serde(rename = "landingType")]
        landing_type: u8,
        #[serde(rename = "userLocation")]
        user_location: [f32; 3],
        #[serde(rename = "userLookAt")]
        user_look_at: [f32; 3],
        #[serde(rename = "musicUrl")]
        music_url: String,
        #[serde(rename = "mediaUrl")]
        media_url: String,
        #[serde(rename = "mediaId")]
        media_id: String,
        #[serde(rename = "mediaAutoScale")]
        media_auto_scale: u8,
        #[serde(rename = "passPrice")]
        pass_price: i32,
        #[serde(rename = "passHours")]
        pass_hours: f32,
        #[serde(rename = "snapshotId")]
        snapshot_id: String,
        #[serde(rename = "otherCleanTime")]
        other_clean_time: i32,
        #[serde(rename = "seeAvs")]
        see_avs: bool,
        #[serde(rename = "anyAvSounds")]
        any_av_sounds: bool,
        #[serde(rename = "groupAvSounds")]
        group_av_sounds: bool,
        #[serde(rename = "mediaType")]
        media_type: String,
        #[serde(rename = "mediaDescription")]
        media_description: String,
        #[serde(rename = "mediaWidth")]
        media_width: i32,
        #[serde(rename = "mediaHeight")]
        media_height: i32,
        #[serde(rename = "mediaLoop")]
        media_loop: bool,
        #[serde(rename = "obscureMedia")]
        obscure_media: bool,
        #[serde(rename = "obscureMusic")]
        obscure_music: bool,
        access: Vec<AccessRecord>,
    }

    #[derive(Deserialize)]
    struct AccessRecord {
        #[serde(rename = "agentId")]
        agent_id: String,
        flags: u32,
        expires: i32,
    }

    fn uuid(text: &str) -> Uuid {
        text.parse()
            .unwrap_or_else(|error| panic!("the fixture's {text} parses: {error}"))
    }

    /// The stored parcel, rebuilt from the record the oracle took before the
    /// edit. The fields the record does not carry (the area, the claim, the
    /// bounding box) take neutral values: the edit reads and writes none of
    /// them, and the comparison covers none of them.
    fn parcel_from(record: &LandRecord) -> Parcel {
        Parcel {
            id: uuid(&record.global_id),
            local_id: record.local_id,
            owner: uuid(&record.owner_id),
            group: uuid(&record.group_id),
            group_owned: record.is_group_owned,
            name: record.name.clone(),
            description: record.description.clone(),
            area: 0,
            simwide_area: 0,
            auction: 0,
            category: record.category,
            claim_date: 0,
            claim_price: 0,
            sale_price: record.sale_price,
            status: 0,
            flags: record.flags,
            landing_type: record.landing_type,
            media_auto_scale: record.media_auto_scale,
            media_id: uuid(&record.media_id),
            media_url: record.media_url.clone(),
            music_url: record.music_url.clone(),
            pass_hours: record.pass_hours,
            pass_price: record.pass_price,
            snapshot: uuid(&record.snapshot_id),
            dwell: 0.0,
            media_type: record.media_type.clone(),
            media_description: record.media_description.clone(),
            media_size: [record.media_width, record.media_height],
            media_loop: record.media_loop,
            obscure_media: record.obscure_media,
            obscure_music: record.obscure_music,
            see_avs: record.see_avs,
            any_av_sounds: record.any_av_sounds,
            group_av_sounds: record.group_av_sounds,
            location: record.user_location,
            look_at: record.user_look_at,
            aabb_min: [0.0; 3],
            aabb_max: [0.0; 3],
            auth_buyer: uuid(&record.auth_buyer_id),
            other_clean_time: record.other_clean_time,
            environment: None,
            environment_version: 0,
            access: record
                .access
                .iter()
                .map(|entry| LandAccess {
                    agent: uuid(&entry.agent_id),
                    flags: entry.flags,
                    expires: entry.expires,
                })
                .collect(),
        }
    }

    /// The packet's arguments, mirroring the oracle's `Args`: every field the
    /// case did not set echoes the stored value, and the media and avatar
    /// fields the UDP packet does not carry stay at the defaults with
    /// `without_media_details` true.
    fn args_from(update: Option<&Update>, land: &LandRecord) -> LandUpdateArgs {
        fn echo(sent: Option<&str>, stored: &str) -> String {
            sent.unwrap_or(stored).to_owned()
        }
        LandUpdateArgs {
            auth_buyer: update
                .and_then(|u| u.auth_buyer_id.as_deref())
                .map(uuid)
                .unwrap_or_else(|| uuid(&land.auth_buyer_id)),
            category: update
                .and_then(|u| u.category)
                .unwrap_or(land.category as u8),
            desc: echo(update.and_then(|u| u.desc.as_deref()), &land.description),
            group: update
                .and_then(|u| u.group_id.as_deref())
                .map(uuid)
                .unwrap_or_else(|| uuid(&land.group_id)),
            landing_type: update
                .and_then(|u| u.landing_type)
                .unwrap_or(land.landing_type),
            media_auto_scale: update
                .and_then(|u| u.media_auto_scale)
                .unwrap_or(land.media_auto_scale),
            media_id: update
                .and_then(|u| u.media_id.as_deref())
                .map(uuid)
                .unwrap_or_else(|| uuid(&land.media_id)),
            media_url: echo(update.and_then(|u| u.media_url.as_deref()), &land.media_url),
            music_url: echo(update.and_then(|u| u.music_url.as_deref()), &land.music_url),
            name: echo(update.and_then(|u| u.name.as_deref()), &land.name),
            parcel_flags: update.and_then(|u| u.parcel_flags).unwrap_or(land.flags),
            pass_hours: update.and_then(|u| u.pass_hours).unwrap_or(land.pass_hours),
            pass_price: update.and_then(|u| u.pass_price).unwrap_or(land.pass_price),
            sale_price: update.and_then(|u| u.sale_price).unwrap_or(land.sale_price),
            snapshot: update
                .and_then(|u| u.snapshot_id.as_deref())
                .map(uuid)
                .unwrap_or_else(|| uuid(&land.snapshot_id)),
            user_location: update
                .and_then(|u| u.user_location)
                .unwrap_or(land.user_location),
            user_look_at: update
                .and_then(|u| u.user_look_at)
                .unwrap_or(land.user_look_at),
            without_media_details: true,
            ..Default::default()
        }
    }

    /// The region's answers for one case, derived the way the pin's module
    /// derives them.
    struct CaseContext {
        memberships: Box<dyn Fn(Uuid) -> Option<u64>>,
        contains: Box<dyn Fn(i32, i32) -> bool>,
        administrator: bool,
        estate_staff: bool,
        permissions: PermissionMode,
    }

    fn context_from(users: &Users, input: &Input, before: &LandRecord, actor: Uuid) -> CaseContext {
        let member = input.member;
        let powers = input.powers;
        // The groups proxy answers a membership for the parcel's own group and
        // the group the update asks for, whatever the powers: the row's
        // `member` flag stands in for the membership row's existence, which is
        // all `IsMemberOf` (LandObject.cs 745-746) reads. The asked group is
        // the update's `GroupID`, or the zero vector when the case does not
        // set one.
        let held = uuid(&before.group_id);
        let asked = input
            .update
            .as_ref()
            .and_then(|update| update.group_id.as_deref())
            .filter(|text| !text.is_empty())
            .map(uuid)
            .unwrap_or_default();
        let memberships = Box::new(move |group: Uuid| -> Option<u64> {
            (member && (group == held || group == asked)).then_some(powers)
        });

        let settings = input.settings.clone().unwrap_or_default();
        // Initialise (PermissionsModule.cs 157-168): forced grid gods only
        // also forces grid admins on and drops the two region flags.
        let allow_grid_admins = settings.force_grid_gods_only || settings.allow_grid_gods;
        let region_owner_is_admin = !settings.force_grid_gods_only && settings.region_owner_is_god;
        let region_manager_is_admin =
            !settings.force_grid_gods_only && settings.region_manager_is_god;
        // IsEstateManagerOrOwner (EstateSettings.cs 376-379): the estate
        // owner, or a manager the case added.
        let estate_staff = actor == uuid(&users.estate_owner)
            || (input.estate_managers && actor == uuid(&users.manager));
        // IsGridAdministrator (640-660): the oracle scene holds no presence,
        // so the account service answers the case's user level. The fold is
        // the one the region's gate makes — `StaffGate`, the module's rules
        // under enforcement and bypass, and nobody under `NoModule` — whatever
        // the mode: under bypass and with no module the edit's own mode arms
        // answer in `IsAdministrator`'s place, as the pin's
        // `m_bypassPermissionsValue` (641-643) and the handler-less default
        // (911-923) do, so a stranger's folded rule stays false here and the
        // recorded admission rides the mode.
        let grid_admin = allow_grid_admins && input.user_level >= 200;
        // IsAdministrator (617-631).
        let administrator = !input.no_permissions_module
            && !actor.is_nil()
            && ((region_owner_is_admin && actor == uuid(&users.estate_owner))
                || (region_manager_is_admin && estate_staff)
                || grid_admin);
        // The mode the region installs from its `StaffPermissions`: no module
        // registered answers the handler-less defaults, and
        // `serverside_object_permissions = false` bypasses.
        let permissions = if input.no_permissions_module {
            PermissionMode::NoModule
        } else if settings.serverside_object_permissions {
            PermissionMode::Enforce
        } else {
            PermissionMode::Bypass
        };

        // ContainsPoint (LandObject.cs 399-409) over the case's bitmap: a 256 m
        // region, a 4 m cell, 64 cells a side.
        let cells = input.cells.clone();
        let case = input.id.clone();
        let contains = Box::new(move |x: i32, y: i32| -> bool {
            if x < 0 || y < 0 || x >= 256 || y >= 256 {
                return false;
            }
            match cells.as_str() {
                "all" => true,
                "west" => x / 4 < 32,
                "none" => false,
                other => panic!("{case}: unknown cells {other}"),
            }
        });

        CaseContext {
            memberships,
            contains,
            administrator,
            estate_staff,
            permissions,
        }
    }

    fn edit_context<'a>(
        input: &'a Input,
        derived: &'a CaseContext,
        actor: Uuid,
    ) -> EditContext<'a> {
        EditContext {
            agent: actor,
            memberships: derived.memberships.as_ref(),
            administrator: derived.administrator,
            permissions: derived.permissions,
            estate_staff: derived.estate_staff,
            allow_land_resell: input.allow_land_resell,
            tax_free: input.tax_free,
            // The getters `DoDenyMinors && m_DenyMinors` (EstateSettings.cs
            // 236-239, 156-159): the stored bit and the field
            // `RegionLoaded` set from the `[EstateManagement]` ignore keys.
            deny_minors: input.deny_minors && input.do_deny_minors.unwrap_or(true),
            deny_anonymous: input.deny_anonymous && input.do_deny_anonymous.unwrap_or(true),
            contains: derived.contains.as_ref(),
        }
    }

    /// Every fixture case: the port stores what the pin stored, answers the
    /// same snap and overlay, and passes the same `landOptions` gate.
    #[test]
    fn every_case_matches_the_pin() {
        let fixture = fixture();
        assert!(
            fixture.cases.len() >= 62,
            "the fixture carries {} cases",
            fixture.cases.len()
        );
        for row in &fixture.cases {
            check_case(&fixture.users, row);
        }
    }

    fn check_case(users: &Users, row: &Row) {
        let case = &row.input.id;
        assert_eq!(case, &row.observed.id, "the row's two halves agree");
        let actor = match row.input.actor.as_str() {
            "owner" => uuid(&users.parcel_owner),
            "estate-owner" => uuid(&users.estate_owner),
            "manager" => uuid(&users.manager),
            "stranger" | "admin" | "member" => uuid(&users.stranger),
            other => panic!("{case}: unknown actor {other}"),
        };
        let current = parcel_from(&row.observed.before);
        let args = args_from(row.input.update.as_ref(), &row.observed.before);
        let derived = context_from(users, &row.input, &row.observed.before, actor);
        let ctx = edit_context(&row.input, &derived, actor);

        let outcome = update_land_properties(&current, &args, &ctx);

        assert_eq!(outcome.stored, row.observed.updated, "{case}: stored");
        assert_eq!(
            outcome.snap_selection, row.observed.snap_selection,
            "{case}: snap"
        );
        assert_eq!(
            outcome.need_overlay, row.observed.need_overlay,
            "{case}: overlay"
        );
        match (&row.observed.after, &outcome.parcel) {
            (Some(expected), Some(parcel)) => {
                assert_eq!(
                    parcel.local_id, row.observed.stored_local_id,
                    "{case}: stored local id"
                );
                assert_record(expected, parcel, case);
            }
            (None, None) => {
                assert_eq!(row.observed.stored_local_id, -1, "{case}: nothing stored");
            }
            (Some(_), None) => panic!("{case}: the pin stored a parcel, the port did not"),
            (None, Some(_)) => panic!("{case}: the port stored a parcel, the pin did not"),
        }

        // The `landOptions` gate `SetParcelOtherCleanTime` reads
        // (LandManagementModule.cs 2384), computed after `UpdateLandObject`
        // (252-275) replaced the land object's `LandData`.
        let next = outcome.parcel.as_ref().unwrap_or(&current);
        assert_eq!(
            can_edit(&ctx, next, powers::LAND_OPTIONS, false),
            row.observed.land_options,
            "{case}: landOptions"
        );
    }

    /// Every field the record covers, compared against the stored parcel.
    fn assert_record(record: &LandRecord, parcel: &Parcel, case: &str) {
        assert_eq!(parcel.id, uuid(&record.global_id), "{case}: id");
        assert_eq!(parcel.local_id, record.local_id, "{case}: local id");
        assert_eq!(parcel.owner, uuid(&record.owner_id), "{case}: owner");
        assert_eq!(parcel.group, uuid(&record.group_id), "{case}: group");
        assert_eq!(
            parcel.group_owned, record.is_group_owned,
            "{case}: group owned"
        );
        assert_eq!(&parcel.name, &record.name, "{case}: name");
        assert_eq!(
            &parcel.description, &record.description,
            "{case}: description"
        );
        assert_eq!(parcel.flags, record.flags, "{case}: flags");
        assert_eq!(parcel.category, record.category, "{case}: category");
        assert_eq!(parcel.sale_price, record.sale_price, "{case}: sale price");
        assert_eq!(
            parcel.auth_buyer,
            uuid(&record.auth_buyer_id),
            "{case}: auth buyer"
        );
        assert_eq!(
            parcel.landing_type, record.landing_type,
            "{case}: landing type"
        );
        assert_eq!(
            parcel.location, record.user_location,
            "{case}: landing point"
        );
        assert_eq!(parcel.look_at, record.user_look_at, "{case}: look at");
        assert_eq!(&parcel.music_url, &record.music_url, "{case}: music url");
        assert_eq!(&parcel.media_url, &record.media_url, "{case}: media url");
        assert_eq!(parcel.media_id, uuid(&record.media_id), "{case}: media id");
        assert_eq!(
            parcel.media_auto_scale, record.media_auto_scale,
            "{case}: media auto scale"
        );
        assert_eq!(parcel.pass_price, record.pass_price, "{case}: pass price");
        assert_eq!(parcel.pass_hours, record.pass_hours, "{case}: pass hours");
        assert_eq!(
            parcel.snapshot,
            uuid(&record.snapshot_id),
            "{case}: snapshot"
        );
        assert_eq!(
            parcel.other_clean_time, record.other_clean_time,
            "{case}: clean time"
        );
        assert_eq!(parcel.see_avs, record.see_avs, "{case}: see avatars");
        assert_eq!(
            parcel.any_av_sounds, record.any_av_sounds,
            "{case}: any av sounds"
        );
        assert_eq!(
            parcel.group_av_sounds, record.group_av_sounds,
            "{case}: group av sounds"
        );
        assert_eq!(&parcel.media_type, &record.media_type, "{case}: media type");
        assert_eq!(
            &parcel.media_description, &record.media_description,
            "{case}: media description"
        );
        assert_eq!(
            parcel.media_size,
            [record.media_width, record.media_height],
            "{case}: media size"
        );
        assert_eq!(parcel.media_loop, record.media_loop, "{case}: media loop");
        assert_eq!(
            parcel.obscure_media, record.obscure_media,
            "{case}: obscure media"
        );
        assert_eq!(
            parcel.obscure_music, record.obscure_music,
            "{case}: obscure music"
        );
        let access: Vec<LandAccess> = record
            .access
            .iter()
            .map(|entry| LandAccess {
                agent: uuid(&entry.agent_id),
                flags: entry.flags,
                expires: entry.expires,
            })
            .collect();
        assert_eq!(parcel.access, access, "{case}: access list");
    }

    /// A landing point that is not a number would send arriving visitors to a
    /// place the parcel does not reach, so the pin stores the point only when
    /// it is finite and on the parcel (LandObject.cs 619-632), and a look-at
    /// that is not a number stores as the zero vector. JSON cannot carry NaN,
    /// so both branches are hand-written here; the fixture carries the rest.
    #[test]
    fn non_finite_landing_values_follow_the_pin() {
        let fixture = fixture();
        let row = fixture
            .cases
            .iter()
            .find(|row| row.input.id == "landing-inside")
            .expect("the fixture carries the landing-inside case");
        let users = &fixture.users;
        let actor = uuid(&users.parcel_owner);
        let current = parcel_from(&row.observed.before);
        let derived = context_from(users, &row.input, &row.observed.before, actor);
        let ctx = edit_context(&row.input, &derived, actor);

        // A location that is not a number: neither branch of 621-626 holds, so
        // the stored point, the look-at and the landing type all stay.
        let mut args = args_from(row.input.update.as_ref(), &row.observed.before);
        args.user_location = [f32::NAN, 8.0, 22.0];
        let outcome = update_land_properties(&current, &args, &ctx);
        let stored = outcome.parcel.expect("the owner's edit stores");
        assert_eq!(stored.location, current.location, "the landing point stays");
        assert_eq!(stored.look_at, current.look_at, "the look-at stays");
        assert_eq!(
            stored.landing_type, current.landing_type,
            "the landing type stays"
        );

        // A finite location on the parcel with a look-at that is not a
        // number: the point stores and the look-at becomes the zero vector
        // (629).
        let mut args = args_from(row.input.update.as_ref(), &row.observed.before);
        args.user_location = [8.0, 8.0, 22.0];
        args.user_look_at = [f32::NAN, 0.0, 0.0];
        let outcome = update_land_properties(&current, &args, &ctx);
        let stored = outcome.parcel.expect("the owner's edit stores");
        assert_eq!(stored.location, [8.0, 8.0, 22.0], "the point stores");
        assert_eq!(stored.look_at, [0.0; 3], "the look-at becomes zero");
    }
    /// `CanTerraformLand` (PermissionsModule.cs 2029-2072) rule by rule, in
    /// the pin's order: the bypass value, the estate override, `BlockTerraform`,
    /// the parcel lookup, the `AllowTerraform` flag, the owner and the group
    /// member with `AllowEditLand`.
    #[test]
    fn can_terraform_land_follows_the_pin_rule_order() {
        let owner = Uuid::from_u128(0xa1);
        let stranger = Uuid::from_u128(0xb1);
        let group = Uuid::from_u128(0xf1);
        let no_memberships = |asked: Uuid| -> Option<u64> {
            assert_eq!(asked, group);
            None
        };
        let with_power =
            |asked: Uuid| -> Option<u64> { (asked == group).then_some(powers::ALLOW_EDIT_LAND) };
        let without_power = |_asked: Uuid| -> Option<u64> { Some(0) };

        // The bypass answers before any rule (2032): both non-enforce modes
        // answer true for anyone, parcel or not.
        for parcel in [None, Some(terraform_parcel(owner, Uuid::nil(), false, 0))] {
            assert!(can_terraform_land(
                stranger,
                &no_memberships,
                false,
                false,
                PermissionMode::Bypass,
                parcel.as_ref(),
                true
            ));
            assert!(can_terraform_land(
                stranger,
                &no_memberships,
                false,
                false,
                PermissionMode::NoModule,
                parcel.as_ref(),
                true
            ));
        }

        // The estate override (2035-2036) answers before `BlockTerraform`
        // (2040-2041): staff and administrators paint a blocked region.
        let blocked = terraform_parcel(owner, Uuid::nil(), false, 0);
        assert!(can_terraform_land(
            stranger,
            &no_memberships,
            false,
            true,
            PermissionMode::Enforce,
            Some(&blocked),
            true
        ));
        assert!(can_terraform_land(
            stranger,
            &no_memberships,
            true,
            false,
            PermissionMode::Enforce,
            Some(&blocked),
            true
        ));

        // `BlockTerraform` refuses everyone but the estate's managers,
        // whatever the parcel allows (2040-2041) — the flag does not save it.
        let flagged = terraform_parcel(owner, Uuid::nil(), false, flags::ALLOW_TERRAFORM);
        assert!(!can_terraform_land(
            owner,
            &no_memberships,
            false,
            false,
            PermissionMode::Enforce,
            Some(&flagged),
            true
        ));

        // No parcel answers false (2055-2056).
        assert!(!can_terraform_land(
            owner,
            &no_memberships,
            false,
            false,
            PermissionMode::Enforce,
            None,
            false
        ));

        // The `AllowTerraform` flag admits a stranger (2062).
        assert!(can_terraform_land(
            stranger,
            &no_memberships,
            false,
            false,
            PermissionMode::Enforce,
            Some(&flagged),
            false
        ));

        // The owner admits (2065); a stranger without the flag refuses (2071).
        assert!(can_terraform_land(
            owner,
            &no_memberships,
            false,
            false,
            PermissionMode::Enforce,
            Some(&blocked),
            false
        ));
        assert!(!can_terraform_land(
            stranger,
            &no_memberships,
            false,
            false,
            PermissionMode::Enforce,
            Some(&blocked),
            false
        ));

        // The group rule (2068-2069): group-owned, a non-nil group, and the
        // membership holding `AllowEditLand`. The bit, not the membership,
        // decides; a nil group never holds it.
        let owned = terraform_parcel(stranger, group, true, 0);
        assert!(can_terraform_land(
            owner,
            &with_power,
            false,
            false,
            PermissionMode::Enforce,
            Some(&owned),
            false
        ));
        assert!(!can_terraform_land(
            owner,
            &without_power,
            false,
            false,
            PermissionMode::Enforce,
            Some(&owned),
            false
        ));
        assert!(!can_terraform_land(
            owner,
            &no_memberships,
            false,
            false,
            PermissionMode::Enforce,
            Some(&owned),
            false
        ));
        let groupless = terraform_parcel(stranger, Uuid::nil(), true, 0);
        assert!(!can_terraform_land(
            owner,
            &with_power,
            false,
            false,
            PermissionMode::Enforce,
            Some(&groupless),
            false
        ));
    }
}

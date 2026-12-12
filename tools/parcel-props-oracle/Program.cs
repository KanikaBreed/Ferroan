// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Reflection;
using System.Text.Json;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.World.Land;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;

namespace Ferroan.ParcelPropsOracle;

/// <summary>
/// Observations of the pinned <c>LandObject.UpdateLandProperties</c>
/// (LandObject.cs 528-722 at Pin10 7dbaf74dd6), the decision the UDP
/// <c>ParcelPropertiesUpdate</c> handler reaches through
/// <c>LandManagementModule.ClientOnParcelPropertiesUpdateRequest</c> (1682-1695)
/// and its <c>UpdateLandProperties</c> wrapper (1648-1680).
/// </summary>
/// <remarks>
/// The scene is a real <c>Scene</c> over a real <c>RegionInfo</c>, the permission
/// decision is the real <c>DefaultPermissionsModule</c> (registered as
/// <c>PermissionsModule.cs</c> 273 does), and the land channel is a recording
/// proxy so the stored <c>LandData</c> is the one the pin hands to
/// <c>UpdateLandObject</c>. Nothing here reimplements the decision.
/// </remarks>
static class Program
{
    static UUID Id(string tail) => new("00000000-0000-4000-8000-" + tail.PadLeft(12, '0'));

    static readonly UUID Scope = Id("5c0be");
    static readonly UUID EstateOwner = Id("e1");
    static readonly UUID Manager = Id("e2");
    static readonly UUID ParcelOwner = Id("a1");
    static readonly UUID Stranger = Id("b1");
    static readonly UUID ParcelGroup = Id("f1");
    static readonly UUID OtherGroup = Id("f2");
    static readonly UUID BanAgent = Id("b2");
    static readonly UUID Banned = Id("b3");

    const int RegionSize = 256;

    /// <c>LandData</c>'s own default flags (LandData.cs 60-64): AllowFly,
    /// AllowOtherScripts, AllowLandmark, CreateObjects, AllowDeedToGroup,
    /// AllowAPrimitiveEntry and AllowVoiceChat. Every case sets them
    /// explicitly so the stored flags show the delta arithmetic instead of
    /// the zero a default-flags parcel produces under a full-delta save.
    const uint BaseFlags = 0x2800_204b;

    /// <summary>The `[Startup]` keys <c>DefaultPermissionsModule.Initialise</c> reads.</summary>
    record Settings(
        string permissionmodules = "DefaultPermissionsModule",
        bool serverside_object_permissions = true,
        bool allow_grid_gods = true,
        bool region_owner_is_god = false,
        bool region_manager_is_god = false,
        bool force_grid_gods_only = false,
        bool automatic_gods = false,
        bool implicit_gods = false,
        bool propagate_permissions = true)
    {
        public IConfigSource Config()
        {
            var config = new IniConfigSource();
            var startup = config.AddConfig("Startup");
            foreach (var setting in JsonSerializer.SerializeToElement(this).EnumerateObject())
                startup.Set(setting.Name, setting.Value.ToString());
            return config;
        }
    }

    /// <summary>One <c>ParcelData</c> block as <c>LLClientView.cs</c> 10908-10930 reads it.</summary>
    record Update(
        string Name = null,
        string Desc = null,
        uint? ParcelFlags = null,
        int? SalePrice = null,
        string AuthBuyerID = null,
        string GroupID = null,
        byte? Category = null,
        float[] UserLocation = null,
        float[] UserLookAt = null,
        byte? LandingType = null,
        string MusicURL = null,
        string MediaURL = null,
        string MediaID = null,
        byte? MediaAutoScale = null,
        int? PassPrice = null,
        float? PassHours = null,
        string SnapshotID = null);

    /// <summary>One observation input.</summary>
    record Case(
        string Id,
        // Who sends the packet. "owner", "estate-owner", "manager", "admin",
        // "stranger", or any of those plus "member".
        string Actor = "owner",
        bool Member = false,
        ulong Powers = 0,
        int UserLevel = 0,
        // The parcel before the edit. Flags is always set; a case that leaves
        // it null would keep LandData's own default (the same value).
        bool GroupOwned = false,
        string GroupId = null,
        string OwnerId = null,
        uint? Flags = null,
        string Cells = "all",
        bool HasBan = false,
        int OtherCleanTime = 0,
        // Stored values a case starts from, so "stays" and "changes" are both
        // observable: the landing point, the sale price and buyer, the pass
        // price and hours, SeeAVs, and the two obsolete media bits.
        float[] StartLocation = null,
        float[] StartLookAt = null,
        int StartSalePrice = 0,
        string StartAuthBuyer = null,
        int StartPassPrice = 0,
        float StartPassHours = 0,
        bool StartSeeAvs = false,
        // `LandData.ObscureMusic` and `ObscureMedia` (LandData.cs 135-159).
        // Nothing else in the record reads them, so seeding them is inert apart
        // from the two writes at 650-653 — and those two writes are the only
        // reason to seed: with both starting false the port's forced false is
        // invisible, and dropping either write changes no recorded field.
        bool StartObscureMusic = false,
        bool StartObscureMedia = false,
        // The estate and the region.
        bool DenyMinors = false,
        bool DenyAnonymous = false,
        // The `EstateSettings.DoDenyMinors`/`DoDenyAnonymous` fields
        // (EstateSettings.cs 307-308), which `EstateManagementModule.RegionLoaded`
        // (118-124) sets from the two `[EstateManagement]` ignore keys and the
        // getters (236-239, 156-159) AND with the stored bits. Null keeps the
        // field initializers, true, which is what the cases above record; false
        // is the stock section's answer (RegionServerDefaults.ini 636-645).
        bool? DoDenyMinors = null,
        bool? DoDenyAnonymous = null,
        bool TaxFree = false,
        bool EstateManagers = false,
        bool AllowLandResell = true,
        // The region runs without a `DefaultPermissionsModule`, so
        // `Scene.Permissions` finds no handler: `CanEditParcelProperties`
        // (942-953) and `IsAdministrator` (911-923) both answer true.
        bool NoPermissionsModule = false,
        Settings Settings = null,
        Update Update = null);

    static readonly Case[] Cases =
    [
        // The row's named cases. Every case sets the parcel's current flags and
        // the flags the update sends, so the stored flags show the delta:
        // preserve (current bits the actor's delta leaves out) plus the sent
        // bits inside the delta. An unset Update field echoes the stored value,
        // which is what the viewer's cached copy sends back (LLClientView.cs
        // 10908-10930 reads every field of every packet).
        new("name-change", Flags: BaseFlags,
            Update: new Update(Name: "West Garden", Desc: "a quiet place",
                ParcelFlags: BaseFlags)),
        new("for-sale-change", Flags: BaseFlags,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale,
                SalePrice: 500, AuthBuyerID: Stranger.ToString())),
        new("landing-inside", Flags: BaseFlags, Cells: "all",
            StartLocation: [8f, 8f, 22f], StartLookAt: [10f, 10f, 22f],
            Update: new Update(UserLocation: [32f, 40f, 22f], UserLookAt: [36f, 44f, 22f],
                LandingType: (byte)LandingType.LandingPoint, ParcelFlags: BaseFlags)),
        // A point off this parcel's bitmap is not stored: the parcel holds
        // only the west half, and (200, 128) is in the east.
        new("landing-outside", Flags: BaseFlags, Cells: "west",
            StartLocation: [64f, 64f, 22f], StartLookAt: [66f, 66f, 22f],
            Update: new Update(UserLocation: [200f, 128f, 22f], UserLookAt: [204f, 132f, 22f],
                LandingType: (byte)LandingType.LandingPoint, ParcelFlags: BaseFlags)),
        // 626's cast is C#'s unchecked float-to-int: past int's range x64 .NET
        // answers int.MinValue, which ContainsPoint's `x >= 0` refuses; the
        // Rust port's saturating `as i32` answers int.MaxValue, which the same
        // bound refuses. The stored point stays either way; the pin answers
        // this input class itself.
        new("landing-huge-coordinate", Flags: BaseFlags, Cells: "west",
            StartLocation: [64f, 64f, 22f], StartLookAt: [66f, 66f, 22f],
            Update: new Update(UserLocation: [3e9f, 128f, 22f], UserLookAt: [204f, 132f, 22f],
                LandingType: (byte)LandingType.LandingPoint, ParcelFlags: BaseFlags)),
        // The zero vector is "unset" and the pin stores it: a cleared landing
        // field resets the point, it does not keep the stored one (621-632).
        new("landing-zero-resets-stored", Flags: BaseFlags, Cells: "west",
            StartLocation: [64f, 64f, 22f], StartLookAt: [66f, 66f, 22f],
            Update: new Update(UserLocation: [0f, 0f, 0f], UserLookAt: [0f, 0f, 0f],
                LandingType: (byte)LandingType.Direct, ParcelFlags: BaseFlags)),
        // The unset disjunct on its own: this parcel's bitmap holds no cell, so
        // containment refuses every point and the zero vector still stores
        // (621-632). `landing-zero-resets-stored` cannot tell the two apart —
        // its west half contains cell (0, 0) — so a port that dropped `unset ||`
        // stores the same point there and stays green.
        new("landing-zero-on-an-empty-bitmap", Flags: BaseFlags, Cells: "none",
            StartLocation: [64f, 64f, 22f], StartLookAt: [66f, 66f, 22f],
            Update: new Update(UserLocation: [0f, 0f, 0f], UserLookAt: [0f, 0f, 0f],
                LandingType: (byte)LandingType.Direct, ParcelFlags: BaseFlags)),
        // 702-706: the parcel holds a ban, so the flag is forced on even though
        // the update's flags do not carry it.
        new("ban-entry-forces-use-ban-list", Flags: BaseFlags, HasBan: true,
            Update: new Update(ParcelFlags: BaseFlags)),
        // 688-698: the estate's deny bits are forced onto the sent flags and
        // into the delta, so they store even though the update does not send them.
        new("estate-deny-minors", Flags: BaseFlags, DenyMinors: true,
            Update: new Update(ParcelFlags: BaseFlags)),
        new("estate-deny-anonymous", Flags: BaseFlags, DenyAnonymous: true,
            Update: new Update(ParcelFlags: BaseFlags)),
        new("estate-deny-both", Flags: BaseFlags, DenyMinors: true, DenyAnonymous: true,
            Update: new Update(ParcelFlags: BaseFlags)),
        // The stock `[EstateManagement]` section (RegionServerDefaults.ini
        // 636-645) leaves both ignore keys at their true default, so
        // RegionLoaded (EstateManagementModule.cs 122-123) clears
        // DoDenyMinors/DoDenyAnonymous and the getters (EstateSettings.cs
        // 238, 158) answer false: the stored bits stay stored and are not
        // forced onto the edit.
        new("estate-deny-minors-ignored", Flags: BaseFlags, DenyMinors: true, DoDenyMinors: false,
            Update: new Update(ParcelFlags: BaseFlags)),
        new("estate-deny-anonymous-ignored", Flags: BaseFlags, DenyAnonymous: true, DoDenyAnonymous: false,
            Update: new Update(ParcelFlags: BaseFlags)),
        // The forcing needs no power: a ChangeMedia-only member's delta holds
        // no ban bits, yet the deny bit stores anyway (688-694 add it to both
        // the sent flags and the delta).
        new("estate-deny-minors-beats-power", Flags: BaseFlags, DenyMinors: true,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.ChangeMedia,
            Update: new Update(ParcelFlags: BaseFlags)),
        // The GroupID rule at 583-586: not group-owned, and one of a clear, the
        // current group, an administrator or a member.
        new("group-clear", Flags: BaseFlags, GroupId: ParcelGroup.ToString(),
            Update: new Update(GroupID: UUID.Zero.ToString(), ParcelFlags: BaseFlags)),
        new("group-current", Flags: BaseFlags, GroupId: ParcelGroup.ToString(),
            Update: new Update(GroupID: ParcelGroup.ToString(), ParcelFlags: BaseFlags)),
        new("group-administrator", Actor: "admin", UserLevel: 200, Flags: BaseFlags,
            GroupId: ParcelGroup.ToString(),
            Update: new Update(GroupID: OtherGroup.ToString(), ParcelFlags: BaseFlags)),
        new("group-member", Actor: "owner", Member: true, Flags: BaseFlags,
            GroupId: ParcelGroup.ToString(),
            Update: new Update(GroupID: OtherGroup.ToString(), ParcelFlags: BaseFlags)),
        // The rule's negative: the owner passes every gate, but the group asked
        // for is none of the four, so the stored group stays.
        new("group-owner-not-member", Flags: BaseFlags, GroupId: ParcelGroup.ToString(),
            Update: new Update(GroupID: OtherGroup.ToString(), ParcelFlags: BaseFlags)),
        // A group-owned parcel takes no new group at all, even from an
        // administrator, and the sale gate's deed bits stay out of the delta
        // (they sit inside `!IsGroupOwned`). The pass gate is also inside it,
        // so a sent UsePassList bit drops.
        new("group-owned-unchanged", Actor: "admin", UserLevel: 200, Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Update: new Update(GroupID: OtherGroup.ToString(),
                ParcelFlags: BaseFlags | (uint)ParcelFlags.UsePassList)),
        // The deed bits' placement (595-597), pinned: they sit inside
        // `!IsGroupOwned`, so a group-owned parcel that reaches the sale gate
        // still keeps its stored deed bits when the sent flags differ in all
        // three. The member holds LandSetSale and the estate allows resell, so
        // the gate is reached and ForSale stores; bits 13/14/16 stay out of the
        // delta and the stored side wins over the sent one.
        new("group-owned-deed-bits-unchanged", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandSetSale,
            AllowLandResell: true,
            Update: new Update(ParcelFlags: (BaseFlags & ~(uint)ParcelFlags.AllowDeedToGroup)
                | (uint)ParcelFlags.ForSale | (uint)ParcelFlags.ContributeWithDeed
                | (uint)ParcelFlags.SellParcelObjects)),
        // The permission gates. TB233: the helper drops allowManager, so an
        // estate manager who is not the owner and not an administrator is refused.
        new("estate-manager-refused", Actor: "manager", Flags: BaseFlags,
            EstateManagers: true, Update: new Update(Name: "Ignored", ParcelFlags: BaseFlags)),
        new("estate-owner-not-admin-refused", Actor: "estate-owner", Flags: BaseFlags,
            Update: new Update(Name: "Ignored", ParcelFlags: BaseFlags)),
        new("estate-owner-as-admin", Actor: "estate-owner", Flags: BaseFlags,
            Settings: new Settings(region_owner_is_god: true),
            Update: new Update(Name: "Kept", ParcelFlags: BaseFlags)),
        new("estate-manager-as-admin", Actor: "manager", Flags: BaseFlags, EstateManagers: true,
            Settings: new Settings(region_manager_is_god: true),
            Update: new Update(Name: "Kept", ParcelFlags: BaseFlags)),
        new("grid-god-admin", Actor: "stranger", UserLevel: 200, Flags: BaseFlags,
            Update: new Update(Name: "Kept", ParcelFlags: BaseFlags)),
        new("grid-god-level-199", Actor: "stranger", UserLevel: 199, Flags: BaseFlags,
            Update: new Update(Name: "Ignored", ParcelFlags: BaseFlags)),
        new("grid-gods-disabled", Actor: "stranger", UserLevel: 200, Flags: BaseFlags,
            Settings: new Settings(allow_grid_gods: false),
            Update: new Update(Name: "Ignored", ParcelFlags: BaseFlags)),
        // CanResell (737-742) has three inputs; a case for each, and the refusal.
        // The estate's "allow land resell" off: a group member holding only
        // LandSetSale passes the edit gate, but the sale fields and the ForSale
        // bit stay out (565-567).
        new("resale-blocked-for-group-member", Flags: BaseFlags, AllowLandResell: false,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandSetSale,
            StartSalePrice: 120,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale, SalePrice: 999)),
        // The same actor with the estate flag on stores the sale instead, so the
        // difference is CanResell and nothing else.
        new("resale-allowed-by-estate-flag", Flags: BaseFlags, AllowLandResell: true,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandSetSale,
            StartSalePrice: 120,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale, SalePrice: 999)),
        // An estate manager who is also a group member with the power reaches
        // CanResell through IsEstateManagerOrOwner with the flag off.
        new("resale-allowed-by-estate-manager-member", Flags: BaseFlags, AllowLandResell: false,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "manager", EstateManagers: true, Member: true,
            Powers: (ulong)GroupPowers.LandSetSale,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale,
                SalePrice: 300, AuthBuyerID: Stranger.ToString())),
        // An administrator reaches it through IsAdministrator with the flag off.
        new("resale-admin-allowed", Actor: "admin", UserLevel: 200, Flags: BaseFlags,
            AllowLandResell: false,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale, SalePrice: 700)),
        // The estate owner who is neither the parcel owner nor an administrator
        // never reaches CanResell: every gate refuses first (TB233).
        new("estate-owner-sale-refused", Actor: "estate-owner", Flags: BaseFlags,
            AllowLandResell: false,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale, SalePrice: 100)),
        // snap_selection (571-574): the sale price or the authorised buyer
        // changed against the stored parcel.
        new("resale-snap-on-price-change", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 250,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale, SalePrice: 500)),
        new("resale-no-snap-on-same-price", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 250,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale, SalePrice: 250)),
        new("resale-snap-on-buyer-change", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 250,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale,
                SalePrice: 250, AuthBuyerID: Stranger.ToString())),
        // A group role with only a field power still stores (the pin's `edited`,
        // 535-537), and the delta drops every bit the role does not hold: with
        // the sent flags at zero, AllowVoiceChat leaves the stored set.
        new("group-owned-member-lands-media", Flags: BaseFlags, GroupOwned: true,
            GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.ChangeMedia,
            Update: new Update(MediaURL: "https://example.test/media", MediaAutoScale: 1,
                ParcelFlags: 0)),
        new("group-owned-member-no-power", Flags: BaseFlags, GroupOwned: true,
            GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: 0,
            Update: new Update(MediaURL: "https://example.test/media", ParcelFlags: BaseFlags)),
        // TaxFree (661-685) keeps the pass and access bits out of the delta and
        // the pass fields out of the store. The pair differs in nothing else,
        // so the stored pass price and hours tell the two branches apart.
        new("tax-free-keeps-passes", TaxFree: true, Actor: "owner", Member: true,
            Powers: (ulong)GroupPowers.LandManagePasses,
            Flags: BaseFlags | (uint)ParcelFlags.UsePassList,
            StartPassPrice: 100, StartPassHours: 8f,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UsePassList,
                PassPrice: 0, PassHours: 0f)),
        new("not-tax-free-takes-passes", Actor: "owner", Member: true,
            Powers: (ulong)GroupPowers.LandManagePasses,
            Flags: BaseFlags | (uint)ParcelFlags.UsePassList,
            StartPassPrice: 100, StartPassHours: 8f,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UsePassList,
                PassPrice: 0, PassHours: 0f)),
        // An untouched packet from the owner: every gate passes, `edited` is
        // set, so the parcel stores and the sends run even though no field
        // differs (535-537, 687).
        new("no-change-owner-still-stores", Flags: BaseFlags,
            StartLocation: [64f, 64f, 22f], StartSalePrice: 250,
            Update: new Update(ParcelFlags: BaseFlags)),
        new("stranger-no-change", Actor: "stranger", Flags: BaseFlags,
            Update: new Update(ParcelFlags: BaseFlags)),
        // The media fields the UDP packet does not carry stay as the parcel has
        // them: media type, description, size and loop, and the avatar settings.
        // The stored media type "none/none" (LandData's default) is what the
        // guard leaves; SeeAVs true is what the guard leaves too. The two
        // obsolete bits are the exception, and this case is what shows it: the
        // pin forces `ObscureMusic` to false and takes `ObscureMedia` from
        // `args.ObscureMOAP`, which only the capability sets (from the
        // `obscure_moap` key, LandManagementModule.cs 2166-2167), so the UDP arm
        // leaves it false and a stored true on either is cleared. Seeded true on
        // both, the row records a true `before` and a false `after`, which is
        // what makes those two writes observable at all.
        new("udp-keeps-media-details", Flags: BaseFlags, StartSeeAvs: true,
            StartObscureMusic: true, StartObscureMedia: true,
            Update: new Update(MediaURL: "https://example.test/one", ParcelFlags: BaseFlags)),
        // needOverlay (706-712): the SoundLocal bit moved in the stored flags.
        new("sound-local-change-needs-overlay", Flags: BaseFlags,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.SoundLocal)),
        new("sound-local-change-off-needs-overlay", Flags: BaseFlags | (uint)ParcelFlags.SoundLocal,
            Update: new Update(ParcelFlags: BaseFlags)),
        // The FindPlaces branch also admits bit 23, which ParcelFlags names
        // LindenHome although 540-541 records it as never settable.
        new("findplaces-admits-linden-home", Actor: "admin", UserLevel: 200, Flags: BaseFlags,
            Update: new Update(Category: (byte)ParcelCategory.Adult,
                ParcelFlags: (uint)ParcelFlags.ShowDirectory | (uint)ParcelFlags.AllowPublish
                    | (uint)ParcelFlags.MaturePublish | (1u << 23))),
        // The category cast at LLClientView.cs 10913 lands in an sbyte-backed
        // enum, so a wire byte of 128 or more stores negative; the record's
        // (sbyte) cast is that stored value, sign-extended as the pin's LLSD
        // path (6784) sends it.
        new("findplaces-category-byte-stores-negative", Actor: "admin", UserLevel: 200, Flags: BaseFlags,
            Update: new Update(Category: 200,
                ParcelFlags: (uint)ParcelFlags.ShowDirectory | (uint)ParcelFlags.AllowPublish
                    | (uint)ParcelFlags.MaturePublish | (1u << 23))),
        // The powers table's six bits no earlier case grants (self-review round
        // 3): a group member holds each one individually on a group-owned
        // parcel — the member edit path needs the parcel group-owned — and the
        // update makes that one branch's write observable, so a transposed
        // constant stores what the pin did not. The two manage cases each send
        // the other's flag bits, so swapping 2^29 and 2^30 fails in both
        // directions.
        new("group-owned-member-findplaces", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.FindPlaces,
            Update: new Update(Category: (byte)ParcelCategory.Adult,
                ParcelFlags: (uint)ParcelFlags.ShowDirectory | (uint)ParcelFlags.AllowPublish
                    | (uint)ParcelFlags.MaturePublish | (uint)ParcelFlags.LindenHome)),
        new("group-owned-member-changes-identity", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandChangeIdentity,
            Update: new Update(Name: "Member's parcel", Desc: "renamed by role",
                ParcelFlags: BaseFlags)),
        new("group-owned-member-sets-landing", Flags: BaseFlags, Cells: "all",
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.SetLandingPoint,
            StartLocation: [8f, 8f, 22f], StartLookAt: [10f, 10f, 22f],
            Update: new Update(UserLocation: [32f, 40f, 22f], UserLookAt: [36f, 44f, 22f],
                LandingType: (byte)LandingType.LandingPoint, ParcelFlags: BaseFlags)),
        new("group-owned-member-lands-options", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandOptions,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.AllowDamage
                | (uint)ParcelFlags.RestrictPushObject)),
        new("group-owned-member-manages-access", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandManageAllowed,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UseAccessGroup
                | (uint)ParcelFlags.UseAccessList | (uint)ParcelFlags.UseBanList)),
        new("group-owned-member-manages-ban", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandManageBanned,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UseAccessGroup
                | (uint)ParcelFlags.UseBanList)),
        // The two manage gates above sit inside the pin's `!TaxFree` block
        // (LandObject.cs 661-685), with the pass gate and the sale gate's deed
        // bits, so a tax-free estate refuses the access and the ban bits even
        // from a role holding the power. Each pair differs in nothing but the
        // flag, and a member holding one power passes no earlier gate, so the
        // tax-free half stores nothing at all — `edited` stays false and
        // `allowedDelta` stays zero (700) — while its twin stores. Moving one
        // gate out of the guard reddens its own pair and leaves the other green.
        new("tax-free-keeps-access", TaxFree: true, Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandManageAllowed,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UseAccessGroup
                | (uint)ParcelFlags.UseAccessList | (uint)ParcelFlags.UseBanList)),
        new("not-tax-free-takes-access", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandManageAllowed,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UseAccessGroup
                | (uint)ParcelFlags.UseAccessList | (uint)ParcelFlags.UseBanList)),
        new("tax-free-keeps-ban", TaxFree: true, Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandManageBanned,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UseAccessGroup
                | (uint)ParcelFlags.UseBanList)),
        new("not-tax-free-takes-ban", Flags: BaseFlags,
            GroupOwned: true, GroupId: ParcelGroup.ToString(), OwnerId: ParcelGroup.ToString(),
            Actor: "member", Member: true, Powers: (ulong)GroupPowers.LandManageBanned,
            Update: new Update(ParcelFlags: BaseFlags | (uint)ParcelFlags.UseAccessGroup
                | (uint)ParcelFlags.UseBanList)),
        // The permissions module bypassed or absent (the independent review's
        // FIX, 11 Dec 2026). With `serverside_object_permissions = false` the
        // module answers `m_bypassPermissionsValue` before any rule
        // (PermissionsModule.cs 1407-1408, and `IsGridAdministrator` 641-643
        // under `IsAdministrator` 617-631); with no module registered the
        // handler-less `Scene.Permissions` answers true in both
        // (911-923, 942-953). A stranger's edit, group change and resale all
        // go through on the pin under either configuration, and the group and
        // resale cases are what pin the `IsAdministrator` term the group rule
        // (588) and `CanResell` (742) read.
        new("bypass-stranger-edits", Flags: BaseFlags, Actor: "stranger",
            Settings: new Settings(serverside_object_permissions: false),
            Update: new Update(Name: "Stranger's name", ParcelFlags: BaseFlags)),
        new("bypass-stranger-changes-group", Flags: BaseFlags, Actor: "stranger",
            GroupId: ParcelGroup.ToString(),
            Settings: new Settings(serverside_object_permissions: false),
            Update: new Update(GroupID: OtherGroup.ToString(), ParcelFlags: BaseFlags)),
        new("bypass-stranger-resells", Flags: BaseFlags, Actor: "stranger", AllowLandResell: false,
            Settings: new Settings(serverside_object_permissions: false),
            Update: new Update(SalePrice: 700, AuthBuyerID: Stranger.ToString(),
                ParcelFlags: BaseFlags | (uint)ParcelFlags.ForSale)),
        new("no-module-stranger-edits", Flags: BaseFlags, Actor: "stranger", NoPermissionsModule: true,
            Update: new Update(Name: "No module name", ParcelFlags: BaseFlags)),
        new("no-module-stranger-changes-group", Flags: BaseFlags, Actor: "stranger",
            NoPermissionsModule: true, GroupId: ParcelGroup.ToString(),
            Update: new Update(GroupID: OtherGroup.ToString(), ParcelFlags: BaseFlags)),
    ];

    sealed class FixtureScene(RegionInfo info, IConfigSource config) : Scene(info)
    {
        protected override IConfigSource GetConfig() => config;
    }

    static object Observe(Case c)
    {
        UUID actor = ActorId(c.Actor);
        var info = new RegionInfo
        {
            RegionName = "Fixture",
            ScopeID = Scope,
            RegionSizeX = RegionSize,
            RegionSizeY = RegionSize,
        };
        info.EstateSettings.EstateOwner = EstateOwner;
        if (c.EstateManagers)
            info.EstateSettings.AddEstateManager(Manager);
        info.EstateSettings.DenyMinors = c.DenyMinors;
        info.EstateSettings.DenyAnonymous = c.DenyAnonymous;
        // What `EstateManagementModule.RegionLoaded` (118-124) writes from the
        // `[EstateManagement]` ignore keys. Left alone here the fields keep
        // their initializers, true (EstateSettings.cs 307-308), and the
        // getters answer the stored bits.
        if (c.DoDenyMinors is { } doMinors)
            info.EstateSettings.DoDenyMinors = doMinors;
        if (c.DoDenyAnonymous is { } doAnonymous)
            info.EstateSettings.DoDenyAnonymous = doAnonymous;
        info.EstateSettings.TaxFree = c.TaxFree;
        info.RegionSettings.AllowLandResell = c.AllowLandResell;

        var config = (c.Settings ?? new Settings()).Config();
        var scene = new FixtureScene(info, config);
        scene.RegisterModuleInterface<IUserAccountService>(InputProxy.For<IUserAccountService>((m, a) =>
            m == "GetUserAccount" && (UUID)a[0] == Scope && (UUID)a[1] == actor
                ? new UserAccount { UserLevel = c.UserLevel }
                : throw Unexpected(m)));
        scene.RegisterModuleInterface<IGroupsModule>(InputProxy.For<IGroupsModule>((m, a) =>
        {
            if (m != "GetMembershipData" || a.Length != 2)
                throw Unexpected(m);
            return c.Member && MemberOf(c, (UUID)a[0])
                ? new GroupMembershipData { GroupPowers = c.Powers }
                : null;
        }));

        if (!c.NoPermissionsModule)
        {
            var module = new DefaultPermissionsModule();
            module.Initialise(config);
            module.AddRegion(scene);
            if (scene.RequestModuleInterface<IPermissionsModule>() != module)
                throw new InvalidOperationException("DefaultPermissionsModule did not register");
        }

        var land = new LandData
        {
            GlobalID = Id("c1"),
            LocalID = 1,
            Name = "Your Parcel",
            Description = "",
            OwnerID = c.OwnerId is null ? ParcelOwner : new UUID(c.OwnerId),
            GroupID = c.GroupId is null ? UUID.Zero : new UUID(c.GroupId),
            IsGroupOwned = c.GroupOwned,
            OtherCleanTime = c.OtherCleanTime,
            MediaURL = "https://example.test/stored",
            MusicURL = "https://example.test/stored-music",
            SalePrice = c.StartSalePrice,
            PassPrice = c.StartPassPrice,
            PassHours = c.StartPassHours,
            SeeAVs = c.StartSeeAvs,
            ObscureMusic = c.StartObscureMusic,
            ObscureMedia = c.StartObscureMedia,
        };
        if (c.Flags is { } flags)
            land.Flags = flags;
        if (c.StartAuthBuyer is { } buyer)
            land.AuthBuyerID = new UUID(buyer);
        if (c.StartLocation is { Length: 3 } start)
            land.UserLocation = new Vector3(start[0], start[1], start[2]);
        if (c.StartLookAt is { Length: 3 } startLook)
            land.UserLookAt = new Vector3(startLook[0], startLook[1], startLook[2]);
        if (c.HasBan)
            land.ParcelAccessList.Add(new LandAccessEntry
            {
                AgentID = Banned,
                Expires = 0,
                Flags = AccessList.Ban,
            });

        var parcel = new LandObject(land, scene) { LandBitmap = Bitmap(c.Cells) };
        LandData stored = null;
        int storedLocalId = -1;
        scene.LandChannel = InputProxy.For<ILandChannel>((m, a) =>
        {
            if (m != "UpdateLandObject" || a.Length != 2 || a[0] is not int localId)
                throw Unexpected(m);
            storedLocalId = localId;
            stored = (LandData)a[1];
            return null;
        });

        var client = InputProxy.For<IClientAPI>((m, a) => m switch
        {
            "get_AgentId" => actor,
            _ => throw Unexpected(m),
        });

        // The viewer echoes its cached copy for every field the case does not
        // change (LLClientView.cs 10908-10930 reads them all from the packet).
        var args = Args(c.Update, land);
        bool snap = true;
        bool overlay = true;
        bool updated = parcel.UpdateLandProperties(args, client, out snap, out overlay);

        // LandManagementModule.UpdateLandObject (252-275) replaces the land
        // object's LandData, so a later packet's gate reads the stored parcel:
        // this is the gate ParcelSetOtherCleanTime reads (LandManagementModule.cs 2384).
        if (stored is not null)
            parcel.LandData = stored;
        bool landOptions = scene.Permissions.CanEditParcelProperties(
            actor, parcel, GroupPowers.LandOptions, false);

        return new
        {
            id = c.Id,
            actor = c.Actor,
            updated,
            snapSelection = snap,
            needOverlay = overlay,
            landOptions,
            storedLocalId = stored is null ? -1 : storedLocalId,
            before = Record(land),
            after = stored is null ? null : Record(stored),
        };
    }

    static bool MemberOf(Case c, UUID group)
    {
        // The parcel's own group, and the group the update asks for.
        UUID asked = c.Update?.GroupID is { Length: > 0 } text ? new UUID(text) : UUID.Zero;
        UUID held = c.GroupId is { Length: > 0 } stored ? new UUID(stored) : UUID.Zero;
        return group == held || group == asked;
    }

    /// The id each actor name sends. "admin" is the stranger with a grid level
    /// of 200, which `IsGridAdministrator` (PermissionsModule.cs 641-660) reads
    /// from the account service when there is no scene presence.
    static UUID ActorId(string actor) => actor switch
    {
        "owner" => ParcelOwner,
        "estate-owner" => EstateOwner,
        "manager" => Manager,
        "stranger" => Stranger,
        "admin" => Stranger,
        "member" => Stranger,
        _ => throw new InvalidOperationException($"unknown actor {actor}"),
    };

    static bool[,] Bitmap(string cells)
    {
        int side = RegionSize / Constants.LandUnit;
        var bitmap = new bool[side, side];
        for (int y = 0; y < side; y++)
            for (int x = 0; x < side; x++)
                bitmap[x, y] = cells switch
                {
                    "all" => true,
                    "west" => x < side / 2,
                    "none" => false,
                    _ => throw new InvalidOperationException($"unknown cells {cells}"),
                };
        return bitmap;
    }

    static LandUpdateArgs Args(Update u, LandData land)
    {
        // LLClientView.cs 10908-10930: the packet carries every field below,
        // so a case that does not set one sends the parcel's stored value back,
        // as the viewer's cached copy does. The packet carries none of the media
        // type, description, size or loop and none of the avatar settings, so
        // those args stay at their defaults and
        // WithoutMediaDetailsAndAvatarSettings is true.
        var args = new LandUpdateArgs { WithoutMediaDetailsAndAvatarSettings = true };
        args.Name = u?.Name ?? land.Name;
        args.Desc = u?.Desc ?? land.Description;
        args.ParcelFlags = u?.ParcelFlags ?? land.Flags;
        args.SalePrice = u?.SalePrice ?? land.SalePrice;
        args.AuthBuyerID = u?.AuthBuyerID is { } buyer ? new UUID(buyer) : land.AuthBuyerID;
        args.GroupID = u?.GroupID is { } group ? new UUID(group) : land.GroupID;
        args.Category = u?.Category is { } category ? (ParcelCategory)category : land.Category;
        args.UserLocation = u?.UserLocation is { Length: 3 } at
            ? new Vector3(at[0], at[1], at[2])
            : land.UserLocation;
        args.UserLookAt = u?.UserLookAt is { Length: 3 } look
            ? new Vector3(look[0], look[1], look[2])
            : land.UserLookAt;
        args.LandingType = u?.LandingType ?? land.LandingType;
        args.MusicURL = u?.MusicURL ?? land.MusicURL;
        args.MediaURL = u?.MediaURL ?? land.MediaURL;
        args.MediaID = u?.MediaID is { } media ? new UUID(media) : land.MediaID;
        args.MediaAutoScale = u?.MediaAutoScale ?? land.MediaAutoScale;
        args.PassPrice = u?.PassPrice ?? land.PassPrice;
        args.PassHours = u?.PassHours ?? land.PassHours;
        args.SnapshotID = u?.SnapshotID is { } snapshot ? new UUID(snapshot) : land.SnapshotID;
        return args;
    }

    static object Record(LandData land) => new
    {
        localId = land.LocalID,
        globalId = land.GlobalID.ToString(),
        name = land.Name,
        description = land.Description,
        ownerId = land.OwnerID.ToString(),
        groupId = land.GroupID.ToString(),
        isGroupOwned = land.IsGroupOwned,
        flags = land.Flags,
        // ParcelCategory's backing is sbyte (OpenMetaverse 1.2.9), so (sbyte)
        // is the stored value and (int) sign-extends it as the pin's LLSD path
        // (LLClientView.cs 6784) sends it.
        category = (int)(sbyte)land.Category,
        salePrice = land.SalePrice,
        authBuyerId = land.AuthBuyerID.ToString(),
        landingType = land.LandingType,
        userLocation = new[] { land.UserLocation.X, land.UserLocation.Y, land.UserLocation.Z },
        userLookAt = new[] { land.UserLookAt.X, land.UserLookAt.Y, land.UserLookAt.Z },
        musicUrl = land.MusicURL,
        mediaUrl = land.MediaURL,
        mediaId = land.MediaID.ToString(),
        mediaAutoScale = land.MediaAutoScale,
        passPrice = land.PassPrice,
        passHours = land.PassHours,
        snapshotId = land.SnapshotID.ToString(),
        otherCleanTime = land.OtherCleanTime,
        seeAvs = land.SeeAVs,
        anyAvSounds = land.AnyAVSounds,
        groupAvSounds = land.GroupAVSounds,
        mediaType = land.MediaType,
        mediaDescription = land.MediaDescription,
        mediaWidth = land.MediaWidth,
        mediaHeight = land.MediaHeight,
        mediaLoop = land.MediaLoop,
        obscureMedia = land.ObscureMedia,
        obscureMusic = land.ObscureMusic,
        access = land.ParcelAccessList.Select(entry => new
        {
            agentId = entry.AgentID.ToString(),
            flags = (uint)entry.Flags,
            expires = entry.Expires,
        }).ToArray(),
    };

    static Exception Unexpected(string method) =>
        new InvalidOperationException($"unexpected service call {method}");

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: ParcelPropsOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        Culture.SetCurrentCulture();
        Culture.SetDefaultCurrentCulture();
        string path = Path.GetFullPath(Path.Combine(args[1], "observations.json"));
        string json;
        int count;
        try
        {
            var rows = Cases.Select(input => new { input, observed = Observe(input) }).ToArray();
            count = rows.Length;
            var fixture = new
            {
                revision = args[3],
                regionSize = RegionSize,
                users = new
                {
                    scope = Scope.ToString(),
                    estateOwner = EstateOwner.ToString(),
                    manager = Manager.ToString(),
                    parcelOwner = ParcelOwner.ToString(),
                    stranger = Stranger.ToString(),
                    parcelGroup = ParcelGroup.ToString(),
                    otherGroup = OtherGroup.ToString(),
                    banAgent = BanAgent.ToString(),
                    banned = Banned.ToString(),
                },
                cases = rows,
            };
            var options = new JsonSerializerOptions
            {
                WriteIndented = true,
                PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
            };
            json = JsonSerializer.Serialize(fixture, options).ReplaceLineEndings("\n") + "\n";
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"parcel-props: {error}");
            return 1;
        }

        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"parcel-props: missing fixture {path}");
                return 1;
            }
            string storedText = File.ReadAllText(path).ReplaceLineEndings("\n");
            if (storedText != json)
            {
                Console.Error.WriteLine("parcel-props: fixture differs from the pinned observation");
                return 1;
            }
        }
        Console.WriteLine($"parcel-props: {count} cases {args[0]} passed");
        return 0;
    }
}

public class InputProxy : DispatchProxy
{
    Func<string, object[], object> read;

    public static T For<T>(Func<string, object[], object> read)
        where T : class
    {
        T proxy = Create<T, InputProxy>();
        ((InputProxy)(object)proxy).read = read;
        return proxy;
    }

    protected override object Invoke(MethodInfo method, object[] args) => read(method.Name, args);
}
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Land-buy oracle for Q659 (P5.10): the callback flags and the stored parcel
// the pinned land buy produces.
//
// Drives the real path: `Scene.ProcessParcelBuy` (Scene.PacketHandlers.cs
// 301-313) through the real `EventManager` triggers into the real
// `LandManagementModule.EventManagerOnValidateLandBuy` (1827-1864) and
// `EventManagerOnLandBuy` (1806-1820), over the real `LandObject.UpdateLandSold`
// (748-770) and the module's own `UpdateLandObject` (252-275), with the real
// `DefaultPermissionsModule` and — where the case subscribes it — the real
// `SampleMoneyModule.ValidateLandBuy`/`processLandBuy` (708-728), subscribed
// the way the module's `AddRegion` (168-169) subscribes them: delegates over
// the two private methods, because `AddRegion`'s HTTP registration needs a
// `MainServer` this process does not have. A recorder subscribed last in each
// phase snapshots the `LandBuyArgs` after every handler of that phase ran, so
// the fixture is the recorded callback the row closes on: the flags after the
// validate phase, after the buy phase and after the transfer phase, whether
// the transfer stored, and the full `LandData` before and after.
//
// The money cases come in three shapes: the shipped module subscribed (the
// stock region's), no handler at all (the state this row's production code is
// in until P5.38 subscribes the module — the row's "with no callback the
// flags stay false and nothing transfers, including price 0"), and a stand-in
// that supplies the gate's inputs directly, for the `amountDebited` short of
// the price shape the shipped module cannot produce (it always debits the
// full price). The stand-in only supplies inputs; every decision recorded is
// the pin's own code.
//
// Q713 (row P5.38) added the viewer rig. The cases before it install no
// clients and no presences, so the transfer handler's two sends (1818-1819)
// and `SellLandObjects`' presence lookups have nothing to walk. A case with a
// `rig` installs real viewers into the same real scene — an `LLClientView` and
// a `ScenePresence` through the circuit path object-buy-oracle proved, and an
// npc through the pin's own NPCModule sequence (NPCModule.cs 228, because
// `LLClientView.Start` hardcodes `PresenceType.User` at LLClientView.cs 819) —
// prims over the parcel, and a recording `IBuySellModule`. Each viewer's client
// is wrapped in a `DispatchProxy` that records the two calls the sends make on
// it and forwards everything else, and takes both the presence's
// `ControllingClient` and the scene's client-manager slot, so 1818 and 1819 are
// seen on one object per viewer in the order the pin made them. The pin's own
// code makes every decision; the rig only stands where the viewer stands.
//
// Q713's review-fix round added the five cases at the end of the list: the
// sale walk's four permission rules a position-only filter loses — the
// primsOverMe rebuild's attachment exclusion (LandManagementModule.cs 1205),
// the administrator answer's place behind the attachment refusal (1900 ahead
// of 1903), the deeded group's membership answer read from the group service
// (PermissionsModule.cs 1921 over 530-541), and the nil actor's refusal ahead
// of every check (1896). The rig grew with them: a prim can be deeded (its
// owner is its group) or worn (`AttachmentPoint`), and the group module's
// two-argument `GetMembershipData` answers a declared group for a sell case.
//
// It writes fixtures/land-buy/. Ordinary `cargo xtask check` does not run it.
// See README.md.

using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.Extensions.Logging;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.World.Land;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.OptionalModules.World.MoneyModule;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;
using RegionInfo = OpenSim.Framework.RegionInfo;

namespace Ferroan.LandBuyOracle;

/// <summary>
/// Observations of the land buy at Pin10 7dbaf74dd6: the two
/// <c>LandManagementModule</c> handlers the UDP <c>ParcelBuy</c> reaches
/// through <c>Scene.ProcessParcelBuy</c>, the money module's two handlers
/// that feed the transfer gate, and the <c>LandData</c>
/// <c>UpdateLandSold</c> stores when the gate admits.
/// </summary>
/// <remarks>
/// The scene is a real <c>Scene</c> over a real <c>RegionInfo</c>, the land
/// channel is the real <c>LandManagementModule</c> wired the way
/// <c>ServicesConnectorModule</c> wires it (<c>Initialise</c>,
/// <c>AddRegion</c>, <c>RegionLoaded</c>), the parcel is a real
/// <c>LandObject</c> added through the module's own <c>AddLandObject</c>, and
/// the permission decision is the real <c>DefaultPermissionsModule</c>. A case
/// without a <c>rig</c> — every case recorded before Q713 — holds no clients
/// and no presences, so the transfer handler's two sends (1818-1819) and
/// <c>SellLandObjects</c>' presence lookups have nothing to walk and the
/// recording carries the flags and the stored data. A case with a <c>rig</c>
/// installs viewers, prims and a recording <c>IBuySellModule</c>, and the
/// record adds what the pin's sends reached and what <c>SellLandObjects</c>
/// walked. Nothing here reimplements a decision.
/// </remarks>
static class Program
{
    static UUID Id(string tail) => new("00000000-0000-4000-8000-" + tail.PadLeft(12, '0'));

    static readonly UUID Scope = Id("5c0be");
    static readonly UUID EstateOwner = Id("e1");
    static readonly UUID Manager = Id("e2");
    static readonly UUID ParcelOwner = Id("a1");
    /// <summary>The buyer in every case: the handler asks about the parcel's
    /// owner, never the buyer's rank.</summary>
    static readonly UUID Buyer = Id("b1");
    /// <summary>A second id: the authorised buyer in its case, and the
    /// grid-god owner in the admin-resale case.</summary>
    static readonly UUID Other = Id("b2");
    static readonly UUID ParcelGroup = Id("f1");
    static readonly UUID OtherGroup = Id("f2");
    /// <summary>The rig's extra ids: a third root for the walk's order, and the
    /// npc. A prim's owner is one of the ids above.</summary>
    static readonly UUID Third = Id("b3");
    static readonly UUID Npc = Id("e5");

    /// <summary>The tag an id resolves from. The rig names every viewer and
    /// prim owner by tag so the record can name it back, and an unknown tag is
    /// a mistake in the case list rather than a new agent. <c>nil</c> is the
    /// nil UUID, which the nil-previous-owner case owns a prim with: 1896's
    /// <c>userID.IsZero()</c> guard refuses the actor before any owner
    /// comparison, and the prim makes the refusal the only possible answer.</summary>
    static UUID AgentOf(string tag) => tag switch
    {
        "buyer" => Buyer,
        "owner" => ParcelOwner,
        "other" => Other,
        "third" => Third,
        "npc" => Npc,
        "estate" => EstateOwner,
        "manager" => Manager,
        "nil" => UUID.Zero,
        _ => throw new InvalidOperationException("the rig names no agent " + tag),
    };

    const int RegionSize = 256;

    /// <summary><c>LandData</c>'s own default flags (LandData.cs 60-64), the
    /// seven bits the god mark writes. Every case sets them, so a recorded
    /// refusal shows the sale bits absent and a recorded transfer shows the
    /// four cleared bits leaving these seven.</summary>
    const uint BaseFlags = 0x2800_204b;

    /// <summary>Every bit <c>UpdateLandSold</c> clears (LandObject.cs 761),
    /// read off the package the pin binds and recorded once below.</summary>
    const uint SaleAndDirectory = (uint)(ParcelFlags.ForSale | ParcelFlags.ForSaleObjects
        | ParcelFlags.SellParcelObjects | ParcelFlags.ShowDirectory);

    /// <summary>The seeded parcel's coverage in the half-region cases: the west
    /// and south quarter of a 256 m region, so cells 0..31 are the parcel's and
    /// cells 32..63 belong to nothing unless a neighbour says otherwise.
    /// Declared before <see cref="Cases"/>, whose initializer reads it.</summary>
    static readonly Rect Half = new(0, 0, 127, 127);

    /// <summary>The parcel beside the seeded one in those cases: the opposite
    /// quarter, which <c>AddLandObject</c> (746-828) accepts because the two
    /// bitmaps do not meet.</summary>
    static readonly Neighbour NeighbourParcels = new("neighbour", new Rect(128, 128, 255, 255));

    /// <summary>The `[Startup]` keys <c>DefaultPermissionsModule.Initialise</c>
    /// reads.</summary>
    record Settings(
        string permissionmodules = "DefaultPermissionsModule",
        bool serverside_object_permissions = true,
        bool allow_grid_gods = true,
        bool region_owner_is_god = false,
        bool region_manager_is_god = false,
        bool force_grid_gods_only = false,
        bool automatic_gods = false,
        bool implicit_gods = false)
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

    /// <summary>The money module's two handlers' outputs for the gate shapes
    /// the shipped module cannot produce: the validate phase's answer and the
    /// buy phase's debit. The stand-in mirrors the module's split
    /// (708-728): <c>economyValidated</c> in the validate phase, and
    /// <c>amountDebited</c> in the buy phase only when validated.</summary>
    record MoneyStandIn(bool EconomyValidated, int AmountDebited);

    /// <summary>A rectangle of the region in metres, both ends included: the
    /// covered bitmap cells are <c>X0 / 4 .. X1 / 4</c> by <c>Y0 / 4 .. Y1 /
    /// 4</c> (<c>Constants.LandUnit</c> is 4). Null means the whole region,
    /// which is what every case recorded before Q713 seeds.</summary>
    record Rect(int X0, int Y0, int X1, int Y1);

    /// <summary>One viewer the rig installs. <c>Root</c> false leaves the
    /// presence the child agent the circuit makes it (SceneGraph.cs 733);
    /// <c>Npc</c> installs it through the pin's own NPC path, because a
    /// viewer's circuit always makes a <c>PresenceType.User</c> presence
    /// (LLClientView.cs 819).</summary>
    record Viewer(string Tag, int X, int Y, bool Root = true, bool Npc = false);

    /// <summary>A parcel the region holds beside the seeded one, so a viewer
    /// standing in it is over a different parcel and not over no parcel at
    /// all. <c>AddLandObject</c> (746-828) refuses an overlap, so the case's
    /// rectangles must not meet.</summary>
    record Neighbour(string Tag, Rect Coverage, string Owner = "owner");

    /// <summary>One prim over the region, which
    /// <c>SellLandObjects</c>' walk (1893-1900) takes from the parcel's
    /// <c>primsOverMe</c>. <c>Masks</c> sets the root part's base and owner
    /// masks together; null leaves the shape's own. <c>Group</c> deeds the
    /// prim to that group — the part's owner becomes the group id, so the
    /// UUID overload's group branch (1917-1919, <c>OwnerID</c> equal to
    /// <c>GroupID</c>) is the one it reaches — and <c>Attached</c> wears it,
    /// which the primsOverMe rebuild drops before the walk ever sees it
    /// (LandManagementModule.cs 1205, <c>!sog.IsAttachment</c>). Both leave
    /// their key out when unset, so the cases recorded before this round keep
    /// their exact input.</summary>
    record Prim(
        string Tag,
        int X,
        int Y,
        string Owner = "owner",
        uint? Masks = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
        string Group = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
        bool Attached = false);

    /// <summary>The group service's answer for one group in a sell case: the
    /// group the deeded prim carries and the powers <c>GetMembershipData</c>
    /// answers for anyone asking about it. <c>Powers</c> 0 is a member with
    /// no powers, which <c>IsGroupMember</c>'s second clause (539) refuses
    /// the sale power for.</summary>
    record GroupAnswer(string GroupId, ulong Powers);

    /// <summary>
    /// The P5.38 rig for one case: the seeded parcel's coverage, the viewers
    /// installed into the region in the order they are added, the parcels
    /// beside it, the prims over it, whether the region holds a recording
    /// <c>IBuySellModule</c>, and a land-properties sequence the seed holds
    /// before the buy so the walk's snap send has a stored value to reuse.
    /// Null — every case recorded before this row — installs none of it, so
    /// the transfer handler's two sends have nothing to walk and the record
    /// carries the flags and the stored data alone.
    /// </summary>
    record Rig(
        Rect SeedCoverage = null,
        Viewer[] Viewers = null,
        Neighbour[] Neighbours = null,
        Prim[] Prims = null,
        bool BuySellModule = false,
        int PreSequence = 0);

    /// <summary>One observation input.</summary>
    record Case(
        string Id,
        // The parcel before the buy. OwnerId null is the parcel owner; the
        // buyer is always the stranger.
        string OwnerId = null,
        string GroupId = null,
        bool GroupOwned = false,
        uint? Flags = null,
        int StartSalePrice = 0,
        string StartAuthBuyer = null,
        // The owner's account level, which `IsGridAdministrator` (641-660)
        // reads from the account service for the admin-resale case.
        int OwnerUserLevel = 0,
        // The packet's blocks (HandleParcelBuyRequest 8958-8966 reads these;
        // `authenticated` is the handler's hardcoded false).
        string BuyGroupId = null,
        bool Final = false,
        bool BuyGroupOwned = false,
        bool RemoveContribution = false,
        // Buys local id 99, which the region does not hold.
        bool UnknownParcel = false,
        int Area = 768,
        int Price = 0,
        // The region and the estate.
        bool AllowLandResell = true,
        bool EstateManagers = false,
        // The groups module's answer for the group being bought for.
        bool Member = false,
        ulong Powers = 0,
        // The groups module's answer for a deeded prim's group: the UUID
        // overload's group branch (1917-1921) asks IsGroupMember about the
        // prim's GroupID, and IsGroupMember (530-541) reads
        // GroupsModule.GetMembershipData — the group service, not the
        // seller's client cache. Null keeps the shipped shape: only the group
        // being bought for answers, and a deeded prim is refused as a
        // stranger's prim is. The attribute leaves the key out of every case
        // that declares none.
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
        GroupAnswer SellMembership = null,
        // The money module: subscribe the shipped handlers, or a stand-in
        // for the gate shapes the shipped module cannot produce. With both
        // off the region holds no money handler at all — the state this
        // row's production code is in until P5.38.
        bool MoneyModule = true,
        bool SellEnabled = true,
        MoneyStandIn Money = null,
        // A stand-in validator subscribed before the land module's, marking
        // the buy validated (1829's guard).
        bool PreValidated = false,
        bool NoPermissionsModule = false,
        Settings Settings = null,
        // The P5.38 viewer rig. Null installs no clients and no presences, so
        // the record carries no send fields, and the attribute leaves the key
        // out of the input entirely: the cases recorded before this row keep
        // their exact input.
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
        Rig Rig = null);

    static readonly Case[] Cases =
    [
        // The admitted buy: ForSale, the price covers, no authorised buyer,
        // the shipped module validated and charged. The packet carries the
        // passthrough fields at non-default values so the recording shows
        // them carried (no handler in this row reads them).
        new("buy-admitted", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, Final: true, RemoveContribution: true),
        // An offered price above the sale price buys at the offered price:
        // the claim stores what the packet carried (759).
        new("buy-price-above-sale", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 700),
        // 1854: the price must cover the sale price. The money module still
        // validates and debits — its handlers run whatever the land half
        // answered — and the transfer gate refuses on landValidated.
        new("buy-price-short", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 499),
        // The signed comparison at 1854: a negative offered price against a
        // zero sale price is short, and the gate's `<= 0` term would have
        // passed it had the land half admitted.
        new("buy-negative-price", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            Price: -5),
        // 1842-1845: "Sell objects with land" alone is not a sale. The
        // viewer's cancel leaves the bit set, and the money half still
        // charges; nothing transfers.
        new("buy-not-for-sale-objects-bit-only",
            Flags: BaseFlags | (uint)ParcelFlags.SellParcelObjects,
            StartSalePrice: 500, Price: 500),
        // The family's other object bit on its own: `ForSaleObjects` (128),
        // the bit `llSetParcelForSale`'s PARCEL_SALE_OBJECTS option sets
        // beside `ForSale` (LSLSystemAPI.cs 10502) and the transfer mask
        // clears (LandObject.cs 760). The validate term reads `ForSale`
        // alone (1845), so this refuses too — the validate-side decoy
        // beside `buy-clears-all-four-bits`'s transfer-side mask: a port
        // that widens the term to the family fails the replay here. The
        // money half still charges; nothing transfers.
        new("buy-not-for-sale-for-sale-objects-bit-only",
            Flags: BaseFlags | (uint)ParcelFlags.ForSaleObjects,
            StartSalePrice: 500, Price: 500),
        // The same refusal with no sale bit at all.
        new("buy-not-for-sale-plain", Flags: BaseFlags, StartSalePrice: 500, Price: 500),
        // 1854: an authorised buyer other than the requester refuses.
        new("buy-wrong-authorised-buyer", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, StartAuthBuyer: Other.ToString(), Price: 500),
        // The authorised buyer is admitted.
        new("buy-right-authorised-buyer", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, StartAuthBuyer: Buyer.ToString(), Price: 500),
        // 1847-1848 with 1870-1874: resale blocked — the estate flag off and
        // the parcel's owner neither estate staff nor administrator.
        new("buy-resale-blocked", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, AllowLandResell: false),
        // CanResell's estate term asks about the parcel's owner: the estate
        // owner sells with the flag off.
        new("buy-resale-estate-owner", OwnerId: EstateOwner.ToString(),
            Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, AllowLandResell: false),
        // A listed manager selling with the flag off.
        new("buy-resale-manager", OwnerId: Manager.ToString(),
            Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, AllowLandResell: false,
            EstateManagers: true),
        // IsAdministrator's grid term on the owner: the account service
        // answers the owner a level of 200 (641-660).
        new("buy-resale-admin-owner", OwnerId: Other.ToString(), OwnerUserLevel: 200,
            Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, AllowLandResell: false),
        // Under bypass `IsGridAdministrator` (641-643) answers the module's
        // bypass value for a non-nil user, so the owner is an administrator
        // and CanResell passes with the flag off.
        new("buy-resale-bypass", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, AllowLandResell: false,
            Settings: new Settings(serverside_object_permissions: false)),
        // With no permissions module registered the handler-less
        // `Scene.Permissions.IsAdministrator` (911-923) answers true, and
        // CanResell passes with the flag off.
        new("buy-resale-no-permissions-module",
            Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, AllowLandResell: false,
            NoPermissionsModule: true),
        // 1850-1852: a group buy needs the buyer's LandDeed power in the
        // group being bought for. A member with only LandSetSale refuses,
        // and the money half still charges.
        new("buy-group-without-deed", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, BuyGroupId: ParcelGroup.ToString(),
            BuyGroupOwned: true, Member: true,
            Powers: (ulong)GroupPowers.LandSetSale),
        // The member with the power buys for the group: the stored owner and
        // group are the group's, and the parcel is group-owned (751-754).
        new("buy-group-with-deed", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, BuyGroupId: ParcelGroup.ToString(),
            BuyGroupOwned: true, Member: true,
            Powers: (ulong)GroupPowers.LandDeed),
        // 1851: a zero group id refuses whatever the powers say.
        new("buy-group-zero-id", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, BuyGroupOwned: true, Member: true,
            Powers: (ulong)GroupPowers.LandDeed),
        // No membership at all is no powers (1880-1881).
        new("buy-group-not-member", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, BuyGroupId: ParcelGroup.ToString(),
            BuyGroupOwned: true),
        // A personal buy keeps the packet's group field: `GroupID` stores it
        // unconditionally (752) while the owner is the buyer (751) and the
        // parcel stays personal.
        new("buy-personal-keeps-packet-group", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, BuyGroupId: ParcelGroup.ToString()),
        // The row's "with no callback the flags stay false and nothing
        // transfers, including price 0": no money handler subscribed, the
        // land half admits, and the gate refuses on economyValidated.
        new("buy-no-money-module", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, MoneyModule: false),
        new("buy-no-money-module-price-zero", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            Price: 0, MoneyModule: false),
        // TB220's first outcome: SellEnabled off refuses a priced buy —
        // `ValidateLandBuy` (708-718) returns without validating, and
        // `processLandBuy` leaves the debit at zero.
        new("buy-sell-disabled-price-positive",
            Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, SellEnabled: false),
        // TB220's second outcome: the same module validates a price of 0,
        // debits it, and the gate's `<= 0` term admits it.
        new("buy-sell-disabled-price-zero", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            Price: 0, SellEnabled: false),
        // The gate's coverage term from below: the stand-in validated and
        // debited one short, so `amountDebited >= parcelPrice` (1808) refuses.
        // The shipped module always debits the full price, so this shape is
        // the stand-in's.
        new("buy-standin-debit-short", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, MoneyModule: false,
            Money: new MoneyStandIn(true, 499)),
        // The stand-in's coverage term from above: debited exactly, the gate
        // admits.
        new("buy-standin-debit-exact", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, MoneyModule: false,
            Money: new MoneyStandIn(true, 500)),
        // The coverage term from above and the claim price's source: the
        // stand-in debits more than the price, the gate admits (700 >= 500),
        // and the recorded claim price is the packet's 500 — `UpdateLandSold`
        // is called with `e.parcelPrice` (LandManagementModule.cs 1817), not
        // the debit. The shipped module always debits the full price, so no
        // stored case of its own can tell the two apart; this one can.
        new("buy-standin-debit-over", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, MoneyModule: false,
            Money: new MoneyStandIn(true, 700)),
        // The mask at 760, bit by bit: a parcel carrying all four sale and
        // directory bits besides the default seven transfers, and the
        // recorded flags are exactly `0x2800204b` — every one of the four
        // cleared, so a transposed or dropped constant in the port's mask
        // leaves a bit the recording shows cleared. The `SellParcelObjects`
        // bit makes `UpdateLandSold` call `SellLandObjects` (767-768), which
        // returns at the missing BuySellModule (1872-1900; P5.38's).
        new("buy-clears-all-four-bits",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.ForSaleObjects
                | ParcelFlags.SellParcelObjects | ParcelFlags.ShowDirectory),
            StartSalePrice: 500, Price: 500),
        // 1831-1836: the validate handler's lookup finds nothing and returns;
        // the money half still runs; the gate refuses on landValidated and
        // nothing stores.
        new("buy-missing-parcel", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500, UnknownParcel: true),
        // 1810-1815 with 1829: the pre-validated buy passes the gate (the
        // stand-in validator marked it, the money half charged it) and the
        // transfer handler's own lookup finds nothing, so nothing stores.
        new("buy-missing-parcel-prevalidated", StartSalePrice: 500, Price: 500,
            UnknownParcel: true, PreValidated: true),
        // 1829's guard, observable: the stand-in marked the buy validated, so
        // the land module's handler skips — the parcel is not ForSale and the
        // price is short, and the buy transfers anyway.
        new("buy-prevalidated-guard-skips-validation", Flags: BaseFlags,
            StartSalePrice: 500, Price: 100, PreValidated: true),

        // ---- Q713 (row P5.38): the transfer handler's two sends ------------
        //
        // The seven cases below install viewers and record what the pin's sends
        // reached. `seed` is the half-region coverage the neighbour cases need;
        // the neighbour is the parcel a viewer can stand on that is not the
        // seeded one, and "no parcel" is the same rectangle with the neighbour
        // left out.

        // One root on the parcel: the overlay at 1818 reaches it and the walk
        // at 1819 gives it the snap send — sequence 0, snap true, result
        // LAND_RESULT_SINGLE (0) — naming the parcel it is about.
        new("p538-root-over-parcel", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)])),
        // A root over a different parcel: the seeded parcel's ContainsPoint
        // (1042) is false there, so the walk's last branch (1051) sends -10000
        // with no snap. The neighbour makes "a different parcel" literal rather
        // than "no parcel at all".
        new("p538-root-over-neighbour", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(SeedCoverage: Half, Neighbours: [NeighbourParcels],
                Viewers: [new Viewer("buyer", 192, 192)])),
        // A root over no parcel: inside the region and outside every parcel's
        // bitmap, so ContainsPoint is false for the same reason. This is the
        // case that tells SendLandUpdateToAvatars (1028-1053), which sends
        // -10000 to such a root, apart from LandManagementModule's
        // UpdateLandProperties (1648-1680), which sends nothing when its own
        // GetLandObject finds no parcel under the avatar.
        new("p538-root-over-no-parcel", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(SeedCoverage: Half, Viewers: [new Viewer("buyer", 192, 192)])),
        // A child agent standing on the parcel: the IsChildAgent branch
        // (1035-1039) returns before ContainsPoint, so a child over the parcel
        // is refused the snap send and gets -10000 with no snap. A port that
        // checked the parcel first, or that promoted the child to a root,
        // records a different sequence here.
        new("p538-child-over-parcel", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32, Root: false)])),
        // An npc: nothing at all. The walk skips it at 1032-1033 and
        // SendParcelOverlay skips it at 1430-1432, so neither send reaches it.
        // The root beside it is recorded, so the npc's empty entry is not a
        // vacuous one.
        new("p538-npc-over-parcel", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers:
            [
                new Viewer("npc", 32, 32, Npc: true),
                new Viewer("buyer", 64, 64),
            ])),
        // The walk's order and m_lastSeqId's effect inside one buy. Three roots
        // are added in this order: on the parcel, on the neighbour, on the
        // parcel again. The first takes sequence 0 and stores nothing
        // (510-513); the second takes -10000 and stores it (516-518); the
        // third's snap send at sequence 0 therefore carries the stored -10000
        // and not 0. GetScenePresences (SceneGraph.cs 963-988) hands the walk
        // the presence map's values, so the record's order is the order the
        // viewers were added.
        new("p538-walk-order", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(SeedCoverage: Half, Neighbours: [NeighbourParcels],
                Viewers:
                [
                    new Viewer("buyer", 32, 32),
                    new Viewer("other", 192, 192),
                    new Viewer("third", 64, 64),
                ])),
        // A seed that already holds a non-zero last sequence: the rig asks the
        // land object for its properties at sequence 77 before the buy, which
        // stores 77 (516-518), so the walk's snap send at sequence 0 carries 77
        // and not 0 — and the second viewer's -10000 then stores -10000 over
        // it, which is what a later snap send would reuse.
        new("p538-last-seq-seeded", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(PreSequence: 77, SeedCoverage: Half, Neighbours: [NeighbourParcels],
                Viewers:
                [
                    new Viewer("buyer", 32, 32),
                    new Viewer("other", 192, 192),
                ])),

        // ---- Q713 (row P5.38): SellLandObjects (1872-1900) -----------------

        // SellParcelObjects on the seeded parcel with no IBuySellModule in the
        // region: SellLandObjects reaches 1880-1885 and logs "BuySellModule not
        // found". The buyer stands on the parcel, so the two sends are recorded
        // as well — the sale and the sends are independent, and the log is the
        // only thing that names this return.
        new("p538-sell-no-buysell-module",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)])),
        // The module registered and the new owner absent from the scene:
        // 1887-1891 logs "New owner is not present in scene". The rig installs
        // a root on the parcel who is not the buyer, so the sends are recorded
        // and the buyer's absence is what stops the walk.
        new("p538-sell-buyer-absent",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("other", 32, 32)], BuySellModule: true)),
        // The module registered and the buyer present: the walk at 1893-1900
        // runs over the parcel's primsOverMe. Two prims stand on the parcel —
        // one owned by the parcel's previous owner and one owned by a stranger
        // — and CanSellObject (1897, PermissionsModule.cs 1891-1920) admits
        // only the first, so the record names the object, the client, the
        // category, the sale type and the price BuyObject was called with.
        new("p538-sell-buyer-present",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims: [new Prim("owned", 16, 16, "owner"), new Prim("stranger", 40, 40, "other")])),
        // The seeded parcel group-owned: 762-763's !LandData.IsGroupOwned term
        // is false, so sellObjects is false and SellLandObjects is never
        // called — no log and no BuyObject, the same shape as the bit being
        // clear and distinguished from it only by before.isGroupOwned.
        // (1877-1878's own return is unreachable from UpdateLandSold:
        // sellObjects already requires !groupOwned from the packet, and
        // UpdateLandObject (265) stores IsGroupOwned = groupOwned.)
        new("p538-sell-group-owned",
            OwnerId: ParcelGroup.ToString(), GroupId: ParcelGroup.ToString(), GroupOwned: true,
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims: [new Prim("owned", 16, 16, "owner")])),
        // The bit set and the buy refused: the gate at 1808 refuses on the
        // price, so UpdateLandSold never runs, SellLandObjects is never called
        // and neither send happens — the record's send list is empty while the
        // viewers are still listed.
        new("p538-sell-bit-set-buy-refused",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 499,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims: [new Prim("owned", 16, 16, "owner")])),
        // The buy refused with no sale bit at all: the gate refuses, so neither
        // the overlay at 1818 nor the walk at 1819 runs. The viewers stand on
        // the parcel and on the neighbour, so a port that sent outside the gate
        // records two overlay packets and two land properties here.
        new("p538-not-admitted-no-sends", Flags: BaseFlags | (uint)ParcelFlags.ForSale,
            StartSalePrice: 500, Price: 499,
            Rig: new Rig(SeedCoverage: Half, Neighbours: [NeighbourParcels],
                Viewers:
                [
                    new Viewer("buyer", 32, 32),
                    new Viewer("other", 192, 192),
                ])),

        // ---- Q713 review-fix round: the sale walk's filters -------------
        //
        // The five cases below record the four rules the walk's permission
        // answer has that a position-only filter loses: the primsOverMe
        // rebuild's attachment exclusion, the administrator answer's place
        // behind it, the deeded group's membership answer read from the group
        // service, and the nil actor's refusal ahead of every check. Each
        // pairs the refused object with one the pin does sell where the rule
        // allows it, so an empty `objectSales` is never the only thing the
        // record says.

        // The worn prim's exclusion: `EventManagerOnParcelPrimCountUpdate`
        // (1195-1211) rebuilds primsOverMe with `!sog.IsDeleted &&
        // !sog.IsAttachment` (1205), so the attachment never enters the walk
        // 1893-1900 runs, and `CanSellObjectByUserID` would refuse it at
        // 1900-1901 in any case. Both prims stand under the parcel's previous
        // owner with the shape's own transferable masks, so the ground prim's
        // sale is the owner's own (`sog.OwnerID.Equals(userID)`), and the
        // worn one's absence is 1205's — a port that filtered the walk on
        // position alone sells both, and the record names the one that moved.
        new("p538-sell-worn-skipped",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims:
                [
                    new Prim("worn", 16, 16, "owner", Attached: true),
                    new Prim("ground", 40, 40, "owner"),
                ])),
        // The administrator's sale, and the order the attachment refusal
        // holds in it: `IsAdministrator(userID)` (1903) answers before the
        // owner masks and the owner, but the attachment refusal (1900) is
        // ahead of it, so the grid-administrator seller — account level 200,
        // the `IsGridAdministrator` answer 641-660 reads, as
        // `buy-resale-admin-owner` makes one for the land itself — moves the
        // ground prim through 1903 and the worn one stays. A port that read
        // the administrator before the attachment, or that never saw the
        // attachment bit, sells both here.
        new("p538-sell-worn-admin", OwnerUserLevel: 200,
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims:
                [
                    new Prim("worn", 16, 16, "owner", Attached: true),
                    new Prim("ground", 40, 40, "owner"),
                ])),
        // The deeded prim's group branch: `sog.GroupID` non-zero and
        // `sog.OwnerID` equal to it (1917-1919), then `IsGroupMember(sog.
        // GroupID, userID, GroupPowers.ObjectSetForSale)` (1921), and
        // `IsGroupMember` (530-541) reads `GroupsModule.GetMembershipData` —
        // the group service, not the seller's client cache; the presence
        // overload's `GroupMemberPowers(groupID, sp, …)` at 1955 is that
        // one, and the land sale does not reach it (LandObject.cs 1897 over
        // Scene.Permissions.cs 383-397). The rig's group module answers the
        // deeded prim's group with the sale power — `ObjectSetForSale` is
        // 1 << 39 in the OpenMetaverse 1.2.9 package the pin binds, dumped
        // from `OpenMetaverse.dll` — so the pin sells the deeded prim to the
        // previous owner's request, and a port that read the client's
        // membership cache (empty for a seller who logged out) or refused
        // every deeded object leaves it here unsold.
        new("p538-sell-group-deeded",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            SellMembership: new GroupAnswer(ParcelGroup.ToString(),
                (ulong)GroupPowers.ObjectSetForSale),
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims: [new Prim("deeded", 16, 16, Group: ParcelGroup.ToString())])),
        // The same deeded prim with a member who holds no powers:
        // `GetMembershipData` answers a membership whose `GroupPowers` are 0,
        // and `IsGroupMember`'s second clause (539) asks `(GroupPowers &
        // powers) == powers`, so the sale power is not there and the prim
        // stays. This is the case that tells a sale for every deeded object
        // apart from the pin's: the previous one records the sale, this one
        // its refusal, and only the powers term differs.
        new("p538-sell-group-deeded-without-power",
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            SellMembership: new GroupAnswer(ParcelGroup.ToString(), 0),
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims: [new Prim("deeded", 16, 16, Group: ParcelGroup.ToString())])),
        // The nil actor: `CanSellObjectByUserID` returns false on
        // `userID.IsZero()` at 1896, ahead of the attachment refusal (1900)
        // and the administrator answer (1903), so a parcel whose owner is the
        // nil UUID sells nothing — not even the prim owned by the nil UUID
        // itself, which an owner comparison alone would admit
        // (`sog.OwnerID.Equals(userID)` at 1914). The buy itself stores: the
        // gate reads the packet's buyer, and 764's previousOwner is the
        // stored nil the walk then refuses. A port without the nil term sells
        // the nil-owned prim here, where the pin records nothing.
        new("p538-sell-nil-previous-owner", OwnerId: UUID.Zero.ToString(),
            Flags: BaseFlags | (uint)(ParcelFlags.ForSale | ParcelFlags.SellParcelObjects),
            StartSalePrice: 500, Price: 500,
            Rig: new Rig(Viewers: [new Viewer("buyer", 32, 32)], BuySellModule: true,
                Prims: [new Prim("nil-owned", 16, 16, "nil")])),
    ];

    sealed class FixtureScene(RegionInfo info, IConfigSource config) : Scene(info)
    {
        protected override IConfigSource GetConfig() => config;
    }

    /// <summary>The mutable flags of one callback phase, as the recorder saw
    /// them.</summary>
    static object FlagsOf(EventManager.LandBuyArgs e) => new
    {
        landValidated = e.landValidated,
        parcelOwnerId = e.parcelOwnerID.ToString(),
        economyValidated = e.economyValidated,
        amountDebited = e.amountDebited,
        transactionId = e.transactionID,
    };

    static object Observe(Case c)
    {
        UUID actor = Buyer;
        UUID owner = c.OwnerId is null ? ParcelOwner : new UUID(c.OwnerId);
        UUID buyGroup = c.BuyGroupId is null ? UUID.Zero : new UUID(c.BuyGroupId);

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
        info.RegionSettings.AllowLandResell = c.AllowLandResell;

        var config = (c.Settings ?? new Settings()).Config();
        if (c.MoneyModule)
        {
            // What the shipped `[Economy]` section answers for the module:
            // no `economymodule` key keeps the module enabled (248-266), and
            // `SellEnabled` is the gate `ValidateLandBuy` (711) reads (283).
            var economy = config.AddConfig("Economy");
            economy.Set("SellEnabled", c.SellEnabled ? "true" : "false");
        }
        var scene = new FixtureScene(info, config);

        // The account service answers the owner's level for
        // `IsGridAdministrator` (641-660); the scene holds no presence, so
        // the account is the answer.
        scene.RegisterModuleInterface<IUserAccountService>(InputProxy.For<IUserAccountService>((m, a) =>
        {
            if (m != "GetUserAccount" || a.Length != 2)
                throw Unexpected(m);
            UUID asked = (UUID)a[1];
            return new UserAccount { UserLevel = asked == owner ? c.OwnerUserLevel : 0 };
        }));
        scene.RegisterModuleInterface<IGroupsModule>(InputProxy.For<IGroupsModule>((m, a) =>
        {
            // The one-argument overload is the viewer's own memberships, and
            // `GetActiveMembershipData` its active one, which the rig installs
            // none of: building a viewer asks for both (LLClientView.cs
            // 13205-13229 reads a null active membership as no active group),
            // and an empty answer is "not a member of anything". The
            // two-argument form is the one the land handlers ask.
            if (m == "GetMembershipData" && a.Length == 1)
                return Array.Empty<GroupMembershipData>();
            if (m == "GetActiveMembershipData" && a.Length == 1)
                return null;
            if (m != "GetMembershipData" || a.Length != 2)
                throw Unexpected(m);
            // `HasGroupPowers` (1878-1882) asks the group being bought for.
            if (c.Member && (UUID)a[0] == buyGroup)
                return new GroupMembershipData { GroupPowers = c.Powers };
            // The UUID overload's group branch (1917-1921) asks
            // `IsGroupMember(sog.GroupID, userID, ObjectSetForSale)` about a
            // deeded prim's group, and `IsGroupMember` (530-541) reads
            // `GroupsModule.GetMembershipData` — the group service, not the
            // seller's client cache; the presence overload's
            // `GroupMemberPowers(groupID, sp, …)` at 1955 is that one. The
            // answer names no user: the only asker on this path is the
            // parcel's previous owner, and a case that declares none answers
            // no membership, so a deeded prim is refused as a stranger's is.
            if (c.SellMembership is { } sell && (UUID)a[0] == new UUID(sell.GroupId))
                return new GroupMembershipData { GroupPowers = sell.Powers };
            return null;
        }));

        if (!c.NoPermissionsModule)
        {
            var permissions = new DefaultPermissionsModule();
            permissions.Initialise(config);
            permissions.AddRegion(scene);
            if (scene.RequestModuleInterface<IPermissionsModule>() is null)
                throw new InvalidOperationException("DefaultPermissionsModule did not register");
        }

        // The pre-validated stand-in subscribes before the land module's
        // AddRegion (171), so it is first in the validate phase's invocation
        // list and 1829's guard sees its answer.
        if (c.PreValidated)
            scene.EventManager.OnValidateLandBuy += (sender, e) => e.landValidated = true;

        var module = new LandManagementModule();
        module.Initialise(config);
        module.AddRegion(scene);
        module.RegionLoaded(scene);
        if (!ReferenceEquals(scene.LandChannel, module))
            throw new InvalidOperationException("LandManagementModule did not register as the land channel");

        var land = new LandData
        {
            GlobalID = Id("c1"),
            Name = "Your Parcel",
            Description = "a stored description",
            OwnerID = owner,
            GroupID = c.GroupId is null ? UUID.Zero : new UUID(c.GroupId),
            IsGroupOwned = c.GroupOwned,
            SalePrice = c.StartSalePrice,
            AuthBuyerID = c.StartAuthBuyer is null ? UUID.Zero : new UUID(c.StartAuthBuyer),
            MediaURL = "https://example.test/stored",
            MusicURL = "https://example.test/stored-music",
            ClaimDate = 0,
        };
        if (c.Flags is { } flags)
            land.Flags = flags;

        var parcel = new LandObject(land, scene) { LandBitmap = Bitmap(c.Rig?.SeedCoverage) };
        ILandObject added = module.AddLandObject(parcel);
        if (added is null)
            throw new InvalidOperationException("AddLandObject refused the parcel");
        // The constructor copies the LandData (LandObject.cs 325) and
        // AddLandObject assigns the copy's local id, so the seed the handlers
        // act on is the copy, not `land`.
        LandData seeded = added.LandData;

        // The P5.38 rig, installed before the buy so `before` is the state the
        // handlers start from. A case with no rig installs nothing, and its
        // record carries no send fields.
        RigState rig = c.Rig is null ? null : new RigState(scene);
        object observed;
        try
        {
            if (rig is not null)
            {
                Viewer[] viewers = c.Rig.Viewers ?? [];
                Neighbour[] neighbours = c.Rig.Neighbours ?? [];
                Prim[] prims = c.Rig.Prims ?? [];
                for (int i = 0; i < neighbours.Length; i++)
                    rig.AddNeighbour(neighbours[i], module, i + 2);
                foreach (Prim prim in prims)
                    rig.AddPrim(prim);
                if (prims.Length > 0)
                    // The trigger the region fires when a prim arrives
                    // (1198-1211): it is what fills each parcel's primsOverMe,
                    // which SellLandObjects walks at 1893-1900.
                    scene.EventManager.TriggerParcelPrimCountUpdate();
                if (c.Rig.BuySellModule)
                {
                    rig.BuySell = new BuySellRecorder
                    {
                        ResolveTag = rig.TagOf,
                        Log = rig.Sent,
                    };
                    scene.RegisterModuleInterface<IBuySellModule>(rig.BuySell);
                    if (scene.RequestModuleInterface<IBuySellModule>() is not BuySellRecorder)
                        throw new InvalidOperationException("the recording BuySellModule did not register");
                }
                foreach (Viewer viewer in viewers)
                    rig.AddViewer(viewer);
                if (c.Rig.PreSequence != 0)
                    rig.SeedSequence(parcel, c.Rig.PreSequence);
            }

            int localId = c.UnknownParcel ? 99 : seeded.LocalID;
            int claimDateBefore = seeded.ClaimDate;
            var before = Record(seeded);

            // The shipped money module's two handlers, subscribed the way its
            // AddRegion (168-169) subscribes them.
            if (c.MoneyModule)
            {
                var money = new SampleMoneyModule();
                money.Initialise(config);
                var landBuy = typeof(EventManager.LandBuy);
                var validate = typeof(SampleMoneyModule).GetMethod(
                    "ValidateLandBuy", BindingFlags.Instance | BindingFlags.NonPublic);
                var process = typeof(SampleMoneyModule).GetMethod(
                    "processLandBuy", BindingFlags.Instance | BindingFlags.NonPublic);
                if (validate is null || process is null)
                    throw new InvalidOperationException("SampleMoneyModule's handlers moved");
                scene.EventManager.OnValidateLandBuy +=
                    (EventManager.LandBuy)Delegate.CreateDelegate(landBuy, money, validate);
                scene.EventManager.OnLandBuy +=
                    (EventManager.LandBuy)Delegate.CreateDelegate(landBuy, money, process);
            }
            // The stand-in mirrors the module's split (708-728): the validate
            // phase's answer and the buy phase's debit. It supplies the gate's
            // inputs; the decision recorded is the land module's own.
            if (c.Money is { } stand)
            {
                scene.EventManager.OnValidateLandBuy += (sender, e) =>
                {
                    if (stand.EconomyValidated)
                        e.economyValidated = true;
                };
                scene.EventManager.OnLandBuy += (sender, e) =>
                {
                    if (e.economyValidated)
                        e.amountDebited = stand.AmountDebited;
                };
            }

            // The recorders subscribe last, so each sees its phase's end state.
            object afterValidate = null, afterBuy = null, afterTransfer = null;
            scene.EventManager.OnValidateLandBuy += (sender, e) => afterValidate = FlagsOf(e);
            scene.EventManager.OnLandBuy += (sender, e) => afterBuy = FlagsOf(e);
            scene.EventManager.OnLandBuyTransfer += (sender, e) => afterTransfer = FlagsOf(e);

            // The log the record carries holds the buy's own errors, so the rig's
            // setup is cleared out of it here.
            Errors.Messages.Clear();
            scene.ProcessParcelBuy(actor, buyGroup, c.Final, c.BuyGroupOwned,
                c.RemoveContribution, localId, c.Area, c.Price, false);

            // UpdateLandObject (252-275) replaces the land object's LandData, so
            // a transfer is a new object on the seeded one.
            LandData storedData = added.LandData;
            bool stored = !ReferenceEquals(storedData, seeded);
            if (rig is null)
                observed = new
                {
                    afterValidate,
                    afterBuy,
                    afterTransfer,
                    storedLocalId = stored ? storedData.LocalID : -1,
                    claimDateUpdated = storedData.ClaimDate != claimDateBefore,
                    before,
                    after = stored ? Record(storedData) : null,
                };
            else
            {
                // The rig's fields come last, so the seven a case without one
                // carries keep their order and their shape.
                observed = new
                {
                    afterValidate,
                    afterBuy,
                    afterTransfer,
                    storedLocalId = stored ? storedData.LocalID : -1,
                    claimDateUpdated = storedData.ClaimDate != claimDateBefore,
                    before,
                    after = stored ? Record(storedData) : null,
                    parcels = rig.Parcels.ToArray(),
                    prims = rig.Prims.ToArray(),
                    viewers = rig.RecordViewers(),
                    sent = rig.Sent.Entries.ToArray(),
                    lastSequence = LastSequenceOf(parcel),
                    objectSales = rig.BuySell is { } sales
                        ? sales.Bought.ToArray()
                        : Array.Empty<object>(),
                    logErrors = Errors.LandChannel(),
                };
            }
        }
        finally
        {
            rig?.Dispose();
        }
        return observed;
    }

    // ------------------------------------------------------- the P5.38 rig

    /// <summary>The region's log sink, installed once in <see cref="Main"/>.
    /// <c>LandObject.m_log</c> (47) is a <c>DeferredLogger</c> over
    /// <c>LoggerProvider.LoggerFactory</c>, which rebinds when the factory is
    /// swapped, so setting it here makes the two <c>LogError</c> texts
    /// <c>SellLandObjects</c> can produce (1883, 1889) observable. Only errors
    /// are kept, and <see cref="Observe"/> clears it before the buy.</summary>
    static readonly ErrorLog Errors = new();

    /// <summary>What the seeded land object's <c>m_lastSeqId</c> (LandObject.cs
    /// 52) holds: the value a snap send at sequence 0 reuses (510-513) and the
    /// value a -10000 send stores (516-518). Read, not derived.</summary>
    static int LastSequenceOf(LandObject seed)
    {
        FieldInfo field = typeof(LandObject).GetField(
            "m_lastSeqId", BindingFlags.Instance | BindingFlags.NonPublic);
        if (field is null || field.GetValue(seed) is not int sequence)
            throw new InvalidOperationException("LandObject.m_lastSeqId was not found");
        return sequence;
    }

    /// <summary>
    /// The scene's client manager, which <c>Scene.ForEachClient</c>
    /// (Scene.cs 5957-5960) walks for the overlay at 1818. The recording proxy
    /// takes its slot so the overlay is seen on the same object as the land
    /// properties: <c>ClientManager.Add</c> (75-85) keys by the agent id and
    /// the remote endpoint and nulls the cached array, and the proxy forwards
    /// both, so adding it replaces the client the circuit added.
    /// </summary>
    static ClientManager Clients(Scene scene)
    {
        for (Type type = scene.GetType(); type is not null; type = type.BaseType)
        {
            if (type.GetField("m_clientManager",
                    BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic
                    | BindingFlags.DeclaredOnly) is { } field
                && field.GetValue(scene) is ClientManager manager)
                return manager;
        }
        throw new InvalidOperationException("the scene holds no client manager");
    }

    /// <summary>A field the bare scene leaves to its full constructor, read by
    /// walking the hierarchy: <c>GetField</c> on the runtime type does not see
    /// an inherited private one.</summary>
    static object Get(object target, string name)
    {
        for (Type type = target.GetType(); type is not null; type = type.BaseType)
        {
            if (type.GetField(name,
                    BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic
                    | BindingFlags.DeclaredOnly) is { } field)
                return field.GetValue(target);
        }
        throw new InvalidOperationException(name + " was not found");
    }

    static void SetMember(object target, string name, object value)
    {
        for (Type type = target.GetType(); type is not null; type = type.BaseType)
        {
            if (type.GetField(name,
                    BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic
                    | BindingFlags.DeclaredOnly) is { } field)
            {
                field.SetValue(target, value);
                return;
            }
        }
        throw new InvalidOperationException(name + " was not found");
    }

    /// <summary>One case's rig: the parcels beside the seeded one, the prims
    /// over it, the viewers installed into the region in the order they are
    /// added, and what the pin's sends reached them. The sockets and listeners
    /// the viewer circuits bind are disposed with the case, as
    /// object-buy-oracle disposes its own.</summary>
    sealed class RigState : IDisposable
    {
        readonly Scene scene;
        readonly List<IDisposable> disposal = [];
        readonly List<(Viewer Spec, ScenePresence Presence, IClientAPI Client)> installed = [];
        readonly FireAndForgetMethod previousFire;
        int circuit = 713000;
        int port = 41300;
        int primSeq;

        public readonly SendLog Sent = new();
        public readonly List<object> Parcels = [];
        public readonly List<object> Prims = [];
        public BuySellRecorder BuySell;

        public RigState(Scene scene)
        {
            this.scene = scene;
            // The circuit handler runs through FireAndForget; the regression
            // mode invokes it on this thread, so a presence exists when the
            // circuit call returns and nothing races the recording. The pin's
            // own scene tests and object-buy-oracle set the same mode for the
            // same reason. It is scoped to the rig, so a case without one runs
            // under the mode the 31 recorded cases ran under.
            previousFire = Util.FireAndForgetMethod;
            Util.FireAndForgetMethod = FireAndForgetMethod.RegressionTest;
            // The bare scene the cases build has no host behind it, so it holds
            // no authenticate handler; a circuit needs one, and
            // SceneHelpers.SetupScene hands object-buy-oracle's scene the same
            // kind. It is set before the UDP server, whose constructor takes it.
            if (scene.AuthenticateHandler is null)
                SetMember(scene, "m_authenticateHandler", new AgentCircuitManager());
            // Nor the inventory sender AddNewAgent's client subscriptions close
            // over (Scene.cs 3678); the full Scene constructor builds it (885)
            // and the bare one does not.
            if ((object)Get(scene, "m_asyncInventorySender") is null)
                SetMember(scene, "m_asyncInventorySender", new AsyncInventorySender(scene));
            // Nor a stats reporter, which the full Scene constructor builds
            // (Scene.cs 1213) and AddNewAgent counts the login through (3389).
            // The pin's own reporter is built for the scene and its heartbeat
            // closed, so no timer runs on a thread of its own during the case.
            if (scene.StatsReporter is null)
            {
                SimStatsReporter reporter = new(scene);
                reporter.Close();
                PropertyInfo property = typeof(Scene).GetProperty(
                    "StatsReporter", BindingFlags.Public | BindingFlags.Instance);
                if (property?.GetSetMethod(true) is null)
                    throw new InvalidOperationException("Scene.StatsReporter has no setter");
                property.GetSetMethod(true).Invoke(scene, new object[] { reporter });
            }
        }

        public void Dispose()
        {
            Util.FireAndForgetMethod = previousFire;
            foreach (IDisposable item in disposal)
                item.Dispose();
        }

        /// <summary>A parcel the region holds beside the seeded one, added
        /// through the module's own <c>AddLandObject</c> so it takes a local id
        /// and registers its bitmap the way the seed did.</summary>
        public void AddNeighbour(Neighbour spec, LandManagementModule module, int suffix)
        {
            var data = new LandData
            {
                GlobalID = Id("c" + suffix),
                Name = spec.Tag + " parcel",
                OwnerID = AgentOf(spec.Owner),
            };
            var neighbour = new LandObject(data, scene) { LandBitmap = Bitmap(spec.Coverage) };
            ILandObject added = module.AddLandObject(neighbour);
            if (added is null)
                throw new InvalidOperationException("AddLandObject refused " + spec.Tag);
            Parcels.Add(new
            {
                tag = spec.Tag,
                globalId = added.LandData.GlobalID.ToString(),
                localId = added.LandData.LocalID,
            });
        }

        /// <summary>One prim over the region. The scene refuses nothing here,
        /// so a refusal is the case's mistake rather than the pin's.</summary>
        public void AddPrim(Prim spec)
        {
            var shape = PrimitiveBaseShape.CreateBox();
            shape.TextureEntry = null;
            // A deeded prim's owner is its group id — 1917-1919 asks
            // `OwnerID` equal to `GroupID` before the membership answer —
            // and the part's constructor writes the creator into `OwnerID`
            // (SceneObjectPart.cs 486), so the group id is the creator here.
            UUID? deeded = spec.Group is { } groupText ? new UUID(groupText) : null;
            UUID owner = deeded ?? AgentOf(spec.Owner);
            var part = new SceneObjectPart(
                owner, shape, new Vector3(spec.X, spec.Y, 2),
                Quaternion.Identity, Vector3.Zero)
            {
                UUID = Id("d" + ++primSeq),
                Name = spec.Tag,
                CreationDate = 1600000000,
            };
            if (deeded is { } groupId)
                part.GroupID = groupId;
            if (spec.Masks is { } masks)
            {
                part.BaseMask = masks;
                part.OwnerMask = masks;
            }
            var group = new SceneObjectGroup(part);
            if (spec.Attached)
                // The `AttachmentPoint` setter is the flag's writer
                // (SceneObjectGroup.cs 452-457): `IsAttachment` and the
                // shape's state byte together. The rebuild at 1205 reads
                // `IsAttachment` and drops the prim before `TriggerParcel
                // PrimCountAdd` ever sees it.
                group.AttachmentPoint = 1;
            if (!scene.AddNewSceneObject(group, true))
                throw new InvalidOperationException("the scene refused prim " + spec.Tag);
            Prims.Add(new
            {
                tag = spec.Tag,
                localId = group.LocalId,
                owner = owner.ToString(),
            });
        }

        /// <summary>One viewer. A root's presence is promoted from the child
        /// agent the circuit makes it (SceneGraph.cs 733), as
        /// object-buy-oracle promotes its own; an npc comes in through the
        /// pin's own NPC path, because a viewer's circuit always makes a
        /// <c>PresenceType.User</c> presence (LLClientView.cs 819) and
        /// <c>ScenePresence.PresenceType</c> has a private setter (131-139).
        /// </summary>
        public void AddViewer(Viewer spec)
        {
            UUID agent = AgentOf(spec.Tag);
            UUID session = Id((0x50 + installed.Count).ToString("x2"));
            IClientAPI target;
            if (spec.Npc)
            {
                // NPCModule.CreateNPC's sequence (228): a circuit, a harness
                // client and AddNewAgent with the npc's presence type.
                var data = new AgentCircuitData
                {
                    circuitcode = (uint)circuit++,
                    AgentID = agent,
                    SessionID = session,
                    firstname = spec.Tag,
                    lastname = "npc",
                    ServiceURLs = new Dictionary<string, object>(),
                    Appearance = new AvatarAppearance(),
                };
                scene.AuthenticateHandler.AddNewCircuit(data);
                target = new TestClient(data, scene);
            }
            else
            {
                int endpoint = port++;
                TestLLUDPServer server = ClientStackHelpers.AddUdpServer(scene);
                // The listener binds before the circuit: SyncSend swallows a
                // SocketException, so an unbound endpoint would drop the blue
                // boxes silently instead of failing the case.
                disposal.Add(new UdpClient(new IPEndPoint(IPAddress.Loopback, endpoint)));
                target = CircuitClient(agent, session, endpoint, server);
            }

            IClientAPI client = ClientProxy.For(target, spec.Tag, Sent);
            if (spec.Npc)
            {
                scene.AddNewAgent(client, PresenceType.Npc);
            }
            else
            {
                // The harness never runs the login flow that promotes a viewer
                // to the region's root, and SendLandUpdateToAvatars reads the
                // child flag at 1035, so the case sets it.
                ScenePresence made = scene.GetScenePresence(agent);
                if (made is null)
                    throw new InvalidOperationException("the circuit made no presence for " + agent);
                made.IsChildAgent = !spec.Root;
                if (target is not LLClientView view)
                    throw new InvalidOperationException("the circuit's client is not an LLClientView");
                view.IsActive = true;
            }

            ScenePresence presence = scene.GetScenePresence(agent);
            if (presence is null)
                throw new InvalidOperationException("no presence for " + spec.Tag);
            presence.ControllingClient = client;
            presence.AbsolutePosition = new Vector3(spec.X, spec.Y, 2);
            Clients(scene).Add(client);
            installed.Add((spec, presence, client));
        }

        /// <summary>The tag the record names a client by, resolved by identity:
        /// the proxy is the client's static type's only handle on it.</summary>
        public string TagOf(IClientAPI client)
        {
            foreach ((Viewer spec, _, IClientAPI installed) in this.installed)
                if (ReferenceEquals(installed, client))
                    return spec.Tag;
            return client?.GetType().Name;
        }

        /// <summary>object-buy-oracle's client rig: a UseCircuitCode packet
        /// through the scene's authenticate handler and the UDP server, which
        /// builds the <c>LLClientView</c> and its presence.</summary>
        LLClientView CircuitClient(UUID agent, UUID session, int endpoint, TestLLUDPServer server)
        {
            var address = new IPEndPoint(IPAddress.Loopback, endpoint);
            uint code = (uint)circuit++;
            // The server's socket is bound before the circuit: SyncSend swallows
            // a SocketException, so an unbound socket would drop the blue boxes
            // the presence path sends silently instead of failing the case.
            Socket socket = new(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            socket.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            SetMember(server, "m_udpSocket", socket);
            disposal.Add(socket);
            var packet = new UseCircuitCodePacket
            {
                CircuitCode = new UseCircuitCodePacket.CircuitCodeBlock
                {
                    Code = code,
                    ID = agent,
                    SessionID = session,
                },
            };
            byte[] bytes = packet.ToBytes();
            var buffer = new UDPPacketBuffer(address);
            buffer.DataLength = bytes.Length;
            Buffer.BlockCopy(bytes, 0, buffer.Data, 0, bytes.Length);
            scene.AuthenticateHandler.AddNewCircuit(code, new AgentCircuitData
            {
                AgentID = agent,
                SessionID = session,
            });
            server.PacketReceived(buffer);
            ScenePresence presence = scene.GetScenePresence(agent);
            if (presence is null)
                throw new InvalidOperationException("the circuit created no presence for " + agent);
            if (presence.ControllingClient is not LLClientView client)
                throw new InvalidOperationException(
                    "the circuit has no LLClientView; presence " + presence.UUID + " holds "
                    + (presence.ControllingClient?.GetType().FullName ?? "null"));
            return client;
        }

        /// <summary>A land-properties sequence the seed already holds before the
        /// buy: the pin's own <c>SendLandProperties</c> (490-526) stores a
        /// non-snap sequence at 516-518, so the rig asks for one and then
        /// clears the log, leaving the buy's sends alone in the record.</summary>
        public void SeedSequence(LandObject seed, int sequence)
        {
            if (installed.Count == 0)
                throw new InvalidOperationException("the rig seeds a sequence with no viewer");
            seed.SendLandProperties(sequence, false, LandChannel.LAND_RESULT_SINGLE,
                installed[0].Client);
            Sent.Clear();
        }

        /// <summary>The viewers as the record carries them: what the rig
        /// installed, then what the pin's walk left on each presence.</summary>
        public object[] RecordViewers() =>
        [
            .. installed.Select(viewer => (object)new
            {
                tag = viewer.Spec.Tag,
                agent = viewer.Presence.UUID.ToString(),
                root = viewer.Spec.Root,
                npc = viewer.Spec.Npc,
                child = viewer.Presence.IsChildAgent,
                presenceType = viewer.Presence.PresenceType.ToString(),
                position = new[]
                {
                    viewer.Presence.AbsolutePosition.X,
                    viewer.Presence.AbsolutePosition.Y,
                    viewer.Presence.AbsolutePosition.Z,
                },
                invulnerable = viewer.Presence.Invulnerable,
                currentParcel = viewer.Presence.currentParcelUUID.ToString(),
            }),
        ];
    }

    /// <summary>
    /// The region's <c>IBuySellModule</c> for the sell cases. It records the
    /// call <c>SellLandObjects</c> makes at 1898 and answers true, which the
    /// pin ignores there. Whether the call happens, to whom and for which
    /// object is the pin's decision — <c>CanSellObject</c> at 1897 is the real
    /// <c>DefaultPermissionsModule</c>'s — so this only stands in for the
    /// module a real region would answer through.
    /// </summary>
    sealed class BuySellRecorder : IBuySellModule
    {
        public readonly List<object> Bought = [];

        /// <summary>Names the client <c>SellLandObjects</c> passed at 1898, by
        /// the tag the rig installed it under.</summary>
        public Func<IClientAPI, string> ResolveTag;

        /// <summary>The case's shared send log, so a sale carries the step index
        /// the two sends carry and one record can say which came first. The sale
        /// runs inside <c>UpdateLandSold</c>, which LandManagementModule.cs 1817
        /// calls before the overlay at 1818 and the walk at 1819, so in a case
        /// that sells the sale holds the lowest step. Taking a step here shifts
        /// the sends' own indices up by one, which is the point: <c>sent</c> and
        /// <c>objectSales</c> then interleave as the pin ordered them instead of
        /// sitting in two lists that cannot be put in order against each other.
        /// </summary>
        public SendLog Log;

        public bool BuyObject(IClientAPI remoteClient, UUID categoryID, uint localID,
            byte saleType, int salePrice)
        {
            Bought.Add(new
            {
                step = Log.Take(),
                client = ResolveTag(remoteClient),
                category = categoryID.ToString(),
                localId = localID,
                saleType,
                salePrice,
            });
            return true;
        }
    }

    /// <summary>The log sink <see cref="Errors"/> installs: every error the
    /// pin logs while the case runs, in order, with the category of the logger
    /// that raised it.</summary>
    sealed class ErrorLog : ILoggerFactory
    {
        public readonly List<(string Category, string Message)> Messages = [];

        public ILogger CreateLogger(string categoryName) => new Sink(this, categoryName);
        public void AddProvider(ILoggerProvider provider) { }
        public void Dispose() { }

        /// <summary>The errors the land channel's own loggers raised. The row
        /// owns the land channel, and the bare scene's other gaps log through
        /// loggers that are not: with no prim-count module registered,
        /// <c>AddLandObject</c> (750-751) leaves <c>PrimCounts</c> null and
        /// <c>FinalizeLandPrimCountUpdate</c> (1177-1191) reads it, so the
        /// EventManager swallows and logs a failure of
        /// <c>TriggerParcelPrimCountUpdate</c> — in every case that stores a
        /// transfer, the 31 recorded ones included. Answering that gap with a
        /// stand-in instead would let the finalize write
        /// <c>SimwideArea</c>, which the replay compares for every case and
        /// which the bare scene leaves at zero; so the rig leaves the gap and
        /// records the channel's own errors.</summary>
        public string[] LandChannel() =>
        [
            .. Messages
                .Where(entry => entry.Category.StartsWith(LandChannelNamespace, StringComparison.Ordinal))
                .Select(entry => entry.Message),
        ];

        /// <summary>The namespace the land channel's loggers carry:
        /// <c>LandObject.m_log</c> (47) and <c>LandManagementModule</c>'s are
        /// both created from a type in it.</summary>
        const string LandChannelNamespace = "OpenSim.Region.CoreModules.World.Land";

        sealed class Sink(ErrorLog log, string category) : ILogger
        {
            public IDisposable BeginScope<TState>(TState state) => None.Instance;
            public bool IsEnabled(LogLevel level) => true;
            public void Log<TState>(LogLevel level, EventId eventId, TState state,
                Exception error, Func<TState, Exception, string> formatter)
            {
                if (level == LogLevel.Error)
                    log.Messages.Add((category, formatter(state, error)));
            }
        }

        sealed class None : IDisposable
        {
            public static readonly None Instance = new();
            public void Dispose() { }
        }
    }

    /// <summary>A parcel's bitmap: every cell of the region by default, which
    /// is what every case recorded before Q713 seeds, or only the cells the
    /// rectangle covers. <c>ContainsPoint</c> (399-409) indexes it at
    /// <c>x / Constants.LandUnit</c>, so a metre outside the rectangle is a
    /// cell the parcel does not hold — and, with no neighbour there, a cell no
    /// parcel holds at all.</summary>
    static bool[,] Bitmap(Rect coverage)
    {
        int side = RegionSize / Constants.LandUnit;
        var bitmap = new bool[side, side];
        for (int y = 0; y < side; y++)
            for (int x = 0; x < side; x++)
                bitmap[x, y] = coverage is null
                    || (x * Constants.LandUnit >= coverage.X0 && x * Constants.LandUnit <= coverage.X1
                        && y * Constants.LandUnit >= coverage.Y0 && y * Constants.LandUnit <= coverage.Y1);
        return bitmap;
    }

    /// <summary>One <c>LandData</c> as the recording carries it. The claim
    /// date is the epoch at the transfer and no fixture may pin it, so the
    /// case records whether it moved (<c>claimDateUpdated</c>) and the record
    /// omits it; every other field is the pin's value.</summary>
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
        category = (int)(sbyte)land.Category,
        status = (int)land.Status,
        salePrice = land.SalePrice,
        authBuyerId = land.AuthBuyerID.ToString(),
        claimPrice = land.ClaimPrice,
        landingType = (int)(byte)land.LandingType,
        userLocation = new[] { land.UserLocation.X, land.UserLocation.Y, land.UserLocation.Z },
        userLookAt = new[] { land.UserLookAt.X, land.UserLookAt.Y, land.UserLookAt.Z },
        musicUrl = land.MusicURL,
        mediaUrl = land.MediaURL,
        mediaId = land.MediaID.ToString(),
        mediaAutoScale = land.MediaAutoScale,
        mediaType = land.MediaType,
        mediaDescription = land.MediaDescription,
        mediaWidth = land.MediaWidth,
        mediaHeight = land.MediaHeight,
        mediaLoop = land.MediaLoop,
        obscureMedia = land.ObscureMedia,
        obscureMusic = land.ObscureMusic,
        passPrice = land.PassPrice,
        passHours = land.PassHours,
        dwell = land.Dwell,
        snapshotId = land.SnapshotID.ToString(),
        auctionId = land.AuctionID,
        otherCleanTime = land.OtherCleanTime,
        seeAvs = land.SeeAVs,
        anyAvSounds = land.AnyAVSounds,
        groupAvSounds = land.GroupAVSounds,
        area = land.Area,
        simwideArea = land.SimwideArea,
        access = land.ParcelAccessList.Select(entry => new
        {
            agentId = entry.AgentID.ToString(),
            flags = (uint)entry.Flags,
            expires = entry.Expires,
        }).ToArray(),
    };

    static Exception Unexpected(string method) =>
        new InvalidOperationException($"unexpected service call {method}");

    /// <summary>
    /// What <c>LandManagementModule.RegisterCommands</c> (2698-2716) puts on
    /// the console, which <c>AddRegion</c> (181) calls. In a bare process
    /// <c>MainConsole.Instance</c> is null and 2700 faults, so the oracle
    /// installs a stand-in that records instead of registering.
    /// </summary>
    static readonly List<string> ConsoleCommands = [];

    static void InstallConsole()
    {
        var commands = InputProxy.For<ICommands>((method, args) =>
        {
            if (method != "AddCommand" || args.Length < 3)
                throw Unexpected(method);
            ConsoleCommands.Add($"{args[0]} {args[2]}");
            return null;
        });
        MainConsole.Instance = InputProxy.For<ICommandConsole>((method, args) => method switch
        {
            "get_Commands" => commands,
            _ => throw Unexpected(method),
        });
    }

    /// The named enum value, written in its own underlying type: the parcel
    /// flags and the two land powers fit a uint, but `ObjectSetForSale` is
    /// 1 << 39 and a UInt32 conversion of it throws (the object sale's group
    /// branch asks about that one, 1921). The JSON writes both as plain
    /// integers, so the records this helper made before keep their shape.
    static object Named(string name, Enum value) =>
        new
        {
            name,
            value = Convert.ChangeType(value, Enum.GetUnderlyingType(value.GetType())),
        };

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: LandBuyOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        Culture.SetCurrentCulture();
        Culture.SetDefaultCurrentCulture();
        // The pin's default avatar animations load from "data/avataranimations.xml"
        // (DefaultAvatarAnimations.cs 40, 46-48), a path relative to the working
        // directory, and the csproj copies that file beside the binary. Building a
        // ScenePresence builds an AnimationSet, so the rig's viewers need the
        // working directory to be the output one; object-buy-oracle sets it for its
        // own reason.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        InstallConsole();
        // The pin's static loggers are DeferredLoggers over this factory, so
        // installing the sink here is what makes SellLandObjects' two LogError
        // texts observable. It changes no decision; it only reads.
        LoggerProvider.LoggerFactory = Errors;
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
                    buyer = Buyer.ToString(),
                    other = Other.ToString(),
                    parcelGroup = ParcelGroup.ToString(),
                    otherGroup = OtherGroup.ToString(),
                },
                // The masks and the enum values the handlers read and write,
                // named bit by bit and read off the package the pin binds, so
                // the port's constants are the pin's numbers and not a reading
                // of them. Every case carries the same four and three, so they
                // sit here once rather than in each record: the three group
                // powers are the deed the group buy needs (1878-1882), the
                // sale the parcel edit stores, and the sale power the object
                // sale's group branch asks about (1921).
                numbers = new
                {
                    saleAndDirectory = new[]
                    {
                        Named("ForSale", ParcelFlags.ForSale),
                        Named("ForSaleObjects", ParcelFlags.ForSaleObjects),
                        Named("SellParcelObjects", ParcelFlags.SellParcelObjects),
                        Named("ShowDirectory", ParcelFlags.ShowDirectory),
                    },
                    powers = new[]
                    {
                        Named("LandDeed", GroupPowers.LandDeed),
                        Named("LandSetSale", GroupPowers.LandSetSale),
                        Named("ObjectSetForSale", GroupPowers.ObjectSetForSale),
                    },
                    saleAndDirectoryMask = SaleAndDirectory,
                },
                // What the real AddRegion path registered: proof the run reached
                // RegisterCommands (181, 2700) rather than faulting there. Each
                // case registers the same commands, so the list is deduplicated.
                console = new { commands = ConsoleCommands.Distinct().ToArray() },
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
            Console.Error.WriteLine($"land-buy: {error}");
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
                Console.Error.WriteLine($"land-buy: missing fixture {path}");
                return 1;
            }
            string storedText = File.ReadAllText(path).ReplaceLineEndings("\n");
            if (storedText != json)
            {
                Console.Error.WriteLine("land-buy: fixture differs from the pinned observation");
                return 1;
            }
        }
        Console.WriteLine($"land-buy: {count} cases {args[0]} passed");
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

/// <summary>
/// Everything the pin's two sends did to the region's viewers during one case,
/// in the order it did it, with the step index the record carries. One log per
/// case, shared by every viewer's proxy, so the overlay packets at 1818 and the
/// land properties at 1819 interleave as they happened.
/// </summary>
public sealed class SendLog
{
    public readonly List<object> Entries = [];

    int step;

    public int Take() => step++;

    /// <summary>Drop what the rig's own seed send recorded and restart the
    /// step, so a case's record holds only the buy's sends.</summary>
    public void Clear()
    {
        Entries.Clear();
        step = 0;
    }
}

/// <summary>
/// The two calls the transfer handler's sends make on a client — the parcel
/// overlay at LandManagementModule.cs 1818 and the land properties at 1819 —
/// recorded as the scalars they carry, with every other member forwarded to the
/// client it stands in for. The proxy takes the presence's
/// <c>ControllingClient</c> and the scene's client-manager slot, so both sends
/// are seen on one object per viewer. It decides nothing: the sequence, the
/// snap flag, the result and the folded <c>m_lastSeqId</c> are the pin's own
/// (LandObject.cs 490-526, 1028-1053).
/// </summary>
public class ClientProxy : DispatchProxy
{
    public object Target;
    public string Tag;
    public SendLog Log;

    public static IClientAPI For(IClientAPI target, string tag, SendLog log)
    {
        ClientProxy proxy = (ClientProxy)(object)Create<IClientAPI, ClientProxy>();
        proxy.Target = target;
        proxy.Tag = tag;
        proxy.Log = log;
        // The generated type implements IClientAPI and derives from this one;
        // neither conversion is implicit in the static types, so both go
        // through object.
        return (IClientAPI)(object)proxy;
    }

    protected override object Invoke(MethodInfo method, object[] args)
    {
        switch (method.Name)
        {
            case "SendLandProperties":
                Log.Entries.Add(new
                {
                    step = Log.Take(),
                    kind = "landProperties",
                    to = Tag,
                    sequenceId = (int)args[0],
                    snapSelection = (bool)args[1],
                    requestResult = (int)args[2],
                    parcelLocalId = ((ILandObject)args[3]).LandData.LocalID,
                    objectBonus = (float)args[4],
                    parcelCapacity = (int)args[5],
                    simCapacity = (int)args[6],
                    regionFlags = (uint)args[7],
                });
                break;
            case "SendLandParcelOverlay":
                byte[] data = (byte[])args[0];
                Log.Entries.Add(new
                {
                    step = Log.Take(),
                    kind = "parcelOverlay",
                    to = Tag,
                    sequenceId = (int)args[1],
                    length = data.Length,
                    digest = Digest(data),
                });
                break;
        }
        try
        {
            return method.Invoke(Target, args);
        }
        catch (TargetInvocationException wrapped) when (wrapped.InnerException is not null)
        {
            // The pin's own exception, not the reflection wrapper's.
            throw wrapped.InnerException;
        }
    }

    /// <summary>The first sixteen hex digits of the overlay's SHA-256. The
    /// record carries a digest rather than the 1024 bytes, which say the same
    /// thing about the bitmap and the parcel's ownership.</summary>
    static string Digest(byte[] data) =>
        Convert.ToHexString(SHA256.HashData(data))[..16].ToLowerInvariant();
}